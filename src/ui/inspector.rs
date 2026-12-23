//! 属性抽屉的就地编辑状态：标量直接输入、枚举用左对齐的滚动下拉。
//!
//! 这些编辑不再是「打开一个弹窗」，而是抽屉里的常驻输入控件。输入框与枚举下拉
//! 只在当前选中的表 / 行内有效；切换行、标签或视图时清理，避免把 A 行的输入误写到 B 行。

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::{FieldKind, FieldSchema, ScalarType, TableSchema};

use super::app::LubanEvoApp;
use super::table_view::{get_json_path, json_val_plain, parse_scalar_str};

pub(crate) struct InspectorTextEdit {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub scalar: ScalarType,
    pub input: Entity<InputState>,
    pub error: Option<String>,
    /// 上一次已同步进输入框的行值文本。只有行值真的变了（外部保存 / 撤销 / 提交）
    /// 才用它刷新输入框；用户正在输入的文字不会因为一次重绘被覆写。
    pub last_synced: String,
    /// 失焦时解析失败：下一次渲染会把它还原为库里的当前值。
    pub revert_pending: bool,
    _sub: Subscription,
}

pub(crate) struct InspectorEnumDropdown {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub query: String,
    pub search_input: Entity<InputState>,
    /// 枚举候选列表的滚动句柄；候选项过多时显示常驻滚动条。
    pub scroll: ScrollHandle,
    _sub: Subscription,
}

fn collect_inline_scalar_leaves(
    fields: &[FieldSchema],
    prefix: &mut Vec<String>,
    out: &mut Vec<(Vec<String>, ScalarType)>,
) {
    for field in fields {
        prefix.push(field.name.clone());
        match &field.kind {
            FieldKind::Object(object) => collect_inline_scalar_leaves(&object.fields, prefix, out),
            FieldKind::Scalar(scalar)
                if !field.primary_key
                    && !matches!(scalar, ScalarType::Bool | ScalarType::Bytes) =>
            {
                out.push((prefix.clone(), *scalar));
            }
            _ => {}
        }
        prefix.pop();
    }
}

fn has_enum_leaf(fields: &[FieldSchema], prefix: &mut Vec<String>, target: &[String]) -> bool {
    for field in fields {
        prefix.push(field.name.clone());
        let found = if prefix.as_slice() == target {
            matches!(field.kind, FieldKind::Enum(_))
        } else {
            match &field.kind {
                FieldKind::Object(object) => has_enum_leaf(&object.fields, prefix, target),
                _ => false,
            }
        };
        prefix.pop();
        if found {
            return true;
        }
    }
    false
}

impl LubanEvoApp {
    /// 在抽屉渲染前对齐输入框绑定：丢掉属于别的行 / 已删除字段的绑定，同步库中的最新值。
    pub(crate) fn sync_inspector_edits(
        &mut self,
        table: &TableSchema,
        row: &JsonValue,
        pk: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut wanted = Vec::new();
        collect_inline_scalar_leaves(&table.fields, &mut Vec::new(), &mut wanted);

        let table_name = table.name.clone();
        self.inspector_text_edits.retain(|edit| {
            edit.table_name == table_name
                && edit.pk == pk
                && wanted
                    .iter()
                    .any(|(path, scalar)| path == &edit.path && scalar == &edit.scalar)
        });

        // 枚举下拉只在同一行、同一个仍是枚举的字段上保持展开。
        let keep_dropdown = self.inspector_enum_dropdown.as_ref().is_some_and(|open| {
            open.table_name == table_name
                && open.pk == pk
                && has_enum_leaf(&table.fields, &mut Vec::new(), &open.path)
        });
        if !keep_dropdown {
            self.inspector_enum_dropdown = None;
        }

        for (path, scalar) in wanted {
            let value = get_json_path(row, &path)
                .cloned()
                .unwrap_or(JsonValue::Null);
            let text = json_val_plain(&value);
            if let Some(edit) = self
                .inspector_text_edits
                .iter_mut()
                .find(|edit| edit.table_name == table_name && edit.pk == pk && edit.path == path)
            {
                // 只跟随行值的外部变化；`last_synced` 没变时保持用户正在输入的文本。
                if edit.revert_pending || edit.last_synced != text {
                    edit.input
                        .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
                    edit.last_synced = text;
                    edit.error = None;
                    edit.revert_pending = false;
                }
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
            let key_table = table_name.clone();
            let key_pk = pk.to_string();
            let key_path = path.clone();
            let sub = cx.subscribe(&input, move |this, _state, event, cx| match event {
                InputEvent::PressEnter { .. } => {
                    this.commit_inspector_text(&key_table, &key_pk, &key_path, false, cx);
                }
                InputEvent::Blur => {
                    this.commit_inspector_text(&key_table, &key_pk, &key_path, true, cx);
                }
                InputEvent::Change => {
                    if let Some(edit) = this.inspector_text_edits.iter_mut().find(|edit| {
                        edit.table_name == key_table && edit.pk == key_pk && edit.path == key_path
                    }) && edit.error.take().is_some()
                    {
                        cx.notify();
                    }
                }
                _ => {}
            });
            self.inspector_text_edits.push(InspectorTextEdit {
                table_name: table_name.clone(),
                pk: pk.to_string(),
                path,
                scalar,
                input,
                error: None,
                last_synced: text.clone(),
                revert_pending: false,
                _sub: sub,
            });
        }
    }

    /// Enter / 失焦提交单个抽屉输入框；返回 false 表示解析或写入失败。
    pub(crate) fn commit_inspector_text(
        &mut self,
        table_name: &str,
        pk: &str,
        path: &[String],
        from_blur: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self
            .inspector_text_edits
            .iter()
            .position(|edit| edit.table_name == table_name && edit.pk == pk && edit.path == path)
        else {
            return false;
        };
        let (scalar, raw) = {
            let edit = &self.inspector_text_edits[index];
            (edit.scalar, edit.input.read(cx).value().to_string())
        };
        let Some(table) = self.catalog.find_table(table_name).cloned() else {
            return false;
        };
        let Some(row) = self.find_row(&table, pk).cloned() else {
            return false;
        };
        let current = get_json_path(&row, path)
            .cloned()
            .unwrap_or(JsonValue::Null);
        let canonical = json_val_plain(&current);
        if raw == canonical {
            if let Some(edit) = self.inspector_text_edits.get_mut(index) {
                edit.error = None;
                edit.last_synced = canonical;
                edit.revert_pending = false;
            }
            return true;
        }
        let Some(value) = parse_scalar_str(scalar, &raw) else {
            let msg = format!("无法解析为 {}：{}", scalar.display_name(), raw.trim());
            if let Some(edit) = self.inspector_text_edits.get_mut(index) {
                if from_blur {
                    // 焦点已离开：下一次渲染把无效文本还原为库里的当前值。
                    edit.revert_pending = true;
                    edit.error = None;
                } else {
                    edit.error = Some(msg.clone());
                }
            }
            self.set_toast(true, msg);
            cx.notify();
            return false;
        };
        if value == current {
            if let Some(edit) = self.inspector_text_edits.get_mut(index) {
                edit.error = None;
                // 值相同但写法不同（如 `01` 与 `1`）：下一次渲染归一化为规范文本。
                edit.revert_pending = true;
            }
            cx.notify();
            return true;
        }
        let committed_text = json_val_plain(&value);
        let ok = self.commit_cell_value(pk, path, value, cx);
        if let Some(edit) = self
            .inspector_text_edits
            .iter_mut()
            .find(|edit| edit.table_name == table_name && edit.pk == pk && edit.path == path)
        {
            if ok {
                edit.error = None;
                edit.revert_pending = false;
                edit.last_synced = committed_text;
            } else {
                edit.error = Some("写入失败，详见状态栏".to_string());
            }
        }
        cx.notify();
        ok
    }

    /// 切换行 / 标签 / 视图前提交抽屉里尚未保存的有效输入。
    /// 解析失败会阻止切换并保留输入，与原单元格内编辑的语义一致。
    pub(crate) fn flush_inspector_text_edits(&mut self, cx: &mut Context<Self>) -> bool {
        if self.inspector_text_edits.is_empty() {
            return true;
        }
        let keys: Vec<(String, String, Vec<String>)> = self
            .inspector_text_edits
            .iter()
            .map(|edit| (edit.table_name.clone(), edit.pk.clone(), edit.path.clone()))
            .collect();
        for (table_name, pk, path) in keys {
            let Some(index) = self.inspector_text_edits.iter().position(|edit| {
                edit.table_name == table_name && edit.pk == pk && edit.path == path
            }) else {
                continue;
            };
            if self.inspector_text_edits[index].revert_pending {
                continue;
            }
            let raw = self.inspector_text_edits[index]
                .input
                .read(cx)
                .value()
                .to_string();
            let scalar = self.inspector_text_edits[index].scalar;
            let Some(table) = self.catalog.find_table(&table_name).cloned() else {
                continue;
            };
            let Some(row) = self.find_row(&table, &pk).cloned() else {
                continue;
            };
            let current = get_json_path(&row, &path)
                .cloned()
                .unwrap_or(JsonValue::Null);
            if raw == json_val_plain(&current) {
                continue;
            }
            let Some(value) = parse_scalar_str(scalar, &raw) else {
                let msg = format!("无法解析为 {}：{}", scalar.display_name(), raw.trim());
                self.inspector_text_edits[index].error = Some(msg.clone());
                self.set_toast(true, msg);
                cx.notify();
                return false;
            };
            if value != current {
                let committed_text = json_val_plain(&value);
                let ok = self.commit_cell_value(&pk, &path, value, cx);
                if !ok {
                    return false;
                }
                if let Some(edit) = self.inspector_text_edits.iter_mut().find(|edit| {
                    edit.table_name == table_name && edit.pk == pk && edit.path == path
                }) {
                    edit.error = None;
                    edit.last_synced = committed_text;
                    edit.revert_pending = false;
                }
            } else {
                self.inspector_text_edits[index].error = None;
                self.inspector_text_edits[index].revert_pending = true;
            }
        }
        true
    }

    /// 抽屉里的枚举框：就地在字段下方展开（或收起）带滚动条的下拉候选。
    pub(crate) fn toggle_inspector_enum_dropdown(
        &mut self,
        pk: &str,
        path: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let is_same = self.inspector_enum_dropdown.as_ref().is_some_and(|open| {
            open.table_name == table.name && open.pk == pk && open.path == path
        });
        if is_same {
            self.inspector_enum_dropdown = None;
            cx.notify();
            return;
        }
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索枚举项（精确或模糊）"));
        let sub = cx.subscribe(&search_input, |this, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(open) = this.inspector_enum_dropdown.as_mut() {
                    open.query = state.read(cx).value().to_string();
                }
                cx.notify();
            }
        });
        self.inspector_enum_dropdown = Some(InspectorEnumDropdown {
            table_name: table.name,
            pk: pk.to_string(),
            path: path.to_vec(),
            query: String::new(),
            search_input,
            scroll: ScrollHandle::new(),
            _sub: sub,
        });
        cx.notify();
    }

    pub(crate) fn close_inspector_enum_dropdown(&mut self, cx: &mut Context<Self>) {
        if self.inspector_enum_dropdown.is_some() {
            self.inspector_enum_dropdown = None;
            cx.notify();
        }
    }

    pub(crate) fn clear_inspector_edit_state(&mut self) {
        self.inspector_text_edits.clear();
        self.inspector_enum_dropdown = None;
    }

    /// Esc：把当前聚焦的抽屉输入框还原为行里的当前值（取消未提交的输入）。
    pub(crate) fn cancel_focused_inspector_text(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(table) = self.active_table_schema() else {
            return false;
        };
        let Some(pk) = self.selected_pk.clone() else {
            return false;
        };
        let Some(index) = self
            .inspector_text_edits
            .iter()
            .position(|edit| edit.input.read(cx).focus_handle(cx).is_focused(window))
        else {
            return false;
        };
        let Some(row) = self.find_row(&table, &pk).cloned() else {
            return false;
        };
        let path = self.inspector_text_edits[index].path.clone();
        let current = get_json_path(&row, &path)
            .cloned()
            .unwrap_or(JsonValue::Null);
        let text = json_val_plain(&current);
        self.inspector_text_edits[index]
            .input
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        self.inspector_text_edits[index].error = None;
        self.inspector_text_edits[index].last_synced = text;
        self.inspector_text_edits[index].revert_pending = false;
        cx.notify();
        true
    }

    /// 是否有抽屉里的文本输入正持有键盘焦点（用于让全局快捷键让路）。
    pub(crate) fn inspector_text_focus(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.inspector_text_edits
            .iter()
            .any(|edit| edit.input.read(cx).focus_handle(cx).is_focused(window))
            || self.inspector_enum_dropdown.as_ref().is_some_and(|open| {
                open.search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            })
    }
}

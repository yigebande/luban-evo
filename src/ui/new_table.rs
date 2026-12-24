//! 新建配置表标签页：把尚未落盘的配置表当作一张“字段为空表结构的草稿”直接编辑。
//!
//! 字段增删改、排序和主键保护复用现有 `TableSchemaDraft` 与字段弹窗；
//! 本模块只负责新表元数据、实时 Proto 预览以及最终一次性创建。

use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::proto_writer::{
    EditableField, EditableFieldType, EditableTable, render_new_table_preview,
};
use crate::schema::{ExportTarget, ScalarType};

use super::app::{LubanEvoApp, MainView};
use super::components::{Button, CODE_FONT, icon};
use super::grid_layout::{NEW_TABLE_SPLIT_HANDLE_WIDTH, ResizeTarget, resolve_new_table_split};
use super::schema_editor::TableSchemaDraft;
use super::tabs::{TableTabState, WorkspaceTab};

/// 不会与合法 Protobuf 类型名冲突的标签页内部键。
pub(crate) const NEW_TABLE_KEY: &str = "$new-config-table";
const NEW_TABLE_SCROLLBAR_GUTTER: f32 = 14.;
const NEW_TABLE_SCROLLBAR_IDLE: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone)]
pub(crate) struct NewTableEditorState {
    pub table_input: Entity<InputState>,
    pub row_input: Entity<InputState>,
    pub list_input: Entity<InputState>,
    pub folder_input: Entity<InputState>,
    pub desc_input: Entity<InputState>,
    pub preview_scroll: ScrollHandle,
    pub scrollbars_visible: bool,
    pub scrollbars_epoch: u64,
    /// 用户拖动中间分隔条后记录的左侧卡片宽度；None 表示使用默认 58% 比例。
    pub left_width: Option<f32>,
    pub error: Option<String>,
}

pub(crate) fn default_pk_field() -> EditableField {
    EditableField {
        name: "id".to_string(),
        number: 1,
        primary_key: true,
        auto_increment: true,
        auto_increment_start: None,
        index: false,
        export: ExportTarget::Both,
        desc: "主键 ID".to_string(),
        field_type: EditableFieldType::Scalar(ScalarType::Int32),
    }
}

pub(crate) fn default_new_table_draft() -> TableSchemaDraft {
    TableSchemaDraft {
        original_fields: Vec::new(),
        fields: vec![default_pk_field()],
        error: None,
    }
}

/// 为不换行的只读 Proto 代码计算显式内容画布尺寸。
/// GPUI `ScrollHandle` 只按子元素布局报告 `max_offset`，因此横向滚动条必须能看见真实的最长行，
/// 纵向滚动条也必须能看见真实的行数，不能只依赖文本的自然测量。
pub fn preview_code_canvas_size(code: &str) -> (f32, f32) {
    let longest_line = code
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    let line_count = code.lines().count().max(1);
    (
        (40. + longest_line as f32 * 7.0 + 32.).max(320.),
        (line_count as f32 * 19. + 24.).max(120.),
    )
}

pub(crate) fn open_new_table_tab(
    app: &mut LubanEvoApp,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    if !app.flush_pending_edits(cx) {
        return;
    }
    if let Some(index) = app
        .tabs
        .iter()
        .position(|tab| matches!(tab, WorkspaceTab::Table(state) if state.table == NEW_TABLE_KEY))
    {
        if index != app.active_tab {
            app.save_active_tab_state();
            app.restore_tab_state(index, window, cx);
        }
        if let Some(editor) = app.new_table_editor.as_ref() {
            editor
                .table_input
                .update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
        return;
    }

    app.save_active_tab_state();
    let table_input = cx.new(|cx| InputState::new(window, cx).placeholder("例如 EquipmentTable"));
    let row_input = cx.new(|cx| InputState::new(window, cx).placeholder("例如 Equipment"));
    let list_input = cx.new(|cx| InputState::new(window, cx).placeholder("例如 equipments"));
    let folder_input =
        cx.new(|cx| InputState::new(window, cx).placeholder("例如 核心/装备（可选）"));
    let desc_input = cx.new(|cx| InputState::new(window, cx).placeholder("表说明（可选）"));
    for input in [
        &table_input,
        &row_input,
        &list_input,
        &folder_input,
        &desc_input,
    ] {
        let sub = cx.subscribe(input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(editor) = this.new_table_editor.as_mut() {
                    editor.error = None;
                }
                if let Some(draft) = this.schema_drafts.get_mut(NEW_TABLE_KEY) {
                    draft.error = None;
                }
                cx.notify();
            }
        });
        app._subs.push(sub);
    }

    let editor = NewTableEditorState {
        table_input,
        row_input,
        list_input,
        folder_input,
        desc_input,
        preview_scroll: ScrollHandle::new(),
        scrollbars_visible: true,
        scrollbars_epoch: 0,
        left_width: None,
        error: None,
    };
    app.schema_drafts
        .insert(NEW_TABLE_KEY.to_string(), default_new_table_draft());
    let mut state = TableTabState::new(NEW_TABLE_KEY);
    state.view = MainView::Schema;
    state.new_table = Some(Box::new(editor));
    app.tabs.push(WorkspaceTab::Table(state));
    let index = app.tabs.len() - 1;
    app.restore_tab_state(index, window, cx);
    if let Some(editor) = app.new_table_editor.as_ref() {
        editor
            .table_input
            .update(cx, |state, cx| state.focus(window, cx));
    }
    cx.notify();
}

impl LubanEvoApp {
    /// 显示预览滚动条并在静止两秒后隐藏；拖动期间持续显示，滚动或点击侧边会重新计时。
    pub(crate) fn reveal_new_table_scrollbars(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.new_table_editor.as_mut() else {
            return;
        };
        editor.scrollbars_visible = true;
        editor.scrollbars_epoch = editor.scrollbars_epoch.wrapping_add(1);
        let epoch = editor.scrollbars_epoch;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(NEW_TABLE_SCROLLBAR_IDLE)
                .await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |app, cx| {
                    if let Some(editor) = app.new_table_editor.as_mut()
                        && editor.scrollbars_epoch == epoch
                    {
                        editor.scrollbars_visible = false;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn render_new_table_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let Some(editor) = self.new_table_editor.clone() else {
            return div().into_any_element();
        };
        if !self.schema_drafts.contains_key(NEW_TABLE_KEY) {
            self.schema_drafts
                .insert(NEW_TABLE_KEY.to_string(), default_new_table_draft());
        }
        let draft = self
            .schema_drafts
            .get(NEW_TABLE_KEY)
            .cloned()
            .unwrap_or_else(default_new_table_draft);
        let fields = draft.fields.clone();
        let raw_table = editor.table_input.read(cx).value().trim().to_string();
        let raw_row = editor.row_input.read(cx).value().trim().to_string();
        let raw_list = editor.list_input.read(cx).value().trim().to_string();
        let raw_folder = editor.folder_input.read(cx).value().trim().to_string();
        let raw_desc = editor.desc_input.read(cx).value().trim().to_string();
        let preview_table = EditableTable {
            name: if raw_table.is_empty() {
                "NewConfigTable".to_string()
            } else {
                raw_table
            },
            desc: raw_desc,
            folder: crate::schema::normalize_folder_path(&raw_folder),
            order: None,
            list_field_name: if raw_list.is_empty() {
                "items".to_string()
            } else {
                raw_list
            },
            row_message_name: if raw_row.is_empty() {
                "NewRow".to_string()
            } else {
                raw_row
            },
        };
        let preview_code = render_new_table_preview(&preview_table, &fields);
        let uses_placeholder = editor.table_input.read(cx).value().trim().is_empty()
            || editor.row_input.read(cx).value().trim().is_empty()
            || editor.list_input.read(cx).value().trim().is_empty();

        let viewport_width = f32::from(window.viewport_size().width);
        let content_width = (viewport_width
            - 46.
            - if self.sidebar_open {
                self.sidebar_width
            } else {
                0.
            }
            - 24.)
            .max(760.);
        let (left_width, preview_width) = resolve_new_table_split(content_width, editor.left_width);

        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(icon(IconName::Table2, 15., p.accent_text))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(p.text)
                    .child("新建配置表"),
            )
            .child(schema_tag("表结构", p.accent_soft, p.accent_text))
            .child(schema_tag("未保存", p.warn_soft, p.warn));
        let title_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("new-table-tab-cancel")
                            .ghost()
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_active_tab(window, cx);
                            })),
                    )
                    .child(
                        Button::new("new-table-tab-save")
                            .primary()
                            .small()
                            .icon(IconName::Save)
                            .label("创建配置表")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_new_table_tab(window, cx);
                            })),
                    ),
            );

        let metadata_row = |label: &str, input: Entity<InputState>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .w(px(92.))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(p.text2)
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(px(540.))
                        .child(Input::new(&input).small().w_full()),
                )
        };
        let metadata_content = div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .p_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(p.text2)
                    .child("基础信息"),
            )
            .child(metadata_row("表名", editor.table_input.clone()))
            .child(metadata_row("行结构名", editor.row_input.clone()))
            .child(metadata_row("列表字段名", editor.list_input.clone()))
            .child(metadata_row("所在目录", editor.folder_input.clone()))
            .child(metadata_row("表说明", editor.desc_input.clone()));
        let metadata_panel = div()
            .relative()
            .w_full()
            .flex_none()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.panel)
            .overflow_hidden()
            // 空白底层只承接输入框之外的点击；输入框是后绘制的前景节点，不会刚点中又被清掉焦点。
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.blur(cx);
                        cx.stop_propagation();
                    }),
            )
            .child(metadata_content);

        let fields_row_width = (left_width - 2.).max(320.);
        let fields_panel =
            self.render_schema_fields_panel(NEW_TABLE_KEY, &fields, fields_row_width, p, cx);
        let fields_header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(p.text2)
                    .child(format!("表头字段 · {} 个", fields.len())),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child("拖放整行或 ↑↓ 调整顺序"),
            )
            .child(
                div().ml_auto().child(
                    Button::new("new-table-tab-add-field")
                        .outline()
                        .small()
                        .compact()
                        .icon(IconName::Plus)
                        .label("添加字段")
                        .on_click(cx.listener(|this, _, window, cx| {
                            super::dialog::open_add_field_dialog(this, window, cx);
                        })),
                ),
            );
        let left = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(left_width))
            .flex_none()
            .min_h_0()
            .child(metadata_panel)
            .child(fields_header)
            .child(fields_panel);

        let mut code_rows = div().flex().flex_col().w_auto();
        for (line_no, line) in preview_code.lines().enumerate() {
            let trimmed = line.trim_start();
            let color = if trimmed.starts_with("message ") || trimmed.starts_with("option ") {
                p.text
            } else if trimmed.contains("(luban_evo.") {
                p.text2
            } else {
                p.text
            };
            code_rows = code_rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .flex_none()
                    .min_h(px(19.))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .pr_2()
                            .text_align(TextAlign::Right)
                            .font_family(CODE_FONT)
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("{}", line_no + 1)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .font_family(CODE_FONT)
                            .text_size(px(11.5))
                            .text_color(color)
                            .child(line.to_string()),
                    ),
            );
        }
        // 代码行使用不换行等宽布局；显式给出内容画布尺寸，滚动句柄才能得到真实的横向/纵向溢出范围。
        let (code_content_width, code_content_height) = preview_code_canvas_size(&preview_code);
        code_rows = code_rows
            .w(px(code_content_width))
            .h(px(code_content_height))
            .flex_none();
        let preview_scroll = editor.preview_scroll.clone();
        let scrollbars_visible = editor.scrollbars_visible;
        let code_for_copy = preview_code.clone();
        let right_gutter = if scrollbars_visible {
            div().w(px(NEW_TABLE_SCROLLBAR_GUTTER)).h_full().flex_none()
        } else {
            div()
                .w(px(NEW_TABLE_SCROLLBAR_GUTTER))
                .h_full()
                .flex_none()
                .child(
                    div()
                        .id("new-table-tab-vscroll-hotzone")
                        .occlude()
                        .size_full()
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.accent_soft))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.reveal_new_table_scrollbars(cx)),
                        ),
                )
        };
        let bottom_gutter = if scrollbars_visible {
            div().h(px(NEW_TABLE_SCROLLBAR_GUTTER)).w_full().flex_none()
        } else {
            div()
                .h(px(NEW_TABLE_SCROLLBAR_GUTTER))
                .w_full()
                .flex_none()
                .child(
                    div()
                        .id("new-table-tab-hscroll-hotzone")
                        .occlude()
                        .size_full()
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.accent_soft))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.reveal_new_table_scrollbars(cx)),
                        ),
                )
        };
        let mut pane = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("new-table-tab-proto-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_scroll()
                            .track_scroll(&preview_scroll)
                            .p_3()
                            .child(code_rows)
                            .on_scroll(cx.listener(|this, _, _, cx| {
                                this.reveal_new_table_scrollbars(cx);
                            })),
                    )
                    .child(right_gutter),
            )
            .child(bottom_gutter);
        if scrollbars_visible {
            pane = pane
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .child(
                            Scrollbar::new(&preview_scroll)
                                .id("new-table-tab-proto-vscroll")
                                .axis(ScrollbarAxis::Vertical)
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .child(
                            Scrollbar::new(&preview_scroll)
                                .id("new-table-tab-proto-hscroll")
                                .axis(ScrollbarAxis::Horizontal)
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                );
        }
        let preview = div()
            .flex()
            .flex_col()
            .w(px(preview_width))
            .flex_none()
            .min_h_0()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.sidebar)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .h(px(42.))
                    .px_3()
                    .flex_none()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(icon(IconName::FileCode, 14., p.muted))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(12.))
                                    .text_color(p.text)
                                    .child("PROTO 预览"),
                            )
                            .child(schema_tag("只读", p.header, p.muted)),
                    )
                    .child(
                        Button::new("new-table-tab-copy-proto")
                            .ghost()
                            .small()
                            .compact()
                            .icon(IconName::Copy)
                            .label("复制")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    code_for_copy.clone(),
                                ));
                                this.set_toast(false, "已复制新建表 Proto 预览。".to_string());
                                cx.notify();
                            })),
                    ),
            )
            .child(pane)
            .when(uses_placeholder, |el| {
                el.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex_none()
                        .border_t_1()
                        .border_color(p.border)
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .child("空白名称暂用 NewConfigTable / NewRow / items 占位。"),
                )
            });

        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .px_3()
            .pt_3()
            .pb_2()
            .gap_2()
            .child(title_row);
        let error = editor.error.clone().or(draft.error.clone());
        if let Some(err) = error {
            page = page.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .rounded(px(6.))
                    .bg(p.danger_soft)
                    .border_1()
                    .border_color(p.danger)
                    .px_3()
                    .py_2()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .flex_none()
                    .child(icon(IconName::TriangleAlert, 14., p.danger))
                    .child(div().flex_1().child(err)),
            );
        }
        let split_handle = div()
            .id("new-table-split-handle")
            .relative()
            .w(px(NEW_TABLE_SPLIT_HANDLE_WIDTH))
            .h_full()
            .flex_none()
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |style| style.bg(p.accent_soft))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, _, cx| {
                    this.begin_resize(ResizeTarget::NewTableSplit, left_width, event, cx);
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px((NEW_TABLE_SPLIT_HANDLE_WIDTH - 1.) * 0.5))
                    .top(px(4.))
                    .bottom(px(4.))
                    .w(px(1.))
                    .bg(p.border),
            );
        page.child(
            div()
                .flex()
                .flex_row()
                .items_stretch()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(left)
                .child(split_handle)
                .child(preview),
        )
        .into_any_element()
    }

    pub(crate) fn save_new_table_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.new_table_editor.clone() else {
            return;
        };
        let Some(draft) = self.schema_drafts.get(NEW_TABLE_KEY).cloned() else {
            return;
        };
        let table_name = editor.table_input.read(cx).value().trim().to_string();
        let row_name = editor.row_input.read(cx).value().trim().to_string();
        let list_field = editor.list_input.read(cx).value().trim().to_string();
        let folder_value = editor.folder_input.read(cx).value().to_string();
        let folder = crate::schema::normalize_folder_path(&folder_value);
        let desc = editor.desc_input.read(cx).value().trim().to_string();
        let fields = draft.fields.clone();
        let field_count = fields.len();

        let mut result: anyhow::Result<String> = Ok(String::new());
        let attempt: anyhow::Result<()> = (|| {
            if table_name.is_empty() {
                anyhow::bail!("请填写表名，例如 EquipmentTable");
            }
            if row_name.is_empty() {
                anyhow::bail!("请填写行结构名，例如 Equipment");
            }
            if list_field.is_empty() {
                anyhow::bail!("请填写列表字段名，例如 equipments");
            }
            if fields.is_empty() {
                anyhow::bail!("请至少保留一个主键字段");
            }
            let pk_fields: Vec<&EditableField> = fields.iter().filter(|f| f.primary_key).collect();
            if pk_fields.len() != 1 {
                anyhow::bail!("表必须且只能有一个主键字段");
            }
            let pk_name = pk_fields[0].name.clone();
            let table = EditableTable {
                name: table_name.clone(),
                desc,
                folder,
                order: None,
                list_field_name: list_field,
                row_message_name: row_name,
            };
            let mut workspace = self.workspace.clone();
            workspace.add_table(table, fields.clone())?;
            self.persist_workspace(workspace, true)?;
            result = Ok(pk_name);
            Ok(())
        })();

        if let Err(err) = attempt {
            let message = format!("{err:#}");
            if let Some(editor) = self.new_table_editor.as_mut() {
                editor.error = Some(message.clone());
            }
            if let Some(draft) = self.schema_drafts.get_mut(NEW_TABLE_KEY) {
                draft.error = Some(message.clone());
            }
            // 失败回滚后的 after_schema_changed 会暂时把活动表切到首个真实表；恢复新表标签上下文。
            self.active_table = Some(NEW_TABLE_KEY.to_string());
            self.view = MainView::Schema;
            if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) {
                state.table = NEW_TABLE_KEY.to_string();
                state.view = MainView::Schema;
            }
            cx.notify();
            return;
        }

        let pk_name = result.unwrap_or_default();
        let index = self.active_tab;
        if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(index) {
            *state = TableTabState::new(table_name.clone());
        }
        self.schema_drafts.remove(NEW_TABLE_KEY);
        self.new_table_editor = None;
        self.restore_tab_state(index, window, cx);
        self.locate_sidebar_table(&table_name);
        self.set_toast(
            false,
            format!("已创建配置表 {table_name}（{field_count} 个字段，主键 {pk_name}）。"),
        );
        cx.notify();
    }
}

fn schema_tag(label: &str, bg: Hsla, fg: Hsla) -> AnyElement {
    div()
        .px_2()
        .py(px(2.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(10.5))
        .child(label.to_string())
        .into_any_element()
}

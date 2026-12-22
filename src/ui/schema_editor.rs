//! 表结构页的草稿状态：字段修改、删除、添加与拖拽排序只改这里，
//! 直到用户点「保存」才通过 `replace_table_fields` 真正写入 proto 与 SQLite。

use gpui_kit::*;

use crate::proto_writer::{EditableField, ProtoWorkspace};

use super::app::{LubanEvoApp, MainView, WorkspaceDbMigration};
use super::components::{CODE_FONT, active_palette};

#[derive(Debug, Clone)]
pub(crate) struct TableSchemaDraft {
    pub original_fields: Vec<EditableField>,
    pub fields: Vec<EditableField>,
    pub error: Option<String>,
}

impl TableSchemaDraft {
    pub fn from_workspace(workspace: &ProtoWorkspace, table_name: &str) -> Option<Self> {
        let table = workspace.tables.iter().find(|t| t.name == table_name)?;
        let message = workspace
            .messages
            .iter()
            .find(|message| message.name == table.row_message_name)?;
        Some(Self {
            original_fields: message.fields.clone(),
            fields: message.fields.clone(),
            error: None,
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.fields != self.original_fields
    }

    pub fn reset(&mut self) {
        self.fields = self.original_fields.clone();
        self.error = None;
    }

    /// 表说明 / 导出端等元数据变更只改 proto 字段属性，不应让已打开的草稿判废。
    /// 以字段编号做三方合并：未改动的字段取新底稿；用户改过其它属性时仍跟随新导出端；
    /// 用户明确改过的导出端保留草稿值。最后把底稿推进到最新已保存状态。
    pub fn rebase_metadata(&mut self, fresh: &TableSchemaDraft) {
        let old_by_number: std::collections::BTreeMap<u32, &EditableField> = self
            .original_fields
            .iter()
            .map(|field| (field.number, field))
            .collect();
        let new_by_number: std::collections::BTreeMap<u32, &EditableField> = fresh
            .original_fields
            .iter()
            .map(|field| (field.number, field))
            .collect();
        for field in &mut self.fields {
            let (Some(old), Some(new)) = (
                old_by_number.get(&field.number),
                new_by_number.get(&field.number),
            ) else {
                continue;
            };
            if field == *old {
                *field = (*new).clone();
            } else if field.export == old.export {
                field.export = new.export;
            }
        }
        self.original_fields = fresh.original_fields.clone();
    }

    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }

    pub fn next_field_number(&self) -> u32 {
        self.fields
            .iter()
            .map(|field| field.number)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// `insert_at` 是移除被拖字段前在 `fields` 中的插入位置（0..=len）。
    /// 返回 false 表示位置没有实际变化。
    pub fn move_field(&mut self, from: usize, insert_at: usize) -> bool {
        if from >= self.fields.len() || insert_at > self.fields.len() {
            return false;
        }
        let target = if insert_at > from {
            insert_at - 1
        } else {
            insert_at
        };
        if target == from {
            return false;
        }
        let mut next = self.fields.clone();
        let field = next.remove(from);
        next.insert(target, field);
        self.fields = next;
        self.error = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::TableSchemaDraft;
    use crate::proto_writer::{EditableField, EditableFieldType};
    use crate::schema::{ExportTarget, ScalarType};

    fn draft(names: &[&str]) -> TableSchemaDraft {
        let fields = names
            .iter()
            .enumerate()
            .map(|(idx, name)| EditableField {
                name: (*name).to_string(),
                number: idx as u32 + 1,
                primary_key: idx == 0,
                auto_increment: false,
                auto_increment_start: None,
                index: false,
                export: ExportTarget::Both,
                desc: String::new(),
                field_type: EditableFieldType::Scalar(ScalarType::Int32),
            })
            .collect::<Vec<_>>();
        TableSchemaDraft {
            original_fields: fields.clone(),
            fields,
            error: None,
        }
    }

    fn names(draft: &TableSchemaDraft) -> Vec<&str> {
        draft
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect()
    }

    #[test]
    fn move_field_maps_drag_insert_position_around_removed_index() {
        let mut d = draft(&["a", "b", "c", "d"]);
        assert!(d.move_field(3, 0));
        assert_eq!(names(&d), vec!["d", "a", "b", "c"]);
        assert!(d.is_dirty());

        let mut d = draft(&["a", "b", "c", "d"]);
        assert!(d.move_field(0, 2));
        assert_eq!(names(&d), vec!["b", "a", "c", "d"]);

        let mut d = draft(&["a", "b", "c", "d"]);
        assert!(d.move_field(0, 4));
        assert_eq!(names(&d), vec!["b", "c", "d", "a"]);
    }

    #[test]
    fn move_field_ignores_noop_and_invalid_positions() {
        let mut d = draft(&["a", "b", "c"]);
        assert!(!d.move_field(1, 1));
        assert!(!d.move_field(1, 2));
        assert!(!d.move_field(9, 0));
        assert!(!d.move_field(0, 9));
        assert!(!d.is_dirty());
        d.reset();
        assert_eq!(names(&d), vec!["a", "b", "c"]);
    }

    #[test]
    fn metadata_rebase_preserves_pending_fields_and_adopts_new_export() {
        let mut d = draft(&["a", "b"]);
        d.fields[1].name = "renamed".to_string();

        let mut fresh = draft(&["a", "b"]);
        fresh.original_fields[0].export = ExportTarget::Server;
        fresh.fields[0].export = ExportTarget::Server;
        fresh.original_fields[1].export = ExportTarget::Client;
        fresh.fields[1].export = ExportTarget::Client;

        d.rebase_metadata(&fresh);
        assert_eq!(d.original_fields, fresh.original_fields);
        assert_eq!(d.fields[0].export, ExportTarget::Server);
        assert_eq!(d.fields[1].name, "renamed");
        assert_eq!(d.fields[1].export, ExportTarget::Client);
        assert!(d.is_dirty());

        let mut explicit_export = draft(&["a", "b"]);
        explicit_export.fields[0].export = ExportTarget::Client;
        explicit_export.rebase_metadata(&fresh);
        assert_eq!(explicit_export.fields[0].export, ExportTarget::Client);
        assert!(explicit_export.is_dirty());

        let mut untouched = draft(&["a", "b"]);
        untouched.rebase_metadata(&fresh);
        assert!(!untouched.is_dirty());
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SchemaFieldDragPayload {
    pub from: usize,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SchemaFieldDrop {
    pub insert_at: usize,
}

pub(crate) struct SchemaFieldDragPreview {
    pub label: String,
    pub offset: Point<Pixels>,
}

impl Render for SchemaFieldDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette();
        div()
            .pl(self.offset.x + px(14.))
            .pt(self.offset.y + px(12.))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.accent)
                    .text_color(p.text)
                    .text_size(px(12.))
                    .font_family(CODE_FONT)
                    .shadow(vec![BoxShadow {
                        color: hsla(0.0, 0.0, 0.0, if p.dark { 0.38 } else { 0.16 }),
                        offset: point(px(0.), px(5.)),
                        blur_radius: px(16.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(self.label.clone()),
            )
    }
}

impl LubanEvoApp {
    /// 在工作区 / Schema 变化后同步草稿：底稿未变的草稿保留，底稿已变化（保存成功或被其他入口修改）
    /// 的草稿重置为最新字段，已不存在的表丢弃草稿。
    pub(crate) fn sync_schema_drafts(&mut self) {
        let names: Vec<String> = self.schema_drafts.keys().cloned().collect();
        let mut next = std::collections::BTreeMap::new();
        for table_name in names {
            let Some(fresh) = TableSchemaDraft::from_workspace(&self.workspace, &table_name) else {
                continue;
            };
            let keep_pending = self
                .schema_drafts
                .get(&table_name)
                .is_some_and(|draft| draft.original_fields == fresh.original_fields);
            if keep_pending {
                if let Some(existing) = self.schema_drafts.remove(&table_name) {
                    next.insert(table_name, existing);
                }
            } else {
                next.insert(table_name, fresh);
            }
        }
        self.schema_drafts = next;
    }

    pub(crate) fn ensure_schema_draft(&mut self, table_name: &str) {
        let Some(fresh) = TableSchemaDraft::from_workspace(&self.workspace, table_name) else {
            self.schema_drafts.remove(table_name);
            return;
        };
        let keep_pending = self
            .schema_drafts
            .get(table_name)
            .is_some_and(|draft| draft.original_fields == fresh.original_fields);
        if !keep_pending {
            self.schema_drafts.insert(table_name.to_string(), fresh);
        }
    }

    /// 元数据-only 保存成功后刷新草稿底稿，保留未保存的字段编辑。
    pub(crate) fn rebase_schema_drafts_after_metadata(&mut self) {
        let table_names = self.schema_drafts.keys().cloned().collect::<Vec<_>>();
        for table_name in table_names {
            let Some(fresh) = TableSchemaDraft::from_workspace(&self.workspace, &table_name) else {
                continue;
            };
            if let Some(draft) = self.schema_drafts.get_mut(&table_name) {
                draft.rebase_metadata(&fresh);
            }
        }
    }

    pub(crate) fn open_table_structure(
        &mut self,
        table_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.catalog.find_table(table_name).is_none() {
            return;
        }
        if !self.flush_pending_edits(cx) {
            return;
        }
        if !self.open_table_tab(table_name, window, cx) {
            return;
        }
        self.view = MainView::Schema;
        self.active_table = Some(table_name.to_string());
        if let Some(super::tabs::WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) {
            state.view = MainView::Schema;
        }
        self.ensure_schema_draft(table_name);
        self.editing = None;
        self.overlay = None;
        self.dialog = None;
        self.context_menu = None;
        self.folder_context_menu = None;
        self.table_desc_edit = None;
        self.search.open = false;
        self.schema_field_drop = None;
        cx.notify();
    }

    pub(crate) fn discard_schema_draft(&mut self, table_name: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.schema_drafts.get_mut(table_name) {
            draft.reset();
        }
        self.schema_field_drop = None;
        cx.notify();
    }

    pub(crate) fn save_schema_draft(&mut self, cx: &mut Context<Self>) {
        let Some(table_name) = self.active_table.clone() else {
            return;
        };
        let Some(draft) = self.schema_drafts.get(&table_name) else {
            return;
        };
        if !draft.is_dirty() {
            return;
        }
        let fields = draft.fields.clone();
        let mut workspace = self.workspace.clone();
        let result: anyhow::Result<()> = (|| {
            workspace.replace_table_fields(&table_name, fields)?;
            self.persist_workspace_with_migration(
                workspace,
                WorkspaceDbMigration::RebuildTable {
                    table_name: table_name.clone(),
                },
            )
        })();
        match result {
            Ok(()) => {
                self.schema_field_drop = None;
                self.set_toast(false, format!("已保存 {table_name} 的表结构"));
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if let Some(draft) = self.schema_drafts.get_mut(&table_name) {
                    draft.error = Some(msg.clone());
                }
                self.set_toast(true, format!("保存表结构失败：{msg}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn reorder_schema_draft_field(
        &mut self,
        table_name: &str,
        from: usize,
        insert_at: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self
            .schema_drafts
            .get_mut(table_name)
            .is_some_and(|draft| draft.move_field(from, insert_at));
        self.schema_field_drop = None;
        if changed {
            if let Some(draft) = self.schema_drafts.get_mut(table_name) {
                draft.error = None;
            }
            cx.notify();
        }
        changed
    }

    pub(crate) fn finish_schema_field_drag(
        &mut self,
        payload: &SchemaFieldDragPayload,
        cx: &mut Context<Self>,
    ) {
        let Some(drop) = self.schema_field_drop.take() else {
            return;
        };
        let Some(table_name) = self.active_table.clone() else {
            return;
        };
        self.reorder_schema_draft_field(&table_name, payload.from, drop.insert_at, cx);
    }
}

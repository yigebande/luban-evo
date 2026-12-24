//! 表结构页的草稿状态：字段修改、删除、添加与拖拽排序只改这里，
//! 直到用户点「保存」才通过 `replace_table_fields` 真正写入 proto 与 SQLite。

use gpui_kit::component::Sizable;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::proto_writer::{EditableField, ProtoWorkspace};

use super::app::{LubanEvoApp, MainView, WorkspaceDbMigration};
use super::components::{CODE_FONT, active_palette};
use super::new_table::{NEW_TABLE_KEY, default_new_table_draft};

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

    #[test]
    fn changed_row_offsets_start_moved_rows_at_their_previous_slots() {
        // 把 a 从 0 拖到 2：顺序变成 b、c、a；b/c 各上移一行，a 下移两行。
        let offsets = super::changed_row_offsets(&[1, 2, 3, 4], &[2, 3, 1, 4], 56.);
        assert_eq!(offsets.len(), 3);
        assert!(offsets.contains(&(1, -112.)));
        assert!(offsets.contains(&(2, 56.)));
        assert!(offsets.contains(&(3, 56.)));
        assert!(!offsets.iter().any(|(number, _)| *number == 4));

        // 顺序未变时没有动画。
        assert!(super::changed_row_offsets(&[1, 2, 3], &[1, 2, 3], 56.).is_empty());
    }

    #[test]
    fn action_column_shrinks_only_when_text_actions_would_force_row_simplification() {
        assert_eq!(
            super::schema_action_column_width(520., 210.),
            super::SCHEMA_ACTION_COLUMN_WIDTH
        );
        assert_eq!(
            super::schema_action_column_width(500., 210.),
            super::SCHEMA_COMPACT_ACTION_COLUMN_WIDTH
        );
        assert_eq!(super::schema_field_content_width(520., 204.), 216.);
        assert_eq!(super::schema_field_content_width(358., 116.), 142.);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SchemaFieldDragPayload {
    pub field: EditableField,
    /// 拖动开始时的序号，用于整行浮层的左侧徽标。
    pub ordinal: usize,
    /// 真实字段行宽度（窗口逻辑像素），浮层与真实行等宽以便无缝“接管”这一行。
    pub width: f32,
    /// 当前面板统一采用的操作列宽度，浮层据此保持与真实行相同的列对齐。
    pub action_column_width: f32,
}

/// 换位前后每个发生位移的字段：(字段编号, 起始纵向偏移)。
/// 偏移 =（旧索引 − 新索引）× 行高；叠在已换位的新槽位上即回到旧位置，动画再把 `top` 归零。
fn changed_row_offsets(before: &[u32], after: &[u32], row_height: f32) -> Vec<(u32, f32)> {
    let mut offsets = Vec::new();
    for (new_index, number) in after.iter().enumerate() {
        let Some(old_index) = before.iter().position(|candidate| candidate == number) else {
            continue;
        };
        if old_index == new_index {
            continue;
        }
        offsets.push((*number, (old_index as f32 - new_index as f32) * row_height));
    }
    offsets
}

/// 当前正在拖动的字段。插入位置不在这里：跨过行中线就立即重排草稿，
/// 因此草稿顺序本身就是实时预览，松手时不需要再做一次移动。
pub(crate) struct SchemaFieldDragState {
    pub field_number: u32,
}

/// 换位后的滑动动画：`seq` 每次换位递增以重新播放，`from` 为相对新槽位的起始纵向偏移。
#[derive(Debug, Clone, Copy)]
pub(crate) struct SchemaRowMotion {
    pub seq: u64,
    pub from: f32,
}

/// 表结构字段行的固定高度；换位滑动距离 = 行号差 × 该高度，必须与真实布局一致。
pub(crate) const SCHEMA_ROW_HEIGHT: f32 = 56.;
/// 表结构右侧操作列宽：两个 26px 排序按钮 + 64px 编辑 + 76px 删除 + 3×4px 间距。
pub(crate) const SCHEMA_ACTION_COLUMN_WIDTH: f32 = 204.;
/// 窄宽紧凑态的操作列只保留四个 26px 图标按钮与三个 4px 间距。
pub(crate) const SCHEMA_COMPACT_ACTION_COLUMN_WIDTH: f32 = 116.;
/// 面板边框 2px + 行左右内边距 24px + 两处列间距 24px + 顺序列 50px。
const SCHEMA_ROW_FIXED_CHROME_WIDTH: f32 = 100.;
const SCHEMA_TOP_ITEM_GAP: f32 = 8.;
const SCHEMA_BADGE_GAP: f32 = 4.;
const SCHEMA_TAG_HORIZONTAL_PADDING: f32 = 16.;
/// 为字体度量和分数像素取整留出少量余量，避免临界宽度恰好折行。
const SCHEMA_FULL_LAYOUT_SAFETY_MARGIN: f32 = 8.;

fn measure_schema_text(window: &Window, text: &str, size: f32, weight: FontWeight) -> f32 {
    let mut font = font(CODE_FONT);
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    f32::from(
        window
            .text_system()
            .layout_line(text, px(size), &[run], None)
            .width,
    )
}

/// 按该字段自己的名称、类型、编号与徽标测量完整摘要行所需宽度。
/// 说明位于第二行并允许单行省略，不参与“是否切到仅名称”的行级判定。
pub(crate) fn schema_field_full_metadata_width(window: &Window, field: &EditableField) -> f32 {
    let name = measure_schema_text(window, &field.name, 12.5, FontWeight::SEMIBOLD);
    let type_name = super::field_form::describe_editable_type(&field.field_type);
    let type_width = measure_schema_text(window, &type_name, 11., FontWeight::NORMAL);
    let tag = format!("#{}", field.number);
    let tag_width = measure_schema_text(window, &tag, 10.5, FontWeight::NORMAL);

    let mut badge_width = 0.;
    let mut badge_count = 0usize;
    if field.primary_key {
        let label = if field.auto_increment {
            "PK · 自增"
        } else {
            "PK"
        };
        badge_width += measure_schema_text(window, label, 10.5, FontWeight::NORMAL)
            + SCHEMA_TAG_HORIZONTAL_PADDING;
        badge_count += 1;
        if field.auto_increment {
            let start = field.auto_increment_start.unwrap_or(1);
            if start > 1 {
                let label = format!("起点 {start}");
                badge_width += measure_schema_text(window, &label, 10.5, FontWeight::NORMAL)
                    + SCHEMA_TAG_HORIZONTAL_PADDING;
                badge_count += 1;
            }
        }
    }
    if field.index {
        badge_width += measure_schema_text(window, "索引", 10.5, FontWeight::NORMAL)
            + SCHEMA_TAG_HORIZONTAL_PADDING;
        badge_count += 1;
    }
    if field.export == crate::schema::ExportTarget::Both {
        badge_width += measure_schema_text(window, "导出 c,s", 10., FontWeight::NORMAL);
    } else {
        badge_width += measure_schema_text(window, field.export.as_str(), 10.5, FontWeight::NORMAL)
            + SCHEMA_TAG_HORIZONTAL_PADDING;
    }
    badge_count += 1;
    badge_width += SCHEMA_BADGE_GAP * badge_count.saturating_sub(1) as f32;

    // 摘要行固定为字段名、类型、#tag、徽标四项，三项间距共 3×8px。
    name + type_width + tag_width + SCHEMA_TOP_ITEM_GAP * 3. + badge_width
}

/// 某一行保留完整摘要所需的最小正文宽度（含字体取整余量）。
pub(crate) fn schema_field_full_row_requirement(window: &Window, field: &EditableField) -> f32 {
    schema_field_full_metadata_width(window, field) + SCHEMA_FULL_LAYOUT_SAFETY_MARGIN
}

/// 只有所有行都能带着文字操作按钮完整显示时才使用 204px 操作列；
/// 否则整列统一缩为 116px 图标操作，先释放正文空间，再逐行决定是否简化。
pub(crate) fn schema_action_column_width(row_width: f32, max_row_requirement: f32) -> f32 {
    let text_action_required =
        SCHEMA_ROW_FIXED_CHROME_WIDTH + SCHEMA_ACTION_COLUMN_WIDTH + max_row_requirement;
    if row_width + 0.5 >= text_action_required {
        SCHEMA_ACTION_COLUMN_WIDTH
    } else {
        SCHEMA_COMPACT_ACTION_COLUMN_WIDTH
    }
}

pub(crate) fn schema_field_content_width(row_width: f32, action_column_width: f32) -> f32 {
    (row_width - SCHEMA_ROW_FIXED_CHROME_WIDTH - action_column_width).max(0.)
}

pub(crate) fn schema_field_uses_full_layout(
    window: &Window,
    field: &EditableField,
    row_width: f32,
    action_column_width: f32,
) -> bool {
    schema_field_full_row_requirement(window, field)
        <= schema_field_content_width(row_width, action_column_width) + 0.5
}

pub(crate) struct SchemaFieldDragPreview {
    pub field: EditableField,
    pub ordinal: usize,
    pub width: f32,
    pub action_column_width: f32,
}

impl Render for SchemaFieldDragPreview {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette();
        let field = &self.field;
        let action_width = self.action_column_width;
        let name = div()
            .font_family(CODE_FONT)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(12.5))
            .text_color(p.text)
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(field.name.clone());

        let content = if schema_field_uses_full_layout(window, field, self.width, action_width) {
            let mut badges = div().flex().flex_row().items_center().flex_wrap().gap_1();
            if field.primary_key {
                badges = badges.child(schema_tag(
                    if field.auto_increment {
                        "PK · 自增"
                    } else {
                        "PK"
                    },
                    p.accent_soft,
                    p.accent_text,
                ));
            }
            if field.index {
                badges = badges.child(schema_tag("索引", p.header, p.text2));
            }
            if field.export == crate::schema::ExportTarget::Both {
                badges = badges.child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .child("导出 c,s"),
                );
            } else {
                let (bg, fg) = super::app::export_colors(&p, field.export);
                badges = badges.child(schema_tag(field.export.as_str(), bg, fg));
            }

            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(name)
                        .child(
                            div()
                                .font_family(CODE_FONT)
                                .text_size(px(11.))
                                .text_color(p.text2)
                                .child(super::field_form::describe_editable_type(
                                    &field.field_type,
                                )),
                        )
                        .child(
                            div()
                                .font_family(CODE_FONT)
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .child(format!("#{}", field.number)),
                        )
                        .child(badges),
                )
                .when(!field.desc.is_empty(), |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .text_color(p.muted)
                            .text_size(px(11.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(field.desc.clone()),
                    )
                })
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w_0()
                .child(name)
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .w(px(self.width))
            .h(px(SCHEMA_ROW_HEIGHT))
            .px_3()
            .rounded(px(6.))
            .bg(p.panel)
            .border_1()
            .border_color(p.accent)
            .shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if p.dark { 0.42 } else { 0.18 }),
                offset: point(px(0.), px(6.)),
                blur_radius: px(20.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .w(px(50.))
                    .flex_none()
                    .child(
                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::GripVertical)
                            .with_size(px(13.))
                            .text_color(p.muted),
                    )
                    .child(ordinal_badge(self.ordinal, &p)),
            )
            .child(content)
            // 为操作列占位，保证浮层中段文字与真实行逐列对齐。
            .child(div().w(px(action_width)).flex_none())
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

fn ordinal_badge(index: usize, p: &super::app::Palette) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.))
        .h(px(22.))
        .rounded(px(5.))
        .bg(p.header)
        .border_1()
        .border_color(p.border)
        .font_family(CODE_FONT)
        .text_size(px(10.5))
        .text_color(p.muted)
        .child(index.to_string())
        .into_any_element()
}

impl LubanEvoApp {
    /// 在工作区 / Schema 变化后同步草稿：底稿未变的草稿保留，底稿已变化（保存成功或被其他入口修改）
    /// 的草稿重置为最新字段，已不存在的表丢弃草稿。
    pub(crate) fn sync_schema_drafts(&mut self) {
        let names: Vec<String> = self.schema_drafts.keys().cloned().collect();
        let mut next = std::collections::BTreeMap::new();
        for table_name in names {
            if table_name == NEW_TABLE_KEY {
                if let Some(existing) = self.schema_drafts.remove(&table_name) {
                    next.insert(table_name, existing);
                }
                continue;
            }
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
        if table_name == NEW_TABLE_KEY {
            self.schema_drafts
                .entry(table_name.to_string())
                .or_insert_with(default_new_table_draft);
            return;
        }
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
        self.grid_context_menu = None;
        self.folder_context_menu = None;
        self.table_desc_edit = None;
        self.search.open = false;
        self.schema_field_drag = None;
        self.schema_row_motions.clear();
        cx.notify();
    }

    pub(crate) fn discard_schema_draft(&mut self, table_name: &str, cx: &mut Context<Self>) {
        if table_name == NEW_TABLE_KEY {
            self.schema_drafts
                .insert(table_name.to_string(), default_new_table_draft());
        } else if let Some(draft) = self.schema_drafts.get_mut(table_name) {
            draft.reset();
        }
        self.schema_field_drag = None;
        self.schema_row_motions.clear();
        cx.notify();
    }

    pub(crate) fn save_schema_draft(&mut self, cx: &mut Context<Self>) {
        let Some(table_name) = self.active_table.clone() else {
            return;
        };
        if table_name == NEW_TABLE_KEY {
            return;
        }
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
                self.schema_field_drag = None;
                self.schema_row_motions.clear();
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

    /// `insert_at` 是移除被拖字段前在 `fields` 中的插入位置（0..=len）。
    /// 实际发生换位时为移动的行记录滑动动画的起始偏移。
    pub(crate) fn reorder_schema_draft_field(
        &mut self,
        table_name: &str,
        from: usize,
        insert_at: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let before: Vec<u32>;
        let after: Vec<u32>;
        {
            let Some(draft) = self.schema_drafts.get_mut(table_name) else {
                return false;
            };
            before = draft.fields.iter().map(|field| field.number).collect();
            if !draft.move_field(from, insert_at) {
                return false;
            }
            draft.error = None;
            after = draft.fields.iter().map(|field| field.number).collect();
        }
        for (number, from) in changed_row_offsets(&before, &after, SCHEMA_ROW_HEIGHT) {
            self.schema_row_motion_seq = self.schema_row_motion_seq.wrapping_add(1);
            self.schema_row_motions.insert(
                number,
                SchemaRowMotion {
                    seq: self.schema_row_motion_seq,
                    from,
                },
            );
        }
        cx.notify();
        true
    }

    /// 拖动经过某一行：指针跨过该行中线就立即重排草稿，字段行随鼠标实时换位。
    pub(crate) fn drag_schema_field_over_row(
        &mut self,
        payload: &SchemaFieldDragPayload,
        hovered_index: usize,
        insert_after: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .schema_field_drag
            .as_ref()
            .is_none_or(|drag| drag.field_number != payload.field.number)
        {
            // 新一次拖动开始：清掉上一次残留的动画偏移。
            self.schema_row_motions.clear();
            self.schema_field_drag = Some(SchemaFieldDragState {
                field_number: payload.field.number,
            });
            cx.notify();
        }
        let Some(table_name) = self.active_table.clone() else {
            return;
        };
        let Some(draft) = self.schema_drafts.get(&table_name) else {
            return;
        };
        let Some(from) = draft
            .fields
            .iter()
            .position(|field| field.number == payload.field.number)
        else {
            return;
        };
        let insert_at = hovered_index + usize::from(insert_after);
        let target = if insert_at > from {
            insert_at - 1
        } else {
            insert_at
        };
        if target == from {
            return;
        }
        self.reorder_schema_draft_field(&table_name, from, insert_at, cx);
    }

    /// 松手：实时重排已经写进草稿，这里只结束拖动状态并停止占位行的淡化。
    pub(crate) fn finish_schema_field_drag(
        &mut self,
        _payload: &SchemaFieldDragPayload,
        cx: &mut Context<Self>,
    ) {
        if self.schema_field_drag.take().is_some() {
            cx.notify();
        }
    }
}

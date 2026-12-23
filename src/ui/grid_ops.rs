//! 数据网格的稀疏槽位、范围选择、内部剪贴板与行移动操作。

use gpui_kit::assets::IconName;
use gpui_kit::*;
use serde_json::{Value as JsonValue, json};

use crate::schema::TableSchema;
use crate::storage::LeafKind;

use super::app::LubanEvoApp;
use super::components::{CODE_FONT, active_palette, icon};
use super::field_form::default_scalar_json;
use super::table_view::{
    GridColumn, GridKind, UndoEntry, get_json_path, json_val_plain, row_pk_display, set_json_path,
};

pub const GRID_ROW_HEIGHT: f32 = 32.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridCellPos {
    pub slot: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridSelectionMode {
    Cells,
    Rows,
}

#[derive(Debug, Clone)]
pub struct GridSelection {
    pub anchor: GridCellPos,
    pub focus: GridCellPos,
    pub mode: GridSelectionMode,
}

impl GridSelection {
    pub fn row_bounds(&self) -> (usize, usize) {
        (
            self.anchor.slot.min(self.focus.slot),
            self.anchor.slot.max(self.focus.slot),
        )
    }

    pub fn column_bounds(&self) -> (usize, usize) {
        (
            self.anchor.column.min(self.focus.column),
            self.anchor.column.max(self.focus.column),
        )
    }

    pub fn contains_cell(&self, slot: usize, column: usize) -> bool {
        let (row0, row1) = self.row_bounds();
        if slot < row0 || slot > row1 {
            return false;
        }
        match self.mode {
            GridSelectionMode::Rows => true,
            GridSelectionMode::Cells => {
                let (col0, col1) = self.column_bounds();
                column >= col0 && column <= col1
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum GridSlot {
    Row { row_index: usize, order: i64 },
    Blank { order: i64 },
}

impl GridSlot {
    pub fn order(&self) -> i64 {
        match self {
            Self::Row { order, .. } | Self::Blank { order } => *order,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GridRangeDragPayload {
    pub anchor: GridCellPos,
    pub mode: GridSelectionMode,
}

#[derive(Debug, Clone)]
pub struct GridRowDragPayload {
    pub pk: String,
    pub from_slot: usize,
}

pub struct GridRowDragPreview {
    pub pk: String,
}

impl Render for GridRowDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette();
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(28.))
            .px_3()
            .rounded(px(6.))
            .bg(p.panel)
            .border_1()
            .border_color(p.accent)
            .shadow(super::components::popover_shadow(&p))
            .font_family(CODE_FONT)
            .text_size(px(11.5))
            .text_color(p.accent_text)
            .child(icon(IconName::GripVertical, 12., p.accent_text))
            .child(format!("移动行 #{}", self.pk))
    }
}

pub struct GridRangeDragPreview {
    pub label: String,
}

impl Render for GridRangeDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette();
        div()
            .h(px(24.))
            .px_2()
            .flex()
            .items_center()
            .rounded(px(5.))
            .bg(p.accent_soft)
            .border_1()
            .border_color(p.accent)
            .text_size(px(10.5))
            .text_color(p.accent_text)
            .child(self.label.clone())
    }
}

#[derive(Debug, Clone)]
pub struct ClipCell {
    pub path: Vec<String>,
    pub value: JsonValue,
}

#[derive(Debug, Clone)]
pub enum GridClipboard {
    Rows {
        table: String,
        rows: Vec<JsonValue>,
        cut: bool,
    },
    Cells {
        table: String,
        cells: Vec<Vec<ClipCell>>,
        cut: bool,
    },
}

impl GridClipboard {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rows { cut: true, .. } => "已剪切行",
            Self::Rows { cut: false, .. } => "已复制行",
            Self::Cells { cut: true, .. } => "已剪切单元格",
            Self::Cells { cut: false, .. } => "已复制单元格",
        }
    }
}

fn tsv_cell(value: &JsonValue) -> String {
    let raw = match value {
        JsonValue::String(text) => text.clone(),
        JsonValue::Null => String::new(),
        other => json_val_plain(other),
    };
    if raw.contains(['\t', '\n', '\r']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw
    }
}

impl LubanEvoApp {
    pub(crate) fn activate_blank_grid_cell(
        &mut self,
        slot: usize,
        column: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        if !table.primary_key_auto_increment {
            self.set_toast(
                true,
                "该表使用手动主键；请用「新增行」填写主键，或直接粘贴复制的行 / 单元格。",
            );
            cx.notify();
            return;
        }
        let order = self.grid_slot_order(slot);
        let row = match self.build_default_row(&table, None) {
            Ok(row) => row,
            Err(err) => {
                self.set_toast(true, format!("新增行失败：{err:#}"));
                cx.notify();
                return;
            }
        };
        match self
            .db
            .upsert_row_at(&self.catalog, &table.name, &row, Some(order))
        {
            Ok(pk_json) => {
                let pk = json_val_plain(&pk_json);
                let mut stored = row;
                if let Some(obj) = stored.as_object_mut() {
                    obj.insert(table.primary_key_field.clone(), pk_json);
                }
                self.undo.push(UndoEntry::Insert {
                    table_name: table.name.clone(),
                    pk: pk.clone(),
                    row: stored,
                    order,
                    label: format!("空槽新增行 #{pk}"),
                });
                self.selected_pk = Some(pk.clone());
                self.reload_table();
                if let Some(new_slot) = self.grid_slots.iter().position(|item| matches!(item, GridSlot::Row { row_index, .. } if self.all_rows.get(*row_index).is_some_and(|row| row_pk_display(&table, row) == pk))) {
                    self.grid_selection = Some(GridSelection {
                        anchor: GridCellPos { slot: new_slot, column },
                        focus: GridCellPos { slot: new_slot, column },
                        mode: GridSelectionMode::Cells,
                    });
                }
                self.inspector_open = true;
                self.set_toast(false, format!("已在空槽新增行 #{pk}。"));
            }
            Err(err) => self.set_toast(true, format!("新增行失败：{err:#}")),
        }
        cx.notify();
    }

    pub(crate) fn grid_slot_at(&self, index: usize) -> GridSlot {
        if let Some(slot) = self.grid_slots.get(index) {
            return slot.clone();
        }
        GridSlot::Blank {
            order: self.next_append_order + (index.saturating_sub(self.grid_slots.len())) as i64,
        }
    }

    pub(crate) fn grid_slot_row(&self, index: usize) -> Option<&JsonValue> {
        match self.grid_slots.get(index)? {
            GridSlot::Row { row_index, .. } => self.all_rows.get(*row_index),
            GridSlot::Blank { .. } => None,
        }
    }

    pub(crate) fn grid_slot_order(&self, index: usize) -> i64 {
        self.grid_slot_at(index).order()
    }

    fn selection_is_valid(&self) -> bool {
        self.grid_selection.is_some() && !self.grid_columns.is_empty()
    }

    pub(crate) fn click_grid_cell(
        &mut self,
        slot: usize,
        column: usize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        if self.grid_columns.is_empty() {
            return;
        }
        let pos = GridCellPos { slot, column };
        let selection = if extend && self.selection_is_valid() {
            let mut selection = self.grid_selection.clone().unwrap();
            selection.mode = GridSelectionMode::Cells;
            selection.focus = pos;
            selection
        } else {
            GridSelection {
                anchor: pos,
                focus: pos,
                mode: GridSelectionMode::Cells,
            }
        };
        self.grid_selection = Some(selection);
        let Some(table) = self.active_table_schema() else {
            return;
        };
        match self.grid_slot_row(slot) {
            Some(row) => {
                let pk = row_pk_display(&table, row);
                self.select_row(pk, None, cx);
            }
            None => {
                self.selected_pk = None;
                self.inspector_open = false;
                self.focus_field = None;
                self.clear_inspector_edit_state();
                self.backlinks.clear();
                self.refresh_backlinks();
                cx.notify();
            }
        }
    }

    pub(crate) fn click_grid_row(&mut self, slot: usize, extend: bool, cx: &mut Context<Self>) {
        let pos = GridCellPos { slot, column: 0 };
        let selection = if extend && self.selection_is_valid() {
            let mut selection = self.grid_selection.clone().unwrap();
            selection.mode = GridSelectionMode::Rows;
            selection.focus = pos;
            selection
        } else {
            GridSelection {
                anchor: pos,
                focus: pos,
                mode: GridSelectionMode::Rows,
            }
        };
        self.grid_selection = Some(selection);
        let Some(table) = self.active_table_schema() else {
            return;
        };
        match self.grid_slot_row(slot) {
            Some(row) => {
                let pk = row_pk_display(&table, row);
                self.select_row(pk, None, cx);
            }
            None => {
                self.selected_pk = None;
                self.inspector_open = false;
                self.focus_field = None;
                self.clear_inspector_edit_state();
                self.backlinks.clear();
                cx.notify();
            }
        }
    }

    pub(crate) fn extend_grid_selection(
        &mut self,
        payload: &GridRangeDragPayload,
        slot: usize,
        column: usize,
        cx: &mut Context<Self>,
    ) {
        let focus = GridCellPos {
            slot,
            column: if payload.mode == GridSelectionMode::Rows {
                0
            } else {
                column
            },
        };
        let Some(mut selection) = self.grid_selection.clone() else {
            return;
        };
        selection.anchor = payload.anchor;
        selection.focus = focus;
        selection.mode = payload.mode;
        if self.grid_selection.as_ref().is_none_or(|old| {
            old.anchor != selection.anchor
                || old.focus != selection.focus
                || old.mode != selection.mode
        }) {
            self.grid_selection = Some(selection);
            cx.notify();
        }
    }

    pub(crate) fn selection_summary(&self, selection: &GridSelection) -> String {
        let (r0, r1) = selection.row_bounds();
        match selection.mode {
            GridSelectionMode::Rows => format!("已选 {} 行", r1 - r0 + 1),
            GridSelectionMode::Cells => {
                let (c0, c1) = selection.column_bounds();
                format!("已选 {} × {} 个单元格", r1 - r0 + 1, c1 - c0 + 1)
            }
        }
    }

    pub(crate) fn copy_grid_selection(&mut self, cut: bool, cx: &mut Context<Self>) -> bool {
        if !self.flush_pending_edits(cx) {
            return false;
        }
        let Some(selection) = self
            .grid_selection
            .clone()
            .filter(|_| self.selection_is_valid())
        else {
            self.set_toast(true, "请先选择单元格范围或整行。");
            cx.notify();
            return false;
        };
        let Some(table) = self.active_table_schema() else {
            return false;
        };
        let (row0, row1) = selection.row_bounds();
        let (col0, col1) = selection.column_bounds();
        match selection.mode {
            GridSelectionMode::Rows => {
                let mut rows = Vec::new();
                let mut orders = Vec::new();
                let mut tsv = Vec::new();
                for slot in row0..=row1 {
                    let GridSlot::Row { order, .. } = self.grid_slot_at(slot) else {
                        continue;
                    };
                    let Some(row) = self.grid_slot_row(slot).cloned() else {
                        continue;
                    };
                    tsv.push(
                        self.grid_columns
                            .iter()
                            .map(|column| {
                                tsv_cell(
                                    get_json_path(&row, &column.path).unwrap_or(&JsonValue::Null),
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\t"),
                    );
                    orders.push((row_pk_display(&table, &row), order));
                    rows.push(row);
                }
                if rows.is_empty() {
                    self.set_toast(true, "所选范围内没有可复制的数据行。");
                    cx.notify();
                    return false;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(tsv.join("\n")));
                if cut {
                    for (pk, _) in &orders {
                        let backlinks = self
                            .db
                            .find_backlinks(&self.catalog, &table.name, pk)
                            .unwrap_or_default();
                        if !backlinks.is_empty() {
                            self.set_toast(
                                true,
                                format!("行 #{pk} 仍被其它表引用，整个剪切操作已取消。"),
                            );
                            cx.notify();
                            return false;
                        }
                    }
                    for ((_pk, order), row) in orders.iter().zip(rows.iter()) {
                        let pk = row_pk_display(&table, row);
                        if let Err(err) = self.db.delete_row(&self.catalog, &table.name, &pk) {
                            self.set_toast(true, format!("剪切行 #{pk} 失败：{err:#}"));
                            cx.notify();
                            return false;
                        }
                        self.undo.push(UndoEntry::Delete {
                            table_name: table.name.clone(),
                            pk,
                            row: row.clone(),
                            order: *order,
                            label: "剪切行".to_string(),
                        });
                    }
                }
                let copied_count = rows.len();
                self.grid_clipboard = Some(GridClipboard::Rows {
                    table: table.name.clone(),
                    rows,
                    cut,
                });
                if cut {
                    self.grid_selection = None;
                    self.selected_pk = None;
                    self.inspector_open = false;
                    self.reload_table();
                    self.set_toast(
                        false,
                        format!(
                            "已剪切 {} 行；按 Ctrl+V 可粘贴到当前选中位置。",
                            orders.len()
                        ),
                    );
                } else {
                    self.set_toast(false, format!("已复制 {copied_count} 行。"));
                }
            }
            GridSelectionMode::Cells => {
                let mut cells = Vec::new();
                let mut tsv = Vec::new();
                for slot in row0..=row1 {
                    let Some(row) = self.grid_slot_row(slot) else {
                        continue;
                    };
                    let mut clip_row = Vec::new();
                    let mut text_row = Vec::new();
                    for spec in self
                        .grid_columns
                        .iter()
                        .take(col1.min(self.grid_columns.len().saturating_sub(1)) + 1)
                        .skip(col0)
                    {
                        let value = get_json_path(row, &spec.path)
                            .cloned()
                            .unwrap_or(JsonValue::Null);
                        text_row.push(tsv_cell(&value));
                        clip_row.push(ClipCell {
                            path: spec.path.clone(),
                            value,
                        });
                    }
                    if !clip_row.is_empty() {
                        tsv.push(text_row.join("\t"));
                        cells.push(clip_row);
                    }
                }
                if cells.is_empty() {
                    self.set_toast(true, "所选范围内没有可复制的单元格。");
                    cx.notify();
                    return false;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(tsv.join("\n")));
                if cut {
                    if (col0..=col1).any(|column| {
                        self.grid_columns
                            .get(column)
                            .is_some_and(|spec| spec.primary_key)
                    }) {
                        self.set_toast(true, "主键列不能剪切；复制不受影响。");
                        cx.notify();
                        return false;
                    }
                    if let Err(message) = self.clear_selected_cells(&table, &selection) {
                        self.set_toast(true, message);
                        cx.notify();
                        return false;
                    }
                }
                self.grid_clipboard = Some(GridClipboard::Cells {
                    table: table.name.clone(),
                    cells,
                    cut,
                });
                self.set_toast(
                    false,
                    format!(
                        "{}（{}）",
                        if cut {
                            "已剪切单元格"
                        } else {
                            "已复制单元格"
                        },
                        self.selection_summary(&selection)
                    ),
                );
            }
        }
        cx.notify();
        true
    }

    fn default_value_for_column(&self, column: &GridColumn) -> anyhow::Result<JsonValue> {
        Ok(match &column.kind {
            GridKind::Leaf(LeafKind::Scalar(st)) => default_scalar_json(*st),
            GridKind::Leaf(LeafKind::Enum(en)) => JsonValue::String(
                en.variants
                    .iter()
                    .find(|(_, number)| *number == 0)
                    .or_else(|| en.variants.first())
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default(),
            ),
            GridKind::Leaf(LeafKind::Ref(reference)) => self
                .db
                .query_ref_candidates(&self.catalog, reference)?
                .into_iter()
                .next()
                .map(|candidate| candidate.pk_json)
                .ok_or_else(|| anyhow::anyhow!("引用字段 {} 没有可用的默认候选", column.label))?,
            GridKind::List(_) => json!([]),
        })
    }

    fn clear_selected_cells(
        &mut self,
        table: &TableSchema,
        selection: &GridSelection,
    ) -> Result<(), String> {
        let (row0, row1) = selection.row_bounds();
        let (col0, col1) = selection.column_bounds();
        let targets: Vec<_> = (row0..=row1)
            .filter_map(|slot| self.grid_slot_row(slot).cloned())
            .collect();
        for row in targets {
            let pk = row_pk_display(table, &row);
            let before = row.clone();
            let mut after = row;
            for column in col0..=col1.min(self.grid_columns.len().saturating_sub(1)) {
                let spec = &self.grid_columns[column];
                if spec.primary_key {
                    return Err("主键列不能清空或剪切。".into());
                }
                let value = self
                    .default_value_for_column(spec)
                    .map_err(|err| format!("生成默认值失败：{err:#}"))?;
                set_json_path(&mut after, &spec.path, value);
            }
            if after != before {
                self.db
                    .upsert_row(&self.catalog, &table.name, &after)
                    .map_err(|err| format!("清空单元格失败：{err:#}"))?;
                self.undo.push(UndoEntry::Update {
                    table_name: table.name.clone(),
                    pk,
                    before,
                    after,
                    label: "清空单元格".to_string(),
                });
            }
        }
        self.reload_table();
        Ok(())
    }

    pub(crate) fn paste_grid_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.flush_pending_edits(cx) {
            return false;
        }
        let Some(clipboard) = self.grid_clipboard.clone() else {
            self.set_toast(true, "剪贴板为空；请先复制或剪切行 / 单元格。");
            cx.notify();
            return false;
        };
        let Some(table) = self.active_table_schema() else {
            return false;
        };
        let clipboard_table = match &clipboard {
            GridClipboard::Rows { table, .. } | GridClipboard::Cells { table, .. } => table,
        };
        if clipboard_table != &table.name {
            self.set_toast(true, "剪贴板来自另一张表；当前仅支持同表粘贴。");
            cx.notify();
            return false;
        }
        let target = self
            .grid_selection
            .as_ref()
            .map(|selection| selection.focus)
            .unwrap_or(GridCellPos { slot: 0, column: 0 });
        match clipboard {
            GridClipboard::Rows { mut rows, cut, .. } => {
                let target_order = self.grid_slot_order(target.slot);
                if !cut && !table.primary_key_auto_increment {
                    self.set_toast(
                        true,
                        "该表主键未启用自增；复制行无法自动生成新主键，请使用剪切移动或手动修改主键。",
                    );
                    cx.notify();
                    return false;
                }
                if let Err(err) = self
                    .db
                    .make_room_at_order(&table.name, target_order, rows.len())
                {
                    self.set_toast(true, format!("为粘贴行腾出位置失败：{err:#}"));
                    cx.notify();
                    return false;
                }
                let mut first_pk = None;
                for (index, row) in rows.iter_mut().enumerate() {
                    if !cut && let Some(obj) = row.as_object_mut() {
                        obj.remove(&table.primary_key_field);
                    }
                    let order = target_order + index as i64;
                    match self
                        .db
                        .upsert_row_at(&self.catalog, &table.name, row, Some(order))
                    {
                        Ok(pk_json) => {
                            let pk = json_val_plain(&pk_json);
                            if first_pk.is_none() {
                                first_pk = Some(pk.clone());
                            }
                            let mut stored = row.clone();
                            if let Some(obj) = stored.as_object_mut() {
                                obj.insert(table.primary_key_field.clone(), pk_json);
                            }
                            self.undo.push(UndoEntry::Insert {
                                table_name: table.name.clone(),
                                pk,
                                row: stored,
                                order,
                                label: if cut {
                                    "粘贴剪切行"
                                } else {
                                    "粘贴复制行"
                                }
                                .to_string(),
                            });
                        }
                        Err(err) => {
                            self.set_toast(true, format!("粘贴行失败：{err:#}"));
                            self.reload_table();
                            cx.notify();
                            return false;
                        }
                    }
                }
                if cut {
                    self.grid_clipboard = None;
                }
                self.selected_pk = first_pk;
                self.grid_selection = None;
                self.reload_table();
                if let Some(pk) = self.selected_pk.clone()
                    && let Some(slot) = self
                        .grid_slots
                        .iter()
                        .position(|slot| matches!(slot, GridSlot::Row { row_index, .. } if row_pk_display(&table, &self.all_rows[*row_index]) == pk))
                {
                    self.grid_selection = Some(GridSelection {
                        anchor: GridCellPos { slot, column: 0 },
                        focus: GridCellPos { slot, column: 0 },
                        mode: GridSelectionMode::Rows,
                    });
                }
                self.inspector_open = self.selected_pk.is_some();
                self.set_toast(false, format!("已粘贴 {} 行。", rows.len()));
            }
            GridClipboard::Cells { cells, cut, .. } => {
                let row_count = cells.len();
                let col_width = cells.iter().map(Vec::len).max().unwrap_or(0);
                if target.column + col_width > self.grid_columns.len() {
                    self.set_toast(true, "目标位置右侧列数不足，无法粘贴该范围。");
                    cx.notify();
                    return false;
                }
                let mut existing = Vec::with_capacity(row_count);
                let mut created = Vec::with_capacity(row_count);
                for offset in 0..row_count {
                    let slot = target.slot + offset;
                    match self.grid_slot_row(slot).cloned() {
                        Some(row) => {
                            existing.push((slot, row));
                            created.push(false);
                        }
                        None => {
                            if !table.primary_key_auto_increment {
                                self.set_toast(
                                    true,
                                    "空白槽位只能为自增主键表自动创建新行；请先手动新增并填写主键。",
                                );
                                cx.notify();
                                return false;
                            }
                            let row = match self.build_default_row(&table, None) {
                                Ok(row) => row,
                                Err(err) => {
                                    self.set_toast(true, format!("创建默认行失败：{err:#}"));
                                    cx.notify();
                                    return false;
                                }
                            };
                            existing.push((slot, row));
                            created.push(true);
                        }
                    }
                }
                let mut first_pk = None;
                for (row_offset, ((slot, before), is_new)) in
                    existing.into_iter().zip(created).enumerate()
                {
                    let mut after = before.clone();
                    for (col_offset, cell) in cells[row_offset].iter().enumerate() {
                        let column = target.column + col_offset;
                        if self.grid_columns[column].primary_key {
                            continue;
                        }
                        set_json_path(&mut after, &cell.path, cell.value.clone());
                    }
                    let order = self.grid_slot_order(slot);
                    if is_new {
                        match self
                            .db
                            .upsert_row_at(&self.catalog, &table.name, &after, Some(order))
                        {
                            Ok(pk_json) => {
                                let pk = json_val_plain(&pk_json);
                                if first_pk.is_none() {
                                    first_pk = Some(pk.clone());
                                }
                                let mut stored = after;
                                if let Some(obj) = stored.as_object_mut() {
                                    obj.insert(table.primary_key_field.clone(), pk_json);
                                }
                                self.undo.push(UndoEntry::Insert {
                                    table_name: table.name.clone(),
                                    pk,
                                    row: stored,
                                    order,
                                    label: "粘贴单元格（新建行）".to_string(),
                                });
                            }
                            Err(err) => {
                                self.set_toast(true, format!("粘贴单元格失败：{err:#}"));
                                self.reload_table();
                                cx.notify();
                                return false;
                            }
                        }
                    } else if after != before {
                        let pk = row_pk_display(&table, &before);
                        if let Err(err) = self.db.upsert_row(&self.catalog, &table.name, &after) {
                            self.set_toast(true, format!("粘贴单元格失败：{err:#}"));
                            cx.notify();
                            return false;
                        }
                        if first_pk.is_none() {
                            first_pk = Some(pk.clone());
                        }
                        self.undo.push(UndoEntry::Update {
                            table_name: table.name.clone(),
                            pk,
                            before,
                            after,
                            label: "粘贴单元格".to_string(),
                        });
                    }
                }
                if cut {
                    self.grid_clipboard = None;
                }
                self.selected_pk = first_pk;
                self.reload_table();
                self.set_toast(
                    false,
                    format!("已粘贴 {row_count} × {col_width} 个单元格。"),
                );
                self.inspector_open = self.selected_pk.is_some();
            }
        }
        cx.notify();
        true
    }

    pub(crate) fn delete_grid_selection(&mut self, cx: &mut Context<Self>) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(selection) = self
            .grid_selection
            .clone()
            .filter(|_| self.selection_is_valid())
        else {
            return;
        };
        let Some(table) = self.active_table_schema() else {
            return;
        };
        match selection.mode {
            GridSelectionMode::Rows => {
                let (row0, row1) = selection.row_bounds();
                let rows: Vec<_> = (row0..=row1)
                    .filter_map(|slot| match self.grid_slot_at(slot) {
                        GridSlot::Row { order, .. } => {
                            self.grid_slot_row(slot).cloned().map(|row| (order, row))
                        }
                        GridSlot::Blank { .. } => None,
                    })
                    .collect();
                if rows.is_empty() {
                    return;
                }
                for (_, row) in &rows {
                    let pk = row_pk_display(&table, row);
                    if !self
                        .db
                        .find_backlinks(&self.catalog, &table.name, &pk)
                        .unwrap_or_default()
                        .is_empty()
                    {
                        self.set_toast(true, format!("行 #{pk} 仍被引用，整批删除已取消。"));
                        cx.notify();
                        return;
                    }
                }
                let mut deleted = 0;
                for (order, row) in rows {
                    let pk = row_pk_display(&table, &row);
                    if let Err(err) = self.db.delete_row(&self.catalog, &table.name, &pk) {
                        self.set_toast(true, format!("删除行 #{pk} 失败：{err:#}"));
                        break;
                    }
                    self.undo.push(UndoEntry::Delete {
                        table_name: table.name.clone(),
                        pk,
                        row,
                        order,
                        label: "删除选中行".to_string(),
                    });
                    deleted += 1;
                }
                self.grid_selection = None;
                self.selected_pk = None;
                self.inspector_open = false;
                self.reload_table();
                self.set_toast(false, format!("已删除 {deleted} 行。"));
            }
            GridSelectionMode::Cells => {
                let (col0, col1) = selection.column_bounds();
                if (col0..=col1).any(|column| {
                    self.grid_columns
                        .get(column)
                        .is_some_and(|spec| spec.primary_key)
                }) {
                    self.set_toast(true, "主键列不能清空；请只选择普通单元格。");
                    cx.notify();
                    return;
                }
                match self.clear_selected_cells(&table, &selection) {
                    Ok(()) => self.set_toast(false, "已清空选中单元格。"),
                    Err(message) => self.set_toast(true, message),
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn move_grid_row_to_slot(
        &mut self,
        pk: &str,
        target_slot: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        if self.sort.is_some() || !self.quick_filter.trim().is_empty() {
            self.set_toast(true, "请先清除排序和快速筛选，再调整行位置。");
            cx.notify();
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let current = self.grid_slots.iter().position(|slot| match slot {
            GridSlot::Row { row_index, .. } => self
                .all_rows
                .get(*row_index)
                .is_some_and(|row| row_pk_display(&table, row) == pk),
            GridSlot::Blank { .. } => false,
        });
        let Some(current_slot) = current else {
            return;
        };
        if current_slot == target_slot {
            return;
        }
        let GridSlot::Row {
            order: source_order,
            ..
        } = self.grid_slot_at(current_slot)
        else {
            return;
        };
        let mut before = vec![(pk.to_string(), source_order)];
        let mut after = Vec::new();
        match self.grid_slot_at(target_slot) {
            GridSlot::Row {
                row_index,
                order: target_order,
            } => {
                let target_pk = row_pk_display(&table, &self.all_rows[row_index]);
                before.push((target_pk.clone(), target_order));
                after.push((pk.to_string(), target_order));
                after.push((target_pk, source_order));
            }
            GridSlot::Blank { order } => {
                after.push((pk.to_string(), order));
            }
        }
        if let Err(err) = self.db.set_row_orders(&self.catalog, &table.name, &after) {
            self.set_toast(true, format!("移动行失败：{err:#}"));
            cx.notify();
            return;
        }
        self.undo.push(UndoEntry::Reorder {
            table_name: table.name.clone(),
            before,
            after,
            label: format!("移动行 #{pk}"),
        });
        self.selected_pk = Some(pk.to_string());
        self.reload_table();
        if let Some(slot) = self.grid_slots.iter().position(|slot| matches!(slot, GridSlot::Row { row_index, .. } if self.all_rows.get(*row_index).is_some_and(|row| row_pk_display(&table, row) == pk))) {
            self.grid_selection = Some(GridSelection {
                anchor: GridCellPos { slot, column: 0 },
                focus: GridCellPos { slot, column: 0 },
                mode: GridSelectionMode::Rows,
            });
        }
        self.inspector_open = true;
        self.set_toast(
            false,
            format!("已将行 #{pk} 移动到第 {} 行。", target_slot + 1),
        );
        cx.notify();
    }

    pub(crate) fn move_selected_row(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(selection) = self.grid_selection.as_ref() else {
            self.set_toast(true, "请先选择要移动的行。");
            cx.notify();
            return;
        };
        let slot = selection.focus.slot;
        let target = (slot as isize + delta).max(0) as usize;
        if target == slot {
            return;
        }
        let Some(row) = self.grid_slot_row(slot).cloned() else {
            self.set_toast(true, "请先选择有数据的行。");
            cx.notify();
            return;
        };
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let pk = row_pk_display(&table, &row);
        self.move_grid_row_to_slot(&pk, target, cx);
    }
}

//! 数据网格右键菜单：按当前选区状态复用或切换操作对象，并提供选区求和。

use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::ScalarType;
use crate::storage::LeafKind;

use super::app::LubanEvoApp;
use super::components::{CODE_FONT, popover_shadow};
use super::grid_ops::{GridCellPos, GridSelection, GridSelectionMode, GridSlot};
use super::menus::{menu_divider, menu_item};
use super::table_view::{GridColumn, GridKind, get_json_path};

#[derive(Clone, Debug)]
pub(crate) struct GridContextMenu {
    pub table_name: String,
    pub x: f32,
    pub y: f32,
    /// 打开菜单时由单元格 / 行目标与既有选区共同决定的状态快照。
    pub selection: GridSelection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridContextTarget {
    Row { slot: usize },
    Cell { slot: usize, column: usize },
}

impl GridContextTarget {
    fn single_selection(self) -> GridSelection {
        match self {
            Self::Row { slot } => GridSelection {
                anchor: GridCellPos { slot, column: 0 },
                focus: GridCellPos { slot, column: 0 },
                mode: GridSelectionMode::Rows,
            },
            Self::Cell { slot, column } => GridSelection {
                anchor: GridCellPos { slot, column },
                focus: GridCellPos { slot, column },
                mode: GridSelectionMode::Cells,
            },
        }
    }
}

/// 选区只有 `Cells` / `Rows` 两个稳定状态：右键命中当前范围时保持原状态，
/// 否则按命中的表头 / 行号 / 单元格重置为目标对应的单元素状态。
fn next_grid_context_selection(
    existing: Option<&GridSelection>,
    target: GridContextTarget,
) -> GridSelection {
    if let Some(selection) = existing {
        let inside = match target {
            GridContextTarget::Row { slot } => {
                selection.mode == GridSelectionMode::Rows && selection.contains_cell(slot, 0)
            }
            GridContextTarget::Cell { slot, column } => selection.contains_cell(slot, column),
        };
        if inside {
            return selection.clone();
        }
    }
    target.single_selection()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NumericTotal {
    Integer(i128),
    Float(f64),
}

impl NumericTotal {
    fn add_json(&mut self, value: &JsonValue) -> bool {
        let Some(number) = value.as_number() else {
            return false;
        };
        if let Some(integer) = number.as_i64() {
            self.add_integer(integer as i128);
        } else if let Some(integer) = number.as_u64() {
            self.add_integer(integer as i128);
        } else if let Some(float) = number.as_f64() {
            self.add_float(float);
        } else {
            return false;
        }
        true
    }

    fn add_integer(&mut self, value: i128) {
        match self {
            Self::Integer(total) => *total += value,
            Self::Float(total) => *total += value as f64,
        }
    }

    fn add_float(&mut self, value: f64) {
        match self {
            Self::Integer(total) => *self = Self::Float(*total as f64 + value),
            Self::Float(total) => *total += value,
        }
    }

    fn format(self) -> String {
        match self {
            Self::Integer(value) => format_integer(value),
            Self::Float(value) => format_float(value),
        }
    }
}

fn format_integer(value: i128) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut result = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if value < 0 {
        result.push('-');
    }
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

fn format_float(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value == 0. {
        return "0".to_string();
    }
    let mut text = format!("{value:.6}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" { "0".to_string() } else { text }
}

#[derive(Clone, Debug, PartialEq)]
struct GridColumnSum {
    label: String,
    total: NumericTotal,
}

impl GridColumnSum {
    fn compact(&self) -> String {
        format!("{} {}", self.label, self.total.format())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct GridSelectionSum {
    columns: Vec<GridColumnSum>,
}

impl GridSelectionSum {
    fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    fn compact_hint(&self) -> String {
        match self.columns.as_slice() {
            [] => "无数值".to_string(),
            [column] => column.total.format(),
            columns => {
                let compact = columns
                    .iter()
                    .map(GridColumnSum::compact)
                    .collect::<Vec<_>>()
                    .join(" · ");
                if compact.chars().count() <= 30 {
                    compact
                } else {
                    format!("{} 列 · 点击查看", columns.len())
                }
            }
        }
    }

    fn summary_text(&self) -> String {
        self.columns
            .iter()
            .map(GridColumnSum::compact)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn is_sumable_column(column: &GridColumn) -> bool {
    matches!(
        &column.kind,
        GridKind::Leaf(LeafKind::Scalar(
            ScalarType::Int32
                | ScalarType::Int64
                | ScalarType::Uint32
                | ScalarType::Uint64
                | ScalarType::Float
                | ScalarType::Double
        ))
    )
}

/// 只汇总真正的数值标量列：字符串、Bool、枚举、引用 ID、列表和 bytes 都不参与。
fn sum_grid_selection(
    selection: &GridSelection,
    columns: &[GridColumn],
    slots: &[GridSlot],
    rows: &[JsonValue],
) -> GridSelectionSum {
    let (row0, row1) = selection.row_bounds();
    let (col0, col1) = match selection.mode {
        GridSelectionMode::Rows => (0, columns.len().saturating_sub(1)),
        GridSelectionMode::Cells => selection.column_bounds(),
    };
    if columns.is_empty() {
        return GridSelectionSum::default();
    }

    let mut result = GridSelectionSum::default();
    for column in columns.iter().take(col1 + 1).skip(col0) {
        if !is_sumable_column(column) {
            continue;
        }
        let mut total = NumericTotal::Integer(0);
        let mut count = 0usize;
        for slot in row0..=row1 {
            let Some(GridSlot::Row { row_index, .. }) = slots.get(slot) else {
                continue;
            };
            let Some(value) = rows
                .get(*row_index)
                .and_then(|row| get_json_path(row, &column.path))
            else {
                continue;
            };
            if total.add_json(value) {
                count += 1;
            }
        }
        if count > 0 {
            result.columns.push(GridColumnSum {
                label: column.label.clone(),
                total,
            });
        }
    }
    result
}

impl LubanEvoApp {
    pub(crate) fn open_grid_context_menu(
        &mut self,
        target: GridContextTarget,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.view != super::app::MainView::Table || !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table_name) = self.active_table.clone() else {
            return;
        };
        let resolved = next_grid_context_selection(self.grid_selection.as_ref(), target);
        if self.grid_selection.as_ref() != Some(&resolved) {
            match target {
                GridContextTarget::Row { slot } => self.click_grid_row(slot, false, cx),
                GridContextTarget::Cell { slot, column } => {
                    self.click_grid_cell(slot, column, false, cx)
                }
            }
        }

        self.open_menu = None;
        self.overlay = None;
        self.dialog = None;
        self.search.open = false;
        self.drag_hover = None;
        self.context_menu = None;
        self.folder_context_menu = None;
        self.inspector_enum_dropdown = None;
        let viewport = window.viewport_size();
        let x = f32::from(position.x).clamp(8.0, (f32::from(viewport.width) - 260.0).max(8.0));
        let y = f32::from(position.y).clamp(8.0, (f32::from(viewport.height) - 300.0).max(8.0));
        self.grid_context_menu = Some(GridContextMenu {
            table_name,
            x,
            y,
            selection: resolved,
        });
        cx.notify();
    }

    pub(crate) fn render_grid_context_menu(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.grid_context_menu.clone()?;
        let p = self.palette;
        if self.view != super::app::MainView::Table
            || self.active_table.as_deref() != Some(menu.table_name.as_str())
        {
            self.grid_context_menu = None;
            return None;
        }

        let selection = menu.selection;
        let (row0, row1) = selection.row_bounds();
        let rows = selection.mode == GridSelectionMode::Rows;
        let has_real_rows = (row0..=row1).any(|slot| self.grid_slot_row(slot).is_some());
        let sums = sum_grid_selection(
            &selection,
            &self.grid_columns,
            &self.grid_slots,
            &self.all_rows,
        );
        let clipboard_ready = self
            .grid_clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.table_name() == menu.table_name);
        let clipboard_hint = match self.grid_clipboard.as_ref() {
            None => "剪贴板为空",
            Some(clipboard) if clipboard.table_name() != menu.table_name => "来自另一张表",
            Some(_) => "Ctrl+V",
        };
        let selection_hint = if rows {
            "整行".to_string()
        } else {
            "单元格".to_string()
        };
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_family(CODE_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .child(menu.table_name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child(format!(
                        "{selection_hint} · {}",
                        self.selection_summary(&selection)
                    )),
            );

        let sum_hint = sums.compact_hint();
        let sum_disabled = sums.is_empty();
        let mut sum_item = menu_item(
            "ctx-grid-sum",
            "求和",
            Some(&sum_hint),
            false,
            sum_disabled,
            p,
        );
        if !sum_disabled {
            let summary = sums.summary_text();
            sum_item = sum_item.on_click(cx.listener(move |this, _, _, cx| {
                this.grid_context_menu = None;
                this.set_toast(false, format!("求和：{summary}"));
                cx.notify();
            }));
        }

        let copy_label = if rows { "复制行" } else { "复制单元格" };
        let cut_label = if rows { "剪切行" } else { "剪切单元格" };
        let mut copy_item = menu_item(
            "ctx-grid-copy",
            copy_label,
            Some("Ctrl+C"),
            false,
            !has_real_rows,
            p,
        );
        if has_real_rows {
            copy_item = copy_item.on_click(cx.listener(|this, _, _, cx| {
                this.grid_context_menu = None;
                this.copy_grid_selection(false, cx);
            }));
        }

        let cell_cut_has_primary_key = if rows || self.grid_columns.is_empty() {
            false
        } else {
            let last = self.grid_columns.len() - 1;
            let (col0, col1) = selection.column_bounds();
            (col0.min(last)..=col1.min(last)).any(|column| self.grid_columns[column].primary_key)
        };
        let cut_disabled = !has_real_rows || cell_cut_has_primary_key;
        let cut_hint = if cell_cut_has_primary_key {
            "含主键"
        } else {
            "Ctrl+X"
        };
        let mut cut_item = menu_item(
            "ctx-grid-cut",
            cut_label,
            Some(cut_hint),
            false,
            cut_disabled,
            p,
        );
        if !cut_disabled {
            cut_item = cut_item.on_click(cx.listener(|this, _, _, cx| {
                this.grid_context_menu = None;
                this.copy_grid_selection(true, cx);
            }));
        }

        let mut paste_item = menu_item(
            "ctx-grid-paste",
            "粘贴",
            Some(clipboard_hint),
            false,
            !clipboard_ready,
            p,
        );
        if clipboard_ready {
            paste_item = paste_item.on_click(cx.listener(|this, _, _, cx| {
                this.grid_context_menu = None;
                this.paste_grid_clipboard(cx);
            }));
        }

        let mut move_items: Vec<AnyElement> = Vec::new();
        if rows {
            let move_disabled = !has_real_rows;
            let mut move_up = menu_item(
                "ctx-grid-move-up",
                "上移一行",
                Some("↑"),
                false,
                move_disabled,
                p,
            );
            let mut move_down = menu_item(
                "ctx-grid-move-down",
                "下移一行",
                Some("↓"),
                false,
                move_disabled,
                p,
            );
            if !move_disabled {
                move_up = move_up.on_click(cx.listener(|this, _, _, cx| {
                    this.grid_context_menu = None;
                    this.move_selected_row(-1, cx);
                }));
                move_down = move_down.on_click(cx.listener(|this, _, _, cx| {
                    this.grid_context_menu = None;
                    this.move_selected_row(1, cx);
                }));
            }
            move_items.push(move_up.into_any_element());
            move_items.push(move_down.into_any_element());
        }

        let delete_label = if rows { "删除行" } else { "清空单元格" };
        let delete_hint = if cell_cut_has_primary_key {
            "含主键"
        } else {
            "Delete"
        };
        let delete_item = menu_item(
            "ctx-grid-delete",
            delete_label,
            Some(delete_hint),
            true,
            !has_real_rows || cell_cut_has_primary_key,
            p,
        );
        let delete_item = if has_real_rows && !cell_cut_has_primary_key {
            delete_item.on_click(cx.listener(|this, _, _, cx| {
                this.grid_context_menu = None;
                this.delete_grid_selection(cx);
            }))
        } else {
            delete_item
        };

        let card = div()
            .id("grid-context-menu")
            .occlude()
            .absolute()
            .left(px(menu.x))
            .top(px(menu.y))
            .w(px(252.))
            .flex()
            .flex_col()
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .rounded(px(9.))
            .overflow_hidden()
            .shadow(popover_shadow(&p))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(title)
            .child(menu_divider(p))
            .child(sum_item)
            .child(menu_divider(p))
            .child(copy_item)
            .child(cut_item)
            .child(paste_item)
            .children(move_items)
            .child(menu_divider(p))
            .child(delete_item)
            .child(div().h(px(4.)));

        Some(
            div()
                .id("grid-context-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.grid_context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.grid_context_menu = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::grid_ops::{GridCellPos, GridSelection, GridSelectionMode, GridSlot};
    use super::super::table_view::{GridColumn, GridKind};
    use super::{
        GridColumnSum, GridContextTarget, GridSelectionSum, NumericTotal, format_float,
        format_integer, next_grid_context_selection, sum_grid_selection,
    };
    use crate::schema::ScalarType;
    use crate::schema::{ExportTarget, RefSchema};
    use crate::storage::LeafKind;
    use serde_json::json;

    fn pos(slot: usize, column: usize) -> GridCellPos {
        GridCellPos { slot, column }
    }

    fn selection(
        anchor: GridCellPos,
        focus: GridCellPos,
        mode: GridSelectionMode,
    ) -> GridSelection {
        GridSelection {
            anchor,
            focus,
            mode,
        }
    }

    fn column(name: &str, scalar: ScalarType) -> GridColumn {
        GridColumn {
            col_name: name.to_string(),
            path: vec![name.to_string()],
            label: name.to_string(),
            kind: GridKind::Leaf(LeafKind::Scalar(scalar)),
            primary_key: false,
            export: ExportTarget::Both,
            desc: String::new(),
            sortable: true,
        }
    }

    #[test]
    fn context_menu_preserves_a_hit_range_and_resets_a_miss() {
        let cells = selection(pos(1, 1), pos(2, 2), GridSelectionMode::Cells);
        assert_eq!(
            next_grid_context_selection(
                Some(&cells),
                GridContextTarget::Cell { slot: 2, column: 1 }
            ),
            cells
        );
        assert_eq!(
            next_grid_context_selection(Some(&cells), GridContextTarget::Row { slot: 2 }),
            selection(pos(2, 0), pos(2, 0), GridSelectionMode::Rows)
        );
        assert_eq!(
            next_grid_context_selection(
                Some(&cells),
                GridContextTarget::Cell { slot: 4, column: 0 }
            ),
            selection(pos(4, 0), pos(4, 0), GridSelectionMode::Cells)
        );

        let rows = selection(pos(1, 0), pos(3, 0), GridSelectionMode::Rows);
        assert_eq!(
            next_grid_context_selection(
                Some(&rows),
                GridContextTarget::Cell { slot: 2, column: 4 }
            ),
            rows
        );
        assert_eq!(
            next_grid_context_selection(
                Some(&rows),
                GridContextTarget::Cell { slot: 5, column: 0 }
            ),
            selection(pos(5, 0), pos(5, 0), GridSelectionMode::Cells)
        );
        assert_eq!(
            next_grid_context_selection(None, GridContextTarget::Cell { slot: 1, column: 2 }),
            selection(pos(1, 2), pos(1, 2), GridSelectionMode::Cells)
        );
    }

    #[test]
    fn sum_uses_only_selected_numeric_scalar_cells_and_skips_blank_slots() {
        let mut reference = column("target_id", ScalarType::Int32);
        reference.kind = GridKind::Leaf(LeafKind::Ref(RefSchema {
            scalar_type: ScalarType::Int32,
            target_table: "Target".to_string(),
            target_field: "id".to_string(),
            raw_filter: None,
            filter: None,
        }));
        let columns = vec![
            column("id", ScalarType::Int32),
            column("name", ScalarType::String),
            column("weight", ScalarType::Double),
            column("enabled", ScalarType::Bool),
            reference,
        ];
        let slots = vec![
            GridSlot::Row {
                row_index: 0,
                order: 0,
            },
            GridSlot::Blank { order: 1 },
            GridSlot::Row {
                row_index: 1,
                order: 2,
            },
        ];
        let rows = vec![
            json!({"id": 1001, "name": "甲", "weight": 0.1, "enabled": true, "target_id": 9001}),
            json!({"id": 1002, "name": "乙", "weight": 0.2, "enabled": false, "target_id": 9002}),
        ];

        let cell_range = selection(pos(0, 0), pos(2, 4), GridSelectionMode::Cells);
        assert_eq!(
            sum_grid_selection(&cell_range, &columns, &slots, &rows),
            GridSelectionSum {
                columns: vec![
                    GridColumnSum {
                        label: "id".to_string(),
                        total: NumericTotal::Integer(2003),
                    },
                    GridColumnSum {
                        label: "weight".to_string(),
                        total: NumericTotal::Float(0.30000000000000004),
                    },
                ],
            }
        );

        let rows_range = selection(pos(0, 0), pos(2, 0), GridSelectionMode::Rows);
        assert_eq!(
            sum_grid_selection(&rows_range, &columns, &slots, &rows).summary_text(),
            "id 2,003 · weight 0.3"
        );

        let text_only = selection(pos(0, 1), pos(2, 1), GridSelectionMode::Cells);
        assert!(sum_grid_selection(&text_only, &columns, &slots, &rows).is_empty());
        let reference_only = selection(pos(0, 4), pos(2, 4), GridSelectionMode::Cells);
        assert!(sum_grid_selection(&reference_only, &columns, &slots, &rows).is_empty());
    }

    #[test]
    fn formatting_groups_integers_and_trims_float_noise() {
        assert_eq!(format_integer(1_234_567), "1,234,567");
        assert_eq!(format_integer(-9_007), "-9,007");
        assert_eq!(format_float(0.1 + 0.2), "0.3");
        assert_eq!(format_float(-0.0000001), "0");
        assert_eq!(NumericTotal::Integer(0).format(), "0");
    }
}

//! 主页面板：虚拟化数据网格、表结构草稿页、属性抽屉与对象/枚举库。

use gpui_kit::assets::IconName;
use gpui_kit::base::Popup;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::proto_writer::{EditableEnum, EditableField, EditableMessage};
use crate::schema::{
    ExportTarget, FieldKind, FieldSchema, ListItemKind, ObjectSchema, ScalarType, SchemaCatalog,
    TableSchema,
};
use crate::storage::{LeafKind, SortDir};

use super::app::{LubanEvoApp, MainView, Palette, StudioSelection, export_colors};
use super::commands::AppCommand;
use super::components::{Button, CODE_FONT, TextTooltip, UI_FONT, icon, popover_shadow};
use super::field_form::{describe_editable_type, describe_schema_type, ranked_type_matches};
use super::grid_context::GridContextTarget;
use super::grid_layout::{ColumnAlign, RESIZE_HANDLE_WIDTH, ROW_HEADER_WIDTH, ResizeTarget};
use super::grid_ops::{
    GRID_ROW_HEIGHT, GridCellPos, GridRangeDragPayload, GridSelectionDragPreview,
    GridSelectionMode, GridSlot,
};
use super::overlays::Overlay;
use super::schema_editor::{
    SCHEMA_COMPACT_ACTION_COLUMN_WIDTH, SCHEMA_ROW_HEIGHT, SchemaFieldDragPayload,
    SchemaFieldDragPreview, schema_action_column_width, schema_field_full_row_requirement,
    schema_field_uses_full_layout,
};
use super::table_view::{
    GridColumn, GridKind, cell_display_text, find_field_by_path, format_list_value,
    format_ref_value, get_json_path, json_val_plain, row_pk_display,
};

const SCHEMA_EDIT_BUTTON_WIDTH: f32 = 64.;
const SCHEMA_DELETE_BUTTON_WIDTH: f32 = 76.;
const ENUM_DROPDOWN_FONT_SIZE: f32 = 11.5;
const ENUM_DROPDOWN_MIN_WIDTH: f32 = 96.;
const ENUM_DROPDOWN_HORIZONTAL_EXTRA: f32 = 24.;
const ENUM_DROPDOWN_MAX_HEIGHT: f32 = 280.;

/// 枚举下拉的宽度由所有选项实际排版后的像素宽度决定，而不是沿用固定卡片宽度。
fn enum_dropdown_width(window: &Window, variants: &[(String, i32)]) -> Pixels {
    let longest = variants
        .iter()
        .map(|(name, _)| {
            let run = TextRun {
                len: name.len(),
                font: font(CODE_FONT),
                ..Default::default()
            };
            window
                .text_system()
                .layout_line(name.clone(), px(ENUM_DROPDOWN_FONT_SIZE), &[run], None)
                .width
        })
        .max()
        .unwrap_or(px(0.));
    (longest + px(ENUM_DROPDOWN_HORIZONTAL_EXTRA)).max(px(ENUM_DROPDOWN_MIN_WIDTH))
}

fn enum_dropdown_menu(
    variants: &[(String, i32)],
    current: &str,
    pk: &str,
    path: &[String],
    width: Pixels,
    p: Palette,
    cx: &mut Context<LubanEvoApp>,
) -> AnyElement {
    let mut menu = div()
        .id("grid-enum-dropdown")
        .flex()
        .flex_col()
        .gap(px(1.))
        .w(width)
        .max_h(px(ENUM_DROPDOWN_MAX_HEIGHT))
        .overflow_y_scroll()
        .p_1()
        .rounded(px(6.))
        .bg(p.panel)
        .border_1()
        .border_color(p.border_strong)
        .shadow(popover_shadow(&p));
    for (variant, number) in variants {
        let selected = variant == current;
        let pick = JsonValue::String(variant.clone());
        let opt_pk = pk.to_string();
        let opt_path = path.to_vec();
        menu = menu.child(
            div()
                .id(SharedString::from(format!(
                    "grid-enum-option-{number}-{variant}"
                )))
                .flex()
                .items_center()
                .flex_none()
                .w_full()
                .h(px(28.))
                .px_2()
                .rounded(px(5.))
                .cursor_pointer()
                .font_family(CODE_FONT)
                .text_size(px(ENUM_DROPDOWN_FONT_SIZE))
                .whitespace_nowrap()
                .when(selected, |el| {
                    el.bg(p.accent_soft).text_color(p.accent_text)
                })
                .when(!selected, |el| el.text_color(p.text))
                .hover(move |style| style.bg(if selected { p.accent_soft } else { p.hover }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.commit_cell_value(&opt_pk, &opt_path, pick.clone(), cx) {
                        this.overlay = None;
                    }
                    cx.notify();
                }))
                .child(variant.clone()),
        );
    }
    menu.into_any_element()
}

fn export_dropdown_menu(
    table_name: &str,
    path: &[String],
    current: ExportTarget,
    p: Palette,
    cx: &mut Context<LubanEvoApp>,
) -> AnyElement {
    let mut menu = div()
        .id("table-export-dropdown")
        .flex()
        .flex_col()
        .gap(px(1.))
        .w(px(174.))
        .p_1()
        .rounded(px(6.))
        .bg(p.panel)
        .border_1()
        .border_color(p.border_strong)
        .shadow(popover_shadow(&p));
    for (target, label) in [
        (ExportTarget::Both, "c,s · 前后端"),
        (ExportTarget::Client, "c · 仅前端"),
        (ExportTarget::Server, "s · 仅后端"),
    ] {
        let selected = target == current;
        let table_for_click = table_name.to_string();
        let path_for_click = path.to_vec();
        menu = menu.child(
            div()
                .id(SharedString::from(format!(
                    "table-export-option-{}",
                    target.as_str()
                )))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .w_full()
                .h(px(28.))
                .px_2()
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(11.5))
                .when(selected, |el| {
                    el.bg(p.accent_soft).text_color(p.accent_text)
                })
                .when(!selected, |el| el.text_color(p.text))
                .hover(move |style| style.bg(if selected { p.accent_soft } else { p.hover }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_field_export(&table_for_click, &path_for_click, target, cx);
                }))
                .child(div().w(px(12.)).flex_none().when(selected, |el| {
                    el.child(icon(IconName::Check, 11., p.accent_text))
                }))
                .child(label),
        );
    }
    menu.into_any_element()
}

#[derive(Clone)]
struct ColumnLayout {
    col: GridColumn,
    width: f32,
    numeric: bool,
    align: ColumnAlign,
}

impl ColumnLayout {
    fn from_column(
        col: &GridColumn,
        style: Option<&super::grid_layout::ColumnStyle>,
        rows: &[JsonValue],
        display_names: &std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, String>,
        >,
    ) -> Self {
        let numeric = matches!(
            &col.kind,
            GridKind::Leaf(LeafKind::Scalar(scalar)) if scalar.is_numeric()
        );
        Self {
            col: col.clone(),
            width: style
                .map(|style| style.width)
                .unwrap_or_else(|| super::grid_layout::auto_fit_width(col, rows, display_names)),
            numeric,
            align: style
                .map(|style| style.align)
                .unwrap_or_else(|| super::grid_layout::default_column_align(col)),
        }
    }
}

fn inspector_resize_handle(
    start_width: f32,
    p: Palette,
    cx: &mut Context<LubanEvoApp>,
) -> AnyElement {
    div()
        .id("inspector-resize-handle")
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(RESIZE_HANDLE_WIDTH))
        .cursor(CursorStyle::ResizeLeftRight)
        .hover(move |style| style.bg(p.accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event, _, cx| {
                this.begin_resize(ResizeTarget::Inspector, start_width, event, cx)
            }),
        )
        .into_any_element()
}

fn icon_action(
    id: impl Into<ElementId>,
    tooltip: &'static str,
    icon_name: IconName,
    enabled: bool,
    p: Palette,
) -> Stateful<Div> {
    let el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.))
        .h(px(26.))
        .flex_none()
        .rounded(px(5.))
        .tooltip(move |_, cx| cx.new(|_| TextTooltip { text: tooltip }).into())
        .child(icon(
            icon_name,
            15.,
            if enabled { p.text2 } else { p.muted },
        ));
    if enabled {
        el.cursor_pointer().hover(move |style| style.bg(p.hover))
    } else {
        el.opacity(0.38).cursor(CursorStyle::OperationNotAllowed)
    }
}

fn table_crumb(
    table: &TableSchema,
    p: Palette,
    schema_view: bool,
    cx: &mut Context<LubanEvoApp>,
) -> AnyElement {
    let mut crumbs = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .min_w_0()
        .flex_none();
    if !table.folder.is_empty() {
        for segment in table.folder_segments() {
            crumbs = crumbs
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .whitespace_nowrap()
                        .child(segment.to_string()),
                )
                .child(icon(IconName::ChevronRight, 11., p.muted));
        }
    }
    let mut table_label = div()
        .id("crumb-table-label")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .rounded(px(4.))
        .child(icon(IconName::Table2, 13., p.text2))
        .child(
            div()
                .font_family(CODE_FONT)
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .text_color(p.text)
                .whitespace_nowrap()
                .child(table.name.clone()),
        );
    if schema_view {
        table_label = table_label
            .cursor_pointer()
            .hover(move |style| style.bg(p.hover))
            .tooltip(|_, cx| {
                cx.new(|_| TextTooltip {
                    text: "返回数据视图",
                })
                .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_table_data_view(cx);
            }));
    }
    crumbs.child(table_label).into_any_element()
}

impl LubanEvoApp {
    pub(crate) fn render_main(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let inner = match self.view {
            MainView::Table => self.render_table_page(window, cx),
            MainView::Schema if self.new_table_editor.is_some() => {
                self.render_new_table_editor(window, cx)
            }
            MainView::Schema => self.render_table_structure(window, cx),
            MainView::Studio => self.render_studio(window, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.bg)
            .child(inner)
            .into_any_element()
    }

    fn render_table_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(table) = self.active_table_schema() else {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon(IconName::Table2, 26., p.muted))
                .child(
                    div()
                        .text_color(p.text2)
                        .text_size(px(15.))
                        .child("还没有配置表"),
                )
                .child(
                    Button::new("empty-new-table")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .label("新建配置表")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.execute_command(AppCommand::NewTable, window, cx);
                        })),
                )
                .into_any_element();
        };
        let layout: Vec<ColumnLayout> = self
            .grid_columns
            .iter()
            .map(|column| {
                ColumnLayout::from_column(
                    column,
                    self.column_styles.get(&column.col_name),
                    &self.all_rows,
                    &self.display_names,
                )
            })
            .collect();
        let total_min_width =
            ROW_HEADER_WIDTH + layout.iter().map(|column| column.width).sum::<f32>();
        let row_count = self.visible_row_count();
        let fill_rows = (((f32::from(window.viewport_size().height) - 230.).max(0.)
            / GRID_ROW_HEIGHT)
            .ceil() as usize
            + 2)
        .max(24);
        let grid_row_count = self.grid_slots.len().max(fill_rows);
        let table_name = table.name.clone();

        // ---------------- 上下文标题：面包屑 + 表说明 + 上下文动作 ----------------
        let crumbs = table_crumb(&table, p, false, cx);

        let desc_element = if let Some(input) = self
            .table_desc_edit
            .as_ref()
            .filter(|edit| edit.table_name == table.name)
            .map(|edit| edit.input.clone())
        {
            Input::new(&input).small().w(px(340.)).into_any_element()
        } else {
            let empty = table.desc.trim().is_empty();
            div()
                .id("table-desc-edit")
                .cursor_text()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .min_w_0()
                .rounded(px(4.))
                .px(px(5.))
                .py(px(2.))
                .overflow_hidden()
                .hover(move |style| style.bg(p.hover))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.start_table_desc_edit(window, cx);
                }))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(if empty { p.muted } else { p.text2 })
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(if empty {
                            "添加表说明…".to_string()
                        } else {
                            table.desc.clone()
                        }),
                )
                .child(icon(IconName::SquarePen, 11., p.muted))
                .into_any_element()
        };

        let left_head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .min_w_0()
            .flex_1()
            .child(crumbs)
            .child(div().w(px(1.)).h(px(12.)).flex_none().bg(p.border))
            .child(desc_element);

        let history_ready = self.editing.is_none() && self.table_desc_edit.is_none();
        let undo_enabled = history_ready && self.undo.can_undo();
        let redo_enabled = history_ready && self.undo.can_redo();
        let undo_btn = icon_action(
            "table-undo",
            "撤销 · Ctrl+Z",
            IconName::Undo2,
            undo_enabled,
            p,
        );
        let undo_btn = if undo_enabled {
            undo_btn.on_click(cx.listener(|this, _, window, cx| this.undo_row(window, cx)))
        } else {
            undo_btn
        };
        let redo_btn = icon_action(
            "table-redo",
            "重做 · Ctrl+Shift+Z",
            IconName::Redo2,
            redo_enabled,
            p,
        );
        let redo_btn = if redo_enabled {
            redo_btn.on_click(cx.listener(|this, _, window, cx| this.redo_row(window, cx)))
        } else {
            redo_btn
        };
        let structure_table = table.name.clone();
        let structure_btn = Button::new("table-structure")
            .outline()
            .small()
            .icon(IconName::TableProperties)
            .label("表结构")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_table_structure(&structure_table, window, cx);
            }));
        let add_row_btn = Button::new("table-add-row")
            .primary()
            .small()
            .icon(IconName::Plus)
            .label("新增行")
            .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx)));

        let title_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .child(left_head)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .child(undo_btn)
                    .child(redo_btn)
                    .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
                    .child(structure_btn)
                    .child(add_row_btn),
            );

        // ---------------- 筛选 / 排序 / 密度工具条 ----------------
        let compact_toolbar = window.viewport_size().width < px(1320.);
        let visible_rows = self.visible_row_count();
        let row_meta = if compact_toolbar {
            if visible_rows == self.total_rows {
                format!("{} 行 · 主键 {}", self.total_rows, table.primary_key_field)
            } else {
                format!("筛选 {} / {} 行", visible_rows, self.total_rows)
            }
        } else if visible_rows == self.total_rows {
            format!(
                "{} 列 · {} 行 · 主键 {}",
                layout.len(),
                self.total_rows,
                table.primary_key_field
            )
        } else {
            format!(
                "{} 列 · 筛选 {} / {} 行 · 主键 {}",
                layout.len(),
                visible_rows,
                self.total_rows,
                table.primary_key_field
            )
        };
        let mut filter_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .when(compact_toolbar, |el| el.flex_wrap())
            .child(
                Input::new(&self.quick_filter_input)
                    .small()
                    .cleanable(true)
                    .prefix(icon(IconName::Search, 13., p.muted))
                    .w(px(if compact_toolbar { 176. } else { 236. })),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(row_meta),
            );
        if let Some(sort) = self.sort.clone() {
            let arrow = match sort.dir {
                SortDir::Asc => "升序",
                SortDir::Desc => "降序",
            };
            let sort_col = sort.col_name.clone();
            filter_row = filter_row.child(
                div()
                    .id("clear-sort")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(p.accent_soft)
                    .text_color(p.accent_text)
                    .text_size(px(11.))
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.selected))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_sort(&sort_col, cx);
                    }))
                    .child(icon(
                        if sort.dir == SortDir::Asc {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        12.,
                        p.accent_text,
                    ))
                    .child(format!("按 {} {arrow}  ·  清除", sort.col_name)),
            );
        }
        // ---------------- 表头 ----------------
        let sort_snapshot = self.sort.clone();
        let mut header_row = div()
            .flex()
            .flex_row()
            .items_stretch()
            .h(px(46.))
            .w_full()
            .flex_none()
            .bg(p.header)
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .w(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .font_family(CODE_FONT)
                    .text_color(p.muted)
                    .border_r_1()
                    .border_color(p.border)
                    .child("#"),
            );
        for spec in &layout {
            let col = &spec.col;
            let active_sort = sort_snapshot
                .as_ref()
                .filter(|sort| sort.col_name == col.col_name);
            let title_text_color = if active_sort.is_some() {
                p.accent_text
            } else {
                p.text
            };
            let mut title = div()
                .id(SharedString::from(format!("sort-{}", col.col_name)))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.))
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.))
                        .text_color(title_text_color)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(col.label.clone()),
                );
            if let Some(sort) = active_sort {
                title = title.child(icon(
                    if sort.dir == SortDir::Asc {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    },
                    12.,
                    p.accent_text,
                ));
            }
            if col.sortable {
                let col_name = col.col_name.clone();
                title = title
                    .cursor_pointer()
                    .rounded(px(4.))
                    .hover(move |style| style.text_color(p.accent_text))
                    .tooltip(|_, cx| {
                        cx.new(|_| TextTooltip {
                            text: "点击排序：升序 → 降序 → 取消",
                        })
                        .into()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_sort(&col_name, cx);
                    }));
            }

            let align = spec.align;
            let align_col = col.col_name.clone();
            let alignment_button = div()
                .id(SharedString::from(format!("col-align-{}", col.col_name)))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(20.))
                .h(px(20.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |style| style.bg(p.hover))
                .tooltip(move |_, cx| {
                    cx.new(|_| TextTooltip {
                        text: align.tooltip(),
                    })
                    .into()
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.cycle_column_alignment(&align_col, cx);
                }))
                .child(icon(align.icon(), 12., p.muted));

            let resize_col = col.col_name.clone();
            let resize_start = spec.width;
            let fit_col = col.col_name.clone();
            let resize_handle = div()
                .id(SharedString::from(format!("col-resize-{}", col.col_name)))
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px(RESIZE_HANDLE_WIDTH))
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(move |style| style.bg(p.accent))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event, _, cx| {
                        this.begin_resize(
                            ResizeTarget::Column(resize_col.clone()),
                            resize_start,
                            event,
                            cx,
                        )
                    }),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.click_count() >= 2 {
                        this.auto_fit_column(&fit_col);
                        cx.notify();
                    }
                }))
                .tooltip(|_, cx| {
                    cx.new(|_| TextTooltip {
                        text: "拖动调整列宽 · 双击按内容适配",
                    })
                    .into()
                });

            let (ebg, efg) = export_colors(&p, col.export);
            let table_for_export = table_name.clone();
            let path_for_export = col.path.clone();
            let export_open = matches!(
                &self.overlay,
                Some(Overlay::Export(menu))
                    if menu.table_name == table_name && menu.path == col.path
            );
            let current_export = match &self.overlay {
                Some(Overlay::Export(menu)) if export_open => menu.current,
                _ => col.export,
            };
            let table_for_click = table_for_export.clone();
            let path_for_click = path_for_export.clone();
            let export_btn = div()
                .id(SharedString::from(format!("export-{}", col.col_name)))
                .flex()
                .items_center()
                .rounded(px(4.))
                .px(px(5.))
                .py(px(1.))
                .bg(ebg)
                .cursor_pointer()
                .hover(move |style| style.bg(p.selected).text_color(p.accent_text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_export_menu(
                        &table_for_click,
                        path_for_click.clone(),
                        current_export,
                        cx,
                    );
                }))
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.))
                        .text_color(efg)
                        .child(format!("{} ▾", col.export.as_str())),
                );
            let mut export_control = Popup::new(
                SharedString::from(format!("export-popup-{}-{}", table_name, col.col_name)),
                export_btn,
            )
            .anchor(Anchor::TopLeft)
            .offset(px(4.));
            if export_open {
                export_control = export_control.content(export_dropdown_menu(
                    &table_for_export,
                    &path_for_export,
                    current_export,
                    p,
                    cx,
                ));
            }

            header_row = header_row.child(
                div()
                    .relative()
                    .w(px(spec.width))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .px_2()
                    .h_full()
                    .border_r_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(1.))
                            .min_w_0()
                            .w_full()
                            .child(div().flex().flex_1().min_w_0().child(title))
                            .child(alignment_button),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.muted)
                                    .font_family(CODE_FONT)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(col.type_label()),
                            )
                            .child(export_control),
                    )
                    .child(resize_handle),
            );
        }
        header_row = header_row.child(div().flex_1().min_w(px(8.)).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.clear_selection_on_blank_click(window, cx);
            }),
        ));

        // ---------------- 行：GPUI 虚拟列表，仅构建可见区 ----------------
        let body: AnyElement =
            if row_count == 0 && self.total_rows > 0 {
                let is_filtered = self.total_rows > 0;
                let mut empty =
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .py_16()
                        .w_full()
                        .child(icon(
                            if is_filtered {
                                IconName::Search
                            } else {
                                IconName::Rows3
                            },
                            24.,
                            p.muted,
                        ))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(14.))
                                .text_color(p.text)
                                .child(if is_filtered {
                                    "当前筛选没有匹配的行"
                                } else {
                                    "这张表还没有配置行"
                                }),
                        )
                        .child(div().text_size(px(11.5)).text_color(p.muted).child(
                            if is_filtered {
                                "清除筛选条件后即可查看全部数据。"
                            } else {
                                "新增第一行后，可直接双击单元格开始编辑。"
                            },
                        ));
                if is_filtered {
                    empty = empty.child(
                        Button::new("empty-clear-filter")
                            .outline()
                            .small()
                            .icon(IconName::X)
                            .label("清除筛选")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.execute_command(AppCommand::ClearFilter, window, cx);
                            })),
                    );
                } else {
                    empty = empty.child(
                        Button::new("empty-add-first")
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .label("新增第一行")
                            .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx))),
                    );
                }
                empty.into_any_element()
            } else {
                let table_for_rows = table.clone();
                let layout_for_rows = layout.clone();
                uniform_list(
                    "table-rows",
                    grid_row_count,
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        range
                            .map(|slot| {
                                this.render_grid_row(
                                    slot,
                                    &table_for_rows,
                                    &layout_for_rows,
                                    window,
                                    cx,
                                )
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.grid_scroll)
                .flex_1()
                .min_h_0()
                .w_full()
                .into_any_element()
            };

        let hscroll = self.grid_hscroll.clone();
        let grid = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.panel)
            .overflow_hidden()
            .child(
                div()
                    .id("table-hscroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_x_scroll()
                    .track_scroll(&hscroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .min_w(px(total_min_width))
                            .child(header_row)
                            .child(body),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(10.))
                    .child(
                        Scrollbar::new(&hscroll)
                            .id("table-hscrollbar")
                            .axis(ScrollbarAxis::Horizontal)
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
            );

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .pt_3()
            .pb_2()
            .gap_2()
            // 整个中央表页的空白底色都可取消选区；右侧属性栏与左侧配置库不在这层背景内。
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.clear_selection_on_blank_click(window, cx);
                        }),
                    ),
            )
            .child(title_row)
            .child(filter_row)
            .child(grid)
            .into_any_element()
    }

    fn render_grid_row(
        &mut self,
        row_index: usize,
        table: &TableSchema,
        layout: &[ColumnLayout],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let row_layout = self.grid_slot_at(row_index);
        let (row, _row_order) = match row_layout {
            GridSlot::Row {
                row_index: all_index,
                order,
            } => {
                let Some(row) = self.all_rows.get(all_index).cloned() else {
                    return div().into_any_element();
                };
                (row, order)
            }
            GridSlot::Blank { .. } => {
                return self.render_blank_grid_row(row_index, layout, cx);
            }
        };
        let pk = row_pk_display(table, &row);
        let is_selected = !pk.is_empty() && self.selected_pk.as_deref() == Some(pk.as_str());
        let row_in_range = self.grid_selection.as_ref().is_some_and(|selection| {
            selection.mode == GridSelectionMode::Rows && selection.contains_cell(row_index, 0)
        });
        // `selected_pk` 只表示属性面板当前展示的行；整行蓝色底只属于 `Rows` 选区。
        // 单元格选择时仅高亮真实命中的单元格，避免首行看起来被“整行选中”。
        let bg = if row_in_range {
            p.selected
        } else if row_index % 2 == 1 {
            p.row_alt
        } else {
            p.panel
        };
        let edit_key = self
            .editing
            .as_ref()
            .map(|edit| (edit.pk.clone(), edit.col_name.clone(), edit.input.clone()));
        let hover_bg = if row_in_range { p.selected } else { p.hover };

        let mut row_el = div()
            .id(SharedString::from(format!("row-{row_index}")))
            .relative()
            .flex()
            .flex_row()
            .items_stretch()
            .h(px(32.))
            .w_full()
            .flex_none()
            .bg(bg)
            .border_b_1()
            .border_color(p.border)
            .hover(move |style| style.bg(hover_bg))
            .when(row_in_range, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(2.))
                        .bg(p.accent),
                )
            });

        row_el = row_el.child(
            div()
                .id(SharedString::from(format!("rowidx-{row_index}")))
                .w(px(ROW_HEADER_WIDTH))
                .flex_none()
                .flex()
                .items_center()
                .justify_end()
                .pr_2()
                .border_r_1()
                .border_color(p.border)
                .cursor_pointer()
                .text_size(px(10.5))
                .font_family(CODE_FONT)
                .text_color(if is_selected || row_in_range {
                    p.accent_text
                } else {
                    p.muted
                })
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    this.click_grid_row(row_index, event.modifiers().shift, cx);
                }))
                .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.is_right_click() {
                        cx.stop_propagation();
                        this.open_grid_context_menu(
                            GridContextTarget::Row { slot: row_index },
                            event.position(),
                            window,
                            cx,
                        );
                    }
                }))
                .child(format!("{}", row_index + 1)),
        );

        for (col_index, spec) in layout.iter().enumerate() {
            let col = &spec.col;
            let active_enum = match (&self.overlay, &col.kind) {
                (Some(Overlay::Enum(menu)), GridKind::Leaf(LeafKind::Enum(_)))
                    if menu.table_name == table.name && menu.pk == pk && menu.path == col.path =>
                {
                    Some((menu.variants.clone(), menu.current.clone()))
                }
                _ => None,
            };
            let is_editing = edit_key
                .as_ref()
                .is_some_and(|(edit_pk, col_name, _)| edit_pk == &pk && col_name == &col.col_name);

            if is_editing {
                let input = edit_key.as_ref().unwrap().2.clone();
                row_el = row_el.child(
                    div()
                        .w(px(spec.width))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(4.))
                        .border_r_1()
                        .border_color(p.border)
                        .child(Input::new(&input).small().w_full()),
                );
                continue;
            }

            let in_selection = self
                .grid_selection
                .as_ref()
                .is_some_and(|selection| selection.contains_cell(row_index, col_index));
            let text = cell_display_text(col, &row, &self.display_names);
            let text_color = match &col.kind {
                GridKind::Leaf(LeafKind::Scalar(ScalarType::Bytes)) => p.muted,
                GridKind::Leaf(LeafKind::Ref(_)) => p.accent_text,
                GridKind::List(_) => {
                    if row
                        .get(&col.path[0])
                        .and_then(|value| value.as_array())
                        .is_some_and(|array| array.is_empty())
                    {
                        p.muted
                    } else {
                        p.text
                    }
                }
                _ => p.text,
            };
            let is_pk = col.primary_key;
            let use_mono = is_pk
                || spec.numeric
                || matches!(
                    col.kind,
                    GridKind::Leaf(LeafKind::Enum(_))
                        | GridKind::Leaf(LeafKind::Scalar(ScalarType::Bool))
                );

            let kind_for_click = col.kind.clone();
            let col_for_picker = col.clone();
            let pk_for_click = pk.clone();
            let path_for_click = col.path.clone();
            let label_for_click = col.label.clone();
            let top_field = col.path.first().cloned().unwrap_or_default();
            let field_for_list = if matches!(col.kind, GridKind::List(_)) {
                find_field_by_path(&table.fields, &col.path).cloned()
            } else {
                None
            };
            let cell = div()
                .id(SharedString::from(format!("cell-{row_index}-{col_index}")))
                .w(px(spec.width))
                .flex_none()
                .flex()
                .items_center()
                .px_2()
                .border_r_1()
                .border_color(p.border)
                .overflow_hidden()
                .when(in_selection, |el| el.bg(p.accent_soft))
                .cursor(if is_pk {
                    CursorStyle::Arrow
                } else {
                    CursorStyle::Crosshair
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        // 与电子表格一致：按下左键就建立当前单元格 / 范围锚点，拖动只负责扩展。
                        let extend = event.modifiers.shift;
                        this.click_grid_cell(row_index, col_index, extend, cx);
                    }),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let dbl = event.click_count() >= 2;
                    if dbl && !is_pk {
                        match &kind_for_click {
                            GridKind::Leaf(LeafKind::Scalar(ScalarType::Bool)) => {
                                this.toggle_bool_cell(&pk_for_click, &path_for_click, cx);
                                return;
                            }
                            GridKind::Leaf(LeafKind::Scalar(ScalarType::Bytes)) => {}
                            GridKind::Leaf(LeafKind::Scalar(_)) => {
                                this.start_cell_edit(
                                    &pk_for_click,
                                    &col_for_picker.col_name,
                                    window,
                                    cx,
                                );
                                return;
                            }
                            GridKind::Leaf(LeafKind::Enum(_)) => {
                                this.open_enum_picker(&pk_for_click, &col_for_picker, window, cx);
                                return;
                            }
                            GridKind::Leaf(LeafKind::Ref(reference)) => {
                                this.open_ref_picker(
                                    &pk_for_click,
                                    &path_for_click,
                                    &label_for_click,
                                    reference,
                                    window,
                                    cx,
                                );
                                return;
                            }
                            GridKind::List(_) => {
                                if let Some(field) = &field_for_list {
                                    this.open_list_editor(
                                        &pk_for_click,
                                        &col_for_picker,
                                        field,
                                        window,
                                        cx,
                                    );
                                }
                                return;
                            }
                        }
                    }
                    let focus = match &kind_for_click {
                        GridKind::Leaf(LeafKind::Ref(_)) | GridKind::List(_) => {
                            Some(top_field.clone())
                        }
                        _ => None,
                    };
                    let extend = event.modifiers().shift;
                    this.click_grid_cell(row_index, col_index, extend, cx);
                    if !extend && this.selected_pk.is_some() {
                        this.focus_field = focus;
                        cx.notify();
                    }
                }))
                .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.is_right_click() {
                        cx.stop_propagation();
                        this.open_grid_context_menu(
                            GridContextTarget::Cell {
                                slot: row_index,
                                column: col_index,
                            },
                            event.position(),
                            window,
                            cx,
                        );
                    }
                }))
                .on_drag(
                    GridRangeDragPayload {
                        anchor: GridCellPos {
                            slot: row_index,
                            column: col_index,
                        },
                        mode: GridSelectionMode::Cells,
                    },
                    |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| GridSelectionDragPreview)
                    },
                )
                .on_drag_move(cx.listener(
                    move |this, event: &DragMoveEvent<GridRangeDragPayload>, _, cx| {
                        if !event.bounds.contains(&event.event.position) {
                            return;
                        }
                        let payload = event.drag(cx).clone();
                        this.extend_grid_selection(&payload, row_index, col_index, cx);
                    },
                ))
                .child(
                    div()
                        .min_w_0()
                        .w_full()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_align(spec.align.text_align())
                        .text_size(px(12.))
                        .font_family(if use_mono { CODE_FONT } else { UI_FONT })
                        .text_color(if text.is_empty() { p.muted } else { text_color })
                        .when(is_pk, |el| el.font_weight(FontWeight::SEMIBOLD))
                        .child(text),
                );

            let cell: AnyElement = if let Some((variants, current)) = active_enum {
                let dropdown_width = enum_dropdown_width(window, &variants);
                let dropdown =
                    enum_dropdown_menu(&variants, &current, &pk, &col.path, dropdown_width, p, cx);
                // 浮层挂在单元格自身：左缘贴齐单元格，菜单在下一行直接展开；宽度由最长选项实测得出。
                Popup::new(
                    SharedString::from(format!("enum-cell-popup-{row_index}-{col_index}")),
                    cell.w_full().h_full(),
                )
                .anchor(Anchor::TopLeft)
                .offset(px(2.))
                .w(px(spec.width))
                .h_full()
                .flex_none()
                .content(dropdown)
                .into_any_element()
            } else {
                cell.into_any_element()
            };
            row_el = row_el.child(cell);
        }
        row_el = row_el.child(div().flex_1().min_w(px(8.)).h_full().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.clear_selection_on_blank_click(window, cx);
            }),
        ));
        row_el.into_any_element()
    }

    fn render_blank_grid_row(
        &mut self,
        slot_index: usize,
        layout: &[ColumnLayout],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let row_in_range = self.grid_selection.as_ref().is_some_and(|selection| {
            selection.mode == GridSelectionMode::Rows && selection.contains_cell(slot_index, 0)
        });
        let bg = if row_in_range {
            p.selected
        } else if slot_index % 2 == 1 {
            p.row_alt
        } else {
            p.panel
        };
        let hover_bg = if row_in_range { p.selected } else { p.hover };
        let mut row_el = div()
            .id(SharedString::from(format!("blank-row-{slot_index}")))
            .flex()
            .flex_row()
            .items_stretch()
            .h(px(GRID_ROW_HEIGHT))
            .w_full()
            .flex_none()
            .bg(bg)
            .border_b_1()
            .border_color(p.border)
            .hover(move |style| style.bg(hover_bg));
        row_el = row_el.child(
            div()
                .id(SharedString::from(format!("blank-rowidx-{slot_index}")))
                .w(px(ROW_HEADER_WIDTH))
                .flex_none()
                .flex()
                .items_center()
                .justify_end()
                .pr_2()
                .border_r_1()
                .border_color(p.border)
                .cursor_pointer()
                .text_size(px(10.5))
                .font_family(CODE_FONT)
                .text_color(if row_in_range { p.accent_text } else { p.muted })
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    this.click_grid_row(slot_index, event.modifiers().shift, cx);
                }))
                .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.is_right_click() {
                        cx.stop_propagation();
                        this.open_grid_context_menu(
                            GridContextTarget::Row { slot: slot_index },
                            event.position(),
                            window,
                            cx,
                        );
                    }
                }))
                .child(format!("{}", slot_index + 1)),
        );
        for (col_index, spec) in layout.iter().enumerate() {
            let in_selection = self
                .grid_selection
                .as_ref()
                .is_some_and(|selection| selection.contains_cell(slot_index, col_index));
            row_el = row_el.child(
                div()
                    .id(SharedString::from(format!(
                        "blank-cell-{slot_index}-{col_index}"
                    )))
                    .w(px(spec.width))
                    .flex_none()
                    .h_full()
                    .border_r_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .when(in_selection, |el| el.bg(p.accent_soft))
                    .hover(move |style| {
                        style.bg(if in_selection {
                            p.accent_soft
                        } else {
                            p.selected
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.click_grid_cell(slot_index, col_index, event.modifiers.shift, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if event.click_count() >= 2 {
                            this.activate_blank_grid_cell(slot_index, col_index, cx);
                        }
                    }))
                    .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.is_right_click() {
                            cx.stop_propagation();
                            this.open_grid_context_menu(
                                GridContextTarget::Cell {
                                    slot: slot_index,
                                    column: col_index,
                                },
                                event.position(),
                                window,
                                cx,
                            );
                        }
                    }))
                    .on_drag(
                        GridRangeDragPayload {
                            anchor: GridCellPos {
                                slot: slot_index,
                                column: col_index,
                            },
                            mode: GridSelectionMode::Cells,
                        },
                        |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.new(|_| GridSelectionDragPreview)
                        },
                    )
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<GridRangeDragPayload>, _, cx| {
                            if !event.bounds.contains(&event.event.position) {
                                return;
                            }
                            let payload = event.drag(cx).clone();
                            this.extend_grid_selection(&payload, slot_index, col_index, cx);
                        },
                    )),
            );
        }
        row_el = row_el.child(div().flex_1().min_w(px(8.)).h_full().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.clear_selection_on_blank_click(window, cx);
            }),
        ));
        row_el.into_any_element()
    }

    /// 独立的表结构页：字段的顺序、类型与去留先进入草稿，只有点「保存」才会写回 proto 与 SQLite。
    fn render_table_structure(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let Some(table) = self.active_table_schema() else {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon(IconName::Table2, 26., p.muted))
                .child(
                    div()
                        .text_color(p.text2)
                        .text_size(px(15.))
                        .child("还没有配置表"),
                )
                .into_any_element();
        };
        let table_name = table.name.clone();
        if !self.schema_drafts.contains_key(&table_name) {
            self.ensure_schema_draft(&table_name);
        }
        let Some(draft) = self.schema_drafts.get(&table_name).cloned() else {
            return div().into_any_element();
        };
        let fields = draft.fields.clone();
        let dirty = draft.is_dirty();
        let draft_error = draft.error.clone();
        let row_width = (f32::from(window.viewport_size().width)
            - 46.
            - if self.sidebar_open {
                self.sidebar_width
            } else {
                0.
            }
            - 24.)
            .max(320.);

        let mut title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .min_w_0()
            .flex_1()
            .child(table_crumb(&table, p, true, cx))
            .child(tag("表结构", p.accent_soft, p.accent_text, &p));
        if dirty {
            title = title.child(tag("未保存", p.warn_soft, p.warn, &p));
        }

        let reset_table = table_name.clone();
        let back_btn = Button::new("schema-back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label("返回数据")
            .on_click(cx.listener(|this, _, _, cx| this.show_table_data_view(cx)));
        let add_btn = Button::new("schema-add-field")
            .outline()
            .small()
            .icon(IconName::Plus)
            .label("添加字段")
            .on_click(cx.listener(|this, _, window, cx| {
                super::dialog::open_add_field_dialog(this, window, cx);
            }));
        let reset_btn = Button::new("schema-reset")
            .ghost()
            .small()
            .icon(IconName::RotateCcw)
            .label("重置")
            .disabled(!dirty)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.discard_schema_draft(&reset_table, cx);
            }));
        let save_btn = Button::new("schema-save")
            .primary()
            .small()
            .icon(IconName::Save)
            .label("保存")
            .disabled(!dirty)
            .on_click(cx.listener(|this, _, _, cx| this.save_schema_draft(cx)));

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
                    .gap_1()
                    .flex_none()
                    .child(back_btn)
                    .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
                    .child(add_btn)
                    .child(reset_btn)
                    .child(save_btn),
            );

        let meta_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .w_full()
            .text_size(px(10.5))
            .text_color(p.muted)
            .child("拖放整行或 ↑↓ 调整顺序");

        let panel = self.render_schema_fields_panel(window, &table_name, &fields, row_width, p, cx);

        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .pt_3()
            .pb_2()
            .gap_2()
            .child(title_row)
            .child(meta_row);
        if let Some(err) = draft_error {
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
                    .child(icon(IconName::TriangleAlert, 14., p.danger))
                    .child(div().flex_1().child(err)),
            );
        }
        page = page.child(panel);
        if let Some(root_message) = self
            .workspace
            .find_message(&table.row_message_name)
            .cloned()
        {
            page = page.child(self.render_nested_definitions(&root_message, &p, cx));
        }
        page.into_any_element()
    }

    /// 可复用的字段草稿面板：已有表的表结构页与新建表标签页共用拖放、编辑、删除和空态。
    pub(crate) fn render_schema_fields_panel(
        &mut self,
        window: &Window,
        table_name: &str,
        fields: &[EditableField],
        row_width: f32,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let table_name = table_name.to_string();
        let field_count = fields.len();
        let max_row_requirement = fields
            .iter()
            .map(|field| schema_field_full_row_requirement(window, field))
            .fold(0., f32::max);
        let action_column_width = schema_action_column_width(row_width, max_row_requirement);
        let compact_actions = action_column_width == SCHEMA_COMPACT_ACTION_COLUMN_WIDTH;
        if !cx.has_active_drag() && self.schema_field_drag.is_some() {
            self.schema_field_drag = None;
        }
        let dragging_number = if cx.has_active_drag() {
            self.schema_field_drag
                .as_ref()
                .map(|drag| drag.field_number)
        } else {
            None
        };
        let column_header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .h(px(30.))
            .px_3()
            .flex_none()
            .bg(p.header)
            .border_b_1()
            .border_color(p.border)
            .text_size(px(10.))
            .text_color(p.muted)
            .child(div().w(px(50.)).flex_none().child("顺序"))
            .child(div().flex_1().child("字段"))
            .child(
                div()
                    .w(px(action_column_width))
                    .flex_none()
                    .text_align(TextAlign::Right)
                    .child("操作"),
            );

        let mut list = div()
            .id("schema-field-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();

        if fields.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_12()
                    .child(
                        div()
                            .text_color(p.text2)
                            .text_size(px(13.))
                            .child("这张表还没有字段"),
                    )
                    .child(
                        Button::new("schema-empty-add")
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .label("添加第一个字段")
                            .on_click(cx.listener(|this, _, window, cx| {
                                super::dialog::open_add_field_dialog(this, window, cx);
                            })),
                    ),
            );
        }

        for (idx, field) in fields.iter().enumerate() {
            let compact_row =
                !schema_field_uses_full_layout(window, field, row_width, action_column_width);
            let field_name = field.name.clone();
            let edit_table = table_name.clone();
            let edit_field = field_name.clone();
            let delete_table = table_name.clone();
            let delete_field = field_name.clone();
            let up_table = table_name.clone();
            let down_table = table_name.clone();
            let up_enabled = idx > 0;
            let down_enabled = idx + 1 < field_count;
            let up_insert = idx.saturating_sub(1);
            let down_insert = idx + 2;

            let field_name_element = div()
                .font_family(CODE_FONT)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(p.text)
                .min_w_0()
                .max_w_full()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(field_name.clone())
                .id(SharedString::from(format!("schema-field-name-{idx}")))
                .test_support();

            let up_btn = icon_action(
                SharedString::from(format!("schema-up-{idx}")),
                "上移一位",
                IconName::ArrowUp,
                up_enabled,
                p,
            );
            let up_btn = if up_enabled {
                up_btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.reorder_schema_draft_field(&up_table, idx, up_insert, cx);
                }))
            } else {
                up_btn
            };
            let down_btn = icon_action(
                SharedString::from(format!("schema-down-{idx}")),
                "下移一位",
                IconName::ArrowDown,
                down_enabled,
                p,
            );
            let down_btn = if down_enabled {
                down_btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.reorder_schema_draft_field(&down_table, idx, down_insert, cx);
                }))
            } else {
                down_btn
            };

            let field_content = if compact_row {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(field_name_element)
            } else {
                let mut badges = div().flex().flex_row().items_center().flex_wrap().gap_1();
                if field.primary_key {
                    badges = badges.child(tag(
                        if field.auto_increment {
                            "PK · 自增"
                        } else {
                            "PK"
                        },
                        p.accent_soft,
                        p.accent_text,
                        &p,
                    ));
                    if field.auto_increment {
                        let start = field.auto_increment_start.unwrap_or(1);
                        if start > 1 {
                            let label = format!("起点 {start}");
                            badges = badges.child(tag(&label, p.header, p.text2, &p));
                        }
                    }
                }
                if field.index {
                    badges = badges.child(tag("索引", p.header, p.text2, &p));
                }
                if field.export == ExportTarget::Both {
                    badges = badges.child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child("导出 c,s"),
                    );
                } else {
                    let (ebg, efg) = export_colors(&p, field.export);
                    badges = badges.child(tag(field.export.as_str(), ebg, efg, &p));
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
                            .child(field_name_element)
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .text_size(px(11.))
                                    .text_color(p.text2)
                                    .child(describe_editable_type(&field.field_type)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("schema-tag-{idx}")))
                                    .font_family(CODE_FONT)
                                    .text_size(px(10.5))
                                    .text_color(p.muted)
                                    .tooltip(|_, cx| {
                                        cx.new(|_| TextTooltip {
                                            text: "Protobuf 字段标签（tag），重排 / 改名时不变",
                                        })
                                        .into()
                                    })
                                    .child(format!("#{}", field.number))
                                    .test_support(),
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
            };

            let actions = if compact_actions {
                let edit_btn = icon_action(
                    SharedString::from(format!("schema-edit-{idx}")),
                    "编辑字段",
                    IconName::SquarePen,
                    true,
                    p,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    super::dialog::open_edit_field_dialog(
                        this,
                        &edit_table,
                        &edit_field,
                        window,
                        cx,
                    );
                }));
                let delete_enabled = !field.primary_key;
                let delete_btn = icon_action(
                    SharedString::from(format!("schema-delete-{idx}")),
                    if field.primary_key {
                        "主键字段不可删除"
                    } else {
                        "删除字段"
                    },
                    if field.primary_key {
                        IconName::Lock
                    } else {
                        IconName::Trash
                    },
                    delete_enabled,
                    p,
                );
                let delete_btn = if delete_enabled {
                    delete_btn.on_click(cx.listener(move |this, _, window, cx| {
                        super::dialog::open_delete_field_dialog(
                            this,
                            &delete_table,
                            &delete_field,
                            window,
                            cx,
                        );
                    }))
                } else {
                    delete_btn
                };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .w(px(action_column_width))
                    .flex_none()
                    .child(up_btn)
                    .child(down_btn)
                    .child(edit_btn)
                    .child(delete_btn)
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .w(px(action_column_width))
                    .flex_none()
                    .child(up_btn)
                    .child(down_btn)
                    .child(
                        Button::new(SharedString::from(format!("schema-edit-{idx}")))
                            .outline()
                            .small()
                            .compact()
                            .w(px(SCHEMA_EDIT_BUTTON_WIDTH))
                            .icon(IconName::SquarePen)
                            .label("编辑")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                super::dialog::open_edit_field_dialog(
                                    this,
                                    &edit_table,
                                    &edit_field,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("schema-delete-{idx}")))
                            .ghost()
                            .small()
                            .compact()
                            .w(px(SCHEMA_DELETE_BUTTON_WIDTH))
                            .icon(if field.primary_key {
                                IconName::Lock
                            } else {
                                IconName::Trash
                            })
                            .label(if field.primary_key {
                                "不可删"
                            } else {
                                "删除"
                            })
                            .disabled(field.primary_key)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                super::dialog::open_delete_field_dialog(
                                    this,
                                    &delete_table,
                                    &delete_field,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element()
            };

            let is_dragged = dragging_number == Some(field.number);
            let row = div()
                .id(SharedString::from(format!("schema-row-{idx}")))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .h(px(SCHEMA_ROW_HEIGHT))
                .px_3()
                .bg(p.panel)
                .border_b_1()
                .border_color(p.border)
                .cursor(CursorStyle::OpenHand)
                .when(!is_dragged, move |el| {
                    el.hover(move |style| style.bg(p.header))
                })
                .when(is_dragged, |el| el.bg(p.accent_soft).opacity(0.45))
                .on_drag(
                    SchemaFieldDragPayload {
                        field: field.clone(),
                        ordinal: idx + 1,
                        width: row_width,
                        action_column_width,
                    },
                    |drag: &SchemaFieldDragPayload, _offset, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| SchemaFieldDragPreview {
                            field: drag.field.clone(),
                            ordinal: drag.ordinal,
                            width: drag.width,
                            action_column_width: drag.action_column_width,
                        })
                    },
                )
                .on_drag_move(cx.listener(
                    move |this, event: &DragMoveEvent<SchemaFieldDragPayload>, _, cx| {
                        if !event.bounds.contains(&event.event.position) {
                            return;
                        }
                        let pointer_y = f32::from(event.event.position.y);
                        let center_y = f32::from(event.bounds.origin.y)
                            + f32::from(event.bounds.size.height) * 0.5;
                        let payload = event.drag(cx).clone();
                        // 实时重排：跨过行中线时立即换位，其他行以滑动动画让出位置。
                        this.drag_schema_field_over_row(&payload, idx, pointer_y >= center_y, cx);
                    },
                ))
                .on_drop(
                    cx.listener(|this, payload: &SchemaFieldDragPayload, _, cx| {
                        this.finish_schema_field_drag(payload, cx);
                    }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .w(px(50.))
                        .flex_none()
                        .child(icon(IconName::GripVertical, 13., p.muted))
                        .child(schema_ordinal_badge(idx + 1, &p)),
                )
                .child(field_content)
                .child(actions);
            // 换位后的行从旧位置滑动到新槽位：一帧内用 `top` 偏移回旧位置，再用动画归零。
            let motion = self.schema_row_motions.get(&field.number).copied();
            if let Some(motion) = motion {
                let from = motion.from;
                let motion_id = SharedString::from(format!(
                    "schema-row-motion-{}-{}",
                    field.number, motion.seq
                ));
                list = list.child(row.with_animation(
                    motion_id,
                    Animation::new(std::time::Duration::from_millis(210)).with_easing(ease_in_out),
                    move |el, t| el.top(px(from * (1.0 - t))),
                ));
            } else {
                list = list.child(row);
            }
        }

        let panel = div()
            .id("schema-fields-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.panel)
            .overflow_hidden()
            .child(column_header)
            .child(list)
            .test_support();

        panel.into_any_element()
    }

    /// 表结构页的「嵌套定义」区：把本表的嵌套枚举 / 对象放在同一处直接编辑。
    fn render_nested_definitions(
        &mut self,
        root: &EditableMessage,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let root_owner = root.name.clone();
        let total = count_nested_definitions(root);
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .bg(p.header)
            .border_b_1()
            .border_color(p.border)
            .child(icon(IconName::Shapes, 13., p.muted))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child("嵌套定义"),
            )
            .when(total > 0, |el| {
                el.child(tag(&total.to_string(), p.accent_soft, p.accent_text, p))
            });
        let enum_owner = root_owner.clone();
        let object_owner = root_owner;
        header = header.child(
            div()
                .ml_auto()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    Button::new("schema-add-nested-enum")
                        .ghost()
                        .small()
                        .compact()
                        .icon(IconName::Plus)
                        .label("嵌套枚举")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            super::dialog::open_new_nested_enum_dialog(
                                this,
                                &enum_owner,
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("schema-add-nested-object")
                        .ghost()
                        .small()
                        .compact()
                        .icon(IconName::Plus)
                        .label("嵌套对象")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            super::dialog::open_new_nested_object_dialog(
                                this,
                                &object_owner,
                                window,
                                cx,
                            );
                        })),
                ),
        );

        let body = if total == 0 {
            div()
                .px_3()
                .py_4()
                .text_size(px(11.5))
                .text_color(p.muted)
                .child(
                    "还没有嵌套定义。枚举和对象都可以直接建在这张表里，建好后在上面的字段里就能选到。",
                )
                .into_any_element()
        } else {
            self.render_owned_nested_types(root, 0, p, cx)
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .max_h(px(248.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.panel)
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .id("schema-nested-list")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_owned_nested_types(
        &mut self,
        message: &EditableMessage,
        depth: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut column = div().flex().flex_col().w_full();
        for enumeration in &message.nested_enums {
            let enum_path = format!("{}.{}", message.name, enumeration.name);
            column =
                column.child(self.render_nested_enum_row(&enum_path, enumeration, depth, p, cx));
        }
        for child in &message.nested_messages {
            column = column.child(self.render_nested_object_block(child, depth, p, cx));
        }
        column.into_any_element()
    }

    fn render_nested_enum_row(
        &mut self,
        enum_path: &str,
        enumeration: &EditableEnum,
        depth: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut preview = enumeration
            .variants
            .iter()
            .take(6)
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        if enumeration.variants.len() > 6 {
            preview.push_str(" · …");
        }
        let enum_path_owned = enum_path.to_string();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .pl(px(12. + depth as f32 * 16.))
            .pr_2()
            .py(px(5.))
            .border_b_1()
            .border_color(p.border)
            .hover(move |style| style.bg(p.hover))
            .child(icon(IconName::Braces, 12., p.accent_text))
            .child(
                div()
                    .font_family(CODE_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child(enumeration.name.clone()),
            )
            .child(tag("枚举", p.accent_soft, p.accent_text, p))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(format!("{} 项", enumeration.variants.len())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child(preview),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "schema-nested-enum-edit-{enum_path}"
                )))
                .ghost()
                .small()
                .compact()
                .icon(IconName::SquarePen)
                .label("编辑")
                .on_click(cx.listener(move |this, _, window, cx| {
                    super::dialog::open_edit_enum_dialog(this, &enum_path_owned, window, cx);
                })),
            )
            .into_any_element()
    }

    fn render_nested_object_block(
        &mut self,
        object: &EditableMessage,
        depth: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = object.name.clone();
        let short = path.rsplit('.').next().unwrap_or(&path).to_string();
        let field_count = object.fields.len();

        let add_field_path = path.clone();
        let add_enum_owner = path.clone();
        let add_object_owner = path.clone();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .pl(px(12. + depth as f32 * 16.))
            .pr_2()
            .py(px(5.))
            .child(icon(IconName::Box, 12., p.muted))
            .child(
                div()
                    .font_family(CODE_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child(short),
            )
            .child(tag("对象", p.header, p.text2, p))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(format!("{field_count} 字段")),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(SharedString::from(format!(
                            "schema-nested-obj-add-field-{path}"
                        )))
                        .ghost()
                        .small()
                        .compact()
                        .label("＋ 字段")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                super::dialog::open_add_object_field_dialog(
                                    this,
                                    &add_field_path,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "schema-nested-obj-add-enum-{path}"
                        )))
                        .ghost()
                        .small()
                        .compact()
                        .label("＋ 枚举")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                super::dialog::open_new_nested_enum_dialog(
                                    this,
                                    &add_enum_owner,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "schema-nested-obj-add-object-{path}"
                        )))
                        .ghost()
                        .small()
                        .compact()
                        .label("＋ 对象")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                super::dialog::open_new_nested_object_dialog(
                                    this,
                                    &add_object_owner,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    ),
            );

        let mut column = div().flex().flex_col().w_full().child(header);
        for field in &object.fields {
            let field_name = field.name.clone();
            let edit_path = path.clone();
            let delete_path = path.clone();
            let edit_field = field_name.clone();
            let delete_field = field_name.clone();
            column = column.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pl(px(32. + depth as f32 * 16.))
                    .pr_2()
                    .py(px(4.))
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(11.5))
                            .text_color(p.text)
                            .child(field_name.clone()),
                    )
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(10.5))
                            .text_color(p.text2)
                            .child(describe_editable_type(&field.field_type)),
                    )
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child(format!("#{}", field.number)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(field.desc.clone()),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "schema-nested-field-edit-{path}-{field_name}"
                        )))
                        .ghost()
                        .small()
                        .compact()
                        .label("编辑")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                super::dialog::open_edit_object_field_dialog(
                                    this,
                                    &edit_path,
                                    &edit_field,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "schema-nested-field-delete-{path}-{field_name}"
                        )))
                        .ghost()
                        .small()
                        .compact()
                        .label("删除")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                super::dialog::open_delete_object_field_dialog(
                                    this,
                                    &delete_path,
                                    &delete_field,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        }
        if !object.nested_enums.is_empty() || !object.nested_messages.is_empty() {
            column = column.child(self.render_owned_nested_types(object, depth + 1, p, cx));
        }
        column.into_any_element()
    }

    // ---------------------------------------------------------------------
    // 右侧属性抽屉
    // ---------------------------------------------------------------------

    pub(crate) fn render_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let inspector_width = self.inspector_width;
        let resolved = self.active_table_schema().and_then(|table| {
            let selected_pk = self.selected_pk.clone()?;
            let row = self.find_row(&table, &selected_pk)?.clone();
            Some((table, selected_pk, row))
        });
        let Some((table, selected_pk, row)) = resolved else {
            return div()
                .relative()
                .flex()
                .flex_col()
                .w(px(inspector_width))
                .flex_none()
                .h_full()
                .bg(p.panel)
                .border_l_1()
                .border_color(p.border)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.clear_selection_on_blank_click(window, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(10.))
                        .flex_none()
                        .border_b_1()
                        .border_color(p.border)
                        .child(icon(IconName::PanelRight, 14., p.muted))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(12.5))
                                .text_color(p.text)
                                .child("属性"),
                        )
                        .child(div().text_size(px(10.5)).text_color(p.muted).child("未选择行")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .px_6()
                        .child(icon(IconName::PanelRight, 24., p.muted))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text2)
                                .child("选择一行查看属性"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.muted)
                                .text_align(TextAlign::Center)
                                .child("点击网格单元格即可在这里查看和编辑；点击空白区域或按 Esc 可取消选择。"),
                        ),
                )
                .child(inspector_resize_handle(inspector_width, p, cx))
                .into_any_element();
        };
        self.sync_inspector_edits(&table, &row, &selected_pk, window, cx);
        let title_name = row
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let focus_field = self.focus_field.clone();

        let mut leaves: Vec<InspectorLeaf> = Vec::new();
        collect_inspector_leaves(&table.fields, &[], &mut leaves);

        let mut body = div()
            .id("inspector-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();

        for leaf in &leaves {
            let value = get_json_path(&row, &leaf.path)
                .cloned()
                .unwrap_or(JsonValue::Null);
            let is_focus = focus_field.as_deref() == Some(leaf.top_field.as_str());

            let mut heading = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(11.5))
                        .text_color(p.text)
                        .child(leaf.label.clone()),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(describe_schema_type(&leaf.field.kind)),
                );
            if leaf.field.primary_key {
                heading = heading.child(tag(
                    if leaf.field.auto_increment {
                        "PK · 自增"
                    } else {
                        "PK"
                    },
                    p.accent_soft,
                    p.accent_text,
                    &p,
                ));
            }
            if leaf.field.export != ExportTarget::Both {
                let (ebg, efg) = export_colors(&p, leaf.field.export);
                heading = heading.child(tag(leaf.field.export.as_str(), ebg, efg, &p));
            }

            let value_row = match &leaf.field.kind {
                FieldKind::Scalar(scalar) => {
                    let inline_editable = !leaf.field.primary_key
                        && !matches!(scalar, ScalarType::Bool | ScalarType::Bytes);
                    if inline_editable {
                        // 可直接写入的基本类型：常驻输入框，Enter / 失焦即保存，不再有「编辑」按钮。
                        let control = self
                            .inspector_text_edits
                            .iter()
                            .find(|edit| {
                                edit.table_name == table.name
                                    && edit.pk == selected_pk
                                    && edit.path == leaf.path
                            })
                            .map(|edit| (edit.input.clone(), edit.error.clone()));
                        match control {
                            Some((input, error)) => {
                                let mut column = div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .w_full()
                                    .child(Input::new(&input).small().w_full());
                                if let Some(err) = error {
                                    column = column.child(
                                        div().text_color(p.danger).text_size(px(10.5)).child(err),
                                    );
                                }
                                column.into_any_element()
                            }
                            None => div().into_any_element(),
                        }
                    } else {
                        let text = match scalar {
                            ScalarType::Bool => value
                                .as_bool()
                                .map(|boolean| boolean.to_string())
                                .unwrap_or_default(),
                            ScalarType::Bytes => format!(
                                "<{} bytes>",
                                value.as_array().map(|array| array.len()).unwrap_or(0)
                            ),
                            _ => json_val_plain(&value),
                        };
                        let is_string = matches!(scalar, ScalarType::String);
                        let text_element = div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .when(is_string, |el| el.whitespace_normal().line_clamp(4))
                            .when(!is_string, |el| el.text_ellipsis().whitespace_nowrap())
                            .text_size(px(12.))
                            .font_family(if is_string { UI_FONT } else { CODE_FONT })
                            .text_color(if text.is_empty() { p.muted } else { p.text })
                            .child(if text.is_empty() {
                                "（空）".to_string()
                            } else {
                                text
                            });
                        let mut row_el = div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(text_element);
                        if !leaf.field.primary_key {
                            if *scalar == ScalarType::Bytes {
                                row_el = row_el.child(
                                    div().text_color(p.muted).text_size(px(10.)).child("只读"),
                                );
                            } else if *scalar == ScalarType::Bool {
                                let current = value.as_bool().unwrap_or(false);
                                let pk = selected_pk.clone();
                                let path = leaf.path.clone();
                                for boolean in [true, false] {
                                    let chip = super::components::ui_chip(
                                        SharedString::from(format!(
                                            "insp-bool-{}-{}",
                                            leaf.label, boolean
                                        )),
                                        if boolean { "true" } else { "false" },
                                        current == boolean,
                                        &p,
                                    );
                                    let pk = pk.clone();
                                    let path = path.clone();
                                    row_el = row_el.child(chip.on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.set_bool_cell(&pk, &path, boolean, cx);
                                        },
                                    )));
                                }
                            }
                        }
                        row_el.into_any_element()
                    }
                }
                FieldKind::Enum(enumeration) => {
                    let current = json_val_plain(&value);
                    let pk = selected_pk.clone();
                    let path = leaf.path.clone();
                    let label = leaf.label.clone();
                    let open = self.inspector_enum_dropdown.as_ref().is_some_and(|open| {
                        open.table_name == table.name
                            && open.pk == selected_pk
                            && open.path == leaf.path
                    });
                    let row_id = SharedString::from(format!("insp-enum-{}", leaf.label));
                    let row_pk = pk.clone();
                    let row_path = path.clone();
                    // 左对齐的下拉框：占满属性列宽，文字靠左，展开后在字段下方显示可滚动列表。
                    let mut column = div().flex().flex_col().gap_1().w_full();
                    column = column.child(
                        div()
                            .id(row_id)
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .w_full()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(6.))
                            .bg(p.panel)
                            .border_1()
                            .border_color(if open { p.accent } else { p.border_strong })
                            .cursor_pointer()
                            .text_size(px(12.))
                            .hover(move |style| style.bg(p.hover))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_align(TextAlign::Left)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(if current.is_empty() { p.muted } else { p.text })
                                    .child(if current.is_empty() {
                                        "选择枚举项…".to_string()
                                    } else {
                                        current.clone()
                                    }),
                            )
                            .child(icon(IconName::ChevronsUpDown, 13., p.muted))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_inspector_enum_dropdown(&row_pk, &row_path, window, cx);
                            })),
                    );
                    if open {
                        let dropdown = self.inspector_enum_dropdown.as_ref().map(|open| {
                            (
                                open.query.clone(),
                                open.search_input.clone(),
                                open.scroll.clone(),
                            )
                        });
                        if let Some((query, search_input, scroll)) = dropdown {
                            let trimmed = query.trim().to_string();
                            let matched: Vec<(String, i32)> = if trimmed.is_empty() {
                                enumeration.variants.clone()
                            } else {
                                let names: Vec<&str> = enumeration
                                    .variants
                                    .iter()
                                    .map(|(name, _)| name.as_str())
                                    .collect();
                                ranked_type_matches(&names, &trimmed)
                                    .into_iter()
                                    .filter_map(|name| {
                                        enumeration
                                            .variants
                                            .iter()
                                            .find(|(variant, _)| variant == name)
                                            .cloned()
                                    })
                                    .collect()
                            };
                            let mut panel = div()
                                .id("inspector-enum-panel")
                                .w_full()
                                .flex()
                                .flex_col()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(p.border_strong)
                                .bg(p.panel)
                                .overflow_hidden()
                                // 下拉面板独占滚轮：内层候选区消费滚动后，不再冒泡到整条属性抽屉。
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .px_2()
                                        .py_1()
                                        .border_b_1()
                                        .border_color(p.border)
                                        .child(
                                            Input::new(&search_input)
                                                .small()
                                                .cleanable(true)
                                                .w_full(),
                                        ),
                                );
                            if matched.is_empty() {
                                panel = panel.child(
                                    div()
                                        .px_2()
                                        .py_2()
                                        .text_color(p.muted)
                                        .text_size(px(11.))
                                        .child("没有匹配的枚举项"),
                                );
                            } else {
                                let mut rows = div().flex().flex_col().w_full();
                                for (variant, number) in matched {
                                    let selected = current == variant;
                                    let pick = JsonValue::String(variant.clone());
                                    let opt_pk = pk.clone();
                                    let opt_path = path.clone();
                                    rows = rows.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "insp-enum-opt-{}-{}",
                                                label, number
                                            )))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .w_full()
                                            .h(px(27.))
                                            .flex_none()
                                            .pl_2()
                                            .pr(px(14.))
                                            .cursor_pointer()
                                            .when(selected, |el| el.bg(p.selected))
                                            .hover(move |style| {
                                                style.bg(if selected {
                                                    p.selected
                                                } else {
                                                    p.hover
                                                })
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .text_align(TextAlign::Left)
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .font_family(CODE_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(if selected {
                                                        p.accent_text
                                                    } else {
                                                        p.text
                                                    })
                                                    .child(variant),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_size(px(10.))
                                                    .text_color(p.muted)
                                                    .child(number.to_string()),
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.commit_cell_value(
                                                    &opt_pk,
                                                    &opt_path,
                                                    pick.clone(),
                                                    cx,
                                                ) {
                                                    this.inspector_enum_dropdown = None;
                                                }
                                                cx.notify();
                                            })),
                                    );
                                }
                                // 候选区固定最大高度；候选过多时右侧显示常驻滚动条。
                                panel = panel.child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .max_h(px(188.))
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .id("inspector-enum-list")
                                                .w_full()
                                                .max_h(px(188.))
                                                .overflow_y_scroll()
                                                .track_scroll(&scroll)
                                                .child(rows),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .left_0()
                                                .right_0()
                                                .bottom_0()
                                                .child(
                                                    Scrollbar::new(&scroll)
                                                        .id("inspector-enum-scrollbar")
                                                        .axis(ScrollbarAxis::Vertical)
                                                        .mode(ScrollbarMode::Always)
                                                        .viewport_from_layout(),
                                                ),
                                        ),
                                );
                            }
                            column = column.child(panel);
                        }
                    }
                    column.into_any_element()
                }
                FieldKind::Ref(reference) => {
                    let text = format_ref_value(reference, &value, &self.display_names);
                    let pk = selected_pk.clone();
                    let path = leaf.path.clone();
                    let label = leaf.label.clone();
                    let reference_clone = reference.clone();
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(p.accent_text)
                                .text_size(px(11.5))
                                .child(text),
                        )
                        .child(
                            Button::new(SharedString::from(format!("insp-ref-{}", leaf.label)))
                                .ghost()
                                .small()
                                .compact()
                                .icon(IconName::Search)
                                .label("选择")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_ref_picker(
                                        &pk,
                                        &path,
                                        &label,
                                        &reference_clone,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element()
                }
                FieldKind::List(_) => {
                    let text = format_list_value(&leaf.field, &value, &self.display_names);
                    let pk = selected_pk.clone();
                    let column = GridColumn {
                        col_name: leaf.top_field.clone(),
                        path: leaf.path.clone(),
                        label: leaf.label.clone(),
                        kind: GridKind::List(leaf.field.clone()),
                        primary_key: false,
                        export: leaf.field.export,
                        desc: leaf.field.desc.clone(),
                        sortable: false,
                    };
                    let field_clone = leaf.field.clone();
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .text_color(if text.is_empty() { p.muted } else { p.text })
                                .child(if text.is_empty() {
                                    "（空列表）".to_string()
                                } else {
                                    text
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("insp-list-{}", leaf.label)))
                                .ghost()
                                .small()
                                .compact()
                                .icon(IconName::List)
                                .label("编辑")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_list_editor(&pk, &column, &field_clone, window, cx);
                                })),
                        )
                        .into_any_element()
                }
                FieldKind::Object(_) => div().into_any_element(),
            };

            let mut section = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px_3()
                .py(px(9.))
                .border_b_1()
                .border_color(p.border)
                .when(is_focus, |el| el.bg(p.accent_soft))
                .child(heading);
            if !leaf.field.desc.is_empty() {
                section = section.child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(10.5))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(leaf.field.desc.clone()),
                );
            }
            body = body.child(section.child(value_row));
        }

        // 反向引用：扁平列表，限制首屏渲染量，避免大库下发出成千上万个节点。
        let backlinks = self.backlinks.clone();
        let mut back = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .px_3()
            .py(px(9.))
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(11.5))
                            .text_color(p.text)
                            .child("反向引用"),
                    )
                    .child(tag(
                        &format!("{} 处", backlinks.len()),
                        if backlinks.is_empty() {
                            p.header
                        } else {
                            p.accent_soft
                        },
                        if backlinks.is_empty() {
                            p.muted
                        } else {
                            p.accent_text
                        },
                        &p,
                    )),
            );
        if backlinks.is_empty() {
            back = back.child(
                div()
                    .text_color(p.muted)
                    .text_size(px(10.5))
                    .child("暂无其他配置表引用这一行。"),
            );
        } else {
            for hit in backlinks.iter().take(100) {
                let source_table = hit.source_table.clone();
                let source_pk = hit.source_pk_display.clone();
                back = back.child(
                    div()
                        .id(SharedString::from(format!(
                            "backlink-{}-{}",
                            hit.source_table, hit.source_pk_display
                        )))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .py(px(3.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.hover))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump_to_row(&source_table, &source_pk, window, cx);
                        }))
                        .child(
                            div()
                                .font_family(CODE_FONT)
                                .text_size(px(10.5))
                                .text_color(p.accent_text)
                                .child(format!("{} #{}", hit.source_table, hit.source_pk_display)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(11.))
                                .text_color(p.text2)
                                .child(hit.source_name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(CODE_FONT)
                                .text_color(p.muted)
                                .text_size(px(9.5))
                                .child(format!("via {}", hit.source_field)),
                        ),
                );
            }
            if backlinks.len() > 100 {
                back = back.child(div().pt_1().text_size(px(10.)).text_color(p.muted).child(
                    format!("仅显示前 100 条，共 {} 条反向引用", backlinks.len()),
                ));
            }
        }
        body = body.child(back);
        // 右侧属性栏内的任何点击都不改变网格选区；这里只负责占满剩余高度。
        body = body.child(div().flex_1().min_h(px(24.)).w_full());

        let pk_for_delete = selected_pk.clone();
        let can_delete = backlinks.is_empty();
        let mut delete_btn = Button::new("inspector-delete")
            .small()
            .icon(IconName::Trash)
            .label(if can_delete {
                "删除当前行"
            } else {
                "删除当前行 · 仍被引用"
            });
        delete_btn = if can_delete {
            delete_btn.danger().outline()
        } else {
            delete_btn.ghost().disabled(true)
        };
        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap_2()
            .px_3()
            .py_2()
            .flex_none()
            .border_t_1()
            .border_color(p.border)
            .child(delete_btn.on_click(cx.listener(move |this, _, _, cx| {
                this.delete_current_row(&pk_for_delete, cx);
            })));

        div()
            .relative()
            .flex()
            .flex_col()
            .w(px(inspector_width))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .border_l_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .flex_none()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div().flex().flex_col().gap(px(1.)).min_w_0().child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .font_family(CODE_FONT)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(13.))
                                        .text_color(p.text)
                                        .child(format!(
                                            "{} #{}",
                                            table.row_message_name, selected_pk
                                        )),
                                )
                                .when(!title_name.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(p.text2)
                                            .text_size(px(11.5))
                                            .child(title_name.clone()),
                                    )
                                }),
                        ),
                    ),
            )
            .child(body)
            .child(footer)
            .child(inspector_resize_handle(inspector_width, p, cx))
            .into_any_element()
    }
    pub(crate) fn delete_current_row(&mut self, pk: &str, cx: &mut Context<Self>) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return;
        };
        let deleted_row = self.find_row(&table, pk).cloned();
        let deleted_order = self
            .all_rows
            .iter()
            .position(|row| row_pk_display(&table, row) == pk)
            .and_then(|index| self.all_orders.get(index).copied())
            .unwrap_or(0);
        match self.db.delete_row(&self.catalog, &name, pk) {
            Ok(_) => {
                if let Some(row) = deleted_row {
                    self.undo.push(super::table_view::UndoEntry::Delete {
                        table_name: name.clone(),
                        pk: pk.to_string(),
                        row,
                        order: deleted_order,
                        label: format!("删除行 #{pk}"),
                    });
                }
                self.selected_pk = None;
                self.focus_field = None;
                self.reload_table();
                self.set_toast(false, format!("已从 {name} 删除 1 行（主键 {pk}）。"));
            }
            Err(err) => self.set_toast(true, format!("删除失败：{err:#}")),
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 对象 / 枚举库
    // ---------------------------------------------------------------------

    fn render_studio(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let catalog = self.catalog.clone();
        let selected = self.studio_selected.clone();

        let mut lib = div()
            .id("studio-library-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(px(4.));
        lib = lib.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .pt_3()
                .pb_1()
                .text_size(px(10.))
                .text_color(p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("值对象  ·  {}", catalog.value_objects.len())),
        );
        if catalog.value_objects.is_empty() {
            lib = lib.child(
                div()
                    .px_3()
                    .pb_1()
                    .text_color(p.muted)
                    .text_size(px(11.))
                    .child("还没有自定义值对象。"),
            );
        }
        for object in &catalog.value_objects {
            let is_selected = selected == Some(StudioSelection::Object(object.name.clone()));
            let name = object.name.clone();
            lib = lib.child(
                div()
                    .id(SharedString::from(format!("studio-obj-{}", object.name)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .mx_2()
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(is_selected, |el| el.bg(p.selected))
                    .hover(move |style| style.bg(if is_selected { p.selected } else { p.hover }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.studio_selected = Some(StudioSelection::Object(name.clone()));
                        cx.notify();
                    }))
                    .child(icon(
                        IconName::Box,
                        13.,
                        if is_selected { p.accent_text } else { p.muted },
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_family(CODE_FONT)
                            .text_size(px(12.))
                            .text_color(if is_selected { p.accent_text } else { p.text })
                            .child(object.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(CODE_FONT)
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child(format!("{} 字段", object.fields.len())),
                    ),
            );
        }
        lib = lib.child(
            div()
                .flex()
                .items_center()
                .px_3()
                .pt_4()
                .pb_1()
                .text_size(px(10.))
                .text_color(p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("枚举  ·  {}", catalog.enums.len())),
        );
        if catalog.enums.is_empty() {
            lib = lib.child(
                div()
                    .px_3()
                    .pb_1()
                    .text_color(p.muted)
                    .text_size(px(11.))
                    .child("还没有枚举定义。"),
            );
        }
        for enumeration in &catalog.enums {
            let is_selected =
                selected == Some(StudioSelection::Enum(enumeration.proto_type_name.clone()));
            let proto_name = enumeration.proto_type_name.clone();
            lib = lib.child(
                div()
                    .id(SharedString::from(format!(
                        "studio-enum-{}",
                        enumeration.proto_type_name
                    )))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .mx_2()
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(is_selected, |el| el.bg(p.selected))
                    .hover(move |style| style.bg(if is_selected { p.selected } else { p.hover }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.studio_selected = Some(StudioSelection::Enum(proto_name.clone()));
                        cx.notify();
                    }))
                    .child(icon(
                        IconName::Braces,
                        13.,
                        if is_selected { p.accent_text } else { p.muted },
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_family(CODE_FONT)
                            .text_size(px(12.))
                            .text_color(if is_selected { p.accent_text } else { p.text })
                            .child(enumeration.proto_type_name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(CODE_FONT)
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child(format!("{} 项", enumeration.variants.len())),
                    ),
            );
        }

        let left_panel = div()
            .flex()
            .flex_col()
            .w(px(244.))
            .flex_none()
            .h_full()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .py_3()
                    .flex_none()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(icon(IconName::Shapes, 14., p.muted))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(12.))
                                    .text_color(p.text)
                                    .child("对象与枚举"),
                            )
                            .child(
                                div()
                                    .ml_auto()
                                    .font_family(CODE_FONT)
                                    .text_size(px(10.))
                                    .text_color(p.muted)
                                    .child(format!(
                                        "{} 对象 · {} 枚举",
                                        catalog.value_objects.len(),
                                        catalog.enums.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                div().flex_1().child(
                                    Button::new("studio-new-object")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("新建对象")
                                        .w_full()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            super::dialog::open_new_object_dialog(this, window, cx);
                                        })),
                                ),
                            )
                            .child(
                                div().flex_1().child(
                                    Button::new("studio-new-enum")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("新建枚举")
                                        .w_full()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            super::dialog::open_new_enum_dialog(this, window, cx);
                                        })),
                                ),
                            ),
                    ),
            )
            .child(lib);

        let mut detail = div()
            .id("studio-detail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll();
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(920.))
            .p_4();

        match selected {
            Some(StudioSelection::Object(name)) => {
                if let Some(object) = catalog.find_value_object(&name).cloned() {
                    let object_name = object.name.clone();
                    content = content.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(icon(IconName::Box, 17., p.muted))
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(17.))
                                    .text_color(p.text)
                                    .child(object.name.clone()),
                            )
                            .child(tag("值对象", p.accent_soft, p.accent_text, &p))
                            .child(tag(
                                &format!("{} 个字段", object.fields.len()),
                                p.header,
                                p.text2,
                                &p,
                            ))
                            .child(
                                div()
                                    .ml_auto()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("studio-add-field")
                                            .outline()
                                            .small()
                                            .icon(IconName::Plus)
                                            .label("添加字段")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                super::dialog::open_add_object_field_dialog(
                                                    this,
                                                    &object_name,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("studio-delete-object")
                                            .ghost()
                                            .small()
                                            .icon(IconName::Trash)
                                            .label("删除值对象")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                super::dialog::open_delete_value_object_dialog(
                                                    this, &name, cx,
                                                );
                                            })),
                                    ),
                            ),
                    );
                    let mut field_panel = div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.panel)
                        .overflow_hidden();
                    for field in &object.fields {
                        field_panel = field_panel.child(schema_field_tree(field, 0, &p));
                    }
                    content = content.child(field_panel);
                    content = content.child(usage_card(
                        "使用此对象的配置表",
                        &object_usage(&catalog, &object.name),
                        &p,
                        cx,
                    ));
                }
            }
            Some(StudioSelection::Enum(proto_name)) => {
                if let Some(enumeration) = catalog
                    .enums
                    .iter()
                    .find(|item| item.proto_type_name == proto_name)
                    .cloned()
                {
                    let enum_name = enumeration.proto_type_name.clone();
                    let enum_for_delete = enum_name.clone();
                    content = content.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(icon(IconName::Braces, 17., p.muted))
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(17.))
                                    .text_color(p.text)
                                    .child(enumeration.name.clone()),
                            )
                            .child(tag("枚举", p.accent_soft, p.accent_text, &p))
                            .when(enumeration.owner_message.is_some(), |el| {
                                el.child(tag(
                                    &format!(
                                        "嵌套于 {}",
                                        enumeration.owner_message.clone().unwrap_or_default()
                                    ),
                                    p.header,
                                    p.text2,
                                    &p,
                                ))
                            })
                            .child(
                                div()
                                    .ml_auto()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("studio-edit-enum")
                                            .outline()
                                            .small()
                                            .icon(IconName::SquarePen)
                                            .label("编辑枚举")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                super::dialog::open_edit_enum_dialog(
                                                    this, &enum_name, window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("studio-delete-enum")
                                            .ghost()
                                            .small()
                                            .icon(IconName::Trash)
                                            .label("删除枚举")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                super::dialog::open_delete_enum_dialog(
                                                    this,
                                                    &enum_for_delete,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    );
                    content = content.child(
                        div()
                            .font_family(CODE_FONT)
                            .text_color(p.muted)
                            .text_size(px(10.5))
                            .child(format!(
                                "{} · {} 项",
                                enumeration.proto_type_name,
                                enumeration.variants.len()
                            )),
                    );
                    let mut variant_panel = div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.panel)
                        .overflow_hidden();
                    for (index, (variant_name, number)) in enumeration.variants.iter().enumerate() {
                        variant_panel = variant_panel.child(
                            div()
                                .id(SharedString::from(format!("studio-variant-{index}")))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .py(px(7.))
                                .min_h(px(34.))
                                .when(index + 1 < enumeration.variants.len(), |el| {
                                    el.border_b_1().border_color(p.border)
                                })
                                .child(
                                    div()
                                        .font_family(CODE_FONT)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(12.))
                                        .text_color(p.text)
                                        .child(variant_name.clone()),
                                )
                                .when(*number == 0, |el| {
                                    el.child(tag("默认值", p.warn_soft, p.warn, &p))
                                })
                                .child(
                                    div()
                                        .ml_auto()
                                        .font_family(CODE_FONT)
                                        .text_size(px(11.))
                                        .text_color(p.text2)
                                        .child(format!("= {number}")),
                                ),
                        );
                    }
                    content = content.child(variant_panel);
                    content = content.child(usage_card(
                        "使用此枚举的配置表",
                        &enum_usage(&catalog, &enumeration.proto_type_name),
                        &p,
                        cx,
                    ));
                }
            }
            None => {
                content = content.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .pt(px(120.))
                        .w_full()
                        .child(icon(IconName::Shapes, 28., p.muted))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(15.))
                                .text_color(p.text)
                                .child("选择一个对象或枚举"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.muted)
                                .child("在左侧定义可复用的值对象与枚举，供配置表字段引用。"),
                        ),
                );
            }
        }
        detail = detail.child(content);

        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(left_panel)
            .child(detail)
            .into_any_element()
    }
}

struct InspectorLeaf {
    path: Vec<String>,
    label: String,
    top_field: String,
    field: FieldSchema,
}

fn collect_inspector_leaves(
    fields: &[FieldSchema],
    prefix: &[String],
    out: &mut Vec<InspectorLeaf>,
) {
    for f in fields {
        let mut path = prefix.to_vec();
        path.push(f.name.clone());
        let top = path.first().cloned().unwrap_or_default();
        match &f.kind {
            FieldKind::Object(obj) => {
                collect_inspector_leaves(&obj.fields, &path, out);
            }
            _ => out.push(InspectorLeaf {
                label: path.join("."),
                top_field: top,
                path,
                field: f.clone(),
            }),
        }
    }
}

fn tag(label: &str, bg: Hsla, fg: Hsla, _p: &super::app::Palette) -> AnyElement {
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

fn schema_ordinal_badge(index: usize, p: &super::app::Palette) -> AnyElement {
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

fn usage_card(
    title: &str,
    users: &[&TableSchema],
    p: &super::app::Palette,
    cx: &mut Context<LubanEvoApp>,
) -> AnyElement {
    let mut list = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .font_family(CODE_FONT)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(11.5))
                .text_color(p.text)
                .child(title.to_string()),
        )
        .child(tag(&format!("{} 张表", users.len()), p.header, p.muted, p));
    if users.is_empty() {
        list = list.child(
            div()
                .text_color(p.muted)
                .text_size(px(11.))
                .child("暂未被任何配置表使用"),
        );
    } else {
        for table in users {
            let name = table.name.clone();
            list = list.child(
                Button::new(SharedString::from(format!("usage-{}", table.name)))
                    .outline()
                    .small()
                    .compact()
                    .icon(IconName::Table2)
                    .label(table.name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_table(&name, window, cx);
                    })),
            );
        }
    }
    div()
        .flex()
        .flex_col()
        .w_full()
        .pt_3()
        .child(list)
        .into_any_element()
}

fn schema_field_tree(field: &FieldSchema, depth: usize, p: &super::app::Palette) -> AnyElement {
    let mut row = div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .pl(px(12. + depth as f32 * 16.))
        .pr_3()
        .py(px(7.))
        .min_h(px(36.))
        .w_full()
        .bg(p.panel)
        .border_b_1()
        .border_color(p.border)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .child(field.name.clone()),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(11.))
                        .text_color(p.text2)
                        .child(describe_schema_type(&field.kind)),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .child(format!("#{}", field.number)),
                )
                .when(field.primary_key, |el| {
                    el.child(tag(
                        if field.auto_increment {
                            "PK · 自增"
                        } else {
                            "PK"
                        },
                        p.accent_soft,
                        p.accent_text,
                        p,
                    ))
                })
                .when(field.index, |el| {
                    el.child(tag("索引", p.header, p.text2, p))
                })
                .when(field.export == ExportTarget::Both, |el| {
                    el.child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(9.5))
                            .text_color(p.muted)
                            .child("c,s"),
                    )
                })
                .when(field.export != ExportTarget::Both, |el| {
                    let (ebg, efg) = export_colors(p, field.export);
                    el.child(tag(field.export.as_str(), ebg, efg, p))
                }),
        );
    if !field.desc.is_empty() {
        row = row.child(
            div()
                .text_color(p.muted)
                .text_size(px(10.5))
                .child(field.desc.clone()),
        );
    }
    let ref_for_info = match &field.kind {
        FieldKind::Ref(reference) => Some(reference),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Ref(reference) => Some(reference),
            _ => None,
        },
        _ => None,
    };
    if let Some(reference) = ref_for_info
        && let Some(raw) = reference
            .raw_filter
            .as_ref()
            .filter(|filter| !filter.trim().is_empty())
    {
        row = row.child(
            div()
                .text_color(p.accent_text)
                .text_size(px(10.5))
                .font_family(CODE_FONT)
                .child(format!("→ {} · {}", reference.target_table, raw.trim())),
        );
    }
    let enum_for_info = match &field.kind {
        FieldKind::Enum(enumeration) => Some(enumeration),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Enum(enumeration) => Some(enumeration),
            _ => None,
        },
        _ => None,
    };
    if let Some(enumeration) = enum_for_info {
        row = row.child(
            div()
                .font_family(CODE_FONT)
                .text_size(px(10.))
                .text_color(p.muted)
                .child(
                    enumeration
                        .variants
                        .iter()
                        .take(8)
                        .map(|(name, number)| format!("{name}={number}"))
                        .collect::<Vec<_>>()
                        .join("  "),
                ),
        );
    }
    match &field.kind {
        FieldKind::Object(object) => {
            for sub in &object.fields {
                row = row.child(schema_field_tree(sub, depth + 1, p));
            }
        }
        FieldKind::List(item) => {
            if let ListItemKind::Object(object) = item.as_ref() {
                for sub in &object.fields {
                    row = row.child(schema_field_tree(sub, depth + 1, p));
                }
            }
        }
        _ => {}
    }
    row.into_any_element()
}

pub fn object_usage<'a>(catalog: &'a SchemaCatalog, name: &str) -> Vec<&'a TableSchema> {
    catalog
        .tables
        .iter()
        .filter(|t| t.fields.iter().any(|f| kind_uses_object(&f.kind, name)))
        .collect()
}

fn count_nested_definitions(message: &EditableMessage) -> usize {
    message.nested_enums.len()
        + message
            .nested_messages
            .iter()
            .map(|child| 1 + count_nested_definitions(child))
            .sum::<usize>()
}

pub fn enum_usage<'a>(catalog: &'a SchemaCatalog, proto_name: &str) -> Vec<&'a TableSchema> {
    catalog
        .tables
        .iter()
        .filter(|t| t.fields.iter().any(|f| kind_uses_enum(&f.kind, proto_name)))
        .collect()
}

fn kind_uses_object(kind: &FieldKind, name: &str) -> bool {
    match kind {
        FieldKind::Object(obj) => object_uses(obj, name),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Object(obj) => object_uses(obj, name),
            _ => false,
        },
        _ => false,
    }
}

fn object_uses(obj: &ObjectSchema, name: &str) -> bool {
    obj.name == name || obj.fields.iter().any(|f| kind_uses_object(&f.kind, name))
}

fn kind_uses_enum(kind: &FieldKind, proto_name: &str) -> bool {
    match kind {
        FieldKind::Enum(en) => en.proto_type_name == proto_name,
        FieldKind::Object(obj) => obj
            .fields
            .iter()
            .any(|f| kind_uses_enum(&f.kind, proto_name)),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Enum(en) => en.proto_type_name == proto_name,
            ListItemKind::Object(obj) => obj
                .fields
                .iter()
                .any(|f| kind_uses_enum(&f.kind, proto_name)),
            _ => false,
        },
        _ => false,
    }
}

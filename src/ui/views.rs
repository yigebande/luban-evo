//! 主页面板：数据表格、属性抽屉与对象/枚举库。

use gpui_kit::component::Sizable;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::{
    FieldKind, FieldSchema, ListItemKind, ObjectSchema, ScalarType, SchemaCatalog, TableSchema,
};
use crate::storage::{LeafKind, SortDir};

use super::app::{LubanEvoApp, MainView, StudioSelection, export_colors};
use super::components::{Button, CODE_FONT, UI_FONT};
use super::field_form::{describe_editable_type, describe_schema_type};
use super::overlays::{EnumPicker, Overlay};
use super::schema_editor::{SchemaFieldDragPayload, SchemaFieldDragPreview, SchemaFieldDrop};
use super::table_view::{
    GridColumn, GridKind, cell_display_text, find_field_by_path, format_list_value,
    format_ref_value, get_json_path, json_val_plain, row_pk_display,
};

fn column_width(col: &GridColumn) -> f32 {
    match col.label.as_str() {
        "name" => 176.0,
        "description" => 230.0,
        _ if col.primary_key => 92.0,
        _ if col.tag() == super::table_view::GridKindTag::List => 186.0,
        _ => 150.0,
    }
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
                .child(
                    div()
                        .text_color(p.text2)
                        .text_size(px(18.))
                        .child("还没有配置表"),
                )
                .into_any_element();
        };
        let cols: Vec<GridColumn> = self.grid_columns.clone();
        let widths: Vec<f32> = cols.iter().map(column_width).collect();
        let total_width = 44.0 + widths.iter().sum::<f32>();
        let rows: Vec<JsonValue> = self.rows.clone();
        let display_names = self.display_names.clone();
        let selected_pk = self.selected_pk.clone().unwrap_or_default();
        let edit_key = self
            .editing
            .as_ref()
            .map(|e| (e.pk.clone(), e.col_name.clone(), e.input.clone()));

        // ---------------- 标题行 ----------------
        let mut add_row_btn = Button::new("table-add-row")
            .primary()
            .small()
            .label("＋ 新增行");
        add_row_btn = add_row_btn.on_click(cx.listener(|this, _, window, cx| {
            this.add_row(window, cx);
        }));
        let add_field_btn = Button::new("table-add-field")
            .outline()
            .small()
            .label("＋ 添加字段")
            .on_click(cx.listener(|this, _, window, cx| {
                super::dialog::open_add_field_dialog(this, window, cx);
            }));
        let structure_table = table.name.clone();
        let structure_btn = Button::new("table-structure")
            .outline()
            .small()
            .label("表结构")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_table_structure(&structure_table, cx);
            }));
        let undo_btn = Button::new("table-undo")
            .ghost()
            .small()
            .compact()
            .label("撤销")
            .disabled(!self.undo.can_undo())
            .on_click(cx.listener(|this, _, window, cx| this.undo_row(window, cx)));
        let redo_btn = Button::new("table-redo")
            .ghost()
            .small()
            .compact()
            .label("重做")
            .disabled(!self.undo.can_redo())
            .on_click(cx.listener(|this, _, window, cx| this.redo_row(window, cx)));

        let title_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(19.))
                            .font_family(CODE_FONT)
                            .child(table.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_family(CODE_FONT)
                            .text_color(p.text2)
                            .bg(p.header)
                            .border_1()
                            .border_color(p.border)
                            .rounded(px(4.))
                            .px_2()
                            .py(px(2.))
                            .flex_none()
                            .child(format!(
                                "{} · {}",
                                table.row_message_name, table.list_field_name
                            )),
                    )
                    .child(
                        if let Some(input) = self
                            .table_desc_edit
                            .as_ref()
                            .filter(|edit| edit.table_name == table.name)
                            .map(|edit| edit.input.clone())
                        {
                            Input::new(&input).small().w(px(360.)).into_any_element()
                        } else {
                            div()
                                .id("table-desc-edit")
                                .cursor_text()
                                .rounded(px(4.))
                                .px_1()
                                .py(px(1.))
                                .max_w(px(520.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(p.muted)
                                .text_size(px(12.))
                                .hover(|s| s.bg(p.hover))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_table_desc_edit(window, cx);
                                }))
                                .child(if table.desc.trim().is_empty() {
                                    "添加表说明…".to_string()
                                } else {
                                    table.desc.clone()
                                })
                                .into_any_element()
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .child(undo_btn)
                    .child(redo_btn)
                    .child(structure_btn)
                    .child(add_field_btn)
                    .child(add_row_btn),
            );

        // ---------------- 筛选 / 排序工具条 ----------------
        let sort_label = self.sort.as_ref().map(|s| {
            let arrow = match s.dir {
                SortDir::Asc => "升序",
                SortDir::Desc => "降序",
            };
            format!("按 {} {}", s.col_name, arrow)
        });
        let mut filter_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .child(Input::new(&self.quick_filter_input).small().w(px(236.)))
            .child(div().text_color(p.muted).text_size(px(11.)).child(format!(
                "{} 列 · {} 行 · 主键 {}",
                cols.len(),
                self.total_rows,
                table.primary_key_field
            )));
        if let Some(label) = sort_label {
            let sort_col = self
                .sort
                .as_ref()
                .map(|s| s.col_name.clone())
                .unwrap_or_default();
            filter_row = filter_row.child(
                div()
                    .id("clear-sort")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(p.accent_soft)
                    .text_color(p.accent_text)
                    .text_size(px(11.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_sort(&sort_col, cx);
                    }))
                    .child(format!("{label}  ×")),
            );
        }
        filter_row = filter_row.child(
            div()
                .ml_auto()
                .text_color(p.muted)
                .text_size(px(11.))
                .child(format!(
                    "共 {} 张表 · {}",
                    self.catalog.tables.len(),
                    super::app::table_folder_label(&table)
                )),
        );

        // ---------------- 表头 ----------------
        let sort_snapshot = self.sort.clone();
        let mut header_row = div()
            .flex()
            .flex_row()
            .items_stretch()
            .h(px(52.))
            .w_full()
            .flex_none()
            .bg(p.header)
            .border_b_1()
            .border_color(p.border_strong)
            .child(
                div()
                    .w(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .border_r_1()
                    .border_color(p.border)
                    .child("#"),
            );
        for (ci, col) in cols.iter().enumerate() {
            let width = widths[ci];
            let active_sort = sort_snapshot
                .as_ref()
                .filter(|s| s.col_name == col.col_name);
            let arrow = match active_sort.map(|s| s.dir) {
                Some(SortDir::Asc) => " ▲",
                Some(SortDir::Desc) => " ▼",
                None => "",
            };
            let mut title = div()
                .id(SharedString::from(format!("sort-{}", col.col_name)))
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.5))
                        .font_family(CODE_FONT)
                        .text_color(if active_sort.is_some() {
                            p.accent_text
                        } else {
                            p.text
                        })
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(format!("{}{}", col.label, arrow)),
                );
            if col.sortable {
                let cn = col.col_name.clone();
                title = title
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_sort(&cn, cx)));
            }
            let (ebg, efg) = export_colors(&p, col.export);
            let table_name = table.name.clone();
            let path = col.path.clone();
            let label = col.label.clone();
            let current = col.export;
            let export_btn = div()
                .id(SharedString::from(format!("export-{}", col.col_name)))
                .flex()
                .items_center()
                .rounded(px(4.))
                .px(px(4.))
                .py(px(1.))
                .bg(ebg)
                .cursor_pointer()
                .on_click(cx.listener(move |this, event, _, cx| {
                    let _ = &event;
                    this.open_export_menu(&table_name, path.clone(), label.clone(), current, cx);
                }))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_family(CODE_FONT)
                        .text_color(efg)
                        .child(format!("{} ▾", col.export.as_str())),
                );

            header_row = header_row.child(
                div()
                    .w(px(width))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .px_2()
                    .border_r_1()
                    .border_color(p.border)
                    .child(title)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(p.muted)
                                    .font_family(CODE_FONT)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(col.type_label()),
                            )
                            .child(export_btn),
                    ),
            );
        }

        // ---------------- 行 ----------------
        let mut body = div()
            .id("table-body-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll();

        if rows.is_empty() {
            let is_filtered = self.total_rows > 0;
            let mut empty = div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .py_16()
                .w_full()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.))
                        .child(if is_filtered {
                            "当前筛选没有匹配的行"
                        } else {
                            "这张表还没有配置行"
                        }),
                );
            if is_filtered {
                empty = empty.child(
                    Button::new("empty-clear-filter")
                        .outline()
                        .small()
                        .label("清除筛选")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.quick_filter.clear();
                            this.quick_filter_input
                                .update(cx, |state, cx| state.set_value("", window, cx));
                            this.reload_table();
                            cx.notify();
                        })),
                );
            } else {
                empty = empty.child(
                    Button::new("empty-add-first")
                        .primary()
                        .small()
                        .label("＋ 新增第一行")
                        .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx))),
                );
            }
            body = body.child(empty);
        } else {
            for (ri, row) in rows.iter().enumerate() {
                let pk = row_pk_display(&table, row);
                let is_selected = !pk.is_empty() && pk == selected_pk;
                let bg = if is_selected {
                    p.selected
                } else if ri % 2 == 1 {
                    p.row_alt
                } else {
                    p.panel
                };
                let mut row_el = div()
                    .id(SharedString::from(format!("row-{ri}")))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .h(px(31.))
                    .w_full()
                    .flex_none()
                    .bg(bg)
                    .border_b_1()
                    .border_color(if p.dark {
                        hsla(0., 0., 0.2, 0.22)
                    } else {
                        p.border
                    });

                let pk_for_index = pk.clone();
                row_el = row_el.child(
                    div()
                        .id(SharedString::from(format!("rowidx-{ri}")))
                        .w(px(44.))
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
                        .text_color(if is_selected { p.accent_text } else { p.muted })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_row(pk_for_index.clone(), None, cx);
                        }))
                        .child(format!("{}", ri + 1)),
                );

                for (ci, col) in cols.iter().enumerate() {
                    let width = widths[ci];
                    let is_editing = edit_key
                        .as_ref()
                        .is_some_and(|(epk, ec, _)| epk == &pk && ec == &col.col_name);

                    if is_editing {
                        let input = edit_key.as_ref().unwrap().2.clone();
                        row_el = row_el.child(
                            div()
                                .w(px(width))
                                .flex_none()
                                .flex()
                                .items_center()
                                .px_1()
                                .border_r_1()
                                .border_color(p.border)
                                .child(Input::new(&input).small().w_full()),
                        );
                        continue;
                    }

                    let text = cell_display_text(col, row, &display_names);
                    let text_color = match &col.kind {
                        GridKind::Leaf(LeafKind::Scalar(ScalarType::Bytes)) => p.muted,
                        GridKind::Leaf(LeafKind::Ref(_)) => p.accent_text,
                        GridKind::List(_) => {
                            if row
                                .get(&col.path[0])
                                .and_then(|v| v.as_array())
                                .is_some_and(|a| a.is_empty())
                            {
                                p.muted
                            } else {
                                p.text
                            }
                        }
                        _ => p.text,
                    };
                    let is_pk = col.primary_key;

                    let cell_value = get_json_path(row, &col.path)
                        .cloned()
                        .unwrap_or(JsonValue::Null);
                    let kind_for_click = col.kind.clone();
                    let col_for_picker = col.clone();
                    let pk_for_click = pk.clone();
                    let path_for_click = col.path.clone();
                    let label_for_click = col.label.clone();
                    let top_field = col.path.first().cloned().unwrap_or_default();
                    let field_for_list = find_field_by_path(&table.fields, &col.path).cloned();
                    let cell_value_for_click = cell_value.clone();

                    row_el = row_el.child(
                        div()
                            .id(SharedString::from(format!("cell-{ri}-{ci}")))
                            .w(px(width))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px_2()
                            .border_r_1()
                            .border_color(p.border)
                            .overflow_hidden()
                            .cursor(if is_pk {
                                CursorStyle::Arrow
                            } else {
                                CursorStyle::PointingHand
                            })
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                let dbl = event.click_count() >= 2;
                                if dbl && !is_pk {
                                    match &kind_for_click {
                                        GridKind::Leaf(LeafKind::Scalar(ScalarType::Bool)) => {
                                            let next =
                                                !cell_value_for_click.as_bool().unwrap_or(false);
                                            this.commit_cell_value(
                                                &pk_for_click,
                                                &path_for_click,
                                                JsonValue::Bool(next),
                                                cx,
                                            );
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
                                            this.open_enum_picker(
                                                &pk_for_click,
                                                &col_for_picker,
                                                window,
                                                cx,
                                            );
                                            return;
                                        }
                                        GridKind::Leaf(LeafKind::Ref(r)) => {
                                            this.open_ref_picker(
                                                &pk_for_click,
                                                &path_for_click,
                                                &label_for_click,
                                                &r.target_table,
                                                &r.target_field,
                                                r,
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
                                this.select_row(pk_for_click.clone(), focus, cx);
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(12.5))
                                    .text_color(if text.is_empty() { p.muted } else { text_color })
                                    .when(is_pk, |el| {
                                        el.font_family(CODE_FONT).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .when(
                                        matches!(
                                            col.kind,
                                            GridKind::Leaf(LeafKind::Scalar(ScalarType::Bool))
                                        ),
                                        |el| el.text_size(px(11.5)).font_family(CODE_FONT),
                                    )
                                    .child(text),
                            ),
                    );
                }
                body = body.child(row_el);
            }
        }

        let grid = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(6.))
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
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .min_w(px(total_width))
                            .child(header_row)
                            .child(body),
                    ),
            );

        let mut footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .pt_2()
            .text_size(px(11.))
            .text_color(p.muted);
        footer = footer.child(if rows.len() == self.total_rows {
            format!("{} 行", self.total_rows)
        } else {
            format!("筛选显示 {} / {} 行", rows.len(), self.total_rows)
        });

        let _ = window;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_4()
            .pt_3()
            .pb_2()
            .gap_2()
            .child(title_row)
            .child(filter_row)
            .child(grid)
            .child(footer)
            .into_any_element()
    }

    /// 独立的表结构页：字段的顺序、类型与去留先进入草稿，只有点「保存」才会写回 proto 与 SQLite。
    fn render_table_structure(
        &mut self,
        _window: &mut Window,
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
                .child(
                    div()
                        .text_color(p.text2)
                        .text_size(px(18.))
                        .child("还没有配置表"),
                )
                .into_any_element();
        };
        let table_name = table.name.clone();
        self.ensure_schema_draft(&table_name);
        let Some(draft) = self.schema_drafts.get(&table_name).cloned() else {
            return div().into_any_element();
        };
        let fields = draft.fields.clone();
        let dirty = draft.is_dirty();
        let draft_error = draft.error.clone();
        let row_count = self
            .row_counts
            .get(&table_name)
            .copied()
            .unwrap_or(self.total_rows);
        let field_count = fields.len();
        let pk_name = fields
            .iter()
            .find(|field| field.primary_key)
            .map(|field| field.name.clone())
            .unwrap_or_else(|| table.primary_key_field.clone());
        let drop_target = if cx.has_active_drag() {
            self.schema_field_drop
        } else {
            None
        };

        let mut title = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(19.))
                    .font_family(CODE_FONT)
                    .child(table_name.clone()),
            )
            .child(tag("表结构", p.accent_soft, p.accent_text, &p));
        if dirty {
            title = title.child(tag("未保存", p.warn_soft, p.warn, &p));
        }
        title = title.child(
            div()
                .font_family(CODE_FONT)
                .text_size(px(10.5))
                .text_color(p.text2)
                .bg(p.header)
                .border_1()
                .border_color(p.border)
                .rounded(px(4.))
                .px_2()
                .py(px(2.))
                .flex_none()
                .child(format!(
                    "{} · {}",
                    table.row_message_name, table.list_field_name
                )),
        );
        let heading = div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .flex_1()
            .child(title)
            .when(!table.desc.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(table.desc.clone()),
                )
            });
        let reset_table = table_name.clone();
        let actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .flex_none()
            .child(
                Button::new("schema-back")
                    .ghost()
                    .small()
                    .label("返回数据")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view = MainView::Table;
                        this.schema_field_drop = None;
                        this.reload_table();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("schema-add-field")
                    .outline()
                    .small()
                    .label("＋ 添加字段")
                    .on_click(cx.listener(|this, _, window, cx| {
                        super::dialog::open_add_field_dialog(this, window, cx);
                    })),
            )
            .child(
                Button::new("schema-reset")
                    .ghost()
                    .small()
                    .label("重置")
                    .disabled(!dirty)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.discard_schema_draft(&reset_table, cx);
                    })),
            )
            .child(
                Button::new("schema-save")
                    .primary()
                    .small()
                    .label("保存")
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, _, cx| this.save_schema_draft(cx))),
            );
        let meta = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .text_size(px(11.))
            .text_color(p.muted)
            .child(format!("{field_count} 个字段"))
            .child("·")
            .child(format!("{row_count} 行"))
            .child("·")
            .child(format!("主键 {pk_name}"));
        let column_header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_3()
            .pt_2()
            .pb_1()
            .text_size(px(10.5))
            .text_color(p.muted)
            .border_b_1()
            .border_color(p.border)
            .child(div().w(px(24.)).child("顺序"))
            .child(div().flex_1().child("字段"))
            .child(div().w(px(198.)).child("操作"));

        let mut list = div()
            .id("schema-field-list")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt_1();
        for (idx, field) in fields.iter().enumerate() {
            let field_name = field.name.clone();
            let edit_table = table_name.clone();
            let edit_field = field_name.clone();
            let delete_table = table_name.clone();
            let delete_field = field_name.clone();
            let up_table = table_name.clone();
            let down_table = table_name.clone();
            let up_insert = idx.saturating_sub(1);
            let down_insert = idx + 2;
            let field_count_for_down = field_count;
            let (ebg, efg) = export_colors(&p, field.export);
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
                badges = badges.child(tag("索引", p.header, p.muted, &p));
            }
            badges = badges.child(tag(field.export.as_str(), ebg, efg, &p));
            let kind_label = describe_editable_type(&field.field_type);
            let number_label = format!("#{}", field.number);
            let show_before = drop_target.is_some_and(|drop| drop.insert_at == idx);
            let show_after = idx + 1 == field_count
                && drop_target.is_some_and(|drop| drop.insert_at == field_count);
            let row = div()
                .id(SharedString::from(format!("schema-row-{idx}")))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(p.panel)
                .border_1()
                .border_color(p.border)
                .cursor_pointer()
                .hover(|s| s.bg(p.header))
                .on_drag(
                    SchemaFieldDragPayload {
                        from: idx,
                        label: field_name.clone(),
                    },
                    |drag: &SchemaFieldDragPayload, offset, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| SchemaFieldDragPreview {
                            label: drag.label.clone(),
                            offset,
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
                        let next = Some(SchemaFieldDrop {
                            insert_at: if pointer_y < center_y { idx } else { idx + 1 },
                        });
                        if this.schema_field_drop != next {
                            this.schema_field_drop = next;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(
                    cx.listener(|this, payload: &SchemaFieldDragPayload, _, cx| {
                        this.finish_schema_field_drag(payload, cx);
                    }),
                )
                .child(schema_ordinal_badge(idx + 1, &p))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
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
                                        .child(field_name),
                                )
                                .child(
                                    div()
                                        .font_family(CODE_FONT)
                                        .text_size(px(11.))
                                        .text_color(p.text2)
                                        .child(kind_label),
                                )
                                .child(tag(&number_label, p.header, p.muted, &p)),
                        )
                        .when(!field.desc.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_color(p.muted)
                                    .text_size(px(11.))
                                    .child(field.desc.clone()),
                            )
                        })
                        .child(badges),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_1()
                        .w(px(198.))
                        .flex_none()
                        .child(
                            Button::new(SharedString::from(format!("schema-up-{idx}")))
                                .ghost()
                                .small()
                                .compact()
                                .label("↑")
                                .disabled(idx == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reorder_schema_draft_field(&up_table, idx, up_insert, cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("schema-down-{idx}")))
                                .ghost()
                                .small()
                                .compact()
                                .label("↓")
                                .disabled(idx + 1 >= field_count_for_down)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reorder_schema_draft_field(
                                        &down_table,
                                        idx,
                                        down_insert,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("schema-edit-{idx}")))
                                .outline()
                                .small()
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
                                .label(if field.primary_key {
                                    "主键"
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
                        ),
                )
                .when(show_before, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(10.))
                            .right(px(10.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(p.accent),
                    )
                })
                .when(show_after, |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(10.))
                            .right(px(10.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(p.accent),
                    )
                });
            list = list.child(row);
        }

        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_4()
            .pt_3()
            .pb_2()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .w_full()
                    .child(heading)
                    .child(actions),
            )
            .child(meta);
        if let Some(err) = draft_error {
            page = page.child(
                div()
                    .rounded(px(6.))
                    .bg(p.danger_soft)
                    .px_3()
                    .py_2()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err),
            );
        }
        page.child(column_header).child(list).into_any_element()
    }

    pub(crate) fn open_enum_picker_for_field(
        &mut self,
        pk: &str,
        path: &[String],
        label: &str,
        variants: Vec<(String, i32)>,
        current: String,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        self.overlay = Some(Overlay::Enum(EnumPicker {
            table_name: table.name,
            pk: pk.to_string(),
            path: path.to_vec(),
            field_label: label.to_string(),
            variants,
            current,
        }));
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 右侧属性抽屉
    // ---------------------------------------------------------------------

    pub(crate) fn render_inspector(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let Some(table) = self.active_table_schema() else {
            return div().into_any_element();
        };
        let Some(selected_pk) = self.selected_pk.clone() else {
            return div().into_any_element();
        };
        let Some(row) = self
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == selected_pk)
            .cloned()
        else {
            return div().into_any_element();
        };
        let title_name = row
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let display_names = self.display_names.clone();
        let focus_field = self.focus_field.clone();

        let mut leaves: Vec<InspectorLeaf> = Vec::new();
        collect_inspector_leaves(&table.fields, &[], &mut leaves);

        let mut body = div()
            .id("inspector-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .p_3();

        for leaf in &leaves {
            let value = get_json_path(&row, &leaf.path)
                .cloned()
                .unwrap_or(JsonValue::Null);
            let is_focus = focus_field.as_deref() == Some(leaf.top_field.as_str());
            let mut card = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.))
                .bg(if is_focus { p.accent_soft } else { p.panel })
                .border_1()
                .border_color(if is_focus { p.accent } else { p.border });

            let (ebg, efg) = export_colors(&p, leaf.field.export);
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .child(leaf.label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_family(CODE_FONT)
                            .text_color(p.muted)
                            .child(describe_schema_type(&leaf.field.kind)),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .px(px(4.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(ebg)
                            .text_color(efg)
                            .text_size(px(10.))
                            .child(leaf.field.export.as_str()),
                    )
                    .when(leaf.field.primary_key, |el| {
                        el.child(
                            div()
                                .px(px(4.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(p.accent_soft)
                                .text_color(p.accent_text)
                                .text_size(px(10.))
                                .child(if leaf.field.auto_increment {
                                    "PK·自增"
                                } else {
                                    "PK"
                                }),
                        )
                    }),
            );
            if !leaf.field.desc.is_empty() {
                card = card.child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(10.5))
                        .child(leaf.field.desc.clone()),
                );
            }

            let value_row = match &leaf.field.kind {
                FieldKind::Scalar(st) => {
                    let text = match st {
                        ScalarType::Bool => {
                            value.as_bool().map(|b| b.to_string()).unwrap_or_default()
                        }
                        ScalarType::Bytes => {
                            format!("<{} bytes>", value.as_array().map(|a| a.len()).unwrap_or(0))
                        }
                        _ => json_val_plain(&value),
                    };
                    let mut vr = div().flex().items_center().gap_2().min_w_0().child(
                        div()
                            .text_color(p.text)
                            .text_size(px(12.5))
                            .font_family(if matches!(st, ScalarType::String) {
                                UI_FONT
                            } else {
                                CODE_FONT
                            })
                            .child(if text.is_empty() {
                                "（空）".to_string()
                            } else {
                                text
                            }),
                    );
                    if !leaf.field.primary_key {
                        if *st == ScalarType::Bytes {
                            vr = vr
                                .child(div().text_color(p.muted).text_size(px(10.5)).child("只读"));
                        } else if *st == ScalarType::Bool {
                            let cur = value.as_bool().unwrap_or(false);
                            for b in [true, false] {
                                let selected = cur == b;
                                let mut btn = Button::new(SharedString::from(format!(
                                    "insp-bool-{}-{}",
                                    leaf.label, b
                                )))
                                .small()
                                .label(if b {
                                    "true"
                                } else {
                                    "false"
                                });
                                btn = if selected { btn.primary() } else { btn.ghost() };
                                let pk = selected_pk.clone();
                                let path = leaf.path.clone();
                                vr = vr.child(btn.on_click(cx.listener(move |this, _, _, cx| {
                                    this.commit_cell_value(&pk, &path, JsonValue::Bool(b), cx);
                                })));
                            }
                        } else {
                            let pk = selected_pk.clone();
                            let path = leaf.path.clone();
                            let label = leaf.label.clone();
                            // 这里只保存标量类型；编辑浮层打开时再根据 pk/path 读取当前值
                            let st_copy = *st;
                            vr =
                                vr.child(
                                    Button::new(SharedString::from(format!(
                                        "insp-edit-{}",
                                        leaf.label
                                    )))
                                    .ghost()
                                    .small()
                                    .compact()
                                    .label("编辑")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_value_input(
                                            &pk, &path, &label, st_copy, window, cx,
                                        );
                                    })),
                                );
                        }
                    }
                    vr.into_any_element()
                }
                FieldKind::Enum(en) => {
                    let cur = json_val_plain(&value);
                    let pk = selected_pk.clone();
                    let path = leaf.path.clone();
                    let label = leaf.label.clone();
                    let variants = en.variants.clone();
                    let cur_for_btn = cur.clone();
                    let current_el = div()
                        .px_2()
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(p.accent_soft)
                        .text_color(p.accent_text)
                        .text_size(px(11.5))
                        .child(if cur.is_empty() {
                            "（未选择）".to_string()
                        } else {
                            cur
                        });
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(current_el)
                        .child(
                            Button::new(SharedString::from(format!("insp-enum-{}", leaf.label)))
                                .ghost()
                                .small()
                                .compact()
                                .label("切换…")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let _ = window;
                                    this.open_enum_picker_for_field(
                                        &pk,
                                        &path,
                                        &label,
                                        variants.clone(),
                                        cur_for_btn.clone(),
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element()
                }
                FieldKind::Ref(r) => {
                    let text = format_ref_value(r, &value, &display_names);
                    let pk = selected_pk.clone();
                    let path = leaf.path.clone();
                    let label = leaf.label.clone();
                    let r_clone = r.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(p.accent_text)
                                .text_size(px(12.))
                                .child(text),
                        )
                        .child(
                            Button::new(SharedString::from(format!("insp-ref-{}", leaf.label)))
                                .outline()
                                .small()
                                .compact()
                                .label("选择…")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_ref_picker(
                                        &pk,
                                        &path,
                                        &label,
                                        &r_clone.target_table,
                                        &r_clone.target_field,
                                        &r_clone,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element()
                }
                FieldKind::List(item) => {
                    let text = format_list_value(&leaf.field, &value, &display_names);
                    let pk = selected_pk.clone();
                    let col = GridColumn {
                        col_name: leaf.top_field.clone(),
                        path: leaf.path.clone(),
                        label: leaf.label.clone(),
                        kind: GridKind::List(leaf.field.clone()),
                        primary_key: false,
                        auto_increment: false,
                        export: leaf.field.export,
                        desc: leaf.field.desc.clone(),
                        sortable: false,
                        field_kind: leaf.field.kind.clone(),
                    };
                    let field_clone = leaf.field.clone();
                    let _ = item;
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(12.))
                                .child(text),
                        )
                        .child(
                            Button::new(SharedString::from(format!("insp-list-{}", leaf.label)))
                                .outline()
                                .small()
                                .compact()
                                .label("编辑列表…")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_list_editor(&pk, &col, &field_clone, window, cx);
                                })),
                        )
                        .into_any_element()
                }
                FieldKind::Object(_) => div().into_any_element(),
            };
            card = card.child(value_row);
            body = body.child(card);
        }

        // 反向引用
        let backlinks = self.backlinks.clone();
        let mut back = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(px(6.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .child("谁引用了我（反向引用）"),
                    )
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .text_size(px(10.))
                            .bg(if backlinks.is_empty() {
                                p.header
                            } else {
                                p.accent_soft
                            })
                            .text_color(if backlinks.is_empty() {
                                p.muted
                            } else {
                                p.accent_text
                            })
                            .child(format!("{} 处", backlinks.len())),
                    ),
            );
        if backlinks.is_empty() {
            // 计数徽标已经说明没有反向引用。
        } else {
            for hit in &backlinks {
                let t = hit.source_table.clone();
                let pkd = hit.source_pk_display.clone();
                back = back.child(
                    div()
                        .id(SharedString::from(format!(
                            "backlink-{}-{}",
                            hit.source_table, hit.source_pk_display
                        )))
                        .flex()
                        .items_center()
                        .gap_2()
                        .py(px(2.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .rounded(px(4.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump_to_row(&t, &pkd, window, cx);
                        }))
                        .child(
                            div()
                                .text_color(p.accent_text)
                                .text_size(px(11.5))
                                .child(format!("{} #{}", hit.source_table, hit.source_pk_display)),
                        )
                        .child(
                            div()
                                .text_color(p.text2)
                                .text_size(px(11.))
                                .child(hit.source_name.clone()),
                        )
                        .child(
                            div()
                                .ml_auto()
                                .text_color(p.muted)
                                .text_size(px(10.5))
                                .font_family(CODE_FONT)
                                .child(format!("via {}", hit.source_field)),
                        ),
                );
            }
        }
        body = body.child(back);

        // 删除按钮
        let pk_for_delete = selected_pk.clone();
        let can_delete = backlinks.is_empty();
        let mut del_btn = Button::new("inspector-delete")
            .small()
            .label(if can_delete {
                "删除当前行"
            } else {
                "删除当前行 · 仍被引用"
            });
        del_btn = if can_delete {
            del_btn.danger().outline()
        } else {
            del_btn.ghost().disabled(true)
        };
        body = body.child(
            div()
                .flex()
                .justify_start()
                .child(del_btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.delete_current_row(&pk_for_delete, cx);
                }))),
        );

        div()
            .flex()
            .flex_col()
            .w(px(372.))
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
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.))
                                    .child(format!("{} #{}", table.row_message_name, selected_pk)),
                            )
                            .when(!title_name.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_color(p.text2)
                                        .text_size(px(11.))
                                        .child(title_name.clone()),
                                )
                            }),
                    )
                    .child(
                        Button::new("inspector-close")
                            .ghost()
                            .small()
                            .compact()
                            .label("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inspector_open = false;
                                this.focus_field = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
            .into_any_element()
    }

    pub(crate) fn delete_current_row(&mut self, pk: &str, cx: &mut Context<Self>) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return;
        };
        let deleted_row = self
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == pk)
            .cloned();
        match self.db.delete_row(&self.catalog, &name, pk) {
            Ok(_) => {
                if let Some(row) = deleted_row {
                    self.undo.push(super::table_view::UndoEntry::Delete {
                        table_name: name.clone(),
                        pk: pk.to_string(),
                        row,
                        label: format!("删除行 #{pk}"),
                    });
                }
                self.selected_pk = None;
                self.focus_field = None;
                self.inspector_open = false;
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

    fn render_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let catalog = self.catalog.clone();
        let selected = self.studio_selected.clone();

        // 左栏
        let mut lib = div()
            .id("studio-library-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1()
            .pt_2();
        lib = lib.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_2()
                .py(px(3.))
                .text_size(px(10.5))
                .text_color(p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!(
                    "值对象  OBJECT  ·  {}",
                    catalog.value_objects.len()
                )),
        );
        if catalog.value_objects.is_empty() {
            lib = lib.child(
                div()
                    .px_2()
                    .text_color(p.muted)
                    .text_size(px(11.))
                    .child("还没有自定义对象。"),
            );
        }
        for obj in &catalog.value_objects {
            let is_sel = selected == Some(StudioSelection::Object(obj.name.clone()));
            let name = obj.name.clone();
            lib = lib.child(
                div()
                    .id(SharedString::from(format!("studio-obj-{}", obj.name)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(6.))
                    .mx_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(is_sel, |el| el.bg(p.selected))
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.studio_selected = Some(StudioSelection::Object(name.clone()));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(if is_sel { p.accent_text } else { p.muted })
                            .text_size(px(11.))
                            .child("◇"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(if is_sel { p.accent_text } else { p.text })
                            .child(obj.name.clone()),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("{} 字段", obj.fields.len())),
                    ),
            );
        }
        lib = lib.child(
            div()
                .flex()
                .items_center()
                .px_2()
                .pt_3()
                .py(px(3.))
                .text_size(px(10.5))
                .text_color(p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("枚举  ENUM  ·  {}", catalog.enums.len())),
        );
        for en in &catalog.enums {
            let is_sel = selected == Some(StudioSelection::Enum(en.proto_type_name.clone()));
            let proto_name = en.proto_type_name.clone();
            lib = lib.child(
                div()
                    .id(SharedString::from(format!(
                        "studio-enum-{}",
                        en.proto_type_name
                    )))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(6.))
                    .mx_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(is_sel, |el| el.bg(p.selected))
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.studio_selected = Some(StudioSelection::Enum(proto_name.clone()));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(if is_sel { p.accent_text } else { p.muted })
                            .text_size(px(11.))
                            .child("◆"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(if is_sel { p.accent_text } else { p.text })
                            .child(en.proto_type_name.clone()),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("{} 项", en.variants.len())),
                    ),
            );
        }

        let left_panel = div()
            .flex()
            .flex_col()
            .w(px(280.))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child("对象与枚举库"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("studio-new-object")
                                    .primary()
                                    .small()
                                    .label("＋ 新建对象")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        super::dialog::open_new_object_dialog(this, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("studio-new-enum")
                                    .outline()
                                    .small()
                                    .label("＋ 新建枚举")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        super::dialog::open_new_enum_dialog(this, window, cx);
                                    })),
                            ),
                    ),
            )
            .child(lib);

        // 右栏
        let mut detail = div()
            .id("studio-detail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .gap_3();
        match selected {
            Some(StudioSelection::Object(name)) => {
                if let Some(obj) = catalog.find_value_object(&name).cloned() {
                    let obj_name = obj.name.clone();
                    detail = detail.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(20.))
                                    .child(obj.name.clone()),
                            )
                            .child(tag("值对象", p.accent_soft, p.accent_text, &p))
                            .child(tag(
                                &format!("{} 个字段", obj.fields.len()),
                                p.header,
                                p.text2,
                                &p,
                            ))
                            .child(
                                div().ml_auto().child(
                                    Button::new("studio-add-field")
                                        .outline()
                                        .small()
                                        .label("＋ 添加字段")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            super::dialog::open_add_object_field_dialog(
                                                this, &obj_name, window, cx,
                                            );
                                        })),
                                ),
                            ),
                    );
                    for (idx, field) in obj.fields.iter().enumerate() {
                        detail = detail.child(schema_field_tree(field, idx + 1, 0, &p));
                    }
                    detail = detail.child(usage_card(
                        "使用此对象的配置表",
                        &object_usage(&catalog, &obj.name),
                        &p,
                        cx,
                    ));
                }
            }
            Some(StudioSelection::Enum(proto_name)) => {
                if let Some(en) = catalog
                    .enums
                    .iter()
                    .find(|e| e.proto_type_name == proto_name)
                    .cloned()
                {
                    let en_name = en.proto_type_name.clone();
                    detail = detail.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(20.))
                                    .child(en.name.clone()),
                            )
                            .child(tag("枚举", p.accent_soft, p.accent_text, &p))
                            .when(en.owner_message.is_some(), |el| {
                                el.child(tag(
                                    &format!(
                                        "嵌套于 {}",
                                        en.owner_message.clone().unwrap_or_default()
                                    ),
                                    p.header,
                                    p.text2,
                                    &p,
                                ))
                            })
                            .child(
                                div().ml_auto().child(
                                    Button::new("studio-edit-enum")
                                        .outline()
                                        .small()
                                        .label("编辑枚举…")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            super::dialog::open_edit_enum_dialog(
                                                this, &en_name, window, cx,
                                            );
                                        })),
                                ),
                            ),
                    );
                    detail =
                        detail.child(div().text_color(p.muted).text_size(px(12.)).child(format!(
                            "{} · {} 项",
                            en.proto_type_name,
                            en.variants.len()
                        )));
                    let mut list = div().flex().flex_col().gap_1();
                    for (idx, (vname, num)) in en.variants.iter().enumerate() {
                        list = list.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(p.panel)
                                .border_1()
                                .border_color(p.border)
                                .child(schema_ordinal_badge(idx + 1, &p))
                                .child(
                                    div()
                                        .font_family(CODE_FONT)
                                        .text_color(p.text)
                                        .child(vname.clone()),
                                )
                                .when(*num == 0, |el| {
                                    el.child(tag("默认值", p.header, p.muted, &p))
                                })
                                .child(
                                    div()
                                        .ml_auto()
                                        .font_family(CODE_FONT)
                                        .text_color(p.text2)
                                        .child(num.to_string()),
                                ),
                        );
                    }
                    detail = detail.child(list);
                    detail = detail.child(usage_card(
                        "使用此枚举的配置表",
                        &enum_usage(&catalog, &en.proto_type_name),
                        &p,
                        cx,
                    ));
                }
            }
            None => {
                detail = detail.child(
                    div()
                        .pt_16()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(18.))
                                .child("选择一个对象或枚举"),
                        ),
                );
            }
        }

        let _ = window;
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
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .child(title.to_string()),
        );
    if users.is_empty() {
        row = row.child(
            div()
                .text_color(p.muted)
                .text_size(px(11.))
                .child("暂未被任何配置表使用"),
        );
    } else {
        for table in users {
            let name = table.name.clone();
            row = row.child(
                Button::new(SharedString::from(format!("usage-{}", table.name)))
                    .outline()
                    .small()
                    .label(format!("▤ {}", table.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_table(&name, window, cx);
                    })),
            );
        }
    }
    div()
        .p_2()
        .rounded(px(6.))
        .bg(p.panel)
        .border_1()
        .border_color(p.border)
        .child(row)
        .into_any_element()
}

fn schema_field_tree(
    field: &FieldSchema,
    ordinal: usize,
    depth: usize,
    p: &super::app::Palette,
) -> AnyElement {
    let (ebg, efg) = export_colors(p, field.export);
    let is_container = matches!(field.kind, FieldKind::Object(_) | FieldKind::List(_));
    let mut col = div()
        .flex()
        .flex_col()
        .gap_1()
        .ml(px(depth as f32 * 18.))
        .p_2()
        .rounded(px(6.))
        .bg(if is_container { p.panel } else { p.bg })
        .border_1()
        .border_color(p.border)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(schema_ordinal_badge(ordinal, p))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.5))
                        .child(field.name.clone()),
                )
                .child(tag(
                    &describe_schema_type(&field.kind),
                    p.header,
                    p.text2,
                    p,
                ))
                .child(tag(field.export.as_str(), ebg, efg, p))
                .when(field.index, |el| {
                    el.child(tag("索引", p.header, p.muted, p))
                })
                .when(field.primary_key, |el| {
                    el.child(tag("PK", p.accent_soft, p.accent_text, p))
                })
                .when(!field.desc.is_empty(), |el| {
                    el.child(
                        div()
                            .text_color(p.muted)
                            .text_size(px(11.))
                            .child(field.desc.clone()),
                    )
                }),
        );
    let ref_for_info = match &field.kind {
        FieldKind::Ref(r) => Some(r),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Ref(r) => Some(r),
            _ => None,
        },
        _ => None,
    };
    if let Some(r) = ref_for_info {
        if let Some(raw) = r.raw_filter.as_ref().filter(|s| !s.trim().is_empty()) {
            col = col.child(
                div()
                    .text_color(p.accent_text)
                    .text_size(px(11.))
                    .font_family(CODE_FONT)
                    .child(format!("{} · {}", r.target_table, raw.trim())),
            );
        }
    }
    let enum_for_info = match &field.kind {
        FieldKind::Enum(en) => Some(en),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Enum(en) => Some(en),
            _ => None,
        },
        _ => None,
    };
    if let Some(en) = enum_for_info {
        col = col.child(
            div()
                .font_family(CODE_FONT)
                .text_size(px(10.5))
                .text_color(p.muted)
                .child(
                    en.variants
                        .iter()
                        .take(8)
                        .map(|(n, v)| format!("{n}={v}"))
                        .collect::<Vec<_>>()
                        .join("  "),
                ),
        );
    }
    match &field.kind {
        FieldKind::Object(obj) => {
            for (idx, sub) in obj.fields.iter().enumerate() {
                col = col.child(schema_field_tree(sub, idx + 1, depth + 1, p));
            }
        }
        FieldKind::List(item) => {
            if let ListItemKind::Object(obj) = item.as_ref() {
                for (idx, sub) in obj.fields.iter().enumerate() {
                    col = col.child(schema_field_tree(sub, idx + 1, depth + 1, p));
                }
            }
        }
        _ => {}
    }
    col.into_any_element()
}

pub fn object_usage<'a>(catalog: &'a SchemaCatalog, name: &str) -> Vec<&'a TableSchema> {
    catalog
        .tables
        .iter()
        .filter(|t| t.fields.iter().any(|f| kind_uses_object(&f.kind, name)))
        .collect()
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

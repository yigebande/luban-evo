//! 多维配置表主视图：粘性表头、就地编辑基本类型/枚举、列排序、表头导出端下拉与筛选。

use std::collections::BTreeMap;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Key, Label, Margin, RichText, Sense, Stroke, Ui,
};
use egui_extras::{Column, TableBuilder};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::schema::{
    EnumSchema, ExportTarget, FieldKind, FieldSchema, ListItemKind, RefSchema, ScalarType,
    TableSchema,
};
use crate::storage::{BacklinkHit, LeafKind, SortDir, flatten_fields};

use super::inspector::{json_val_plain, parse_scalar_str};
use super::theme::{Palette, pill_badge};

#[derive(Debug, Clone)]
pub struct SortSpec {
    pub col_name: String,
    pub dir: SortDir,
}

#[derive(Debug, Clone)]
pub enum EditKind {
    Scalar(ScalarType),
    Enum(EnumSchema),
}

/// 正在进行中的单元格就地编辑。按 (pk, col_name) 精确定位，切换排序/筛选后不会串行。
#[derive(Debug, Clone)]
pub struct CellEdit {
    pub pk_display: String,
    pub col_name: String,
    pub path: Vec<String>,
    pub kind: EditKind,
    pub buffer: String,
    pub error: Option<String>,
    pub needs_focus: bool,
}

/// 当前激活表的数据与交互状态。由 `LubanEvoApp` 持有并在数据/表头变更后重载。
#[derive(Debug, Default)]
pub struct TableViewState {
    /// 通过 SQLite ORDER BY 生效的排序列（仅基本类型 / 枚举列可排）。
    pub sort: Option<SortSpec>,
    /// 当前表快速筛选：匹配主键 ID 或 name。
    pub quick_filter: String,
    /// 当前选中行的主键显示值（字符串形式，兼容整数/字符串主键）。
    pub selected_pk: Option<String>,
    pub editing: Option<CellEdit>,
    /// 详情抽屉中需要高亮的顶层字段（点击引用/列表/对象派生列时设置）。
    pub focus_field: Option<String>,
    /// 一次性滚动定位目标（全局搜索跳转后使用）。
    pub scroll_to_pk: Option<String>,
    pub rows: Vec<JsonValue>,
    pub total_rows: usize,
    /// target_table -> (pk_display -> 语义名称)，用于外键单元格显示 `#id 名称`。
    pub display_names: BTreeMap<String, BTreeMap<String, String>>,
    pub backlinks: Vec<BacklinkHit>,
}

#[derive(Debug, Clone)]
pub enum GridKind {
    Leaf(LeafKind),
    List(FieldSchema),
}

#[derive(Debug, Clone)]
pub struct GridColumn {
    /// 扁平 SQL 列名；list 列使用字段名本身（不在主表列中）。
    pub col_name: String,
    pub path: Vec<String>,
    /// 表头显示：嵌套对象字段使用 `condition.min_level` 这类带路径标签。
    pub label: String,
    pub kind: GridKind,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub export: ExportTarget,
    pub desc: String,
    pub sortable: bool,
    pub field_kind: FieldKind,
}

#[derive(Debug, Clone)]
pub enum TableAction {
    SelectRow {
        pk_display: String,
        focus_field: Option<String>,
    },
    StartEdit {
        pk_display: String,
        col_name: String,
    },
    CommitCell {
        pk_display: String,
        path: Vec<String>,
        value: JsonValue,
    },
    CancelCellEdit,
    ToggleSort {
        col_name: String,
    },
    QuickFilterChanged,
    AddRow,
    OpenAddField,
    EditTableMeta,
    EditField {
        path: Vec<String>,
    },
    SetExport {
        path: Vec<String>,
        export: ExportTarget,
    },
}

/// 沿对象路径查找表头字段定义（用于取 export / desc / 打开字段属性编辑）。
pub fn find_field_by_path<'a>(
    fields: &'a [FieldSchema],
    path: &[String],
) -> Option<&'a FieldSchema> {
    let (first, rest) = path.split_first()?;
    let field = fields.iter().find(|f| f.name == *first)?;
    if rest.is_empty() {
        return Some(field);
    }
    match &field.kind {
        FieldKind::Object(obj) => find_field_by_path(&obj.fields, rest),
        _ => None,
    }
}

/// 将表头对象树展开为可渲染列：对象字段展平为多列，repeated 列表保持为一列摘要。
pub fn build_grid_columns(table: &TableSchema) -> Vec<GridColumn> {
    let mut cols = Vec::new();
    for fc in flatten_fields(&table.fields, "", &[]) {
        let field = find_field_by_path(&table.fields, &fc.path);
        let (export, desc, field_kind) = match field {
            Some(f) => (f.export, f.desc.clone(), f.kind.clone()),
            None => (
                ExportTarget::Both,
                String::new(),
                FieldKind::Scalar(ScalarType::Int32),
            ),
        };
        let sortable = match &fc.kind {
            LeafKind::Scalar(st) => !matches!(st, ScalarType::Bytes),
            LeafKind::Enum(_) => true,
            // 引用字段按语义是“指向另一张表”，不参与“基本类型 / 枚举”列排序。
            LeafKind::Ref(_) => false,
        };
        cols.push(GridColumn {
            col_name: fc.col_name.clone(),
            path: fc.path.clone(),
            label: fc.path.join("."),
            kind: GridKind::Leaf(fc.kind.clone()),
            primary_key: fc.primary_key,
            auto_increment: fc.auto_increment,
            export,
            desc,
            sortable,
            field_kind,
        });
    }
    for f in &table.fields {
        if matches!(f.kind, FieldKind::List(_)) {
            cols.push(GridColumn {
                col_name: f.name.clone(),
                path: vec![f.name.clone()],
                label: f.name.clone(),
                kind: GridKind::List(f.clone()),
                primary_key: false,
                auto_increment: false,
                export: f.export,
                desc: f.desc.clone(),
                sortable: false,
                field_kind: f.kind.clone(),
            });
        }
    }
    cols
}

/// 渲染当前表的工具栏 + 多维表格主体，并把交互作为动作返回给 App 统一落库/落盘。
#[allow(clippy::too_many_arguments)]
pub fn render_table_view(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &crate::schema::SchemaCatalog,
    table: &TableSchema,
    columns: &[GridColumn],
    state: &mut TableViewState,
    actions: &mut Vec<TableAction>,
) {
    render_toolbar(ui, palette, catalog, table, columns, state, actions);
    ui.add_space(6.0);

    if state.rows.is_empty() {
        render_empty_table_state(ui, palette, table, state, actions);
        return;
    }

    let mut scroll_row: Option<usize> = None;
    if let Some(target_pk) = state.scroll_to_pk.clone() {
        if let Some(idx) = state
            .rows
            .iter()
            .position(|r| row_pk_display(table, r) == target_pk)
        {
            scroll_row = Some(idx);
        }
        state.scroll_to_pk = None;
    }

    // 给表格下方的轻量统计条预留一行高度，避免被自动撑满高度的表格挤出视口。
    let grid_height = (ui.available_height() - 30.0).max(140.0);
    let total_width = 42.0 + columns.iter().map(column_initial_width).sum::<f32>();
    let grid_width = ui.available_width();
    // 把表格放进固定高度的子 Ui：表格占满它，下方统计条永远有位置显示。
    ui.allocate_ui_with_layout(
        egui::vec2(grid_width, grid_height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            if total_width > grid_width + 0.5 {
                // 列宽合计超过可见区域（例如打开右侧详情抽屉）时，提供水平滚动而不是裁掉列。
                egui::ScrollArea::horizontal()
                    .id_salt(("luban_table_hscroll", &table.name))
                    .auto_shrink([false, false])
                    .max_height(grid_height)
                    .show(ui, |ui| {
                        ui.set_width(total_width);
                        render_grid(
                            ui,
                            palette,
                            table,
                            columns,
                            state,
                            actions,
                            scroll_row,
                            grid_height,
                        );
                    });
            } else {
                render_grid(
                    ui,
                    palette,
                    table,
                    columns,
                    state,
                    actions,
                    scroll_row,
                    grid_height,
                );
            }
        },
    );

    // 底部轻量提示条：显示筛选结果计数与当前排序。
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let shown = state.rows.len();
        let total = state.total_rows;
        let count_text = if shown == total {
            format!("{total} 行")
        } else {
            format!("筛选显示 {shown} / {total} 行")
        };
        ui.label(
            RichText::new(count_text)
                .color(palette.text_muted)
                .size(11.5),
        );
        if let Some(sort) = &state.sort {
            let arrow = match sort.dir {
                SortDir::Asc => "升序",
                SortDir::Desc => "降序",
            };
            pill_badge(
                ui,
                &format!("按 {} {arrow}", sort.col_name),
                palette.accent_soft,
                palette.accent_text,
            );
            if ui
                .add(egui::Button::new(RichText::new("清除排序").size(11.5)).frame(false))
                .clicked()
            {
                actions.push(TableAction::ToggleSort {
                    col_name: sort.col_name.clone(),
                });
            }
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new("单击选中查看详情 · 双击基本类型/枚举格就地编辑")
                    .color(palette.text_muted)
                    .size(11.0),
            );
        });
    });
}

fn column_initial_width(col: &GridColumn) -> f32 {
    match col.label.as_str() {
        "name" => 190.0,
        "description" => 250.0,
        _ if col.primary_key => 108.0,
        _ => 168.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_grid(
    ui: &mut Ui,
    palette: &Palette,
    table: &TableSchema,
    columns: &[GridColumn],
    state: &mut TableViewState,
    actions: &mut Vec<TableAction>,
    scroll_row: Option<usize>,
    grid_height: f32,
) {
    let mut builder = TableBuilder::new(ui)
        .id_salt(("luban_table_grid", &table.name))
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::exact(42.0).resizable(false))
        .min_scrolled_height(grid_height.min(160.0))
        .max_scroll_height(grid_height)
        .auto_shrink([false, false]);

    for col in columns {
        builder = builder.column(
            Column::initial(column_initial_width(col))
                .at_least(78.0)
                .clip(true)
                .resizable(true),
        );
    }
    if let Some(idx) = scroll_row {
        builder = builder.scroll_to_row(idx, Some(Align::Center));
    }

    let sort_snapshot = state.sort.clone();
    builder
        .header(58.0, |mut header| {
            header.col(|ui| {
                ui.label(
                    RichText::new("#")
                        .monospace()
                        .size(11.5)
                        .color(palette.text_muted),
                );
            });
            for col in columns {
                header.col(|ui| {
                    render_header_cell(ui, palette, col, sort_snapshot.as_ref(), actions);
                });
            }
        })
        .body(|body| {
            body.rows(31.0, state.rows.len(), |mut row| {
                let row_idx = row.index();
                let row_json = state.rows[row_idx].clone();
                let pk = row_pk_display(table, &row_json);
                let selected = state.selected_pk.as_deref() == Some(pk.as_str());
                row.set_selected(selected);

                // 行号列：点击选中整行，方便纯键盘/快速定位。
                row.col(|ui| {
                    let resp = ui
                        .add(
                            Label::new(
                                RichText::new(format!("{}", row_idx + 1))
                                    .monospace()
                                    .size(11.5)
                                    .color(if selected {
                                        palette.accent_text
                                    } else {
                                        palette.text_muted
                                    }),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text(format!(
                            "选中行 · 主键 {} = {}",
                            table.primary_key_field, pk
                        ));
                    if resp.clicked() {
                        actions.push(TableAction::SelectRow {
                            pk_display: pk.clone(),
                            focus_field: None,
                        });
                    }
                });

                for col in columns {
                    row.col(|ui| {
                        render_data_cell(ui, palette, table, col, &row_json, &pk, state, actions);
                    });
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_toolbar(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &crate::schema::SchemaCatalog,
    table: &TableSchema,
    columns: &[GridColumn],
    state: &mut TableViewState,
    actions: &mut Vec<TableAction>,
) {
    ui.horizontal(|ui| {
        let available = ui.available_width();
        // 先为右侧动作按钮预留固定宽度，左侧标题/说明只使用剩余空间并截断。
        let left_width = (available - 254.0).max(80.0);
        ui.allocate_ui_with_layout(
            egui::vec2(left_width, 30.0),
            egui::Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(&table.name)
                            .strong()
                            .size(20.0)
                            .color(palette.text_primary),
                    )
                    .truncate(),
                );
                pill_badge(
                    ui,
                    &format!("行结构 {}", table.row_message_name),
                    palette.bg_header,
                    palette.text_secondary,
                );
                if !table.desc.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&table.desc)
                                .color(palette.text_secondary)
                                .size(12.5),
                        )
                        .truncate(),
                    );
                }
            },
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let add_btn = egui::Button::new(
                RichText::new("＋ 新增行")
                    .color(Color32::WHITE)
                    .strong()
                    .size(12.5),
            )
            .fill(palette.accent)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(6));
            if ui
                .add(add_btn)
                .on_hover_text("按当前表头创建一行默认值并写入 SQLite（整数自增主键自动分配）")
                .clicked()
            {
                actions.push(TableAction::AddRow);
            }
            if ui
                .button(RichText::new("＋ 添加字段").size(12.5))
                .on_hover_text("为当前表新增一个表头字段（基本类型 / 枚举 / 引用 / 对象 / 列表）")
                .clicked()
            {
                actions.push(TableAction::OpenAddField);
            }
            if ui
                .button(RichText::new("表设置").size(12.5))
                .on_hover_text("修改表说明与侧边栏所在目录")
                .clicked()
            {
                actions.push(TableAction::EditTableMeta);
            }
        });
    });

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("筛选")
                .color(palette.text_secondary)
                .size(12.0),
        );
        let filter_resp = ui.add(
            egui::TextEdit::singleline(&mut state.quick_filter)
                .desired_width(250.0)
                .hint_text(if table.has_name_field() {
                    "按主键 ID 或 name 筛选当前表…"
                } else {
                    "按主键 ID 筛选当前表…"
                }),
        );
        if filter_resp.changed() {
            actions.push(TableAction::QuickFilterChanged);
        }
        if !state.quick_filter.is_empty()
            && ui.small_button("×").on_hover_text("清除筛选").clicked()
        {
            state.quick_filter.clear();
            actions.push(TableAction::QuickFilterChanged);
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "{} 列 · {} 行 · 主键 {}",
                columns.len(),
                state.total_rows,
                table.primary_key_field
            ))
            .color(palette.text_muted)
            .size(11.5),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "共 {} 张表 · 当前目录 {}",
                    catalog.tables.len(),
                    if table.folder.is_empty() {
                        "（未分组）".to_string()
                    } else {
                        table.folder.clone()
                    }
                ))
                .color(palette.text_muted)
                .size(11.5),
            );
        });
    });
}

fn render_header_cell(
    ui: &mut Ui,
    palette: &Palette,
    col: &GridColumn,
    sort: Option<&SortSpec>,
    actions: &mut Vec<TableAction>,
) {
    let active_sort = sort.filter(|s| s.col_name == col.col_name);
    ui.vertical(|ui| {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            let arrow = match active_sort.map(|s| s.dir) {
                Some(SortDir::Asc) => " ▲",
                Some(SortDir::Desc) => " ▼",
                None => "",
            };
            let title = format!("{}{}", col.label, arrow);
            let title_color = if active_sort.is_some() {
                palette.accent_text
            } else {
                palette.text_primary
            };
            let sense = if col.sortable || col.path.len() == 1 {
                Sense::click()
            } else {
                Sense::hover()
            };
            let mut label_resp = ui.add(
                Label::new(RichText::new(title).strong().size(12.5).color(title_color))
                    .truncate()
                    .sense(sense),
            );
            if col.sortable {
                let hint = match active_sort.map(|s| s.dir) {
                    Some(SortDir::Asc) => "当前升序，点击切到降序",
                    Some(SortDir::Desc) => "当前降序，点击取消排序",
                    None => "点击按此列升序 / 降序排序（SQLite ORDER BY）",
                };
                label_resp = label_resp.on_hover_text(hint);
                if label_resp.clicked() {
                    actions.push(TableAction::ToggleSort {
                        col_name: col.col_name.clone(),
                    });
                }
            } else if !col.desc.is_empty() {
                label_resp = label_resp.on_hover_text(col.desc.clone());
            }
            if col.path.len() == 1 {
                label_resp.context_menu(|ui| {
                    if ui
                        .button("编辑字段属性…（导出端 / 说明 / 引用条件）")
                        .clicked()
                    {
                        actions.push(TableAction::EditField {
                            path: col.path.clone(),
                        });
                        ui.close();
                    }
                });
            }
        });

        ui.horizontal(|ui| {
            let kind_text = match &col.kind {
                GridKind::Leaf(LeafKind::Scalar(st)) => st.display_name().to_string(),
                GridKind::Leaf(LeafKind::Enum(en)) => format!("enum {}", en.name),
                GridKind::Leaf(LeafKind::Ref(r)) => format!("→ {}", r.target_table),
                GridKind::List(field) => match &field.kind {
                    FieldKind::List(item) => match item.as_ref() {
                        ListItemKind::Scalar(st) => format!("list<{}>", st.display_name()),
                        ListItemKind::Enum(en) => format!("list<enum {}>", en.name),
                        ListItemKind::Ref(r) => format!("list→{}", r.target_table),
                        ListItemKind::Object(obj) => format!("list<{}>", obj.name),
                    },
                    _ => "list".to_string(),
                },
            };
            ui.add(
                Label::new(
                    RichText::new(kind_text)
                        .monospace()
                        .size(10.5)
                        .color(palette.text_muted),
                )
                .truncate(),
            )
            .on_hover_text(if col.desc.is_empty() {
                format!(
                    "{} · {}",
                    col.label,
                    super::field_form::describe_schema_type(&col.field_kind)
                )
            } else {
                format!(
                    "{}\n{}\n类型: {}",
                    col.label,
                    col.desc,
                    super::field_form::describe_schema_type(&col.field_kind)
                )
            });

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let mut next_export = col.export;
                let (bg, fg) = palette.export_badge_colors(col.export);
                egui::ComboBox::from_id_salt(("luban_hdr_export", &col.col_name))
                    .width(52.0)
                    .selected_text(RichText::new(col.export.as_str()).size(10.5).color(fg))
                    .show_ui(ui, |ui| {
                        for target in ExportTarget::ALL {
                            ui.selectable_value(&mut next_export, target, target.display_label())
                                .on_hover_text("c = 仅前端 / s = 仅后端 / c,s = 前后端（默认）");
                        }
                    })
                    .response
                    .on_hover_text(format!(
                        "导出端：{}（点击下拉修改）\n字段：{}",
                        col.export.display_label(),
                        col.label
                    ));
                // 用极浅的色块暗示当前导出端，但不遮挡控件。
                let _ = bg;
                if next_export != col.export {
                    actions.push(TableAction::SetExport {
                        path: col.path.clone(),
                        export: next_export,
                    });
                }
            });
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_data_cell(
    ui: &mut Ui,
    palette: &Palette,
    table: &TableSchema,
    col: &GridColumn,
    row_json: &JsonValue,
    pk: &str,
    state: &mut TableViewState,
    actions: &mut Vec<TableAction>,
) {
    let value = get_json_path(row_json, &col.path)
        .cloned()
        .unwrap_or(JsonValue::Null);

    let is_editing = state
        .editing
        .as_ref()
        .is_some_and(|e| e.pk_display == pk && e.col_name == col.col_name);
    if is_editing {
        let mut edit = state.editing.take().expect("editing checked above");
        let mut commit_value: Option<JsonValue> = None;
        let mut cancel = false;

        match &edit.kind {
            EditKind::Enum(en) => {
                let current = edit.buffer.clone();
                let mut next = current.clone();
                egui::ComboBox::from_id_salt(("luban_cell_enum", &edit.col_name, pk))
                    .width((ui.available_width() - 2.0).max(92.0))
                    .selected_text(RichText::new(&next).size(12.0))
                    .show_ui(ui, |ui| {
                        for (vname, num) in &en.variants {
                            ui.selectable_value(
                                &mut next,
                                vname.clone(),
                                format!("{vname} ({num})"),
                            );
                        }
                    });
                if next != current {
                    commit_value = Some(JsonValue::String(next));
                }
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
            }
            EditKind::Scalar(ScalarType::Bool) => {
                let mut b = value.as_bool().unwrap_or(false);
                let label = if b { "true" } else { "false" };
                if ui.checkbox(&mut b, label).changed() {
                    commit_value = Some(JsonValue::Bool(b));
                }
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
            }
            EditKind::Scalar(st) => {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut edit.buffer)
                        .desired_width(f32::INFINITY)
                        .font(egui::FontId::monospace(12.5)),
                );
                if edit.needs_focus {
                    resp.request_focus();
                    edit.needs_focus = false;
                }
                let pressed_enter = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let pressed_escape = ui.input(|i| i.key_pressed(Key::Escape));
                let commit_now = pressed_enter || resp.lost_focus();
                if pressed_escape {
                    cancel = true;
                } else if commit_now {
                    let raw = edit.buffer.clone();
                    match parse_scalar_str(*st, &raw) {
                        Some(v) => commit_value = Some(v),
                        None => {
                            edit.error =
                                Some(format!("无法解析为 {}：{}", st.display_name(), raw.trim()));
                            edit.needs_focus = true;
                        }
                    }
                }
            }
        }

        if cancel {
            actions.push(TableAction::CancelCellEdit);
        } else if let Some(v) = commit_value {
            actions.push(TableAction::CommitCell {
                pk_display: pk.to_string(),
                path: edit.path.clone(),
                value: v,
            });
        } else {
            state.editing = Some(edit);
        }
        return;
    }

    let inline_editable = !col.primary_key
        && match &col.kind {
            GridKind::Leaf(LeafKind::Scalar(st)) => !matches!(st, ScalarType::Bytes),
            GridKind::Leaf(LeafKind::Enum(_)) => true,
            _ => false,
        };
    let focus_field = match &col.kind {
        GridKind::Leaf(LeafKind::Scalar(_)) => None,
        _ => Some(col.path.first().cloned().unwrap_or_default()),
    };

    let (display_text, display_color) = match &col.kind {
        GridKind::Leaf(LeafKind::Scalar(st)) => (format_scalar_value(*st, &value), None),
        GridKind::Leaf(LeafKind::Enum(_)) => (json_val_plain(&value), None),
        GridKind::Leaf(LeafKind::Ref(r)) => (
            format_ref_value(r, &value, &state.display_names),
            Some(palette.text_primary),
        ),
        GridKind::List(field) => (
            format_list_value(field, &value),
            Some(if value.as_array().is_some_and(|a| a.is_empty()) {
                palette.text_muted
            } else {
                palette.text_primary
            }),
        ),
    };

    let mut text = RichText::new(&display_text).size(12.5);
    if let Some(c) = display_color {
        text = text.color(c);
    } else if col.primary_key {
        text = text.monospace().strong().color(palette.text_primary);
    } else if matches!(col.kind, GridKind::Leaf(LeafKind::Scalar(ScalarType::Bool)))
        || matches!(col.kind, GridKind::Leaf(LeafKind::Enum(_)))
    {
        text = text.color(palette.text_primary);
    }
    if matches!(col.kind, GridKind::Leaf(LeafKind::Ref(_))) {
        text = text.color(palette.accent_text);
    }

    let label_resp = ui
        .add(Label::new(text).truncate().sense(Sense::click()))
        .on_hover_text(cell_hover_text(col));

    if label_resp.double_clicked() {
        if inline_editable {
            actions.push(TableAction::StartEdit {
                pk_display: pk.to_string(),
                col_name: col.col_name.clone(),
            });
        } else {
            actions.push(TableAction::SelectRow {
                pk_display: pk.to_string(),
                focus_field,
            });
        }
    } else if label_resp.clicked() {
        actions.push(TableAction::SelectRow {
            pk_display: pk.to_string(),
            focus_field: None,
        });
    } else if !inline_editable && label_resp.secondary_clicked() {
        // 右键复杂单元格也能直接打开对应字段详情。
        actions.push(TableAction::SelectRow {
            pk_display: pk.to_string(),
            focus_field,
        });
    }
    // 使 table 参数参与签名：单元格提示中展示主键字段名。
    let _ = table;
}

fn cell_hover_text(col: &GridColumn) -> String {
    let mut s = format!(
        "{}\n类型: {}",
        col.label,
        super::field_form::describe_schema_type(&col.field_kind)
    );
    if !col.desc.is_empty() {
        s.push('\n');
        s.push_str(&col.desc);
    }
    match &col.kind {
        GridKind::Leaf(LeafKind::Scalar(st)) if !matches!(st, ScalarType::Bytes) => {
            s.push_str("\n双击就地编辑；Enter 提交，Esc 取消");
        }
        GridKind::Leaf(LeafKind::Enum(_)) => s.push_str("\n双击切换枚举值"),
        GridKind::Leaf(LeafKind::Ref(_)) => {
            s.push_str("\n单击查看并修改引用（候选项已按引用条件过滤）")
        }
        GridKind::List(_) => s.push_str("\n单击/双击在右侧详情中编辑列表"),
        _ => {}
    }
    s
}

fn render_empty_table_state(
    ui: &mut Ui,
    palette: &Palette,
    table: &TableSchema,
    state: &mut TableViewState,
    actions: &mut Vec<TableAction>,
) {
    // 空表时仍然显示表头，让用户知道表里有哪些字段。
    let columns = build_grid_columns(table);
    let header_height = 63.0_f32;
    let grid_width = ui.available_width();
    let total_width = 42.0 + columns.iter().map(column_initial_width).sum::<f32>();
    ui.allocate_ui_with_layout(
        egui::vec2(grid_width, header_height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            if total_width > grid_width + 0.5 {
                egui::ScrollArea::horizontal()
                    .id_salt(("luban_empty_hscroll", &table.name))
                    .max_height(header_height)
                    .show(ui, |ui| {
                        ui.set_width(total_width);
                        render_empty_header(ui, palette, table, &columns, state, actions);
                    });
            } else {
                render_empty_header(ui, palette, table, &columns, state, actions);
            }
        },
    );

    ui.add_space(16.0);
    Frame::new()
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.0, palette.border_hairline))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(28, 24))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                if state.total_rows > 0 {
                    ui.label(
                        RichText::new("当前筛选没有匹配的行")
                            .strong()
                            .size(15.0)
                            .color(palette.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("清空或换个关键词，仍找不到时可查看全部行。")
                            .color(palette.text_muted)
                            .size(12.5),
                    );
                    ui.add_space(10.0);
                    if ui.button("清除筛选").clicked() {
                        state.quick_filter.clear();
                        actions.push(TableAction::QuickFilterChanged);
                    }
                } else {
                    ui.label(
                        RichText::new("这张表还没有配置行")
                            .strong()
                            .size(15.0)
                            .color(palette.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "点击「新增行」按当前表头生成一行默认值；之后可双击基本类型/枚举格就地编辑，复杂字段在右侧详情中维护。",
                        )
                        .color(palette.text_muted)
                        .size(12.5),
                    );
                    ui.add_space(12.0);
                    let btn = egui::Button::new(
                        RichText::new("＋ 新增第一行")
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .fill(palette.accent)
                    .stroke(Stroke::NONE);
                    if ui.add(btn).clicked() {
                        actions.push(TableAction::AddRow);
                    }
                }
            });
        });
}

fn render_empty_header(
    ui: &mut Ui,
    palette: &Palette,
    table: &TableSchema,
    columns: &[GridColumn],
    state: &TableViewState,
    actions: &mut Vec<TableAction>,
) {
    let mut builder = TableBuilder::new(ui)
        .id_salt(("luban_empty_grid", &table.name))
        .striped(true)
        .resizable(true)
        .column(Column::exact(42.0).resizable(false))
        .auto_shrink([false, true]);
    for _ in columns {
        builder = builder.column(Column::initial(150.0).at_least(78.0).clip(true));
    }
    builder
        .header(58.0, |mut header| {
            header.col(|ui| {
                ui.label(RichText::new("#").size(11.5).color(palette.text_muted));
            });
            for col in columns {
                header.col(|ui| {
                    render_header_cell(ui, palette, col, state.sort.as_ref(), actions);
                });
            }
        })
        // 空表时也需要一个零行的 body，Table 才会按 header 高度完成布局并保留完整表头。
        .body(|_body| {});
}

pub fn row_pk_display(table: &TableSchema, row: &JsonValue) -> String {
    row.get(&table.primary_key_field)
        .map(json_val_plain)
        .unwrap_or_default()
}

pub fn row_pk_json(table: &TableSchema, pk_display: &str) -> Option<JsonValue> {
    match table.primary_key_type {
        ScalarType::Int32 => pk_display.trim().parse::<i32>().ok().map(JsonValue::from),
        ScalarType::Int64 => pk_display.trim().parse::<i64>().ok().map(JsonValue::from),
        ScalarType::Uint32 => pk_display.trim().parse::<u32>().ok().map(JsonValue::from),
        ScalarType::Uint64 => pk_display.trim().parse::<u64>().ok().map(JsonValue::from),
        ScalarType::String => Some(JsonValue::String(pk_display.to_string())),
        _ => None,
    }
}

fn format_scalar_value(st: ScalarType, v: &JsonValue) -> String {
    match st {
        ScalarType::Bool => v.as_bool().map(|b| b.to_string()).unwrap_or_default(),
        ScalarType::Bytes => v
            .as_array()
            .map(|a| format!("<{} bytes>", a.len()))
            .unwrap_or_else(|| "<bytes>".to_string()),
        _ => json_val_plain(v),
    }
}

fn format_ref_value(
    r: &RefSchema,
    v: &JsonValue,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
) -> String {
    let pk = json_val_plain(v);
    if pk.is_empty() {
        return "—".to_string();
    }
    match display_names
        .get(&r.target_table)
        .and_then(|m| m.get(&pk))
        .filter(|s| !s.is_empty())
    {
        Some(name) => format!("#{pk}  {name}"),
        None => format!("#{pk}"),
    }
}

fn format_list_value(field: &FieldSchema, v: &JsonValue) -> String {
    let arr = v.as_array().map(|a| a.as_slice()).unwrap_or(&[]);
    if arr.is_empty() {
        return "空列表".to_string();
    }
    let item_kind = match &field.kind {
        FieldKind::List(item) => item.as_ref(),
        _ => return "—".to_string(),
    };
    let previews: Vec<String> = arr
        .iter()
        .take(3)
        .map(|item| match item_kind {
            ListItemKind::Scalar(_) | ListItemKind::Enum(_) => json_val_plain(item),
            ListItemKind::Ref(_) => format!("#{}", json_val_plain(item)),
            ListItemKind::Object(_) => {
                if let Some(map) = item.as_object() {
                    let parts: Vec<String> = map
                        .iter()
                        .take(2)
                        .map(|(k, val)| format!("{k}: {}", json_val_plain(val)))
                        .collect();
                    format!("{{{}}}", parts.join(", "))
                } else {
                    json_val_plain(item)
                }
            }
        })
        .collect();
    let more = if arr.len() > 3 { " …" } else { "" };
    format!("{} 项 · {}{}", arr.len(), previews.join("，"), more)
}

pub fn get_json_path<'a>(root: &'a JsonValue, path: &[String]) -> Option<&'a JsonValue> {
    let mut cur = root;
    for seg in path {
        cur = cur.as_object()?.get(seg)?;
    }
    Some(cur)
}

pub fn set_json_path(root: &mut JsonValue, path: &[String], value: JsonValue) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    let Some(obj) = root.as_object_mut() else {
        return false;
    };
    if rest.is_empty() {
        obj.insert(first.clone(), value);
        return true;
    }
    let entry = obj
        .entry(first.clone())
        .or_insert_with(|| JsonValue::Object(JsonMap::new()));
    set_json_path(entry, rest, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::SchemaCatalog;
    use std::path::Path;

    #[test]
    fn grid_columns_cover_flattened_and_list_fields() {
        let catalog = SchemaCatalog::load(Path::new("protobuf"), "tables.proto").unwrap();
        let task = catalog.find_table("TaskTable").unwrap();
        let cols = build_grid_columns(task);
        let labels: Vec<&str> = cols.iter().map(|c| c.label.as_str()).collect();
        assert!(labels.contains(&"condition.min_level"));
        assert!(labels.contains(&"condition.target_count"));
        assert!(labels.contains(&"rewards"));
        assert!(
            cols.iter()
                .find(|c| c.label == "rewards")
                .unwrap()
                .kind_is_list()
        );
        // 枚举可排序，bytes / list / ref 不可排序
        let item = catalog.find_table("ItemTable").unwrap();
        let item_cols = build_grid_columns(item);
        assert!(
            item_cols
                .iter()
                .find(|c| c.label == "quality")
                .unwrap()
                .sortable
        );
        assert!(
            item_cols
                .iter()
                .find(|c| c.label == "name")
                .unwrap()
                .sortable
        );
        assert!(
            item_cols
                .iter()
                .find(|c| c.label == "id")
                .unwrap()
                .auto_increment
        );
        let tool = catalog.find_table("ToolTable").unwrap();
        let tool_cols = build_grid_columns(tool);
        assert!(
            !tool_cols
                .iter()
                .find(|c| c.label == "item_id")
                .unwrap()
                .sortable
        );
        let buff = catalog.find_table("BuffTable").unwrap();
        assert!(
            !build_grid_columns(buff)
                .iter()
                .find(|c| c.label == "description")
                .unwrap()
                .export
                .includes_server()
        );
    }

    trait KindIsList {
        fn kind_is_list(&self) -> bool;
    }
    impl KindIsList for GridColumn {
        fn kind_is_list(&self) -> bool {
            matches!(self.kind, GridKind::List(_))
        }
    }

    #[test]
    fn set_json_path_updates_nested_objects() {
        let mut row = serde_json::json!({"id": 1, "condition": {"min_level": 5}});
        let path = vec!["condition".to_string(), "min_level".to_string()];
        assert!(set_json_path(&mut row, &path, JsonValue::from(9)));
        assert_eq!(row["condition"]["min_level"], 9);
        assert_eq!(get_json_path(&row, &path), Some(&JsonValue::from(9)));
    }
}

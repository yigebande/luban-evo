//! 所有配置向导弹窗：新建表、添加字段、编辑字段属性、表设置、枚举编辑与值对象创建。
//! 所有保存路径都先修改 `ProtoWorkspace` 草稿，再经 `LubanEvoApp::persist_workspace`
//! 编译校验 → 写 proto → 同步 SQLite → 全库数据校验，任何一步失败都回滚到保存前状态。

use eframe::egui::{
    self, Align, Align2, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Stroke,
};

use crate::proto_writer::{
    EditableEnum, EditableField, EditableFieldType, EditableTable, validate_proto_type_name,
};
use crate::schema::{ExportTarget, FieldKind, ListItemKind, ScalarType};

use super::app::LubanEvoApp;
use super::field_form::{
    FieldDraft, describe_editable_type, describe_schema_type, ref_filter_raw, render_field_draft,
};
use super::filter_builder::{FilterDraft, render_filter_builder};
use super::studio::StudioSelection;
use super::theme::pill_badge;

#[derive(Default)]
pub struct Dialogs {
    pub new_table: Option<NewTableDialog>,
    pub new_row: Option<NewRowDialog>,
    pub add_field: Option<AddFieldDialog>,
    pub table_meta: Option<TableMetaDialog>,
    pub edit_field: Option<EditFieldDialog>,
    pub enum_editor: Option<EnumEditorDialog>,
    pub object_editor: Option<ObjectEditorDialog>,
    pub add_object_field: Option<AddObjectFieldDialog>,
}

pub struct NewRowDialog {
    pub table_name: String,
    pub pk_input: String,
    pub error: Option<String>,
}

pub struct NewTableDialog {
    pub table_name: String,
    pub row_name: String,
    pub list_field: String,
    pub desc: String,
    pub folder: String,
    pub fields: Vec<EditableField>,
    pub editing_index: Option<usize>,
    pub field_editor: Option<FieldDraft>,
    pub error: Option<String>,
}

impl NewTableDialog {
    fn new() -> Self {
        Self {
            table_name: String::new(),
            row_name: String::new(),
            list_field: String::new(),
            desc: String::new(),
            folder: String::new(),
            fields: vec![EditableField {
                name: "id".to_string(),
                number: 1,
                primary_key: true,
                auto_increment: true,
                index: false,
                export: ExportTarget::Both,
                desc: "主键 ID".to_string(),
                field_type: EditableFieldType::Scalar(ScalarType::Int32),
            }],
            editing_index: None,
            field_editor: None,
            error: None,
        }
    }

    fn next_tag(&self) -> u32 {
        self.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1
    }
}

pub struct AddFieldDialog {
    pub table_name: String,
    pub draft: FieldDraft,
    pub error: Option<String>,
}

pub struct TableMetaDialog {
    pub table_name: String,
    pub folder: String,
    pub desc: String,
    pub error: Option<String>,
}

pub struct EditFieldDialog {
    pub table_name: String,
    pub field_name: String,
    pub type_text: String,
    pub export: ExportTarget,
    pub index: bool,
    pub desc: String,
    pub filter: Option<FilterDraft>,
    pub target_table: Option<String>,
    pub error: Option<String>,
}

pub struct VariantDraft {
    pub name: String,
    pub number: String,
}

pub struct EnumEditorDialog {
    /// 已存在枚举的 proto_type_name（顶层名或 `Owner.Nested`）；None = 新建顶层枚举。
    pub original: Option<String>,
    pub owner_message: Option<String>,
    pub name: String,
    pub variants: Vec<VariantDraft>,
    pub error: Option<String>,
}

pub struct ObjectEditorDialog {
    pub name: String,
    pub fields: Vec<EditableField>,
    pub editing_index: Option<usize>,
    pub field_editor: Option<FieldDraft>,
    pub error: Option<String>,
}

impl ObjectEditorDialog {
    fn next_tag(&self) -> u32 {
        self.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1
    }
}

pub struct AddObjectFieldDialog {
    pub object_name: String,
    pub draft: FieldDraft,
    pub error: Option<String>,
}

impl LubanEvoApp {
    // ---------------------------------------------------------------------
    // 打开弹窗的入口（由主界面动作调用）
    // ---------------------------------------------------------------------

    pub(crate) fn open_new_table_dialog(&mut self) {
        self.dialogs.new_table = Some(NewTableDialog::new());
    }

    pub(crate) fn open_new_row_dialog(&mut self, table_name: &str) {
        let Some(table) = self.catalog.find_table(table_name) else {
            return;
        };
        self.dialogs.new_row = Some(NewRowDialog {
            table_name: table.name.clone(),
            pk_input: String::new(),
            error: None,
        });
    }

    pub(crate) fn open_table_meta_dialog(&mut self, table_name: &str) {
        if let Some(t) = self.catalog.find_table(table_name) {
            self.dialogs.table_meta = Some(TableMetaDialog {
                table_name: t.name.clone(),
                folder: t.folder.clone(),
                desc: t.desc.clone(),
                error: None,
            });
        }
    }

    pub(crate) fn open_add_field_dialog(&mut self, table_name: &str) {
        let Some(table) = self.catalog.find_table(table_name) else {
            return;
        };
        let number = table.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1;
        let mut draft = FieldDraft::new(number);
        draft.normalize(&self.catalog);
        self.dialogs.add_field = Some(AddFieldDialog {
            table_name: table.name.clone(),
            draft,
            error: None,
        });
    }

    pub(crate) fn open_edit_field_dialog(&mut self, table_name: &str, field_name: &str) {
        let Some(table) = self.catalog.find_table(table_name) else {
            return;
        };
        let Some(field) = table.find_field(field_name) else {
            return;
        };
        let (target_table, filter) = match &field.kind {
            FieldKind::Ref(r) => (
                Some(r.target_table.clone()),
                r.filter.as_ref().map(|pf| {
                    FilterDraft::from_ref_filter(Some(pf), self.catalog.find_table(&r.target_table))
                }),
            ),
            FieldKind::List(item) => match item.as_ref() {
                ListItemKind::Ref(r) => (
                    Some(r.target_table.clone()),
                    r.filter.as_ref().map(|pf| {
                        FilterDraft::from_ref_filter(
                            Some(pf),
                            self.catalog.find_table(&r.target_table),
                        )
                    }),
                ),
                _ => (None, None),
            },
            _ => (None, None),
        };
        let filter = filter.or_else(|| {
            ref_filter_raw(field).map(|raw| {
                FilterDraft::from_raw_str(
                    &raw,
                    target_table
                        .as_deref()
                        .and_then(|n| self.catalog.find_table(n)),
                )
            })
        });
        self.dialogs.edit_field = Some(EditFieldDialog {
            table_name: table.name.clone(),
            field_name: field.name.clone(),
            type_text: describe_schema_type(&field.kind),
            export: field.export,
            index: field.index,
            desc: field.desc.clone(),
            filter,
            target_table,
            error: None,
        });
    }

    pub(crate) fn open_new_enum_dialog(&mut self) {
        self.dialogs.enum_editor = Some(EnumEditorDialog {
            original: None,
            owner_message: None,
            name: String::new(),
            variants: vec![VariantDraft {
                name: "Unknown".to_string(),
                number: "0".to_string(),
            }],
            error: None,
        });
    }

    pub(crate) fn open_edit_enum_dialog(&mut self, proto_type_name: &str) {
        let Some(en) = self
            .catalog
            .enums
            .iter()
            .find(|e| e.proto_type_name == proto_type_name)
        else {
            return;
        };
        self.dialogs.enum_editor = Some(EnumEditorDialog {
            original: Some(en.proto_type_name.clone()),
            owner_message: en.owner_message.clone(),
            name: en.name.clone(),
            variants: en
                .variants
                .iter()
                .map(|(n, v)| VariantDraft {
                    name: n.clone(),
                    number: v.to_string(),
                })
                .collect(),
            error: None,
        });
    }

    pub(crate) fn open_new_object_dialog(&mut self) {
        self.dialogs.object_editor = Some(ObjectEditorDialog {
            name: String::new(),
            fields: Vec::new(),
            editing_index: None,
            field_editor: None,
            error: None,
        });
    }

    pub(crate) fn open_add_object_field_dialog(&mut self, object_name: &str) {
        let Some(obj) = self.catalog.find_value_object(object_name) else {
            return;
        };
        let number = obj.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1;
        let mut draft = FieldDraft::new(number);
        draft.normalize(&self.catalog);
        self.dialogs.add_object_field = Some(AddObjectFieldDialog {
            object_name: obj.name.clone(),
            draft,
            error: None,
        });
    }

    // ---------------------------------------------------------------------
    // 弹窗渲染调度
    // ---------------------------------------------------------------------

    pub(crate) fn render_dialogs(&mut self, ctx: &egui::Context) {
        self.render_new_table_dialog(ctx);
        self.render_new_row_dialog(ctx);
        self.render_add_field_dialog(ctx);
        self.render_table_meta_dialog(ctx);
        self.render_edit_field_dialog(ctx);
        self.render_enum_editor_dialog(ctx);
        self.render_object_editor_dialog(ctx);
        self.render_add_object_field_dialog(ctx);
    }

    // ---------------------------------------------------------------------
    // 非自增主键：新增行前先填写主键值
    // ---------------------------------------------------------------------

    fn render_new_row_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.new_row.take() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&d.table_name).cloned() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let palette = self.palette;

        egui::Window::new(format!("新增行 · {}", d.table_name))
            .id(egui::Id::unique("luban_new_row_dialog"))
            .open(&mut open)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.label(
                    RichText::new(
                        "该表的主键未开启自增，请先填写主键值。其余字段会按表头生成默认值（引用字段取第一个满足条件的候选），创建后可在右侧详情中继续修改。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "主键 {} ({})",
                            table.primary_key_field,
                            table.primary_key_type.display_name()
                        ))
                        .strong()
                        .size(12.5),
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut d.pk_input)
                            .desired_width(240.0)
                            .hint_text(match table.primary_key_type {
                                crate::schema::ScalarType::String => "如 sword_001",
                                _ => "请输入整数，如 1001",
                            }),
                    );
                    if resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        save_clicked = true;
                    }
                });
                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("创建行").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            let raw = d.pk_input.trim().to_string();
            let parsed = if raw.is_empty() {
                None
            } else {
                super::table_view::row_pk_json(&table, &raw)
            };
            match parsed {
                None => {
                    d.error = Some(format!(
                        "主键值 '{}' 不是合法的 {}",
                        raw,
                        table.primary_key_type.display_name()
                    ));
                }
                Some(pk_json) => match self.insert_default_row(&table, Some(pk_json)) {
                    Ok(pk) => {
                        self.set_toast(super::app::ToastKind::Success, format!("已新增行 #{pk}"));
                        return;
                    }
                    Err(err) => d.error = Some(format!("{err:#}")),
                },
            }
        }
        if open {
            self.dialogs.new_row = Some(d);
        }
    }

    // ---------------------------------------------------------------------
    // 新建表
    // ---------------------------------------------------------------------

    fn render_new_table_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.new_table.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut create_clicked = false;
        let palette = self.palette;

        egui::Window::new("新建配置表")
            .id(egui::Id::unique("luban_new_table_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(840.0)
            .show(ctx, |ui| {
                ui.set_width(810.0);
                ui.label(
                    RichText::new(
                        "先定义表头，再填写内容。对象与枚举必须先在「对象/枚举库」定义后复用；只用基本类型时可直接在这里选择。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                ui.add_space(6.0);

                let label_size = [72.0, 22.0];
                ui.horizontal(|ui| {
                    ui.add_sized(label_size, egui::Label::new("表名"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.table_name)
                            .desired_width(215.0)
                            .hint_text("如 EquipmentTable"),
                    );
                    ui.add_space(4.0);
                    ui.add_sized(label_size, egui::Label::new("行结构名"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.row_name)
                            .desired_width(215.0)
                            .hint_text("如 Equipment"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.add_sized(label_size, egui::Label::new("列表字段名"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.list_field)
                            .desired_width(215.0)
                            .hint_text("如 equipments"),
                    );
                    ui.add_space(4.0);
                    ui.add_sized(label_size, egui::Label::new("所在目录"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.folder)
                            .desired_width(215.0)
                            .hint_text("如 核心/装备（用 / 分多级）"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.add_sized(label_size, egui::Label::new("表说明"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.desc)
                            .desired_width(700.0)
                            .hint_text("给策划与程序看的表用途说明"),
                    );
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("表头字段").strong().size(13.5));
                    pill_badge(
                        ui,
                        &format!("{} 个字段", d.fields.len()),
                        palette.bg_header,
                        palette.text_muted,
                    );
                    ui.label(
                        RichText::new("必须且只能有一个主键；列表字段仅支持表根层级")
                            .color(palette.text_muted)
                            .size(11.5),
                    );
                });
                ui.add_space(3.0);

                let mut edit_idx: Option<usize> = None;
                let mut remove_idx: Option<usize> = None;
                let mut open_add = false;

                ScrollArea::vertical()
                    .id_salt("luban_new_table_fields")
                    .max_height(210.0)
                    .show(ui, |ui| {
                        for (idx, field) in d.fields.iter().enumerate() {
                            let is_editing = d.editing_index == Some(idx);
                            let bg = if is_editing {
                                palette.accent_soft
                            } else {
                                palette.bg_card
                            };
                            Frame::new()
                                .fill(bg)
                                .stroke(Stroke::new(
                                    1.0,
                                    if is_editing {
                                        palette.accent
                                    } else {
                                        palette.border_hairline
                                    },
                                ))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("{:>2}", field.number))
                                                .monospace()
                                                .size(11.0)
                                                .color(palette.text_muted),
                                        );
                                        ui.label(
                                            RichText::new(&field.name)
                                                .strong()
                                                .size(12.5)
                                                .color(palette.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(describe_editable_type(&field.field_type))
                                                .monospace()
                                                .size(11.0)
                                                .color(palette.text_secondary),
                                        );
                                        let (bg, fg) = palette.export_badge_colors(field.export);
                                        pill_badge(ui, field.export.as_str(), bg, fg);
                                        if field.primary_key {
                                            pill_badge(
                                                ui,
                                                if field.auto_increment { "PK·自增" } else { "PK" },
                                                palette.accent_soft,
                                                palette.accent_text,
                                            );
                                        }
                                        if field.index {
                                            pill_badge(ui, "索引", palette.bg_header, palette.text_muted);
                                        }
                                        if !field.desc.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&field.desc)
                                                        .size(11.0)
                                                        .color(palette.text_muted),
                                                )
                                                .truncate(),
                                            );
                                        }
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui.small_button("移除").clicked() {
                                                remove_idx = Some(idx);
                                            }
                                            if ui.small_button("编辑").clicked() {
                                                edit_idx = Some(idx);
                                            }
                                        });
                                    });
                                });
                            ui.add_space(3.0);
                        }
                    });

                if let Some(idx) = remove_idx {
                    d.fields.remove(idx);
                    if d.editing_index == Some(idx) {
                        d.editing_index = None;
                        d.field_editor = None;
                    } else if let Some(e) = d.editing_index {
                        if e > idx {
                            d.editing_index = Some(e - 1);
                        }
                    }
                }
                if let Some(idx) = edit_idx {
                    d.field_editor = Some(FieldDraft::from_editable(&d.fields[idx], &self.catalog));
                    d.editing_index = Some(idx);
                }

                ui.add_space(4.0);
                if ui.button(RichText::new("＋ 添加字段").size(12.5)).clicked() {
                    open_add = true;
                }
                if open_add {
                    let num = d.next_tag();
                    let mut draft = FieldDraft::new(num);
                    draft.normalize(&self.catalog);
                    d.field_editor = Some(draft);
                    d.editing_index = None;
                }

                if let Some(mut editor) = d.field_editor.take() {
                    let mut keep_editor = true;
                    ui.add_space(6.0);
                    let palette = palette;
                    Frame::new()
                        .fill(palette.bg_card)
                        .stroke(Stroke::new(1.0, palette.accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(if d.editing_index.is_some() {
                                        "编辑表头字段"
                                    } else {
                                        "添加表头字段"
                                    })
                                    .strong()
                                    .size(12.5)
                                    .color(palette.accent_text),
                                );
                                ui.label(
                                    RichText::new(
                                        "主键只能是基本类型整数/字符串；引用字段可配置条件过滤候选项。",
                                    )
                                    .color(palette.text_muted)
                                    .size(11.0),
                                );
                            });
                            ui.add_space(4.0);
                            render_field_draft(
                                ui,
                                &palette,
                                &self.catalog,
                                &self.db,
                                &mut editor,
                                "luban_new_table_field_draft",
                                true,
                                None,
                            );
                            ui.add_space(4.0);
                            let mut save_field = false;
                            let mut cancel_field = false;
                            ui.horizontal(|ui| {
                                if ui.button("保存字段").clicked() {
                                    save_field = true;
                                }
                                if ui.button("取消").clicked() {
                                    cancel_field = true;
                                }
                            });
                            if save_field {
                                match editor.to_editable(true, &self.catalog) {
                                    Ok(field) => {
                                        let field = EditableField {
                                            number: editor.number,
                                            ..field
                                        };
                                        if let Some(idx) = d.editing_index {
                                            if let Some(slot) = d.fields.get_mut(idx) {
                                                *slot = field;
                                            }
                                        } else {
                                            d.fields.push(field);
                                        }
                                        d.editing_index = None;
                                        keep_editor = false;
                                        d.error = None;
                                    }
                                    Err(err) => editor.error = Some(err),
                                }
                            } else if cancel_field {
                                d.editing_index = None;
                                keep_editor = false;
                            }
                        });
                    if keep_editor {
                        d.field_editor = Some(editor);
                    }
                }

                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(
                        RichText::new("创建配置表").color(egui::Color32::WHITE).strong(),
                    )
                    .fill(palette.accent)
                    .stroke(Stroke::NONE);
                    if ui.add(btn).clicked() {
                        create_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                    ui.label(
                        RichText::new("保存时会先编译校验 proto，再无损同步 SQLite。")
                            .color(palette.text_muted)
                            .size(11.0),
                    );
                });
            });

        if close_clicked {
            open = false;
        }
        if create_clicked {
            match self.create_table_from_dialog(&d) {
                Ok(created_name) => {
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!("已创建配置表 {created_name}，并写入 protobuf 表头与 SQLite。"),
                    );
                    return;
                }
                Err(err) => d.error = Some(format!("{err:#}")),
            }
        }
        if open {
            self.dialogs.new_table = Some(d);
        }
    }

    fn create_table_from_dialog(&mut self, d: &NewTableDialog) -> anyhow::Result<String> {
        let table_name = d.table_name.trim();
        if table_name.is_empty() {
            anyhow::bail!("请填写表名，例如 EquipmentTable");
        }
        let row_name = d.row_name.trim();
        if row_name.is_empty() {
            anyhow::bail!("请填写行结构名，例如 Equipment");
        }
        let list_field = d.list_field.trim();
        if list_field.is_empty() {
            anyhow::bail!("请填写列表字段名，例如 equipments");
        }
        if d.fields.is_empty() {
            anyhow::bail!("至少需要一个表头字段");
        }
        let pk_count = d.fields.iter().filter(|f| f.primary_key).count();
        if pk_count == 0 {
            anyhow::bail!("每张表必须有且只有一个主键字段：请编辑某个标量字段并勾选「主键」");
        }
        if pk_count > 1 {
            anyhow::bail!("一张表只能有一个主键字段，当前有 {pk_count} 个");
        }
        let folder = normalize_folder(&d.folder);
        let table = EditableTable {
            name: table_name.to_string(),
            desc: d.desc.trim().to_string(),
            folder,
            list_field_name: list_field.to_string(),
            row_message_name: row_name.to_string(),
        };
        let mut ws = self.workspace.clone();
        ws.add_table(table, d.fields.clone())?;
        self.persist_workspace(ws, true)?;

        self.activate_table(table_name);
        self.sidebar.locate_table(&self.catalog, table_name);
        Ok(table_name.to_string())
    }

    // ---------------------------------------------------------------------
    // 为已有表添加字段
    // ---------------------------------------------------------------------

    fn render_add_field_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.add_field.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let palette = self.palette;

        egui::Window::new(format!("添加字段 · {}", d.table_name))
            .id(egui::Id::unique("luban_add_field_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(720.0)
            .show(ctx, |ui| {
                ui.set_width(690.0);
                ui.label(
                    RichText::new(
                        "新列会追加到当前行结构末尾，并立即写入 protobuf 与 SQLite。导出端默认 c,s（前后端）。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                ui.add_space(8.0);
                Frame::new()
                    .fill(palette.bg_card)
                    .stroke(Stroke::new(1.0, palette.border_hairline))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_field_draft(
                            ui,
                            &palette,
                            &self.catalog,
                            &self.db,
                            &mut d.draft,
                            "luban_add_field_draft",
                            false,
                            Some(&d.table_name),
                        );
                    });
                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("保存字段").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            match self.add_field_from_dialog(&mut d) {
                Ok(()) => {
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!("已为 {} 添加字段 {}", d.table_name, d.draft.name.trim()),
                    );
                    return;
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    d.error = Some(msg.clone());
                    d.draft.error = Some(msg);
                }
            }
        }
        if open {
            self.dialogs.add_field = Some(d);
        }
    }

    fn add_field_from_dialog(&mut self, d: &mut AddFieldDialog) -> anyhow::Result<()> {
        let field = d
            .draft
            .to_editable(false, &self.catalog)
            .map_err(|e| anyhow::anyhow!(e))?;
        let mut ws = self.workspace.clone();
        ws.add_field_to_table(&d.table_name, field)?;
        self.persist_workspace(ws, true)?;
        Ok(())
    }

    // ---------------------------------------------------------------------
    // 表设置（目录 / 说明）
    // ---------------------------------------------------------------------

    fn render_table_meta_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.table_meta.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let palette = self.palette;

        egui::Window::new(format!("表设置 · {}", d.table_name))
            .id(egui::Id::unique("luban_table_meta_dialog"))
            .open(&mut open)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.set_width(450.0);
                ui.label(
                    RichText::new(
                        "修改表说明与侧边栏中的所在目录。目录可以多级，用 / 分隔；留空表示未分组。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("所在目录");
                    ui.add(
                        egui::TextEdit::singleline(&mut d.folder)
                            .desired_width(340.0)
                            .hint_text("如 核心/道具"),
                    );
                });
                ui.add_space(4.0);
                ui.label("表说明");
                ui.add(
                    egui::TextEdit::multiline(&mut d.desc)
                        .desired_width(440.0)
                        .desired_rows(3)
                        .hint_text("给策划与程序看的表用途说明"),
                );
                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            let mut ws = self.workspace.clone();
            match ws
                .update_table_meta(&d.table_name, d.folder.clone(), d.desc.clone())
                .and_then(|_| self.persist_workspace(ws, false))
            {
                Ok(()) => {
                    if self.active_table.as_deref() == Some(d.table_name.as_str()) {
                        self.sidebar.locate_table(&self.catalog, &d.table_name);
                    }
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!("已更新 {} 的表说明与目录。", d.table_name),
                    );
                    return;
                }
                Err(err) => d.error = Some(format!("{err:#}")),
            }
        }
        if open {
            self.dialogs.table_meta = Some(d);
        }
    }

    // ---------------------------------------------------------------------
    // 编辑已有字段（导出端 / 说明 / 索引 / 引用条件）
    // ---------------------------------------------------------------------

    fn render_edit_field_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.edit_field.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let palette = self.palette;

        egui::Window::new(format!("字段属性 · {} · {}", d.table_name, d.field_name))
            .id(egui::Id::unique("luban_edit_field_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(700.0)
            .show(ctx, |ui| {
                ui.set_width(670.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&d.field_name).strong().size(15.0));
                    ui.label(
                        RichText::new(&d.type_text)
                            .monospace()
                            .size(12.0)
                            .color(palette.text_secondary),
                    );
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("导出端");
                    egui::ComboBox::from_id_salt("luban_edit_field_export")
                        .width(150.0)
                        .selected_text(d.export.display_label())
                        .show_ui(ui, |ui| {
                            for target in ExportTarget::ALL {
                                ui.selectable_value(&mut d.export, target, target.display_label());
                            }
                        });
                    ui.checkbox(&mut d.index, "创建索引")
                        .on_hover_text("为基本类型 / 枚举列建立 SQLite B-Tree 索引");
                    ui.label("说明");
                });
                ui.add(
                    egui::TextEdit::singleline(&mut d.desc)
                        .desired_width(650.0)
                        .hint_text("字段含义 / 单位 / 默认值说明"),
                );

                if let (Some(target_table), Some(filter)) = (&d.target_table, &mut d.filter) {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "引用条件 · 目标表 {}（无条件的引用字段可留空；条件之间为 AND）",
                            target_table
                        ))
                        .color(palette.text_secondary)
                        .size(12.0),
                    );
                    render_filter_builder(
                        ui,
                        &palette,
                        &self.catalog,
                        &self.db,
                        target_table,
                        filter,
                        "luban_edit_field_filter",
                    );
                }

                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("保存字段属性").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                    ui.label(
                        RichText::new("修改导出端会立即影响 export / codegen 的字段裁剪。")
                            .color(palette.text_muted)
                            .size(11.0),
                    );
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            match self.update_field_from_dialog(&d) {
                Ok(()) => {
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!("已更新字段 {}（已写回 proto）。", d.field_name),
                    );
                    return;
                }
                Err(err) => d.error = Some(format!("{err:#}")),
            }
        }
        if open {
            self.dialogs.edit_field = Some(d);
        }
    }

    fn update_field_from_dialog(&mut self, d: &EditFieldDialog) -> anyhow::Result<()> {
        let mut ws = self.workspace.clone();
        let new_filter = if let (Some(target_name), Some(filter)) = (&d.target_table, &d.filter) {
            let target = self
                .catalog
                .find_table(target_name)
                .ok_or_else(|| anyhow::anyhow!("目标表 {target_name} 不存在"))?;
            Some(filter.to_filter_expr(target))
        } else {
            None
        };
        ws.update_table_field_meta(
            &d.table_name,
            &d.field_name,
            d.export,
            d.index,
            d.desc.clone(),
            new_filter,
        )?;
        self.persist_workspace(ws, false)
    }

    // ---------------------------------------------------------------------
    // 枚举编辑器
    // ---------------------------------------------------------------------

    fn render_enum_editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.enum_editor.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let mut add_variant = false;
        let mut remove_variant: Option<usize> = None;
        let palette = self.palette;
        let title = match &d.original {
            Some(orig) => format!("编辑枚举 · {orig}"),
            None => "新建枚举".to_string(),
        };
        let editing = d.original.is_some();

        egui::Window::new(title)
            .id(egui::Id::unique("luban_enum_editor_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.set_width(530.0);
                ui.label(
                    RichText::new(
                        "枚举名与枚举项名需为合法 proto 标识符（英文字母开头，仅字母/数字/下划线）；必须有一项编号为 0（默认值）。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                if let Some(owner) = &d.owner_message {
                    ui.label(
                        RichText::new(format!("该枚举嵌套定义在消息 {owner} 中。"))
                            .color(palette.text_secondary)
                            .size(12.0),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("枚举名");
                    ui.add_enabled(
                        !editing,
                        egui::TextEdit::singleline(&mut d.name)
                            .desired_width(260.0)
                            .hint_text("如 Rarity"),
                    );
                    if editing {
                        ui.label(
                            RichText::new("已有枚举不可改名（避免破坏引用）")
                                .color(palette.text_muted)
                                .size(11.0),
                        );
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("枚举项").strong().size(13.0));
                ui.add_space(2.0);

                ScrollArea::vertical()
                    .id_salt("luban_enum_variants")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (idx, v) in d.variants.iter_mut().enumerate() {
                            ui.push_id(("luban_enum_variant_row", idx), |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:>2}", idx + 1))
                                            .monospace()
                                            .size(11.0)
                                            .color(palette.text_muted),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut v.name)
                                            .desired_width(230.0)
                                            .hint_text("枚举项名，如 Golden"),
                                    );
                                    ui.label("=");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut v.number)
                                            .desired_width(70.0)
                                            .hint_text("整数"),
                                    );
                                    if idx == 0 && v.number.trim() == "0" {
                                        pill_badge(
                                            ui,
                                            "默认值",
                                            palette.bg_header,
                                            palette.text_muted,
                                        );
                                    }
                                    if ui.small_button("×").on_hover_text("移除这个枚举项").clicked() {
                                        remove_variant = Some(idx);
                                    }
                                });
                            });
                            ui.add_space(2.0);
                        }
                    });
                if let Some(idx) = remove_variant {
                    if d.variants.len() > 1 {
                        d.variants.remove(idx);
                    }
                }
                if ui.button("＋ 添加枚举项").clicked() {
                    add_variant = true;
                }
                if add_variant {
                    let next_num = d
                        .variants
                        .iter()
                        .filter_map(|v| v.number.trim().parse::<i32>().ok())
                        .max()
                        .unwrap_or(-1)
                        + 1;
                    d.variants.push(VariantDraft {
                        name: String::new(),
                        number: next_num.to_string(),
                    });
                }
                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("保存枚举").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            match self.save_enum_from_dialog(&d) {
                Ok(proto_name) => {
                    self.studio.selected = Some(StudioSelection::Enum(proto_name.clone()));
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!("已保存枚举 {proto_name}。"),
                    );
                    return;
                }
                Err(err) => d.error = Some(format!("{err:#}")),
            }
        }
        if open {
            self.dialogs.enum_editor = Some(d);
        }
    }

    fn save_enum_from_dialog(&mut self, d: &EnumEditorDialog) -> anyhow::Result<String> {
        let name = d.name.trim();
        validate_proto_type_name(name, "枚举名")?;
        if d.variants.is_empty() {
            anyhow::bail!("枚举至少需要一个枚举项");
        }
        // 新建时不允许覆盖已有类型
        if d.original.is_none() && self.catalog.find_enum(name).is_some() {
            anyhow::bail!("已存在名为 '{name}' 的枚举；请从左侧选择它再编辑，或换一个名字");
        }
        let mut variants = Vec::with_capacity(d.variants.len());
        let mut seen_names = std::collections::HashSet::new();
        let mut seen_nums = std::collections::HashSet::new();
        for (i, v) in d.variants.iter().enumerate() {
            let vname = v.name.trim();
            validate_proto_type_name(vname, &format!("第 {} 个枚举项名称", i + 1))?;
            if !seen_names.insert(vname.to_string()) {
                anyhow::bail!("枚举项名称 '{vname}' 重复");
            }
            let num: i32 = v.number.trim().parse().map_err(|_| {
                anyhow::anyhow!("枚举项 {vname} 的编号 '{}' 不是有效整数", v.number.trim())
            })?;
            if !seen_nums.insert(num) {
                anyhow::bail!("枚举编号 {num} 重复（不支持 enum alias）");
            }
            variants.push((vname.to_string(), num));
        }
        if !seen_nums.contains(&0) {
            anyhow::bail!("proto3 要求枚举必须包含编号为 0 的默认项");
        }

        let proto_name = match &d.owner_message {
            Some(owner) => format!("{owner}.{name}"),
            None => name.to_string(),
        };
        let proto_enum = EditableEnum {
            name: name.to_string(),
            owner_message: d.owner_message.clone(),
            variants,
        };
        let mut ws = self.workspace.clone();
        match (&d.original, &d.owner_message) {
            (Some(_), Some(owner)) => {
                let msg = ws
                    .messages
                    .iter_mut()
                    .find(|m| m.name == *owner)
                    .ok_or_else(|| anyhow::anyhow!("未找到嵌套枚举所属消息 {owner}"))?;
                let slot = msg
                    .nested_enums
                    .iter_mut()
                    .find(|e| e.name == proto_enum.name)
                    .ok_or_else(|| anyhow::anyhow!("未找到嵌套枚举 {proto_name}"))?;
                *slot = proto_enum;
            }
            _ => {
                ws.upsert_top_enum(proto_enum)?;
            }
        }
        self.persist_workspace(ws, true)?;
        Ok(proto_name)
    }

    // ---------------------------------------------------------------------
    // 新建值对象（可复用对象树）
    // ---------------------------------------------------------------------

    fn render_object_editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.object_editor.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let palette = self.palette;

        egui::Window::new("新建值对象")
            .id(egui::Id::unique("luban_object_editor_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(800.0)
            .show(ctx, |ui| {
                ui.set_width(770.0);
                ui.label(
                    RichText::new(
                        "值对象是一组可复用的字段（例如 Reward { item_id, count }）。定义后可在新建表 / 添加字段时选择「自定义对象」或「列表 · 自定义对象」。对象内部字段不能是主键，也不能是列表。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("对象名");
                    ui.add(
                        egui::TextEdit::singleline(&mut d.name)
                            .desired_width(240.0)
                            .hint_text("如 Reward、TaskCondition"),
                    );
                    ui.label(
                        RichText::new("简单但会被多张表复用的字段组，先定义后使用。")
                            .color(palette.text_muted)
                            .size(11.0),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("对象字段").strong().size(13.0));
                    pill_badge(
                        ui,
                        &format!("{} 个字段", d.fields.len()),
                        palette.bg_header,
                        palette.text_muted,
                    );
                });
                ui.add_space(3.0);

                let mut edit_idx: Option<usize> = None;
                let mut remove_idx: Option<usize> = None;
                let mut open_add = false;
                ScrollArea::vertical()
                    .id_salt("luban_object_fields")
                    .max_height(190.0)
                    .show(ui, |ui| {
                        for (idx, field) in d.fields.iter().enumerate() {
                            Frame::new()
                                .fill(palette.bg_card)
                                .stroke(Stroke::new(1.0, palette.border_hairline))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("{:>2}", field.number))
                                                .monospace()
                                                .size(11.0)
                                                .color(palette.text_muted),
                                        );
                                        ui.label(RichText::new(&field.name).strong().size(12.5));
                                        ui.label(
                                            RichText::new(describe_editable_type(&field.field_type))
                                                .monospace()
                                                .size(11.0)
                                                .color(palette.text_secondary),
                                        );
                                        let (bg, fg) = palette.export_badge_colors(field.export);
                                        pill_badge(ui, field.export.as_str(), bg, fg);
                                        if !field.desc.is_empty() {
                                            ui.label(
                                                RichText::new(&field.desc)
                                                    .color(palette.text_muted)
                                                    .size(11.0),
                                            );
                                        }
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui.small_button("移除").clicked() {
                                                remove_idx = Some(idx);
                                            }
                                            if ui.small_button("编辑").clicked() {
                                                edit_idx = Some(idx);
                                            }
                                        });
                                    });
                                });
                            ui.add_space(3.0);
                        }
                    });
                if let Some(idx) = remove_idx {
                    d.fields.remove(idx);
                    if d.editing_index == Some(idx) {
                        d.editing_index = None;
                        d.field_editor = None;
                    } else if let Some(e) = d.editing_index {
                        if e > idx {
                            d.editing_index = Some(e - 1);
                        }
                    }
                }
                if let Some(idx) = edit_idx {
                    d.field_editor = Some(FieldDraft::from_editable(&d.fields[idx], &self.catalog));
                    d.editing_index = Some(idx);
                }
                if ui.button(RichText::new("＋ 添加字段").size(12.5)).clicked() {
                    open_add = true;
                }
                if open_add {
                    let num = d.next_tag();
                    let mut draft = FieldDraft::new(num);
                    draft.normalize(&self.catalog);
                    d.field_editor = Some(draft);
                    d.editing_index = None;
                }

                if let Some(mut editor) = d.field_editor.take() {
                    let mut keep_editor = true;
                    ui.add_space(6.0);
                    Frame::new()
                        .fill(palette.bg_card)
                        .stroke(Stroke::new(1.0, palette.accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(if d.editing_index.is_some() {
                                    "编辑对象字段"
                                } else {
                                    "添加对象字段"
                                })
                                .strong()
                                .size(12.0)
                                .color(palette.accent_text),
                            );
                            ui.add_space(3.0);
                            render_field_draft(
                                ui,
                                &palette,
                                &self.catalog,
                                &self.db,
                                &mut editor,
                                "luban_object_field_draft",
                                false,
                                None,
                            );
                            ui.add_space(4.0);
                            let mut save_field = false;
                            let mut cancel_field = false;
                            ui.horizontal(|ui| {
                                if ui.button("保存字段").clicked() {
                                    save_field = true;
                                }
                                if ui.button("取消").clicked() {
                                    cancel_field = true;
                                }
                            });
                            if save_field {
                                match editor.to_editable(false, &self.catalog) {
                                    Ok(field) => {
                                        let field = EditableField {
                                            number: editor.number,
                                            ..field
                                        };
                                        if let Some(idx) = d.editing_index {
                                            if let Some(slot) = d.fields.get_mut(idx) {
                                                *slot = field;
                                            }
                                        } else {
                                            d.fields.push(field);
                                        }
                                        d.editing_index = None;
                                        keep_editor = false;
                                        d.error = None;
                                    }
                                    Err(err) => editor.error = Some(err),
                                }
                            } else if cancel_field {
                                d.editing_index = None;
                                keep_editor = false;
                            }
                        });
                    if keep_editor {
                        d.field_editor = Some(editor);
                    }
                }

                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(
                        RichText::new("创建值对象").color(egui::Color32::WHITE).strong(),
                    )
                    .fill(palette.accent)
                    .stroke(Stroke::NONE);
                    if ui.add(btn).clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                    ui.label(
                        RichText::new("创建后可在新建表 / 添加字段中直接选用，或稍后继续添加字段。")
                            .color(palette.text_muted)
                            .size(11.0),
                    );
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            match self.save_object_from_dialog(&d) {
                Ok(name) => {
                    self.studio.selected = Some(StudioSelection::Object(name.clone()));
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!("已创建值对象 {name}，现在可以在表头中复用它了。"),
                    );
                    return;
                }
                Err(err) => d.error = Some(format!("{err:#}")),
            }
        }
        if open {
            self.dialogs.object_editor = Some(d);
        }
    }

    fn save_object_from_dialog(&mut self, d: &ObjectEditorDialog) -> anyhow::Result<String> {
        let name = d.name.trim();
        validate_proto_type_name(name, "值对象名称")?;
        if d.fields.is_empty() {
            anyhow::bail!("值对象至少需要一个字段");
        }
        if self.catalog.value_objects.iter().any(|o| o.name == name) {
            anyhow::bail!(
                "已存在同名值对象 '{name}'。如需扩展它，请在对象详情页使用「添加字段」。"
            );
        }
        if self
            .catalog
            .tables
            .iter()
            .any(|t| t.name == name || t.row_message_name == name)
        {
            anyhow::bail!("名称 '{name}' 已被配置表使用，请换一个名字");
        }
        let mut ws = self.workspace.clone();
        ws.upsert_value_object(name.to_string(), d.fields.clone())?;
        self.persist_workspace(ws, true)?;
        self.view = super::app::MainView::Studio;
        Ok(name.to_string())
    }

    // ---------------------------------------------------------------------
    // 为已有值对象追加字段
    // ---------------------------------------------------------------------

    fn render_add_object_field_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialogs.add_object_field.take() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        let mut save_clicked = false;
        let palette = self.palette;

        egui::Window::new(format!("添加对象字段 · {}", d.object_name))
            .id(egui::Id::unique("luban_add_object_field_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(720.0)
            .show(ctx, |ui| {
                ui.set_width(690.0);
                ui.label(
                    RichText::new(
                        "该字段会追加到值对象定义中。所有使用这个对象的表头会同步展开出新列（SQLite 无损加列）。若已有数据不满足新列约束（例如引用列找不到合法候选项），保存会被拦截并回滚。",
                    )
                    .color(palette.text_muted)
                    .size(12.0),
                );
                ui.add_space(8.0);
                Frame::new()
                    .fill(palette.bg_card)
                    .stroke(Stroke::new(1.0, palette.border_hairline))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_field_draft(
                            ui,
                            &palette,
                            &self.catalog,
                            &self.db,
                            &mut d.draft,
                            "luban_add_object_field_draft",
                            false,
                            None,
                        );
                    });
                if let Some(err) = &d.error {
                    ui.add_space(6.0);
                    ui.colored_label(palette.danger, RichText::new(err).size(12.0));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("保存字段").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("取消").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if save_clicked {
            match self.add_object_field_from_dialog(&mut d) {
                Ok(()) => {
                    self.set_toast(
                        super::app::ToastKind::Success,
                        format!(
                            "已为值对象 {} 添加字段 {}。",
                            d.object_name,
                            d.draft.name.trim()
                        ),
                    );
                    return;
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    d.error = Some(msg.clone());
                    d.draft.error = Some(msg);
                }
            }
        }
        if open {
            self.dialogs.add_object_field = Some(d);
        }
    }

    fn add_object_field_from_dialog(&mut self, d: &mut AddObjectFieldDialog) -> anyhow::Result<()> {
        let field = d
            .draft
            .to_editable(false, &self.catalog)
            .map_err(|e| anyhow::anyhow!(e))?;
        let mut ws = self.workspace.clone();
        let obj = ws
            .messages
            .iter_mut()
            .find(|m| m.name == d.object_name && !m.is_table_row)
            .ok_or_else(|| anyhow::anyhow!("未找到值对象 {}", d.object_name))?;
        if obj.fields.iter().any(|f| f.name == field.name) {
            anyhow::bail!("值对象 {} 已存在同名字段 '{}'", d.object_name, field.name);
        }
        obj.fields.push(field);
        self.persist_workspace(ws, true)?;
        Ok(())
    }
}

fn normalize_folder(raw: &str) -> String {
    raw.replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

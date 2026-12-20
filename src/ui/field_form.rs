//! 可复用的表头字段编辑器：新建表、为已有表加列、定义可复用值对象时共享同一套表单与校验。

use eframe::egui::{self, RichText, Ui};

use crate::proto_writer::{EditableField, EditableFieldType};
use crate::schema::{
    ExportTarget, FieldKind, FieldSchema, ListItemKind, ScalarType, SchemaCatalog,
};
use crate::storage::ConfigDb;

use super::filter_builder::{FilterDraft, render_filter_builder};
use super::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldTypeChoice {
    Scalar,
    Enum,
    Ref,
    Object,
    ListScalar,
    ListEnum,
    ListRef,
    ListObject,
}

impl FieldTypeChoice {
    pub const TABLE_CHOICES: [Self; 8] = [
        Self::Scalar,
        Self::Enum,
        Self::Ref,
        Self::Object,
        Self::ListScalar,
        Self::ListEnum,
        Self::ListRef,
        Self::ListObject,
    ];

    pub const OBJECT_CHOICES: [Self; 4] = [Self::Scalar, Self::Enum, Self::Ref, Self::Object];

    pub fn label(self) -> &'static str {
        match self {
            Self::Scalar => "基本类型",
            Self::Enum => "枚举",
            Self::Ref => "引用其他表",
            Self::Object => "自定义对象",
            Self::ListScalar => "列表 · 基本类型",
            Self::ListEnum => "列表 · 枚举",
            Self::ListRef => "列表 · 引用其他表",
            Self::ListObject => "列表 · 自定义对象",
        }
    }

    pub fn is_list(self) -> bool {
        matches!(
            self,
            Self::ListScalar | Self::ListEnum | Self::ListRef | Self::ListObject
        )
    }

    pub fn is_ref(self) -> bool {
        matches!(self, Self::Ref | Self::ListRef)
    }
}

/// 字段草稿：在真正写入 proto 前允许用户反复调整（不会污染真实表头）。
#[derive(Debug, Clone)]
pub struct FieldDraft {
    /// 0 表示尚未分配；由调用方在新增时设置为下一个空闲 tag。
    pub number: u32,
    pub name: String,
    pub type_choice: FieldTypeChoice,
    pub scalar: ScalarType,
    pub enum_type: String,
    pub ref_table: String,
    pub ref_field: String,
    pub ref_scalar: ScalarType,
    pub filter: FilterDraft,
    pub object_name: String,
    pub export: ExportTarget,
    pub desc: String,
    pub index: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub error: Option<String>,
}

impl FieldDraft {
    pub fn new(number: u32) -> Self {
        Self {
            number,
            name: String::new(),
            type_choice: FieldTypeChoice::Scalar,
            scalar: ScalarType::Int32,
            enum_type: String::new(),
            ref_table: String::new(),
            ref_field: String::new(),
            ref_scalar: ScalarType::Int32,
            filter: FilterDraft::default(),
            object_name: String::new(),
            export: ExportTarget::Both,
            desc: String::new(),
            index: false,
            primary_key: false,
            auto_increment: false,
            error: None,
        }
    }

    /// 新表默认第一列：自增整数主键 `id`。
    pub fn new_primary_key(number: u32) -> Self {
        Self {
            name: "id".to_string(),
            scalar: ScalarType::Int32,
            primary_key: true,
            auto_increment: true,
            desc: "主键 ID".to_string(),
            ..Self::new(number)
        }
    }

    pub fn from_editable(field: &EditableField, catalog: &SchemaCatalog) -> Self {
        let mut draft = Self::new(field.number);
        draft.name = field.name.clone();
        draft.export = field.export;
        draft.desc = field.desc.clone();
        draft.index = field.index;
        draft.primary_key = field.primary_key;
        draft.auto_increment = field.auto_increment;
        match &field.field_type {
            EditableFieldType::Scalar(st) => {
                draft.type_choice = FieldTypeChoice::Scalar;
                draft.scalar = *st;
            }
            EditableFieldType::Enum(proto_name) => {
                draft.type_choice = FieldTypeChoice::Enum;
                draft.enum_type = proto_name.clone();
            }
            EditableFieldType::Ref {
                scalar_type,
                target_table,
                target_field,
                filter,
            } => {
                draft.type_choice = FieldTypeChoice::Ref;
                draft.ref_scalar = *scalar_type;
                draft.ref_table = target_table.clone();
                draft.ref_field = target_field.clone();
                draft.filter = FilterDraft::from_raw_str(filter, catalog.find_table(target_table));
            }
            EditableFieldType::Object(name) => {
                draft.type_choice = FieldTypeChoice::Object;
                draft.object_name = name.clone();
            }
            EditableFieldType::ListScalar(st) => {
                draft.type_choice = FieldTypeChoice::ListScalar;
                draft.scalar = *st;
            }
            EditableFieldType::ListEnum(proto_name) => {
                draft.type_choice = FieldTypeChoice::ListEnum;
                draft.enum_type = proto_name.clone();
            }
            EditableFieldType::ListRef {
                scalar_type,
                target_table,
                target_field,
                filter,
            } => {
                draft.type_choice = FieldTypeChoice::ListRef;
                draft.ref_scalar = *scalar_type;
                draft.ref_table = target_table.clone();
                draft.ref_field = target_field.clone();
                draft.filter = FilterDraft::from_raw_str(filter, catalog.find_table(target_table));
            }
            EditableFieldType::ListObject(name) => {
                draft.type_choice = FieldTypeChoice::ListObject;
                draft.object_name = name.clone();
            }
        }
        draft.normalize(catalog);
        draft
    }

    /// 让草稿中依赖 catalog 的选择始终指向仍然存在的类型，并修正主键/自增的组合。
    pub fn normalize(&mut self, catalog: &SchemaCatalog) {
        match self.type_choice {
            FieldTypeChoice::Enum | FieldTypeChoice::ListEnum => {
                if !catalog
                    .enums
                    .iter()
                    .any(|e| e.proto_type_name == self.enum_type)
                {
                    self.enum_type = catalog
                        .enums
                        .first()
                        .map(|e| e.proto_type_name.clone())
                        .unwrap_or_default();
                }
            }
            FieldTypeChoice::Ref | FieldTypeChoice::ListRef => {
                if catalog.find_table(&self.ref_table).is_none() {
                    self.ref_table = catalog
                        .tables
                        .first()
                        .map(|t| t.name.clone())
                        .unwrap_or_default();
                    self.filter = FilterDraft::default();
                }
                if let Some(target) = catalog.find_table(&self.ref_table) {
                    self.ref_field = target.primary_key_field.clone();
                    self.ref_scalar = target.primary_key_type;
                } else {
                    self.ref_field.clear();
                }
            }
            FieldTypeChoice::Object | FieldTypeChoice::ListObject => {
                if !catalog
                    .value_objects
                    .iter()
                    .any(|o| o.name == self.object_name)
                {
                    self.object_name = catalog
                        .value_objects
                        .first()
                        .map(|o| o.name.clone())
                        .unwrap_or_default();
                }
            }
            _ => {}
        }

        if !matches!(self.type_choice, FieldTypeChoice::Scalar) || !self.scalar.is_pk_capable() {
            self.primary_key = false;
        }
        if !self.primary_key || !self.scalar.is_integer() {
            self.auto_increment = false;
        }
    }

    /// 将草稿转为可写入 proto 的 `EditableField`，并给出面向策划的中文校验提示。
    pub fn to_editable(
        &self,
        allow_pk: bool,
        catalog: &SchemaCatalog,
    ) -> Result<EditableField, String> {
        let mut draft = self.clone();
        draft.name = draft.name.trim().to_string();
        if draft.name.is_empty() {
            return Err("请填写字段名（英文字母或下划线开头）".to_string());
        }
        if let Err(err) = crate::proto_writer::validate_proto_field_name(&draft.name, "字段名") {
            return Err(format!("{err}"));
        }
        draft.normalize(catalog);

        let field_type = match draft.type_choice {
            FieldTypeChoice::Scalar => EditableFieldType::Scalar(draft.scalar),
            FieldTypeChoice::Enum => {
                if draft.enum_type.is_empty() {
                    return Err(
                        "尚未选择枚举。请先在「对象/枚举库」定义枚举，再回到这里选择。".into(),
                    );
                }
                EditableFieldType::Enum(draft.enum_type.clone())
            }
            FieldTypeChoice::Ref => {
                let (target_table, target_field, filter) = draft.ref_parts(catalog)?;
                EditableFieldType::Ref {
                    scalar_type: draft.ref_scalar,
                    target_table,
                    target_field,
                    filter,
                }
            }
            FieldTypeChoice::Object => {
                if draft.object_name.is_empty() {
                    return Err("尚未选择自定义对象。请先在「对象/枚举库」定义值对象。".into());
                }
                EditableFieldType::Object(draft.object_name.clone())
            }
            FieldTypeChoice::ListScalar => EditableFieldType::ListScalar(draft.scalar),
            FieldTypeChoice::ListEnum => {
                if draft.enum_type.is_empty() {
                    return Err("尚未选择枚举。请先在「对象/枚举库」定义枚举。".into());
                }
                EditableFieldType::ListEnum(draft.enum_type.clone())
            }
            FieldTypeChoice::ListRef => {
                let (target_table, target_field, filter) = draft.ref_parts(catalog)?;
                EditableFieldType::ListRef {
                    scalar_type: draft.ref_scalar,
                    target_table,
                    target_field,
                    filter,
                }
            }
            FieldTypeChoice::ListObject => {
                if draft.object_name.is_empty() {
                    return Err("尚未选择自定义对象。请先在「对象/枚举库」定义值对象。".into());
                }
                EditableFieldType::ListObject(draft.object_name.clone())
            }
        };

        if !allow_pk && draft.type_choice.is_list() {
            return Err("值对象内部字段不能使用列表；repeated 仅支持配置表顶层字段。".into());
        }

        let primary_key = allow_pk && draft.primary_key;
        if primary_key {
            if !matches!(draft.type_choice, FieldTypeChoice::Scalar) {
                return Err(
                    "主键必须是基本标量类型（整数或字符串），不能是枚举/引用/对象/列表。".into(),
                );
            }
            if !draft.scalar.is_pk_capable() {
                return Err("主键仅支持 int32 / int64 / uint32 / uint64 / string。".into());
            }
        }
        let auto_increment = primary_key && draft.auto_increment && draft.scalar.is_integer();

        if draft.number == 0 {
            return Err("字段编号无效（必须为正整数）".into());
        }

        Ok(EditableField {
            name: draft.name,
            number: draft.number,
            primary_key,
            auto_increment,
            index: draft.index,
            export: draft.export,
            desc: draft.desc.trim().to_string(),
            field_type,
        })
    }

    fn ref_parts(&self, catalog: &SchemaCatalog) -> Result<(String, String, String), String> {
        let Some(target) = catalog.find_table(&self.ref_table) else {
            return Err("尚未选择要引用的目标表".into());
        };
        let expr = self.filter.to_filter_expr(target);
        Ok((
            target.name.clone(),
            target.primary_key_field.clone(),
            expr.trim().to_string(),
        ))
    }
}

/// 渲染字段编辑器表单。`source_table` 用于在“为已有表添加字段”时排除自我引用。
/// 返回 false 仅表示没有发生变化（调用方可忽略）。
#[allow(clippy::too_many_arguments)]
pub fn render_field_draft(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    draft: &mut FieldDraft,
    id_salt: &str,
    allow_pk: bool,
    source_table: Option<&str>,
) -> bool {
    draft.normalize(catalog);
    let mut changed = false;

    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("字段名")
                .color(palette.text_secondary)
                .size(12.5),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut draft.name)
                    .desired_width(150.0)
                    .hint_text("如 quality"),
            )
            .changed()
        {
            draft.error = None;
            changed = true;
        }
        ui.label(
            RichText::new("类型")
                .color(palette.text_secondary)
                .size(12.5),
        );
        egui::ComboBox::from_id_salt(format!("{id_salt}_type_choice"))
            .width(142.0)
            .selected_text(draft.type_choice.label())
            .show_ui(ui, |ui| {
                let choices: &[FieldTypeChoice] = if allow_pk {
                    &FieldTypeChoice::TABLE_CHOICES
                } else {
                    &FieldTypeChoice::OBJECT_CHOICES
                };
                for choice in choices {
                    if ui
                        .selectable_value(&mut draft.type_choice, *choice, choice.label())
                        .changed()
                    {
                        draft.error = None;
                        changed = true;
                    }
                }
            });
        ui.label(
            RichText::new("导出端")
                .color(palette.text_secondary)
                .size(12.5),
        );
        egui::ComboBox::from_id_salt(format!("{id_salt}_export"))
            .width(112.0)
            .selected_text(RichText::new(draft.export.display_label()).size(12.0))
            .show_ui(ui, |ui| {
                for target in ExportTarget::ALL {
                    ui.selectable_value(&mut draft.export, target, target.display_label())
                        .on_hover_text("c = 前端 / s = 后端 / c,s = 前后端同步导出（默认）");
                }
            });
    });

    // 类型切换后自动兜底到第一个可用选项，保证下拉框永远显示真实有效的值。
    draft.normalize(catalog);

    match draft.type_choice {
        FieldTypeChoice::Scalar | FieldTypeChoice::ListScalar => {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("基本类型")
                        .color(palette.text_secondary)
                        .size(12.5),
                );
                egui::ComboBox::from_id_salt(format!("{id_salt}_scalar"))
                    .width(120.0)
                    .selected_text(draft.scalar.display_name())
                    .show_ui(ui, |ui| {
                        for st in ScalarType::ALL {
                            ui.selectable_value(&mut draft.scalar, st, st.display_name());
                        }
                    });
                if matches!(draft.type_choice, FieldTypeChoice::ListScalar) {
                    ui.label(
                        RichText::new("repeated 标量列表")
                            .color(palette.text_muted)
                            .size(11.5),
                    );
                }
            });
        }
        FieldTypeChoice::Enum | FieldTypeChoice::ListEnum => {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("复用枚举")
                        .color(palette.text_secondary)
                        .size(12.5),
                );
                if catalog.enums.is_empty() {
                    ui.label(
                        RichText::new("尚无枚举。请先到左侧「对象/枚举库」定义枚举，再回来选择。")
                            .color(palette.warn)
                            .size(12.0),
                    );
                } else {
                    egui::ComboBox::from_id_salt(format!("{id_salt}_enum"))
                        .width(220.0)
                        .selected_text(if draft.enum_type.is_empty() {
                            "（请选择）".to_string()
                        } else {
                            draft.enum_type.clone()
                        })
                        .show_ui(ui, |ui| {
                            for en in &catalog.enums {
                                let label = if en.owner_message.is_some() {
                                    format!(
                                        "{}  · 嵌套于 {}",
                                        en.proto_type_name,
                                        en.owner_message.as_deref().unwrap_or("")
                                    )
                                } else {
                                    en.proto_type_name.clone()
                                };
                                ui.selectable_value(
                                    &mut draft.enum_type,
                                    en.proto_type_name.clone(),
                                    label,
                                );
                            }
                        });
                    if let Some(en) = catalog
                        .enums
                        .iter()
                        .find(|e| e.proto_type_name == draft.enum_type)
                    {
                        let preview: Vec<String> = en
                            .variants
                            .iter()
                            .take(6)
                            .map(|(n, v)| format!("{n}={v}"))
                            .collect();
                        ui.label(
                            RichText::new(preview.join("  "))
                                .monospace()
                                .size(11.0)
                                .color(palette.text_muted),
                        );
                    }
                }
            });
        }
        FieldTypeChoice::Ref | FieldTypeChoice::ListRef => {
            let targets: Vec<String> = catalog
                .tables
                .iter()
                .filter(|t| Some(t.name.as_str()) != source_table)
                .map(|t| t.name.clone())
                .collect();
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("引用目标表")
                        .color(palette.text_secondary)
                        .size(12.5),
                );
                if targets.is_empty() {
                    ui.label(
                        RichText::new("没有可引用的其他配置表")
                            .color(palette.warn)
                            .size(12.0),
                    );
                } else {
                    if !targets.contains(&draft.ref_table) {
                        draft.ref_table = targets[0].clone();
                        draft.filter = FilterDraft::default();
                        draft.normalize(catalog);
                    }
                    let mut changed_target = false;
                    egui::ComboBox::from_id_salt(format!("{id_salt}_ref_table"))
                        .width(180.0)
                        .selected_text(&draft.ref_table)
                        .show_ui(ui, |ui| {
                            for target in &targets {
                                if ui
                                    .selectable_value(&mut draft.ref_table, target.clone(), target)
                                    .changed()
                                {
                                    changed_target = true;
                                }
                            }
                        });
                    if changed_target {
                        draft.filter = FilterDraft::default();
                        draft.normalize(catalog);
                        changed = true;
                    }
                    if let Some(target) = catalog.find_table(&draft.ref_table) {
                        draft.ref_field = target.primary_key_field.clone();
                        draft.ref_scalar = target.primary_key_type;
                        ui.label(
                            RichText::new(format!(
                                "→ {}.{}  ({})",
                                target.name,
                                target.primary_key_field,
                                target.primary_key_type.display_name()
                            ))
                            .monospace()
                            .size(11.5)
                            .color(palette.accent_text),
                        );
                    }
                }
            });
            if let Some(target) = catalog.find_table(&draft.ref_table) {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("引用条件（下拉候选项只保留满足条件的行）")
                        .color(palette.text_secondary)
                        .size(12.0),
                );
                render_filter_builder(
                    ui,
                    palette,
                    catalog,
                    db,
                    &target.name,
                    &mut draft.filter,
                    &format!("{id_salt}_ref_filter"),
                );
            }
        }
        FieldTypeChoice::Object | FieldTypeChoice::ListObject => {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("复用对象")
                        .color(palette.text_secondary)
                        .size(12.5),
                );
                if catalog.value_objects.is_empty() {
                    ui.label(
                        RichText::new(
                            "尚无自定义对象。请先到左侧「对象/枚举库」定义可复用的对象树。",
                        )
                        .color(palette.warn)
                        .size(12.0),
                    );
                } else {
                    egui::ComboBox::from_id_salt(format!("{id_salt}_object"))
                        .width(220.0)
                        .selected_text(if draft.object_name.is_empty() {
                            "（请选择）".to_string()
                        } else {
                            draft.object_name.clone()
                        })
                        .show_ui(ui, |ui| {
                            for obj in &catalog.value_objects {
                                if ui
                                    .selectable_value(
                                        &mut draft.object_name,
                                        obj.name.clone(),
                                        format!("{}  · {} 个字段", obj.name, obj.fields.len()),
                                    )
                                    .changed()
                                {
                                    draft.error = None;
                                    changed = true;
                                }
                            }
                        });
                }
            });
        }
    }

    ui.horizontal_wrapped(|ui| {
        if ui.checkbox(&mut draft.index, "创建索引").changed() {
            changed = true;
        }
        if allow_pk {
            let can_pk = matches!(draft.type_choice, FieldTypeChoice::Scalar)
                && draft.scalar.is_pk_capable();
            if can_pk {
                if ui.checkbox(&mut draft.primary_key, "主键").changed() {
                    if !draft.primary_key {
                        draft.auto_increment = false;
                    }
                    changed = true;
                }
            }
            let can_auto = draft.primary_key
                && can_pk
                && matches!(draft.type_choice, FieldTypeChoice::Scalar)
                && draft.scalar.is_integer();
            if can_auto {
                ui.checkbox(&mut draft.auto_increment, "整数自增")
                    .on_hover_text("仅整数主键可用；删除后不复用旧 ID（SQLite AUTOINCREMENT）");
            } else {
                draft.auto_increment = false;
            }
        }
        ui.label(
            RichText::new("说明")
                .color(palette.text_secondary)
                .size(12.5),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut draft.desc)
                    .desired_width((ui.available_width() - 4.0).max(140.0))
                    .hint_text("给策划看的字段含义 / 单位 / 默认值说明"),
            )
            .changed()
        {
            changed = true;
        }
    });

    if let Some(err) = &draft.error {
        ui.colored_label(palette.danger, RichText::new(err).size(12.0));
    }

    draft.normalize(catalog);
    changed
}

/// 把 `EditableField` 的类型描述为一行人类可读文本（用于字段清单 / 对象树预览）。
pub fn describe_editable_type(ft: &EditableFieldType) -> String {
    match ft {
        EditableFieldType::Scalar(st) => st.display_name().to_string(),
        EditableFieldType::Enum(name) => format!("enum {name}"),
        EditableFieldType::Ref {
            scalar_type,
            target_table,
            target_field,
            filter,
        } => {
            let mut s = format!(
                "{} → {}.{}",
                scalar_type.display_name(),
                target_table,
                target_field
            );
            if !filter.trim().is_empty() {
                s.push_str(&format!("  WHERE {}", filter.trim()));
            }
            s
        }
        EditableFieldType::Object(name) => format!("object {name}"),
        EditableFieldType::ListScalar(st) => format!("list<{}>", st.display_name()),
        EditableFieldType::ListEnum(name) => format!("list<enum {name}>"),
        EditableFieldType::ListRef {
            scalar_type,
            target_table,
            target_field,
            filter,
        } => {
            let mut s = format!(
                "list<{} → {}.{}>",
                scalar_type.display_name(),
                target_table,
                target_field
            );
            if !filter.trim().is_empty() {
                s.push_str(&format!("  WHERE {}", filter.trim()));
            }
            s
        }
        EditableFieldType::ListObject(name) => format!("list<object {name}>"),
    }
}

/// 把已解析的 `FieldSchema` 类型描述为一行人类可读文本（用于对象树 / 表头详情）。
pub fn describe_schema_type(kind: &FieldKind) -> String {
    match kind {
        FieldKind::Scalar(st) => st.display_name().to_string(),
        FieldKind::Enum(en) => format!("enum {}", en.proto_type_name),
        FieldKind::Ref(r) => {
            let mut s = format!(
                "{} → {}.{}",
                r.scalar_type.display_name(),
                r.target_table,
                r.target_field
            );
            if let Some(raw) = &r.raw_filter {
                if !raw.trim().is_empty() {
                    s.push_str(&format!("  WHERE {}", raw.trim()));
                }
            }
            s
        }
        FieldKind::Object(obj) => format!("object {}", obj.name),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Scalar(st) => format!("list<{}>", st.display_name()),
            ListItemKind::Enum(en) => format!("list<enum {}>", en.proto_type_name),
            ListItemKind::Ref(r) => {
                let mut s = format!(
                    "list<{} → {}.{}>",
                    r.scalar_type.display_name(),
                    r.target_table,
                    r.target_field
                );
                if let Some(raw) = &r.raw_filter {
                    if !raw.trim().is_empty() {
                        s.push_str(&format!("  WHERE {}", raw.trim()));
                    }
                }
                s
            }
            ListItemKind::Object(obj) => format!("list<object {}>", obj.name),
        },
    }
}

/// 供其他 UI 模块读取字段的 RefSchema（只读），方便构造 FilterDraft。
pub fn ref_filter_raw(field: &FieldSchema) -> Option<String> {
    match &field.kind {
        FieldKind::Ref(r) => r.raw_filter.clone(),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Ref(r) => r.raw_filter.clone(),
            _ => None,
        },
        _ => None,
    }
}

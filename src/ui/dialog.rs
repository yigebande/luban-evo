//! 表头字段表单、引用条件构造器与所有配置弹窗（GPUI 视图 / 浮层）。

use gpui_kit::assets::IconName;
use gpui_kit::base::Popup;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::proto_writer::{
    EditableField, EditableFieldType, EditableTable, render_new_table_preview,
};
use crate::schema::{ExportTarget, FieldKind, FilterOp, ScalarType, SchemaCatalog, TableSchema};

use super::app::{LubanEvoApp, MainView, Palette, WorkspaceDbMigration, export_colors};
use super::components::{
    BackdropTarget, Button, CODE_FONT, icon, modal_backdrop, modal_card, overlay_header,
    popover_shadow,
};
use super::field_form::{
    FieldDraft, FieldTypeChoice, describe_editable_type, describe_schema_type, ranked_type_matches,
};
use super::filter_builder::{FilterClauseDraft, FilterDraft, default_value_for_field};
use super::table_view::row_pk_json;

const FIELD_FORM_LABEL_WIDTH: f32 = 44.;
const FIELD_FORM_CONTROL_WIDTH: f32 = 190.;
const FIELD_FORM_LEFT_WIDTH: f32 = 440.;
const FIELD_FORM_EMBEDDED_HEIGHT: f32 = 280.;
const FIELD_DIALOG_WIDTH: f32 = 1000.;
const FIELD_DIALOG_HEIGHT: f32 = 640.;
const FIELD_REF_RESULTS_HEIGHT: f32 = 184.;
const FIELD_REF_EMBEDDED_RESULTS_HEIGHT: f32 = 80.;

pub enum Dialog {
    NewTable(NewTableState),
    FolderName(FolderNameState),
    DeleteFolder(DeleteFolderState),
    RenameTable(RenameTableState),
    DeleteTable(DeleteTableState),
    NewRow(NewRowState),
    AddField(AddFieldState),
    EditField(EditFieldState),
    DeleteField(DeleteFieldState),
    AddObjectField(AddObjectFieldState),
    EditObjectField(EditObjectFieldState),
    DeleteObjectField(DeleteObjectFieldState),
    DeleteStudioType(DeleteStudioTypeState),
    NewEnum(EnumFormState),
    NewObject(NewObjectState),
    Help,
}

pub struct NewTableState {
    pub name: Entity<InputState>,
    pub row_name: Entity<InputState>,
    pub list_field: Entity<InputState>,
    pub folder: Entity<InputState>,
    pub desc: Entity<InputState>,
    pub fields: Vec<EditableField>,
    pub form: Option<Entity<FieldForm>>,
    pub error: Option<String>,
    preview_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

pub struct FolderNameState {
    /// 新建目录时的父目录（空串表示根目录）。
    pub parent: String,
    /// `Some` 表示重命名已有目录；`None` 表示新建目录。
    pub old_path: Option<String>,
    pub name: Entity<InputState>,
    pub error: Option<String>,
}

pub struct DeleteFolderState {
    pub path: String,
    pub table_count: usize,
    pub error: Option<String>,
}

pub struct RenameTableState {
    pub old_name: String,
    pub name: Entity<InputState>,
    pub error: Option<String>,
}

pub struct DeleteTableState {
    pub table_name: String,
    pub row_count: usize,
    pub referencing_tables: Vec<String>,
    pub error: Option<String>,
}

pub struct NewRowState {
    pub table_name: String,
    pub pk_input: Entity<InputState>,
    pub error: Option<String>,
}

pub struct AddFieldState {
    pub table_name: String,
    pub form: Entity<FieldForm>,
    pub draft_mode: bool,
    pub error: Option<String>,
}

pub struct EditFieldState {
    pub table_name: String,
    pub field_name: String,
    pub form: Entity<FieldForm>,
    pub draft_mode: bool,
    pub error: Option<String>,
}

pub struct DeleteFieldState {
    pub table_name: String,
    pub field_name: String,
    pub type_label: String,
    pub row_count: usize,
    pub draft_mode: bool,
    pub error: Option<String>,
}

pub struct AddObjectFieldState {
    pub object_name: String,
    pub form: Entity<FieldForm>,
    pub error: Option<String>,
}

pub struct EditObjectFieldState {
    pub object_path: String,
    pub field_name: String,
    pub form: Entity<FieldForm>,
    pub error: Option<String>,
}

pub struct DeleteObjectFieldState {
    pub object_path: String,
    pub field_name: String,
    pub type_label: String,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudioTypeKind {
    Enum,
    Object,
}

pub struct DeleteStudioTypeState {
    pub kind: StudioTypeKind,
    /// 枚举使用 catalog 的 proto 类型路径，值对象使用顶层消息名。
    pub proto_name: String,
    /// 界面短名，仅用于确认文案。
    pub display_name: String,
    pub error: Option<String>,
}

pub struct NewObjectState {
    /// `Some(owner_path)` 表示在某个表行 / 对象内创建嵌套对象；None 为顶层共享值对象。
    pub owner_message: Option<String>,
    pub name: Entity<InputState>,
    pub fields: Vec<EditableField>,
    pub form: Option<Entity<FieldForm>>,
    pub error: Option<String>,
}

pub struct EnumFormState {
    pub original: Option<String>,
    pub owner_message: Option<String>,
    pub name: Entity<InputState>,
    pub variants: Vec<(Entity<InputState>, Entity<InputState>)>,
    pub error: Option<String>,
}

fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Button {
    let b = Button::new(id).small().compact().label(label);
    if selected { b.primary() } else { b.ghost() }
}

fn field_label(text: &str, p: &Palette) -> Div {
    div()
        .text_color(p.text2)
        .text_size(px(11.5))
        .flex_none()
        .child(text.to_string())
}

/// 字段表单的固定标签列：标签文字左对齐，同行控件从同一位置开始。
fn form_label(text: &str, p: &Palette) -> Div {
    field_label(text, p).w(px(FIELD_FORM_LABEL_WIDTH))
}

fn apply_auto_increment_start(field: &mut EditableField, raw: &str) -> Result<(), String> {
    if field.auto_increment {
        let start: i64 = raw.parse().map_err(|_| "自增起点必须是整数".to_string())?;
        if start < 1 {
            return Err("自增起点必须大于 0".to_string());
        }
        field.auto_increment_start = if start == 1 { None } else { Some(start) };
    } else {
        field.auto_increment_start = None;
    }
    Ok(())
}

fn focus_form_name(form: &Entity<FieldForm>, window: &mut Window, cx: &mut Context<LubanEvoApp>) {
    form.update(cx, |form, cx| {
        form.name_input
            .update(cx, |input, cx| input.focus(window, cx));
    });
}

// =========================================================================
// FieldForm：可复用的表头字段表单实体
// =========================================================================

pub struct FieldForm {
    pub number: u32,
    pub allow_pk: bool,
    pub allow_list: bool,
    /// 作为独立字段弹窗主体时填满固定画布；嵌入新建表 / 值对象时只占自身固定高度。
    pub standalone: bool,
    pub original: Option<EditableField>,
    pub source_table: Option<String>,
    pub catalog: SchemaCatalog,
    pub palette: Palette,
    pub draft: FieldDraft,
    pub name_input: Entity<InputState>,
    pub desc_input: Entity<InputState>,
    pub auto_start_input: Entity<InputState>,
    pub clause_editor: Option<ClauseEditor>,
    pub error: Option<String>,
    /// 类型分类下拉面板是否展开。
    pub type_menu_open: bool,
    /// 枚举 / 自定义对象 / 引用各自的类型搜索框（输入后才显示匹配结果）。
    pub enum_search_input: Entity<InputState>,
    pub object_search_input: Entity<InputState>,
    pub ref_search_input: Entity<InputState>,
    /// 类型搜索结果列表的滚动句柄；三个分类共用，输入变化时回到顶部。
    pub type_results_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

/// 创建字段表单里的类型搜索框：输入变化时重绘候选列表并回到结果顶部。
fn field_type_search_input(
    window: &mut Window,
    cx: &mut Context<FieldForm>,
    placeholder: &'static str,
    scroll: ScrollHandle,
) -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    let sub = cx.subscribe(&input, move |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    });
    (input, sub)
}

pub struct ClauseEditor {
    pub column: String,
    pub op: FilterOp,
    pub single_value: String,
    pub multi_values: Vec<String>,
    pub value_input: Entity<InputState>,
    pub error: Option<String>,
}

impl ClauseEditor {
    fn new(window: &mut Window, cx: &mut Context<FieldForm>, target: &TableSchema) -> Option<Self> {
        let field = target
            .fields
            .iter()
            .find(|f| matches!(f.kind, FieldKind::Enum(_)))
            .or_else(|| {
                target
                    .fields
                    .iter()
                    .find(|f| !FilterOp::allowed_for_kind(&f.kind).is_empty())
            })?;
        let column = field.name.clone();
        let op = FilterOp::allowed_for_kind(&field.kind)[0];
        let single_value = default_value_for_field(field);
        let input_seed = single_value.clone();
        let value_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(input_seed)
                .placeholder("值")
        });
        Some(Self {
            column,
            op,
            single_value,
            multi_values: Vec::new(),
            value_input,
            error: None,
        })
    }
}

impl FieldForm {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        number: u32,
        allow_pk: bool,
        allow_list: bool,
        catalog: SchemaCatalog,
        palette: Palette,
        source_table: Option<String>,
    ) -> Self {
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("字段名")
                .default_value("")
        });
        let desc_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("说明")
                .default_value("")
        });
        let auto_start_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1")
                .default_value("1")
        });
        let type_results_scroll = ScrollHandle::new();
        let (enum_search_input, enum_sub) = field_type_search_input(
            window,
            cx,
            "搜索枚举（精确或模糊匹配）",
            type_results_scroll.clone(),
        );
        let (object_search_input, object_sub) = field_type_search_input(
            window,
            cx,
            "输入对象名进行搜索",
            type_results_scroll.clone(),
        );
        let (ref_search_input, ref_sub) = field_type_search_input(
            window,
            cx,
            "搜索要引用的配置表",
            type_results_scroll.clone(),
        );
        let mut draft = FieldDraft::new(number);
        draft.normalize_excluding(&catalog, source_table.as_deref());
        Self {
            number,
            allow_pk,
            allow_list,
            standalone: false,
            original: None,
            source_table,
            catalog,
            palette,
            draft,
            name_input,
            desc_input,
            auto_start_input,
            clause_editor: None,
            error: None,
            type_menu_open: false,
            enum_search_input,
            object_search_input,
            ref_search_input,
            type_results_scroll,
            _subs: vec![enum_sub, object_sub, ref_sub],
        }
    }

    /// 为已有表头构造编辑表单：名称 / 说明预填，字段编号、主键与自增身份由原字段保留。
    /// 主键字段的类型控件会锁定，避免改变全库外键与子表 `_parent_id` 的存储类型。
    pub fn from_existing(
        window: &mut Window,
        cx: &mut Context<Self>,
        field: EditableField,
        catalog: SchemaCatalog,
        palette: Palette,
        source_table: Option<String>,
    ) -> Self {
        let draft = FieldDraft::from_editable(&field, &catalog);
        let name_value = field.name.clone();
        let desc_value = field.desc.clone();
        let start_value = field.auto_increment_start.unwrap_or(1).to_string();
        let number = field.number;
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("字段名")
                .default_value(name_value)
        });
        let desc_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("说明")
                .default_value(desc_value)
        });
        let auto_start_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1")
                .default_value(start_value)
        });
        let type_results_scroll = ScrollHandle::new();
        let (enum_search_input, enum_sub) = field_type_search_input(
            window,
            cx,
            "搜索枚举（精确或模糊匹配）",
            type_results_scroll.clone(),
        );
        let (object_search_input, object_sub) = field_type_search_input(
            window,
            cx,
            "输入对象名进行搜索",
            type_results_scroll.clone(),
        );
        let (ref_search_input, ref_sub) = field_type_search_input(
            window,
            cx,
            "搜索要引用的配置表",
            type_results_scroll.clone(),
        );
        Self {
            number,
            allow_pk: false,
            allow_list: true,
            standalone: false,
            original: Some(field),
            source_table,
            catalog,
            palette,
            draft,
            name_input,
            desc_input,
            auto_start_input,
            clause_editor: None,
            error: None,
            type_menu_open: false,
            enum_search_input,
            object_search_input,
            ref_search_input,
            type_results_scroll,
            _subs: vec![enum_sub, object_sub, ref_sub],
        }
    }

    pub fn to_editable(&self, catalog: &SchemaCatalog, cx: &App) -> Result<EditableField, String> {
        let mut d = self.draft.clone();
        d.name = self.name_input.read(cx).value().to_string();
        d.desc = self.desc_input.read(cx).value().to_string();
        let auto_start_raw = self.auto_start_input.read(cx).value().trim().to_string();
        if let Some(original) = &self.original {
            if original.primary_key {
                let same_scalar = match &original.field_type {
                    EditableFieldType::Scalar(scalar) => {
                        d.type_choice == FieldTypeChoice::Scalar && d.scalar == *scalar
                    }
                    _ => false,
                };
                if !same_scalar {
                    return Err("主键字段类型不可修改（涉及全库外键与子表关联）".into());
                }
                let mut field = d.to_editable_for_scope(true, self.allow_list, catalog)?;
                field.number = original.number;
                field.primary_key = original.primary_key;
                field.auto_increment = original.auto_increment;
                apply_auto_increment_start(&mut field, &auto_start_raw)?;
                return Ok(field);
            }
            let mut field = d.to_editable_for_scope(false, self.allow_list, catalog)?;
            field.number = original.number;
            apply_auto_increment_start(&mut field, &auto_start_raw)?;
            return Ok(field);
        }
        let mut field = d.to_editable_for_scope(self.allow_pk, self.allow_list, catalog)?;
        apply_auto_increment_start(&mut field, &auto_start_raw)?;
        Ok(field)
    }

    /// 当前草稿是否改变了字段的存储类型（不包括说明、导出端、索引或引用过滤条件）。
    pub fn changes_storage_type(&self) -> bool {
        let Some(original) = &self.original else {
            return false;
        };
        let draft = &self.draft;
        match &original.field_type {
            EditableFieldType::Scalar(scalar) => {
                !(draft.type_choice == FieldTypeChoice::Scalar && draft.scalar == *scalar)
            }
            EditableFieldType::Enum(name) => {
                !(draft.type_choice == FieldTypeChoice::Enum && draft.enum_type == *name)
            }
            EditableFieldType::Ref {
                scalar_type,
                target_table,
                target_field,
                ..
            } => {
                !(draft.type_choice == FieldTypeChoice::Ref
                    && draft.ref_scalar == *scalar_type
                    && draft.ref_table == *target_table
                    && draft.ref_field == *target_field)
            }
            EditableFieldType::Object(name) => {
                !(draft.type_choice == FieldTypeChoice::Object && draft.object_name == *name)
            }
            EditableFieldType::ListScalar(scalar) => {
                !(draft.type_choice == FieldTypeChoice::ListScalar && draft.scalar == *scalar)
            }
            EditableFieldType::ListEnum(name) => {
                !(draft.type_choice == FieldTypeChoice::ListEnum && draft.enum_type == *name)
            }
            EditableFieldType::ListRef {
                scalar_type,
                target_table,
                target_field,
                ..
            } => {
                !(draft.type_choice == FieldTypeChoice::ListRef
                    && draft.ref_scalar == *scalar_type
                    && draft.ref_table == *target_table
                    && draft.ref_field == *target_field)
            }
            EditableFieldType::ListObject(name) => {
                !(draft.type_choice == FieldTypeChoice::ListObject && draft.object_name == *name)
            }
        }
    }

    fn target_table(&self) -> Option<TableSchema> {
        self.catalog.find_table(&self.draft.ref_table).cloned()
    }

    fn set_type(&mut self, choice: FieldTypeChoice) {
        self.draft.type_choice = choice;
        self.draft
            .normalize_excluding(&self.catalog, self.source_table.as_deref());
        self.error = None;
    }

    /// 选中四个分类之一：保留当前的「是否为列表」选择。
    fn set_base_type(&mut self, base: FieldTypeChoice) {
        let is_list = self.allow_list && self.draft.type_choice.is_list();
        self.set_type(base.with_list(is_list));
        self.type_results_scroll.set_offset(point(px(0.), px(0.)));
        self.type_menu_open = false;
    }

    /// 「是否为列表」单选：只切换列表包装，不丢失已选的基本类型 / 枚举 / 对象 / 引用。
    fn set_list_choice(&mut self, is_list: bool) {
        let choice = self
            .draft
            .type_choice
            .base()
            .with_list(is_list && self.allow_list);
        self.set_type(choice);
    }

    fn set_ref_target(&mut self, name: &str) {
        if self.draft.ref_table == name {
            return;
        }
        self.draft.ref_table = name.to_string();
        self.draft.filter = FilterDraft::default();
        self.draft.original_filter = None;
        self.draft
            .normalize_excluding(&self.catalog, self.source_table.as_deref());
        self.clause_editor = None;
        self.error = None;
    }

    fn clause_set_column(&mut self, column: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target_table() else {
            return;
        };
        let Some(field) = target.find_field(column) else {
            return;
        };
        let allowed = FilterOp::allowed_for_kind(&field.kind);
        let op = allowed.first().copied().unwrap_or(FilterOp::Eq);
        let value = default_value_for_field(field);
        if let Some(ed) = self.clause_editor.as_mut() {
            ed.column = column.to_string();
            ed.op = op;
            ed.single_value = value.clone();
            ed.multi_values.clear();
            ed.error = None;
            ed.value_input
                .update(cx, |state, cx| state.set_value(value.clone(), window, cx));
        }
    }

    fn clause_set_op(&mut self, op: FilterOp) {
        if let Some(ed) = self.clause_editor.as_mut() {
            ed.op = op;
            ed.error = None;
        }
    }

    fn toggle_multi(&mut self, value: &str) {
        if let Some(ed) = self.clause_editor.as_mut() {
            if let Some(i) = ed.multi_values.iter().position(|v| v == value) {
                ed.multi_values.remove(i);
            } else {
                ed.multi_values.push(value.to_string());
            }
        }
    }

    fn confirm_clause(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.clause_editor.as_ref() else {
            return;
        };
        let Some(target) = self.catalog.find_table(&self.draft.ref_table).cloned() else {
            return;
        };
        let Some(field) = target.find_field(&ed.column).cloned() else {
            return;
        };
        let op = ed.op;
        let raw_value = ed.value_input.read(cx).value().to_string();
        let is_bool = matches!(field.kind, FieldKind::Scalar(ScalarType::Bool));
        let is_enum = matches!(field.kind, FieldKind::Enum(_));
        let is_string = matches!(field.kind, FieldKind::Scalar(ScalarType::String));

        let clause = if op.is_set_op() {
            let values: Vec<String> = if is_enum || is_bool {
                ed.multi_values.clone()
            } else {
                raw_value
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            if values.is_empty() {
                if let Some(ed) = self.clause_editor.as_mut() {
                    ed.error = Some("请至少选择一个值（IN / NOT IN 需要集合值）".to_string());
                }
                return;
            }
            FilterClauseDraft {
                column: ed.column.clone(),
                op,
                single_value: String::new(),
                multi_values: values,
            }
        } else {
            let single = if is_enum || is_bool {
                ed.single_value.clone()
            } else if is_string {
                raw_value.clone()
            } else {
                raw_value.trim().to_string()
            };
            if single.trim().is_empty() && !is_string {
                if let Some(ed) = self.clause_editor.as_mut() {
                    ed.error = Some("比较值不能为空".to_string());
                }
                return;
            }
            FilterClauseDraft {
                column: ed.column.clone(),
                op,
                single_value: single,
                multi_values: Vec::new(),
            }
        };
        self.draft.filter.clauses.push(clause);
        self.clause_editor = None;
        self.error = None;
    }

    fn render_clause_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(target) = self.target_table() else {
            return div().into_any_element();
        };
        let Some(ed_snapshot) = self.clause_editor.as_ref() else {
            return div().into_any_element();
        };
        let column = ed_snapshot.column.clone();
        let op = ed_snapshot.op;
        let single_value = ed_snapshot.single_value.clone();
        let multi_values = ed_snapshot.multi_values.clone();
        let value_input = ed_snapshot.value_input.clone();
        let error = ed_snapshot.error.clone();

        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(6.))
            .bg(p.panel)
            .border_1()
            .border_color(p.accent)
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.accent_text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("添加条件 · {}", target.name)),
            );

        // 目标字段
        let mut field_chips = div().flex().flex_wrap().gap_1().items_center();
        for f in &target.fields {
            if FilterOp::allowed_for_kind(&f.kind).is_empty() {
                continue;
            }
            let fname = f.name.clone();
            let label = match &f.kind {
                FieldKind::Enum(en) => format!("{} · {}", f.name, en.name),
                FieldKind::Scalar(st) => format!("{} · {}", f.name, st.display_name()),
                _ => f.name.clone(),
            };
            field_chips = field_chips.child(
                chip(
                    SharedString::from(format!("cl-col-{}", f.name)),
                    label,
                    column == f.name,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.clause_set_column(&fname, window, cx);
                    cx.notify();
                })),
            );
        }
        col = col.child(field_chips);

        // 运算符
        let Some(field) = target.find_field(&column).cloned() else {
            return col.into_any_element();
        };
        let allowed = FilterOp::allowed_for_kind(&field.kind);
        let mut op_chips = div().flex().flex_wrap().gap_1().items_center();
        for &allowed_op in allowed {
            let label = match allowed_op {
                FilterOp::Eq => "=",
                FilterOp::Ne => "≠",
                FilterOp::Gt => ">",
                FilterOp::Ge => "≥",
                FilterOp::Lt => "<",
                FilterOp::Le => "≤",
                FilterOp::In => "IN",
                FilterOp::NotIn => "NOT IN",
            };
            op_chips = op_chips.child(
                chip(
                    SharedString::from(format!("cl-op-{}", allowed_op.symbol())),
                    label,
                    op == allowed_op,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.clause_set_op(allowed_op);
                    cx.notify();
                })),
            );
        }
        col = col.child(op_chips);

        // 值
        match &field.kind {
            FieldKind::Enum(en) => {
                let mut chips = div().flex().flex_wrap().gap_1().items_center();
                for (vname, num) in &en.variants {
                    let selected = if op.is_set_op() {
                        multi_values.iter().any(|v| v == vname)
                    } else {
                        single_value == *vname
                    };
                    let v = vname.clone();
                    chips = chips.child(
                        chip(
                            SharedString::from(format!("cl-enum-{}-{}", column, vname)),
                            format!("{} ({})", vname, num),
                            selected,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(ed) = this.clause_editor.as_mut() {
                                if ed.op.is_set_op() {
                                    // 多选切换
                                }
                                ed.single_value = v.clone();
                            }
                            if this
                                .clause_editor
                                .as_ref()
                                .is_some_and(|e| e.op.is_set_op())
                            {
                                this.toggle_multi(&v);
                            }
                            cx.notify();
                        })),
                    );
                }
                col = col.child(chips);
            }
            FieldKind::Scalar(ScalarType::Bool) => {
                let mut chips = div().flex().gap_1();
                for b in ["true", "false"] {
                    let selected = if op.is_set_op() {
                        multi_values.iter().any(|v| v == b)
                    } else {
                        single_value == b
                    };
                    let v = b.to_string();
                    chips = chips.child(
                        chip(SharedString::from(format!("cl-bool-{b}")), b, selected).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if this
                                    .clause_editor
                                    .as_ref()
                                    .is_some_and(|e| e.op.is_set_op())
                                {
                                    this.toggle_multi(&v);
                                } else if let Some(ed) = this.clause_editor.as_mut() {
                                    ed.single_value = v.clone();
                                }
                                cx.notify();
                            }),
                        ),
                    );
                }
                col = col.child(chips);
            }
            _ => {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Input::new(&value_input).small().w(px(270.))),
                );
            }
        }

        if let Some(err) = error {
            col = col.child(div().text_color(p.danger).text_size(px(11.)).child(err));
        }
        col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("clause-add-confirm")
                        .primary()
                        .small()
                        .label("添加条件")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_clause(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("clause-add-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clause_editor = None;
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
    }
}

/// 固定高度的类型搜索结果视口：内容溢出时右侧常驻滚动条，内容较少时不绘制轨道。
fn type_results_viewport(id: &'static str, scroll: &ScrollHandle, rows: impl IntoElement) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            div()
                .id(id)
                .w_full()
                .h_full()
                .overflow_y_scroll()
                .track_scroll(scroll)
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
                    Scrollbar::new(scroll)
                        .id(SharedString::from(format!("{id}-scrollbar")))
                        .axis(ScrollbarAxis::Vertical)
                        .mode(ScrollbarMode::Always)
                        .viewport_from_layout(),
                ),
        )
}

/// 类型搜索结果行：左对齐的类型名 + 右侧弱化元信息（项数 / 字段数 / 行数）。
fn type_search_row(
    id: String,
    name: String,
    meta: String,
    selected: bool,
    p: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .w_full()
        .pl_2()
        .pr(px(14.))
        .py(px(5.))
        .rounded(px(4.))
        .cursor_pointer()
        .when(selected, |el| el.bg(p.selected))
        .hover(move |style| style.bg(if selected { p.selected } else { p.hover }))
        .on_click(on_click)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .font_family(CODE_FONT)
                .text_size(px(11.5))
                .text_color(if selected { p.accent_text } else { p.text })
                .child(name),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(10.))
                .text_color(p.muted)
                .child(meta),
        )
        .into_any_element()
}

impl Render for FieldForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let draft = self.draft.clone();
        let type_locked = self
            .original
            .as_ref()
            .is_some_and(|field| field.primary_key);
        let base = draft.type_choice.base();
        let is_list = draft.type_choice.is_list();
        let checked_color: Hsla = rgb(0xffffff).into();

        let name_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .child(form_label("字段名", &p))
            .child(
                Input::new(&self.name_input)
                    .small()
                    .w(px(FIELD_FORM_CONTROL_WIDTH)),
            )
            .child(
                div()
                    .ml_4()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(field_label("导出端", &p))
                    .children(ExportTarget::ALL.map(|target| {
                        chip(
                            SharedString::from(format!("ff-export-{}", target.as_str())),
                            target.as_str(),
                            draft.export == target,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.draft.export = target;
                            cx.notify();
                        }))
                    })),
            );
        let mut left_column = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(FIELD_FORM_LEFT_WIDTH))
            .flex_none()
            .h_full()
            .child(name_row);

        // 类型分类下拉：只列四个分类；具体内容由选中分类在下方展开。
        let mut selector = div()
            .id("ff-type-select")
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .w(px(FIELD_FORM_CONTROL_WIDTH))
            .h(px(28.))
            .px_2()
            .rounded(px(6.))
            .bg(p.panel)
            .border_1()
            .border_color(if self.type_menu_open && !type_locked {
                p.accent
            } else {
                p.border_strong
            })
            .text_size(px(12.))
            .text_color(p.text)
            .child(div().text_align(TextAlign::Left).child(base.label()))
            .child(icon(IconName::ChevronsUpDown, 13., p.muted));
        if type_locked {
            selector = selector.opacity(0.6);
        } else {
            selector = selector
                .cursor_pointer()
                .hover(move |style| style.bg(p.hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.type_menu_open = !this.type_menu_open;
                    cx.notify();
                }));
        }

        // 菜单放在 Popup 的延迟浮层里，不参与表单布局；展开时覆盖下方内容而不会撑高弹窗。
        let menu = if self.type_menu_open && !type_locked {
            let mut menu = div()
                .id("ff-type-menu")
                .flex()
                .flex_col()
                .gap(px(1.))
                .w(px(FIELD_FORM_CONTROL_WIDTH))
                .p_1()
                .rounded(px(6.))
                .bg(p.panel)
                .border_1()
                .border_color(p.border_strong)
                .shadow(popover_shadow(&p));
            for choice in FieldTypeChoice::BASE_CHOICES {
                let selected = choice == base;
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!(
                            "ff-type-option-{}",
                            choice.label()
                        )))
                        .flex()
                        .flex_row()
                        .items_center()
                        .w_full()
                        .px_2()
                        .py(px(5.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(if selected { p.accent_text } else { p.text })
                        .when(selected, |el| el.bg(p.accent_soft))
                        .hover(move |style| {
                            style.bg(if selected { p.accent_soft } else { p.hover })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_base_type(choice);
                            cx.notify();
                        }))
                        .child(choice.label()),
                );
            }
            Some(menu)
        } else {
            None
        };
        // Popup 以触发控件自身作为测量对象，菜单和类型选择框同宽、同左缘并贴在其正下方。
        let mut type_field = Popup::new("ff-type-field", selector)
            .anchor(Anchor::TopLeft)
            .offset(px(6.))
            .w(px(FIELD_FORM_CONTROL_WIDTH));
        if let Some(menu) = menu {
            type_field = type_field.content(menu);
        }
        let mut type_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .child(form_label("类型", &p))
            .child(type_field);
        if self.allow_list && !type_locked {
            type_row = type_row.child(
                div()
                    .id("ff-is-list")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = !this.draft.type_choice.is_list();
                        this.set_list_choice(next);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if is_list { p.accent } else { p.border_strong })
                            .bg(if is_list { p.accent } else { p.panel })
                            .when(is_list, |el| {
                                el.child(icon(IconName::Check, 11., checked_color))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text2)
                            .child("是否为列表"),
                    ),
            );
        }
        left_column = left_column.child(type_row);

        let mut type_panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_1()
            .h_full()
            .min_w_0()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.header)
            .p_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(11.5))
                    .text_color(p.text2)
                    .child(base.label()),
            );

        // 类型相关的搜索与结果统一放在右栏，切换分类时右栏尺寸保持不变。
        match base {
            FieldTypeChoice::Scalar => {
                let mut chips = div().flex().flex_wrap().gap_1().items_center();
                for st in ScalarType::ALL {
                    let selected = draft.scalar == st;
                    let st_copy = st;
                    let mut b = chip(
                        SharedString::from(format!("ff-scalar-{}", st.display_name())),
                        st.display_name(),
                        selected,
                    );
                    b = if type_locked {
                        b.disabled(true)
                    } else {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.draft.scalar = st_copy;
                            this.draft
                                .normalize_excluding(&this.catalog, this.source_table.as_deref());
                            cx.notify();
                        }))
                    };
                    chips = chips.child(b);
                }
                type_panel =
                    type_panel.child(div().flex().flex_row().items_center().gap_2().child(chips));
            }
            FieldTypeChoice::Enum => {
                let query = self.enum_search_input.read(cx).value().to_string();
                let current = draft.enum_type.clone();
                let matches = if query.trim().is_empty() {
                    Vec::new()
                } else {
                    let names: Vec<&str> = self
                        .catalog
                        .enums
                        .iter()
                        .map(|enumeration| enumeration.proto_type_name.as_str())
                        .collect();
                    ranked_type_matches(&names, &query)
                };
                let mut column = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        Input::new(&self.enum_search_input)
                            .small()
                            .w_full()
                            .cleanable(true),
                    );
                if self.catalog.enums.is_empty() {
                    column = column.child(
                        div()
                            .text_color(p.warn)
                            .text_size(px(11.5))
                            .child("尚无枚举 · 可在表结构页的「嵌套定义」中新建"),
                    );
                } else {
                    column = column.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child("当前")
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .text_size(px(11.5))
                                    .text_color(if current.is_empty() {
                                        p.muted
                                    } else {
                                        p.accent_text
                                    })
                                    .child(if current.is_empty() {
                                        "未选择".to_string()
                                    } else {
                                        current.clone()
                                    }),
                            )
                            .when(!query.trim().is_empty(), |el| {
                                el.child(
                                    div()
                                        .ml_auto()
                                        .text_size(px(10.5))
                                        .text_color(p.muted)
                                        .child(format!("匹配 {} 个", matches.len())),
                                )
                            }),
                    );
                    if !query.trim().is_empty() {
                        if matches.is_empty() {
                            column = column.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.muted)
                                    .py_1()
                                    .child("没有匹配的枚举"),
                            );
                        } else {
                            let mut rows = div().flex().flex_col().gap(px(1.)).w_full();
                            for name in &matches {
                                let name = (*name).to_string();
                                let count = self
                                    .catalog
                                    .enums
                                    .iter()
                                    .find(|enumeration| enumeration.proto_type_name == name)
                                    .map(|enumeration| enumeration.variants.len())
                                    .unwrap_or(0);
                                let selected = draft.enum_type == name;
                                let pick = name.clone();
                                rows = rows.child(type_search_row(
                                    format!("ff-enum-{name}"),
                                    name,
                                    format!("{count} 项"),
                                    selected,
                                    p,
                                    cx.listener(move |this, _, window, cx| {
                                        this.draft.enum_type = pick.clone();
                                        this.error = None;
                                        this.enum_search_input.update(cx, |state, cx| {
                                            state.set_value("", window, cx)
                                        });
                                        cx.notify();
                                    }),
                                ));
                            }
                            column = column.child(type_results_viewport(
                                "ff-enum-results",
                                &self.type_results_scroll,
                                rows,
                            ));
                        }
                    }
                }
                type_panel = type_panel.child(column);
            }
            FieldTypeChoice::Object => {
                let query = self.object_search_input.read(cx).value().to_string();
                let objects = self.catalog.all_object_types();
                let names_owned: Vec<String> = objects
                    .iter()
                    .map(|object| {
                        self.catalog
                            .relative_type_name(&object.full_name)
                            .to_string()
                    })
                    .collect();
                let names: Vec<&str> = names_owned.iter().map(|name| name.as_str()).collect();
                let matches = if query.trim().is_empty() {
                    Vec::new()
                } else {
                    ranked_type_matches(&names, &query)
                };
                let mut column = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        Input::new(&self.object_search_input)
                            .small()
                            .w_full()
                            .cleanable(true),
                    );
                if objects.is_empty() {
                    column = column.child(
                        div()
                            .text_color(p.warn)
                            .text_size(px(11.5))
                            .child("尚无自定义对象 · 可在表结构页的「嵌套定义」中新建"),
                    );
                } else {
                    column = column.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child("当前")
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .text_size(px(11.5))
                                    .text_color(if draft.object_name.is_empty() {
                                        p.muted
                                    } else {
                                        p.accent_text
                                    })
                                    .child(if draft.object_name.is_empty() {
                                        "未选择".to_string()
                                    } else {
                                        draft.object_name.clone()
                                    }),
                            )
                            .when(!query.trim().is_empty(), |el| {
                                el.child(
                                    div()
                                        .ml_auto()
                                        .text_size(px(10.5))
                                        .text_color(p.muted)
                                        .child(format!("匹配 {} 个", matches.len())),
                                )
                            }),
                    );
                    if !query.trim().is_empty() {
                        if matches.is_empty() {
                            column = column.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.muted)
                                    .py_1()
                                    .child("没有匹配的自定义对象"),
                            );
                        } else {
                            let mut rows = div().flex().flex_col().gap(px(1.)).w_full();
                            for name in &matches {
                                let name = (*name).to_string();
                                let field_count = objects
                                    .iter()
                                    .find(|object| {
                                        self.catalog.relative_type_name(&object.full_name) == name
                                    })
                                    .map(|object| object.fields.len())
                                    .unwrap_or(0);
                                let selected = draft.object_name == name;
                                let pick = name.clone();
                                rows = rows.child(type_search_row(
                                    format!("ff-object-{name}"),
                                    name,
                                    format!("{field_count} 字段"),
                                    selected,
                                    p,
                                    cx.listener(move |this, _, window, cx| {
                                        this.draft.object_name = pick.clone();
                                        this.error = None;
                                        this.object_search_input.update(cx, |state, cx| {
                                            state.set_value("", window, cx)
                                        });
                                        cx.notify();
                                    }),
                                ));
                            }
                            column = column.child(type_results_viewport(
                                "ff-object-results",
                                &self.type_results_scroll,
                                rows,
                            ));
                        }
                    }
                }
                type_panel = type_panel.child(column);
            }
            FieldTypeChoice::Ref => {
                let targets: Vec<String> = self
                    .catalog
                    .tables
                    .iter()
                    .filter(|t| Some(t.name.as_str()) != self.source_table.as_deref())
                    .map(|t| t.name.clone())
                    .collect();
                let target_refs: Vec<&str> = targets.iter().map(|name| name.as_str()).collect();
                let query = self.ref_search_input.read(cx).value().to_string();
                let matches = if query.trim().is_empty() {
                    Vec::new()
                } else {
                    ranked_type_matches(&target_refs, &query)
                };
                let target = self.target_table();
                let mut column = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        Input::new(&self.ref_search_input)
                            .small()
                            .w_full()
                            .cleanable(true),
                    );

                let mut status = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(20.))
                    .w_full();
                if let Some(target) = &target {
                    status = status.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(p.text2)
                            .text_size(px(11.5))
                            .child(format!(
                                "→ {}.{}  ({})",
                                target.name,
                                target.primary_key_field,
                                target.primary_key_type.display_name()
                            )),
                    );
                }
                if !query.trim().is_empty() {
                    status = status.child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("匹配 {} 个", matches.len())),
                    );
                }
                column = column.child(status);

                if !query.trim().is_empty() {
                    let results_height = if self.standalone {
                        FIELD_REF_RESULTS_HEIGHT
                    } else {
                        FIELD_REF_EMBEDDED_RESULTS_HEIGHT
                    };
                    let result_area = if matches.is_empty() {
                        div()
                            .w_full()
                            .h_full()
                            .px_1()
                            .py_1()
                            .text_size(px(11.5))
                            .text_color(p.muted)
                            .child("没有匹配的配置表")
                            .into_any_element()
                    } else {
                        let mut rows = div().flex().flex_col().gap(px(1.)).w_full();
                        for name in &matches {
                            let name = (*name).to_string();
                            let field_count = self
                                .catalog
                                .find_table(&name)
                                .map(|table| table.fields.len())
                                .unwrap_or(0);
                            let selected = draft.ref_table == name;
                            let pick = name.clone();
                            rows = rows.child(type_search_row(
                                format!("ff-reftable-{name}"),
                                name,
                                format!("{field_count} 字段"),
                                selected,
                                p,
                                cx.listener(move |this, _, window, cx| {
                                    this.set_ref_target(&pick);
                                    this.ref_search_input
                                        .update(cx, |state, cx| state.set_value("", window, cx));
                                    cx.notify();
                                }),
                            ));
                        }
                        type_results_viewport("ff-ref-results", &self.type_results_scroll, rows)
                            .into_any_element()
                    };
                    column = column.child(
                        div()
                            .id("ff-ref-results-wrap")
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w_full()
                            .h(px(results_height))
                            .child(result_area),
                    );
                }

                if let Some(target) = target {
                    let mut cl = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .child(field_label("引用条件（AND）", &p));
                    let clauses = self.draft.filter.clauses.clone();
                    if !clauses.is_empty() {
                        let mut row = div().flex().flex_wrap().gap_1().items_center();
                        for (idx, c) in clauses.iter().enumerate() {
                            let text = if c.op.is_set_op() {
                                format!(
                                    "{} {} ({})",
                                    c.column,
                                    c.op.symbol(),
                                    c.multi_values.join(", ")
                                )
                            } else {
                                format!("{} {} {}", c.column, c.op.symbol(), c.single_value)
                            };
                            row =
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded(px(4.))
                                        .bg(p.accent_soft)
                                        .text_color(p.accent_text)
                                        .text_size(px(11.))
                                        .child(text)
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ff-clause-rm-{idx}"
                                            )))
                                            .ghost()
                                            .small()
                                            .compact()
                                            .label("×")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if idx < this.draft.filter.clauses.len() {
                                                    this.draft.filter.clauses.remove(idx);
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                );
                        }
                        cl = cl.child(row);
                        let expr = self.draft.filter.to_filter_expr(&target);
                        if !expr.is_empty() {
                            cl = cl.child(
                                div()
                                    .text_color(p.muted)
                                    .text_size(px(10.5))
                                    .font_family(CODE_FONT)
                                    .child(expr),
                            );
                        }
                    }
                    if self.clause_editor.is_some() {
                        let editor = self.render_clause_editor(cx);
                        cl = cl.child(editor);
                    } else {
                        cl = cl.child(
                            Button::new("ff-add-clause")
                                .outline()
                                .small()
                                .label("＋ 添加条件")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let Some(t) =
                                        this.catalog.find_table(&this.draft.ref_table).cloned()
                                    else {
                                        return;
                                    };
                                    this.clause_editor = ClauseEditor::new(window, cx, &t);
                                    cx.notify();
                                })),
                        );
                    }
                    column = column.child(
                        div()
                            .id("ff-clause-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .child(cl),
                    );
                }
                type_panel = type_panel.child(column);
            }
            FieldTypeChoice::ListScalar
            | FieldTypeChoice::ListEnum
            | FieldTypeChoice::ListRef
            | FieldTypeChoice::ListObject => {
                // `base()` 已去掉列表包装，这里不会走到。
            }
        }

        // 索引 / 主键 / 说明
        let mut options = div().flex().flex_row().items_center().flex_wrap().gap_2();
        if self.allow_pk {
            let can_pk = matches!(draft.type_choice, FieldTypeChoice::Scalar)
                && draft.scalar.is_pk_capable();
            if can_pk {
                options = options.child(chip("ff-pk", "主键", draft.primary_key).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.draft.primary_key = !this.draft.primary_key;
                        if !this.draft.primary_key {
                            this.draft.auto_increment = false;
                        }
                        cx.notify();
                    }),
                ));
            }
            if draft.primary_key
                && draft.scalar.is_integer()
                && matches!(draft.type_choice, FieldTypeChoice::Scalar)
            {
                options = options.child(
                    chip("ff-autoinc", "整数自增", draft.auto_increment).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.draft.auto_increment = !this.draft.auto_increment;
                            cx.notify();
                        },
                    )),
                );
            }
        }
        if draft.primary_key
            && draft.auto_increment
            && draft.scalar.is_integer()
            && matches!(draft.type_choice, FieldTypeChoice::Scalar)
        {
            options = options
                .child(field_label("自增起点", &p))
                .child(Input::new(&self.auto_start_input).small().w(px(96.)));
        }
        options = options.child(
            chip("ff-index", "创建索引", draft.index).on_click(cx.listener(|this, _, _, cx| {
                this.draft.index = !this.draft.index;
                cx.notify();
            })),
        );
        options = options.child(field_label("说明", &p)).child(
            div()
                .flex_1()
                .min_w(px(150.))
                .child(Input::new(&self.desc_input).small().w_full()),
        );
        left_column = left_column.child(div().mt_auto().w_full().child(options));

        let main_row = div()
            .flex()
            .flex_row()
            .gap_4()
            .w_full()
            .when(self.standalone, |el| el.flex_1().min_h_0())
            .when(!self.standalone, |el| el.h(px(FIELD_FORM_EMBEDDED_HEIGHT)))
            .child(left_column)
            .child(type_panel);
        let mut root = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .when(self.standalone, |el| el.h_full())
            .child(main_row);

        if self.original.is_some() && self.changes_storage_type() {
            root = root.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .rounded(px(6.))
                    .bg(p.warn_soft)
                    .px_3()
                    .py_2()
                    .text_color(p.warn)
                    .text_size(px(11.))
                    .child(icon(IconName::TriangleAlert, 13., p.warn))
                    .child("字段类型已变更：保存后仅该字段的数据会被重置，其他字段的数据保留。"),
            );
        }
        if let Some(err) = &self.error {
            root = root.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        root
    }
}

// =========================================================================
// 打开弹窗
// =========================================================================

pub(crate) fn open_new_table_dialog(
    app: &mut LubanEvoApp,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    if !app.flush_pending_edits(cx) {
        return;
    }
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("表名"));
    let row_name = cx.new(|cx| InputState::new(window, cx).placeholder("行结构名"));
    let list_field = cx.new(|cx| InputState::new(window, cx).placeholder("列表字段名"));
    let folder = cx.new(|cx| InputState::new(window, cx).placeholder("目录（可选）"));
    let desc = cx.new(|cx| InputState::new(window, cx).placeholder("说明（可选）"));
    name.update(cx, |state, cx| state.focus(window, cx));
    let mut subs = Vec::new();
    for input in [&name, &row_name, &list_field, &folder, &desc] {
        subs.push(
            cx.subscribe(input, |this, _state, _event: &InputEvent, cx| {
                if let Some(Dialog::NewTable(d)) = this.dialog.as_mut() {
                    d.error = None;
                }
                cx.notify();
            }),
        );
    }
    app.dialog = Some(Dialog::NewTable(NewTableState {
        name,
        row_name,
        list_field,
        folder,
        desc,
        fields: vec![default_pk_field()],
        form: None,
        error: None,
        preview_scroll: ScrollHandle::new(),
        _subs: subs,
    }));
    cx.notify();
}

/// The default primary key offered when a new table is created inline.
fn default_pk_field() -> EditableField {
    EditableField {
        name: "id".to_string(),
        number: 1,
        primary_key: true,
        auto_increment: true,
        auto_increment_start: None,
        index: false,
        export: ExportTarget::Both,
        desc: "主键 ID".to_string(),
        field_type: crate::proto_writer::EditableFieldType::Scalar(ScalarType::Int32),
    }
}

pub(crate) fn open_new_folder_dialog(
    app: &mut LubanEvoApp,
    parent: Option<&str>,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    if !app.flush_pending_edits(cx) {
        return;
    }
    let parent = normalize_folder(parent.unwrap_or(""));
    let name = cx.new(|cx| {
        InputState::new(window, cx).placeholder(if parent.is_empty() {
            "目录名，如 核心 或 核心/道具"
        } else {
            "目录名，如 子目录 或 子目录/更深"
        })
    });
    name.update(cx, |state, cx| state.focus(window, cx));
    app.dialog = Some(Dialog::FolderName(FolderNameState {
        parent,
        old_path: None,
        name,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_rename_folder_dialog(
    app: &mut LubanEvoApp,
    path: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(path) = app
        .catalog
        .folders
        .iter()
        .find(|folder| folder.as_str() == path)
        .cloned()
    else {
        return;
    };
    let leaf = path.rsplit('/').next().unwrap_or(&path).to_string();
    let parent = path
        .rsplit_once('/')
        .map(|(parent, _)| parent.to_string())
        .unwrap_or_default();
    let name = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(leaf)
            .placeholder("目录名")
    });
    name.update(cx, |state, cx| state.focus(window, cx));
    app.dialog = Some(Dialog::FolderName(FolderNameState {
        parent,
        old_path: Some(path),
        name,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_delete_folder_dialog(
    app: &mut LubanEvoApp,
    path: &str,
    _window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(path) = app
        .catalog
        .folders
        .iter()
        .find(|folder| folder.as_str() == path)
        .cloned()
    else {
        return;
    };
    let prefix = format!("{path}/");
    let table_count = app
        .catalog
        .tables
        .iter()
        .filter(|table| table.folder == path || table.folder.starts_with(&prefix))
        .count();
    app.dialog = Some(Dialog::DeleteFolder(DeleteFolderState {
        path,
        table_count,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_rename_table_dialog(
    app: &mut LubanEvoApp,
    table_name: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(table) = app.catalog.find_table(table_name).cloned() else {
        return;
    };
    let name = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(table.name.clone())
            .placeholder("表名")
    });
    name.update(cx, |state, cx| state.focus(window, cx));
    app.context_menu = None;
    app.drag_hover = None;
    app.dialog = Some(Dialog::RenameTable(RenameTableState {
        old_name: table.name,
        name,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_delete_table_dialog(
    app: &mut LubanEvoApp,
    table_name: &str,
    _window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(table) = app.catalog.find_table(table_name) else {
        return;
    };
    let referencing_tables = app
        .catalog
        .tables
        .iter()
        .filter(|candidate| {
            candidate.name != table.name
                && super::app::table_mentions_target(&candidate.fields, &table.name)
        })
        .map(|candidate| candidate.name.clone())
        .collect::<Vec<_>>();
    let row_count = app.row_counts.get(&table.name).copied().unwrap_or(0);
    app.context_menu = None;
    app.drag_hover = None;
    app.dialog = Some(Dialog::DeleteTable(DeleteTableState {
        table_name: table.name.clone(),
        row_count,
        referencing_tables,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_new_row_dialog(
    app: &mut LubanEvoApp,
    table_name: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let pk_input = cx.new(|cx| InputState::new(window, cx).placeholder("主键值"));
    pk_input.update(cx, |state, cx| state.focus(window, cx));
    app.dialog = Some(Dialog::NewRow(NewRowState {
        table_name: table_name.to_string(),
        pk_input,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_add_field_dialog(
    app: &mut LubanEvoApp,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    if !app.flush_pending_edits(cx) {
        return;
    }
    let Some(table) = app.active_table_schema() else {
        return;
    };
    let has_pending_draft = app
        .schema_drafts
        .get(&table.name)
        .is_some_and(|draft| draft.is_dirty());
    if has_pending_draft && app.view == MainView::Table {
        // 数据页「添加字段」原本立即写库，会静默冲掉同表尚未保存的结构草稿。
        // 与其丢改动，不如带用户回到结构页，让本次添加也进入草稿，由用户显式保存。
        app.view = MainView::Schema;
        if let Some(super::tabs::WorkspaceTab::Table(state)) = app.tabs.get_mut(app.active_tab) {
            state.view = MainView::Schema;
        }
        app.set_toast(
            false,
            "检测到未保存的表结构草稿，已切回表结构页；本次添加会先进入草稿。",
        );
    }
    let draft_mode =
        app.view == MainView::Schema && app.active_table.as_deref() == Some(table.name.as_str());
    if draft_mode {
        app.ensure_schema_draft(&table.name);
    }
    let number = if draft_mode {
        app.schema_drafts
            .get(&table.name)
            .map(|draft| draft.next_field_number())
            .unwrap_or(1)
    } else {
        table.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1
    };
    let catalog = app.catalog.clone();
    let palette = app.palette;
    let source = Some(table.name.clone());
    let form = cx.new(|cx| {
        let mut form = FieldForm::new(window, cx, number, false, true, catalog, palette, source);
        form.standalone = true;
        form
    });
    focus_form_name(&form, window, cx);
    app.dialog = Some(Dialog::AddField(AddFieldState {
        table_name: table.name,
        form,
        draft_mode,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_edit_field_dialog(
    app: &mut LubanEvoApp,
    table_name: &str,
    field_name: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let draft_mode = app.view == MainView::Schema;
    let field = if draft_mode {
        app.ensure_schema_draft(table_name);
        let Some(field) = app
            .schema_drafts
            .get(table_name)
            .and_then(|draft| draft.fields.iter().find(|field| field.name == field_name))
            .cloned()
        else {
            return;
        };
        field
    } else {
        let Some(field) = app.workspace.table_field(table_name, field_name) else {
            return;
        };
        field
    };
    let catalog = app.catalog.clone();
    let palette = app.palette;
    let form = cx.new(|cx| {
        let mut form = FieldForm::from_existing(
            window,
            cx,
            field,
            catalog,
            palette,
            Some(table_name.to_string()),
        );
        form.standalone = true;
        form
    });
    focus_form_name(&form, window, cx);
    app.dialog = Some(Dialog::EditField(EditFieldState {
        table_name: table_name.to_string(),
        field_name: field_name.to_string(),
        form,
        draft_mode,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_delete_field_dialog(
    app: &mut LubanEvoApp,
    table_name: &str,
    field_name: &str,
    _window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let draft_mode = app.view == MainView::Schema;
    let type_label = if draft_mode {
        app.ensure_schema_draft(table_name);
        let Some(field) = app
            .schema_drafts
            .get(table_name)
            .and_then(|draft| draft.fields.iter().find(|field| field.name == field_name))
        else {
            return;
        };
        describe_editable_type(&field.field_type)
    } else {
        let Some(table) = app.catalog.find_table(table_name) else {
            return;
        };
        let Some(field) = table.find_field(field_name) else {
            return;
        };
        describe_schema_type(&field.kind)
    };
    app.dialog = Some(Dialog::DeleteField(DeleteFieldState {
        table_name: table_name.to_string(),
        field_name: field_name.to_string(),
        type_label,
        row_count: app.row_counts.get(table_name).copied().unwrap_or(0),
        draft_mode,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_edit_object_field_dialog(
    app: &mut LubanEvoApp,
    object_path: &str,
    field_name: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(field) = app
        .workspace
        .find_message(object_path)
        .and_then(|message| message.fields.iter().find(|f| f.name == field_name))
        .cloned()
    else {
        return;
    };
    let catalog = app.catalog.clone();
    let palette = app.palette;
    let source = source_table_for_object(app, object_path);
    let form = cx.new(|cx| FieldForm::from_existing(window, cx, field, catalog, palette, source));
    // 对象内部不支持 repeated（仅表根层级支持列表）。
    form.update(cx, |form, cx| {
        form.allow_list = false;
        form.standalone = true;
        cx.notify();
    });
    focus_form_name(&form, window, cx);
    app.dialog = Some(Dialog::EditObjectField(EditObjectFieldState {
        object_path: object_path.to_string(),
        field_name: field_name.to_string(),
        form,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_delete_object_field_dialog(
    app: &mut LubanEvoApp,
    object_path: &str,
    field_name: &str,
    _window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(field) = app
        .workspace
        .find_message(object_path)
        .and_then(|message| message.fields.iter().find(|f| f.name == field_name))
        .cloned()
    else {
        return;
    };
    app.dialog = Some(Dialog::DeleteObjectField(DeleteObjectFieldState {
        object_path: object_path.to_string(),
        field_name: field_name.to_string(),
        type_label: describe_editable_type(&field.field_type),
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_add_object_field_dialog(
    app: &mut LubanEvoApp,
    object_name: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(obj) = app.workspace.find_message(object_name).cloned() else {
        return;
    };
    let number = obj.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1;
    let catalog = app.catalog.clone();
    let palette = app.palette;
    let source = source_table_for_object(app, object_name);
    let form = cx.new(|cx| {
        let mut form = FieldForm::new(window, cx, number, false, false, catalog, palette, source);
        form.standalone = true;
        form
    });
    focus_form_name(&form, window, cx);
    app.dialog = Some(Dialog::AddObjectField(AddObjectFieldState {
        object_name: obj.name.clone(),
        form,
        error: None,
    }));
    cx.notify();
}

/// 嵌套对象里的引用字段也不能引用它所属的那张表（与表内对象字段同一约束）。
fn source_table_for_object(app: &LubanEvoApp, object_path: &str) -> Option<String> {
    let root = object_path.split('.').next().unwrap_or(object_path);
    app.catalog
        .tables
        .iter()
        .find(|table| table.row_message_name == root)
        .map(|table| table.name.clone())
}

pub(crate) fn open_new_object_dialog(
    app: &mut LubanEvoApp,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    open_new_object_dialog_for(app, None, window, cx);
}

pub(crate) fn open_new_nested_object_dialog(
    app: &mut LubanEvoApp,
    owner: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    open_new_object_dialog_for(app, Some(owner.to_string()), window, cx);
}

fn open_new_object_dialog_for(
    app: &mut LubanEvoApp,
    owner_message: Option<String>,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("对象名"));
    name.update(cx, |state, cx| state.focus(window, cx));
    app.dialog = Some(Dialog::NewObject(NewObjectState {
        owner_message,
        name,
        fields: Vec::new(),
        form: None,
        error: None,
    }));
    cx.notify();
}

fn enum_variant_inputs(
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
    name: &str,
    number: &str,
) -> (Entity<InputState>, Entity<InputState>) {
    let name_value = name.to_string();
    let number_value = number.to_string();
    let name_input = {
        let value = name_value.clone();
        let window = &mut *window;
        cx.new(move |cx| {
            InputState::new(window, cx)
                .default_value(value)
                .placeholder("枚举项名")
        })
    };
    let number_input = {
        let value = number_value.clone();
        let window = &mut *window;
        cx.new(move |cx| {
            InputState::new(window, cx)
                .default_value(value)
                .placeholder("整数")
        })
    };
    (name_input, number_input)
}

pub(crate) fn open_new_enum_dialog(
    app: &mut LubanEvoApp,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    open_new_enum_dialog_for(app, None, window, cx);
}

pub(crate) fn open_new_nested_enum_dialog(
    app: &mut LubanEvoApp,
    owner: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    open_new_enum_dialog_for(app, Some(owner.to_string()), window, cx);
}

fn open_new_enum_dialog_for(
    app: &mut LubanEvoApp,
    owner_message: Option<String>,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("枚举名"));
    name.update(cx, |state, cx| state.focus(window, cx));
    // 同属一个消息的兄弟嵌套枚举共享枚举值命名空间；默认值避开已占用的名称。
    let default_variant = owner_message
        .as_deref()
        .and_then(|owner| app.workspace.find_message(owner))
        .map(|owner| {
            let taken: std::collections::HashSet<&str> = owner
                .nested_enums
                .iter()
                .flat_map(|e| e.variants.iter().map(|(n, _)| n.as_str()))
                .collect();
            ["Unknown", "Default", "Unspecified", "None"]
                .into_iter()
                .find(|candidate| !taken.contains(candidate))
                .unwrap_or("Value0")
                .to_string()
        })
        .unwrap_or_else(|| "Unknown".to_string());
    let variant = enum_variant_inputs(window, cx, &default_variant, "0");
    app.dialog = Some(Dialog::NewEnum(EnumFormState {
        original: None,
        owner_message,
        name,
        variants: vec![variant],
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_edit_enum_dialog(
    app: &mut LubanEvoApp,
    proto_name: &str,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(en) = app
        .catalog
        .enums
        .iter()
        .find(|e| e.proto_type_name == proto_name)
        .cloned()
    else {
        return;
    };
    let name = cx.new(|cx| InputState::new(window, cx).default_value(en.name.clone()));
    name.update(cx, |state, cx| state.focus(window, cx));
    let mut variants = Vec::new();
    for (n, v) in &en.variants {
        variants.push(enum_variant_inputs(window, cx, n, &v.to_string()));
    }
    app.dialog = Some(Dialog::NewEnum(EnumFormState {
        original: Some(en.proto_type_name.clone()),
        owner_message: en.owner_message.clone(),
        name,
        variants,
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_delete_enum_dialog(
    app: &mut LubanEvoApp,
    proto_name: &str,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(en) = app.catalog.find_enum(proto_name) else {
        return;
    };
    app.dialog = Some(Dialog::DeleteStudioType(DeleteStudioTypeState {
        kind: StudioTypeKind::Enum,
        proto_name: en.proto_type_name.clone(),
        display_name: en.name.clone(),
        error: None,
    }));
    cx.notify();
}

pub(crate) fn open_delete_value_object_dialog(
    app: &mut LubanEvoApp,
    name: &str,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(object) = app
        .catalog
        .value_objects
        .iter()
        .find(|object| object.name == name)
    else {
        return;
    };
    app.dialog = Some(Dialog::DeleteStudioType(DeleteStudioTypeState {
        kind: StudioTypeKind::Object,
        proto_name: object.name.clone(),
        display_name: object.name.clone(),
        error: None,
    }));
    cx.notify();
}

// =========================================================================
// 渲染弹窗
// =========================================================================

impl LubanEvoApp {
    pub(crate) fn render_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.dialog.take()?;
        let p = self.palette;
        let card = match &dialog {
            Dialog::NewTable(d) => self.render_new_table_dialog(d, p, window, cx),
            Dialog::FolderName(d) => self.render_folder_name_dialog(d, p, cx),
            Dialog::DeleteFolder(d) => self.render_delete_folder_dialog(d, p, cx),
            Dialog::RenameTable(d) => self.render_rename_table_dialog(d, p, cx),
            Dialog::DeleteTable(d) => self.render_delete_table_dialog(d, p, cx),
            Dialog::NewRow(d) => self.render_new_row_dialog(d, p, cx),
            Dialog::AddField(d) => self.render_add_field_dialog(d, p, cx),
            Dialog::EditField(d) => self.render_edit_field_dialog(d, p, cx),
            Dialog::DeleteField(d) => self.render_delete_field_dialog(d, p, cx),
            Dialog::AddObjectField(d) => self.render_add_object_field_dialog(d, p, cx),
            Dialog::EditObjectField(d) => self.render_edit_object_field_dialog(d, p, cx),
            Dialog::DeleteObjectField(d) => self.render_delete_object_field_dialog(d, p, cx),
            Dialog::DeleteStudioType(d) => self.render_delete_studio_type_dialog(d, p, cx),
            Dialog::NewEnum(d) => self.render_enum_dialog(d, p, cx),
            Dialog::NewObject(d) => self.render_new_object_dialog(d, p, cx),
            Dialog::Help => self.render_help_dialog(p, cx),
        };
        self.dialog = Some(dialog);
        Some(modal_backdrop(
            "dialog-backdrop",
            BackdropTarget::Dialog,
            p,
            cx,
            card,
        ))
    }

    fn render_help_dialog(&mut self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let row = |label: &str, shortcut: &str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .w_full()
                .py(px(5.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text2)
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text)
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(p.header)
                        .border_1()
                        .border_color(p.border)
                        .whitespace_nowrap()
                        .child(shortcut.to_string()),
                )
        };
        let section = |title: &str, rows: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.muted)
                        .pb(px(2.))
                        .child(title.to_string()),
                )
                .children(rows)
        };

        let common = section(
            "通用与导航",
            vec![
                row("搜索全库主键 / name", "Ctrl+K").into_any_element(),
                row("显示 / 隐藏侧栏", "Ctrl+B").into_any_element(),
                row("属性面板", "右侧常驻，可拖动边界调宽").into_any_element(),
                row("快捷键与关于", "F1").into_any_element(),
            ],
        );
        let editing = section(
            "编辑",
            vec![
                row("撤销行级编辑", "Ctrl+Z").into_any_element(),
                row("重做行级编辑", "Ctrl+Shift+Z / Ctrl+Y").into_any_element(),
                row("新增一行", "Ctrl+Enter").into_any_element(),
                row("在当前筛选结果中上下选行", "↑ / ↓").into_any_element(),
            ],
        );
        let tabs = section(
            "标签页",
            vec![
                row("下一个 / 上一个标签", "Ctrl+Tab / Ctrl+Shift+Tab").into_any_element(),
                row("关闭当前标签", "Ctrl+W").into_any_element(),
                row("新建配置表", "Ctrl+N").into_any_element(),
                row("新建目录", "Ctrl+Shift+N").into_any_element(),
            ],
        );
        let tips = section(
            "提示",
            vec![
                "双击单元格可直接编辑；引用、枚举、列表打开专用选择器。".into_any_element(),
                "Esc 逐层关闭菜单 / 浮层 / 编辑状态；表结构改动需显式保存。".into_any_element(),
                "导出的 c / s 范围可在状态栏或「构建」菜单切换。".into_any_element(),
            ],
        );

        let card = modal_card("dialog-help", 640., p, cx)
            .child(overlay_header(
                "快捷键与关于",
                "luban-evo 0.1.0 · Protobuf 表头 + SQLite 存储 + Rust GPUI 本地编辑",
                p,
            ))
            .child(
                div()
                    .id("help-scroll")
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_4()
                    .py_4()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap_6()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_4()
                                    .flex_1()
                                    .child(common)
                                    .child(editing),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_4()
                                    .flex_1()
                                    .child(tabs)
                                    .child(tips),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(p.border)
                    .child(
                        Button::new("help-close")
                            .primary()
                            .small()
                            .label("关闭")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    ),
            );
        modal_backdrop(
            "help-backdrop",
            BackdropTarget::Dialog,
            p,
            cx,
            card.into_any_element(),
        )
    }

    fn render_new_table_dialog(
        &mut self,
        d: &NewTableState,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport_width = f32::from(window.viewport_size().width);
        let modal_width = (viewport_width * 0.96).min(1400.);
        let show_preview = d.form.is_none() || modal_width >= 1240.;
        let left_width = if show_preview {
            (modal_width * 0.56).clamp(560., 760.)
        } else {
            modal_width - 32.
        };
        let field_group = |label: &str, label_width: f32, input: AnyElement| -> Div {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .w(px(label_width))
                        .flex_none()
                        .text_color(p.text2)
                        .text_size(px(12.))
                        .child(label.to_string()),
                )
                .child(div().flex_1().min_w_0().child(input))
        };

        let mut fields_col = div()
            .id("new-table-fields-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(196.))
            .overflow_y_scroll();
        for (idx, f) in d.fields.iter().enumerate() {
            let (ebg, efg) = export_colors(&p, f.export);
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .min_w_0()
                .px_2()
                .py(px(6.))
                .rounded(px(6.))
                .bg(p.panel)
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.5))
                        .text_color(p.muted)
                        .flex_none()
                        .child(format!("{:>2}", f.number)),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.))
                        .whitespace_nowrap()
                        .child(f.name.clone()),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text2)
                        .whitespace_nowrap()
                        .child(describe_editable_type(&f.field_type)),
                )
                .child(
                    div()
                        .px(px(4.))
                        .rounded(px(3.))
                        .bg(ebg)
                        .text_color(efg)
                        .text_size(px(10.))
                        .flex_none()
                        .child(f.export.as_str()),
                );
            if f.primary_key {
                row = row.child(
                    div()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .flex_none()
                        .bg(p.accent_soft)
                        .text_color(p.accent_text)
                        .text_size(px(10.))
                        .child(if f.auto_increment {
                            "PK · 自增"
                        } else {
                            "PK"
                        }),
                );
            }
            if !f.desc.is_empty() {
                row = row.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(p.muted)
                        .text_size(px(10.5))
                        .child(f.desc.clone()),
                );
            } else {
                row = row.child(div().flex_1());
            }
            row = row.child(
                Button::new(SharedString::from(format!("newtable-rm-{idx}")))
                    .ghost()
                    .small()
                    .compact()
                    .w(px(54.))
                    .label("移除")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Dialog::NewTable(d)) = this.dialog.as_mut()
                            && idx < d.fields.len()
                        {
                            d.fields.remove(idx);
                            d.error = None;
                        }
                        cx.notify();
                    })),
            );
            fields_col = fields_col.child(row);
        }

        let fields_header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .child(
                div()
                    .text_color(p.text2)
                    .text_size(px(12.))
                    .child(format!("表头字段 · {} 个", d.fields.len())),
            )
            .when(d.form.is_none(), |el| {
                el.child(
                    Button::new("newtable-add-field")
                        .outline()
                        .small()
                        .compact()
                        .icon(IconName::Plus)
                        .label("添加表头字段")
                        .w(px(142.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_table_field_form(window, cx)
                        })),
                )
            });

        let mut left = div()
            .id("new-table-left-scroll")
            .flex()
            .flex_col()
            .gap_3()
            .w(px(left_width))
            .flex_none()
            .min_h_0()
            .overflow_y_scroll()
            .pr_1()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .child(field_group(
                        "表名",
                        42.,
                        Input::new(&d.name).small().w_full().into_any_element(),
                    ))
                    .child(field_group(
                        "行结构名",
                        64.,
                        Input::new(&d.row_name).small().w_full().into_any_element(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .child(field_group(
                        "列表字段名",
                        72.,
                        Input::new(&d.list_field)
                            .small()
                            .w_full()
                            .into_any_element(),
                    ))
                    .child(field_group(
                        "所在目录",
                        64.,
                        Input::new(&d.folder).small().w_full().into_any_element(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .w(px(72.))
                            .flex_none()
                            .text_color(p.text2)
                            .text_size(px(12.))
                            .child("表说明"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&d.desc).small().w_full()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w_full()
                    .child(fields_header)
                    .child(fields_col),
            );

        if let Some(form) = &d.form {
            left = left.child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.accent)
                    .child(form.clone())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .pt_2()
                            .child(
                                Button::new("newtable-field-cancel")
                                    .ghost()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_new_table_field_form(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("newtable-field-ok")
                                    .primary()
                                    .small()
                                    .label("添加此字段")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_new_table_field(window, cx)
                                    })),
                            ),
                    ),
            );
        }
        if let Some(err) = &d.error {
            left = left.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }

        let raw_table_name = d.name.read(cx).value().trim().to_string();
        let raw_row_name = d.row_name.read(cx).value().trim().to_string();
        let raw_list_field = d.list_field.read(cx).value().trim().to_string();
        let using_placeholders =
            raw_table_name.is_empty() || raw_row_name.is_empty() || raw_list_field.is_empty();
        let preview_table = EditableTable {
            name: if raw_table_name.is_empty() {
                "NewConfigTable".to_string()
            } else {
                raw_table_name
            },
            desc: d.desc.read(cx).value().trim().to_string(),
            folder: normalize_folder(&d.folder.read(cx).value()),
            order: None,
            list_field_name: if raw_list_field.is_empty() {
                "items".to_string()
            } else {
                raw_list_field
            },
            row_message_name: if raw_row_name.is_empty() {
                "NewRow".to_string()
            } else {
                raw_row_name
            },
        };
        let preview_code = render_new_table_preview(&preview_table, &d.fields);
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
                            .w(px(38.))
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
        let code_for_copy = preview_code.clone();
        let preview_scroll = d.preview_scroll.clone();
        let preview_panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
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
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(p.header)
                                    .border_1()
                                    .border_color(p.border)
                                    .text_size(px(10.))
                                    .text_color(p.muted)
                                    .child("只读"),
                            ),
                    )
                    .child(
                        Button::new("newtable-copy-proto")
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
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("newtable-proto-preview-scroll")
                            .size_full()
                            .overflow_scroll()
                            .track_scroll(&preview_scroll)
                            .p_3()
                            .child(code_rows),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(10.))
                            .child(
                                Scrollbar::new(&preview_scroll)
                                    .id("newtable-proto-preview-scrollbar")
                                    .axis(ScrollbarAxis::Horizontal)
                                    .mode(ScrollbarMode::Always)
                                    .viewport_from_layout(),
                            ),
                    ),
            );
        let mut body = div()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_4()
            .flex_1()
            .min_h_0()
            .w_full()
            .p_4()
            .child(left);
        if show_preview {
            body = body.child(preview_panel);
        }
        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_4()
            .py_3()
            .flex_none()
            .border_t_1()
            .border_color(p.border)
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child(if using_placeholders {
                        "空白名称在预览中使用占位标识，填写后实时替换。"
                    } else {
                        "预览与创建时写入 proto 的内容一致。"
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("new-table-cancel")
                            .ghost()
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("new-table-save")
                            .primary()
                            .small()
                            .label("创建配置表")
                            .disabled(d.form.is_some())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_new_table(window, cx)),
                            ),
                    ),
            );
        modal_card("dialog-new-table", modal_width, p, cx)
            .h(px(700.))
            .child(overlay_header(
                "新建配置表",
                "左侧填写结构与字段 · 右侧实时预览将写入的 Proto",
                p,
            ))
            .child(body)
            .child(footer)
            .into_any_element()
    }

    fn render_folder_name_dialog(
        &mut self,
        d: &FolderNameState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_rename = d.old_path.is_some();
        let title = if let Some(old_path) = &d.old_path {
            format!("重命名目录 · {old_path}")
        } else if d.parent.is_empty() {
            "新建目录".to_string()
        } else {
            format!("新建子目录 · {}", d.parent)
        };
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_color(p.text2)
                        .text_size(px(11.5))
                        .child("目录名"),
                )
                .child(Input::new(&d.name).small().w_full()),
        );
        if is_rename {
            body = body.child(
                div()
                    .text_color(p.muted)
                    .text_size(px(11.5))
                    .child("只改最后一段名称，子目录与其中的表会一起更新"),
            );
        }
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("folder-name-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("folder-name-save")
                        .primary()
                        .small()
                        .label(if is_rename { "重命名" } else { "创建" })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.save_folder_name(window, cx)),
                        ),
                ),
        );
        modal_card("dialog-folder-name", 460., p, cx)
            .child(overlay_header(title, "", p))
            .child(body)
            .into_any_element()
    }

    fn render_delete_folder_dialog(
        &mut self,
        d: &DeleteFolderState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let parent = d
            .path
            .rsplit_once('/')
            .map(|(parent, _)| parent)
            .unwrap_or("");
        let destination = if parent.is_empty() {
            "根目录"
        } else {
            parent
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(
                div()
                    .text_color(p.text2)
                    .text_size(px(12.))
                    .child(format!("删除目录 {} 及其所有子目录？", d.path)),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .text_size(px(11.5))
                    .child(if d.table_count > 0 {
                        format!(
                            "其中 {} 张表会移到上一级（{destination}），表与数据不会被删除。",
                            d.table_count
                        )
                    } else {
                        "目录内没有表，只删除目录本身。".to_string()
                    }),
            );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("delete-folder-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("delete-folder-confirm")
                        .danger()
                        .small()
                        .label("删除目录")
                        .on_click(cx.listener(|this, _, _, cx| this.save_delete_folder(cx))),
                ),
        );
        modal_card("dialog-delete-folder", 480., p, cx)
            .child(overlay_header("删除目录", "", p))
            .child(body)
            .into_any_element()
    }

    fn render_rename_table_dialog(
        &mut self,
        d: &RenameTableState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_color(p.text2).text_size(px(11.5)).child("表名"))
                .child(Input::new(&d.name).small().w_full()),
        );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("rename-table-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("rename-table-save")
                        .primary()
                        .small()
                        .label("保存")
                        .on_click(cx.listener(|this, _, _, cx| this.save_rename_table(cx))),
                ),
        );
        modal_card("dialog-rename-table", 460., p, cx)
            .child(overlay_header("重命名表", "", p))
            .child(body)
            .into_any_element()
    }

    fn render_delete_table_dialog(
        &mut self,
        d: &DeleteTableState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div().text_color(p.text2).text_size(px(12.)).child(format!(
                "删除 {} 及其 {} 行数据，无法撤销。",
                d.table_name, d.row_count
            )),
        );
        if !d.referencing_tables.is_empty() {
            body = body.child(
                div()
                    .rounded(px(6.))
                    .bg(p.danger_soft)
                    .px_3()
                    .py_2()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(format!("仍被引用：{}", d.referencing_tables.join("、"))),
            );
        }
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        let blocked = !d.referencing_tables.is_empty() || self.catalog.tables.len() <= 1;
        body =
            body.child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("delete-table-cancel")
                            .ghost()
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-table-confirm")
                            .danger()
                            .small()
                            .disabled(blocked)
                            .label("删除表")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_delete_table(window, cx)
                            })),
                    ),
            );
        modal_card("dialog-delete-table", 480., p, cx)
            .child(overlay_header("删除配置表", "", p))
            .child(body)
            .into_any_element()
    }

    fn render_new_row_dialog(
        &mut self,
        d: &NewRowState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pk = self
            .catalog
            .find_table(&d.table_name)
            .map(|t| {
                format!(
                    "{} ({})",
                    t.primary_key_field,
                    t.primary_key_type.display_name()
                )
            })
            .unwrap_or_default();
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(p.text2).child(format!("主键 {pk}")))
                .child(Input::new(&d.pk_input).small().w(px(260.))),
        );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("new-row-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("new-row-save")
                        .primary()
                        .small()
                        .label("创建行")
                        .on_click(cx.listener(|this, _, window, cx| this.save_new_row(window, cx))),
                ),
        );
        modal_card("dialog-new-row", 520., p, cx)
            .child(overlay_header(format!("新增行 · {}", d.table_name), "", p))
            .child(body)
            .into_any_element()
    }

    fn render_add_field_dialog(
        &mut self,
        d: &AddFieldState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(d.form.clone()),
            );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("add-field-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("add-field-save")
                        .primary()
                        .small()
                        .label(if d.draft_mode {
                            "确定"
                        } else {
                            "保存字段"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.save_add_field(cx))),
                ),
        );
        modal_card("dialog-add-field", FIELD_DIALOG_WIDTH, p, cx)
            .h(px(FIELD_DIALOG_HEIGHT))
            .child(overlay_header(
                format!("添加字段 · {}", d.table_name),
                "",
                p,
            ))
            .child(body)
            .into_any_element()
    }

    fn render_edit_field_dialog(
        &mut self,
        d: &EditFieldState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(d.form.clone()),
            );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("edit-field-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("edit-field-save")
                        .primary()
                        .small()
                        .label(if d.draft_mode {
                            "确定"
                        } else {
                            "保存字段"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.save_edit_field(cx))),
                ),
        );
        modal_card("dialog-edit-field", FIELD_DIALOG_WIDTH, p, cx)
            .h(px(FIELD_DIALOG_HEIGHT))
            .child(overlay_header(
                format!("编辑字段 · {}.{}", d.table_name, d.field_name),
                "",
                p,
            ))
            .child(body)
            .into_any_element()
    }

    fn render_delete_field_dialog(
        &mut self,
        d: &DeleteFieldState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_primary_key = if d.draft_mode {
            self.schema_drafts
                .get(&d.table_name)
                .and_then(|draft| draft.fields.iter().find(|field| field.name == d.field_name))
                .is_some_and(|field| field.primary_key)
        } else {
            self.catalog
                .find_table(&d.table_name)
                .and_then(|table| table.find_field(&d.field_name))
                .is_some_and(|field| field.primary_key)
        };
        let warning = if d.draft_mode {
            format!(
                "从表结构草稿中移除 {}.{}（{}）",
                d.table_name, d.field_name, d.type_label
            )
        } else {
            format!(
                "删除字段 {}.{}（{}）及其数据，无法撤销。",
                d.table_name, d.field_name, d.type_label
            )
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(div().text_color(p.text2).text_size(px(12.)).child(warning));
        if d.draft_mode && !is_primary_key {
            body = body.child(
                div()
                    .text_color(p.muted)
                    .text_size(px(11.5))
                    .child("保存表结构后该列及其数据将被删除"),
            );
        }
        if d.row_count > 0 {
            body = body.child(
                div()
                    .text_color(p.muted)
                    .text_size(px(11.5))
                    .child(format!("当前 {} 行数据", d.row_count)),
            );
        }
        if is_primary_key {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child("主键字段不可删除"),
            );
        }
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body =
            body.child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("delete-field-cancel")
                            .ghost()
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-field-confirm")
                            .danger()
                            .small()
                            .disabled(is_primary_key)
                            .label(if d.draft_mode {
                                "移除"
                            } else {
                                "删除字段"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_delete_field(window, cx)
                            })),
                    ),
            );
        modal_card("dialog-delete-field", 520., p, cx)
            .child(overlay_header(
                if d.draft_mode {
                    "移除字段"
                } else {
                    "删除字段"
                },
                "",
                p,
            ))
            .child(body)
            .into_any_element()
    }

    fn render_add_object_field_dialog(
        &mut self,
        d: &AddObjectFieldState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(d.form.clone()),
            );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("add-obj-field-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("add-obj-field-save")
                        .primary()
                        .small()
                        .label("保存字段")
                        .on_click(cx.listener(|this, _, _, cx| this.save_add_object_field(cx))),
                ),
        );
        modal_card("dialog-add-object-field", FIELD_DIALOG_WIDTH, p, cx)
            .h(px(FIELD_DIALOG_HEIGHT))
            .child(overlay_header(
                format!("添加对象字段 · {}", d.object_name),
                "",
                p,
            ))
            .child(body)
            .into_any_element()
    }

    fn render_edit_object_field_dialog(
        &mut self,
        d: &EditObjectFieldState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(d.form.clone()),
            );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("edit-obj-field-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("edit-obj-field-save")
                        .primary()
                        .small()
                        .label("保存字段")
                        .on_click(cx.listener(|this, _, _, cx| this.save_edit_object_field(cx))),
                ),
        );
        modal_card("dialog-edit-object-field", FIELD_DIALOG_WIDTH, p, cx)
            .h(px(FIELD_DIALOG_HEIGHT))
            .child(overlay_header(
                format!("编辑对象字段 · {}.{}", d.object_path, d.field_name),
                "",
                p,
            ))
            .child(body)
            .into_any_element()
    }

    fn render_delete_object_field_dialog(
        &mut self,
        d: &DeleteObjectFieldState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div().text_color(p.text2).text_size(px(12.)).child(format!(
                "删除对象字段 {}.{}（{}）后，所有使用该对象的表都会移除这一列数据，无法撤销。",
                d.object_path, d.field_name, d.type_label
            )),
        );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("delete-obj-field-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("delete-obj-field-confirm")
                        .danger()
                        .small()
                        .label("删除字段")
                        .on_click(
                            cx.listener(|this, _, _, cx| this.confirm_delete_object_field(cx)),
                        ),
                ),
        );
        modal_card("dialog-delete-object-field", 560., p, cx)
            .child(overlay_header("删除对象字段", "", p))
            .child(body)
            .into_any_element()
    }

    fn render_delete_studio_type_dialog(
        &mut self,
        d: &DeleteStudioTypeState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind_label = match d.kind {
            StudioTypeKind::Enum => "枚举",
            StudioTypeKind::Object => "值对象",
        };
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div().text_color(p.text2).text_size(px(12.)).child(format!(
                "确定删除{kind_label} '{}'？该操作会写回 proto 并立即生效；若仍有表字段或其他对象引用它，删除会被拒绝。",
                d.proto_name
            )),
        );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("delete-studio-type-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("delete-studio-type-confirm")
                        .danger()
                        .small()
                        .label(format!("删除{kind_label}"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete_studio_type(cx);
                        })),
                ),
        );
        modal_card("dialog-delete-studio-type", 560., p, cx)
            .child(overlay_header(
                format!("删除{kind_label} · {}", d.display_name),
                "",
                p,
            ))
            .child(body)
            .into_any_element()
    }

    fn render_enum_dialog(
        &mut self,
        d: &EnumFormState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match (&d.original, &d.owner_message) {
            (Some(n), _) => format!("编辑枚举 · {n}"),
            (None, Some(owner)) => format!("新建嵌套枚举 · {owner}"),
            (None, None) => "新建枚举".to_string(),
        };
        let locked = d.original.is_some();
        let mut body = div().flex().flex_col().gap_2().p_4();
        if let Some(owner) = &d.owner_message {
            body = body.child(
                div()
                    .text_color(p.text2)
                    .text_size(px(11.5))
                    .child(format!("嵌套于 {owner}")),
            );
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(p.text2).child("枚举名"))
                .child(Input::new(&d.name).small().w(px(280.)).disabled(locked)),
        );
        let mut list = div()
            .id("enum-form-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(316.))
            // 滚动容器会裁剪溢出绘制；留出内边距，避免首尾输入框的焦点光圈被切掉。
            .p_2()
            .overflow_y_scroll();
        for (idx, (n, num)) in d.variants.iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(22.))
                            .font_family(CODE_FONT)
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("{}", idx + 1)),
                    )
                    .child(Input::new(n).small().w(px(230.)))
                    .child(div().text_color(p.muted).child("="))
                    .child(Input::new(num).small().w(px(76.)))
                    .when(d.variants.len() > 1, |el| {
                        el.child(
                            Button::new(SharedString::from(format!("enum-rm-{idx}")))
                                .ghost()
                                .small()
                                .compact()
                                .label("×")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Dialog::NewEnum(d)) = this.dialog.as_mut()
                                        && idx < d.variants.len()
                                        && d.variants.len() > 1
                                    {
                                        d.variants.remove(idx);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        body = body
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(p.text2).child("枚举项"))
                    .child(list),
            )
            .child(
                Button::new("enum-add-variant")
                    .outline()
                    .small()
                    .label("＋ 添加枚举项")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let next = match this.dialog.as_ref() {
                            Some(Dialog::NewEnum(d)) => {
                                d.variants
                                    .iter()
                                    .filter_map(|(_, num)| {
                                        num.read(cx).value().trim().parse::<i32>().ok()
                                    })
                                    .max()
                                    .unwrap_or(-1)
                                    + 1
                            }
                            _ => return,
                        };
                        if let Some(Dialog::NewEnum(d)) = this.dialog.as_mut() {
                            d.variants
                                .push(enum_variant_inputs(window, cx, "", &next.to_string()));
                        }
                        cx.notify();
                    })),
            );
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("enum-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("enum-save")
                        .primary()
                        .small()
                        .label("保存枚举")
                        .on_click(cx.listener(|this, _, _, cx| this.save_enum(cx))),
                ),
        );
        modal_card("dialog-enum", 620., p, cx)
            .child(overlay_header(title, "", p))
            .child(body)
            .into_any_element()
    }

    fn render_new_object_dialog(
        &mut self,
        d: &NewObjectState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, save_label) = match &d.owner_message {
            Some(owner) => (format!("新建嵌套对象 · {owner}"), "创建嵌套对象"),
            None => ("新建值对象".to_string(), "创建值对象"),
        };
        let mut body = div().flex().flex_col().gap_2().p_4().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(p.text2).child("对象名"))
                .child(Input::new(&d.name).small().w(px(280.))),
        );
        let mut fields_col = div().flex().flex_col().gap_1();
        for (idx, f) in d.fields.iter().enumerate() {
            let (ebg, efg) = export_colors(&p, f.export);
            fields_col = fields_col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(5.))
                    .rounded(px(5.))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("{:>2}", f.number)),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .child(f.name.clone()),
                    )
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(10.5))
                            .text_color(p.text2)
                            .child(describe_editable_type(&f.field_type)),
                    )
                    .child(
                        div()
                            .px(px(4.))
                            .rounded(px(3.))
                            .bg(ebg)
                            .text_color(efg)
                            .text_size(px(10.))
                            .child(f.export.as_str()),
                    )
                    .when(!f.desc.is_empty(), |el| {
                        el.child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(10.5))
                                .child(f.desc.clone()),
                        )
                    })
                    .child(
                        div().ml_auto().child(
                            Button::new(SharedString::from(format!("newobj-rm-{idx}")))
                                .ghost()
                                .small()
                                .compact()
                                .label("移除")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Dialog::NewObject(d)) = this.dialog.as_mut()
                                        && idx < d.fields.len()
                                    {
                                        d.fields.remove(idx);
                                    }
                                    cx.notify();
                                })),
                        ),
                    ),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_color(p.text2)
                        .child(format!("对象字段 · {} 个", d.fields.len())),
                )
                .child(fields_col),
        );
        if let Some(form) = &d.form {
            body = body.child(
                div()
                    .p_2()
                    .rounded(px(6.))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.accent)
                    .child(form.clone())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .pt_2()
                            .child(
                                Button::new("newobj-field-cancel")
                                    .ghost()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_new_object_field_form(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("newobj-field-ok")
                                    .primary()
                                    .small()
                                    .label("保存字段")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_new_object_field(window, cx)
                                    })),
                            ),
                    ),
            );
        } else {
            body = body.child(
                Button::new("newobj-add-field")
                    .outline()
                    .small()
                    .label("＋ 添加字段")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_object_field_form(window, cx)
                    })),
            );
        }
        if let Some(err) = &d.error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("newobj-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("newobj-save")
                        .primary()
                        .small()
                        .label(save_label)
                        .disabled(d.form.is_some())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.save_new_object(window, cx)),
                        ),
                ),
        );
        modal_card("dialog-new-object", 860., p, cx)
            .child(overlay_header(title, "", p))
            .child(body)
            .into_any_element()
    }

    // ---------------------------------------------------------------------
    // 保存动作（所有写操作走 persist_workspace 原子落盘）
    // ---------------------------------------------------------------------

    fn open_new_object_field_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewObject(d)) = self.dialog.as_ref() else {
            return;
        };
        let number = d.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1;
        let catalog = self.catalog.clone();
        let palette = self.palette;
        let form =
            cx.new(|cx| FieldForm::new(window, cx, number, false, false, catalog, palette, None));
        if let Some(Dialog::NewObject(d)) = self.dialog.as_mut() {
            d.form = Some(form.clone());
            d.error = None;
        }
        focus_form_name(&form, window, cx);
        cx.notify();
    }

    fn focus_new_object_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::NewObject(d)) = self.dialog.as_ref() {
            d.name.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(crate) fn cancel_new_object_field_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Dialog::NewObject(d)) = self.dialog.as_mut() {
            d.form = None;
            d.error = None;
        }
        self.focus_new_object_name(window, cx);
        cx.notify();
    }

    fn save_new_object_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewObject(d)) = self.dialog.as_ref() else {
            return;
        };
        let Some(form) = d.form.clone() else { return };
        let result = form.read(cx).to_editable(&self.catalog, cx);
        let mut saved = false;
        match result {
            Ok(field) => {
                if let Some(Dialog::NewObject(d)) = self.dialog.as_mut() {
                    d.fields.push(field);
                    d.form = None;
                    d.error = None;
                }
                saved = true;
            }
            Err(err) => {
                if let Some(Dialog::NewObject(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
            }
        }
        if saved {
            self.focus_new_object_name(window, cx);
        }
        cx.notify();
    }

    fn save_new_object(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewObject(d)) = self.dialog.as_ref() else {
            return;
        };
        if d.form.is_some() {
            return;
        }
        let name = d.name.read(cx).value().trim().to_string();
        let fields = d.fields.clone();
        let owner = d.owner_message.clone();
        let result: anyhow::Result<String> = (|| {
            crate::proto_writer::validate_proto_type_name(
                &name,
                if owner.is_some() {
                    "嵌套对象名"
                } else {
                    "值对象名称"
                },
            )?;
            if fields.is_empty() {
                anyhow::bail!("对象至少需要一个字段");
            }
            let mut ws = self.workspace.clone();
            let path = if let Some(owner) = &owner {
                ws.add_nested_object(owner, &name, fields.clone())?
            } else {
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
                ws.upsert_value_object(name.clone(), fields.clone())?;
                name.clone()
            };
            self.persist_workspace(ws, true)?;
            Ok(path)
        })();
        let path = match result {
            Ok(path) => path,
            Err(err) => {
                if let Some(Dialog::NewObject(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
                cx.notify();
                return;
            }
        };
        self.dialog = None;
        if owner.is_none() {
            self.open_studio_tab(window, cx);
            self.studio_selected = Some(super::app::StudioSelection::Object(name.clone()));
            self.set_toast(
                false,
                format!("已创建值对象 {name}，现在可以在表头中复用它了。"),
            );
        } else {
            self.set_toast(
                false,
                format!("已创建嵌套对象 {path}，可在表结构页继续添加字段，并在表头中选用它。"),
            );
        }
        cx.notify();
    }

    fn save_enum(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::NewEnum(d)) = self.dialog.as_ref() else {
            return;
        };
        let name = d.name.read(cx).value().trim().to_string();
        let original = d.original.clone();
        let owner = d.owner_message.clone();
        let mut variants: Vec<(String, i32)> = Vec::new();
        let mut error: Option<String> = None;
        let mut seen_names = std::collections::HashSet::new();
        let mut seen_nums = std::collections::HashSet::new();
        for (i, (n, num)) in d.variants.iter().enumerate() {
            let vname = n.read(cx).value().trim().to_string();
            if let Err(e) = crate::proto_writer::validate_proto_type_name(
                &vname,
                &format!("第 {} 个枚举项名称", i + 1),
            ) {
                error = Some(format!("{e}"));
                break;
            }
            if !seen_names.insert(vname.clone()) {
                error = Some(format!("枚举项名称 '{vname}' 重复"));
                break;
            }
            let num_raw = num.read(cx).value().trim().to_string();
            match num_raw.parse::<i32>() {
                Ok(n) if seen_nums.insert(n) => variants.push((vname, n)),
                Ok(n) => {
                    error = Some(format!("枚举编号 {n} 重复（不支持 enum alias）"));
                    break;
                }
                Err(_) => {
                    error = Some(format!("枚举项 {vname} 的编号 '{num_raw}' 不是有效整数"));
                    break;
                }
            }
        }
        if error.is_none() {
            if let Err(e) = crate::proto_writer::validate_proto_type_name(&name, "枚举名") {
                error = Some(format!("{e}"));
            } else if owner.is_none()
                && original.is_none()
                && self.catalog.find_enum(&name).is_some()
            {
                error = Some(format!(
                    "已存在名为 '{name}' 的枚举；请从左侧选择它再编辑，或换一个名字"
                ));
            } else if !seen_nums.contains(&0) {
                error = Some("proto3 要求枚举必须包含编号为 0 的默认项".to_string());
            }
        }
        if let Some(err) = error {
            if let Some(Dialog::NewEnum(d)) = self.dialog.as_mut() {
                d.error = Some(err);
            }
            cx.notify();
            return;
        }
        let proto_name = match &owner {
            Some(o) => format!("{o}.{name}"),
            None => name.clone(),
        };
        let editable = crate::proto_writer::EditableEnum {
            name: name.clone(),
            owner_message: owner.clone(),
            variants,
        };
        let mut ws = self.workspace.clone();
        let save_result: anyhow::Result<()> = (|| {
            match (&original, &owner) {
                (_, Some(o)) => {
                    if original.is_some()
                        && ws
                            .find_message(o)
                            .is_none_or(|m| !m.nested_enums.iter().any(|e| e.name == editable.name))
                    {
                        anyhow::bail!("未找到嵌套枚举 {proto_name}");
                    }
                    ws.upsert_nested_enum(o, editable)?;
                }
                _ => {
                    ws.upsert_top_enum(editable)?;
                }
            }
            self.persist_workspace(ws, true)
        })();
        if let Err(err) = save_result {
            if let Some(Dialog::NewEnum(d)) = self.dialog.as_mut() {
                d.error = Some(format!("{err:#}"));
            }
            cx.notify();
            return;
        }
        self.dialog = None;
        if owner.is_none() {
            self.studio_selected = Some(super::app::StudioSelection::Enum(proto_name.clone()));
        }
        self.set_toast(false, format!("已保存枚举 {proto_name}。"));
        cx.notify();
    }

    fn open_new_table_field_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewTable(d)) = self.dialog.as_ref() else {
            return;
        };
        let number = d.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1;
        let catalog = self.catalog.clone();
        let palette = self.palette;
        // The new table does not exist in the catalog yet; reference targets are existing tables.
        let form =
            cx.new(|cx| FieldForm::new(window, cx, number, true, true, catalog, palette, None));
        if let Some(Dialog::NewTable(d)) = self.dialog.as_mut() {
            d.form = Some(form.clone());
            d.error = None;
        }
        focus_form_name(&form, window, cx);
        cx.notify();
    }

    fn save_folder_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::FolderName(d)) = self.dialog.as_ref() else {
            return;
        };
        let parent = d.parent.clone();
        let old_path = d.old_path.clone();
        let name = d.name.read(cx).value().trim().to_string();
        let mut workspace = self.workspace.clone();
        let result: anyhow::Result<String> = (|| {
            let saved = if let Some(old_path) = &old_path {
                workspace.rename_folder(old_path, &name)?
            } else {
                workspace.create_folder(&parent, &name)?
            };
            self.persist_workspace(workspace, false)?;
            Ok(saved)
        })();
        match result {
            Ok(saved) => {
                self.dialog = None;
                self.folder_context_menu = None;
                if !self.sidebar.filter.is_empty() {
                    self.sidebar.filter.clear();
                    self.sidebar_filter_input
                        .update(cx, |state, cx| state.set_value("", window, cx));
                }
                self.set_toast(
                    false,
                    if old_path.is_some() {
                        format!("已重命名目录为 {saved}")
                    } else {
                        format!("已创建目录 {saved}")
                    },
                );
            }
            Err(err) => {
                if let Some(Dialog::FolderName(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn save_delete_folder(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::DeleteFolder(d)) = self.dialog.as_ref() else {
            return;
        };
        let path = d.path.clone();
        let mut workspace = self.workspace.clone();
        let result: anyhow::Result<usize> = (|| {
            let moved = workspace.delete_folder(&path)?;
            self.persist_workspace(workspace, false)?;
            Ok(moved)
        })();
        match result {
            Ok(moved) => {
                self.dialog = None;
                self.folder_context_menu = None;
                let toast = if moved > 0 {
                    format!("已删除目录 {path}，{moved} 张表已移到上一级")
                } else {
                    format!("已删除目录 {path}")
                };
                self.set_toast(false, toast);
            }
            Err(err) => {
                if let Some(Dialog::DeleteFolder(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn focus_new_table_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::NewTable(d)) = self.dialog.as_ref() {
            d.name.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(crate) fn cancel_new_table_field_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Dialog::NewTable(d)) = self.dialog.as_mut() {
            d.form = None;
            d.error = None;
        }
        self.focus_new_table_name(window, cx);
        cx.notify();
    }

    fn save_new_table_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewTable(d)) = self.dialog.as_ref() else {
            return;
        };
        let Some(form) = d.form.clone() else {
            return;
        };
        let result = form.read(cx).to_editable(&self.catalog, cx);
        let mut saved = false;
        match result {
            Ok(field) => {
                let duplicate_name = d.fields.iter().any(|f| f.name == field.name);
                let duplicate_pk = field.primary_key && d.fields.iter().any(|f| f.primary_key);
                let err = if duplicate_name {
                    Some(format!("字段名 '{}' 已存在", field.name))
                } else if duplicate_pk {
                    Some("配置表只能有一个主键字段，请先移除现有主键（如默认的 id）".to_string())
                } else {
                    None
                };
                if let Some(err) = err {
                    if let Some(Dialog::NewTable(d)) = self.dialog.as_mut() {
                        d.error = Some(err.clone());
                    }
                    form.update(cx, |f, cx| {
                        f.error = Some(err);
                        cx.notify();
                    });
                    cx.notify();
                    return;
                }
                if let Some(Dialog::NewTable(d)) = self.dialog.as_mut() {
                    d.fields.push(field);
                    d.form = None;
                    d.error = None;
                }
                saved = true;
            }
            Err(err) => {
                if let Some(Dialog::NewTable(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
            }
        }
        if saved {
            self.focus_new_table_name(window, cx);
        }
        cx.notify();
    }

    fn save_new_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewTable(d)) = self.dialog.as_ref() else {
            return;
        };
        if d.form.is_some() {
            return;
        }
        let table_name = d.name.read(cx).value().trim().to_string();
        let row_name = d.row_name.read(cx).value().trim().to_string();
        let list_field = d.list_field.read(cx).value().trim().to_string();
        let folder = normalize_folder(&d.folder.read(cx).value());
        let desc = d.desc.read(cx).value().trim().to_string();
        let fields = d.fields.clone();
        let mut error: Option<String> = None;
        let mut pk_name = String::new();
        let mut field_count = 0usize;
        let result: anyhow::Result<()> = (|| {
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
                anyhow::bail!("请至少添加一个表头字段，并指定其中的主键字段");
            }
            let pk_fields: Vec<&EditableField> = fields.iter().filter(|f| f.primary_key).collect();
            if pk_fields.is_empty() {
                anyhow::bail!("表必须有一个主键字段：请添加字段并在字段表单中开启「主键」");
            }
            if pk_fields.len() > 1 {
                anyhow::bail!("表只能有一个主键字段，请移除多余的主键标记");
            }
            let mut seen_names = std::collections::HashSet::new();
            let mut seen_numbers = std::collections::HashSet::new();
            for f in &fields {
                if !seen_names.insert(f.name.as_str()) {
                    anyhow::bail!("字段名 '{}' 重复", f.name);
                }
                if !seen_numbers.insert(f.number) {
                    anyhow::bail!("字段编号 {} 重复", f.number);
                }
            }
            let table = crate::proto_writer::EditableTable {
                name: table_name.clone(),
                desc,
                folder,
                order: None,
                list_field_name: list_field,
                row_message_name: row_name,
            };
            let mut ws = self.workspace.clone();
            field_count = fields.len();
            pk_name = pk_fields[0].name.clone();
            ws.add_table(table, fields.clone())?;
            self.persist_workspace(ws, true)
        })();
        if let Err(err) = result {
            error = Some(format!("{err:#}"));
        }
        if let Some(err) = error {
            if let Some(Dialog::NewTable(d)) = self.dialog.as_mut() {
                d.error = Some(err);
            }
            cx.notify();
            return;
        }
        self.dialog = None;
        self.overlay = None;
        let _ = self.open_table_tab(&table_name, window, cx);
        self.locate_sidebar_table(&table_name);
        self.set_toast(
            false,
            format!(
                "已创建配置表 {table_name}（{} 个字段，主键 {}）。",
                field_count, pk_name
            ),
        );
        cx.notify();
    }

    fn save_rename_table(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::RenameTable(d)) = self.dialog.as_ref() else {
            return;
        };
        let old_name = d.old_name.clone();
        let new_name = d.name.read(cx).value().trim().to_string();
        if new_name == old_name {
            self.dialog = None;
            cx.notify();
            return;
        }
        let was_active = self.active_table.as_deref() == Some(old_name.as_str());
        let mut workspace = self.workspace.clone();
        let result: anyhow::Result<()> = (|| {
            workspace.rename_table(&old_name, &new_name)?;
            self.persist_workspace_with_migration(
                workspace,
                WorkspaceDbMigration::RenameTable {
                    old_name: old_name.clone(),
                    new_name: new_name.clone(),
                },
            )
        })();
        match result {
            Ok(()) => {
                self.dialog = None;
                self.context_menu = None;
                self.grid_context_menu = None;
                if was_active {
                    self.locate_sidebar_table(&new_name);
                }
                self.set_toast(false, format!("已将 {old_name} 重命名为 {new_name}"));
            }
            Err(err) => {
                if let Some(Dialog::RenameTable(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn confirm_delete_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::DeleteTable(d)) = self.dialog.as_ref() else {
            return;
        };
        let table_name = d.table_name.clone();
        if !d.referencing_tables.is_empty() {
            return;
        }
        let mut workspace = self.workspace.clone();
        let result: anyhow::Result<()> = (|| {
            workspace.delete_table(&table_name)?;
            self.persist_workspace_with_migration(
                workspace,
                WorkspaceDbMigration::DropTable {
                    table_name: table_name.clone(),
                },
            )
        })();
        match result {
            Ok(()) => {
                self.dialog = None;
                self.context_menu = None;
                self.grid_context_menu = None;
                self.remove_table_tabs(&table_name, window, cx);
                self.set_toast(false, format!("已删除配置表 {table_name}"));
            }
            Err(err) => {
                if let Some(Dialog::DeleteTable(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn save_new_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::NewRow(d)) = self.dialog.as_ref() else {
            return;
        };
        let table_name = d.table_name.clone();
        let raw = d.pk_input.read(cx).value().trim().to_string();
        let Some(table) = self.catalog.find_table(&table_name).cloned() else {
            return;
        };
        let Some(pk_json) = row_pk_json(&table, &raw) else {
            if let Some(Dialog::NewRow(d)) = self.dialog.as_mut() {
                d.error = Some(format!(
                    "主键值 '{raw}' 不是合法的 {}",
                    table.primary_key_type.display_name()
                ));
            }
            cx.notify();
            return;
        };
        match self.insert_default_row(&table, Some(pk_json), window, cx) {
            Ok(pk) => {
                self.dialog = None;
                self.set_toast(false, format!("已新增行 #{pk}"));
            }
            Err(err) => {
                if let Some(Dialog::NewRow(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn save_add_field(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::AddField(d)) = self.dialog.as_ref() else {
            return;
        };
        let table_name = d.table_name.clone();
        let draft_mode = d.draft_mode;
        let form = d.form.clone();
        let result = form.read(cx).to_editable(&self.catalog, cx);
        let mut field = match result {
            Ok(f) => f,
            Err(err) => {
                if let Some(Dialog::AddField(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
                cx.notify();
                return;
            }
        };
        if draft_mode {
            let error = match self.schema_drafts.get_mut(&table_name) {
                Some(draft) => {
                    if draft
                        .fields
                        .iter()
                        .any(|existing| existing.name == field.name)
                    {
                        Some(format!("表 {table_name} 已存在同名字段 '{}'", field.name))
                    } else {
                        let next_number = draft.next_field_number();
                        field.number = next_number;
                        draft.fields.push(field.clone());
                        draft.error = None;
                        None
                    }
                }
                None => Some("表结构草稿不存在，请重新打开表结构页".to_string()),
            };
            if let Some(err) = error {
                if let Some(Dialog::AddField(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
            } else {
                self.dialog = None;
                self.schema_field_drag = None;
            }
            cx.notify();
            return;
        }
        let mut ws = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            ws.add_field_to_table(&table_name, field.clone())?;
            self.persist_workspace(ws, true)
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                self.set_toast(false, format!("已为 {table_name} 添加字段 {}", field.name));
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if let Some(Dialog::AddField(d)) = self.dialog.as_mut() {
                    d.error = Some(msg.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(msg);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn save_edit_field(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::EditField(d)) = self.dialog.as_ref() else {
            return;
        };
        let table_name = d.table_name.clone();
        let old_name = d.field_name.clone();
        let draft_mode = d.draft_mode;
        let form = d.form.clone();
        let updated = match form.read(cx).to_editable(&self.catalog, cx) {
            Ok(field) => field,
            Err(err) => {
                if let Some(Dialog::EditField(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
                cx.notify();
                return;
            }
        };
        let new_name = updated.name.clone();
        if draft_mode {
            let error = match self.schema_drafts.get_mut(&table_name) {
                Some(draft) => {
                    if let Some(idx) = draft.field_index(&old_name) {
                        if draft
                            .fields
                            .iter()
                            .enumerate()
                            .any(|(i, f)| i != idx && f.name == updated.name)
                        {
                            Some(format!("表 {table_name} 已存在同名字段 '{}'", updated.name))
                        } else {
                            draft.fields[idx] = updated.clone();
                            draft.error = None;
                            None
                        }
                    } else {
                        Some(format!("草稿中未找到字段 {old_name}"))
                    }
                }
                None => Some("表结构草稿不存在，请重新打开表结构页".to_string()),
            };
            if let Some(err) = error {
                if let Some(Dialog::EditField(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
            } else {
                self.dialog = None;
                self.schema_field_drag = None;
            }
            cx.notify();
            return;
        }
        let mut workspace = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            workspace.update_table_field(&table_name, &old_name, updated)?;
            self.persist_workspace_with_migration(
                workspace,
                WorkspaceDbMigration::RebuildTable {
                    table_name: table_name.clone(),
                },
            )
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                self.context_menu = None;
                self.grid_context_menu = None;
                let toast = if old_name == new_name {
                    format!("已更新字段 {table_name}.{new_name}")
                } else {
                    format!("已将字段 {old_name} 重命名为 {new_name}")
                };
                self.set_toast(false, toast);
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if let Some(Dialog::EditField(d)) = self.dialog.as_mut() {
                    d.error = Some(msg.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(msg);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn confirm_delete_field(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::DeleteField(d)) = self.dialog.as_ref() else {
            return;
        };
        let table_name = d.table_name.clone();
        let field_name = d.field_name.clone();
        let draft_mode = d.draft_mode;
        if draft_mode {
            let error = match self.schema_drafts.get_mut(&table_name) {
                Some(draft) => match draft.field_index(&field_name) {
                    Some(idx) if draft.fields[idx].primary_key => {
                        Some("主键字段不可删除".to_string())
                    }
                    Some(idx) => {
                        draft.fields.remove(idx);
                        draft.error = None;
                        None
                    }
                    None => Some(format!("草稿中未找到字段 {field_name}")),
                },
                None => Some("表结构草稿不存在，请重新打开表结构页".to_string()),
            };
            if let Some(err) = error {
                if let Some(Dialog::DeleteField(d)) = self.dialog.as_mut() {
                    d.error = Some(err);
                }
            } else {
                self.dialog = None;
                self.schema_field_drag = None;
            }
            cx.notify();
            return;
        }
        let mut workspace = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            workspace.delete_table_field(&table_name, &field_name)?;
            self.persist_workspace_with_migration(
                workspace,
                WorkspaceDbMigration::RebuildTable {
                    table_name: table_name.clone(),
                },
            )
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                self.context_menu = None;
                self.grid_context_menu = None;
                self.set_toast(false, format!("已删除字段 {table_name}.{field_name}"));
            }
            Err(err) => {
                if let Some(Dialog::DeleteField(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn save_add_object_field(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::AddObjectField(d)) = self.dialog.as_ref() else {
            return;
        };
        let object_name = d.object_name.clone();
        let form = d.form.clone();
        let result = form.read(cx).to_editable(&self.catalog, cx);
        let field = match result {
            Ok(f) => f,
            Err(err) => {
                if let Some(Dialog::AddObjectField(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
                cx.notify();
                return;
            }
        };
        let mut ws = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            ws.add_field_to_object(&object_name, field.clone())?;
            self.persist_workspace(ws, true)
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                self.set_toast(
                    false,
                    format!("已为对象 {object_name} 添加字段 {}", field.name),
                );
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if let Some(Dialog::AddObjectField(d)) = self.dialog.as_mut() {
                    d.error = Some(msg.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(msg);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn save_edit_object_field(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::EditObjectField(d)) = self.dialog.as_ref() else {
            return;
        };
        let object_path = d.object_path.clone();
        let old_name = d.field_name.clone();
        let form = d.form.clone();
        let updated = match form.read(cx).to_editable(&self.catalog, cx) {
            Ok(field) => field,
            Err(err) => {
                if let Some(Dialog::EditObjectField(d)) = self.dialog.as_mut() {
                    d.error = Some(err.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(err);
                    cx.notify();
                });
                cx.notify();
                return;
            }
        };
        let new_name = updated.name.clone();
        let mut ws = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            ws.update_object_field(&object_path, &old_name, updated.clone())?;
            self.persist_workspace(ws, true)
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                let toast = if old_name == new_name {
                    format!("已更新对象字段 {object_path}.{new_name}")
                } else {
                    format!("已将对象字段 {object_path}.{old_name} 重命名为 {new_name}")
                };
                self.set_toast(false, toast);
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if let Some(Dialog::EditObjectField(d)) = self.dialog.as_mut() {
                    d.error = Some(msg.clone());
                }
                form.update(cx, |f, cx| {
                    f.error = Some(msg);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn confirm_delete_object_field(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::DeleteObjectField(d)) = self.dialog.as_ref() else {
            return;
        };
        let object_path = d.object_path.clone();
        let field_name = d.field_name.clone();
        let mut ws = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            ws.delete_object_field(&object_path, &field_name)?;
            self.persist_workspace(ws, true)
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                self.set_toast(false, format!("已删除对象字段 {object_path}.{field_name}"));
            }
            Err(err) => {
                if let Some(Dialog::DeleteObjectField(d)) = self.dialog.as_mut() {
                    d.error = Some(format!("{err:#}"));
                }
            }
        }
        cx.notify();
    }

    fn confirm_delete_studio_type(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::DeleteStudioType(d)) = self.dialog.as_ref() else {
            return;
        };
        let kind = d.kind;
        let proto_name = d.proto_name.clone();
        let mut ws = self.workspace.clone();
        let save: anyhow::Result<()> = (|| {
            match kind {
                StudioTypeKind::Enum => ws.delete_enum(&proto_name)?,
                StudioTypeKind::Object => ws.delete_value_object(&proto_name)?,
            }
            self.persist_workspace(ws, true)
        })();
        match save {
            Ok(()) => {
                self.dialog = None;
                let kind_label = match kind {
                    StudioTypeKind::Enum => "枚举",
                    StudioTypeKind::Object => "值对象",
                };
                self.set_toast(false, format!("已删除{kind_label} {proto_name}"));
            }
            Err(err) => {
                let message = format!("无法删除：{err:#}");
                if let Some(Dialog::DeleteStudioType(d)) = self.dialog.as_mut() {
                    d.error = Some(message.clone());
                }
                self.set_toast(true, message);
            }
        }
        cx.notify();
    }
}

fn normalize_folder(raw: &str) -> String {
    crate::schema::normalize_folder_path(raw)
}

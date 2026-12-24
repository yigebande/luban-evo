//! 变量类型的统一视觉语言：分类、配色与可复用的半透明徽标。
//!
//! 所有展示字段类型的地方（网格表头、表结构、属性栏、类型库与字段表单）
//! 都从 [`TypeBadgeCategory`] 与 [`type_badge`] 取色和排版，避免同一类型在不同
//! 面板里出现不同颜色或不同的内边距。

use gpui_kit::*;

use crate::proto_writer::EditableFieldType;
use crate::schema::{FieldKind, ListItemKind};
use crate::storage::LeafKind;

use super::app::Palette;
use super::components::CODE_FONT;
use super::field_form::{FieldTypeChoice, describe_editable_type, describe_schema_type};
use super::table_view::{GridColumn, GridKind};

/// 徽标文字字号；列宽/表结构行宽计算必须引用同一常量。
pub const TYPE_BADGE_FONT_SIZE: f32 = 10.5;
/// 左右各 5px 的内边距；尺寸估算与真实渲染共用。
pub const TYPE_BADGE_PADDING_X: f32 = 5.;
/// 徽标高度统一，保证网格表头、结构页与弹窗里的基线稳定。
pub const TYPE_BADGE_HEIGHT: f32 = 18.;
const TYPE_BADGE_RADIUS: f32 = 4.;

/// 变量类型四大类。列表沿用其元素的类别（如 `list<enum Foo>` 仍为枚举紫）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeBadgeCategory {
    /// 基本变量类型（int32 / string / bool / bytes，以及其列表）。
    Scalar,
    /// 枚举类型。
    Enum,
    /// 自定义对象（值对象 / Object）。
    Object,
    /// 跨表引用。
    Reference,
}

impl TypeBadgeCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scalar => "基本类型",
            Self::Enum => "枚举",
            Self::Object => "Object",
            Self::Reference => "引用",
        }
    }

    pub fn from_choice(choice: FieldTypeChoice) -> Self {
        match choice.base() {
            FieldTypeChoice::Scalar => Self::Scalar,
            FieldTypeChoice::Enum => Self::Enum,
            FieldTypeChoice::Object => Self::Object,
            _ => Self::Reference,
        }
    }

    pub fn from_editable(field_type: &EditableFieldType) -> Self {
        match field_type {
            EditableFieldType::Scalar(_) | EditableFieldType::ListScalar(_) => Self::Scalar,
            EditableFieldType::Enum(_) | EditableFieldType::ListEnum(_) => Self::Enum,
            EditableFieldType::Object(_) | EditableFieldType::ListObject(_) => Self::Object,
            EditableFieldType::Ref { .. } | EditableFieldType::ListRef { .. } => Self::Reference,
        }
    }

    pub fn from_list_item(item: &ListItemKind) -> Self {
        match item {
            ListItemKind::Scalar(_) => Self::Scalar,
            ListItemKind::Enum(_) => Self::Enum,
            ListItemKind::Object(_) => Self::Object,
            ListItemKind::Ref(_) => Self::Reference,
        }
    }

    pub fn from_schema(kind: &FieldKind) -> Self {
        match kind {
            FieldKind::Scalar(_) => Self::Scalar,
            FieldKind::Enum(_) => Self::Enum,
            FieldKind::Object(_) => Self::Object,
            FieldKind::Ref(_) => Self::Reference,
            FieldKind::List(item) => Self::from_list_item(item),
        }
    }

    pub fn from_leaf(leaf: &LeafKind) -> Self {
        match leaf {
            LeafKind::Scalar(_) => Self::Scalar,
            LeafKind::Enum(_) => Self::Enum,
            LeafKind::Ref(_) => Self::Reference,
        }
    }

    pub fn from_grid(column: &GridColumn) -> Self {
        match &column.kind {
            GridKind::Leaf(leaf) => Self::from_leaf(leaf),
            GridKind::List(field) => match &field.kind {
                FieldKind::List(item) => Self::from_list_item(item),
                _ => Self::Scalar,
            },
        }
    }
}

/// 徽标的前景文字色与半透明底色。背景始终带 alpha，浅色主题为浅色玻璃底，
/// 暗色主题为低不透明度的同色系晕染，保证在两种画布上都克制且可读。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeBadgeColors {
    pub background: Hsla,
    pub foreground: Hsla,
}

pub fn type_badge_colors(p: &Palette, category: TypeBadgeCategory) -> TypeBadgeColors {
    let (background, foreground) = if p.dark {
        match category {
            TypeBadgeCategory::Scalar => (
                hsla(145. / 360., 0.50, 0.45, 0.20),
                hsla(145. / 360., 0.55, 0.72, 1.0),
            ),
            TypeBadgeCategory::Enum => (
                hsla(272. / 360., 0.58, 0.58, 0.22),
                hsla(272. / 360., 0.72, 0.80, 1.0),
            ),
            TypeBadgeCategory::Object => (
                hsla(214. / 360., 0.78, 0.55, 0.22),
                hsla(212. / 360., 0.85, 0.76, 1.0),
            ),
            TypeBadgeCategory::Reference => (
                hsla(28. / 360., 0.88, 0.55, 0.20),
                hsla(30. / 360., 0.90, 0.72, 1.0),
            ),
        }
    } else {
        match category {
            TypeBadgeCategory::Scalar => (
                hsla(145. / 360., 0.52, 0.88, 0.72),
                hsla(145. / 360., 0.60, 0.30, 1.0),
            ),
            TypeBadgeCategory::Enum => (
                hsla(270. / 360., 0.68, 0.91, 0.72),
                hsla(270. / 360., 0.52, 0.42, 1.0),
            ),
            TypeBadgeCategory::Object => (
                hsla(214. / 360., 0.88, 0.90, 0.72),
                hsla(216. / 360., 0.72, 0.39, 1.0),
            ),
            TypeBadgeCategory::Reference => (
                hsla(28. / 360., 0.94, 0.89, 0.76),
                hsla(24. / 360., 0.80, 0.38, 1.0),
            ),
        }
    };
    TypeBadgeColors {
        background,
        foreground,
    }
}

/// 可复用的类型徽标。调用方可继续追加 `.id()`、`.flex_none()` 等布局样式。
pub fn type_badge(label: impl Into<SharedString>, category: TypeBadgeCategory, p: &Palette) -> Div {
    let colors = type_badge_colors(p, category);
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(TYPE_BADGE_HEIGHT))
        .px(px(TYPE_BADGE_PADDING_X))
        .rounded(px(TYPE_BADGE_RADIUS))
        .bg(colors.background)
        .font_family(CODE_FONT)
        .text_size(px(TYPE_BADGE_FONT_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(colors.foreground)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(label.into())
}

/// 把可编辑字段类型（表结构草稿 / 新建表 / 对象字段）直接渲染为徽标。
pub fn editable_type_badge(field_type: &EditableFieldType, p: &Palette) -> Div {
    type_badge(
        describe_editable_type(field_type),
        TypeBadgeCategory::from_editable(field_type),
        p,
    )
}

/// 把已解析的 schema 字段类型（属性栏 / 对象库 / 表头）直接渲染为徽标。
pub fn schema_type_badge(kind: &FieldKind, p: &Palette) -> Div {
    type_badge(
        describe_schema_type(kind),
        TypeBadgeCategory::from_schema(kind),
        p,
    )
}

#[cfg(test)]
mod tests {
    use super::{TypeBadgeCategory, type_badge_colors};
    use crate::proto_writer::EditableFieldType;
    use crate::schema::{FieldKind, ListItemKind, RefSchema, ScalarType};

    #[test]
    fn categories_cover_scalars_enums_objects_refs_and_lists() {
        assert_eq!(
            TypeBadgeCategory::from_editable(&EditableFieldType::Scalar(ScalarType::Int32)),
            TypeBadgeCategory::Scalar
        );
        assert_eq!(
            TypeBadgeCategory::from_editable(&EditableFieldType::ListScalar(ScalarType::String)),
            TypeBadgeCategory::Scalar
        );
        assert_eq!(
            TypeBadgeCategory::from_editable(&EditableFieldType::Enum("Quality".into())),
            TypeBadgeCategory::Enum
        );
        assert_eq!(
            TypeBadgeCategory::from_editable(&EditableFieldType::ListEnum("Quality".into())),
            TypeBadgeCategory::Enum
        );
        assert_eq!(
            TypeBadgeCategory::from_editable(&EditableFieldType::Object("Bundle".into())),
            TypeBadgeCategory::Object
        );
        assert_eq!(
            TypeBadgeCategory::from_editable(&EditableFieldType::ListObject("Bundle".into())),
            TypeBadgeCategory::Object
        );
        let reference = EditableFieldType::Ref {
            scalar_type: ScalarType::Int32,
            target_table: "ItemTable".into(),
            target_field: "id".into(),
            filter: String::new(),
        };
        assert_eq!(
            TypeBadgeCategory::from_editable(&reference),
            TypeBadgeCategory::Reference
        );
        assert_eq!(
            TypeBadgeCategory::from_schema(&FieldKind::List(Box::new(ListItemKind::Ref(
                RefSchema {
                    scalar_type: ScalarType::Int32,
                    target_table: "ItemTable".into(),
                    target_field: "id".into(),
                    raw_filter: None,
                    filter: None,
                }
            )))),
            TypeBadgeCategory::Reference
        );
    }

    #[test]
    fn light_badges_are_pale_translucent_and_distinct() {
        let light = super::super::app::palette(false);
        let mut backgrounds = Vec::new();
        for category in [
            TypeBadgeCategory::Scalar,
            TypeBadgeCategory::Enum,
            TypeBadgeCategory::Object,
            TypeBadgeCategory::Reference,
        ] {
            let colors = type_badge_colors(&light, category);
            assert!(
                colors.background.a > 0.0 && colors.background.a < 1.0,
                "{category:?} 徽标背景必须半透明"
            );
            assert!(colors.background.l > 0.82, "浅色主题徽标底色应保持浅色");
            assert_eq!(colors.foreground.a, 1.0);
            backgrounds.push(colors.background);
        }
        for i in 0..backgrounds.len() {
            for j in (i + 1)..backgrounds.len() {
                assert!((backgrounds[i].h - backgrounds[j].h).abs() > 0.08);
            }
        }
    }
}

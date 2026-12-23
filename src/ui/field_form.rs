//! 表头字段草稿模型（与具体 UI 框架无关）：新建表、添加字段、定义值对象共用。

use crate::proto_writer::{EditableField, EditableFieldType};
use crate::schema::{ExportTarget, FieldKind, ListItemKind, ScalarType, SchemaCatalog};

use super::filter_builder::FilterDraft;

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
    /// 「添加字段」分类下拉的四个选项：基本类型 / 枚举 / 自定义对象 / 引用。
    pub const BASE_CHOICES: [Self; 4] = [Self::Scalar, Self::Enum, Self::Object, Self::Ref];

    pub fn label(self) -> &'static str {
        match self {
            Self::Scalar => "基本类型",
            Self::Enum => "枚举",
            Self::Ref => "引用",
            Self::Object => "自定义对象",
            Self::ListScalar => "列表 · 基本类型",
            Self::ListEnum => "列表 · 枚举",
            Self::ListRef => "列表 · 引用",
            Self::ListObject => "列表 · 自定义对象",
        }
    }

    pub fn is_list(self) -> bool {
        matches!(
            self,
            Self::ListScalar | Self::ListEnum | Self::ListRef | Self::ListObject
        )
    }

    /// 去掉列表包装后的四选一分类。
    pub fn base(self) -> Self {
        match self {
            Self::ListScalar | Self::Scalar => Self::Scalar,
            Self::ListEnum | Self::Enum => Self::Enum,
            Self::ListRef | Self::Ref => Self::Ref,
            Self::ListObject | Self::Object => Self::Object,
        }
    }

    /// 合并「分类 + 是否为列表」两个选择；对象内部字段不允许列表。
    pub fn with_list(self, is_list: bool) -> Self {
        match (self.base(), is_list) {
            (Self::Scalar, false) => Self::Scalar,
            (Self::Scalar, true) => Self::ListScalar,
            (Self::Enum, false) => Self::Enum,
            (Self::Enum, true) => Self::ListEnum,
            (Self::Ref, false) => Self::Ref,
            (Self::Ref, true) => Self::ListRef,
            (Self::Object, false) => Self::Object,
            _ => Self::ListObject,
        }
    }
}

/// 类型搜索的匹配等级，数值越小越靠前。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchRank {
    /// 与完整类型名或短名完全相同（忽略大小写）。
    Exact,
    /// 前缀匹配。
    Prefix,
    /// 连续子串匹配。
    Substring,
    /// 字符按顺序出现的模糊匹配（如 `iem` 命中 `ItemEnum`）。
    Fuzzy,
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut chars = needle.chars().peekable();
    for ch in haystack.chars() {
        let Some(&next) = chars.peek() else {
            return true;
        };
        if next == ch {
            chars.next();
        }
    }
    chars.peek().is_none()
}

/// 对单个候选名评分。完整路径与最后一段短名都参与比较，输入大小写不敏感。
pub fn match_rank(candidate: &str, query: &str) -> Option<MatchRank> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(MatchRank::Substring);
    }
    let full = candidate.to_lowercase();
    let short = full.rsplit('.').next().unwrap_or(&full);
    let mut best: Option<MatchRank> = None;
    for hay in [full.as_str(), short] {
        let rank = if hay == query {
            MatchRank::Exact
        } else if hay.starts_with(&query) {
            MatchRank::Prefix
        } else if hay.contains(&query) {
            MatchRank::Substring
        } else if is_subsequence(&query, hay) {
            MatchRank::Fuzzy
        } else {
            continue;
        };
        if best.is_none_or(|current| rank < current) {
            best = Some(rank);
        }
    }
    best
}

/// 类型搜索排序：精准匹配置顶，其次前缀、子串、模糊；同档保持目录中的声明顺序。
pub fn ranked_type_matches<'a>(candidates: &[&'a str], query: &str) -> Vec<&'a str> {
    let mut scored: Vec<(MatchRank, usize, &'a str)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, name)| match_rank(name, query).map(|rank| (rank, index, *name)))
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, name)| name).collect()
}

/// 字段草稿：在真正写入 proto 前允许用户反复调整（不会污染真实表头）。
#[derive(Debug, Clone)]
pub struct FieldDraft {
    pub number: u32,
    pub name: String,
    pub type_choice: FieldTypeChoice,
    pub scalar: ScalarType,
    pub enum_type: String,
    pub ref_table: String,
    pub ref_field: String,
    pub ref_scalar: ScalarType,
    pub filter: FilterDraft,
    /// 原始过滤表达式与解析后的子句快照；用户没改条件时原样写回，避免有损重写。
    pub original_filter: Option<(String, FilterDraft)>,
    pub object_name: String,
    pub export: ExportTarget,
    pub desc: String,
    pub index: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub auto_increment_start: i64,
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
            original_filter: None,
            object_name: String::new(),
            export: ExportTarget::Both,
            desc: String::new(),
            index: false,
            primary_key: false,
            auto_increment: false,
            auto_increment_start: 1,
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
        draft.auto_increment_start = field.auto_increment_start.unwrap_or(1);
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
                if !filter.trim().is_empty() {
                    draft.original_filter = Some((filter.clone(), draft.filter.clone()));
                }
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
                if !filter.trim().is_empty() {
                    draft.original_filter = Some((filter.clone(), draft.filter.clone()));
                }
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
        self.normalize_excluding(catalog, None);
    }

    /// 与 `normalize` 相同，但引用目标表会自动避开 `exclude_table`（防止默认指向当前源表引发自引用）。
    pub fn normalize_excluding(&mut self, catalog: &SchemaCatalog, exclude_table: Option<&str>) {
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
                let ref_invalid = catalog.find_table(&self.ref_table).is_none()
                    || exclude_table.is_some_and(|src| src == self.ref_table);
                if ref_invalid {
                    self.ref_table = catalog
                        .tables
                        .iter()
                        .find(|t| exclude_table != Some(t.name.as_str()))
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
            FieldTypeChoice::Object | FieldTypeChoice::ListObject
                if !catalog.all_object_types().iter().any(|object| {
                    catalog.relative_type_name(&object.full_name) == self.object_name
                }) =>
            {
                self.object_name = catalog
                    .all_object_types()
                    .first()
                    .map(|object| catalog.relative_type_name(&object.full_name).to_string())
                    .unwrap_or_default();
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

    /// 将草稿转为可写入 proto 的 `EditableField`（兼容旧调用：allow_list 跟随 allow_pk）。
    pub fn to_editable(
        &self,
        allow_pk: bool,
        catalog: &SchemaCatalog,
    ) -> Result<EditableField, String> {
        self.to_editable_for_scope(allow_pk, allow_pk, catalog)
    }

    /// 将草稿转为可写入 proto 的 `EditableField`，分别控制是否允许主键与列表类型。
    /// - 新建表字段：`allow_pk = true, allow_list = true`
    /// - 已有表追加字段：`allow_pk = false, allow_list = true`
    /// - 值对象字段：`allow_pk = false, allow_list = false`
    pub fn to_editable_for_scope(
        &self,
        allow_pk: bool,
        allow_list: bool,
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
                    return Err(
                        "尚未选择枚举。请先在「对象/枚举库」定义枚举，再回到这里选择。".into(),
                    );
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

        if !allow_list && draft.type_choice.is_list() {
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
        let auto_increment_start = if auto_increment {
            if draft.auto_increment_start < 1 {
                return Err("自增起点必须大于 0".into());
            }
            if draft.auto_increment_start > 1 {
                Some(draft.auto_increment_start)
            } else {
                None
            }
        } else {
            None
        };

        if draft.number == 0 {
            return Err("字段编号无效（必须为正整数）".into());
        }

        Ok(EditableField {
            name: draft.name,
            number: draft.number,
            primary_key,
            auto_increment,
            auto_increment_start,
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
        let expr = match &self.original_filter {
            Some((raw, parsed)) if parsed == &self.filter => raw.trim().to_string(),
            _ => self.filter.to_filter_expr(target),
        };
        Ok((
            target.name.clone(),
            target.primary_key_field.clone(),
            expr.trim().to_string(),
        ))
    }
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
            if let Some(raw) = r.raw_filter.as_ref()
                && !raw.trim().is_empty()
            {
                s.push_str(&format!("  WHERE {}", raw.trim()));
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
                if let Some(raw) = r.raw_filter.as_ref()
                    && !raw.trim().is_empty()
                {
                    s.push_str(&format!("  WHERE {}", raw.trim()));
                }
                s
            }
            ListItemKind::Object(obj) => format!("list<object {}>", obj.name),
        },
    }
}

pub fn default_scalar_json(st: ScalarType) -> serde_json::Value {
    use serde_json::Value as JsonValue;
    match st {
        ScalarType::Int32 | ScalarType::Int64 | ScalarType::Uint32 | ScalarType::Uint64 => {
            JsonValue::from(0)
        }
        ScalarType::Float | ScalarType::Double => JsonValue::from(0.0),
        ScalarType::Bool => JsonValue::Bool(false),
        ScalarType::String => JsonValue::String(String::new()),
        ScalarType::Bytes => JsonValue::Array(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::{FieldTypeChoice, MatchRank, match_rank, ranked_type_matches};

    #[test]
    fn exact_matches_rank_above_prefix_substring_and_fuzzy() {
        let candidates = ["Item.ItemEnum", "ItemEnumExtra", "ItemEnum", "Foo.ItemEnum"];
        let ranked = ranked_type_matches(&candidates, "ItemEnum");
        // 短名 / 全名完全相同的三个候选在最上面（保持声明顺序），前缀匹配居后。
        assert_eq!(ranked[0], "Item.ItemEnum");
        assert_eq!(ranked[1], "ItemEnum");
        assert_eq!(ranked[2], "Foo.ItemEnum");
        assert_eq!(ranked[3], "ItemEnumExtra");
        assert_eq!(
            match_rank("Item.ItemEnum", "itemenum"),
            Some(MatchRank::Exact)
        );
        assert_eq!(
            match_rank("ItemEnumExtra", "ItemEnum"),
            Some(MatchRank::Prefix)
        );
        assert_eq!(match_rank("Quality", "ali"), Some(MatchRank::Substring));
        assert_eq!(match_rank("ItemEnum", "iem"), Some(MatchRank::Fuzzy));
        assert_eq!(match_rank("Quality", "zzz"), None);
    }

    #[test]
    fn empty_query_keeps_declaration_order_and_matching_is_case_insensitive() {
        let candidates = ["Quality", "Item.ItemEnum", "Currency"];
        assert_eq!(ranked_type_matches(&candidates, "   "), candidates.to_vec());
        let ranked = ranked_type_matches(&candidates, "QUA");
        assert_eq!(ranked, vec!["Quality"]);
        assert_eq!(match_rank("Item.ItemEnum", ""), Some(MatchRank::Substring));
    }

    #[test]
    fn base_and_list_addons_combine_without_losing_the_kind() {
        for base in FieldTypeChoice::BASE_CHOICES {
            assert_eq!(base.base(), base);
            assert!(!base.is_list());
            assert_eq!(base.with_list(false), base);
            let listed = base.with_list(true);
            assert!(listed.is_list());
            assert_eq!(listed.base(), base);
            assert_eq!(listed.with_list(false), base);
        }
        assert_eq!(
            FieldTypeChoice::BASE_CHOICES.map(|c| c.label()),
            ["基本类型", "枚举", "自定义对象", "引用"]
        );
    }
}

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use prost::Message;
use prost_reflect::{
    DescriptorPool, DynamicMessage, EnumDescriptor, ExtensionDescriptor, FieldDescriptor, Kind,
    MessageDescriptor, Value,
};
use prost_types::FileDescriptorSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalarType {
    Int32,
    Int64,
    Uint32,
    Uint64,
    Float,
    Double,
    Bool,
    String,
    Bytes,
}

impl ScalarType {
    pub fn from_reflect_kind(kind: &Kind) -> Option<Self> {
        match kind {
            Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 => Some(Self::Int32),
            Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 => Some(Self::Int64),
            Kind::Uint32 | Kind::Fixed32 => Some(Self::Uint32),
            Kind::Uint64 | Kind::Fixed64 => Some(Self::Uint64),
            Kind::Float => Some(Self::Float),
            Kind::Double => Some(Self::Double),
            Kind::Bool => Some(Self::Bool),
            Kind::String => Some(Self::String),
            Kind::Bytes => Some(Self::Bytes),
            _ => None,
        }
    }

    pub fn sql_type(&self) -> &'static str {
        match self {
            Self::Int32 | Self::Int64 | Self::Uint32 | Self::Uint64 | Self::Bool => "INTEGER",
            Self::Float | Self::Double => "REAL",
            Self::String => "TEXT",
            Self::Bytes => "BLOB",
        }
    }

    pub fn rust_type(&self) -> &'static str {
        match self {
            Self::Int32 => "i32",
            Self::Int64 => "i64",
            Self::Uint32 => "u32",
            Self::Uint64 => "u64",
            Self::Float => "f32",
            Self::Double => "f64",
            Self::Bool => "bool",
            Self::String => "String",
            Self::Bytes => "Vec<u8>",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Int32 => "int32",
            Self::Int64 => "int64",
            Self::Uint32 => "uint32",
            Self::Uint64 => "uint64",
            Self::Float => "float",
            Self::Double => "double",
            Self::Bool => "bool",
            Self::String => "string",
            Self::Bytes => "bytes",
        }
    }

    pub fn is_pk_capable(&self) -> bool {
        matches!(
            self,
            Self::Int32 | Self::Int64 | Self::Uint32 | Self::Uint64 | Self::String
        )
    }

    pub fn is_integer(&self) -> bool {
        matches!(
            self,
            Self::Int32 | Self::Int64 | Self::Uint32 | Self::Uint64
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FilterValue {
    Int(i64),
    Text(String),
}

impl FilterValue {
    pub fn display(&self) -> String {
        match self {
            Self::Int(v) => v.to_string(),
            Self::Text(s) => format!("'{s}'"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct EnumSchema {
    pub name: String,
    pub full_name: String,
    pub variants: Vec<(String, i32)>,
}

impl EnumSchema {
    pub fn from_descriptor(desc: &EnumDescriptor) -> Self {
        let variants = desc
            .values()
            .map(|v| (v.name().to_string(), v.number()))
            .collect();
        Self {
            name: desc.name().to_string(),
            full_name: desc.full_name().to_string(),
            variants,
        }
    }

    pub fn resolve_json(&self, val: &serde_json::Value) -> Result<i32> {
        match val {
            serde_json::Value::String(s) => self
                .variants
                .iter()
                .find(|(name, _)| name == s)
                .map(|(_, num)| *num)
                .ok_or_else(|| {
                    anyhow!(
                        "枚举 {} 不存在值 '{}'，合法值: {:?}",
                        self.full_name,
                        s,
                        self.variants.iter().map(|(n, _)| n).collect::<Vec<_>>()
                    )
                }),
            serde_json::Value::Number(n) => {
                let num = n
                    .as_i64()
                    .ok_or_else(|| anyhow!("枚举 {} 需要整数值", self.full_name))?
                    as i32;
                if self.has_number(num) {
                    Ok(num)
                } else {
                    bail!("枚举 {} 不存在数值 {}", self.full_name, num);
                }
            }
            _ => bail!("枚举 {} 期望字符串或整数，实际为 {}", self.full_name, val),
        }
    }

    pub fn resolve_str(&self, raw: &str) -> Result<i32> {
        if let Some((_, num)) = self.variants.iter().find(|(name, _)| name == raw) {
            return Ok(*num);
        }
        if let Ok(num) = raw.parse::<i32>() {
            if self.has_number(num) {
                return Ok(num);
            }
        }
        bail!(
            "枚举 {} 无法解析过滤值 '{}'，合法值: {:?}",
            self.full_name,
            raw,
            self.variants.iter().map(|(n, _)| n).collect::<Vec<_>>()
        )
    }

    pub fn has_number(&self, number: i32) -> bool {
        self.variants.iter().any(|(_, n)| *n == number)
    }

    pub fn name_of(&self, number: i32) -> Option<&str> {
        self.variants
            .iter()
            .find(|(_, n)| *n == number)
            .map(|(name, _)| name.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct RefFilter {
    pub column: String,
    pub raw_expr: String,
    pub expected: FilterValue,
    pub display_value: String,
}

#[derive(Debug, Clone)]
pub struct RefSchema {
    pub scalar_type: ScalarType,
    pub target_table: String,
    pub target_field: String,
    pub raw_filter: Option<String>,
    pub filter: Option<RefFilter>,
}

#[derive(Debug, Clone)]
pub struct ObjectSchema {
    pub name: String,
    pub full_name: String,
    pub fields: Vec<FieldSchema>,
}

#[derive(Debug, Clone)]
pub enum ListItemKind {
    Scalar(ScalarType),
    Enum(EnumSchema),
    Ref(RefSchema),
    Object(ObjectSchema),
}

#[derive(Debug, Clone)]
pub enum FieldKind {
    Scalar(ScalarType),
    Enum(EnumSchema),
    Ref(RefSchema),
    Object(ObjectSchema),
    List(Box<ListItemKind>),
}

#[derive(Debug, Clone)]
pub struct FieldSchema {
    pub name: String,
    pub number: u32,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub index: bool,
    pub desc: String,
    pub kind: FieldKind,
}

#[derive(Debug, Clone)]
pub struct TableSchema {
    pub name: String,
    pub desc: String,
    pub list_field_name: String,
    pub row_message_name: String,
    pub row_full_name: String,
    pub table_full_name: String,
    pub primary_key_field: String,
    pub primary_key_type: ScalarType,
    pub primary_key_auto_increment: bool,
    pub fields: Vec<FieldSchema>,
}

impl TableSchema {
    pub fn find_field(&self, name: &str) -> Option<&FieldSchema> {
        self.fields.iter().find(|f| f.name == name)
    }
}

#[derive(Debug, Clone)]
pub struct SchemaCatalog {
    pub package: String,
    pub tables: Vec<TableSchema>,
    pub fds: FileDescriptorSet,
    pub pool: DescriptorPool,
}

impl SchemaCatalog {
    pub fn load(proto_dir: &Path, tables_proto: &str) -> Result<Self> {
        let tables_path = proto_dir.join(tables_proto);
        if !tables_path.exists() {
            bail!("找不到表定义文件: {}", tables_path.display());
        }

        let mut compiler = protox::Compiler::new([proto_dir])
            .with_context(|| format!("初始化 protox 编译器失败: {}", proto_dir.display()))?;
        compiler.include_imports(true);
        compiler
            .open_file(tables_proto)
            .with_context(|| format!("编译 proto 文件失败: {}", tables_path.display()))?;
        let fds_bytes = compiler.encode_file_descriptor_set();

        let fds = FileDescriptorSet::decode(fds_bytes.as_slice())
            .context("解码 FileDescriptorSet 失败")?;
        let pool = DescriptorPool::decode(fds_bytes.as_slice())
            .context("构建 Protobuf DescriptorPool 失败")?;

        let tables_file = pool
            .files()
            .find(|f| f.name() == tables_proto || f.name().ends_with(&format!("/{tables_proto}")))
            .ok_or_else(|| anyhow!("在编译结果中未找到 {tables_proto}"))?;

        let package = tables_file.package_name().to_string();
        let field_ext = pool.get_extension_by_name("luban_evo.field");
        let table_ext = pool.get_extension_by_name("luban_evo.table");

        // 第一步：收集 tables.proto 中的所有表定义以及对应的行消息全名
        let mut raw_tables = Vec::new();
        let mut table_row_full_names = HashSet::new();

        for msg in tables_file.messages() {
            let fields: Vec<FieldDescriptor> = msg.fields().collect();
            if fields.len() != 1 {
                bail!(
                    "配置表 {} 必须且只能包含一个 repeated 字段，当前有 {} 个字段",
                    msg.name(),
                    fields.len()
                );
            }
            let list_field = &fields[0];
            if !list_field.is_list() {
                bail!(
                    "配置表 {} 的唯一字段 '{}' 必须是 repeated 列表",
                    msg.name(),
                    list_field.name()
                );
            }
            let row_desc = match list_field.kind() {
                Kind::Message(m) => m,
                other => bail!(
                    "配置表 {} 的 repeated 字段 '{}' 元素必须是 message，当前为 {:?}",
                    msg.name(),
                    list_field.name(),
                    other
                ),
            };
            if !table_row_full_names.insert(row_desc.full_name().to_string()) {
                bail!(
                    "行结构 {} 被多个配置表重复使用，每张表应有独立的行消息",
                    row_desc.full_name()
                );
            }
            let table_desc = extract_table_desc(&msg, table_ext.as_ref());
            raw_tables.push((msg, list_field.name().to_string(), row_desc, table_desc));
        }

        if raw_tables.is_empty() {
            bail!("{tables_proto} 中至少需要定义一个配置表");
        }

        // 第二步：将每张表的行消息解析为表头对象树
        let mut tables = Vec::with_capacity(raw_tables.len());
        for (table_msg, list_field_name, row_desc, table_desc) in raw_tables {
            let mut visiting = HashSet::new();
            visiting.insert(row_desc.full_name().to_string());
            let mut parsed_fields = parse_message_fields(
                &row_desc,
                field_ext.as_ref(),
                &table_row_full_names,
                &mut visiting,
                true,
            )?;

            // 确定主键字段：显式 primary_key: true > 名为 "id" 的非引用字段 > 第一个非引用标量字段
            let explicit_pks: Vec<usize> = parsed_fields
                .iter()
                .enumerate()
                .filter(|(_, f)| f.primary_key)
                .map(|(i, _)| i)
                .collect();

            let pk_idx = match explicit_pks.len() {
                1 => explicit_pks[0],
                0 => parsed_fields
                    .iter()
                    .position(|f| f.name == "id" && matches!(f.kind, FieldKind::Scalar(_)))
                    .or_else(|| {
                        parsed_fields
                            .iter()
                            .position(|f| matches!(f.kind, FieldKind::Scalar(_)))
                    })
                    .ok_or_else(|| {
                        anyhow!(
                            "配置表 {} 的行结构 {} 缺少可用的独立主键字段（每张表必须有非外键的自有主键）",
                            table_msg.name(),
                            row_desc.name()
                        )
                    })?,
                _ => bail!(
                    "配置表 {} 的行结构 {} 标记了多个 primary_key，当前仅支持单主键",
                    table_msg.name(),
                    row_desc.name()
                ),
            };

            parsed_fields[pk_idx].primary_key = true;

            // 全局禁止非主键字段开启 auto_increment
            for (i, f) in parsed_fields.iter().enumerate() {
                if i != pk_idx && f.auto_increment {
                    bail!(
                        "配置表 {} 的非主键字段 '{}' 不能启用 auto_increment（仅主键字段支持自增）",
                        table_msg.name(),
                        f.name
                    );
                }
            }

            let pk_field = &parsed_fields[pk_idx];
            let pk_type = match &pk_field.kind {
                FieldKind::Scalar(st) => {
                    if !st.is_pk_capable() {
                        bail!(
                            "配置表 {} 的主键字段 '{}' 类型 {:?} 不能作为主键（仅支持整数或字符串）",
                            table_msg.name(),
                            pk_field.name,
                            st
                        );
                    }
                    if pk_field.auto_increment && !st.is_integer() {
                        bail!(
                            "配置表 {} 的自增主键字段 '{}' 必须是整数类型，当前为 {:?}",
                            table_msg.name(),
                            pk_field.name,
                            st
                        );
                    }
                    *st
                }
                FieldKind::Ref(r) => bail!(
                    "配置表 {} 的主键字段 '{}' 不能同时声明为外键引用（ref -> {}.{}）！每张表必须拥有独立的自有主键，不能复用所关联表的主键",
                    table_msg.name(),
                    pk_field.name,
                    r.target_table,
                    r.target_field
                ),
                _ => bail!(
                    "配置表 {} 的主键字段 '{}' 必须是基本标量字段，不能是对象/枚举/列表",
                    table_msg.name(),
                    pk_field.name
                ),
            };

            tables.push(TableSchema {
                name: table_msg.name().to_string(),
                desc: table_desc,
                list_field_name,
                row_message_name: row_desc.name().to_string(),
                row_full_name: row_desc.full_name().to_string(),
                table_full_name: table_msg.full_name().to_string(),
                primary_key_field: pk_field.name.clone(),
                primary_key_type: pk_type,
                primary_key_auto_increment: pk_field.auto_increment,
                fields: parsed_fields,
            });
        }

        // 第三步：校验所有外键引用（存在性、类型匹配、一层引用限制、过滤条件解析）以及拓扑排序防循环引用
        validate_and_resolve_refs(&mut tables)?;
        let ordered_tables = topological_sort_tables(tables)?;

        Ok(Self {
            package,
            tables: ordered_tables,
            fds,
            pool,
        })
    }

    pub fn find_table(&self, name: &str) -> Option<&TableSchema> {
        self.tables.iter().find(|t| t.name == name)
    }

    pub fn print_tree(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Package: {} ({} tables, topological order)\n",
            self.package,
            self.tables.len()
        ));
        for table in &self.tables {
            let pk_label = if table.primary_key_auto_increment {
                format!("{} AUTO_INCREMENT", table.primary_key_field)
            } else {
                table.primary_key_field.clone()
            };
            out.push_str(&format!(
                "\n[Table] {} (row: {}, pk: {})",
                table.name, table.row_message_name, pk_label
            ));
            if !table.desc.is_empty() {
                out.push_str(&format!("  -- {}", table.desc));
            }
            out.push('\n');
            for f in &table.fields {
                format_field_tree(&mut out, f, 1);
            }
        }
        out
    }
}

fn format_field_tree(out: &mut String, field: &FieldSchema, depth: usize) {
    let indent = "  ".repeat(depth);
    let mut tags = Vec::new();
    if field.primary_key {
        tags.push("PK".to_string());
    }
    if field.auto_increment {
        tags.push("AUTO_INCREMENT".to_string());
    }
    if field.index {
        tags.push("INDEX".to_string());
    }
    let tag_str = if tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", tags.join(", "))
    };
    let desc_str = if field.desc.is_empty() {
        String::new()
    } else {
        format!("  // {}", field.desc)
    };

    match &field.kind {
        FieldKind::Scalar(st) => {
            out.push_str(&format!(
                "{}- {}: {}{}{}\n",
                indent,
                field.name,
                st.display_name(),
                tag_str,
                desc_str
            ));
        }
        FieldKind::Enum(en) => {
            out.push_str(&format!(
                "{}- {}: enum {}{}{}\n",
                indent, field.name, en.name, tag_str, desc_str
            ));
        }
        FieldKind::Ref(r) => {
            let filter_str = r
                .filter
                .as_ref()
                .map(|f| format!(" WHERE {}", f.raw_expr))
                .unwrap_or_default();
            out.push_str(&format!(
                "{}- {}: {} -> {}.{}{}{}{}\n",
                indent,
                field.name,
                r.scalar_type.display_name(),
                r.target_table,
                r.target_field,
                filter_str,
                tag_str,
                desc_str
            ));
        }
        FieldKind::Object(obj) => {
            out.push_str(&format!(
                "{}- {}: object {}{}{}\n",
                indent, field.name, obj.name, tag_str, desc_str
            ));
            for sub in &obj.fields {
                format_field_tree(out, sub, depth + 1);
            }
        }
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Scalar(st) => {
                out.push_str(&format!(
                    "{}- {}: list<{}>{}{}\n",
                    indent,
                    field.name,
                    st.display_name(),
                    tag_str,
                    desc_str
                ));
            }
            ListItemKind::Enum(en) => {
                out.push_str(&format!(
                    "{}- {}: list<enum {}>{}{}\n",
                    indent, field.name, en.name, tag_str, desc_str
                ));
            }
            ListItemKind::Ref(r) => {
                let filter_str = r
                    .filter
                    .as_ref()
                    .map(|f| format!(" WHERE {}", f.raw_expr))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "{}- {}: list<{} -> {}.{}{}>{}{}\n",
                    indent,
                    field.name,
                    r.scalar_type.display_name(),
                    r.target_table,
                    r.target_field,
                    filter_str,
                    tag_str,
                    desc_str
                ));
            }
            ListItemKind::Object(obj) => {
                out.push_str(&format!(
                    "{}- {}: list<object {}>{}{}\n",
                    indent, field.name, obj.name, tag_str, desc_str
                ));
                for sub in &obj.fields {
                    format_field_tree(out, sub, depth + 1);
                }
            }
        },
    }
}

struct ParsedFieldMeta {
    primary_key: bool,
    auto_increment: bool,
    index: bool,
    desc: String,
    ref_opt: Option<(String, String, Option<String>)>,
}

fn extract_table_desc(msg: &MessageDescriptor, ext: Option<&ExtensionDescriptor>) -> String {
    let Some(ext) = ext else {
        return String::new();
    };
    let opts = msg.options();
    if !opts.has_extension(ext) {
        return String::new();
    }
    match opts.get_extension(ext).as_ref() {
        Value::Message(m) => get_string_field(m, "desc").unwrap_or_default(),
        _ => String::new(),
    }
}

fn extract_field_meta(field: &FieldDescriptor, ext: Option<&ExtensionDescriptor>) -> ParsedFieldMeta {
    let mut meta = ParsedFieldMeta {
        primary_key: false,
        auto_increment: false,
        index: false,
        desc: String::new(),
        ref_opt: None,
    };
    let Some(ext) = ext else {
        return meta;
    };
    let opts = field.options();
    if !opts.has_extension(ext) {
        return meta;
    }
    if let Value::Message(m) = opts.get_extension(ext).as_ref() {
        meta.primary_key = get_bool_field(m, "primary_key").unwrap_or(false);
        meta.auto_increment = get_bool_field(m, "auto_increment").unwrap_or(false);
        meta.index = get_bool_field(m, "index").unwrap_or(false);
        meta.desc = get_string_field(m, "desc").unwrap_or_default();
        if m.has_field_by_name("ref") {
            if let Some(val) = m.get_field_by_name("ref") {
                if let Value::Message(ref_msg) = val.as_ref() {
                    let table = get_string_field(ref_msg, "table").unwrap_or_default();
                    let target_field = get_string_field(ref_msg, "field")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "id".to_string());
                    let filter = get_string_field(ref_msg, "filter").filter(|s| !s.is_empty());
                    if !table.is_empty() {
                        meta.ref_opt = Some((table, target_field, filter));
                    }
                }
            }
        }
    }
    meta
}

fn get_string_field(msg: &DynamicMessage, name: &str) -> Option<String> {
    msg.get_field_by_name(name).and_then(|v| match v.as_ref() {
        Value::String(s) => Some(s.clone()),
        _ => None,
    })
}

fn get_bool_field(msg: &DynamicMessage, name: &str) -> Option<bool> {
    msg.get_field_by_name(name).and_then(|v| match v.as_ref() {
        Value::Bool(b) => Some(*b),
        _ => None,
    })
}

fn parse_message_fields(
    msg: &MessageDescriptor,
    field_ext: Option<&ExtensionDescriptor>,
    table_row_full_names: &HashSet<String>,
    visiting: &mut HashSet<String>,
    allow_list: bool,
) -> Result<Vec<FieldSchema>> {
    let mut result = Vec::new();

    for f in msg.fields() {
        if f.is_map() {
            bail!(
                "消息 {} 的字段 '{}' 使用了 map 容器；根据表头设计约定，当前仅支持 list（repeated），不支持 map",
                msg.full_name(),
                f.name()
            );
        }

        let meta = extract_field_meta(&f, field_ext);

        if !allow_list && (meta.primary_key || meta.auto_increment) {
            bail!(
                "嵌套值对象 {} 的字段 '{}' 不能声明 primary_key 或 auto_increment（仅配置表顶层行可声明主键）",
                msg.full_name(),
                f.name()
            );
        }

        if f.is_list() {
            if !allow_list {
                bail!(
                    "消息 {} 的字段 '{}' 为嵌套列表；当前 demo 仅支持表根层级的 repeated 列表",
                    msg.full_name(),
                    f.name()
                );
            }
            if meta.primary_key || meta.auto_increment {
                bail!(
                    "消息 {} 的列表字段 '{}' 不能作为主键或自增字段",
                    msg.full_name(),
                    f.name()
                );
            }
            let item_kind = match f.kind() {
                Kind::Message(sub) => {
                    if meta.ref_opt.is_some() {
                        bail!(
                            "消息 {} 的字段 '{}' 是 message 列表，不能直接标注 ref（请用标量 ID 字段或值对象中的 ID 字段声明引用）",
                            msg.full_name(),
                            f.name()
                        );
                    }
                    let obj = parse_nested_object(&sub, field_ext, table_row_full_names, visiting)?;
                    ListItemKind::Object(obj)
                }
                Kind::Enum(en) => {
                    if meta.ref_opt.is_some() {
                        bail!(
                            "消息 {} 的枚举列表字段 '{}' 不能声明表外键引用",
                            msg.full_name(),
                            f.name()
                        );
                    }
                    ListItemKind::Enum(EnumSchema::from_descriptor(&en))
                }
                other => {
                    let st = ScalarType::from_reflect_kind(&other).ok_or_else(|| {
                        anyhow!("不支持的字段类型: {}.{} ({:?})", msg.full_name(), f.name(), other)
                    })?;
                    if let Some((target_table, target_field, raw_filter)) = meta.ref_opt {
                        ListItemKind::Ref(RefSchema {
                            scalar_type: st,
                            target_table,
                            target_field,
                            raw_filter,
                            filter: None,
                        })
                    } else {
                        ListItemKind::Scalar(st)
                    }
                }
            };

            result.push(FieldSchema {
                name: f.name().to_string(),
                number: f.number(),
                primary_key: false,
                auto_increment: false,
                index: meta.index,
                desc: meta.desc,
                kind: FieldKind::List(Box::new(item_kind)),
            });
            continue;
        }

        let kind = match f.kind() {
            Kind::Message(sub) => {
                if meta.ref_opt.is_some() {
                    bail!(
                        "消息 {} 的嵌套对象字段 '{}' 不能直接声明 ref（引用应作用于标量外键字段）",
                        msg.full_name(),
                        f.name()
                    );
                }
                let obj = parse_nested_object(&sub, field_ext, table_row_full_names, visiting)?;
                FieldKind::Object(obj)
            }
            Kind::Enum(en) => {
                if meta.ref_opt.is_some() {
                    bail!(
                        "消息 {} 的枚举字段 '{}' 不能声明表外键引用",
                        msg.full_name(),
                        f.name()
                    );
                }
                FieldKind::Enum(EnumSchema::from_descriptor(&en))
            }
            other => {
                let st = ScalarType::from_reflect_kind(&other).ok_or_else(|| {
                    anyhow!("不支持的字段类型: {}.{} ({:?})", msg.full_name(), f.name(), other)
                })?;
                if let Some((target_table, target_field, raw_filter)) = meta.ref_opt {
                    FieldKind::Ref(RefSchema {
                        scalar_type: st,
                        target_table,
                        target_field,
                        raw_filter,
                        filter: None,
                    })
                } else {
                    FieldKind::Scalar(st)
                }
            }
        };

        result.push(FieldSchema {
            name: f.name().to_string(),
            number: f.number(),
            primary_key: meta.primary_key,
            auto_increment: meta.auto_increment,
            index: meta.index,
            desc: meta.desc,
            kind,
        });
    }

    Ok(result)
}

fn parse_nested_object(
    sub: &MessageDescriptor,
    field_ext: Option<&ExtensionDescriptor>,
    table_row_full_names: &HashSet<String>,
    visiting: &mut HashSet<String>,
) -> Result<ObjectSchema> {
    let full_name = sub.full_name().to_string();
    if table_row_full_names.contains(&full_name) {
        bail!(
            "禁止将独立配置表行类型 '{}' 直接嵌入其他对象中！请改用标量外键字段 + [(luban_evo.field).ref] 引用对应配置表，避免数据冗余和霰弹枪式修改",
            full_name
        );
    }
    if !visiting.insert(full_name.clone()) {
        bail!("检测到值对象 '{}' 存在循环嵌套，表头对象树必须为有向无环树", full_name);
    }
    let fields = parse_message_fields(sub, field_ext, table_row_full_names, visiting, false)?;
    visiting.remove(&full_name);

    Ok(ObjectSchema {
        name: sub.name().to_string(),
        full_name,
        fields,
    })
}

fn validate_and_resolve_refs(tables: &mut [TableSchema]) -> Result<()> {
    // 快照所有表的元数据，供跨表校验使用
    let table_map: HashMap<String, TableSchema> = tables
        .iter()
        .map(|t| (t.name.clone(), t.clone()))
        .collect();

    for table in tables.iter_mut() {
        let table_name = table.name.clone();
        for field in &mut table.fields {
            validate_field_refs(&table_name, field, &table_map)?;
        }
    }

    Ok(())
}

fn validate_field_refs(
    source_table: &str,
    field: &mut FieldSchema,
    table_map: &HashMap<String, TableSchema>,
) -> Result<()> {
    match &mut field.kind {
        FieldKind::Ref(r) => resolve_single_ref(source_table, &field.name, r, table_map),
        FieldKind::Object(obj) => {
            for sub in &mut obj.fields {
                validate_field_refs(source_table, sub, table_map)?;
            }
            Ok(())
        }
        FieldKind::List(item) => match item.as_mut() {
            ListItemKind::Ref(r) => resolve_single_ref(source_table, &field.name, r, table_map),
            ListItemKind::Object(obj) => {
                for sub in &mut obj.fields {
                    validate_field_refs(source_table, sub, table_map)?;
                }
                Ok(())
            }
            ListItemKind::Scalar(_) | ListItemKind::Enum(_) => Ok(()),
        },
        FieldKind::Scalar(_) | FieldKind::Enum(_) => Ok(()),
    }
}

fn resolve_single_ref(
    source_table: &str,
    source_field: &str,
    r: &mut RefSchema,
    table_map: &HashMap<String, TableSchema>,
) -> Result<()> {
    if r.target_table == source_table {
        bail!(
            "{}.{} 不能引用自身所在的表 {}（禁止自引用/循环引用）",
            source_table,
            source_field,
            source_table
        );
    }

    let target_table = table_map.get(&r.target_table).ok_or_else(|| {
        anyhow!(
            "{}.{} 引用的目标表 '{}' 不存在",
            source_table,
            source_field,
            r.target_table
        )
    })?;

    let target_field = target_table.find_field(&r.target_field).ok_or_else(|| {
        anyhow!(
            "{}.{} 引用的目标字段 '{}.{}' 不存在",
            source_table,
            source_field,
            r.target_table,
            r.target_field
        )
    })?;

    // 关键规则：引用层数最大为一层，不可嵌套引用！
    if matches!(target_field.kind, FieldKind::Ref(_)) {
        bail!(
            "{}.{} 试图引用 '{}.{}'，但目标字段本身也是一个外键引用！违反“引用层数最大为一层，不可嵌套引用”规则",
            source_table,
            source_field,
            r.target_table,
            r.target_field
        );
    }

    if !target_field.primary_key {
        bail!(
            "{}.{} 引用的目标字段 '{}.{}' 必须是目标表的主键（当前目标表主键为 '{}'）",
            source_table,
            source_field,
            r.target_table,
            r.target_field,
            target_table.primary_key_field
        );
    }

    let target_scalar = match &target_field.kind {
        FieldKind::Scalar(st) => *st,
        _ => bail!(
            "{}.{} 引用的目标字段 '{}.{}' 必须是基本标量类型",
            source_table,
            source_field,
            r.target_table,
            r.target_field
        ),
    };

    if r.scalar_type != target_scalar {
        bail!(
            "{}.{} 类型为 {:?}，但引用目标 '{}.{}' 类型为 {:?}，两者必须一致",
            source_table,
            source_field,
            r.scalar_type,
            r.target_table,
            r.target_field,
            target_scalar
        );
    }

    // 解析并校验可选过滤条件，例如 "kind = Tool"
    if let Some(raw_expr) = &r.raw_filter {
        let (col, val_str) = raw_expr.split_once('=').ok_or_else(|| {
            anyhow!(
                "{}.{} 的过滤条件 '{}' 格式非法，期望 '字段名 = 值'",
                source_table,
                source_field,
                raw_expr
            )
        })?;
        let col = col.trim();
        let val_str = val_str.trim().trim_matches('\'').trim_matches('"');

        let filter_field = target_table.find_field(col).ok_or_else(|| {
            anyhow!(
                "{}.{} 的过滤条件 '{}' 引用了目标表 {} 中不存在的字段 '{}'",
                source_table,
                source_field,
                raw_expr,
                r.target_table,
                col
            )
        })?;

        let (expected, display_value) = match &filter_field.kind {
            FieldKind::Enum(en) => {
                let num = en.resolve_str(val_str)?;
                let name = en.name_of(num).unwrap_or(val_str);
                (FilterValue::Int(num as i64), format!("{}({})", name, num))
            }
            FieldKind::Scalar(
                ScalarType::Int32
                | ScalarType::Int64
                | ScalarType::Uint32
                | ScalarType::Uint64,
            ) => {
                let num = val_str.parse::<i64>().with_context(|| {
                    format!(
                        "{}.{} 过滤条件 '{}' 中的值 '{}' 不是合法整数",
                        source_table, source_field, raw_expr, val_str
                    )
                })?;
                (FilterValue::Int(num), num.to_string())
            }
            FieldKind::Scalar(ScalarType::Bool) => {
                let b = match val_str {
                    "true" | "1" => 1,
                    "false" | "0" => 0,
                    _ => bail!(
                        "{}.{} 过滤条件 '{}' 中的值 '{}' 不是合法布尔值",
                        source_table,
                        source_field,
                        raw_expr,
                        val_str
                    ),
                };
                (FilterValue::Int(b), val_str.to_string())
            }
            FieldKind::Scalar(ScalarType::String) => {
                (FilterValue::Text(val_str.to_string()), format!("'{val_str}'"))
            }
            _ => bail!(
                "{}.{} 过滤条件 '{}' 中的目标字段 '{}.{}' 不支持过滤",
                source_table,
                source_field,
                raw_expr,
                r.target_table,
                col
            ),
        };

        r.filter = Some(RefFilter {
            column: col.to_string(),
            raw_expr: raw_expr.clone(),
            expected,
            display_value,
        });
    }

    Ok(())
}

fn collect_table_deps(fields: &[FieldSchema], deps: &mut BTreeSet<String>) {
    for f in fields {
        match &f.kind {
            FieldKind::Ref(r) => {
                deps.insert(r.target_table.clone());
            }
            FieldKind::Object(obj) => collect_table_deps(&obj.fields, deps),
            FieldKind::List(item) => match item.as_ref() {
                ListItemKind::Ref(r) => {
                    deps.insert(r.target_table.clone());
                }
                ListItemKind::Object(obj) => collect_table_deps(&obj.fields, deps),
                ListItemKind::Scalar(_) | ListItemKind::Enum(_) => {}
            },
            FieldKind::Scalar(_) | FieldKind::Enum(_) => {}
        }
    }
}

fn topological_sort_tables(tables: Vec<TableSchema>) -> Result<Vec<TableSchema>> {
    let mut by_name: BTreeMap<String, TableSchema> = BTreeMap::new();
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for t in &tables {
        in_degree.insert(t.name.clone(), 0);
        dependents.insert(t.name.clone(), Vec::new());
    }

    for t in &tables {
        let mut deps = BTreeSet::new();
        collect_table_deps(&t.fields, &mut deps);
        for dep in deps {
            *in_degree.get_mut(&t.name).unwrap() += 1;
            dependents.get_mut(&dep).unwrap().push(t.name.clone());
        }
    }

    for t in tables {
        by_name.insert(t.name.clone(), t);
    }

    let mut queue: VecDeque<String> = in_degree
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(name, _)| name.clone())
        .collect();

    let mut ordered = Vec::with_capacity(by_name.len());
    while let Some(name) = queue.pop_front() {
        let table = by_name.remove(&name).unwrap();
        ordered.push(table);
        if let Some(children) = dependents.get(&name) {
            for child in children {
                let deg = in_degree.get_mut(child).unwrap();
                *deg -= 1;
                if *deg == 0 {
                    queue.push_back(child.clone());
                }
            }
        }
    }

    if !by_name.is_empty() {
        let remaining: Vec<String> = by_name.keys().cloned().collect();
        bail!(
            "检测到配置表之间存在循环引用，无法满足 DAG 依赖约束！涉及表: {:?}",
            remaining
        );
    }

    Ok(ordered)
}

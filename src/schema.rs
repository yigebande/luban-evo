use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use prost::Message;
use prost_reflect::{
    DescriptorPool, DynamicMessage, EnumDescriptor, ExtensionDescriptor, FieldDescriptor,
    FileDescriptor, Kind, MessageDescriptor, Value,
};
use prost_types::FileDescriptorSet;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ExportTarget {
    Client,
    Server,
    #[default]
    Both,
}

impl ExportTarget {
    pub fn parse_str(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Self::Both);
        }
        let mut has_c = false;
        let mut has_s = false;
        for part in trimmed.split(',') {
            match part.trim().to_ascii_lowercase().as_str() {
                "c" | "client" => has_c = true,
                "s" | "server" => has_s = true,
                "" => bail!("export 标识 '{raw}' 包含空项，合法值为 'c'、's' 或 'c,s'"),
                other => {
                    bail!("非法 export 标识 '{other}'（原值 '{raw}'），仅支持 'c'、's' 或 'c,s'")
                }
            }
        }
        match (has_c, has_s) {
            (true, true) => Ok(Self::Both),
            (true, false) => Ok(Self::Client),
            (false, true) => Ok(Self::Server),
            (false, false) => Ok(Self::Both),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Client => "c",
            Self::Server => "s",
            Self::Both => "c,s",
        }
    }

    pub fn includes_client(&self) -> bool {
        matches!(self, Self::Client | Self::Both)
    }

    pub fn includes_server(&self) -> bool {
        matches!(self, Self::Server | Self::Both)
    }

    pub fn matches_scope(&self, scope: ExportScope) -> bool {
        match scope {
            ExportScope::All => true,
            ExportScope::Client => self.includes_client(),
            ExportScope::Server => self.includes_server(),
        }
    }

    pub const ALL: [Self; 3] = [Self::Both, Self::Client, Self::Server];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportScope {
    #[default]
    All,
    Client,
    Server,
}

impl ExportScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Client => "c",
            Self::Server => "s",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    pub const ALL: [Self; 9] = [
        Self::Int32,
        Self::Int64,
        Self::Uint32,
        Self::Uint64,
        Self::Float,
        Self::Double,
        Self::Bool,
        Self::String,
        Self::Bytes,
    ];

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

    pub fn is_copy_in_rust(&self) -> bool {
        !matches!(self, Self::String | Self::Bytes)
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

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Self::Int32 | Self::Int64 | Self::Uint32 | Self::Uint64 | Self::Float | Self::Double
        )
    }

    pub fn is_sortable(&self) -> bool {
        !matches!(self, Self::Bytes)
    }

    pub fn sql_default_literal(&self) -> &'static str {
        match self {
            Self::Int32 | Self::Int64 | Self::Uint32 | Self::Uint64 | Self::Bool => "0",
            Self::Float | Self::Double => "0.0",
            Self::String => "''",
            Self::Bytes => "X''",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FilterValue {
    Int(i64),
    Float(f64),
    Text(String),
}

impl FilterValue {
    pub fn display(&self) -> String {
        match self {
            Self::Int(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
            Self::Text(s) => format!("'{s}'"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterOp {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    In,
    NotIn,
}

impl FilterOp {
    pub fn symbol(&self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "!=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::In => "IN",
            Self::NotIn => "NOT IN",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Eq => "= (等于)",
            Self::Ne => "!= (不等于)",
            Self::Gt => "> (大于)",
            Self::Ge => ">= (大于等于)",
            Self::Lt => "< (小于)",
            Self::Le => "<= (小于等于)",
            Self::In => "IN (属于集合)",
            Self::NotIn => "NOT IN (排除集合)",
        }
    }

    pub fn is_set_op(&self) -> bool {
        matches!(self, Self::In | Self::NotIn)
    }

    pub fn allowed_for_kind(kind: &FieldKind) -> &'static [Self] {
        match kind {
            FieldKind::Enum(_) => &[
                Self::Eq,
                Self::Ne,
                Self::In,
                Self::NotIn,
                Self::Ge,
                Self::Gt,
                Self::Le,
                Self::Lt,
            ],
            FieldKind::Scalar(st) if st.is_numeric() => &[
                Self::Eq,
                Self::Ne,
                Self::Ge,
                Self::Gt,
                Self::Le,
                Self::Lt,
                Self::In,
                Self::NotIn,
            ],
            FieldKind::Scalar(ScalarType::String | ScalarType::Bool) => {
                &[Self::Eq, Self::Ne, Self::In, Self::NotIn]
            }
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumSchema {
    pub name: String,
    pub full_name: String,
    /// Relative Protobuf type path within package, e.g. `Quality` or `Item.ItemEnum`
    pub proto_type_name: String,
    /// Owning message name if nested inside a message, e.g. `Some("Item")`
    pub owner_message: Option<String>,
    pub variants: Vec<(String, i32)>,
}

impl EnumSchema {
    pub fn from_descriptor(desc: &EnumDescriptor) -> Self {
        let variants = desc
            .values()
            .map(|v| (v.name().to_string(), v.number()))
            .collect();
        let parent_file = desc.parent_file();
        let pkg = parent_file.package_name();
        let full = desc.full_name().to_string();
        let proto_type_name = if !pkg.is_empty() {
            full.strip_prefix(&format!("{pkg}."))
                .unwrap_or(desc.name())
                .to_string()
        } else {
            full.clone()
        };
        let owner_message = proto_type_name
            .rsplit_once('.')
            .map(|(owner, _)| owner.to_string());
        Self {
            name: desc.name().to_string(),
            full_name: full,
            proto_type_name,
            owner_message,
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
        if let Ok(num) = raw.parse::<i32>()
            && self.has_number(num)
        {
            return Ok(num);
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterClause {
    pub column: String,
    pub op: FilterOp,
    pub values: Vec<FilterValue>,
    pub display_values: Vec<String>,
    pub raw_clause: String,
}

impl FilterClause {
    pub fn expected_summary(&self) -> String {
        if self.op.is_set_op() {
            format!("{} ({})", self.op.symbol(), self.display_values.join(", "))
        } else {
            let v = self
                .display_values
                .first()
                .map(|s| s.as_str())
                .unwrap_or("");
            format!("{} {}", self.op.symbol(), v)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RefFilter {
    pub raw_expr: String,
    pub clauses: Vec<FilterClause>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RefSchema {
    pub scalar_type: ScalarType,
    pub target_table: String,
    pub target_field: String,
    pub raw_filter: Option<String>,
    pub filter: Option<RefFilter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectSchema {
    pub name: String,
    pub full_name: String,
    pub fields: Vec<FieldSchema>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ListItemKind {
    Scalar(ScalarType),
    Enum(EnumSchema),
    Ref(RefSchema),
    Object(ObjectSchema),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FieldKind {
    Scalar(ScalarType),
    Enum(EnumSchema),
    Ref(RefSchema),
    Object(ObjectSchema),
    List(Box<ListItemKind>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSchema {
    pub name: String,
    pub number: u32,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub auto_increment_start: Option<i64>,
    pub index: bool,
    pub export: ExportTarget,
    pub desc: String,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableSchema {
    pub name: String,
    pub desc: String,
    pub folder: String,
    /// 侧边栏中的显式显示顺序；None 时排在已指定顺序的表之后，再按声明顺序排列。
    pub display_order: Option<i32>,
    /// 在 `tables.proto` 中的声明序号，用于未设置 `order` 时的稳定排序。
    pub declaration_order: usize,
    pub list_field_name: String,
    pub row_message_name: String,
    pub row_full_name: String,
    pub table_full_name: String,
    pub primary_key_field: String,
    pub primary_key_type: ScalarType,
    pub primary_key_auto_increment: bool,
    pub primary_key_auto_increment_start: i64,
    pub fields: Vec<FieldSchema>,
}

impl TableSchema {
    pub fn find_field(&self, name: &str) -> Option<&FieldSchema> {
        self.fields.iter().find(|f| f.name == name)
    }

    pub fn folder_segments(&self) -> Vec<&str> {
        self.folder
            .split('/')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    }

    pub fn has_name_field(&self) -> bool {
        self.fields
            .iter()
            .any(|f| f.name == "name" && matches!(f.kind, FieldKind::Scalar(ScalarType::String)))
    }
}

#[derive(Debug, Clone)]
pub struct SchemaCatalog {
    pub package: String,
    pub tables: Vec<TableSchema>,
    /// 所有目录（包括尚未包含表的空目录）的完整路径，来自 tables.proto 的
    /// `(luban_evo.folders)` 文件选项与表自身的 folder 标注。
    pub folders: Vec<String>,
    /// All reusable value-object messages defined in schema proto files (whether or not yet used by a table)
    pub value_objects: Vec<ObjectSchema>,
    /// Nested value-object messages (defined inside a row message or another value object).
    /// They are owned by their enclosing table/type and are not part of the shared Studio library.
    pub nested_objects: Vec<ObjectSchema>,
    /// All enums defined in schema proto files (top-level + nested inside row/value messages)
    pub enums: Vec<EnumSchema>,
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
        let folder_ext = pool.get_extension_by_name("luban_evo.folders");
        let explicit_folders = extract_declared_folders(&tables_file, folder_ext.as_ref());

        // 第一步：收集 tables.proto 中的所有表定义以及对应的行消息全名
        let mut raw_tables = Vec::new();
        let mut table_row_full_names = HashSet::new();
        let mut table_msg_full_names = HashSet::new();

        for msg in tables_file.messages() {
            table_msg_full_names.insert(msg.full_name().to_string());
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
            let (table_desc, table_folder, table_order) =
                extract_table_meta(&msg, table_ext.as_ref());
            raw_tables.push((
                msg,
                list_field.name().to_string(),
                row_desc,
                table_desc,
                table_folder,
                table_order,
            ));
        }

        if raw_tables.is_empty() {
            bail!("{tables_proto} 中至少需要定义一个配置表");
        }

        // 第二步：将每张表的行消息解析为表头对象树
        let mut tables = Vec::with_capacity(raw_tables.len());
        for (
            declaration_order,
            (table_msg, list_field_name, row_desc, table_desc, table_folder, table_order),
        ) in raw_tables.into_iter().enumerate()
        {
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
                if i != pk_idx && f.auto_increment_start.is_some() {
                    bail!(
                        "配置表 {} 的非主键字段 '{}' 不能设置 auto_increment_start（仅整数自增主键支持设置起点）",
                        table_msg.name(),
                        f.name
                    );
                }
                if let Some(start) = f.auto_increment_start {
                    if start < 1 {
                        bail!(
                            "配置表 {} 的字段 '{}' 自增起点必须大于 0（当前为 {}）",
                            table_msg.name(),
                            f.name,
                            start
                        );
                    }
                    if !f.auto_increment {
                        bail!(
                            "配置表 {} 的字段 '{}' 只有启用 auto_increment 的整数主键才能设置 auto_increment_start",
                            table_msg.name(),
                            f.name
                        );
                    }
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
                folder: table_folder,
                display_order: table_order,
                declaration_order,
                list_field_name,
                row_message_name: row_desc.name().to_string(),
                row_full_name: row_desc.full_name().to_string(),
                table_full_name: table_msg.full_name().to_string(),
                primary_key_field: pk_field.name.clone(),
                primary_key_type: pk_type,
                primary_key_auto_increment: pk_field.auto_increment,
                primary_key_auto_increment_start: if pk_field.auto_increment {
                    pk_field.auto_increment_start.unwrap_or(1)
                } else {
                    1
                },
                fields: parsed_fields,
            });
        }

        // 收集所有可复用的值对象（Object 树）与所有枚举定义
        let mut value_objects = Vec::new();
        let mut nested_objects = Vec::new();
        let mut enums = Vec::new();
        let mut seen_enums = HashSet::new();
        let mut seen_nested_objects = HashSet::new();

        for file in pool.files() {
            let fname = file.name();
            if fname.starts_with("google/protobuf/")
                || fname.ends_with("luban_evo.proto")
                || fname == tables_proto
                || fname.ends_with(&format!("/{tables_proto}"))
            {
                continue;
            }
            for en in file.enums() {
                if seen_enums.insert(en.full_name().to_string()) {
                    enums.push(EnumSchema::from_descriptor(&en));
                }
            }
            for msg in file.messages() {
                collect_owned_types(
                    &msg,
                    field_ext.as_ref(),
                    &table_row_full_names,
                    &mut enums,
                    &mut seen_enums,
                    &mut nested_objects,
                    &mut seen_nested_objects,
                )?;
                let full_name = msg.full_name().to_string();
                if table_row_full_names.contains(&full_name)
                    || table_msg_full_names.contains(&full_name)
                {
                    continue;
                }
                let mut visiting = HashSet::new();
                let obj = parse_nested_object(
                    &msg,
                    field_ext.as_ref(),
                    &table_row_full_names,
                    &mut visiting,
                )?;
                value_objects.push(obj);
            }
        }

        // 第三步：校验所有外键引用（存在性、类型匹配、一层引用限制、过滤条件解析）以及拓扑排序防循环引用
        validate_and_resolve_refs(&mut tables, &mut value_objects, &mut nested_objects)?;
        let ordered_tables = topological_sort_tables(tables)?;
        let mut folder_set: BTreeSet<String> = BTreeSet::new();
        for table in &ordered_tables {
            folder_set.extend(folder_ancestors(&table.folder));
        }
        for folder in explicit_folders {
            folder_set.extend(folder_ancestors(&folder));
        }

        Ok(Self {
            package,
            tables: ordered_tables,
            folders: folder_set.into_iter().collect(),
            value_objects,
            nested_objects,
            enums,
            fds,
            pool,
        })
    }

    pub fn find_table(&self, name: &str) -> Option<&TableSchema> {
        self.tables.iter().find(|t| t.name == name)
    }

    /// 侧边栏展示顺序：显式 `order` 优先；未设置时排在最后，同组按声明顺序稳定排列。
    /// 该顺序与 `tables` 的拓扑排序（供 SQLite 建表）彼此独立。
    pub fn tables_in_display_order(&self) -> Vec<&TableSchema> {
        let mut tables: Vec<&TableSchema> = self.tables.iter().collect();
        tables.sort_by_key(|table| {
            (
                table.display_order.unwrap_or(i32::MAX),
                table.declaration_order,
            )
        });
        tables
    }

    pub fn find_value_object(&self, name: &str) -> Option<&ObjectSchema> {
        self.value_objects
            .iter()
            .find(|o| o.name == name || o.full_name == name)
    }

    /// Every value-object type that a field may reference: top-level shared objects plus
    /// nested objects defined inside table rows / other objects. `proto_path` is the
    /// type path relative to the package (e.g. `Item.Detail`).
    pub fn all_object_types(&self) -> Vec<&ObjectSchema> {
        self.value_objects
            .iter()
            .chain(self.nested_objects.iter())
            .collect()
    }

    /// Resolve an object type by qualified proto path, short name, or full name.
    pub fn find_object_type(&self, name_or_proto: &str) -> Option<&ObjectSchema> {
        let package_prefix = format!("{}.", self.package);
        self.all_object_types().into_iter().find(|o| {
            let relative = o
                .full_name
                .strip_prefix(&package_prefix)
                .unwrap_or(&o.full_name);
            relative == name_or_proto || o.name == name_or_proto || o.full_name == name_or_proto
        })
    }

    /// Relative proto type path (package stripped) for a descriptor's full name.
    pub fn relative_type_name<'a>(&self, full_name: &'a str) -> &'a str {
        full_name
            .strip_prefix(&format!("{}.", self.package))
            .unwrap_or(full_name)
    }

    pub fn find_enum(&self, name_or_proto: &str) -> Option<&EnumSchema> {
        self.enums.iter().find(|e| {
            e.proto_type_name == name_or_proto
                || e.name == name_or_proto
                || e.full_name == name_or_proto
        })
    }

    pub fn all_folders(&self) -> Vec<String> {
        let mut set: BTreeSet<String> = self.folders.iter().cloned().collect();
        for t in &self.tables {
            set.extend(folder_ancestors(&t.folder));
        }
        set.into_iter().collect()
    }

    pub fn print_tree(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Package: {} ({} tables, {} value objects, {} enums, topological order)\n",
            self.package,
            self.tables.len(),
            self.value_objects.len(),
            self.enums.len()
        ));
        for table in &self.tables {
            let pk_label = if table.primary_key_auto_increment {
                if table.primary_key_auto_increment_start > 1 {
                    format!(
                        "{} AUTO_INCREMENT (start {})",
                        table.primary_key_field, table.primary_key_auto_increment_start
                    )
                } else {
                    format!("{} AUTO_INCREMENT", table.primary_key_field)
                }
            } else {
                table.primary_key_field.clone()
            };
            let folder_label = if table.folder.is_empty() {
                String::new()
            } else {
                format!(", folder: {}", table.folder)
            };
            out.push_str(&format!(
                "\n[Table] {} (row: {}, pk: {}{})",
                table.name, table.row_message_name, pk_label, folder_label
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
        if let Some(start) = field.auto_increment_start {
            tags.push(format!("AUTO_INCREMENT(start {start})"));
        } else {
            tags.push("AUTO_INCREMENT".to_string());
        }
    }
    if field.index {
        tags.push("INDEX".to_string());
    }
    tags.push(format!("export:{}", field.export.as_str()));
    let tag_str = format!(" [{}]", tags.join(", "));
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
                indent, field.name, en.proto_type_name, tag_str, desc_str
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
                    indent, field.name, en.proto_type_name, tag_str, desc_str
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
    auto_increment_start: Option<i64>,
    index: bool,
    export: ExportTarget,
    desc: String,
    ref_opt: Option<(String, String, Option<String>)>,
}

pub fn normalize_folder_path(raw: &str) -> String {
    raw.replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// 校验用户输入的目录路径并返回规范化结果。允许 `a/b` 这样的多级路径，
/// 但拒绝空路径、`.` / `..` 段与控制字符。
pub fn validate_folder_path(raw: &str) -> Result<String> {
    let normalized = normalize_folder_path(raw);
    if normalized.is_empty() {
        bail!("目录名不能为空");
    }
    for segment in normalized.split('/') {
        if segment == "." || segment == ".." {
            bail!("目录名不能是 . 或 ..");
        }
        if segment.chars().any(|c| c.is_control()) {
            bail!("目录名不能包含控制字符");
        }
    }
    Ok(normalized)
}

/// 返回一个目录路径的完整祖先链（包括自身），例如 "核心/道具" →
/// ["核心", "核心/道具"]。根目录（空路径）返回空列表。
pub fn folder_ancestors(raw: &str) -> Vec<String> {
    let normalized = normalize_folder_path(raw);
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut current = String::new();
    for segment in normalized.split('/') {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(segment);
        result.push(current.clone());
    }
    result
}

fn extract_declared_folders(
    file: &FileDescriptor,
    ext: Option<&ExtensionDescriptor>,
) -> Vec<String> {
    let Some(ext) = ext else {
        return Vec::new();
    };
    let options = file.options();
    if !options.has_extension(ext) {
        return Vec::new();
    }
    let extension_value = options.get_extension(ext);
    let Value::Message(message) = extension_value.as_ref() else {
        return Vec::new();
    };
    let Some(value) = message.get_field_by_name("paths") else {
        return Vec::new();
    };
    match value.as_ref() {
        Value::List(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(path) => Some(path.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_table_meta(
    msg: &MessageDescriptor,
    ext: Option<&ExtensionDescriptor>,
) -> (String, String, Option<i32>) {
    let Some(ext) = ext else {
        return (String::new(), String::new(), None);
    };
    let opts = msg.options();
    if !opts.has_extension(ext) {
        return (String::new(), String::new(), None);
    }
    match opts.get_extension(ext).as_ref() {
        Value::Message(m) => {
            let desc = get_string_field(m, "desc").unwrap_or_default();
            let folder = normalize_folder_path(&get_string_field(m, "folder").unwrap_or_default());
            let order = if !m.has_field_by_name("order") {
                None
            } else {
                m.get_field_by_name("order")
                    .and_then(|value| match value.as_ref() {
                        Value::I32(order) => Some(*order),
                        _ => None,
                    })
            };
            (desc, folder, order)
        }
        _ => (String::new(), String::new(), None),
    }
}

fn extract_field_meta(
    msg_name: &str,
    field: &FieldDescriptor,
    ext: Option<&ExtensionDescriptor>,
) -> Result<ParsedFieldMeta> {
    let mut meta = ParsedFieldMeta {
        primary_key: false,
        auto_increment: false,
        auto_increment_start: None,
        index: false,
        export: ExportTarget::Both,
        desc: String::new(),
        ref_opt: None,
    };
    let Some(ext) = ext else {
        return Ok(meta);
    };
    let opts = field.options();
    if !opts.has_extension(ext) {
        return Ok(meta);
    }
    if let Value::Message(m) = opts.get_extension(ext).as_ref() {
        meta.primary_key = get_bool_field(m, "primary_key").unwrap_or(false);
        meta.auto_increment = get_bool_field(m, "auto_increment").unwrap_or(false);
        let raw_start = get_i64_field(m, "auto_increment_start").unwrap_or(0);
        meta.auto_increment_start = if raw_start == 0 {
            None
        } else {
            Some(raw_start)
        };
        meta.index = get_bool_field(m, "index").unwrap_or(false);
        meta.desc = get_string_field(m, "desc").unwrap_or_default();
        if let Some(exp_raw) = get_string_field(m, "export") {
            meta.export = ExportTarget::parse_str(&exp_raw)
                .with_context(|| format!("字段 {msg_name}.{} 的 export 配置非法", field.name()))?;
        }
        if m.has_field_by_name("ref")
            && let Some(val) = m.get_field_by_name("ref")
            && let Value::Message(ref_msg) = val.as_ref()
        {
            let table = get_string_field(ref_msg, "table").unwrap_or_default();
            let target_field = get_string_field(ref_msg, "field")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "id".to_string());
            let filter = get_string_field(ref_msg, "filter").filter(|s| !s.trim().is_empty());
            if !table.is_empty() {
                meta.ref_opt = Some((table, target_field, filter));
            }
        }
    }
    Ok(meta)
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

fn get_i64_field(msg: &DynamicMessage, name: &str) -> Option<i64> {
    msg.get_field_by_name(name).and_then(|v| match v.as_ref() {
        Value::I64(value) => Some(*value),
        Value::I32(value) => Some(*value as i64),
        _ => None,
    })
}

/// Re-parse a message descriptor that already belongs to a validated catalog into its
/// editable field tree. Used by `ProtoWorkspace::from_catalog`, which must also preserve
/// messages nested inside table rows / other messages.
pub(crate) fn parse_catalog_message_fields(
    catalog: &SchemaCatalog,
    msg: &MessageDescriptor,
    allow_list: bool,
) -> Result<Vec<FieldSchema>> {
    let field_ext = catalog.pool.get_extension_by_name("luban_evo.field");
    let table_row_full_names: HashSet<String> = catalog
        .tables
        .iter()
        .map(|t| t.row_full_name.clone())
        .collect();
    let mut visiting = HashSet::new();
    parse_message_fields(
        msg,
        field_ext.as_ref(),
        &table_row_full_names,
        &mut visiting,
        allow_list,
    )
}

fn parse_message_fields(
    msg: &MessageDescriptor,
    field_ext: Option<&ExtensionDescriptor>,
    table_row_full_names: &HashSet<String>,
    visiting: &mut HashSet<String>,
    allow_list: bool,
) -> Result<Vec<FieldSchema>> {
    let mut result = Vec::new();

    // `prost-reflect` 的 `MessageDescriptor::fields()` 按字段编号排序；为了保留用户在
    // `.proto` 中声明的表头展示顺序，按原始 DescriptorProto 的字段声明顺序解析。
    let declared_names: Vec<String> = msg
        .descriptor_proto()
        .field
        .iter()
        .filter_map(|field| field.name.clone())
        .collect();
    for declared_name in declared_names {
        let Some(f) = msg.get_field_by_name(&declared_name) else {
            continue;
        };
        if f.is_map() {
            bail!(
                "消息 {} 的字段 '{}' 使用了 map 容器；根据表头设计约定，当前仅支持 list（repeated），不支持 map",
                msg.full_name(),
                f.name()
            );
        }

        let meta = extract_field_meta(msg.full_name(), &f, field_ext)?;

        if !allow_list
            && (meta.primary_key || meta.auto_increment || meta.auto_increment_start.is_some())
        {
            bail!(
                "嵌套值对象 {} 的字段 '{}' 不能声明 primary_key、auto_increment 或 auto_increment_start（仅配置表顶层行可声明主键）",
                msg.full_name(),
                f.name()
            );
        }

        if f.is_list() {
            if !allow_list {
                bail!(
                    "消息 {} 的字段 '{}' 为嵌套列表；当前仅支持表根层级的 repeated 列表",
                    msg.full_name(),
                    f.name()
                );
            }
            if meta.primary_key || meta.auto_increment || meta.auto_increment_start.is_some() {
                bail!(
                    "消息 {} 的列表字段 '{}' 不能作为主键、自增字段或设置自增起点",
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
                        anyhow!(
                            "不支持的字段类型: {}.{} ({:?})",
                            msg.full_name(),
                            f.name(),
                            other
                        )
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
                auto_increment_start: None,
                index: meta.index,
                export: meta.export,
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
                    anyhow!(
                        "不支持的字段类型: {}.{} ({:?})",
                        msg.full_name(),
                        f.name(),
                        other
                    )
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
            auto_increment_start: meta.auto_increment_start,
            index: meta.index,
            export: meta.export,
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
        bail!(
            "检测到值对象 '{}' 存在循环嵌套，表头对象树必须为有向无环树",
            full_name
        );
    }
    let fields = parse_message_fields(sub, field_ext, table_row_full_names, visiting, false)?;
    visiting.remove(&full_name);

    Ok(ObjectSchema {
        name: sub.name().to_string(),
        full_name,
        fields,
    })
}

/// Recursively collect all nested enums and nested messages owned by `msg`.
/// Nested messages are also surfaced in `catalog.nested_objects` so the table-scoped
/// editor can list types that are not (yet) referenced by a field.
fn collect_owned_types(
    msg: &MessageDescriptor,
    field_ext: Option<&ExtensionDescriptor>,
    table_row_full_names: &HashSet<String>,
    enums: &mut Vec<EnumSchema>,
    seen_enums: &mut HashSet<String>,
    nested_objects: &mut Vec<ObjectSchema>,
    seen_nested_objects: &mut HashSet<String>,
) -> Result<()> {
    for nested_en in msg.child_enums() {
        if seen_enums.insert(nested_en.full_name().to_string()) {
            enums.push(EnumSchema::from_descriptor(&nested_en));
        }
    }
    for child in msg.child_messages() {
        let full_name = child.full_name().to_string();
        if seen_nested_objects.insert(full_name.clone()) {
            let mut visiting = HashSet::new();
            let obj = parse_nested_object(&child, field_ext, table_row_full_names, &mut visiting)?;
            nested_objects.push(obj);
        }
        collect_owned_types(
            &child,
            field_ext,
            table_row_full_names,
            enums,
            seen_enums,
            nested_objects,
            seen_nested_objects,
        )?;
    }
    Ok(())
}

fn validate_and_resolve_refs(
    tables: &mut [TableSchema],
    value_objects: &mut [ObjectSchema],
    nested_objects: &mut [ObjectSchema],
) -> Result<()> {
    let table_map: HashMap<String, TableSchema> =
        tables.iter().map(|t| (t.name.clone(), t.clone())).collect();

    for table in tables.iter_mut() {
        let table_name = table.name.clone();
        for field in &mut table.fields {
            validate_field_refs(&table_name, field, &table_map)?;
        }
    }

    for obj in value_objects.iter_mut() {
        let obj_name = obj.name.clone();
        for field in &mut obj.fields {
            validate_field_refs(&obj_name, field, &table_map)?;
        }
    }

    for obj in nested_objects.iter_mut() {
        let obj_name = obj.name.clone();
        for field in &mut obj.fields {
            validate_field_refs(&obj_name, field, &table_map)?;
        }
    }

    Ok(())
}

fn validate_field_refs(
    source_owner: &str,
    field: &mut FieldSchema,
    table_map: &HashMap<String, TableSchema>,
) -> Result<()> {
    match &mut field.kind {
        FieldKind::Ref(r) => resolve_single_ref(source_owner, &field.name, r, table_map),
        FieldKind::Object(obj) => {
            for sub in &mut obj.fields {
                validate_field_refs(source_owner, sub, table_map)?;
            }
            Ok(())
        }
        FieldKind::List(item) => match item.as_mut() {
            ListItemKind::Ref(r) => resolve_single_ref(source_owner, &field.name, r, table_map),
            ListItemKind::Object(obj) => {
                for sub in &mut obj.fields {
                    validate_field_refs(source_owner, sub, table_map)?;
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

    if let Some(raw_expr) = &r.raw_filter {
        let parsed = parse_ref_filter(source_table, source_field, target_table, raw_expr)?;
        r.filter = Some(parsed);
    }

    Ok(())
}

/// 解析多条件 AND 外键过滤表达式，支持 `=`、`!=`、`>`、`>=`、`<`、`<=`、`IN (...)`、`NOT IN (...)`
pub fn parse_ref_filter(
    source_table: &str,
    source_field: &str,
    target_table: &TableSchema,
    raw_expr: &str,
) -> Result<RefFilter> {
    let raw_clauses = split_and_clauses(raw_expr)
        // 旧文件里可能用过 `\'` / `\"` 转义；严格 SQL 双写解析失败时回退兼容扫描。
        .or_else(|strict_err| {
            if raw_expr.contains('\\') {
                split_and_clauses_legacy(raw_expr).map_err(|_| strict_err)
            } else {
                Err(strict_err)
            }
        })
        .with_context(|| {
            format!("{source_table}.{source_field} 的过滤条件 '{raw_expr}' 语法错误")
        })?;
    if raw_clauses.is_empty() {
        bail!("{source_table}.{source_field} 的过滤条件不能为空");
    }

    let mut clauses = Vec::with_capacity(raw_clauses.len());
    for raw_clause in raw_clauses {
        let clause = parse_single_filter_clause(
            source_table,
            source_field,
            target_table,
            raw_expr,
            &raw_clause,
        )?;
        clauses.push(clause);
    }

    Ok(RefFilter {
        raw_expr: raw_expr.trim().to_string(),
        clauses,
    })
}

fn split_and_clauses(raw: &str) -> Result<Vec<String>> {
    split_and_clauses_with(raw, false)
}

fn split_and_clauses_legacy(raw: &str) -> Result<Vec<String>> {
    split_and_clauses_with(raw, true)
}

fn split_and_clauses_with(raw: &str, allow_backslash_escape: bool) -> Result<Vec<String>> {
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut clauses = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    let mut paren_depth: usize = 0;
    let mut i = 0;

    while i < len {
        let ch = chars[i];
        if let Some(q) = in_quote {
            cur.push(ch);
            // 字符串统一使用 SQL 风格双写引号（'' / ""）；反斜杠是普通字符。
            if allow_backslash_escape && ch == '\\' && i + 1 < len {
                i += 1;
                cur.push(chars[i]);
            } else if ch == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }

        match ch {
            '\'' | '"' => {
                in_quote = Some(ch);
                cur.push(ch);
                i += 1;
            }
            '(' => {
                paren_depth += 1;
                cur.push(ch);
                i += 1;
            }
            ')' => {
                if paren_depth == 0 {
                    bail!("括号不匹配（多余的 ')'）");
                }
                paren_depth -= 1;
                cur.push(ch);
                i += 1;
            }
            '&' if paren_depth == 0 && i + 1 < len && chars[i + 1] == '&' => {
                let piece = cur.trim().to_string();
                if piece.is_empty() {
                    bail!("'&&' 两侧缺少条件表达式");
                }
                clauses.push(piece);
                cur.clear();
                i += 2;
            }
            _ if paren_depth == 0 => {
                // 检查独立关键字 AND（前后必须为空白或边界）
                let prev_is_space = i == 0 || chars[i - 1].is_whitespace();
                if prev_is_space && i + 3 <= len {
                    let word: String = chars[i..i + 3].iter().collect();
                    let next_is_space = i + 3 == len || chars[i + 3].is_whitespace();
                    if word.eq_ignore_ascii_case("AND") && next_is_space {
                        let piece = cur.trim().to_string();
                        if piece.is_empty() {
                            bail!("'AND' 左侧缺少条件表达式");
                        }
                        clauses.push(piece);
                        cur.clear();
                        i += 3;
                        continue;
                    }
                }
                cur.push(ch);
                i += 1;
            }
            _ => {
                cur.push(ch);
                i += 1;
            }
        }
    }

    if in_quote.is_some() {
        bail!("引号未闭合");
    }
    if paren_depth != 0 {
        bail!("括号未闭合");
    }

    let last = cur.trim().to_string();
    if !last.is_empty() {
        clauses.push(last);
    } else if !clauses.is_empty() {
        bail!("过滤表达式末尾存在悬空的 AND/&&");
    }

    Ok(clauses)
}

fn parse_single_filter_clause(
    source_table: &str,
    source_field: &str,
    target_table: &TableSchema,
    full_expr: &str,
    clause: &str,
) -> Result<FilterClause> {
    let (col, op, rhs) = split_clause_op(clause).ok_or_else(|| {
        anyhow!(
            "{}.{} 的过滤条件 '{}'（子句 '{}'）格式非法，支持 =、!=、>、>=、<、<=、IN (...)、NOT IN (...)",
            source_table,
            source_field,
            full_expr,
            clause
        )
    })?;

    let filter_field = target_table.find_field(&col).ok_or_else(|| {
        anyhow!(
            "{}.{} 的过滤条件 '{}' 引用了目标表 {} 中不存在的字段 '{}'",
            source_table,
            source_field,
            full_expr,
            target_table.name,
            col
        )
    })?;

    let allowed_ops = FilterOp::allowed_for_kind(&filter_field.kind);
    if !allowed_ops.contains(&op) {
        bail!(
            "{}.{} 过滤条件 '{}' 中的字段 '{}.{}' 不支持运算符 '{}'",
            source_table,
            source_field,
            full_expr,
            target_table.name,
            col,
            op.symbol()
        );
    }

    let raw_items: Vec<String> = if op.is_set_op() {
        parse_paren_list(&rhs).with_context(|| {
            format!(
                "{}.{} 过滤条件 '{}' 中 '{}' 右侧需要形如 '(v1, v2)' 的非空列表",
                source_table,
                source_field,
                full_expr,
                op.symbol()
            )
        })?
    } else {
        let v = unquote_value(&rhs);
        if v.is_empty() && !matches!(filter_field.kind, FieldKind::Scalar(ScalarType::String)) {
            bail!(
                "{}.{} 过滤条件 '{}'（子句 '{}'）缺少比较值",
                source_table,
                source_field,
                full_expr,
                clause
            );
        }
        vec![v]
    };

    let mut values = Vec::with_capacity(raw_items.len());
    let mut display_values = Vec::with_capacity(raw_items.len());

    for item in raw_items {
        let (val, disp) = resolve_filter_literal(
            source_table,
            source_field,
            &target_table.name,
            filter_field,
            full_expr,
            &item,
        )?;
        values.push(val);
        display_values.push(disp);
    }

    Ok(FilterClause {
        column: col,
        op,
        values,
        display_values,
        raw_clause: clause.trim().to_string(),
    })
}

fn split_clause_op(clause: &str) -> Option<(String, FilterOp, String)> {
    let trimmed = clause.trim();
    // 1. 先检查列名前缀后的关键字运算符：NOT IN / IN
    let ident_len = trimmed
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(trimmed.len());
    if ident_len == 0 {
        return None;
    }
    let col = trimmed[..ident_len].to_string();
    let rest = trimmed[ident_len..].trim_start();

    // 符号运算符（长运算符优先）
    for (sym, op) in [
        ("!=", FilterOp::Ne),
        ("<>", FilterOp::Ne),
        (">=", FilterOp::Ge),
        ("<=", FilterOp::Le),
        ("==", FilterOp::Eq),
        ("=", FilterOp::Eq),
        (">", FilterOp::Gt),
        ("<", FilterOp::Lt),
    ] {
        if let Some(rhs) = rest.strip_prefix(sym) {
            return Some((col, op, rhs.trim().to_string()));
        }
    }

    // 关键字运算符 NOT IN / IN
    let upper = rest.to_ascii_uppercase();
    if upper.starts_with("NOT") {
        let after_not = rest[3..].trim_start();
        if after_not.len() >= 2 && after_not[..2].eq_ignore_ascii_case("IN") {
            let after_in = &after_not[2..];
            if after_in.is_empty()
                || after_in.starts_with(char::is_whitespace)
                || after_in.starts_with('(')
            {
                return Some((col, FilterOp::NotIn, after_in.trim().to_string()));
            }
        }
    } else if upper.starts_with("IN") {
        let after_in = &rest[2..];
        if after_in.is_empty()
            || after_in.starts_with(char::is_whitespace)
            || after_in.starts_with('(')
        {
            return Some((col, FilterOp::In, after_in.trim().to_string()));
        }
    }

    None
}

fn parse_paren_list(rhs: &str) -> Result<Vec<String>> {
    let t = rhs.trim();
    if !t.starts_with('(') || !t.ends_with(')') {
        bail!("缺少括号包裹的值列表: '{rhs}'");
    }
    let inner = &t[1..t.len() - 1];
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    let mut quoted = false;
    let mut closed_quote = false;
    let mut chars = inner.chars().peekable();

    while let Some(ch) = chars.next() {
        if let Some(q) = in_quote {
            if ch == q {
                // SQL 风格双写引号：'' → '，"" → "；单行字面量与 unquote_value 保持一致。
                if chars.peek() == Some(&q) {
                    cur.push(q);
                    chars.next();
                } else {
                    in_quote = None;
                    closed_quote = true;
                }
            } else {
                cur.push(ch);
            }
            continue;
        }
        if closed_quote {
            if ch == ',' {
                // 已闭合引号内的空串是合法值（如 IN ('', 'a')）；未加引号的空元素在下方拒绝。
                items.push(cur.clone());
                cur.clear();
                quoted = false;
                closed_quote = false;
            } else if !ch.is_whitespace() {
                bail!("引号包裹的值后存在多余字符: '{rhs}'");
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                if !cur.trim().is_empty() {
                    bail!("引号前存在多余字符: '{rhs}'");
                }
                cur.clear();
                in_quote = Some(ch);
                quoted = true;
            }
            ',' => {
                let v = cur.trim().to_string();
                if v.is_empty() {
                    bail!("列表中存在空元素: '{rhs}'");
                }
                items.push(v);
                cur.clear();
                quoted = false;
            }
            _ => cur.push(ch),
        }
    }
    if in_quote.is_some() {
        bail!("列表中引号未闭合: '{rhs}'");
    }
    let last = if quoted { cur } else { cur.trim().to_string() };
    if quoted || !last.is_empty() {
        items.push(last);
    }
    if items.is_empty() {
        bail!("IN / NOT IN 列表不能为空");
    }
    Ok(items)
}

fn unquote_value(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        t[1..t.len() - 1].replace("''", "'")
    } else if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].replace("\"\"", "\"")
    } else {
        t.to_string()
    }
}

fn resolve_filter_literal(
    source_table: &str,
    source_field: &str,
    target_table_name: &str,
    filter_field: &FieldSchema,
    raw_expr: &str,
    val_str: &str,
) -> Result<(FilterValue, String)> {
    match &filter_field.kind {
        FieldKind::Enum(en) => {
            let num = en.resolve_str(val_str)?;
            let name = en.name_of(num).unwrap_or(val_str);
            Ok((FilterValue::Int(num as i64), format!("{name}({num})")))
        }
        FieldKind::Scalar(
            ScalarType::Int32 | ScalarType::Int64 | ScalarType::Uint32 | ScalarType::Uint64,
        ) => {
            let num = val_str.parse::<i64>().with_context(|| {
                format!(
                    "{source_table}.{source_field} 过滤条件 '{raw_expr}' 中的值 '{val_str}' 不是合法整数"
                )
            })?;
            Ok((FilterValue::Int(num), num.to_string()))
        }
        FieldKind::Scalar(ScalarType::Float | ScalarType::Double) => {
            let num = val_str.parse::<f64>().with_context(|| {
                format!(
                    "{source_table}.{source_field} 过滤条件 '{raw_expr}' 中的值 '{val_str}' 不是合法浮点数"
                )
            })?;
            Ok((FilterValue::Float(num), num.to_string()))
        }
        FieldKind::Scalar(ScalarType::Bool) => {
            let b = match val_str.to_ascii_lowercase().as_str() {
                "true" | "1" => 1,
                "false" | "0" => 0,
                _ => bail!(
                    "{source_table}.{source_field} 过滤条件 '{raw_expr}' 中的值 '{val_str}' 不是合法布尔值"
                ),
            };
            Ok((FilterValue::Int(b), val_str.to_string()))
        }
        FieldKind::Scalar(ScalarType::String) => Ok((
            FilterValue::Text(val_str.to_string()),
            format!("'{val_str}'"),
        )),
        _ => bail!(
            "{source_table}.{source_field} 过滤条件 '{raw_expr}' 中的目标字段 '{target_table_name}.{}' 不支持过滤",
            filter_field.name
        ),
    }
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

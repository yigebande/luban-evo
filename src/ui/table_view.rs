//! 多维表格视图模型（与具体 UI 框架无关）：列展开、排序定义、单元格格式化与 JSON 路径。

use std::collections::BTreeMap;

use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::schema::{
    EnumSchema, ExportTarget, FieldKind, FieldSchema, ListItemKind, ObjectSchema, RefSchema,
    ScalarType, TableSchema,
};
use crate::storage::{LeafKind, SortDir, flatten_fields};

pub fn json_val_plain(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => String::new(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Number(n) => n.to_string(),
        JsonValue::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// 把输入框里的文本解析成对应标量的 JSON 值；解析失败返回 None。
pub fn parse_scalar_str(st: ScalarType, raw: &str) -> Option<JsonValue> {
    let t = raw.trim();
    match st {
        ScalarType::Int32 => t.parse::<i32>().ok().map(JsonValue::from),
        ScalarType::Int64 => t.parse::<i64>().ok().map(JsonValue::from),
        ScalarType::Uint32 => t.parse::<u32>().ok().map(JsonValue::from),
        ScalarType::Uint64 => t.parse::<u64>().ok().map(JsonValue::from),
        ScalarType::Float => t.parse::<f32>().ok().map(JsonValue::from),
        ScalarType::Double => t.parse::<f64>().ok().map(JsonValue::from),
        ScalarType::Bool => match t.to_ascii_lowercase().as_str() {
            "true" | "1" => Some(JsonValue::Bool(true)),
            "false" | "0" => Some(JsonValue::Bool(false)),
            _ => None,
        },
        ScalarType::String => Some(JsonValue::String(raw.to_string())),
        ScalarType::Bytes => None,
    }
}

#[derive(Debug, Clone)]
pub struct SortSpec {
    pub col_name: String,
    pub dir: SortDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKindTag {
    Scalar,
    Enum,
    Ref,
    List,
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

impl GridColumn {
    pub fn tag(&self) -> GridKindTag {
        match &self.kind {
            GridKind::Leaf(LeafKind::Scalar(_)) => GridKindTag::Scalar,
            GridKind::Leaf(LeafKind::Enum(_)) => GridKindTag::Enum,
            GridKind::Leaf(LeafKind::Ref(_)) => GridKindTag::Ref,
            GridKind::List(_) => GridKindTag::List,
        }
    }

    /// 可在表格单元格内直接键入/切换的叶子类型（基本类型非 bytes 或枚举）。
    pub fn inline_editable(&self) -> bool {
        if self.primary_key {
            return false;
        }
        match &self.kind {
            GridKind::Leaf(LeafKind::Scalar(st)) => *st != ScalarType::Bytes,
            GridKind::Leaf(LeafKind::Enum(_)) => true,
            _ => false,
        }
    }

    pub fn type_label(&self) -> String {
        match &self.kind {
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
        }
    }

    pub fn enum_schema(&self) -> Option<&EnumSchema> {
        match &self.kind {
            GridKind::Leaf(LeafKind::Enum(en)) => Some(en),
            _ => None,
        }
    }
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

/// 表格单元格显示文本：枚举显枚举名、引用显 `#id 名称`、列表显摘要。
pub fn cell_display_text(
    col: &GridColumn,
    row: &JsonValue,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
) -> String {
    let value = get_json_path(row, &col.path)
        .cloned()
        .unwrap_or(JsonValue::Null);
    match &col.kind {
        GridKind::Leaf(LeafKind::Scalar(st)) => match st {
            ScalarType::Bytes => value
                .as_array()
                .map(|a| format!("<{} bytes>", a.len()))
                .unwrap_or_else(|| "<bytes>".to_string()),
            ScalarType::Bool => value
                .as_bool()
                .map(|b| if b { "true" } else { "false" }.to_string())
                .unwrap_or_default(),
            _ => json_val_plain(&value),
        },
        GridKind::Leaf(LeafKind::Enum(_)) => json_val_plain(&value),
        GridKind::Leaf(LeafKind::Ref(r)) => format_ref_value(r, &value, display_names),
        GridKind::List(field) => format_list_value(field, &value, display_names),
    }
}

pub fn format_ref_value(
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
        Some(name) => format!("#{pk} {name}"),
        None => format!("#{pk}"),
    }
}

/// 将列表中的单个值对象元素格式化为人类可读摘要（解析内嵌外键名称，如 `#2002 秘银伐木斧 · count=1`）。
pub fn format_object_item_summary(
    obj: &ObjectSchema,
    item: &JsonValue,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
) -> String {
    let Some(map) = item.as_object() else {
        return json_val_plain(item);
    };
    let mut parts = Vec::new();
    for f in &obj.fields {
        let Some(val) = map.get(&f.name) else {
            continue;
        };
        match &f.kind {
            FieldKind::Ref(r) => {
                parts.push(format_ref_value(r, val, display_names));
            }
            FieldKind::Enum(_) => {
                parts.push(json_val_plain(val));
            }
            FieldKind::Scalar(_) => {
                let s = json_val_plain(val);
                if f.name == "count" || f.name == "num" || f.name == "amount" {
                    parts.push(format!("×{s}"));
                } else {
                    parts.push(format!("{}={s}", f.name));
                }
            }
            FieldKind::Object(sub) => {
                parts.push(format!(
                    "{}({})",
                    f.name,
                    format_object_item_summary(sub, val, display_names)
                ));
            }
            FieldKind::List(_) => {}
        }
    }
    if parts.is_empty() {
        serde_json::to_string(item).unwrap_or_default()
    } else {
        parts.join(" ")
    }
}

pub fn format_list_value(
    field: &FieldSchema,
    v: &JsonValue,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
) -> String {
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
            ListItemKind::Ref(r) => format_ref_value(r, item, display_names),
            ListItemKind::Object(obj) => format_object_item_summary(obj, item, display_names),
        })
        .collect();
    let more = if arr.len() > 3 {
        format!(" …(+{})", arr.len() - 3)
    } else {
        String::new()
    };
    format!("{} 项 · {}{}", arr.len(), previews.join("，"), more)
}

/// 行级撤销 / 重做记录（纯数据模型，支持单元测试）。
#[derive(Debug, Clone)]
pub enum UndoEntry {
    /// 更新已有行（保存前/后完整行 JSON）
    Update {
        table_name: String,
        pk: String,
        before: JsonValue,
        after: JsonValue,
        label: String,
    },
    /// 新增一行（撤销即删除该行，重做即重新写入该行）
    Insert {
        table_name: String,
        pk: String,
        row: JsonValue,
        label: String,
    },
    /// 删除一行（撤销即恢复该行，重做即再次删除）
    Delete {
        table_name: String,
        pk: String,
        row: JsonValue,
        label: String,
    },
}

impl UndoEntry {
    pub fn label(&self) -> &str {
        match self {
            Self::Update { label, .. }
            | Self::Insert { label, .. }
            | Self::Delete { label, .. } => label,
        }
    }

    pub fn table_name(&self) -> &str {
        match self {
            Self::Update { table_name, .. }
            | Self::Insert { table_name, .. }
            | Self::Delete { table_name, .. } => table_name,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct UndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
}

impl UndoStack {
    const MAX_LEN: usize = 64;

    pub fn push(&mut self, entry: UndoEntry) {
        self.redo.clear();
        self.undo.push(entry);
        if self.undo.len() > Self::MAX_LEN {
            let overflow = self.undo.len() - Self::MAX_LEN;
            self.undo.drain(0..overflow);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn peek_undo(&self) -> Option<&UndoEntry> {
        self.undo.last()
    }

    pub fn peek_redo(&self) -> Option<&UndoEntry> {
        self.redo.last()
    }

    pub fn pop_undo(&mut self) -> Option<UndoEntry> {
        self.undo.pop()
    }

    pub fn push_redo(&mut self, entry: UndoEntry) {
        self.redo.push(entry);
    }

    pub fn pop_redo(&mut self) -> Option<UndoEntry> {
        self.redo.pop()
    }

    pub fn push_undo_only(&mut self, entry: UndoEntry) {
        self.undo.push(entry);
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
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
        assert!(matches!(
            cols.iter().find(|c| c.label == "rewards").unwrap().kind,
            GridKind::List(_)
        ));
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

    #[test]
    fn set_json_path_updates_nested_objects() {
        let mut row = serde_json::json!({"id": 1, "condition": {"min_level": 5}});
        let path = vec!["condition".to_string(), "min_level".to_string()];
        assert!(set_json_path(&mut row, &path, JsonValue::from(9)));
        assert_eq!(row["condition"]["min_level"], 9);
        assert_eq!(get_json_path(&row, &path), Some(&JsonValue::from(9)));
    }

    #[test]
    fn format_list_value_resolves_reference_names() {
        let catalog = SchemaCatalog::load(Path::new("protobuf"), "tables.proto").unwrap();
        let task = catalog.find_table("TaskTable").unwrap();
        let field = task.find_field("rewards").unwrap();
        let mut names = BTreeMap::new();
        let mut items = BTreeMap::new();
        items.insert("1001".to_string(), "金币".to_string());
        items.insert("2001".to_string(), "精钢矿镐".to_string());
        names.insert("ItemTable".to_string(), items);
        let value = serde_json::json!([
            {"item_id": 1001, "count": 500},
            {"item_id": 2001, "count": 1}
        ]);
        let text = format_list_value(field, &value, &names);
        assert!(text.starts_with("2 项 · "), "{text}");
        assert!(text.contains("#1001 金币"), "{text}");
        assert!(text.contains("#2001 精钢矿镐"), "{text}");
        assert!(text.contains("×500"), "{text}");
    }

    #[test]
    fn undo_stack_roundtrip_and_limit() {
        fn entry(n: i64) -> UndoEntry {
            UndoEntry::Update {
                table_name: "T".to_string(),
                pk: n.to_string(),
                before: serde_json::json!({"id": n, "v": 1}),
                after: serde_json::json!({"id": n, "v": 2}),
                label: format!("edit {n}"),
            }
        }
        let mut stack = UndoStack::default();
        assert!(!stack.can_undo() && !stack.can_redo());
        for n in 0..70 {
            stack.push(entry(n));
        }
        assert_eq!(stack.undo_len(), UndoStack::MAX_LEN);
        let last = stack.pop_undo().unwrap();
        assert_eq!(last.label(), "edit 69");
        stack.push_redo(last);
        assert!(stack.can_redo());
        assert_eq!(stack.peek_redo().unwrap().label(), "edit 69");
        let redone = stack.pop_redo().unwrap();
        stack.push_undo_only(redone);
        assert_eq!(stack.peek_undo().unwrap().label(), "edit 69");

        // A fresh edit invalidates the redo branch.
        stack.push(entry(100));
        assert!(!stack.can_redo());
        stack.clear();
        assert!(!stack.can_undo());
    }
}

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use prost::Message;
use prost_reflect::{
    DynamicMessage, FieldDescriptor, Kind, MessageDescriptor, ReflectMessage, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::schema::{
    EnumSchema, ExportScope, FieldKind, FieldSchema, ListItemKind, RefSchema, ScalarType,
    SchemaCatalog, TableSchema,
};
use crate::storage::ConfigDb;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportTableEntry {
    pub table: String,
    pub file: String,
    pub row_count: usize,
    pub byte_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportManifest {
    pub package: String,
    pub target: String,
    pub tables: Vec<ExportTableEntry>,
}

/// 校验 SQLite 全库数据并将每张表导出为标准 Protobuf 二进制 `.bytes` 文件（默认导出全量字段）
pub fn export_all_bytes(
    db: &ConfigDb,
    catalog: &SchemaCatalog,
    out_dir: &Path,
) -> Result<ExportManifest> {
    export_all_bytes_scoped(db, catalog, out_dir, ExportScope::All)
}

/// 按导出端（`All` / `Client('c')` / `Server('s')`）裁剪字段并导出标准 Protobuf `.bytes`
pub fn export_all_bytes_scoped(
    db: &ConfigDb,
    catalog: &SchemaCatalog,
    out_dir: &Path,
    scope: ExportScope,
) -> Result<ExportManifest> {
    // 导出前强制全库校验，禁止导出非法或断链配置
    db.validate_all(catalog)
        .context("导出前数据校验失败，已中止导出")?;

    std::fs::create_dir_all(out_dir)
        .with_context(|| format!("创建导出目录失败: {}", out_dir.display()))?;

    let mut entries = Vec::with_capacity(catalog.tables.len());

    for table in &catalog.tables {
        let rows = db.query_rows(catalog, &table.name, None)?;
        let table_desc = catalog
            .pool
            .get_message_by_name(&table.table_full_name)
            .ok_or_else(|| anyhow!("DescriptorPool 中未找到表消息 {}", table.table_full_name))?;
        let row_desc = catalog
            .pool
            .get_message_by_name(&table.row_full_name)
            .ok_or_else(|| anyhow!("DescriptorPool 中未找到行消息 {}", table.row_full_name))?;
        let list_field = table_desc
            .get_field_by_name(&table.list_field_name)
            .ok_or_else(|| {
                anyhow!(
                    "表消息 {} 中未找到列表字段 {}",
                    table.table_full_name,
                    table.list_field_name
                )
            })?;

        let mut encoded_rows = Vec::with_capacity(rows.len());
        for row_json in &rows {
            let row_msg = json_to_dynamic_message(&row_desc, &table.fields, row_json, scope)?;
            encoded_rows.push(Value::Message(row_msg));
        }

        let mut table_msg = DynamicMessage::new(table_desc);
        table_msg.set_field(&list_field, Value::List(encoded_rows));

        let bytes = table_msg.encode_to_vec();
        let file_name = format!("{}.bytes", table.name);
        let file_path: PathBuf = out_dir.join(&file_name);
        std::fs::write(&file_path, &bytes)
            .with_context(|| format!("写入导出文件失败: {}", file_path.display()))?;

        entries.push(ExportTableEntry {
            table: table.name.clone(),
            file: file_name,
            row_count: rows.len(),
            byte_size: bytes.len(),
        });
    }

    let manifest = ExportManifest {
        package: catalog.package.clone(),
        target: scope.as_str().to_string(),
        tables: entries,
    };

    let manifest_path = out_dir.join("manifest.json");
    std::fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)
        .with_context(|| format!("写入 manifest.json 失败: {}", manifest_path.display()))?;

    Ok(manifest)
}

/// 解码任意导出的 `.bytes` 文件并转为可读 JSON，用于验证与调试
pub fn inspect_bytes(
    catalog: &SchemaCatalog,
    table_name: &str,
    bytes_path: &Path,
) -> Result<JsonValue> {
    let table = catalog
        .find_table(table_name)
        .ok_or_else(|| anyhow!("未知配置表: {table_name}"))?;
    let table_desc = catalog
        .pool
        .get_message_by_name(&table.table_full_name)
        .ok_or_else(|| anyhow!("DescriptorPool 中未找到 {}", table.table_full_name))?;
    let raw = std::fs::read(bytes_path)
        .with_context(|| format!("读取 bytes 文件失败: {}", bytes_path.display()))?;
    let msg = DynamicMessage::decode(table_desc, raw.as_slice())
        .with_context(|| format!("Protobuf 解码 {} 失败", bytes_path.display()))?;

    Ok(dynamic_message_to_json(&msg))
}

fn json_to_dynamic_message(
    msg_desc: &MessageDescriptor,
    fields: &[FieldSchema],
    json: &JsonValue,
    scope: ExportScope,
) -> Result<DynamicMessage> {
    let obj = json
        .as_object()
        .ok_or_else(|| anyhow!("消息 {} 期望 JSON Object", msg_desc.full_name()))?;
    let mut msg = DynamicMessage::new(msg_desc.clone());

    for f in fields {
        if !f.export.matches_scope(scope) {
            continue;
        }
        let fd = msg_desc
            .get_field_by_name(&f.name)
            .ok_or_else(|| anyhow!("消息 {} 缺少字段 {}", msg_desc.full_name(), f.name))?;
        let Some(val) = obj.get(&f.name) else {
            continue;
        };
        if val.is_null() {
            continue;
        }

        match &f.kind {
            FieldKind::Scalar(st)
            | FieldKind::Ref(RefSchema {
                scalar_type: st, ..
            }) => {
                msg.set_field(&fd, json_to_proto_scalar(*st, val)?);
            }
            FieldKind::Enum(en) => {
                let num = en.resolve_json(val)?;
                msg.set_field(&fd, Value::EnumNumber(num));
            }
            FieldKind::Object(sub_schema) => {
                let sub_desc = match fd.kind() {
                    Kind::Message(m) => m,
                    _ => bail!("字段 {} 期望 message 类型", f.name),
                };
                let sub_msg = json_to_dynamic_message(&sub_desc, &sub_schema.fields, val, scope)?;
                msg.set_field(&fd, Value::Message(sub_msg));
            }
            FieldKind::List(item_kind) => {
                let arr = val
                    .as_array()
                    .ok_or_else(|| anyhow!("字段 {} 期望数组", f.name))?;
                let mut list = Vec::with_capacity(arr.len());
                for elem in arr {
                    let pv = match item_kind.as_ref() {
                        ListItemKind::Scalar(st)
                        | ListItemKind::Ref(RefSchema {
                            scalar_type: st, ..
                        }) => json_to_proto_scalar(*st, elem)?,
                        ListItemKind::Enum(en) => Value::EnumNumber(en.resolve_json(elem)?),
                        ListItemKind::Object(sub_schema) => {
                            let sub_desc = match fd.kind() {
                                Kind::Message(m) => m,
                                _ => bail!("列表字段 {} 期望 message 元素", f.name),
                            };
                            Value::Message(json_to_dynamic_message(
                                &sub_desc,
                                &sub_schema.fields,
                                elem,
                                scope,
                            )?)
                        }
                    };
                    list.push(pv);
                }
                msg.set_field(&fd, Value::List(list));
            }
        }
    }

    Ok(msg)
}

fn json_to_proto_scalar(st: ScalarType, v: &JsonValue) -> Result<Value> {
    Ok(match st {
        ScalarType::Int32 => {
            Value::I32(v.as_i64().ok_or_else(|| anyhow!("期望 int32，实际 {v}"))? as i32)
        }
        ScalarType::Int64 => Value::I64(v.as_i64().ok_or_else(|| anyhow!("期望 int64，实际 {v}"))?),
        ScalarType::Uint32 => {
            Value::U32(v.as_u64().ok_or_else(|| anyhow!("期望 uint32，实际 {v}"))? as u32)
        }
        ScalarType::Uint64 => {
            Value::U64(v.as_u64().ok_or_else(|| anyhow!("期望 uint64，实际 {v}"))?)
        }
        ScalarType::Float => {
            Value::F32(v.as_f64().ok_or_else(|| anyhow!("期望 float，实际 {v}"))? as f32)
        }
        ScalarType::Double => {
            Value::F64(v.as_f64().ok_or_else(|| anyhow!("期望 double，实际 {v}"))?)
        }
        ScalarType::Bool => Value::Bool(v.as_bool().ok_or_else(|| anyhow!("期望 bool，实际 {v}"))?),
        ScalarType::String => Value::String(
            v.as_str()
                .ok_or_else(|| anyhow!("期望 string，实际 {v}"))?
                .to_string(),
        ),
        ScalarType::Bytes => {
            let arr = v
                .as_array()
                .ok_or_else(|| anyhow!("期望 bytes 数组，实际 {v}"))?;
            let bytes: Result<Vec<u8>> = arr
                .iter()
                .map(|b| Ok(b.as_u64().ok_or_else(|| anyhow!("非法字节值: {b}"))? as u8))
                .collect();
            Value::Bytes(bytes?.into())
        }
    })
}

fn dynamic_message_to_json(msg: &DynamicMessage) -> JsonValue {
    let mut map = JsonMap::new();
    for field in msg.descriptor().fields() {
        let val = msg.get_field(&field);
        map.insert(
            field.name().to_string(),
            proto_value_to_json(&field, val.as_ref()),
        );
    }
    JsonValue::Object(map)
}

fn proto_value_to_json(field: &FieldDescriptor, val: &Value) -> JsonValue {
    match val {
        Value::Bool(b) => JsonValue::Bool(*b),
        Value::I32(i) => JsonValue::from(*i),
        Value::I64(i) => JsonValue::from(*i),
        Value::U32(u) => JsonValue::from(*u),
        Value::U64(u) => JsonValue::from(*u),
        Value::F32(f) => JsonValue::from(*f),
        Value::F64(f) => JsonValue::from(*f),
        Value::String(s) => JsonValue::String(s.clone()),
        Value::Bytes(b) => JsonValue::Array(b.iter().map(|x| JsonValue::from(*x)).collect()),
        Value::EnumNumber(n) => {
            if let Kind::Enum(en) = field.kind()
                && let Some(ev) = en.get_value(*n)
            {
                return JsonValue::String(ev.name().to_string());
            }
            JsonValue::from(*n)
        }
        Value::Message(m) => dynamic_message_to_json(m),
        Value::List(items) => JsonValue::Array(
            items
                .iter()
                .map(|item| proto_value_to_json(field, item))
                .collect(),
        ),
        Value::Map(_) => JsonValue::Null,
    }
}

#[allow(dead_code)]
fn _keep_imports(_: &EnumSchema, _: &TableSchema) {}

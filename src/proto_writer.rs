use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::schema::{
    EnumSchema, ExportTarget, FieldKind, FieldSchema, ListItemKind, ObjectSchema, RefSchema,
    ScalarType, SchemaCatalog, TableSchema, folder_ancestors, normalize_folder_path,
    validate_folder_path,
};

#[derive(Debug, Clone)]
pub struct EditableEnum {
    pub name: String,
    pub owner_message: Option<String>,
    pub variants: Vec<(String, i32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditableFieldType {
    Scalar(ScalarType),
    Enum(String),
    Ref {
        scalar_type: ScalarType,
        target_table: String,
        target_field: String,
        filter: String,
    },
    Object(String),
    ListScalar(ScalarType),
    ListEnum(String),
    ListRef {
        scalar_type: ScalarType,
        target_table: String,
        target_field: String,
        filter: String,
    },
    ListObject(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditableField {
    pub name: String,
    pub number: u32,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub auto_increment_start: Option<i64>,
    pub index: bool,
    pub export: ExportTarget,
    pub desc: String,
    pub field_type: EditableFieldType,
}

#[derive(Debug, Clone)]
pub struct EditableMessage {
    pub name: String,
    pub is_table_row: bool,
    pub fields: Vec<EditableField>,
    pub nested_enums: Vec<EditableEnum>,
}

#[derive(Debug, Clone)]
pub struct EditableTable {
    pub name: String,
    pub desc: String,
    pub folder: String,
    /// 侧边栏显示顺序；None 表示沿用声明顺序。
    pub order: Option<i32>,
    pub list_field_name: String,
    pub row_message_name: String,
}

#[derive(Debug, Clone)]
pub struct ProtoWorkspace {
    pub package: String,
    pub top_enums: Vec<EditableEnum>,
    pub messages: Vec<EditableMessage>,
    pub tables: Vec<EditableTable>,
    /// `tables.proto` 文件级目录元数据（含空目录），始终保存完整祖先链。
    pub folders: Vec<String>,
}

impl ProtoWorkspace {
    /// 从已加载的 `SchemaCatalog` 提取完整的可编辑模型，并保留 `.proto` 原始声明顺序以保证 Git Diff 最小化
    pub fn from_catalog(catalog: &SchemaCatalog) -> Self {
        let mut enum_order = Vec::new();
        let mut msg_order = Vec::new();
        let mut table_order = Vec::new();

        for file in &catalog.fds.file {
            let fname = file.name.as_deref().unwrap_or("");
            if fname.starts_with("google/protobuf/") || fname.ends_with("luban_evo.proto") {
                continue;
            }
            if fname.ends_with("tables.proto") {
                for m in &file.message_type {
                    if let Some(n) = &m.name {
                        table_order.push(n.clone());
                    }
                }
            } else {
                for e in &file.enum_type {
                    if let Some(n) = &e.name {
                        enum_order.push(n.clone());
                    }
                }
                for m in &file.message_type {
                    if let Some(n) = &m.name {
                        msg_order.push(n.clone());
                    }
                }
            }
        }

        // 顶层枚举与嵌套枚举分离
        let mut top_enum_map: BTreeMap<String, EditableEnum> = BTreeMap::new();
        let mut nested_enum_map: BTreeMap<String, Vec<EditableEnum>> = BTreeMap::new();
        for en in &catalog.enums {
            let ed = EditableEnum {
                name: en.name.clone(),
                owner_message: en.owner_message.clone(),
                variants: en.variants.clone(),
            };
            if let Some(owner) = &en.owner_message {
                nested_enum_map.entry(owner.clone()).or_default().push(ed);
            } else {
                top_enum_map.insert(en.name.clone(), ed);
            }
        }

        let mut top_enums = Vec::new();
        let mut used_enums = HashSet::new();
        for name in enum_order {
            if let Some(e) = top_enum_map.remove(&name) {
                used_enums.insert(name);
                top_enums.push(e);
            }
        }
        for (_, e) in top_enum_map {
            top_enums.push(e);
        }

        // 值对象消息 + 表行消息
        let mut msg_map: BTreeMap<String, EditableMessage> = BTreeMap::new();
        for obj in &catalog.value_objects {
            msg_map.insert(
                obj.name.clone(),
                EditableMessage {
                    name: obj.name.clone(),
                    is_table_row: false,
                    fields: obj.fields.iter().map(field_schema_to_editable).collect(),
                    nested_enums: nested_enum_map.remove(&obj.name).unwrap_or_default(),
                },
            );
        }
        for tbl in &catalog.tables {
            msg_map.insert(
                tbl.row_message_name.clone(),
                EditableMessage {
                    name: tbl.row_message_name.clone(),
                    is_table_row: true,
                    fields: tbl.fields.iter().map(field_schema_to_editable).collect(),
                    nested_enums: nested_enum_map
                        .remove(&tbl.row_message_name)
                        .unwrap_or_default(),
                },
            );
        }

        let mut messages = Vec::new();
        for name in msg_order {
            if let Some(m) = msg_map.remove(&name) {
                messages.push(m);
            }
        }
        for (_, m) in msg_map {
            messages.push(m);
        }

        // 表包装消息
        let mut table_map: BTreeMap<String, EditableTable> = BTreeMap::new();
        for t in &catalog.tables {
            table_map.insert(
                t.name.clone(),
                EditableTable {
                    name: t.name.clone(),
                    desc: t.desc.clone(),
                    folder: t.folder.clone(),
                    order: t.display_order,
                    list_field_name: t.list_field_name.clone(),
                    row_message_name: t.row_message_name.clone(),
                },
            );
        }
        let mut tables = Vec::new();
        for name in table_order {
            if let Some(t) = table_map.remove(&name) {
                tables.push(t);
            }
        }
        for (_, t) in table_map {
            tables.push(t);
        }

        Self {
            package: catalog.package.clone(),
            top_enums,
            messages,
            tables,
            folders: catalog.folders.clone(),
        }
    }

    pub fn upsert_top_enum(&mut self, en: EditableEnum) -> Result<()> {
        validate_proto_type_name(&en.name, "枚举名")?;
        if en.variants.is_empty() {
            bail!(
                "枚举 '{}' 至少需要一个枚举项（且首项编号必须为 0）",
                en.name
            );
        }
        if !en.variants.iter().any(|(_, num)| *num == 0) {
            bail!("Proto3 要求枚举 '{}' 必须包含编号为 0 的默认项", en.name);
        }
        for (vname, _) in &en.variants {
            validate_proto_type_name(vname, "枚举项名")?;
        }
        if let Some(existing) = self.top_enums.iter_mut().find(|e| e.name == en.name) {
            *existing = en;
        } else {
            self.top_enums.push(en);
        }
        Ok(())
    }

    pub fn upsert_value_object(&mut self, name: String, fields: Vec<EditableField>) -> Result<()> {
        validate_proto_type_name(&name, "值对象名称")?;
        if fields.is_empty() {
            bail!("值对象 '{name}' 至少需要定义一个字段");
        }
        validate_fields_basic(&name, &fields, false)?;

        if let Some(existing) = self.messages.iter_mut().find(|m| m.name == name) {
            if existing.is_table_row {
                bail!("名称 '{name}' 已被某配置表行结构占用，不能作为值对象覆盖");
            }
            existing.fields = fields;
        } else {
            // 将新值对象放在所有表行消息之前，保持结构清晰（先定义后使用）
            let insert_pos = self
                .messages
                .iter()
                .position(|m| m.is_table_row)
                .unwrap_or(self.messages.len());
            self.messages.insert(
                insert_pos,
                EditableMessage {
                    name,
                    is_table_row: false,
                    fields,
                    nested_enums: Vec::new(),
                },
            );
        }
        Ok(())
    }

    pub fn add_table(
        &mut self,
        mut table: EditableTable,
        row_fields: Vec<EditableField>,
    ) -> Result<()> {
        validate_proto_type_name(&table.name, "配置表名称")?;
        validate_proto_type_name(&table.row_message_name, "行结构名称")?;
        validate_proto_field_name(&table.list_field_name, "表列表字段名")?;
        if self.tables.iter().any(|t| t.name == table.name) {
            bail!("配置表 '{}' 已存在", table.name);
        }
        if self
            .messages
            .iter()
            .any(|m| m.name == table.row_message_name)
        {
            bail!("消息 '{}' 已存在，请更换行结构名称", table.row_message_name);
        }
        validate_fields_basic(&table.row_message_name, &row_fields, true)?;
        table.folder = normalize_folder_path(&table.folder);

        self.messages.push(EditableMessage {
            name: table.row_message_name.clone(),
            is_table_row: true,
            fields: row_fields,
            nested_enums: Vec::new(),
        });
        let folder = table.folder.clone();
        self.tables.push(table);
        self.register_folder_path(&folder);
        Ok(())
    }

    pub fn update_table_meta(
        &mut self,
        table_name: &str,
        folder: String,
        desc: String,
    ) -> Result<()> {
        let tbl = self
            .tables
            .iter_mut()
            .find(|t| t.name == table_name)
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        let normalized_folder = normalize_folder_path(&folder);
        tbl.folder = normalized_folder.clone();
        tbl.desc = desc.trim().to_string();
        self.register_folder_path(&normalized_folder);
        Ok(())
    }

    fn all_folder_set(&self) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        for folder in &self.folders {
            set.extend(folder_ancestors(folder));
        }
        for table in &self.tables {
            set.extend(folder_ancestors(&table.folder));
        }
        set
    }

    fn register_folder_path(&mut self, folder: &str) {
        let mut set = self.all_folder_set();
        set.extend(folder_ancestors(folder));
        self.folders = set.into_iter().collect();
    }

    /// 新建目录（支持在名称里用 `/` 一次建多级目录）；返回完整目录路径。
    /// 目录为空也保存在 `tables.proto` 的 `(luban_evo.folders)` 选项里。
    pub fn create_folder(&mut self, parent: &str, name: &str) -> Result<String> {
        let parent = normalize_folder_path(parent);
        let raw_name = name.trim();
        if raw_name.is_empty() {
            bail!("请填写目录名");
        }
        let relative = validate_folder_path(raw_name)?;
        let full = if parent.is_empty() {
            relative
        } else {
            format!("{parent}/{relative}")
        };
        let all = self.all_folder_set();
        if all.contains(&full) {
            bail!("目录 '{full}' 已存在");
        }
        if !parent.is_empty() && !all.contains(&parent) {
            bail!("上级目录 '{parent}' 不存在");
        }
        self.folders = all
            .into_iter()
            .chain(folder_ancestors(&full))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Ok(full)
    }

    /// 重命名目录（只改目录自身最后一段），同步替换其所有子目录路径以及
    /// 该目录树内每张表的 `folder` 前缀。返回新的完整目录路径。
    pub fn rename_folder(&mut self, old_path: &str, new_name: &str) -> Result<String> {
        let old_path = normalize_folder_path(old_path);
        if old_path.is_empty() {
            bail!("不能重命名根目录");
        }
        let all = self.all_folder_set();
        if !all.contains(&old_path) {
            bail!("目录 '{old_path}' 不存在");
        }
        let new_name = new_name.trim();
        if new_name.is_empty() {
            bail!("请填写目录名");
        }
        if new_name.contains('/') || new_name.contains('\\') {
            bail!("目录名不能包含 /");
        }
        let new_name = validate_folder_path(new_name)?;
        let parent = old_path
            .rsplit_once('/')
            .map(|(parent, _)| parent)
            .unwrap_or("");
        let new_path = if parent.is_empty() {
            new_name
        } else {
            format!("{parent}/{new_name}")
        };
        if new_path == old_path {
            return Ok(old_path);
        }
        if all.contains(&new_path) {
            bail!("目录 '{new_path}' 已存在");
        }
        let old_prefix = format!("{old_path}/");
        let rebase = |path: &str| -> Option<String> {
            if path == old_path {
                Some(new_path.clone())
            } else {
                path.strip_prefix(&old_prefix)
                    .map(|rest| format!("{new_path}/{rest}"))
            }
        };
        let mut next_folders = BTreeSet::new();
        for folder in all {
            next_folders.extend(folder_ancestors(&rebase(&folder).unwrap_or(folder)));
        }
        for table in &mut self.tables {
            if let Some(path) = rebase(&table.folder) {
                table.folder = path;
            }
        }
        self.folders = next_folders.into_iter().collect();
        Ok(new_path)
    }

    /// 删除目录及其所有子目录。目录树内的表不会被删除，而是移到被删目录的
    /// 上一级目录；返回移动的表数量。
    pub fn delete_folder(&mut self, path: &str) -> Result<usize> {
        let path = normalize_folder_path(path);
        if path.is_empty() {
            bail!("不能删除根目录");
        }
        let all = self.all_folder_set();
        if !all.contains(&path) {
            bail!("目录 '{path}' 不存在");
        }
        let parent = path
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_default();
        let prefix = format!("{path}/");
        let mut moved = 0usize;
        for table in &mut self.tables {
            if table.folder == path || table.folder.starts_with(&prefix) {
                table.folder = parent.clone();
                moved += 1;
            }
        }
        self.folders = all
            .into_iter()
            .filter(|folder| folder != &path && !folder.starts_with(&prefix))
            .collect();
        Ok(moved)
    }

    /// 侧边栏展示顺序（显式 order 优先，未设置的表排在最后，再按声明顺序）。
    pub fn table_names_in_display_order(&self) -> Vec<String> {
        let mut indexed: Vec<(usize, &EditableTable)> = self.tables.iter().enumerate().collect();
        indexed.sort_by_key(|(idx, table)| (table.order.unwrap_or(i32::MAX), *idx));
        indexed
            .into_iter()
            .map(|(_, table)| table.name.clone())
            .collect()
    }

    /// 重命名配置表标识本身：同步更新所有外键与列表引用中的 `table`，不修改行结构名、
    /// 表列表字段名或任何数据值。落盘与 SQLite 重命名由应用层在同一事务流程中完成。
    pub fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<()> {
        if old_name == new_name {
            return Ok(());
        }
        validate_proto_type_name(new_name, "配置表名称")?;
        let table_idx = self
            .tables
            .iter()
            .position(|table| table.name == old_name)
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {old_name}"))?;
        if self
            .tables
            .iter()
            .any(|candidate| candidate.name == new_name)
        {
            bail!("配置表 '{new_name}' 已存在");
        }
        if self.messages.iter().any(|message| message.name == new_name) {
            bail!("消息 '{new_name}' 已存在，不能用作配置表名称");
        }
        if self.top_enums.iter().any(|en| en.name == new_name) {
            bail!("枚举 '{new_name}' 已存在，不能用作配置表名称");
        }

        self.tables[table_idx].name = new_name.to_string();
        for message in &mut self.messages {
            for field in &mut message.fields {
                match &mut field.field_type {
                    EditableFieldType::Ref { target_table, .. }
                    | EditableFieldType::ListRef { target_table, .. }
                        if target_table == old_name =>
                    {
                        *target_table = new_name.to_string();
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// 删除一张未被引用的配置表（同时移除其行消息定义）。是否被引用、至少保留一张表
    /// 等安全约束都在修改内存模型前检查，失败时不会留下半成品。
    pub fn delete_table(&mut self, table_name: &str) -> Result<()> {
        let idx = self
            .tables
            .iter()
            .position(|table| table.name == table_name)
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        if self.tables.len() <= 1 {
            bail!("至少保留一张配置表");
        }
        let row_name = self.tables[idx].row_message_name.clone();
        let mut referencing: Vec<String> = self
            .messages
            .iter()
            .filter(|message| {
                message
                    .fields
                    .iter()
                    .any(|field| editable_field_targets(&field.field_type, table_name))
            })
            .map(|message| message.name.clone())
            .collect();
        referencing.sort();
        referencing.dedup();
        if !referencing.is_empty() {
            bail!(
                "配置表 '{table_name}' 仍被引用，无法删除（引用方：{}）",
                referencing.join("、")
            );
        }
        if self.messages.iter().any(|message| {
            message.fields.iter().any(|field| match &field.field_type {
                EditableFieldType::Object(name) | EditableFieldType::ListObject(name) => {
                    name == table_name || name == &row_name
                }
                _ => false,
            })
        }) {
            bail!("配置表 '{table_name}' 仍被对象字段引用，无法删除");
        }

        self.tables.remove(idx);
        self.messages
            .retain(|message| !(message.is_table_row && message.name == row_name));
        Ok(())
    }

    /// 拖放移动：把 `table_name` 放入 `target_folder`；若给出 `before_table`，插到该表之前，
    /// 否则追加到目标目录末尾。返回 false 表示展示顺序与目录均未发生变化。
    pub fn move_table(
        &mut self,
        table_name: &str,
        target_folder: &str,
        before_table: Option<&str>,
    ) -> Result<bool> {
        let target_folder = normalize_folder_path(target_folder);
        let source_folder = self
            .tables
            .iter()
            .find(|table| table.name == table_name)
            .map(|table| table.folder.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        if before_table == Some(table_name) {
            return Ok(false);
        }
        let before_name = if let Some(name) = before_table {
            let target = self
                .tables
                .iter()
                .find(|table| table.name == name)
                .ok_or_else(|| anyhow::anyhow!("未找到目标配置表: {name}"))?;
            if target.folder != target_folder {
                bail!("目标配置表不在指定目录中");
            }
            Some(name)
        } else {
            None
        };

        let folder_for_registry = target_folder.clone();
        let original_order = self.table_names_in_display_order();
        let mut order = original_order.clone();
        order.retain(|name| name != table_name);
        let insert_at = match before_name {
            Some(name) => order
                .iter()
                .position(|candidate| candidate == name)
                .ok_or_else(|| anyhow::anyhow!("未找到目标配置表: {name}"))?,
            None => order
                .iter()
                .rposition(|candidate| {
                    self.tables
                        .iter()
                        .find(|table| table.name == *candidate)
                        .is_some_and(|table| table.folder == target_folder)
                })
                .map(|last| last + 1)
                .unwrap_or(order.len()),
        };
        order.insert(insert_at, table_name.to_string());
        if source_folder == target_folder && order == original_order {
            return Ok(false);
        }

        if let Some(table) = self
            .tables
            .iter_mut()
            .find(|table| table.name == table_name)
        {
            table.folder = target_folder;
        }
        for (rank, name) in order.iter().enumerate() {
            if let Some(table) = self.tables.iter_mut().find(|table| table.name == *name) {
                table.order = Some(rank as i32);
            }
        }
        self.register_folder_path(&folder_for_registry);
        Ok(true)
    }

    pub fn add_field_to_table(&mut self, table_name: &str, mut field: EditableField) -> Result<()> {
        validate_proto_field_name(&field.name, "字段名")?;
        let row_name = self
            .tables
            .iter()
            .find(|t| t.name == table_name)
            .map(|t| t.row_message_name.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        let msg = self
            .messages
            .iter_mut()
            .find(|m| m.name == row_name)
            .ok_or_else(|| anyhow::anyhow!("未找到行消息: {row_name}"))?;

        if msg.fields.iter().any(|f| f.name == field.name) {
            bail!("表 {table_name} 已存在同名字段 '{}'", field.name);
        }
        let next_tag = msg.fields.iter().map(|f| f.number).max().unwrap_or(0) + 1;
        field.number = next_tag;
        msg.fields.push(field);
        Ok(())
    }

    pub fn table_field(&self, table_name: &str, field_name: &str) -> Option<EditableField> {
        let row_name = self
            .tables
            .iter()
            .find(|table| table.name == table_name)?
            .row_message_name
            .clone();
        self.messages
            .iter()
            .find(|message| message.name == row_name)?
            .fields
            .iter()
            .find(|field| field.name == field_name)
            .cloned()
    }

    /// 修改表头字段。字段编号与主键 / 自增身份保持不变；改名主键时同步更新所有
    /// 外键和列表引用中的 `target_field`。字段类型的存储兼容性由调用方通过 SQLite
    /// 快照迁移处理，主键类型则直接禁止变更（涉及全库外键与子表 `_parent_id`）。
    pub fn update_table_field(
        &mut self,
        table_name: &str,
        field_name: &str,
        mut updated: EditableField,
    ) -> Result<()> {
        validate_proto_field_name(&updated.name, "字段名")?;
        let row_name = self
            .tables
            .iter()
            .find(|table| table.name == table_name)
            .map(|table| table.row_message_name.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        let msg_idx = self
            .messages
            .iter()
            .position(|message| message.name == row_name)
            .ok_or_else(|| anyhow::anyhow!("未找到行消息: {row_name}"))?;
        let field_idx = self.messages[msg_idx]
            .fields
            .iter()
            .position(|field| field.name == field_name)
            .ok_or_else(|| anyhow::anyhow!("表 {table_name} 中未找到字段 '{field_name}'"))?;
        let old = self.messages[msg_idx].fields[field_idx].clone();

        updated.number = old.number;
        if updated.primary_key != old.primary_key || updated.auto_increment != old.auto_increment {
            bail!("修改字段时不能变更主键或整数自增设置");
        }
        if old.primary_key && !editable_field_storage_type_eq(&old.field_type, &updated.field_type)
        {
            bail!("主键字段类型不可修改（涉及全库外键与子表关联）");
        }
        if self.messages[msg_idx]
            .fields
            .iter()
            .enumerate()
            .any(|(idx, field)| idx != field_idx && field.name == updated.name)
        {
            bail!("表 {table_name} 已存在同名字段 '{}'", updated.name);
        }

        let mut next_fields = self.messages[msg_idx].fields.clone();
        next_fields[field_idx] = updated.clone();
        validate_fields_basic(&row_name, &next_fields, true)?;
        self.messages[msg_idx].fields = next_fields;

        if old.name != updated.name {
            for message in &mut self.messages {
                for field in &mut message.fields {
                    match &mut field.field_type {
                        EditableFieldType::Ref {
                            target_table,
                            target_field,
                            ..
                        }
                        | EditableFieldType::ListRef {
                            target_table,
                            target_field,
                            ..
                        } if target_table == table_name && target_field == &old.name => {
                            *target_field = updated.name.clone();
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    /// 删除非主键字段。主键是行身份与外键的基础；涉及它的修改应通过新建表完成。
    /// 引用过滤条件表达式中若使用旧字段名，后续完整 Schema 校验会拦截并回滚。
    pub fn delete_table_field(&mut self, table_name: &str, field_name: &str) -> Result<()> {
        let row_name = self
            .tables
            .iter()
            .find(|table| table.name == table_name)
            .map(|table| table.row_message_name.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        let msg_idx = self
            .messages
            .iter()
            .position(|message| message.name == row_name)
            .ok_or_else(|| anyhow::anyhow!("未找到行消息: {row_name}"))?;
        let field_idx = self.messages[msg_idx]
            .fields
            .iter()
            .position(|field| field.name == field_name)
            .ok_or_else(|| anyhow::anyhow!("表 {table_name} 中未找到字段 '{field_name}'"))?;
        if self.messages[msg_idx].fields[field_idx].primary_key {
            bail!("主键字段不可删除");
        }
        let mut next_fields = self.messages[msg_idx].fields.clone();
        next_fields.remove(field_idx);
        validate_fields_basic(&row_name, &next_fields, true)?;
        self.messages[msg_idx].fields = next_fields;
        Ok(())
    }

    /// 用一个完整的表头草稿替换行消息字段（表结构页的显式「保存」入口）。
    /// 允许字段改名、类型 / 选项修改、删除、添加与重排；字段编号保持不变，
    /// 主键字段必须保留原编号、类型与自增身份。主键改名会同步更新所有引用。
    pub fn replace_table_fields(
        &mut self,
        table_name: &str,
        new_fields: Vec<EditableField>,
    ) -> Result<()> {
        let row_name = self
            .tables
            .iter()
            .find(|table| table.name == table_name)
            .map(|table| table.row_message_name.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        let msg_idx = self
            .messages
            .iter()
            .position(|message| message.name == row_name)
            .ok_or_else(|| anyhow::anyhow!("未找到行消息: {row_name}"))?;
        validate_fields_basic(&row_name, &new_fields, true)?;

        let old_pk = self.messages[msg_idx]
            .fields
            .iter()
            .find(|field| field.primary_key)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("配置表 {table_name} 缺少主键字段"))?;
        let mut primary_keys = new_fields.iter().filter(|field| field.primary_key);
        let new_pk = primary_keys
            .next()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("保存表结构时不能删除主键字段 '{}'", old_pk.name))?;
        if primary_keys.next().is_some() {
            bail!("表 {table_name} 只能保留一个主键字段");
        }
        if old_pk.number != new_pk.number
            || old_pk.auto_increment != new_pk.auto_increment
            || !editable_field_storage_type_eq(&old_pk.field_type, &new_pk.field_type)
        {
            bail!("保存表结构时不能替换主键字段，也不能修改主键类型或自增身份");
        }
        if new_fields
            .iter()
            .any(|field| field.auto_increment && field.number != new_pk.number)
        {
            bail!("表 {table_name} 只有主键字段可以启用 auto_increment");
        }

        if old_pk.name != new_pk.name {
            for message in &mut self.messages {
                for field in &mut message.fields {
                    match &mut field.field_type {
                        EditableFieldType::Ref {
                            target_table,
                            target_field,
                            ..
                        }
                        | EditableFieldType::ListRef {
                            target_table,
                            target_field,
                            ..
                        } if target_table == table_name && target_field == &old_pk.name => {
                            *target_field = new_pk.name.clone();
                        }
                        _ => {}
                    }
                }
            }
        }
        self.messages[msg_idx].fields = new_fields;
        Ok(())
    }

    pub fn update_table_field_export(
        &mut self,
        table_name: &str,
        field_name: &str,
        export: ExportTarget,
    ) -> Result<()> {
        let changed =
            self.update_field_export_by_path(table_name, &[field_name.to_string()], export)?;
        if !changed {
            // 与旧实现一致：无论是否原本就是目标值，都确认字段存在。
            return Ok(());
        }
        Ok(())
    }

    /// 按字段路径更新导出端（支持表头展平出来的值对象子字段）。
    /// 返回 false 表示目标字段已经是该导出端（无需写盘）。
    pub fn update_field_export_by_path(
        &mut self,
        table_name: &str,
        path: &[String],
        export: ExportTarget,
    ) -> Result<bool> {
        if path.is_empty() {
            bail!("字段路径不能为空");
        }
        let mut msg_name = self
            .tables
            .iter()
            .find(|t| t.name == table_name)
            .map(|t| t.row_message_name.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        for (idx, seg) in path.iter().enumerate() {
            let msg_idx = self
                .messages
                .iter()
                .position(|m| m.name == msg_name)
                .ok_or_else(|| anyhow::anyhow!("未找到行/对象消息: {msg_name}"))?;
            let field_idx = self.messages[msg_idx]
                .fields
                .iter()
                .position(|f| f.name == *seg)
                .ok_or_else(|| anyhow::anyhow!("消息 {msg_name} 中未找到字段 '{seg}'"))?;
            let is_last = idx + 1 == path.len();
            if is_last {
                if self.messages[msg_idx].fields[field_idx].export == export {
                    return Ok(false);
                }
                self.messages[msg_idx].fields[field_idx].export = export;
                return Ok(true);
            }
            let next = match &self.messages[msg_idx].fields[field_idx].field_type {
                EditableFieldType::Object(name) | EditableFieldType::ListObject(name) => {
                    name.clone()
                }
                _ => bail!(
                    "字段 '{}' 不是对象类型，无法沿路径 {} 继续查找",
                    seg,
                    path.join(".")
                ),
            };
            msg_name = next;
        }
        Ok(false)
    }

    pub fn update_table_field_meta(
        &mut self,
        table_name: &str,
        field_name: &str,
        export: ExportTarget,
        index: bool,
        desc: String,
        new_filter: Option<String>,
    ) -> Result<()> {
        let row_name = self
            .tables
            .iter()
            .find(|t| t.name == table_name)
            .map(|t| t.row_message_name.clone())
            .ok_or_else(|| anyhow::anyhow!("未找到配置表: {table_name}"))?;
        let msg = self
            .messages
            .iter_mut()
            .find(|m| m.name == row_name)
            .ok_or_else(|| anyhow::anyhow!("未找到行消息: {row_name}"))?;
        let field = msg
            .fields
            .iter_mut()
            .find(|f| f.name == field_name)
            .ok_or_else(|| anyhow::anyhow!("表 {table_name} 中未找到字段 '{field_name}'"))?;
        field.export = export;
        field.index = index;
        field.desc = desc;
        if let Some(filter_str) = new_filter {
            match &mut field.field_type {
                EditableFieldType::Ref { filter, .. }
                | EditableFieldType::ListRef { filter, .. } => {
                    *filter = filter_str.trim().to_string();
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn render_game_config_proto(&self) -> String {
        let mut s = String::new();
        s.push_str("syntax = \"proto3\";\n\n");
        s.push_str(&format!("package {};\n\n", self.package));
        s.push_str("import \"luban_evo.proto\";\n");

        for en in &self.top_enums {
            s.push('\n');
            render_enum(&mut s, en, 0);
        }

        for msg in &self.messages {
            s.push('\n');
            render_message(&mut s, msg);
        }

        s
    }

    pub fn render_tables_proto(&self) -> String {
        let mut s = String::new();
        s.push_str("syntax = \"proto3\";\n\n");
        s.push_str(&format!("package {};\n\n", self.package));
        s.push_str("import \"luban_evo.proto\";\n");
        s.push_str("import \"game_config.proto\";\n");

        if !self.folders.is_empty() {
            s.push_str("\noption (luban_evo.folders) = {\n");
            for folder in &self.folders {
                s.push_str(&format!("    paths: \"{}\"\n", escape_proto_str(folder)));
            }
            s.push_str("};\n");
        }

        for tbl in &self.tables {
            s.push('\n');
            s.push_str(&format!("message {} {{\n", tbl.name));
            let mut opts = Vec::new();
            if !tbl.desc.is_empty() {
                opts.push(format!("desc: \"{}\"", escape_proto_str(&tbl.desc)));
            }
            if !tbl.folder.is_empty() {
                opts.push(format!("folder: \"{}\"", escape_proto_str(&tbl.folder)));
            }
            if let Some(order) = tbl.order {
                opts.push(format!("order: {order}"));
            }
            if !opts.is_empty() {
                s.push_str(&format!(
                    "    option (luban_evo.table) = {{ {} }};\n",
                    opts.join(", ")
                ));
            }
            s.push_str(&format!(
                "    repeated {} {} = 1;\n",
                tbl.row_message_name, tbl.list_field_name
            ));
            s.push_str("}\n");
        }

        s
    }

    /// 原子校验并持久化到 `proto_dir`：先在临时目录完整编译校验，通过后才覆盖真实的 `.proto` 文件
    pub fn validate_and_save(&self, proto_dir: &Path, tables_proto: &str) -> Result<SchemaCatalog> {
        let game_config_text = self.render_game_config_proto();
        let tables_text = self.render_tables_proto();

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let staging = std::env::temp_dir().join(format!(
            "luban_evo_proto_staging_{}_{}",
            std::process::id(),
            stamp
        ));
        std::fs::create_dir_all(&staging)
            .with_context(|| format!("创建 proto 校验暂存目录失败: {}", staging.display()))?;

        let cleanup = || {
            let _ = std::fs::remove_dir_all(&staging);
        };

        let luban_src = proto_dir.join("luban_evo.proto");
        if let Err(e) = std::fs::copy(&luban_src, staging.join("luban_evo.proto")) {
            cleanup();
            return Err(e).with_context(|| format!("复制 {} 失败", luban_src.display()));
        }
        if let Err(e) = std::fs::write(staging.join("game_config.proto"), &game_config_text) {
            cleanup();
            return Err(e).context("写入暂存 game_config.proto 失败");
        }
        if let Err(e) = std::fs::write(staging.join(tables_proto), &tables_text) {
            cleanup();
            return Err(e).context("写入暂存 tables.proto 失败");
        }

        // 先在暂存目录全量校验，失败则绝不改动真实文件
        let validated = match SchemaCatalog::load(&staging, tables_proto) {
            Ok(cat) => cat,
            Err(e) => {
                cleanup();
                return Err(e).context("新 Schema 校验未通过，未修改任何 .proto 文件");
            }
        };
        cleanup();

        // 校验通过，写入真实 proto 目录
        std::fs::write(proto_dir.join("game_config.proto"), &game_config_text)
            .context("写入 protobuf/game_config.proto 失败")?;
        std::fs::write(proto_dir.join(tables_proto), &tables_text)
            .with_context(|| format!("写入 protobuf/{tables_proto} 失败"))?;

        // 返回从真实目录加载的新 SchemaCatalog（以防路径相关元数据差异）
        let _ = validated;
        SchemaCatalog::load(proto_dir, tables_proto)
    }
}

fn field_schema_to_editable(f: &FieldSchema) -> EditableField {
    let field_type = match &f.kind {
        FieldKind::Scalar(st) => EditableFieldType::Scalar(*st),
        FieldKind::Enum(en) => EditableFieldType::Enum(en.proto_type_name.clone()),
        FieldKind::Ref(r) => EditableFieldType::Ref {
            scalar_type: r.scalar_type,
            target_table: r.target_table.clone(),
            target_field: r.target_field.clone(),
            filter: r.raw_filter.clone().unwrap_or_default(),
        },
        FieldKind::Object(obj) => EditableFieldType::Object(obj.name.clone()),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Scalar(st) => EditableFieldType::ListScalar(*st),
            ListItemKind::Enum(en) => EditableFieldType::ListEnum(en.proto_type_name.clone()),
            ListItemKind::Ref(r) => EditableFieldType::ListRef {
                scalar_type: r.scalar_type,
                target_table: r.target_table.clone(),
                target_field: r.target_field.clone(),
                filter: r.raw_filter.clone().unwrap_or_default(),
            },
            ListItemKind::Object(obj) => EditableFieldType::ListObject(obj.name.clone()),
        },
    };

    EditableField {
        name: f.name.clone(),
        number: f.number,
        primary_key: f.primary_key,
        auto_increment: f.auto_increment,
        auto_increment_start: f.auto_increment_start,
        index: f.index,
        export: f.export,
        desc: f.desc.clone(),
        field_type,
    }
}

fn render_enum(out: &mut String, en: &EditableEnum, indent_spaces: usize) {
    let ind = " ".repeat(indent_spaces);
    let inner = " ".repeat(indent_spaces + 4);
    out.push_str(&format!("{ind}enum {} {{\n", en.name));
    for (vname, num) in &en.variants {
        out.push_str(&format!("{inner}{vname} = {num};\n"));
    }
    out.push_str(&format!("{ind}}}\n"));
}

fn render_message(out: &mut String, msg: &EditableMessage) {
    out.push_str(&format!("message {} {{\n", msg.name));
    for f in &msg.fields {
        render_field(out, &msg.name, f);
    }
    for nested_en in &msg.nested_enums {
        out.push('\n');
        render_enum(out, nested_en, 4);
    }
    out.push_str("}\n");
}

fn render_field(out: &mut String, owner_msg: &str, f: &EditableField) {
    let (repeated_prefix, type_str, ref_opt) = match &f.field_type {
        EditableFieldType::Scalar(st) => ("", st.display_name().to_string(), None),
        EditableFieldType::Enum(proto_name) => {
            let short = proto_name
                .strip_prefix(&format!("{owner_msg}."))
                .unwrap_or(proto_name);
            ("", short.to_string(), None)
        }
        EditableFieldType::Ref {
            scalar_type,
            target_table,
            target_field,
            filter,
        } => (
            "",
            scalar_type.display_name().to_string(),
            Some((target_table, target_field, filter)),
        ),
        EditableFieldType::Object(obj_name) => ("", obj_name.clone(), None),
        EditableFieldType::ListScalar(st) => ("repeated ", st.display_name().to_string(), None),
        EditableFieldType::ListEnum(proto_name) => {
            let short = proto_name
                .strip_prefix(&format!("{owner_msg}."))
                .unwrap_or(proto_name);
            ("repeated ", short.to_string(), None)
        }
        EditableFieldType::ListRef {
            scalar_type,
            target_table,
            target_field,
            filter,
        } => (
            "repeated ",
            scalar_type.display_name().to_string(),
            Some((target_table, target_field, filter)),
        ),
        EditableFieldType::ListObject(obj_name) => ("repeated ", obj_name.clone(), None),
    };

    let mut meta_parts: Vec<String> = Vec::new();
    if f.primary_key {
        meta_parts.push("primary_key: true".to_string());
    }
    if f.auto_increment {
        meta_parts.push("auto_increment: true".to_string());
        if let Some(start) = f.auto_increment_start
            && start > 1
        {
            meta_parts.push(format!("auto_increment_start: {start}"));
        }
    }
    if f.index {
        meta_parts.push("index: true".to_string());
    }
    if let Some((tbl, fld, flt)) = ref_opt {
        let mut ref_parts = vec![
            format!("table: \"{}\"", escape_proto_str(tbl)),
            format!("field: \"{}\"", escape_proto_str(fld)),
        ];
        if !flt.trim().is_empty() {
            ref_parts.push(format!("filter: \"{}\"", escape_proto_str(flt.trim())));
        }
        meta_parts.push(format!("ref: {{ {} }}", ref_parts.join(", ")));
    }
    meta_parts.push(format!("export: \"{}\"", f.export.as_str()));
    if !f.desc.is_empty() {
        meta_parts.push(format!("desc: \"{}\"", escape_proto_str(&f.desc)));
    }

    if ref_opt.is_some() {
        out.push_str(&format!(
            "    {repeated_prefix}{type_str} {} = {} [(luban_evo.field) = {{\n",
            f.name, f.number
        ));
        for (i, part) in meta_parts.iter().enumerate() {
            let comma = if i + 1 < meta_parts.len() { "," } else { "" };
            out.push_str(&format!("        {part}{comma}\n"));
        }
        out.push_str("    }];\n");
    } else {
        out.push_str(&format!(
            "    {repeated_prefix}{type_str} {} = {} [(luban_evo.field) = {{ {} }}];\n",
            f.name,
            f.number,
            meta_parts.join(", ")
        ));
    }
}

fn validate_fields_basic(owner: &str, fields: &[EditableField], allow_list: bool) -> Result<()> {
    let mut seen_names = HashSet::new();
    let mut seen_tags = HashSet::new();
    for f in fields {
        validate_proto_field_name(&f.name, "字段名")?;
        if !seen_names.insert(f.name.clone()) {
            bail!("{owner} 中存在重复字段名 '{}'", f.name);
        }
        if f.number == 0 || !seen_tags.insert(f.number) {
            bail!("{owner}.{} 的字段编号 {} 无效或重复", f.name, f.number);
        }
        if let Some(start) = f.auto_increment_start {
            if start < 1 {
                bail!("{owner}.{} 的自增起点必须大于 0（当前为 {start}）", f.name);
            }
            if !f.auto_increment {
                bail!(
                    "{owner}.{} 只有启用了 auto_increment 的整数主键才能设置自增起点",
                    f.name
                );
            }
        }
        if !allow_list
            && matches!(
                f.field_type,
                EditableFieldType::ListScalar(_)
                    | EditableFieldType::ListEnum(_)
                    | EditableFieldType::ListRef { .. }
                    | EditableFieldType::ListObject(_)
            )
        {
            bail!(
                "值对象 {owner} 的字段 '{}' 不能使用列表类型（仅表根层级支持 repeated）",
                f.name
            );
        }
    }
    Ok(())
}

fn editable_field_targets(field_type: &EditableFieldType, table_name: &str) -> bool {
    match field_type {
        EditableFieldType::Ref { target_table, .. }
        | EditableFieldType::ListRef { target_table, .. } => target_table == table_name,
        _ => false,
    }
}

fn editable_field_storage_type_eq(a: &EditableFieldType, b: &EditableFieldType) -> bool {
    match (a, b) {
        (EditableFieldType::Scalar(a), EditableFieldType::Scalar(b)) => a == b,
        (EditableFieldType::Enum(a), EditableFieldType::Enum(b)) => a == b,
        (EditableFieldType::Object(a), EditableFieldType::Object(b)) => a == b,
        (EditableFieldType::ListScalar(a), EditableFieldType::ListScalar(b)) => a == b,
        (EditableFieldType::ListEnum(a), EditableFieldType::ListEnum(b)) => a == b,
        (EditableFieldType::ListObject(a), EditableFieldType::ListObject(b)) => a == b,
        (
            EditableFieldType::Ref {
                scalar_type: a_scalar,
                target_table: a_table,
                target_field: a_field,
                ..
            },
            EditableFieldType::Ref {
                scalar_type: b_scalar,
                target_table: b_table,
                target_field: b_field,
                ..
            },
        )
        | (
            EditableFieldType::ListRef {
                scalar_type: a_scalar,
                target_table: a_table,
                target_field: a_field,
                ..
            },
            EditableFieldType::ListRef {
                scalar_type: b_scalar,
                target_table: b_table,
                target_field: b_field,
                ..
            },
        ) => a_scalar == b_scalar && a_table == b_table && a_field == b_field,
        _ => false,
    }
}

pub fn validate_proto_type_name(name: &str, label: &str) -> Result<()> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        bail!("{label}不能为空");
    };
    if !first.is_ascii_alphabetic() {
        bail!("{label} '{name}' 必须以英文字母开头");
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("{label} '{name}' 只能包含英文字母、数字和下划线");
    }
    Ok(())
}

pub fn validate_proto_field_name(name: &str, label: &str) -> Result<()> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        bail!("{label}不能为空");
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        bail!("{label} '{name}' 必须以英文字母或下划线开头");
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("{label} '{name}' 只能包含英文字母、数字和下划线");
    }
    Ok(())
}

fn escape_proto_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[allow(dead_code)]
fn _keep_imports(_: &EnumSchema, _: &ObjectSchema, _: &RefSchema, _: &TableSchema) {}

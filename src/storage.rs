use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::schema::{
    EnumSchema, FieldKind, FieldSchema, FilterClause, FilterOp, FilterValue, ListItemKind,
    RefSchema, ScalarType, SchemaCatalog, TableSchema,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

impl SortDir {
    pub fn sql_keyword(&self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalSearchHit {
    pub table_name: String,
    pub table_desc: String,
    pub folder: String,
    pub pk_field: String,
    pub pk_display: String,
    pub pk_json: JsonValue,
    pub name: String,
    pub matched_by_pk: bool,
}

#[derive(Debug, Clone)]
pub struct RefCandidate {
    pub pk_json: JsonValue,
    pub pk_display: String,
    pub display_name: String,
    pub extra_summary: String,
}

#[derive(Debug, Clone)]
pub struct BacklinkHit {
    pub source_table: String,
    pub source_pk_field: String,
    pub source_pk_display: String,
    pub source_pk_json: JsonValue,
    pub source_field: String,
    pub source_name: String,
}

#[derive(Debug, Clone)]
pub enum LeafKind {
    Scalar(ScalarType),
    Enum(EnumSchema),
    Ref(RefSchema),
}

impl LeafKind {
    pub fn sql_type(&self) -> &'static str {
        match self {
            Self::Scalar(st) => st.sql_type(),
            Self::Enum(_) => "INTEGER",
            Self::Ref(r) => r.scalar_type.sql_type(),
        }
    }

    pub fn sql_default_literal(&self) -> &'static str {
        match self {
            Self::Scalar(st) => st.sql_default_literal(),
            Self::Enum(_) => "0",
            Self::Ref(r) => r.scalar_type.sql_default_literal(),
        }
    }

    pub fn is_sortable(&self) -> bool {
        match self {
            Self::Scalar(st) => st.is_sortable(),
            Self::Enum(_) => true,
            Self::Ref(r) => r.scalar_type.is_sortable(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FlatColumn {
    pub col_name: String,
    pub path: Vec<String>,
    pub kind: LeafKind,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub index: bool,
}

pub fn flatten_fields(
    fields: &[FieldSchema],
    prefix: &str,
    path_prefix: &[String],
) -> Vec<FlatColumn> {
    let mut cols = Vec::new();
    for f in fields {
        let col_name = if prefix.is_empty() {
            f.name.clone()
        } else {
            format!("{prefix}__{}", f.name)
        };
        let mut path = path_prefix.to_vec();
        path.push(f.name.clone());

        match &f.kind {
            FieldKind::Scalar(st) => cols.push(FlatColumn {
                col_name,
                path,
                kind: LeafKind::Scalar(*st),
                primary_key: f.primary_key,
                auto_increment: f.auto_increment,
                index: f.index || (prefix.is_empty() && f.name == "name"),
            }),
            FieldKind::Enum(en) => cols.push(FlatColumn {
                col_name,
                path,
                kind: LeafKind::Enum(en.clone()),
                primary_key: f.primary_key,
                auto_increment: false,
                index: f.index,
            }),
            FieldKind::Ref(r) => cols.push(FlatColumn {
                col_name,
                path,
                kind: LeafKind::Ref(r.clone()),
                primary_key: f.primary_key,
                auto_increment: false,
                index: true, // 外键列默认建索引，便于反查与联表
            }),
            FieldKind::Object(obj) => {
                cols.extend(flatten_fields(&obj.fields, &col_name, &path));
            }
            FieldKind::List(_) => {
                // List 字段映射到独立子表，不在主表展开
            }
        }
    }
    cols
}

pub fn list_fields(table: &TableSchema) -> Vec<(&FieldSchema, &ListItemKind)> {
    table
        .fields
        .iter()
        .filter_map(|f| match &f.kind {
            FieldKind::List(item) => Some((f, item.as_ref())),
            _ => None,
        })
        .collect()
}

pub fn child_table_name(table_name: &str, field_name: &str) -> String {
    format!("{table_name}__{field_name}")
}

pub struct ConfigDb {
    conn: Connection,
}

impl ConfigDb {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建数据库目录失败: {}", parent.display()))?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("打开 SQLite 数据库失败: {}", db_path.display()))?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(Self { conn })
    }

    /// 当前连接是否启用了 SQLite 原生外键约束（迁移错误路径也应恢复为 true）。
    pub fn foreign_keys_enabled(&self) -> Result<bool> {
        let enabled: i64 = self
            .conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        Ok(enabled != 0)
    }

    /// 根据 SchemaCatalog 在 SQLite 中创建表、外键约束和索引（按拓扑依赖顺序）
    pub fn init_schema(&mut self, catalog: &SchemaCatalog, reset: bool) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;

        if reset {
            for table in catalog.tables.iter().rev() {
                for (lf, _) in list_fields(table) {
                    let child = child_table_name(&table.name, &lf.name);
                    tx.execute(&format!(r#"DROP TABLE IF EXISTS "{child}""#), [])?;
                }
                tx.execute(&format!(r#"DROP TABLE IF EXISTS "{}""#, table.name), [])?;
            }
        }

        let ddl_log = create_schema_objects(&tx, catalog)?;
        tx.commit()?;
        Ok(ddl_log)
    }

    /// 无损同步 Schema 到已有 SQLite（创建新表、新子表，并为已有表自动 ALTER TABLE ADD COLUMN 新列及索引）
    pub fn sync_schema(&mut self, catalog: &SchemaCatalog) -> Result<Vec<String>> {
        let mut ddl_log = self.init_schema(catalog, false)?;
        let tx = self.conn.transaction()?;

        for table in &catalog.tables {
            let existing = existing_table_columns(&tx, &table.name)?;
            let main_cols = flatten_fields(&table.fields, "", &[]);
            for col in &main_cols {
                if !existing.contains(&col.col_name) {
                    let alter = format!(
                        r#"ALTER TABLE "{}" ADD COLUMN "{}" {} NOT NULL DEFAULT {}"#,
                        table.name,
                        col.col_name,
                        col.kind.sql_type(),
                        col.kind.sql_default_literal()
                    );
                    tx.execute(&alter, []).with_context(|| {
                        format!("为表 {} 添加新列 {} 失败", table.name, col.col_name)
                    })?;
                    ddl_log.push(alter);
                }
                if col.index && !col.primary_key {
                    let idx_sql = format!(
                        r#"CREATE INDEX IF NOT EXISTS "idx_{}_{}" ON "{}"("{}")"#,
                        table.name, col.col_name, table.name, col.col_name
                    );
                    tx.execute(&idx_sql, [])?;
                }
            }

            for (lf, item_kind) in list_fields(table) {
                if let ListItemKind::Object(obj) = item_kind {
                    let child = child_table_name(&table.name, &lf.name);
                    let existing_child = existing_table_columns(&tx, &child)?;
                    for sc in flatten_fields(&obj.fields, "", &[]) {
                        if !existing_child.contains(&sc.col_name) {
                            let alter = format!(
                                r#"ALTER TABLE "{child}" ADD COLUMN "{}" {} NOT NULL DEFAULT {}"#,
                                sc.col_name,
                                sc.kind.sql_type(),
                                sc.kind.sql_default_literal()
                            );
                            tx.execute(&alter, [])?;
                            ddl_log.push(alter);
                        }
                        if sc.index {
                            let idx_sql = format!(
                                r#"CREATE INDEX IF NOT EXISTS "idx_{}_{}" ON "{}"("{}")"#,
                                child, sc.col_name, child, sc.col_name
                            );
                            tx.execute(&idx_sql, [])?;
                        }
                    }
                }
            }
        }

        tx.commit()?;
        Ok(ddl_log)
    }

    /// 表头字段被修改 / 删除后，把 SQLite 迁移到新 Schema：先读取所有表的完整 JSON 数据快照，
    /// 再在单事务内按新 Schema 重建表、子表与索引并逐表回灌。改名 / 改说明 / 改导出端 / 改索引
    /// 会保留原列数据；只有类型改变的新字段使用该类型的默认值（数值 0、Bool false、空列表等）。
    /// 外键检查在提交前执行；连接上的 `PRAGMA foreign_keys` 无论成功失败都会恢复为 ON。
    pub fn migrate_table_schema(
        &mut self,
        old_catalog: &SchemaCatalog,
        new_catalog: &SchemaCatalog,
        changed_table: &str,
    ) -> Result<Vec<String>> {
        let old_table = old_catalog
            .find_table(changed_table)
            .ok_or_else(|| anyhow!("旧 Schema 中未找到配置表: {changed_table}"))?;
        let new_table = new_catalog
            .find_table(changed_table)
            .ok_or_else(|| anyhow!("新 Schema 中未找到配置表: {changed_table}"))?;

        let mut snapshots: BTreeMap<String, Vec<JsonValue>> = BTreeMap::new();
        for table in &old_catalog.tables {
            let rows = query_rows_conn(&self.conn, table, None, None)
                .with_context(|| format!("读取旧表 {} 数据快照失败", table.name))?;
            snapshots.insert(table.name.clone(), rows);
        }

        let mut defaults: BTreeMap<String, JsonValue> = BTreeMap::new();
        for field in &new_table.fields {
            let storage_compatible = old_table
                .fields
                .iter()
                .any(|old| old.number == field.number && same_field_storage_shape(old, field));
            if !storage_compatible {
                defaults.insert(
                    field.name.clone(),
                    self.default_json_for_kind(new_catalog, &field.kind, &field.name)?,
                );
            }
        }
        let old_rows = snapshots.remove(changed_table).unwrap_or_default();
        snapshots.insert(
            changed_table.to_string(),
            transform_rows_for_changed_schema(old_table, new_table, old_rows, &defaults),
        );
        // sqlite_sequence 可能高于当前最大主键（例如删除了最高行）；重建前先记录，
        // 回灌后恢复下界，避免 AUTOINCREMENT 在迁移后复用已用过的编号。
        let old_sequences = read_auto_increment_sequences(&self.conn)?;

        self.conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let result: Result<Vec<String>> = (|| {
            let tx = self.conn.transaction()?;
            for table in old_catalog.tables.iter().rev() {
                for (lf, _) in list_fields(table) {
                    let child = child_table_name(&table.name, &lf.name);
                    tx.execute_batch(&format!(r#"DROP TABLE IF EXISTS "{}""#, child))?;
                }
                tx.execute_batch(&format!(r#"DROP TABLE IF EXISTS "{}""#, table.name))?;
            }
            let ddl_log = create_schema_objects(&tx, new_catalog)?;
            for table in &new_catalog.tables {
                if let Some(rows) = snapshots.get(&table.name) {
                    for (idx, row) in rows.iter().enumerate() {
                        upsert_row_tx(&tx, new_catalog, table, row).with_context(|| {
                            format!("重建 {} 第 {} 行失败", table.name, idx + 1)
                        })?;
                    }
                }
            }
            restore_auto_increment_sequences(&tx, new_catalog, &old_sequences)?;
            validate_all_tx(&tx, new_catalog)?;
            tx.commit()?;
            Ok(ddl_log)
        })();
        let pragma_result = self.conn.execute_batch("PRAGMA foreign_keys = ON;");
        match (result, pragma_result) {
            (Ok(log), Ok(())) => Ok(log),
            (Err(err), _) => Err(err),
            (Ok(_), Err(err)) => Err(err.into()),
        }
    }

    fn default_json_for_kind(
        &self,
        catalog: &SchemaCatalog,
        kind: &FieldKind,
        field_label: &str,
    ) -> Result<JsonValue> {
        Ok(match kind {
            FieldKind::Scalar(scalar) => match scalar {
                ScalarType::Int32
                | ScalarType::Int64
                | ScalarType::Uint32
                | ScalarType::Uint64 => JsonValue::from(0),
                ScalarType::Float | ScalarType::Double => JsonValue::from(0.0),
                ScalarType::Bool => JsonValue::Bool(false),
                ScalarType::String => JsonValue::String(String::new()),
                ScalarType::Bytes => JsonValue::Array(Vec::new()),
            },
            FieldKind::Enum(en) => JsonValue::String(
                en.variants
                    .iter()
                    .find(|(_, number)| *number == 0)
                    .or_else(|| en.variants.first())
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default(),
            ),
            FieldKind::Ref(reference) => self
                .query_ref_candidates(catalog, reference)?
                .into_iter()
                .next()
                .map(|candidate| candidate.pk_json)
                .ok_or_else(|| {
                    anyhow!(
                        "字段 '{field_label}' 是引用字段，但目标表没有满足条件的候选行，无法生成默认值"
                    )
                })?,
            FieldKind::Object(object) => {
                let mut map = JsonMap::new();
                for field in &object.fields {
                    map.insert(
                        field.name.clone(),
                        self.default_json_for_kind(
                            catalog,
                            &field.kind,
                            &format!("{field_label}.{}", field.name),
                        )?,
                    );
                }
                JsonValue::Object(map)
            }
            FieldKind::List(_) => JsonValue::Array(Vec::new()),
        })
    }

    /// 在 SQLite 中原子重命名主表及其 repeated 子表。SQLite 会同步改写其他表外键里的
    /// 目标表名；旧索引删除后按新 Schema 重建，最后刷新 `_luban_meta.tables`。
    pub fn rename_table(
        &mut self,
        new_catalog: &SchemaCatalog,
        old_name: &str,
        new_name: &str,
    ) -> Result<Vec<String>> {
        if old_name == new_name {
            return Ok(Vec::new());
        }
        let new_table = new_catalog
            .find_table(new_name)
            .ok_or_else(|| anyhow!("新 Schema 中未找到配置表: {new_name}"))?;
        if !table_exists(&self.conn, old_name)? {
            bail!("SQLite 中未找到配置表: {old_name}");
        }
        if table_exists(&self.conn, new_name)? {
            bail!("SQLite 中已存在同名表: {new_name}");
        }

        let children: Vec<(String, String)> = list_fields(new_table)
            .into_iter()
            .map(|(field, _)| {
                (
                    child_table_name(old_name, &field.name),
                    child_table_name(new_name, &field.name),
                )
            })
            .collect();
        for (_, new_child) in &children {
            if table_exists(&self.conn, new_child)? {
                bail!("SQLite 中已存在同名子表: {new_child}");
            }
        }

        let tx = self.conn.transaction()?;
        let mut ddl_log = Vec::new();
        let mut old_indexes = explicit_index_names(&tx, old_name)?;
        for (old_child, _) in &children {
            old_indexes.extend(explicit_index_names(&tx, old_child)?);
        }

        let main_sql = format!(r#"ALTER TABLE "{}" RENAME TO "{}""#, old_name, new_name);
        tx.execute_batch(&main_sql)
            .with_context(|| format!("重命名主表 {old_name} → {new_name} 失败"))?;
        ddl_log.push(main_sql);
        if new_table.primary_key_auto_increment {
            // 现代 SQLite 的 ALTER TABLE RENAME 通常已更新 sqlite_sequence；
            // 这里再显式保证一次，兼容仍保留旧表名记录的情况。
            tx.execute(
                "UPDATE sqlite_sequence SET name = ?1 WHERE name = ?2",
                params![new_name, old_name],
            )?;
            ensure_auto_increment_start(&tx, new_table)?;
        }
        for (old_child, new_child) in &children {
            if !table_exists(&tx, old_child)? {
                bail!("SQLite 中缺少子表: {old_child}");
            }
            let sql = format!(r#"ALTER TABLE "{}" RENAME TO "{}""#, old_child, new_child);
            tx.execute_batch(&sql)
                .with_context(|| format!("重命名子表 {old_child} → {new_child} 失败"))?;
            ddl_log.push(sql);
        }

        for index in &old_indexes {
            let sql = format!(r#"DROP INDEX IF EXISTS "{}""#, index.replace('"', "\"\""));
            tx.execute_batch(&sql)?;
        }
        for sql in catalog_index_statements(new_table) {
            tx.execute_batch(&sql)?;
            ddl_log.push(sql);
        }
        write_tables_meta(&tx, new_catalog)?;
        tx.commit()?;
        Ok(ddl_log)
    }

    /// 删除未被引用的配置表及其 repeated 子表，并刷新 `_luban_meta.tables`。
    pub fn drop_table(
        &mut self,
        old_catalog: &SchemaCatalog,
        new_catalog: &SchemaCatalog,
        table_name: &str,
    ) -> Result<Vec<String>> {
        let table = old_catalog
            .find_table(table_name)
            .ok_or_else(|| anyhow!("未找到配置表: {table_name}"))?;
        let tx = self.conn.transaction()?;
        let mut ddl_log = Vec::new();
        for (field, _) in list_fields(table) {
            let child = child_table_name(table_name, &field.name);
            if table_exists(&tx, &child)? {
                let sql = format!(r#"DROP TABLE "{}""#, child);
                tx.execute_batch(&sql)?;
                ddl_log.push(sql);
            }
        }
        if table_exists(&tx, table_name)? {
            let sql = format!(r#"DROP TABLE "{}""#, table_name);
            tx.execute_batch(&sql)?;
            ddl_log.push(sql);
        }
        write_tables_meta(&tx, new_catalog)?;
        tx.commit()?;
        Ok(ddl_log)
    }

    /// 批量导入多张表的 JSON 种子数据（按拓扑顺序，单事务原子提交）
    pub fn import_seed(
        &mut self,
        catalog: &SchemaCatalog,
        seed: &JsonValue,
    ) -> Result<BTreeMap<String, usize>> {
        let obj = seed.as_object().ok_or_else(|| {
            anyhow!("种子数据顶层必须是 JSON Object（key 为表名，value 为行数组）")
        })?;

        for key in obj.keys() {
            if catalog.find_table(key).is_none() {
                bail!("种子数据包含未知配置表 '{key}'");
            }
        }

        let mut counts = BTreeMap::new();
        let tx = self.conn.transaction()?;

        for table in &catalog.tables {
            if let Some(rows_val) = obj.get(&table.name) {
                let rows = rows_val
                    .as_array()
                    .ok_or_else(|| anyhow!("种子数据中表 '{}' 的值必须是 JSON 数组", table.name))?;
                for (i, row) in rows.iter().enumerate() {
                    upsert_row_tx(&tx, catalog, table, row)
                        .with_context(|| format!("导入 {} 第 {} 行失败", table.name, i + 1))?;
                }
                counts.insert(table.name.clone(), rows.len());
            }
        }

        validate_all_tx(&tx, catalog)?;
        tx.commit()?;
        Ok(counts)
    }

    /// 插入或更新单行数据，并执行完整外键与过滤条件校验；返回实际写入的主键值（含自增生成值）
    pub fn upsert_row(
        &mut self,
        catalog: &SchemaCatalog,
        table_name: &str,
        row: &JsonValue,
    ) -> Result<JsonValue> {
        let table = catalog
            .find_table(table_name)
            .ok_or_else(|| anyhow!("未知配置表: {table_name}"))?;
        let tx = self.conn.transaction()?;
        let pk_val = upsert_row_tx(&tx, catalog, table, row)?;
        validate_all_tx(&tx, catalog)?;
        tx.commit()?;
        sql_to_json(&LeafKind::Scalar(table.primary_key_type), &pk_val)
    }

    /// 删除单行（如果被其他表引用，SQLite ON DELETE RESTRICT 会自动阻止）
    pub fn delete_row(
        &mut self,
        catalog: &SchemaCatalog,
        table_name: &str,
        pk_raw: &str,
    ) -> Result<usize> {
        let table = catalog
            .find_table(table_name)
            .ok_or_else(|| anyhow!("未知配置表: {table_name}"))?;
        let pk_val = parse_pk_str(table.primary_key_type, pk_raw)?;
        let sql = format!(
            r#"DELETE FROM "{}" WHERE "{}" = ?1"#,
            table.name, table.primary_key_field
        );
        let affected = self.conn.execute(&sql, [pk_val]).with_context(|| {
            format!(
                "删除 {}[{}={}] 失败（可能仍被其他配置表的外键引用）",
                table.name, table.primary_key_field, pk_raw
            )
        })?;
        Ok(affected)
    }

    /// 查询整张表（可选 SQL WHERE 条件），按主键升序还原为结构化 JSON 行数组
    pub fn query_rows(
        &self,
        catalog: &SchemaCatalog,
        table_name: &str,
        where_clause: Option<&str>,
    ) -> Result<Vec<JsonValue>> {
        self.query_rows_sorted(catalog, table_name, where_clause, None)
    }

    /// 查询整张表并按指定基本类型/枚举列升序或降序排列
    pub fn query_rows_sorted(
        &self,
        catalog: &SchemaCatalog,
        table_name: &str,
        where_clause: Option<&str>,
        sort_by: Option<(&str, SortDir)>,
    ) -> Result<Vec<JsonValue>> {
        let table = catalog
            .find_table(table_name)
            .ok_or_else(|| anyhow!("未知配置表: {table_name}"))?;
        query_rows_conn(&self.conn, table, where_clause, sort_by)
    }

    /// 全局索引搜索：按主键 ID 或 name 字段跨全库检索，结果仅返回主键 id 与 name（附表定位元信息）
    pub fn global_search(
        &self,
        catalog: &SchemaCatalog,
        query: &str,
        limit: usize,
    ) -> Result<Vec<GlobalSearchHit>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }

        let like_pattern = format!("%{}%", escape_like(q));
        let mut exact_pk_hits = Vec::new();
        let mut other_hits = Vec::new();

        for table in &catalog.tables {
            if !table_exists(&self.conn, &table.name)? {
                continue;
            }
            let has_name = table.has_name_field();
            let select_name = if has_name { r#", "name""# } else { "" };

            let mut matched_pks: Vec<(SqlValue, Option<String>, bool, bool)> = Vec::new();
            let mut seen_keys: HashSet<String> = HashSet::new();

            // 1. 主键精确/模糊索引检索
            if table.primary_key_type.is_integer() {
                if let Ok(pk_int) = q.parse::<i64>() {
                    let sql = format!(
                        r#"SELECT "{pk}"{select_name} FROM "{tbl}" WHERE "{pk}" = ?1 LIMIT 20"#,
                        pk = table.primary_key_field,
                        tbl = table.name
                    );
                    let mut stmt = self.conn.prepare(&sql)?;
                    let mut rows = stmt.query([SqlValue::Integer(pk_int)])?;
                    while let Some(r) = rows.next()? {
                        let pk_val: SqlValue = r.get(0)?;
                        let name: Option<String> = if has_name { r.get(1)? } else { None };
                        let key = format_pk_plain(&pk_val);
                        if seen_keys.insert(key) {
                            matched_pks.push((pk_val, name, true, true));
                        }
                    }
                }
                if q.chars().all(|c| c.is_ascii_digit() || c == '-') {
                    let sql = format!(
                        r#"SELECT "{pk}"{select_name} FROM "{tbl}" WHERE CAST("{pk}" AS TEXT) LIKE ?1 ESCAPE '\' ORDER BY "{pk}" ASC LIMIT 30"#,
                        pk = table.primary_key_field,
                        tbl = table.name
                    );
                    let mut stmt = self.conn.prepare(&sql)?;
                    let mut rows = stmt.query([&like_pattern])?;
                    while let Some(r) = rows.next()? {
                        let pk_val: SqlValue = r.get(0)?;
                        let name: Option<String> = if has_name { r.get(1)? } else { None };
                        let key = format_pk_plain(&pk_val);
                        if seen_keys.insert(key) {
                            matched_pks.push((pk_val, name, true, false));
                        }
                    }
                }
            } else {
                // 字符串主键精确与模糊检索
                let sql = format!(
                    r#"SELECT "{pk}"{select_name} FROM "{tbl}" WHERE "{pk}" LIKE ?1 ESCAPE '\' COLLATE NOCASE ORDER BY "{pk}" ASC LIMIT 30"#,
                    pk = table.primary_key_field,
                    tbl = table.name
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let mut rows = stmt.query([&like_pattern])?;
                while let Some(r) = rows.next()? {
                    let pk_val: SqlValue = r.get(0)?;
                    let name: Option<String> = if has_name { r.get(1)? } else { None };
                    let key = format_pk_plain(&pk_val);
                    let is_exact = key.eq_ignore_ascii_case(q);
                    if seen_keys.insert(key) {
                        matched_pks.push((pk_val, name, true, is_exact));
                    }
                }
            }

            // 2. name 索引检索
            if has_name {
                let sql = format!(
                    r#"SELECT "{pk}", "name" FROM "{tbl}" WHERE "name" LIKE ?1 ESCAPE '\' COLLATE NOCASE ORDER BY "{pk}" ASC LIMIT 30"#,
                    pk = table.primary_key_field,
                    tbl = table.name
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let mut rows = stmt.query([&like_pattern])?;
                while let Some(r) = rows.next()? {
                    let pk_val: SqlValue = r.get(0)?;
                    let name: String = r.get(1)?;
                    let key = format_pk_plain(&pk_val);
                    if seen_keys.insert(key) {
                        matched_pks.push((pk_val, Some(name), false, false));
                    }
                }
            }

            for (pk_val, name_opt, matched_by_pk, is_exact_pk) in matched_pks {
                let pk_display = format_pk_plain(&pk_val);
                let pk_json = sql_to_json(&LeafKind::Scalar(table.primary_key_type), &pk_val)?;
                let display_name = match name_opt {
                    Some(n) if !n.is_empty() => n,
                    _ => self
                        .resolve_row_display_name(catalog, table, &pk_val)
                        .unwrap_or_else(|| format!("{} #{pk_display}", table.row_message_name)),
                };
                let hit = GlobalSearchHit {
                    table_name: table.name.clone(),
                    table_desc: table.desc.clone(),
                    folder: table.folder.clone(),
                    pk_field: table.primary_key_field.clone(),
                    pk_display,
                    pk_json,
                    name: display_name,
                    matched_by_pk,
                };
                if is_exact_pk {
                    exact_pk_hits.push(hit);
                } else {
                    other_hits.push(hit);
                }
            }
        }

        exact_pk_hits.extend(other_hits);
        exact_pk_hits.truncate(limit);
        Ok(exact_pk_hits)
    }

    /// 查询满足外键 `RefSchema`（含多条件 `filter`）的所有可选目标行，用于 UI 智能下拉筛选
    pub fn query_ref_candidates(
        &self,
        catalog: &SchemaCatalog,
        r: &RefSchema,
    ) -> Result<Vec<RefCandidate>> {
        let target = catalog
            .find_table(&r.target_table)
            .ok_or_else(|| anyhow!("未知目标表: {}", r.target_table))?;
        if !table_exists(&self.conn, &target.name)? {
            return Ok(Vec::new());
        }

        let rows = query_rows_conn_inner(&self.conn, target, None, None, false)?;
        let mut out = Vec::new();

        for row_json in rows {
            let Some(obj) = row_json.as_object() else {
                continue;
            };
            let Some(pk_json) = obj.get(&target.primary_key_field) else {
                continue;
            };
            let pk_sql = scalar_json_to_sql(
                &target.name,
                &target.primary_key_field,
                target.primary_key_type,
                Some(pk_json),
            )?;

            // 检查全部 filter 子句
            if let Some(filter) = &r.filter {
                let mut passed = true;
                for clause in &filter.clauses {
                    let Some(field) = target.find_field(&clause.column) else {
                        passed = false;
                        break;
                    };
                    let actual = filter_actual_for_row(target, field, &row_json)?;
                    if !evaluate_filter_clause(clause, &actual) {
                        passed = false;
                        break;
                    }
                }
                if !passed {
                    continue;
                }
            }

            let pk_display = format_pk_plain(&pk_sql);
            let display_name = obj
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    self.resolve_row_display_name(catalog, target, &pk_sql)
                        .unwrap_or_default()
                });

            // 摘要枚举/数值字段，帮助策划直观辨识候选项（如 [Tool · Blue]）
            let mut summary_parts = Vec::new();
            for f in &target.fields {
                if f.primary_key || f.name == "name" || f.name == "description" {
                    continue;
                }
                match &f.kind {
                    FieldKind::Enum(_) => {
                        if let Some(s) = obj.get(&f.name).and_then(|v| v.as_str()) {
                            summary_parts.push(s.to_string());
                        }
                    }
                    FieldKind::Scalar(st) if st.is_numeric() && summary_parts.len() < 2 => {
                        if let Some(v) = obj.get(&f.name) {
                            summary_parts.push(format!("{}={}", f.name, v));
                        }
                    }
                    _ => {}
                }
            }

            out.push(RefCandidate {
                pk_json: pk_json.clone(),
                pk_display,
                display_name,
                extra_summary: summary_parts.join(" · "),
            });
        }

        Ok(out)
    }

    /// 反向引用查询：列出全库中所有指向 `(target_table, pk_raw)` 的行（“谁引用了我”）
    pub fn find_backlinks(
        &self,
        catalog: &SchemaCatalog,
        target_table: &str,
        pk_raw: &str,
    ) -> Result<Vec<BacklinkHit>> {
        let target = catalog
            .find_table(target_table)
            .ok_or_else(|| anyhow!("未知配置表: {target_table}"))?;
        let pk_val = parse_pk_str(target.primary_key_type, pk_raw)?;
        let mut hits = Vec::new();

        for src in &catalog.tables {
            if src.name == target_table || !table_exists(&self.conn, &src.name)? {
                continue;
            }
            let main_cols = flatten_fields(&src.fields, "", &[]);
            for col in &main_cols {
                if let LeafKind::Ref(r) = &col.kind
                    && r.target_table == target_table
                {
                    let sql = format!(
                        r#"SELECT "{}" FROM "{}" WHERE "{}" = ?1 ORDER BY "{}" ASC"#,
                        src.primary_key_field, src.name, col.col_name, src.primary_key_field
                    );
                    let mut stmt = self.conn.prepare(&sql)?;
                    let mut rows = stmt.query([&pk_val])?;
                    while let Some(row) = rows.next()? {
                        let spk: SqlValue = row.get(0)?;
                        hits.push(self.build_backlink_hit(catalog, src, &spk, &col.col_name)?);
                    }
                }
            }

            for (lf, item_kind) in list_fields(src) {
                let child = child_table_name(&src.name, &lf.name);
                if !table_exists(&self.conn, &child)? {
                    continue;
                }
                match item_kind {
                    ListItemKind::Ref(r) if r.target_table == target_table => {
                        let sql = format!(
                            r#"SELECT DISTINCT "_parent_id" FROM "{child}" WHERE "value" = ?1 ORDER BY "_parent_id" ASC"#
                        );
                        let mut stmt = self.conn.prepare(&sql)?;
                        let mut rows = stmt.query([&pk_val])?;
                        while let Some(row) = rows.next()? {
                            let spk: SqlValue = row.get(0)?;
                            hits.push(self.build_backlink_hit(catalog, src, &spk, &lf.name)?);
                        }
                    }
                    ListItemKind::Object(obj) => {
                        for sc in flatten_fields(&obj.fields, "", &[]) {
                            if let LeafKind::Ref(r) = &sc.kind
                                && r.target_table == target_table
                            {
                                let sql = format!(
                                    r#"SELECT DISTINCT "_parent_id" FROM "{child}" WHERE "{}" = ?1 ORDER BY "_parent_id" ASC"#,
                                    sc.col_name
                                );
                                let mut stmt = self.conn.prepare(&sql)?;
                                let mut rows = stmt.query([&pk_val])?;
                                while let Some(row) = rows.next()? {
                                    let spk: SqlValue = row.get(0)?;
                                    hits.push(self.build_backlink_hit(
                                        catalog,
                                        src,
                                        &spk,
                                        &format!("{}.{}", lf.name, sc.col_name),
                                    )?);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        Ok(hits)
    }

    /// 辅助：获取指定表所有行的 (pk_display -> display_name) 缓存映射，用于多维表格瞬间渲染外键语义名称
    pub fn load_display_name_map(
        &self,
        catalog: &SchemaCatalog,
        table_name: &str,
    ) -> Result<BTreeMap<String, String>> {
        let mut map = BTreeMap::new();
        let Some(table) = catalog.find_table(table_name) else {
            return Ok(map);
        };
        if !table_exists(&self.conn, &table.name)? {
            return Ok(map);
        }
        if table.has_name_field() {
            let sql = format!(
                r#"SELECT "{}", "name" FROM "{}""#,
                table.primary_key_field, table.name
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let pk: SqlValue = r.get(0)?;
                let name: String = r.get(1)?;
                map.insert(format_pk_plain(&pk), name);
            }
        } else {
            let sql = format!(
                r#"SELECT "{}" FROM "{}""#,
                table.primary_key_field, table.name
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let pk: SqlValue = r.get(0)?;
                let pk_str = format_pk_plain(&pk);
                let name = self
                    .resolve_row_display_name(catalog, table, &pk)
                    .unwrap_or_else(|| format!("{} #{pk_str}", table.row_message_name));
                map.insert(pk_str, name);
            }
        }
        Ok(map)
    }

    /// 获取表行数统计（用于侧边栏轻量徽标）
    pub fn table_row_count(&self, table_name: &str) -> Result<usize> {
        if !table_exists(&self.conn, table_name)? {
            return Ok(0);
        }
        let count: i64 = self.conn.query_row(
            &format!(r#"SELECT COUNT(*) FROM "{table_name}""#),
            [],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    fn build_backlink_hit(
        &self,
        catalog: &SchemaCatalog,
        src: &TableSchema,
        spk: &SqlValue,
        field_label: &str,
    ) -> Result<BacklinkHit> {
        let pk_display = format_pk_plain(spk);
        let pk_json = sql_to_json(&LeafKind::Scalar(src.primary_key_type), spk)?;
        let source_name = self
            .resolve_row_display_name(catalog, src, spk)
            .unwrap_or_else(|| format!("{} #{pk_display}", src.row_message_name));
        Ok(BacklinkHit {
            source_table: src.name.clone(),
            source_pk_field: src.primary_key_field.clone(),
            source_pk_display: pk_display,
            source_pk_json: pk_json,
            source_field: field_label.to_string(),
            source_name,
        })
    }

    fn resolve_row_display_name(
        &self,
        catalog: &SchemaCatalog,
        table: &TableSchema,
        pk_val: &SqlValue,
    ) -> Option<String> {
        if table.has_name_field() {
            let sql = format!(
                r#"SELECT "name" FROM "{}" WHERE "{}" = ?1"#,
                table.name, table.primary_key_field
            );
            if let Ok(name) = self
                .conn
                .query_row(&sql, [pk_val], |r| r.get::<_, String>(0))
                && !name.is_empty()
            {
                return Some(name);
            }
        }
        // 若当前表无 name 列，尝试解析其首个指向含 name 表的外键（如 Tool.item_id -> Item.name）
        for f in &table.fields {
            if let FieldKind::Ref(r) = &f.kind
                && let Some(target) = catalog.find_table(&r.target_table)
                && target.has_name_field()
            {
                let fk_sql = format!(
                    r#"SELECT "{}" FROM "{}" WHERE "{}" = ?1"#,
                    f.name, table.name, table.primary_key_field
                );
                if let Ok(fk_val) = self
                    .conn
                    .query_row(&fk_sql, [pk_val], |row| row.get::<_, SqlValue>(0))
                {
                    let name_sql = format!(
                        r#"SELECT "name" FROM "{}" WHERE "{}" = ?1"#,
                        target.name, target.primary_key_field
                    );
                    if let Ok(name) = self
                        .conn
                        .query_row(&name_sql, [&fk_val], |row| row.get::<_, String>(0))
                        && !name.is_empty()
                    {
                        return Some(name);
                    }
                }
            }
        }
        None
    }

    /// 全库完整性校验（外键、非空引用、多条件过滤、枚举合法性）
    pub fn validate_all(&self, catalog: &SchemaCatalog) -> Result<Vec<String>> {
        let mut report = Vec::new();
        validate_all_conn(&self.conn, catalog, &mut report)?;
        Ok(report)
    }
}

/// 在当前连接 / 事务中创建 catalog 的全部表、子表、索引并刷新 `_luban_meta`。
/// 不开启 / 提交事务，调用方决定原子边界（`init_schema` 与字段迁移共用）。
fn create_schema_objects(conn: &Connection, catalog: &SchemaCatalog) -> Result<Vec<String>> {
    let mut ddl_log = Vec::new();

    conn.execute_batch(
        r#"
    CREATE TABLE IF NOT EXISTS _luban_meta (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    )?;

    for table in &catalog.tables {
        let main_cols = flatten_fields(&table.fields, "", &[]);
        let mut col_defs = Vec::new();
        let mut indexes = Vec::new();

        for col in &main_cols {
            let mut def = if col.primary_key && col.auto_increment {
                format!(r#""{}" INTEGER PRIMARY KEY AUTOINCREMENT"#, col.col_name)
            } else {
                let mut d = format!(r#""{}" {} NOT NULL"#, col.col_name, col.kind.sql_type());
                if col.primary_key {
                    d.push_str(" PRIMARY KEY");
                }
                d
            };
            if let LeafKind::Ref(r) = &col.kind {
                def.push_str(&format!(
                    r#" REFERENCES "{}"("{}") ON DELETE RESTRICT ON UPDATE CASCADE"#,
                    r.target_table, r.target_field
                ));
            }
            col_defs.push(def);

            if col.index && !col.primary_key {
                indexes.push(format!(
                    r#"CREATE INDEX IF NOT EXISTS "idx_{}_{}" ON "{}"("{}")"#,
                    table.name, col.col_name, table.name, col.col_name
                ));
            }
        }

        let create_main = format!(
            r#"CREATE TABLE IF NOT EXISTS "{}" ({})"#,
            table.name,
            col_defs.join(", ")
        );
        conn.execute(&create_main, [])?;
        ddl_log.push(create_main);

        for idx_sql in indexes {
            conn.execute(&idx_sql, [])?;
            ddl_log.push(idx_sql);
        }

        // 为每个 repeated 字段创建规范化子表（保持顺序 + 完整外键与索引）
        for (lf, item_kind) in list_fields(table) {
            let child = child_table_name(&table.name, &lf.name);
            let mut c_defs = vec![
                format!(
                    r#""_parent_id" {} NOT NULL REFERENCES "{}"("{}") ON DELETE CASCADE ON UPDATE CASCADE"#,
                    table.primary_key_type.sql_type(),
                    table.name,
                    table.primary_key_field
                ),
                r#""_seq" INTEGER NOT NULL"#.to_string(),
            ];
            let mut c_indexes = vec![format!(
                r#"CREATE INDEX IF NOT EXISTS "idx_{}_parent" ON "{}"("_parent_id")"#,
                child, child
            )];

            match item_kind {
                ListItemKind::Scalar(st) => {
                    c_defs.push(format!(r#""value" {} NOT NULL"#, st.sql_type()));
                }
                ListItemKind::Enum(_) => {
                    c_defs.push(r#""value" INTEGER NOT NULL"#.to_string());
                }
                ListItemKind::Ref(r) => {
                    c_defs.push(format!(
                    r#""value" {} NOT NULL REFERENCES "{}"("{}") ON DELETE RESTRICT ON UPDATE CASCADE"#,
                    r.scalar_type.sql_type(),
                    r.target_table,
                    r.target_field
                ));
                    c_indexes.push(format!(
                        r#"CREATE INDEX IF NOT EXISTS "idx_{}_value" ON "{}"("value")"#,
                        child, child
                    ));
                }
                ListItemKind::Object(obj) => {
                    let sub_cols = flatten_fields(&obj.fields, "", &[]);
                    for sc in sub_cols {
                        let mut def =
                            format!(r#""{}" {} NOT NULL"#, sc.col_name, sc.kind.sql_type());
                        if let LeafKind::Ref(r) = &sc.kind {
                            def.push_str(&format!(
                                r#" REFERENCES "{}"("{}") ON DELETE RESTRICT ON UPDATE CASCADE"#,
                                r.target_table, r.target_field
                            ));
                        }
                        c_defs.push(def);
                        if sc.index {
                            c_indexes.push(format!(
                                r#"CREATE INDEX IF NOT EXISTS "idx_{}_{}" ON "{}"("{}")"#,
                                child, sc.col_name, child, sc.col_name
                            ));
                        }
                    }
                }
            }

            c_defs.push(r#"PRIMARY KEY ("_parent_id", "_seq")"#.to_string());
            let create_child = format!(
                r#"CREATE TABLE IF NOT EXISTS "{child}" ({})"#,
                c_defs.join(", ")
            );
            conn.execute(&create_child, [])?;
            ddl_log.push(create_child);

            for idx_sql in c_indexes {
                conn.execute(&idx_sql, [])?;
                ddl_log.push(idx_sql);
            }
        }
        ensure_auto_increment_start(conn, table)?;
    }

    let table_names: Vec<&str> = catalog.tables.iter().map(|t| t.name.as_str()).collect();
    conn.execute(
    "INSERT INTO _luban_meta(key, value) VALUES ('package', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    [&catalog.package],
)?;
    conn.execute(
    "INSERT INTO _luban_meta(key, value) VALUES ('tables', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    [serde_json::to_string(&table_names)?],
)?;

    Ok(ddl_log)
}

/// 确保 AUTOINCREMENT 主键的 `sqlite_sequence` 不低于配置的起点。既有数据行、
/// 已存在的更大序号都不会被回退或改写；空表首次自增从 `start` 开始。
fn ensure_auto_increment_start(conn: &Connection, table: &TableSchema) -> Result<()> {
    if !table.primary_key_auto_increment {
        return Ok(());
    }
    let start = table.primary_key_auto_increment_start.max(1);
    let pk = &table.primary_key_field;
    let max_pk: i64 = conn.query_row(
        &format!(r#"SELECT COALESCE(MAX("{}"), 0) FROM "{}""#, pk, table.name),
        [],
        |row| row.get(0),
    )?;
    let current_seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM sqlite_sequence WHERE name = ?1",
            [&table.name],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let next_seq = current_seq.max(max_pk).max(start.saturating_sub(1));
    conn.execute("DELETE FROM sqlite_sequence WHERE name = ?1", [&table.name])?;
    if next_seq > 0 {
        conn.execute(
            "INSERT INTO sqlite_sequence(name, seq) VALUES (?1, ?2)",
            params![&table.name, next_seq],
        )?;
    }
    Ok(())
}

fn read_auto_increment_sequences(conn: &Connection) -> Result<BTreeMap<String, i64>> {
    let mut sequences = BTreeMap::new();
    if !table_exists(conn, "sqlite_sequence")? {
        return Ok(sequences);
    }
    let mut stmt = conn.prepare("SELECT name, seq FROM sqlite_sequence")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (name, seq) = row?;
        sequences.insert(name, seq);
    }
    Ok(sequences)
}

/// 迁移回灌后恢复 AUTOINCREMENT 序号下界：不低于旧序号、当前最大主键与配置起点。
fn restore_auto_increment_sequences(
    conn: &Connection,
    catalog: &SchemaCatalog,
    old_sequences: &BTreeMap<String, i64>,
) -> Result<()> {
    if !table_exists(conn, "sqlite_sequence")? {
        return Ok(());
    }
    for table in &catalog.tables {
        if !table.primary_key_auto_increment {
            continue;
        }
        let current: Option<i64> = conn
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = ?1",
                [&table.name],
                |row| row.get(0),
            )
            .optional()?;
        let target = current
            .unwrap_or(0)
            .max(old_sequences.get(&table.name).copied().unwrap_or(0))
            .max(table.primary_key_auto_increment_start.saturating_sub(1));
        if target <= 0 || current.is_some_and(|seq| seq >= target) {
            continue;
        }
        if current.is_some() {
            conn.execute(
                "UPDATE sqlite_sequence SET seq = ?1 WHERE name = ?2",
                params![target, &table.name],
            )?;
        } else {
            conn.execute(
                "INSERT INTO sqlite_sequence(name, seq) VALUES (?1, ?2)",
                params![&table.name, target],
            )?;
        }
    }
    Ok(())
}

fn same_field_storage_shape(old: &FieldSchema, new: &FieldSchema) -> bool {
    same_storage_kind(&old.kind, &new.kind)
}

/// 比较两个字段是否共享同一种 SQLite 存储形态；引用过滤条件、说明、导出端、
/// 索引等元数据变化不需要重置原列的值。
fn same_storage_kind(old: &FieldKind, new: &FieldKind) -> bool {
    match (old, new) {
        (FieldKind::Scalar(a), FieldKind::Scalar(b)) => a == b,
        (FieldKind::Enum(a), FieldKind::Enum(b)) => a.proto_type_name == b.proto_type_name,
        (FieldKind::Ref(a), FieldKind::Ref(b)) => {
            a.scalar_type == b.scalar_type
                && a.target_table == b.target_table
                && a.target_field == b.target_field
        }
        (FieldKind::Object(a), FieldKind::Object(b)) => a.name == b.name,
        (FieldKind::List(a), FieldKind::List(b)) => match (a.as_ref(), b.as_ref()) {
            (ListItemKind::Scalar(a), ListItemKind::Scalar(b)) => a == b,
            (ListItemKind::Enum(a), ListItemKind::Enum(b)) => {
                a.proto_type_name == b.proto_type_name
            }
            (ListItemKind::Ref(a), ListItemKind::Ref(b)) => {
                a.scalar_type == b.scalar_type
                    && a.target_table == b.target_table
                    && a.target_field == b.target_field
            }
            (ListItemKind::Object(a), ListItemKind::Object(b)) => a.name == b.name,
            _ => false,
        },
        _ => false,
    }
}

fn transform_rows_for_changed_schema(
    old_table: &TableSchema,
    new_table: &TableSchema,
    rows: Vec<JsonValue>,
    defaults: &BTreeMap<String, JsonValue>,
) -> Vec<JsonValue> {
    let old_by_number: BTreeMap<u32, &FieldSchema> = old_table
        .fields
        .iter()
        .map(|field| (field.number, field))
        .collect();
    rows.into_iter()
        .map(|row| {
            let old_object = row.as_object().cloned().unwrap_or_default();
            let mut next = JsonMap::new();
            for field in &new_table.fields {
                let value = match old_by_number.get(&field.number).copied() {
                    Some(old_field) if same_field_storage_shape(old_field, field) => old_object
                        .get(&old_field.name)
                        .cloned()
                        .unwrap_or(JsonValue::Null),
                    _ => defaults
                        .get(&field.name)
                        .cloned()
                        .unwrap_or(JsonValue::Null),
                };
                next.insert(field.name.clone(), value);
            }
            JsonValue::Object(next)
        })
        .collect()
}

fn explicit_index_names(tx: &Transaction<'_>, table_name: &str) -> Result<Vec<String>> {
    let mut stmt = tx.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = ?1 AND sql IS NOT NULL",
    )?;
    let names = stmt
        .query_map([table_name], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(names)
}

/// `init_schema` 为一张表（含 repeated 子表）创建的全部显式索引。
/// 重命名后先移除旧名字的索引，再用此函数按新表名重建。
fn catalog_index_statements(table: &TableSchema) -> Vec<String> {
    let mut statements = Vec::new();
    for col in flatten_fields(&table.fields, "", &[]) {
        if col.index && !col.primary_key {
            statements.push(format!(
                r#"CREATE INDEX IF NOT EXISTS "idx_{}_{}" ON "{}"("{}")"#,
                table.name, col.col_name, table.name, col.col_name
            ));
        }
    }
    for (field, item_kind) in list_fields(table) {
        let child = child_table_name(&table.name, &field.name);
        statements.push(format!(
            r#"CREATE INDEX IF NOT EXISTS "idx_{}_parent" ON "{}"("_parent_id")"#,
            child, child
        ));
        match item_kind {
            ListItemKind::Ref(_) => statements.push(format!(
                r#"CREATE INDEX IF NOT EXISTS "idx_{}_value" ON "{}"("value")"#,
                child, child
            )),
            ListItemKind::Object(obj) => {
                for sub in flatten_fields(&obj.fields, "", &[]) {
                    if sub.index {
                        statements.push(format!(
                            r#"CREATE INDEX IF NOT EXISTS "idx_{}_{}" ON "{}"("{}")"#,
                            child, sub.col_name, child, sub.col_name
                        ));
                    }
                }
            }
            ListItemKind::Scalar(_) | ListItemKind::Enum(_) => {}
        }
    }
    statements
}

fn write_tables_meta(tx: &Transaction<'_>, catalog: &SchemaCatalog) -> Result<()> {
    let names: Vec<&str> = catalog
        .tables
        .iter()
        .map(|table| table.name.as_str())
        .collect();
    tx.execute(
        "INSERT INTO _luban_meta(key, value) VALUES ('tables', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [serde_json::to_string(&names)?],
    )?;
    Ok(())
}

fn table_exists(conn: &Connection, table_name: &str) -> Result<bool> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [table_name],
            |r| r.get(0),
        )
        .ok();
    Ok(exists.is_some())
}

fn existing_table_columns(conn: &Connection, table_name: &str) -> Result<HashSet<String>> {
    let mut set = HashSet::new();
    let mut stmt = conn.prepare(&format!(r#"PRAGMA table_info("{table_name}")"#))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        set.insert(name);
    }
    Ok(set)
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn upsert_row_tx(
    tx: &Transaction<'_>,
    catalog: &SchemaCatalog,
    table: &TableSchema,
    row: &JsonValue,
) -> Result<SqlValue> {
    let row_obj = row
        .as_object()
        .ok_or_else(|| anyhow!("表 {} 的行数据必须是 JSON Object", table.name))?;

    let main_cols = flatten_fields(&table.fields, "", &[]);

    // 判断是否为自增主键的新增插入（省略主键、主键为 null 或 0）
    let pk_input = row_obj.get(&table.primary_key_field);
    let pk_is_absent_or_zero = match pk_input {
        None | Some(JsonValue::Null) => true,
        Some(JsonValue::Number(n))
            if table.primary_key_type.is_integer() && n.as_i64() == Some(0) =>
        {
            true
        }
        _ => false,
    };

    if pk_is_absent_or_zero && !table.primary_key_auto_increment {
        bail!(
            "表 {} 的主键字段 '{}' 未启用 auto_increment，写入时必须提供有效主键值",
            table.name,
            table.primary_key_field
        );
    }

    let auto_assign_pk = pk_is_absent_or_zero && table.primary_key_auto_increment;

    let mut col_names = Vec::with_capacity(main_cols.len());
    let mut values = Vec::with_capacity(main_cols.len());
    let mut pk_sql_val: Option<SqlValue> = None;

    for col in &main_cols {
        if col.primary_key && auto_assign_pk {
            continue;
        }
        let json_val = extract_json_path(row, &col.path);
        let sql_val = json_to_sql(&table.name, &col.col_name, &col.kind, json_val)?;
        if let LeafKind::Ref(r) = &col.kind {
            validate_single_ref_value(tx, catalog, &table.name, &col.col_name, r, &sql_val)?;
        }
        if col.primary_key {
            pk_sql_val = Some(sql_val.clone());
        }
        col_names.push(col.col_name.clone());
        values.push(sql_val);
    }

    let pk_val = if auto_assign_pk {
        if col_names.is_empty() {
            let sql = format!(r#"INSERT INTO "{}" DEFAULT VALUES"#, table.name);
            tx.execute(&sql, [])
                .with_context(|| format!("自增写入主表 {} 失败", table.name))?;
        } else {
            let cols_quoted: Vec<String> = col_names.iter().map(|c| format!(r#""{c}""#)).collect();
            let placeholders: Vec<String> =
                (1..=col_names.len()).map(|i| format!("?{i}")).collect();
            let sql = format!(
                r#"INSERT INTO "{}" ({}) VALUES ({})"#,
                table.name,
                cols_quoted.join(", "),
                placeholders.join(", ")
            );
            tx.execute(&sql, params_from_iter(values.iter()))
                .with_context(|| format!("自增写入主表 {} 失败", table.name))?;
        }
        SqlValue::Integer(tx.last_insert_rowid())
    } else {
        let pk_val = pk_sql_val.ok_or_else(|| anyhow!("表 {} 缺少主键值", table.name))?;
        let cols_quoted: Vec<String> = col_names.iter().map(|c| format!(r#""{c}""#)).collect();
        let placeholders: Vec<String> = (1..=col_names.len()).map(|i| format!("?{i}")).collect();
        let updates: Vec<String> = col_names
            .iter()
            .filter(|c| **c != table.primary_key_field)
            .map(|c| format!(r#""{c}" = excluded."{c}""#))
            .collect();

        let sql = if updates.is_empty() {
            format!(
                r#"INSERT INTO "{}" ({}) VALUES ({}) ON CONFLICT("{}") DO NOTHING"#,
                table.name,
                cols_quoted.join(", "),
                placeholders.join(", "),
                table.primary_key_field
            )
        } else {
            format!(
                r#"INSERT INTO "{}" ({}) VALUES ({}) ON CONFLICT("{}") DO UPDATE SET {}"#,
                table.name,
                cols_quoted.join(", "),
                placeholders.join(", "),
                table.primary_key_field,
                updates.join(", ")
            )
        };

        tx.execute(&sql, params_from_iter(values.iter()))
            .with_context(|| format!("写入主表 {} 失败", table.name))?;
        pk_val
    };

    // 写入各个 repeated 子表
    for (lf, item_kind) in list_fields(table) {
        let child = child_table_name(&table.name, &lf.name);
        tx.execute(
            &format!(r#"DELETE FROM "{child}" WHERE "_parent_id" = ?1"#),
            [&pk_val],
        )?;

        let items = match row_obj.get(&lf.name) {
            None | Some(JsonValue::Null) => Vec::new(),
            Some(JsonValue::Array(arr)) => arr.clone(),
            Some(other) => bail!(
                "{}.{} 期望 JSON 数组，实际为 {}",
                table.name,
                lf.name,
                other
            ),
        };

        for (seq, elem) in items.iter().enumerate() {
            match item_kind {
                ListItemKind::Scalar(st) => {
                    let v = json_to_sql(&table.name, &lf.name, &LeafKind::Scalar(*st), Some(elem))?;
                    tx.execute(
                        &format!(
                            r#"INSERT INTO "{child}" ("_parent_id", "_seq", "value") VALUES (?1, ?2, ?3)"#
                        ),
                        params_from_iter([pk_val.clone(), SqlValue::Integer(seq as i64), v]),
                    )?;
                }
                ListItemKind::Enum(en) => {
                    let v = json_to_sql(
                        &table.name,
                        &lf.name,
                        &LeafKind::Enum(en.clone()),
                        Some(elem),
                    )?;
                    tx.execute(
                        &format!(
                            r#"INSERT INTO "{child}" ("_parent_id", "_seq", "value") VALUES (?1, ?2, ?3)"#
                        ),
                        params_from_iter([pk_val.clone(), SqlValue::Integer(seq as i64), v]),
                    )?;
                }
                ListItemKind::Ref(r) => {
                    let v =
                        json_to_sql(&table.name, &lf.name, &LeafKind::Ref(r.clone()), Some(elem))?;
                    validate_single_ref_value(
                        tx,
                        catalog,
                        &table.name,
                        &format!("{}[{}]", lf.name, seq),
                        r,
                        &v,
                    )?;
                    tx.execute(
                        &format!(
                            r#"INSERT INTO "{child}" ("_parent_id", "_seq", "value") VALUES (?1, ?2, ?3)"#
                        ),
                        params_from_iter([pk_val.clone(), SqlValue::Integer(seq as i64), v]),
                    )?;
                }
                ListItemKind::Object(obj) => {
                    let sub_cols = flatten_fields(&obj.fields, "", &[]);
                    let mut c_names = vec!["_parent_id".to_string(), "_seq".to_string()];
                    let mut c_vals = vec![pk_val.clone(), SqlValue::Integer(seq as i64)];

                    for sc in &sub_cols {
                        let sub_json = extract_json_path(elem, &sc.path);
                        let sub_sql = json_to_sql(
                            &table.name,
                            &format!("{}[{}].{}", lf.name, seq, sc.col_name),
                            &sc.kind,
                            sub_json,
                        )?;
                        if let LeafKind::Ref(r) = &sc.kind {
                            validate_single_ref_value(
                                tx,
                                catalog,
                                &table.name,
                                &format!("{}[{}].{}", lf.name, seq, sc.col_name),
                                r,
                                &sub_sql,
                            )?;
                        }
                        c_names.push(sc.col_name.clone());
                        c_vals.push(sub_sql);
                    }

                    let quoted: Vec<String> = c_names.iter().map(|c| format!(r#""{c}""#)).collect();
                    let ph: Vec<String> = (1..=c_names.len()).map(|i| format!("?{i}")).collect();
                    let insert_sql = format!(
                        r#"INSERT INTO "{child}" ({}) VALUES ({})"#,
                        quoted.join(", "),
                        ph.join(", ")
                    );
                    tx.execute(&insert_sql, params_from_iter(c_vals.iter()))
                        .with_context(|| format!("写入子表 {child} 第 {seq} 项失败"))?;
                }
            }
        }
    }

    Ok(pk_val)
}

pub fn evaluate_filter_clause(clause: &FilterClause, actual: &SqlValue) -> bool {
    match clause.op {
        FilterOp::Eq => clause
            .values
            .first()
            .is_some_and(|exp| filter_val_eq(exp, actual)),
        FilterOp::Ne => clause
            .values
            .first()
            .is_some_and(|exp| !filter_val_eq(exp, actual)),
        FilterOp::Gt => clause
            .values
            .first()
            .and_then(|exp| filter_val_cmp(actual, exp))
            .is_some_and(|ord| ord.is_gt()),
        FilterOp::Ge => clause
            .values
            .first()
            .and_then(|exp| filter_val_cmp(actual, exp))
            .is_some_and(|ord| ord.is_ge()),
        FilterOp::Lt => clause
            .values
            .first()
            .and_then(|exp| filter_val_cmp(actual, exp))
            .is_some_and(|ord| ord.is_lt()),
        FilterOp::Le => clause
            .values
            .first()
            .and_then(|exp| filter_val_cmp(actual, exp))
            .is_some_and(|ord| ord.is_le()),
        FilterOp::In => clause.values.iter().any(|exp| filter_val_eq(exp, actual)),
        FilterOp::NotIn => clause.values.iter().all(|exp| !filter_val_eq(exp, actual)),
    }
}

fn filter_actual_for_row(
    table: &TableSchema,
    field: &FieldSchema,
    row: &JsonValue,
) -> Result<SqlValue> {
    match &field.kind {
        FieldKind::Enum(en) => match row.get(&field.name) {
            None | Some(JsonValue::Null) => Ok(SqlValue::Integer(0)),
            Some(value) => Ok(SqlValue::Integer(en.resolve_json(value)? as i64)),
        },
        FieldKind::Scalar(scalar) => {
            scalar_json_to_sql(&table.name, &field.name, *scalar, row.get(&field.name))
        }
        _ => bail!(
            "表 {} 的字段 '{}' 不属于可过滤的标量或枚举类型",
            table.name,
            field.name
        ),
    }
}

fn filter_val_eq(expected: &FilterValue, actual: &SqlValue) -> bool {
    match (expected, actual) {
        (FilterValue::Int(exp), SqlValue::Integer(act)) => exp == act,
        (FilterValue::Int(exp), SqlValue::Real(act)) => (*exp as f64 - *act).abs() < 1e-9,
        (FilterValue::Float(exp), SqlValue::Real(act)) => (exp - act).abs() < 1e-9,
        (FilterValue::Float(exp), SqlValue::Integer(act)) => (exp - (*act as f64)).abs() < 1e-9,
        (FilterValue::Text(exp), SqlValue::Text(act)) => exp == act,
        _ => false,
    }
}

fn filter_val_cmp(actual: &SqlValue, expected: &FilterValue) -> Option<std::cmp::Ordering> {
    match (actual, expected) {
        (SqlValue::Integer(act), FilterValue::Int(exp)) => Some(act.cmp(exp)),
        (SqlValue::Real(act), FilterValue::Float(exp)) => act.partial_cmp(exp),
        (SqlValue::Integer(act), FilterValue::Float(exp)) => (*act as f64).partial_cmp(exp),
        (SqlValue::Real(act), FilterValue::Int(exp)) => act.partial_cmp(&(*exp as f64)),
        _ => None,
    }
}

fn validate_single_ref_value(
    conn: &Connection,
    catalog: &SchemaCatalog,
    source_table: &str,
    source_field: &str,
    r: &RefSchema,
    val: &SqlValue,
) -> Result<()> {
    // 禁止空引用（零值/空串/NULL）
    match val {
        SqlValue::Null => bail!("{source_table}.{source_field} 存在空引用（NULL）"),
        SqlValue::Integer(0) => {
            bail!(
                "{source_table}.{source_field} 引用值为 0（空引用），必须指向 {}.{} 中存在的有效行",
                r.target_table,
                r.target_field
            )
        }
        SqlValue::Text(s) if s.trim().is_empty() => {
            bail!(
                "{source_table}.{source_field} 引用值为空字符串（空引用），必须指向 {}.{} 中存在的有效行",
                r.target_table,
                r.target_field
            )
        }
        _ => {}
    }

    let exists_sql = format!(
        r#"SELECT 1 FROM "{}" WHERE "{}" = ?1 LIMIT 1"#,
        r.target_table, r.target_field
    );
    let exists: Option<i64> = conn.query_row(&exists_sql, [val], |row| row.get(0)).ok();
    if exists.is_none() {
        bail!(
            "{source_table}.{source_field} 引用的目标 {}.{} = {} 不存在！",
            r.target_table,
            r.target_field,
            format_sql_val(val)
        );
    }

    // 校验所有过滤条件子句（支持多条件 AND、比较运算符与 IN / NOT IN）
    if let Some(filter) = &r.filter {
        for clause in &filter.clauses {
            let check_sql = format!(
                r#"SELECT "{}" FROM "{}" WHERE "{}" = ?1"#,
                clause.column, r.target_table, r.target_field
            );
            let actual: SqlValue = conn.query_row(&check_sql, [val], |row| row.get(0))?;
            if !evaluate_filter_clause(clause, &actual) {
                let actual_desc =
                    describe_target_col_value(catalog, &r.target_table, &clause.column, &actual);
                bail!(
                    "{source_table}.{source_field} 引用了 {}.{} = {}，但目标行不满足过滤条件 '{}'（期望 {} {}，实际 {} = {}）",
                    r.target_table,
                    r.target_field,
                    format_sql_val(val),
                    filter.raw_expr,
                    clause.column,
                    clause.expected_summary(),
                    clause.column,
                    actual_desc
                );
            }
        }
    }

    Ok(())
}

fn describe_target_col_value(
    catalog: &SchemaCatalog,
    target_table: &str,
    col: &str,
    actual: &SqlValue,
) -> String {
    if let Some(t) = catalog.find_table(target_table)
        && let Some(f) = t.find_field(col)
        && let (FieldKind::Enum(en), SqlValue::Integer(num)) = (&f.kind, actual)
        && let Some(name) = en.name_of(*num as i32)
    {
        return format!("{name}({num})");
    }
    format_sql_val(actual)
}

fn validate_all_tx(tx: &Transaction<'_>, catalog: &SchemaCatalog) -> Result<()> {
    let mut report = Vec::new();
    validate_all_conn(tx, catalog, &mut report)
}

fn validate_all_conn(
    conn: &Connection,
    catalog: &SchemaCatalog,
    report: &mut Vec<String>,
) -> Result<()> {
    // 1. SQLite 原生外键检查
    let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let fk_errors: Vec<String> = fk_stmt
        .query_map([], |row| {
            let tbl: String = row.get(0)?;
            let rowid: i64 = row.get(1)?;
            let parent: String = row.get(2)?;
            Ok(format!("表 {tbl} (rowid={rowid}) 外键指向 {parent} 失败"))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !fk_errors.is_empty() {
        bail!("SQLite 外键校验失败:\n- {}", fk_errors.join("\n- "));
    }

    // 2. 逐表校验所有主表与子表的引用非空、多条件过滤以及枚举值合法性
    for table in &catalog.tables {
        let count: i64 = conn.query_row(
            &format!(r#"SELECT COUNT(*) FROM "{}""#, table.name),
            [],
            |r| r.get(0),
        )?;

        let main_cols = flatten_fields(&table.fields, "", &[]);
        for col in &main_cols {
            match &col.kind {
                LeafKind::Ref(r) => {
                    let mut stmt = conn.prepare(&format!(
                        r#"SELECT "{}", "{}" FROM "{}""#,
                        table.primary_key_field, col.col_name, table.name
                    ))?;
                    let mut rows = stmt.query([])?;
                    while let Some(row) = rows.next()? {
                        let pk: SqlValue = row.get(0)?;
                        let val: SqlValue = row.get(1)?;
                        validate_single_ref_value(
                            conn,
                            catalog,
                            &format!(
                                "{}[{}={}]",
                                table.name,
                                table.primary_key_field,
                                format_sql_val(&pk)
                            ),
                            &col.col_name,
                            r,
                            &val,
                        )?;
                    }
                }
                LeafKind::Enum(en) => {
                    let mut stmt = conn.prepare(&format!(
                        r#"SELECT "{}", "{}" FROM "{}""#,
                        table.primary_key_field, col.col_name, table.name
                    ))?;
                    let mut rows = stmt.query([])?;
                    while let Some(row) = rows.next()? {
                        let pk: SqlValue = row.get(0)?;
                        let num: i64 = row.get(1)?;
                        if !en.has_number(num as i32) {
                            bail!(
                                "{}[{}={}].{} 枚举值 {} 非法（枚举 {}）",
                                table.name,
                                table.primary_key_field,
                                format_sql_val(&pk),
                                col.col_name,
                                num,
                                en.full_name
                            );
                        }
                    }
                }
                LeafKind::Scalar(_) => {}
            }
        }

        // 子表校验
        for (lf, item_kind) in list_fields(table) {
            let child = child_table_name(&table.name, &lf.name);
            match item_kind {
                ListItemKind::Ref(r) => {
                    let mut stmt = conn.prepare(&format!(
                        r#"SELECT "_parent_id", "_seq", "value" FROM "{child}""#
                    ))?;
                    let mut rows = stmt.query([])?;
                    while let Some(row) = rows.next()? {
                        let pk: SqlValue = row.get(0)?;
                        let seq: i64 = row.get(1)?;
                        let val: SqlValue = row.get(2)?;
                        validate_single_ref_value(
                            conn,
                            catalog,
                            &format!(
                                "{}[{}={}]",
                                table.name,
                                table.primary_key_field,
                                format_sql_val(&pk)
                            ),
                            &format!("{}[{}]", lf.name, seq),
                            r,
                            &val,
                        )?;
                    }
                }
                ListItemKind::Enum(en) => {
                    let mut stmt = conn.prepare(&format!(
                        r#"SELECT "_parent_id", "_seq", "value" FROM "{child}""#
                    ))?;
                    let mut rows = stmt.query([])?;
                    while let Some(row) = rows.next()? {
                        let pk: SqlValue = row.get(0)?;
                        let seq: i64 = row.get(1)?;
                        let num: i64 = row.get(2)?;
                        if !en.has_number(num as i32) {
                            bail!(
                                "{}[{}={}].{}[{}] 枚举值 {} 非法",
                                table.name,
                                table.primary_key_field,
                                format_sql_val(&pk),
                                lf.name,
                                seq,
                                num
                            );
                        }
                    }
                }
                ListItemKind::Object(obj) => {
                    let sub_cols = flatten_fields(&obj.fields, "", &[]);
                    for sc in &sub_cols {
                        match &sc.kind {
                            LeafKind::Ref(r) => {
                                let mut stmt = conn.prepare(&format!(
                                    r#"SELECT "_parent_id", "_seq", "{}" FROM "{child}""#,
                                    sc.col_name
                                ))?;
                                let mut rows = stmt.query([])?;
                                while let Some(row) = rows.next()? {
                                    let pk: SqlValue = row.get(0)?;
                                    let seq: i64 = row.get(1)?;
                                    let val: SqlValue = row.get(2)?;
                                    validate_single_ref_value(
                                        conn,
                                        catalog,
                                        &format!(
                                            "{}[{}={}]",
                                            table.name,
                                            table.primary_key_field,
                                            format_sql_val(&pk)
                                        ),
                                        &format!("{}[{}].{}", lf.name, seq, sc.col_name),
                                        r,
                                        &val,
                                    )?;
                                }
                            }
                            LeafKind::Enum(en) => {
                                let mut stmt = conn.prepare(&format!(
                                    r#"SELECT "_parent_id", "_seq", "{}" FROM "{child}""#,
                                    sc.col_name
                                ))?;
                                let mut rows = stmt.query([])?;
                                while let Some(row) = rows.next()? {
                                    let pk: SqlValue = row.get(0)?;
                                    let seq: i64 = row.get(1)?;
                                    let num: i64 = row.get(2)?;
                                    if !en.has_number(num as i32) {
                                        bail!(
                                            "{}[{}={}].{}[{}].{} 枚举值 {} 非法",
                                            table.name,
                                            table.primary_key_field,
                                            format_sql_val(&pk),
                                            lf.name,
                                            seq,
                                            sc.col_name,
                                            num
                                        );
                                    }
                                }
                            }
                            LeafKind::Scalar(_) => {}
                        }
                    }
                }
                ListItemKind::Scalar(_) => {}
            }
        }

        report.push(format!("{}: {} rows OK", table.name, count));
    }

    Ok(())
}

pub fn query_rows_conn(
    conn: &Connection,
    table: &TableSchema,
    where_clause: Option<&str>,
    sort_by: Option<(&str, SortDir)>,
) -> Result<Vec<JsonValue>> {
    query_rows_conn_inner(conn, table, where_clause, sort_by, true)
}

fn query_rows_conn_inner(
    conn: &Connection,
    table: &TableSchema,
    where_clause: Option<&str>,
    sort_by: Option<(&str, SortDir)>,
    include_repeated: bool,
) -> Result<Vec<JsonValue>> {
    let main_cols = flatten_fields(&table.fields, "", &[]);
    let cols_sql: Vec<String> = main_cols
        .iter()
        .map(|c| format!(r#""{}""#, c.col_name))
        .collect();

    let mut sql = format!(r#"SELECT {} FROM "{}""#, cols_sql.join(", "), table.name);
    if let Some(w) = where_clause
        && !w.trim().is_empty()
    {
        sql.push_str(&format!(" WHERE {w}"));
    }

    if let Some((sort_col, dir)) = sort_by {
        let target = main_cols
            .iter()
            .find(|c| c.col_name == sort_col)
            .ok_or_else(|| anyhow!("表 {} 中不存在可排序列 '{}'", table.name, sort_col))?;
        if !target.kind.is_sortable() {
            bail!("表 {} 的列 '{}' 不支持排序", table.name, sort_col);
        }
        if sort_col == table.primary_key_field {
            sql.push_str(&format!(r#" ORDER BY "{sort_col}" {}"#, dir.sql_keyword()));
        } else {
            sql.push_str(&format!(
                r#" ORDER BY "{sort_col}" {}, "{}" ASC"#,
                dir.sql_keyword(),
                table.primary_key_field
            ));
        }
    } else {
        sql.push_str(&format!(r#" ORDER BY "{}" ASC"#, table.primary_key_field));
    }

    let has_where = where_clause.is_some_and(|w| !w.trim().is_empty());
    // 先读完主查询并收集命中父主键；释放 statement 后再按主键集合读取子表，
    // 不把原始 WHERE 二次嵌入子查询（注释 / UNION / 非确定函数都只求值一次）。
    let (pending, matched_keys) = {
        let mut stmt = conn
            .prepare(&sql)
            .with_context(|| format!("执行查询失败: {sql}"))?;
        let mut rows = stmt.query([])?;
        let mut pending: Vec<(JsonMap<String, JsonValue>, String)> = Vec::new();
        let mut matched_keys: Vec<SqlValue> = Vec::new();
        while let Some(row) = rows.next()? {
            let mut obj = JsonMap::new();
            let mut pk_val: Option<SqlValue> = None;
            for (i, col) in main_cols.iter().enumerate() {
                let v: SqlValue = row.get(i)?;
                if col.primary_key {
                    pk_val = Some(v.clone());
                }
                let jv = sql_to_json(&col.kind, &v)?;
                insert_json_path(&mut obj, &col.path, jv);
            }
            let pk = pk_val.ok_or_else(|| anyhow!("读取表 {} 主键失败", table.name))?;
            if has_where {
                matched_keys.push(pk.clone());
            }
            pending.push((obj, format_pk_plain(&pk)));
        }
        (pending, matched_keys)
    };
    if pending.is_empty() {
        return Ok(Vec::new());
    }

    // 一次扫描（或按命中父主键分块）读取每个 repeated 子表并按父主键分组，
    // 避免每行 × 每个列表字段反复 prepare / query。
    let child_fields = if include_repeated {
        list_fields(table)
    } else {
        Vec::new()
    };
    let parent_keys = has_where.then_some(matched_keys.as_slice());
    let mut child_maps = child_fields
        .iter()
        .map(|(field, item_kind)| load_list_children(conn, table, parent_keys, field, item_kind))
        .collect::<Result<Vec<_>>>()?;

    let mut out = Vec::with_capacity(pending.len());
    for (mut obj, pk_key) in pending {
        for ((field, _), grouped) in child_fields.iter().zip(child_maps.iter_mut()) {
            obj.insert(
                field.name.clone(),
                JsonValue::Array(grouped.remove(&pk_key).unwrap_or_default()),
            );
        }
        out.push(JsonValue::Object(obj));
    }
    Ok(out)
}

fn load_list_children(
    conn: &Connection,
    parent_table: &TableSchema,
    parent_keys: Option<&[SqlValue]>,
    field: &FieldSchema,
    item_kind: &ListItemKind,
) -> Result<HashMap<String, Vec<JsonValue>>> {
    let child = child_table_name(&parent_table.name, &field.name);
    let mut grouped: HashMap<String, Vec<JsonValue>> = HashMap::new();
    match parent_keys {
        Some([]) => {}
        Some(keys) => {
            // 分块绑定父主键，避免 SQLite 变量上限；块内每个父行的子项仍保持 _seq 顺序。
            for chunk in keys.chunks(400) {
                load_child_chunk(conn, &child, Some(chunk), item_kind, &mut grouped)?;
            }
        }
        None => load_child_chunk(conn, &child, None, item_kind, &mut grouped)?,
    }
    Ok(grouped)
}

fn load_child_chunk(
    conn: &Connection,
    child: &str,
    parent_keys: Option<&[SqlValue]>,
    item_kind: &ListItemKind,
    grouped: &mut HashMap<String, Vec<JsonValue>>,
) -> Result<()> {
    let filter_sql = match parent_keys {
        Some(keys) => format!(
            r#" WHERE "_parent_id" IN ({})"#,
            vec!["?"; keys.len()].join(", ")
        ),
        None => String::new(),
    };
    match item_kind {
        ListItemKind::Scalar(scalar) => {
            let mut stmt = conn.prepare(&format!(
                r#"SELECT "_parent_id", "value" FROM "{child}"{filter_sql} ORDER BY "_parent_id", "_seq" ASC"#
            ))?;
            let mut rows = match parent_keys {
                Some(keys) => stmt.query(params_from_iter(keys.iter()))?,
                None => stmt.query([])?,
            };
            while let Some(row) = rows.next()? {
                let parent: SqlValue = row.get(0)?;
                let value: SqlValue = row.get(1)?;
                grouped
                    .entry(format_pk_plain(&parent))
                    .or_default()
                    .push(sql_to_json(&LeafKind::Scalar(*scalar), &value)?);
            }
        }
        ListItemKind::Enum(enumeration) => {
            let mut stmt = conn.prepare(&format!(
                r#"SELECT "_parent_id", "value" FROM "{child}"{filter_sql} ORDER BY "_parent_id", "_seq" ASC"#
            ))?;
            let mut rows = match parent_keys {
                Some(keys) => stmt.query(params_from_iter(keys.iter()))?,
                None => stmt.query([])?,
            };
            while let Some(row) = rows.next()? {
                let parent: SqlValue = row.get(0)?;
                let value: SqlValue = row.get(1)?;
                grouped
                    .entry(format_pk_plain(&parent))
                    .or_default()
                    .push(sql_to_json(&LeafKind::Enum(enumeration.clone()), &value)?);
            }
        }
        ListItemKind::Ref(reference) => {
            let mut stmt = conn.prepare(&format!(
                r#"SELECT "_parent_id", "value" FROM "{child}"{filter_sql} ORDER BY "_parent_id", "_seq" ASC"#
            ))?;
            let mut rows = match parent_keys {
                Some(keys) => stmt.query(params_from_iter(keys.iter()))?,
                None => stmt.query([])?,
            };
            while let Some(row) = rows.next()? {
                let parent: SqlValue = row.get(0)?;
                let value: SqlValue = row.get(1)?;
                grouped
                    .entry(format_pk_plain(&parent))
                    .or_default()
                    .push(sql_to_json(&LeafKind::Ref(reference.clone()), &value)?);
            }
        }
        ListItemKind::Object(object) => {
            let sub_cols = flatten_fields(&object.fields, "", &[]);
            let sub_cols_sql: Vec<String> = sub_cols
                .iter()
                .map(|column| format!(r#""{}""#, column.col_name))
                .collect();
            let mut stmt = conn.prepare(&format!(
                r#"SELECT "_parent_id", {} FROM "{child}"{filter_sql} ORDER BY "_parent_id", "_seq" ASC"#,
                sub_cols_sql.join(", ")
            ))?;
            let mut rows = match parent_keys {
                Some(keys) => stmt.query(params_from_iter(keys.iter()))?,
                None => stmt.query([])?,
            };
            while let Some(row) = rows.next()? {
                let parent: SqlValue = row.get(0)?;
                let mut item = JsonMap::new();
                for (index, column) in sub_cols.iter().enumerate() {
                    let value: SqlValue = row.get(index + 1)?;
                    insert_json_path(&mut item, &column.path, sql_to_json(&column.kind, &value)?);
                }
                grouped
                    .entry(format_pk_plain(&parent))
                    .or_default()
                    .push(JsonValue::Object(item));
            }
        }
    }
    Ok(())
}

fn extract_json_path<'a>(root: &'a JsonValue, path: &[String]) -> Option<&'a JsonValue> {
    let mut cur = root;
    for seg in path {
        cur = cur.as_object()?.get(seg)?;
    }
    Some(cur)
}

fn insert_json_path(root: &mut JsonMap<String, JsonValue>, path: &[String], value: JsonValue) {
    if path.is_empty() {
        return;
    }
    if path.len() == 1 {
        root.insert(path[0].clone(), value);
        return;
    }
    let entry = root
        .entry(path[0].clone())
        .or_insert_with(|| JsonValue::Object(JsonMap::new()));
    if let JsonValue::Object(map) = entry {
        insert_json_path(map, &path[1..], value);
    }
}

fn json_to_sql(
    table: &str,
    field: &str,
    kind: &LeafKind,
    val: Option<&JsonValue>,
) -> Result<SqlValue> {
    match kind {
        LeafKind::Enum(en) => match val {
            None | Some(JsonValue::Null) => Ok(SqlValue::Integer(0)),
            Some(v) => Ok(SqlValue::Integer(en.resolve_json(v)? as i64)),
        },
        LeafKind::Scalar(st)
        | LeafKind::Ref(RefSchema {
            scalar_type: st, ..
        }) => scalar_json_to_sql(table, field, *st, val),
    }
}

fn scalar_json_to_sql(
    table: &str,
    field: &str,
    st: ScalarType,
    val: Option<&JsonValue>,
) -> Result<SqlValue> {
    match val {
        None | Some(JsonValue::Null) => Ok(match st {
            ScalarType::Int32
            | ScalarType::Int64
            | ScalarType::Uint32
            | ScalarType::Uint64
            | ScalarType::Bool => SqlValue::Integer(0),
            ScalarType::Float | ScalarType::Double => SqlValue::Real(0.0),
            ScalarType::String => SqlValue::Text(String::new()),
            ScalarType::Bytes => SqlValue::Blob(Vec::new()),
        }),
        Some(v) => match st {
            ScalarType::Int32 | ScalarType::Int64 => {
                let n = v
                    .as_i64()
                    .ok_or_else(|| anyhow!("{table}.{field} 期望整数，实际为 {v}"))?;
                Ok(SqlValue::Integer(n))
            }
            ScalarType::Uint32 | ScalarType::Uint64 => {
                let n = v
                    .as_u64()
                    .ok_or_else(|| anyhow!("{table}.{field} 期望非负整数，实际为 {v}"))?;
                Ok(SqlValue::Integer(n as i64))
            }
            ScalarType::Float | ScalarType::Double => {
                let f = v
                    .as_f64()
                    .ok_or_else(|| anyhow!("{table}.{field} 期望浮点数，实际为 {v}"))?;
                Ok(SqlValue::Real(f))
            }
            ScalarType::Bool => {
                let b = v
                    .as_bool()
                    .ok_or_else(|| anyhow!("{table}.{field} 期望布尔值，实际为 {v}"))?;
                Ok(SqlValue::Integer(if b { 1 } else { 0 }))
            }
            ScalarType::String => {
                let s = v
                    .as_str()
                    .ok_or_else(|| anyhow!("{table}.{field} 期望字符串，实际为 {v}"))?;
                Ok(SqlValue::Text(s.to_string()))
            }
            ScalarType::Bytes => {
                let arr = v
                    .as_array()
                    .ok_or_else(|| anyhow!("{table}.{field} 期望字节数组，实际为 {v}"))?;
                let bytes: Result<Vec<u8>> = arr
                    .iter()
                    .map(|x| {
                        let b = x
                            .as_u64()
                            .ok_or_else(|| anyhow!("{table}.{field} 字节数组元素非法: {x}"))?;
                        Ok(b as u8)
                    })
                    .collect();
                Ok(SqlValue::Blob(bytes?))
            }
        },
    }
}

fn sql_to_json(kind: &LeafKind, val: &SqlValue) -> Result<JsonValue> {
    match kind {
        LeafKind::Enum(en) => {
            let n = match val {
                SqlValue::Integer(i) => *i as i32,
                _ => bail!("枚举列期望 INTEGER"),
            };
            if let Some(name) = en.name_of(n) {
                Ok(JsonValue::String(name.to_string()))
            } else {
                Ok(JsonValue::from(n))
            }
        }
        LeafKind::Scalar(st)
        | LeafKind::Ref(RefSchema {
            scalar_type: st, ..
        }) => match (st, val) {
            (ScalarType::Bool, SqlValue::Integer(i)) => Ok(JsonValue::Bool(*i != 0)),
            (ScalarType::Int32 | ScalarType::Int64, SqlValue::Integer(i)) => {
                Ok(JsonValue::from(*i))
            }
            (ScalarType::Uint32 | ScalarType::Uint64, SqlValue::Integer(i)) => {
                Ok(JsonValue::from(*i as u64))
            }
            (ScalarType::Float | ScalarType::Double, SqlValue::Real(f)) => Ok(JsonValue::from(*f)),
            (ScalarType::String, SqlValue::Text(s)) => Ok(JsonValue::String(s.clone())),
            (ScalarType::Bytes, SqlValue::Blob(b)) => Ok(JsonValue::Array(
                b.iter().map(|x| JsonValue::from(*x)).collect(),
            )),
            _ => bail!("SQL 值 {:?} 与类型 {:?} 不匹配", val, st),
        },
    }
}

fn parse_pk_str(st: ScalarType, raw: &str) -> Result<SqlValue> {
    match st {
        ScalarType::Int32 | ScalarType::Int64 | ScalarType::Uint32 | ScalarType::Uint64 => {
            let n = raw
                .parse::<i64>()
                .with_context(|| format!("主键值 '{raw}' 不是合法整数"))?;
            Ok(SqlValue::Integer(n))
        }
        ScalarType::String => Ok(SqlValue::Text(raw.to_string())),
        _ => bail!("不支持的主键类型: {:?}", st),
    }
}

fn format_pk_plain(v: &SqlValue) -> String {
    match v {
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Text(s) => s.clone(),
        SqlValue::Real(f) => f.to_string(),
        SqlValue::Null => String::new(),
        SqlValue::Blob(b) => format!("<blob {}B>", b.len()),
    }
}

fn format_sql_val(v: &SqlValue) -> String {
    match v {
        SqlValue::Null => "NULL".to_string(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(f) => f.to_string(),
        SqlValue::Text(s) => format!("'{s}'"),
        SqlValue::Blob(b) => format!("<blob {}B>", b.len()),
    }
}

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, Transaction, params_from_iter};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::schema::{
    EnumSchema, FieldKind, FieldSchema, FilterValue, ListItemKind, RefSchema, ScalarType,
    SchemaCatalog, TableSchema,
};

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

pub fn flatten_fields(fields: &[FieldSchema], prefix: &str, path_prefix: &[String]) -> Vec<FlatColumn> {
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
                index: f.index,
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
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("创建数据库目录失败: {}", parent.display()))?;
            }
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

    /// 根据 SchemaCatalog 在 SQLite 中创建表、外键约束和索引（按拓扑依赖顺序）
    pub fn init_schema(&mut self, catalog: &SchemaCatalog, reset: bool) -> Result<Vec<String>> {
        let mut ddl_log = Vec::new();
        let tx = self.conn.transaction()?;

        if reset {
            // 按逆拓扑顺序删除旧表，避免触发外键约束报错
            for table in catalog.tables.iter().rev() {
                for (lf, _) in list_fields(table) {
                    let child = child_table_name(&table.name, &lf.name);
                    tx.execute(&format!(r#"DROP TABLE IF EXISTS "{child}""#), [])?;
                }
                tx.execute(&format!(r#"DROP TABLE IF EXISTS "{}""#, table.name), [])?;
            }
        }

        tx.execute_batch(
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
            tx.execute(&create_main, [])?;
            ddl_log.push(create_main);

            for idx_sql in indexes {
                tx.execute(&idx_sql, [])?;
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
                let create_child =
                    format!(r#"CREATE TABLE IF NOT EXISTS "{child}" ({})"#, c_defs.join(", "));
                tx.execute(&create_child, [])?;
                ddl_log.push(create_child);

                for idx_sql in c_indexes {
                    tx.execute(&idx_sql, [])?;
                    ddl_log.push(idx_sql);
                }
            }
        }

        let table_names: Vec<&str> = catalog.tables.iter().map(|t| t.name.as_str()).collect();
        tx.execute(
            "INSERT INTO _luban_meta(key, value) VALUES ('package', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&catalog.package],
        )?;
        tx.execute(
            "INSERT INTO _luban_meta(key, value) VALUES ('tables', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(&table_names)?],
        )?;

        tx.commit()?;
        Ok(ddl_log)
    }

    /// 批量导入多张表的 JSON 种子数据（按拓扑顺序，单事务原子提交）
    pub fn import_seed(
        &mut self,
        catalog: &SchemaCatalog,
        seed: &JsonValue,
    ) -> Result<BTreeMap<String, usize>> {
        let obj = seed
            .as_object()
            .ok_or_else(|| anyhow!("种子数据顶层必须是 JSON Object（key 为表名，value 为行数组）"))?;

        for key in obj.keys() {
            if catalog.find_table(key).is_none() {
                bail!("种子数据包含未知配置表 '{key}'");
            }
        }

        let mut counts = BTreeMap::new();
        let tx = self.conn.transaction()?;

        for table in &catalog.tables {
            if let Some(rows_val) = obj.get(&table.name) {
                let rows = rows_val.as_array().ok_or_else(|| {
                    anyhow!("种子数据中表 '{}' 的值必须是 JSON 数组", table.name)
                })?;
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

    /// 查询整张表（可选 SQL WHERE 条件），还原为结构化 JSON 行数组
    pub fn query_rows(
        &self,
        catalog: &SchemaCatalog,
        table_name: &str,
        where_clause: Option<&str>,
    ) -> Result<Vec<JsonValue>> {
        let table = catalog
            .find_table(table_name)
            .ok_or_else(|| anyhow!("未知配置表: {table_name}"))?;
        query_rows_conn(&self.conn, table, where_clause)
    }

    /// 全库完整性校验（外键、非空引用、过滤条件、枚举合法性）
    pub fn validate_all(&self, catalog: &SchemaCatalog) -> Result<Vec<String>> {
        let mut report = Vec::new();
        validate_all_conn(&self.conn, catalog, &mut report)?;
        Ok(report)
    }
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
        Some(JsonValue::Number(n)) if table.primary_key_type.is_integer() && n.as_i64() == Some(0) => true,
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
            let placeholders: Vec<String> = (1..=col_names.len()).map(|i| format!("?{i}")).collect();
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
                    let v = json_to_sql(
                        &table.name,
                        &lf.name,
                        &LeafKind::Ref(r.clone()),
                        Some(elem),
                    )?;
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
    let exists: Option<i64> = conn
        .query_row(&exists_sql, [val], |row| row.get(0))
        .ok();
    if exists.is_none() {
        bail!(
            "{source_table}.{source_field} 引用的目标 {}.{} = {} 不存在！",
            r.target_table,
            r.target_field,
            format_sql_val(val)
        );
    }

    // 校验可选过滤条件，例如 Tool.item_id -> ItemTable.id WHERE kind = Tool
    if let Some(filter) = &r.filter {
        let check_sql = format!(
            r#"SELECT "{}" FROM "{}" WHERE "{}" = ?1"#,
            filter.column, r.target_table, r.target_field
        );
        let actual: SqlValue = conn.query_row(&check_sql, [val], |row| row.get(0))?;
        let matched = match (&filter.expected, &actual) {
            (FilterValue::Int(exp), SqlValue::Integer(act)) => exp == act,
            (FilterValue::Text(exp), SqlValue::Text(act)) => exp == act,
            _ => false,
        };
        if !matched {
            let actual_desc = describe_target_col_value(catalog, &r.target_table, &filter.column, &actual);
            bail!(
                "{source_table}.{source_field} 引用了 {}.{} = {}，但目标行不满足过滤条件 '{}'（期望 {}，实际 {} = {}）",
                r.target_table,
                r.target_field,
                format_sql_val(val),
                filter.raw_expr,
                filter.display_value,
                filter.column,
                actual_desc
            );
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
    if let Some(t) = catalog.find_table(target_table) {
        if let Some(f) = t.find_field(col) {
            if let (FieldKind::Enum(en), SqlValue::Integer(num)) = (&f.kind, actual) {
                if let Some(name) = en.name_of(*num as i32) {
                    return format!("{name}({num})");
                }
            }
        }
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

    // 2. 逐表校验所有主表与子表的引用非空、过滤条件以及枚举值合法性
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
                            &format!("{}[{}={}]", table.name, table.primary_key_field, format_sql_val(&pk)),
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
                            &format!("{}[{}={}]", table.name, table.primary_key_field, format_sql_val(&pk)),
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
) -> Result<Vec<JsonValue>> {
    let main_cols = flatten_fields(&table.fields, "", &[]);
    let cols_sql: Vec<String> = main_cols
        .iter()
        .map(|c| format!(r#""{}""#, c.col_name))
        .collect();

    let mut sql = format!(r#"SELECT {} FROM "{}""#, cols_sql.join(", "), table.name);
    if let Some(w) = where_clause {
        if !w.trim().is_empty() {
            sql.push_str(&format!(" WHERE {w}"));
        }
    }
    sql.push_str(&format!(r#" ORDER BY "{}" ASC"#, table.primary_key_field));

    let mut stmt = conn
        .prepare(&sql)
        .with_context(|| format!("执行查询失败: {sql}"))?;
    let mut rows = stmt.query([])?;

    let mut out = Vec::new();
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

        // 还原 repeated 子表数据
        for (lf, item_kind) in list_fields(table) {
            let child = child_table_name(&table.name, &lf.name);
            let mut arr = Vec::new();

            match item_kind {
                ListItemKind::Scalar(st) => {
                    let mut c_stmt = conn.prepare(&format!(
                        r#"SELECT "value" FROM "{child}" WHERE "_parent_id" = ?1 ORDER BY "_seq" ASC"#
                    ))?;
                    let mut c_rows = c_stmt.query([&pk])?;
                    while let Some(cr) = c_rows.next()? {
                        let v: SqlValue = cr.get(0)?;
                        arr.push(sql_to_json(&LeafKind::Scalar(*st), &v)?);
                    }
                }
                ListItemKind::Enum(en) => {
                    let mut c_stmt = conn.prepare(&format!(
                        r#"SELECT "value" FROM "{child}" WHERE "_parent_id" = ?1 ORDER BY "_seq" ASC"#
                    ))?;
                    let mut c_rows = c_stmt.query([&pk])?;
                    while let Some(cr) = c_rows.next()? {
                        let v: SqlValue = cr.get(0)?;
                        arr.push(sql_to_json(&LeafKind::Enum(en.clone()), &v)?);
                    }
                }
                ListItemKind::Ref(r) => {
                    let mut c_stmt = conn.prepare(&format!(
                        r#"SELECT "value" FROM "{child}" WHERE "_parent_id" = ?1 ORDER BY "_seq" ASC"#
                    ))?;
                    let mut c_rows = c_stmt.query([&pk])?;
                    while let Some(cr) = c_rows.next()? {
                        let v: SqlValue = cr.get(0)?;
                        arr.push(sql_to_json(&LeafKind::Ref(r.clone()), &v)?);
                    }
                }
                ListItemKind::Object(sub_obj) => {
                    let sub_cols = flatten_fields(&sub_obj.fields, "", &[]);
                    let sub_cols_sql: Vec<String> = sub_cols
                        .iter()
                        .map(|c| format!(r#""{}""#, c.col_name))
                        .collect();
                    let mut c_stmt = conn.prepare(&format!(
                        r#"SELECT {} FROM "{child}" WHERE "_parent_id" = ?1 ORDER BY "_seq" ASC"#,
                        sub_cols_sql.join(", ")
                    ))?;
                    let mut c_rows = c_stmt.query([&pk])?;
                    while let Some(cr) = c_rows.next()? {
                        let mut item_map = JsonMap::new();
                        for (idx, sc) in sub_cols.iter().enumerate() {
                            let v: SqlValue = cr.get(idx)?;
                            let jv = sql_to_json(&sc.kind, &v)?;
                            insert_json_path(&mut item_map, &sc.path, jv);
                        }
                        arr.push(JsonValue::Object(item_map));
                    }
                }
            }

            obj.insert(lf.name.clone(), JsonValue::Array(arr));
        }

        out.push(JsonValue::Object(obj));
    }

    Ok(out)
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
        LeafKind::Scalar(st) | LeafKind::Ref(RefSchema { scalar_type: st, .. }) => {
            scalar_json_to_sql(table, field, *st, val)
        }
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
        LeafKind::Scalar(st) | LeafKind::Ref(RefSchema { scalar_type: st, .. }) => match (st, val) {
            (ScalarType::Bool, SqlValue::Integer(i)) => Ok(JsonValue::Bool(*i != 0)),
            (
                ScalarType::Int32
                | ScalarType::Int64
                | ScalarType::Uint32
                | ScalarType::Uint64,
                SqlValue::Integer(i),
            ) => Ok(JsonValue::from(*i)),
            (ScalarType::Float | ScalarType::Double, SqlValue::Real(f)) => {
                Ok(JsonValue::from(*f))
            }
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

fn format_sql_val(v: &SqlValue) -> String {
    match v {
        SqlValue::Null => "NULL".to_string(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(f) => f.to_string(),
        SqlValue::Text(s) => format!("'{s}'"),
        SqlValue::Blob(b) => format!("<blob {}B>", b.len()),
    }
}

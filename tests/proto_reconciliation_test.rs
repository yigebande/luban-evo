//! 直接修改 proto 后启动时的自动 SQLite 对账：
//! - 新增（含带索引 / 外键）字段不再留下损坏索引；
//! - 改名 / 改类型 / 删除 / 嵌套变化按上次快照做无损（或仅重置改类型字段）的迁移；
//! - 没有快照的旧版本数据库按列名兜底重建，损坏索引可被自动修复。

use std::path::{Path, PathBuf};

use luban_evo::schema::SchemaCatalog;
use luban_evo::storage::ConfigDb;

fn temp_workspace(tag: &str) -> (PathBuf, PathBuf) {
    let dir =
        std::env::temp_dir().join(format!("luban_evo_reconcile_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(Path::new("protobuf").join(file), dir.join(file)).unwrap();
    }
    let db_path = dir.join("config.db");
    (dir, db_path)
}

fn seeded_db(dir: &Path, db_path: &Path) -> SchemaCatalog {
    let catalog = SchemaCatalog::load(dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(db_path).unwrap();
    db.init_schema(&catalog, true).unwrap();
    let seed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string("data/seed.json").unwrap()).unwrap();
    db.import_seed(&catalog, &seed).unwrap();
    catalog
}

fn edit_proto(dir: &Path, edit: impl FnOnce(String) -> String) {
    let path = dir.join("game_config.proto");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, edit(text)).unwrap();
}

fn item_rows(db: &ConfigDb, catalog: &SchemaCatalog) -> Vec<serde_json::Value> {
    db.query_rows_sorted(catalog, "ItemTable", None, None)
        .unwrap()
}

fn raw_connection(db_path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(db_path).unwrap()
}

#[test]
fn sync_after_direct_add_indexed_field_keeps_data_and_index_healthy() {
    let (dir, db_path) = temp_workspace("add_indexed");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);

    edit_proto(&dir, |text| {
        text.replace(
            "    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
            "    int32 weight = 6 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"重量\" }];\n    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();

    assert!(db.raw_integrity_check().unwrap().is_empty());
    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["weight"], 0);
    }
    // 之前的 SQLITE_CORRUPT_INDEX 正是发生在写入这一行时；现在必须可以正常编辑。
    let mut row = after[0].clone();
    row["name"] = serde_json::json!("改名成功");
    row["weight"] = serde_json::json!(12);
    db.upsert_row(&new, "ItemTable", &row).unwrap();
    db.validate_all(&new).unwrap();
    assert_eq!(item_rows(&db, &new)[0]["weight"], 12);

    let conn = raw_connection(&db_path);
    let index_sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'idx_ItemTable_weight'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(index_sql.contains("weight"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_after_direct_field_rename_preserves_values_by_tag() {
    let (dir, db_path) = temp_workspace("rename_field");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);
    assert!(before.iter().all(|row| row["name"].is_string()));

    edit_proto(&dir, |text| {
        text.replace(
            "    string name = 2 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具名称\" }];",
            "    string title = 2 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具名称\" }];",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();

    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["title"], old_row["name"]);
        assert!(new_row.get("name").is_none());
    }
    let conn = raw_connection(&db_path);
    let mut stmt = conn.prepare("PRAGMA table_info(\"ItemTable\")").unwrap();
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(columns.contains(&"title".to_string()));
    assert!(!columns.contains(&"name".to_string()));
    drop(stmt);
    drop(conn);

    let mut row = after[0].clone();
    row["title"] = serde_json::json!("新名字");
    db.upsert_row(&new, "ItemTable", &row).unwrap();
    assert_eq!(item_rows(&db, &new)[0]["title"], "新名字");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_after_direct_type_change_resets_only_that_field() {
    let (dir, db_path) = temp_workspace("type_change");
    let old = seeded_db(&dir, &db_path);
    let before = ConfigDb::open(&db_path)
        .unwrap()
        .query_rows_sorted(&old, "BuffTable", None, None)
        .unwrap();

    edit_proto(&dir, |text| {
        text.replace(
            "    int32 duration = 4 [(luban_evo.field) = { export: \"c,s\", desc: \"持续时间（秒）\" }];",
            "    string duration = 4 [(luban_evo.field) = { export: \"c,s\", desc: \"持续时间（秒）\" }];",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();

    let after = db.query_rows_sorted(&new, "BuffTable", None, None).unwrap();
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["description"], old_row["description"]);
        assert_eq!(new_row["bonus_value"], old_row["bonus_value"]);
        assert_eq!(new_row["buff_type"], old_row["buff_type"]);
        assert_eq!(new_row["duration"], "");
    }
    assert!(db.raw_integrity_check().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_after_direct_delete_field_drops_column_and_keeps_other_data() {
    let (dir, db_path) = temp_workspace("delete_field");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);

    edit_proto(&dir, |text| {
        let mut removed = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("string description = 3 "))
            .collect::<Vec<_>>()
            .join("\n");
        removed.push('\n');
        removed
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();

    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["kind"], old_row["kind"]);
        assert!(new_row.get("description").is_none());
    }
    let conn = raw_connection(&db_path);
    let mut stmt = conn.prepare("PRAGMA table_info(\"ItemTable\")").unwrap();
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!columns.contains(&"description".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_after_direct_nested_type_addition_is_usable_without_reset() {
    let (dir, db_path) = temp_workspace("add_nested");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);

    edit_proto(&dir, |text| {
        text.replace(
            "    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
            "    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];\n    Extra extra = 6 [(luban_evo.field) = { export: \"c,s\", desc: \"额外属性\" }];\n    message Extra {\n        int32 power = 1 [(luban_evo.field) = { export: \"c,s\", desc: \"战力\" }];\n        enum Kind {\n            Unknown = 0;\n            Fire = 1;\n        }\n        Kind kind = 2 [(luban_evo.field) = { export: \"c,s\", desc: \"属性类型\" }];\n    }",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    // 深层嵌套枚举也必须进入 catalog（用于字段选择器与校验）。
    let nested_enum = new
        .enums
        .iter()
        .find(|e| e.proto_type_name == "Item.Extra.Kind")
        .expect("deep nested enum must be collected");
    assert_eq!(nested_enum.owner_message.as_deref(), Some("Item.Extra"));
    assert!(new.find_object_type("Item.Extra").is_some());

    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();
    assert!(db.raw_integrity_check().unwrap().is_empty());

    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0]["extra"]["power"], 0);
    assert_eq!(after[0]["extra"]["kind"], "Unknown");
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["name"], old_row["name"]);
    }

    let mut row = after[0].clone();
    row["extra"]["power"] = serde_json::json!(88);
    row["extra"]["kind"] = serde_json::json!("Fire");
    db.upsert_row(&new, "ItemTable", &row).unwrap();
    let after_edit = item_rows(&db, &new);
    assert_eq!(after_edit[0]["extra"]["power"], 88);
    assert_eq!(after_edit[0]["extra"]["kind"], "Fire");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_after_nested_object_field_type_change_preserves_sibling_values() {
    let (dir, db_path) = temp_workspace("nested_type_change");
    let old = seeded_db(&dir, &db_path);
    let before = ConfigDb::open(&db_path)
        .unwrap()
        .query_rows_sorted(&old, "TaskTable", None, None)
        .unwrap();
    assert!(
        before
            .iter()
            .all(|row| row["condition"]["min_level"].is_i64())
    );

    edit_proto(&dir, |text| {
        text.replace("    int32 min_level = 1", "    string min_level = 1")
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();

    let after = db.query_rows_sorted(&new, "TaskTable", None, None).unwrap();
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["condition"]["min_level"], "");
        assert_eq!(
            new_row["condition"]["target_count"],
            old_row["condition"]["target_count"]
        );
        assert_eq!(new_row["rewards"], old_row["rewards"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_repairs_legacy_corrupt_index_without_reset() {
    let (dir, db_path) = temp_workspace("legacy_corrupt");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);

    // 精确模拟旧版本 bug：先在没有 weight 列时 CREATE INDEX，再 ALTER TABLE ADD COLUMN；
    // 同时删除快照，模拟升级前创建的旧数据库。
    {
        let conn = raw_connection(&db_path);
        conn.execute_batch(
            "DELETE FROM _luban_meta WHERE key = 'schema_snapshot';\n\
             CREATE INDEX \"idx_ItemTable_weight\" ON \"ItemTable\"(\"weight\");\n\
             ALTER TABLE \"ItemTable\" ADD COLUMN \"weight\" INTEGER NOT NULL DEFAULT 0;",
        )
        .unwrap();
    }
    // 索引此刻是坏索引：与旧版应用启动后的状态一致。
    {
        let db = ConfigDb::open(&db_path).unwrap();
        assert!(!db.raw_integrity_check().unwrap().is_empty());
    }

    edit_proto(&dir, |text| {
        text.replace(
            "    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
            "    int32 weight = 6 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"重量\" }];\n    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    assert!(db.raw_integrity_check().unwrap().is_empty());

    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["weight"], 0);
    }
    let mut row = after[0].clone();
    row["name"] = serde_json::json!("损坏索引已修复");
    row["weight"] = serde_json::json!(7);
    db.upsert_row(&new, "ItemTable", &row).unwrap();
    assert_eq!(item_rows(&db, &new)[0]["weight"], 7);
    db.validate_all(&new).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_without_snapshot_rebuilds_by_column_name_and_keeps_matching_values() {
    let (dir, db_path) = temp_workspace("legacy_add_field");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);
    {
        let conn = raw_connection(&db_path);
        conn.execute_batch("DELETE FROM _luban_meta WHERE key = 'schema_snapshot';")
            .unwrap();
    }
    edit_proto(&dir, |text| {
        text.replace(
            "    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
            "    int32 weight = 6 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"重量\" }];\n    Quality quality = 5 [(luban_evo.field) = { index: true, export: \"c,s\", desc: \"道具品质\" }];",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();
    assert!(db.raw_integrity_check().unwrap().is_empty());

    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["kind"], old_row["kind"]);
        assert_eq!(new_row["weight"], 0);
    }
    let mut row = after[0].clone();
    row["name"] = serde_json::json!("旧库也能直接编辑");
    db.upsert_row(&new, "ItemTable", &row).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_after_direct_add_ref_field_fills_default_from_first_valid_candidate() {
    let (dir, db_path) = temp_workspace("add_ref");
    let old = seeded_db(&dir, &db_path);
    let before = ConfigDb::open(&db_path)
        .unwrap()
        .query_rows_sorted(&old, "BuffTable", None, None)
        .unwrap();

    edit_proto(&dir, |text| {
        text.replace(
            "    BuffType buff_type = 6 [(luban_evo.field) = { export: \"c,s\" }];",
            "    BuffType buff_type = 6 [(luban_evo.field) = { export: \"c,s\" }];\n    int32 item_id = 7 [(luban_evo.field) = { ref: { table: \"ItemTable\", field: \"id\" }, export: \"c,s\", desc: \"关联道具\" }];",
        )
    });
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();
    assert!(db.raw_integrity_check().unwrap().is_empty());

    let after = db.query_rows_sorted(&new, "BuffTable", None, None).unwrap();
    assert_eq!(after.len(), before.len());
    for (index, row) in after.iter().enumerate() {
        assert_eq!(row["name"], before[index]["name"]);
        assert_eq!(row["item_id"], 1001);
    }
    let mut row = after[0].clone();
    row["item_id"] = serde_json::json!(1003);
    db.upsert_row(&new, "BuffTable", &row).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_resets_values_of_removed_enum_variant_to_new_default() {
    let (dir, db_path) = temp_workspace("remove_enum_variant");
    let old = seeded_db(&dir, &db_path);
    let before = item_rows(&ConfigDb::open(&db_path).unwrap(), &old);
    assert!(before.iter().any(|row| row["kind"] == "Currency"));

    edit_proto(&dir, |text| text.replace("        Currency = 1;\n", ""));
    let new = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();

    let after = item_rows(&db, &new);
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        if old_row["kind"] == "Currency" {
            assert_eq!(new_row["kind"], "Unknown");
        } else {
            assert_eq!(new_row["kind"], old_row["kind"]);
        }
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["quality"], old_row["quality"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

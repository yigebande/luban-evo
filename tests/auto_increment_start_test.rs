//! 自增主键起点：空库初始化、已有库迁移、增加起点与不回退既有序列。

use std::path::{Path, PathBuf};

use luban_evo::proto_writer::ProtoWorkspace;
use luban_evo::schema::SchemaCatalog;
use luban_evo::storage::ConfigDb;
use serde_json::json;

fn temp_workspace(tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "luban_evo_auto_increment_start_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(Path::new("protobuf").join(file), dir.join(file)).unwrap();
    }
    let db_path = dir.join("config.db");
    (dir, db_path)
}

fn seeded_file_db(catalog: &SchemaCatalog, db_path: &Path) -> ConfigDb {
    let mut db = ConfigDb::open(db_path).unwrap();
    db.init_schema(catalog, true).unwrap();
    let raw = std::fs::read_to_string("data/seed.json").unwrap();
    let seed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    db.import_seed(catalog, &seed).unwrap();
    db
}

fn set_item_start(workspace: &mut ProtoWorkspace, start: Option<i64>) {
    let mut field = workspace.table_field("ItemTable", "id").unwrap();
    field.auto_increment_start = start;
    workspace
        .update_table_field("ItemTable", "id", field)
        .unwrap();
}

fn new_item_row(name: &str) -> serde_json::Value {
    json!({
        "name": name,
        "description": "",
        "kind": "Currency",
        "quality": "White",
    })
}

#[test]
fn start_is_applied_to_empty_schema_and_roundtrips_through_proto() {
    let (dir, db_path) = temp_workspace("empty");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    set_item_start(&mut workspace, Some(5000));
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let proto = std::fs::read_to_string(dir.join("game_config.proto")).unwrap();
    assert!(proto.contains("auto_increment_start: 5000"));
    let reloaded = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let item = reloaded.find_table("ItemTable").unwrap();
    assert_eq!(item.primary_key_auto_increment_start, 5000);
    assert_eq!(item.fields[0].auto_increment_start, Some(5000));

    let mut db = ConfigDb::open(&db_path).unwrap();
    db.init_schema(&new_catalog, true).unwrap();
    let pk = db
        .upsert_row(&new_catalog, "ItemTable", &new_item_row("第一行"))
        .unwrap();
    assert_eq!(pk, json!(5000));
    let pk = db
        .upsert_row(&new_catalog, "ItemTable", &new_item_row("第二行"))
        .unwrap();
    assert_eq!(pk, json!(5001));
    db.validate_all(&new_catalog).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn start_survives_schema_migration_and_never_rewinds_existing_ids() {
    let (dir, db_path) = temp_workspace("existing");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&catalog, &db_path);

    let mut workspace = ProtoWorkspace::from_catalog(&catalog);
    set_item_start(&mut workspace, Some(5000));
    let raised = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    db.migrate_table_schema(&catalog, &raised, "ItemTable")
        .unwrap();
    db.validate_all(&raised).unwrap();
    assert_eq!(
        db.query_rows_sorted(&raised, "ItemTable", None, None)
            .unwrap()
            .len(),
        5,
        "已有 5 行不应因调整起点而丢失"
    );
    let pk = db
        .upsert_row(&raised, "ItemTable", &new_item_row("从 5000 开始"))
        .unwrap();
    assert_eq!(pk, json!(5000));
    let pk = db
        .upsert_row(&raised, "ItemTable", &new_item_row("继续自增"))
        .unwrap();
    assert_eq!(pk, json!(5001));

    // 把起点调低不能回退已经用过的序号，也不能复用已有的主键。
    let mut lower_workspace = ProtoWorkspace::from_catalog(&raised);
    set_item_start(&mut lower_workspace, Some(10));
    let lowered = lower_workspace
        .validate_and_save(&dir, "tables.proto")
        .unwrap();
    db.migrate_table_schema(&raised, &lowered, "ItemTable")
        .unwrap();
    db.validate_all(&lowered).unwrap();
    let pk = db
        .upsert_row(&lowered, "ItemTable", &new_item_row("不能回退"))
        .unwrap();
    assert_eq!(pk, json!(5002));

    // 调高起点不需要重建数据：sync_schema 也应把下界抬高到配置值。
    let mut higher_workspace = ProtoWorkspace::from_catalog(&lowered);
    set_item_start(&mut higher_workspace, Some(6000));
    let higher = higher_workspace
        .validate_and_save(&dir, "tables.proto")
        .unwrap();
    db.sync_schema(&higher).unwrap();
    db.validate_all(&higher).unwrap();
    let pk = db
        .upsert_row(&higher, "ItemTable", &new_item_row("从 6000 开始"))
        .unwrap();
    assert_eq!(pk, json!(6000));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn schema_migration_keeps_autoincrement_sequence_after_deleting_highest_row() {
    let (dir, db_path) = temp_workspace("deleted_highest");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&catalog, &db_path);

    let mut workspace = ProtoWorkspace::from_catalog(&catalog);
    set_item_start(&mut workspace, Some(5000));
    let raised = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    db.migrate_table_schema(&catalog, &raised, "ItemTable")
        .unwrap();
    let pk = db
        .upsert_row(&raised, "ItemTable", &new_item_row("将被删除的最高行"))
        .unwrap();
    assert_eq!(pk, json!(5000));
    db.delete_row(&raised, "ItemTable", "5000").unwrap();

    // 再次迁移（例如把起点调低）时，旧 sqlite_sequence=5000 必须保留，
    // 不能因为当前最大主键是 2002 就回到 2003。
    let mut lower_workspace = ProtoWorkspace::from_catalog(&raised);
    set_item_start(&mut lower_workspace, Some(10));
    let lowered = lower_workspace
        .validate_and_save(&dir, "tables.proto")
        .unwrap();
    db.migrate_table_schema(&raised, &lowered, "ItemTable")
        .unwrap();
    let pk = db
        .upsert_row(&lowered, "ItemTable", &new_item_row("迁移后不复用"))
        .unwrap();
    assert_eq!(pk, json!(5001));
    db.validate_all(&lowered).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn start_works_with_custom_auto_increment_primary_key_after_seed_import() {
    let (dir, db_path) = temp_workspace("tool_custom_pk");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);
    let mut tool_pk = workspace.table_field("ToolTable", "tool_id").unwrap();
    tool_pk.auto_increment_start = Some(10);
    workspace
        .update_table_field("ToolTable", "tool_id", tool_pk)
        .unwrap();
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.init_schema(&new_catalog, true).unwrap();
    let raw = std::fs::read_to_string("data/seed.json").unwrap();
    let seed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    db.import_seed(&new_catalog, &seed).unwrap();
    // seed 里的 Tool 行省略了 tool_id，因此导入时就按配置起点分配 10、11。
    let seeded_ids: Vec<i64> = db
        .query_rows_sorted(&new_catalog, "ToolTable", None, None)
        .unwrap()
        .iter()
        .map(|row| row["tool_id"].as_i64().unwrap())
        .collect();
    assert_eq!(seeded_ids, vec![10, 11]);
    let pk = db
        .upsert_row(
            &new_catalog,
            "ToolTable",
            &json!({
                "item_id": 2001,
                "durability": 1,
                "buff_id": 3001,
            }),
        )
        .unwrap();
    assert_eq!(pk, json!(12));
    let ids: Vec<i64> = db
        .query_rows_sorted(&new_catalog, "ToolTable", None, None)
        .unwrap()
        .iter()
        .map(|row| row["tool_id"].as_i64().unwrap())
        .collect();
    assert!(ids.contains(&10) && ids.contains(&11) && ids.contains(&12));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn start_only_allowed_for_enabled_integer_auto_increment_primary_key() {
    let (dir, _) = temp_workspace("validation");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);

    let mut non_pk = workspace.table_field("ItemTable", "name").unwrap();
    non_pk.auto_increment_start = Some(5);
    let err = workspace
        .update_table_field("ItemTable", "name", non_pk)
        .unwrap_err();
    assert!(err.to_string().contains("自增起点"), "got {err:#}");

    let mut zero_start = workspace.table_field("ItemTable", "id").unwrap();
    zero_start.auto_increment_start = Some(0);
    let err = workspace
        .update_table_field("ItemTable", "id", zero_start)
        .unwrap_err();
    assert!(
        err.to_string().contains("自增起点必须大于 0"),
        "got {err:#}"
    );

    let mut missing_start = workspace.table_field("ItemTable", "id").unwrap();
    missing_start.auto_increment_start = None;
    assert!(
        workspace
            .update_table_field("ItemTable", "id", missing_start)
            .is_ok()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

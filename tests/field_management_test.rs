//! 表头字段修改 / 删除的 proto 与 SQLite 快照重建迁移测试。

use std::path::{Path, PathBuf};

use luban_evo::proto_writer::{EditableFieldType, ProtoWorkspace};
use luban_evo::schema::{ScalarType, SchemaCatalog};
use luban_evo::storage::ConfigDb;

fn temp_workspace(tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "luban_evo_field_management_{tag}_{}",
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

#[test]
fn renaming_non_key_field_preserves_values_and_migrates_in_place() {
    let (dir, db_path) = temp_workspace("rename_field");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);
    let before = db
        .query_rows_sorted(&old_catalog, "ItemTable", None, None)
        .unwrap();

    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    let mut field = workspace.table_field("ItemTable", "description").unwrap();
    field.name = "detail".to_string();
    field.desc = "重命名后的说明".to_string();
    workspace
        .update_table_field("ItemTable", "description", field)
        .unwrap();
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();

    db.migrate_table_schema(&old_catalog, &new_catalog, "ItemTable")
        .unwrap();
    db.validate_all(&new_catalog).unwrap();
    let after = db
        .query_rows_sorted(&new_catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["kind"], old_row["kind"]);
        assert_eq!(new_row["quality"], old_row["quality"]);
        assert_eq!(new_row["detail"], old_row["description"]);
        assert!(new_row.get("description").is_none());
    }
    let desc = new_catalog
        .find_table("ItemTable")
        .unwrap()
        .find_field("detail")
        .unwrap();
    assert_eq!(desc.number, 3);
    assert_eq!(desc.desc, "重命名后的说明");

    let reopened_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let reopened = ConfigDb::open(&db_path).unwrap();
    reopened.validate_all(&reopened_catalog).unwrap();
    assert!(
        reopened
            .query_rows_sorted(&reopened_catalog, "ItemTable", None, None)
            .unwrap()[0]["detail"]
            .is_string()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renaming_primary_key_updates_refs_and_preserves_all_related_data() {
    let (dir, db_path) = temp_workspace("rename_pk");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);
    let old_items = db
        .query_rows_sorted(&old_catalog, "ItemTable", None, None)
        .unwrap();
    let old_tasks = db
        .query_rows_sorted(&old_catalog, "TaskTable", None, None)
        .unwrap();

    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    let mut primary_key = workspace.table_field("ItemTable", "id").unwrap();
    primary_key.name = "item_id".to_string();
    workspace
        .update_table_field("ItemTable", "id", primary_key)
        .unwrap();
    let reward = workspace
        .messages
        .iter()
        .find(|message| message.name == "Reward")
        .unwrap()
        .fields
        .iter()
        .find(|field| field.name == "item_id")
        .unwrap();
    assert!(matches!(
        &reward.field_type,
        EditableFieldType::Ref { target_field, .. } if target_field == "item_id"
    ));
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    assert_eq!(
        new_catalog
            .find_table("ItemTable")
            .unwrap()
            .primary_key_field,
        "item_id"
    );

    db.migrate_table_schema(&old_catalog, &new_catalog, "ItemTable")
        .unwrap();
    db.validate_all(&new_catalog).unwrap();
    let new_items = db
        .query_rows_sorted(&new_catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(new_items.len(), old_items.len());
    for (old_row, new_row) in old_items.iter().zip(new_items.iter()) {
        assert_eq!(new_row["item_id"], old_row["id"]);
        assert!(new_row.get("id").is_none());
        assert_eq!(new_row["name"], old_row["name"]);
    }
    // repeated 子表、引用表和外键过滤条件仍要通过全库校验。
    let new_tasks = db
        .query_rows_sorted(&new_catalog, "TaskTable", None, None)
        .unwrap();
    assert_eq!(new_tasks.len(), old_tasks.len());
    assert_eq!(new_tasks[0]["rewards"], old_tasks[0]["rewards"]);
    let backlinks = db
        .find_backlinks(&new_catalog, "ItemTable", "2001")
        .unwrap();
    assert!(backlinks.iter().any(|hit| hit.source_table == "ToolTable"));
    assert!(backlinks.iter().any(|hit| hit.source_table == "TaskTable"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn changing_a_field_type_resets_only_that_field_to_its_new_default() {
    let (dir, db_path) = temp_workspace("change_type");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);
    let before = db
        .query_rows_sorted(&old_catalog, "BuffTable", None, None)
        .unwrap();
    assert!(!before.is_empty());
    assert!(before.iter().all(|row| row["duration"].is_i64()));

    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    let mut field = workspace.table_field("BuffTable", "duration").unwrap();
    field.field_type = EditableFieldType::Scalar(ScalarType::String);
    workspace
        .update_table_field("BuffTable", "duration", field)
        .unwrap();
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    db.migrate_table_schema(&old_catalog, &new_catalog, "BuffTable")
        .unwrap();
    db.validate_all(&new_catalog).unwrap();
    let after = db
        .query_rows_sorted(&new_catalog, "BuffTable", None, None)
        .unwrap();
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        // 主键列（第 1 列）与所有其他未改列的既有数据必须保留。
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["description"], old_row["description"]);
        assert_eq!(new_row["bonus_value"], old_row["bonus_value"]);
        assert_eq!(new_row["buff_type"], old_row["buff_type"]);
        // 只有被改类型的列重置为 string 的默认值。
        assert_eq!(new_row["duration"], "");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deleting_fields_removes_their_columns_but_keeps_other_values_and_children() {
    let (dir, db_path) = temp_workspace("delete_field");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&catalog, &db_path);
    let before_tasks = db
        .query_rows_sorted(&catalog, "TaskTable", None, None)
        .unwrap();
    let before_activities = db
        .query_rows_sorted(&catalog, "ActivityTable", None, None)
        .unwrap();

    let mut workspace = ProtoWorkspace::from_catalog(&catalog);
    workspace
        .delete_table_field("TaskTable", "rewards")
        .unwrap();
    let after_rewards_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    db.migrate_table_schema(&catalog, &after_rewards_catalog, "TaskTable")
        .unwrap();
    db.validate_all(&after_rewards_catalog).unwrap();
    let tasks = db
        .query_rows_sorted(&after_rewards_catalog, "TaskTable", None, None)
        .unwrap();
    assert_eq!(tasks.len(), before_tasks.len());
    for (old_row, new_row) in before_tasks.iter().zip(tasks.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["condition"], old_row["condition"]);
        assert!(new_row.get("rewards").is_none());
    }
    // 其他表（包括通过列表引用 TaskTable 的表）不受影响。
    let activities = db
        .query_rows_sorted(&after_rewards_catalog, "ActivityTable", None, None)
        .unwrap();
    assert_eq!(activities, before_activities);

    // 再删一个普通标量列，确认可连续迁移。
    let mut workspace = ProtoWorkspace::from_catalog(&after_rewards_catalog);
    workspace
        .delete_table_field("TaskTable", "description")
        .unwrap();
    let final_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    db.migrate_table_schema(&after_rewards_catalog, &final_catalog, "TaskTable")
        .unwrap();
    db.validate_all(&final_catalog).unwrap();
    let tasks = db
        .query_rows_sorted(&final_catalog, "TaskTable", None, None)
        .unwrap();
    for (old_row, new_row) in before_tasks.iter().zip(tasks.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["condition"], old_row["condition"]);
        assert!(new_row.get("description").is_none());
        assert!(new_row.get("rewards").is_none());
    }
    assert!(workspace.delete_table_field("TaskTable", "id").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn field_update_and_delete_protect_key_identity_and_names() {
    let (dir, _) = temp_workspace("field_guard");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);

    let mut pk = workspace.table_field("ItemTable", "id").unwrap();
    let original_pk = pk.clone();
    pk.name = "name".to_string();
    let err = workspace
        .update_table_field("ItemTable", "id", pk)
        .unwrap_err();
    assert!(err.to_string().contains("已存在同名字段"), "got {err:#}");

    let mut pk_type = original_pk.clone();
    pk_type.field_type = EditableFieldType::Scalar(ScalarType::String);
    let err = workspace
        .update_table_field("ItemTable", "id", pk_type)
        .unwrap_err();
    assert!(
        err.to_string().contains("主键字段类型不可修改"),
        "got {err:#}"
    );

    let mut pk_flag = original_pk.clone();
    pk_flag.auto_increment = false;
    let err = workspace
        .update_table_field("ItemTable", "id", pk_flag)
        .unwrap_err();
    assert!(err.to_string().contains("不能变更主键"), "got {err:#}");
    assert!(workspace.delete_table_field("ItemTable", "id").is_err());
    assert!(
        workspace
            .delete_table_field("ItemTable", "missing")
            .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_migration_rolls_back_and_keeps_foreign_keys_enabled() {
    let (dir, db_path) = temp_workspace("migration_rollback");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);

    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    let mut link = workspace.table_field("ToolTable", "item_id").unwrap();
    match &mut link.field_type {
        EditableFieldType::Ref { filter, .. } => *filter = "kind = Material".to_string(),
        other => panic!("ToolTable.item_id 应为 Ref，实际 {other:?}"),
    }
    workspace
        .update_table_field("ToolTable", "item_id", link)
        .unwrap();
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let err = db
        .migrate_table_schema(&old_catalog, &new_catalog, "ToolTable")
        .unwrap_err();
    assert!(format!("{err:#}").contains("过滤条件"), "got {err:#}");

    // 事务回滚后旧 Schema 与数据仍完整，PRAGMA foreign_keys 也必须恢复。
    db.validate_all(&old_catalog).unwrap();
    let rows = db
        .query_rows_sorted(&old_catalog, "ToolTable", None, None)
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(db.foreign_keys_enabled().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn staged_field_reorder_rename_delete_and_add_are_committed_as_one_draft() {
    let (dir, db_path) = temp_workspace("staged_schema_draft");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);
    let before = db
        .query_rows_sorted(&old_catalog, "ItemTable", None, None)
        .unwrap();

    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    let mut fields = vec![
        workspace.table_field("ItemTable", "id").unwrap(),
        workspace.table_field("ItemTable", "description").unwrap(),
        workspace.table_field("ItemTable", "name").unwrap(),
        workspace.table_field("ItemTable", "kind").unwrap(),
    ];
    fields[1].name = "detail".to_string();
    let mut stackable = fields[0].clone();
    stackable.name = "stackable".to_string();
    stackable.number = 6;
    stackable.primary_key = false;
    stackable.auto_increment = false;
    stackable.auto_increment_start = None;
    stackable.index = false;
    stackable.field_type = EditableFieldType::Scalar(ScalarType::Bool);
    stackable.desc = "可堆叠".to_string();
    fields.push(stackable);
    workspace
        .replace_table_fields("ItemTable", fields.clone())
        .unwrap();
    assert_eq!(
        workspace
            .messages
            .iter()
            .find(|message| message.name == "Item")
            .unwrap()
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        vec!["id", "detail", "name", "kind", "stackable"]
    );
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let expected_names = ["id", "detail", "name", "kind", "stackable"];
    assert_eq!(
        new_catalog
            .find_table("ItemTable")
            .unwrap()
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        expected_names
    );
    // 重排不改字段 tag；新字段追加在末尾使用新 tag。
    let numbers: Vec<u32> = new_catalog
        .find_table("ItemTable")
        .unwrap()
        .fields
        .iter()
        .map(|field| field.number)
        .collect();
    assert_eq!(numbers, vec![1, 3, 2, 4, 6]);

    db.migrate_table_schema(&old_catalog, &new_catalog, "ItemTable")
        .unwrap();
    db.validate_all(&new_catalog).unwrap();
    let after = db
        .query_rows_sorted(&new_catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(after.len(), before.len());
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["id"], old_row["id"]);
        assert_eq!(new_row["name"], old_row["name"]);
        assert_eq!(new_row["detail"], old_row["description"]);
        assert_eq!(new_row["kind"], old_row["kind"]);
        assert!(new_row.get("description").is_none());
        assert!(new_row.get("quality").is_none());
        assert_eq!(new_row["stackable"], false);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replacing_fields_rejects_primary_key_loss_type_change_and_duplicates() {
    let (dir, _) = temp_workspace("staged_schema_guard");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);
    let fields: Vec<_> = workspace
        .messages
        .iter()
        .find(|message| message.name == "Item")
        .unwrap()
        .fields
        .clone();

    let without_pk = fields
        .iter()
        .filter(|field| !field.primary_key)
        .cloned()
        .collect();
    let err = workspace
        .replace_table_fields("ItemTable", without_pk)
        .unwrap_err();
    assert!(err.to_string().contains("主键"), "got {err:#}");

    let mut changed_pk = fields.clone();
    changed_pk[0].field_type = EditableFieldType::Scalar(ScalarType::String);
    let err = workspace
        .replace_table_fields("ItemTable", changed_pk)
        .unwrap_err();
    assert!(err.to_string().contains("不能替换主键字段"), "got {err:#}");

    let mut duplicate = fields.clone();
    duplicate[1].name = duplicate[0].name.clone();
    let err = workspace
        .replace_table_fields("ItemTable", duplicate)
        .unwrap_err();
    assert!(err.to_string().contains("重复字段名"), "got {err:#}");
    assert_eq!(
        workspace
            .messages
            .iter()
            .find(|message| message.name == "Item")
            .unwrap()
            .fields
            .len(),
        fields.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

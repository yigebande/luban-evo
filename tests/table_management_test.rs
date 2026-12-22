//! 配置表管理：重命名/删除的文件与 SQLite 原子迁移、引用保护，以及侧边栏拖放顺序持久化。

use std::path::{Path, PathBuf};

use luban_evo::proto_writer::ProtoWorkspace;
use luban_evo::schema::{FieldKind, SchemaCatalog};
use luban_evo::storage::ConfigDb;

fn temp_workspace(tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "luban_evo_table_management_{tag}_{}",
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

fn display_names(catalog: &SchemaCatalog) -> Vec<String> {
    catalog
        .tables_in_display_order()
        .into_iter()
        .map(|table| table.name.clone())
        .collect()
}

#[test]
fn rename_table_updates_refs_protos_sqlite_children_and_backlinks() {
    let (dir, db_path) = temp_workspace("rename");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);
    let before_rows = db
        .query_rows_sorted(&old_catalog, "TaskTable", None, None)
        .unwrap();
    assert!(!before_rows.is_empty());
    let first_pk = before_rows[0]["id"].as_i64().unwrap().to_string();

    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);
    workspace.rename_table("TaskTable", "QuestTable").unwrap();

    // 外键与列表引用都改指向新表名；值对象 Reward 对 ItemTable 的引用不受影响。
    let activity = workspace
        .messages
        .iter()
        .find(|message| message.name == "Activity")
        .unwrap();
    let tasks = activity
        .fields
        .iter()
        .find(|field| field.name == "task_ids")
        .unwrap();
    assert!(matches!(
        tasks.field_type,
        luban_evo::proto_writer::EditableFieldType::ListRef { ref target_table, .. }
            if target_table == "QuestTable"
    ));
    let reward = workspace
        .messages
        .iter()
        .find(|message| message.name == "Reward")
        .unwrap();
    assert!(matches!(
        &reward
            .fields
            .iter()
            .find(|field| field.name == "item_id")
            .unwrap()
            .field_type,
        luban_evo::proto_writer::EditableFieldType::Ref { target_table, .. }
            if target_table == "ItemTable"
    ));
    assert!(workspace.tables.iter().any(|table| {
        table.name == "QuestTable"
            && table.row_message_name == "Task"
            && table.list_field_name == "tasks"
    }));
    assert!(
        workspace
            .render_tables_proto()
            .contains("message QuestTable {")
    );
    assert!(
        workspace
            .render_game_config_proto()
            .contains("table: \"QuestTable\"")
    );

    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    assert!(new_catalog.find_table("TaskTable").is_none());
    let quest = new_catalog.find_table("QuestTable").unwrap();
    assert_eq!(quest.row_message_name, "Task");

    // SQLite 主表、repeated 子表、其他表的外键定义与索引一起迁移。
    db.rename_table(&new_catalog, "TaskTable", "QuestTable")
        .unwrap();
    db.validate_all(&new_catalog).unwrap();
    let after_rows = db
        .query_rows_sorted(&new_catalog, "QuestTable", None, None)
        .unwrap();
    assert_eq!(after_rows.len(), before_rows.len());
    assert!(
        after_rows[0]["rewards"]
            .as_array()
            .is_some_and(|rewards| !rewards.is_empty()),
        "repeated 子表数据必须随主表迁移"
    );
    let backlinks = db
        .find_backlinks(&new_catalog, "QuestTable", &first_pk)
        .unwrap();
    assert!(
        backlinks
            .iter()
            .any(|hit| hit.source_table == "ActivityTable"),
        "重命名后 ActivityTable 的引用应继续可反查"
    );
    assert_eq!(db.table_row_count("TaskTable").unwrap(), 0);
    // 幂等防护：旧表已不存在。
    assert!(
        db.rename_table(&new_catalog, "TaskTable", "QuestTable2")
            .is_err()
    );

    // 重新打开文件：确认落盘后的 schema 与 SQLite 一致。
    let reopened_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    assert!(reopened_catalog.find_table("QuestTable").is_some());
    let reopened = ConfigDb::open(&db_path).unwrap();
    reopened.validate_all(&reopened_catalog).unwrap();
    assert_eq!(
        reopened
            .query_rows_sorted(&reopened_catalog, "QuestTable", None, None)
            .unwrap()
            .len(),
        before_rows.len()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rename_rejects_collisions_and_invalid_names_without_mutating_workspace() {
    let (dir, _) = temp_workspace("rename_invalid");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let workspace = ProtoWorkspace::from_catalog(&catalog);

    for (new_name, expected) in [
        ("BuffTable", "已存在"),
        ("Task", "已存在"),
        ("123Table", "英文字母开头"),
        ("Bad-Name", "只能包含"),
    ] {
        let mut candidate = workspace.clone();
        let err = candidate.rename_table("TaskTable", new_name).unwrap_err();
        assert!(
            err.to_string().contains(expected),
            "rename to {new_name} should mention {expected}, got {err:#}"
        );
        let unchanged = candidate
            .tables
            .iter()
            .find(|table| table.name == "TaskTable")
            .unwrap();
        assert_eq!(unchanged.row_message_name, "Task");
    }
    assert!(
        workspace
            .clone()
            .rename_table("MissingTable", "NewTable")
            .is_err()
    );
    let mut same = workspace.clone();
    same.rename_table("TaskTable", "TaskTable").unwrap();
    assert!(same.tables.iter().any(|table| table.name == "TaskTable"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delete_rejects_referenced_tables_and_removes_independent_table_atomically() {
    let (dir, db_path) = temp_workspace("delete");
    let old_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_file_db(&old_catalog, &db_path);
    let mut workspace = ProtoWorkspace::from_catalog(&old_catalog);

    let err = workspace.delete_table("TaskTable").unwrap_err();
    assert!(err.to_string().contains("仍被引用"), "got {err:#}");
    assert!(
        workspace
            .tables
            .iter()
            .any(|table| table.name == "TaskTable")
    );

    // 被值对象 Reward 引用的 ItemTable 也不能删除。
    let err = workspace.delete_table("ItemTable").unwrap_err();
    assert!(err.to_string().contains("仍被引用"), "got {err:#}");

    // ActivityTable 是叶节点，没有其他表引用它。
    workspace.delete_table("ActivityTable").unwrap();
    assert!(
        !workspace
            .messages
            .iter()
            .any(|message| message.name == "Activity")
    );
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    assert!(new_catalog.find_table("ActivityTable").is_none());
    db.drop_table(&old_catalog, &new_catalog, "ActivityTable")
        .unwrap();
    db.validate_all(&new_catalog).unwrap();
    assert_eq!(db.table_row_count("ActivityTable").unwrap(), 0);

    let reopened_catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let reopened = ConfigDb::open(&db_path).unwrap();
    reopened.validate_all(&reopened_catalog).unwrap();
    assert!(reopened_catalog.find_table("ActivityTable").is_none());
    // 其余表数据完整保留。
    assert_eq!(
        reopened
            .query_rows_sorted(&reopened_catalog, "TaskTable", None, None)
            .unwrap()
            .len(),
        2
    );

    assert!(workspace.delete_table("ActivityTable").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drag_order_and_folder_are_persisted_as_table_meta_and_survive_reload() {
    let (dir, _) = temp_workspace("order");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    assert_eq!(
        display_names(&catalog),
        vec![
            "ItemTable",
            "ToolTable",
            "BuffTable",
            "TaskTable",
            "ActivityTable"
        ],
        "未设置 order 时按 tables.proto 声明顺序展示，而不是 SQLite 拓扑排序"
    );
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);

    assert!(
        workspace
            .move_table("ActivityTable", "战斗/效果", Some("BuffTable"))
            .unwrap()
    );
    assert_eq!(
        workspace.table_names_in_display_order(),
        vec![
            "ItemTable",
            "ToolTable",
            "ActivityTable",
            "BuffTable",
            "TaskTable"
        ]
    );
    assert!(
        !workspace
            .move_table("ActivityTable", "战斗/效果", Some("BuffTable"))
            .unwrap(),
        "重复放到同一位置应是 no-op"
    );
    assert!(
        !workspace
            .move_table("ActivityTable", "战斗/效果", Some("ActivityTable"))
            .unwrap(),
        "不能把表插到自己之前"
    );

    let reloaded = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    assert_eq!(
        display_names(&reloaded),
        vec![
            "ItemTable",
            "ToolTable",
            "ActivityTable",
            "BuffTable",
            "TaskTable"
        ]
    );
    let activity = reloaded.find_table("ActivityTable").unwrap();
    assert_eq!(activity.folder, "战斗/效果");
    assert_eq!(activity.display_order, Some(2));
    assert_eq!(activity.declaration_order, 4);
    let proto = std::fs::read_to_string(dir.join("tables.proto")).unwrap();
    assert!(proto.contains("message ActivityTable {"));
    assert!(proto.contains("order: 2"));
    assert!(proto.contains("folder: \"战斗/效果\""));

    // 移到根目录末尾（folder 为空）并再次保存。
    let mut workspace = ProtoWorkspace::from_catalog(&reloaded);
    assert!(workspace.move_table("ActivityTable", "", None).unwrap());
    assert_eq!(
        workspace.table_names_in_display_order(),
        vec![
            "ItemTable",
            "ToolTable",
            "BuffTable",
            "TaskTable",
            "ActivityTable"
        ]
    );
    let reloaded = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let activity = reloaded.find_table("ActivityTable").unwrap();
    assert_eq!(activity.folder, "");
    assert_eq!(activity.display_order, Some(4));

    // 元数据编辑不会意外重置显示顺序。
    let mut workspace = ProtoWorkspace::from_catalog(&reloaded);
    workspace
        .update_table_meta("ActivityTable", "运营/玩法".into(), "活动配置".into())
        .unwrap();
    assert_eq!(
        workspace
            .tables
            .iter()
            .find(|table| table.name == "ActivityTable")
            .unwrap()
            .order,
        Some(4)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn schema_loads_display_order_without_changing_field_resolution() {
    let (dir, _) = temp_workspace("order_schema");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let task = catalog.find_table("TaskTable").unwrap();
    let condition = task.find_field("condition").unwrap();
    assert!(matches!(condition.kind, FieldKind::Object(_)));
    assert_eq!(task.declaration_order, 3);
    // order 是可选的展示元信息；当前工作区的 tables.proto 可以设置显式 order，
    // 解析时不得影响字段类型与声明序号。
    if let Some(order) = task.display_order {
        assert!(order >= 0);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

//! 表内嵌套定义：ProtoWorkspace 往返（嵌套枚举 / 嵌套对象 / 深层嵌套）与 SQLite 同步。

use std::path::{Path, PathBuf};

use luban_evo::proto_writer::{EditableField, EditableFieldType, ProtoWorkspace};
use luban_evo::schema::{ExportTarget, FieldKind, ListItemKind, ScalarType, SchemaCatalog};
use luban_evo::storage::ConfigDb;

fn temp_workspace(tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("luban_evo_nested_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(Path::new("protobuf").join(file), dir.join(file)).unwrap();
    }
    let db = dir.join("config.db");
    (dir, db)
}

fn seeded_db(_dir: &Path, db_path: &Path, catalog: &SchemaCatalog) -> ConfigDb {
    let mut db = ConfigDb::open(db_path).unwrap();
    db.init_schema(catalog, true).unwrap();
    let seed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string("data/seed.json").unwrap()).unwrap();
    db.import_seed(catalog, &seed).unwrap();
    db
}

fn scalar_field(name: &str, number: u32, scalar: ScalarType) -> EditableField {
    EditableField {
        name: name.to_string(),
        number,
        primary_key: false,
        auto_increment: false,
        auto_increment_start: None,
        index: false,
        export: ExportTarget::Both,
        desc: String::new(),
        field_type: EditableFieldType::Scalar(scalar),
    }
}

#[test]
fn editable_workspace_preserves_existing_nested_enum_and_qualified_type_paths() {
    let dir = Path::new("protobuf");
    let catalog = SchemaCatalog::load(dir, "tables.proto").unwrap();
    let workspace = ProtoWorkspace::from_catalog(&catalog);

    let item = workspace.find_message("Item").expect("row message Item");
    assert!(
        item.nested_enums.iter().any(|e| e.name == "ItemEnum"),
        "Item.ItemEnum is a nested enum in the sample proto and must stay nested"
    );
    let kind_field = item.fields.iter().find(|f| f.name == "kind").unwrap();
    assert_eq!(
        kind_field.field_type,
        EditableFieldType::Enum("Item.ItemEnum".to_string())
    );
    let task = workspace.find_message("Task").unwrap();
    let condition = task.fields.iter().find(|f| f.name == "condition").unwrap();
    assert_eq!(
        condition.field_type,
        EditableFieldType::Object("TaskCondition".to_string())
    );

    // 重新渲染应保持嵌套枚举留在大括号内，而不是被提为顶层。
    let text = workspace.render_game_config_proto();
    let item_pos = text.find("message Item {").unwrap();
    let enum_pos = text.find("    enum ItemEnum {").unwrap();
    assert!(enum_pos > item_pos);
    let next_top = text[item_pos + 1..]
        .find("\nmessage ")
        .map(|p| p + item_pos + 1)
        .unwrap();
    assert!(enum_pos < next_top, "ItemEnum must stay nested inside Item");
}

#[test]
fn add_nested_enum_object_and_deep_types_roundtrip_and_sync_to_sqlite() {
    let (dir, db_path) = temp_workspace("roundtrip");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_db(&dir, &db_path, &old);
    let before = db.query_rows_sorted(&old, "ItemTable", None, None).unwrap();
    let mut ws = ProtoWorkspace::from_catalog(&old);

    // 1) 表内嵌套枚举 + 使用它的表头字段
    ws.add_nested_enum(
        "Item",
        "Rarity2",
        vec![("RarityUnknown".into(), 0), ("Rare".into(), 1)],
    )
    .unwrap();
    let mut rarity = scalar_field("rarity2", 90, ScalarType::Int32);
    rarity.field_type = EditableFieldType::Enum("Item.Rarity2".to_string());
    ws.add_field_to_table("ItemTable", rarity).unwrap();

    // 2) 表内嵌套对象（自带一个字段），并给对象继续加字段
    ws.add_nested_object(
        "Item",
        "Detail",
        vec![scalar_field("power", 1, ScalarType::Int32)],
    )
    .unwrap();
    ws.add_field_to_object("Item.Detail", scalar_field("note", 2, ScalarType::String))
        .unwrap();
    let mut detail = scalar_field("detail", 91, ScalarType::Int32);
    detail.field_type = EditableFieldType::Object("Item.Detail".to_string());
    ws.add_field_to_table("ItemTable", detail).unwrap();

    // 3) 对象内部继续嵌套对象（Item.Detail.Bonus），并由 Detail 字段引用
    ws.add_nested_object(
        "Item.Detail",
        "Bonus",
        vec![scalar_field("value", 1, ScalarType::Int32)],
    )
    .unwrap();
    let mut bonus = scalar_field("bonus", 3, ScalarType::Int32);
    bonus.field_type = EditableFieldType::Object("Item.Detail.Bonus".to_string());
    ws.add_field_to_object("Item.Detail", bonus).unwrap();

    let new = ws.validate_and_save(&dir, "tables.proto").unwrap();
    let text = std::fs::read_to_string(dir.join("game_config.proto")).unwrap();
    assert!(text.contains("    enum Rarity2 {"));
    assert!(text.contains("    message Detail {"));
    assert!(text.contains("        message Bonus {"));
    assert!(!text.contains("repeated Bonus"));

    let item = new.find_table("ItemTable").unwrap();
    assert!(matches!(
        &item.find_field("rarity2").unwrap().kind,
        FieldKind::Enum(en) if en.proto_type_name == "Item.Rarity2"
    ));
    match &item.find_field("detail").unwrap().kind {
        FieldKind::Object(obj) => {
            assert!(obj.full_name.ends_with("Item.Detail"));
            assert_eq!(obj.fields.len(), 3);
            assert!(matches!(
                &obj.fields.iter().find(|f| f.name == "bonus").unwrap().kind,
                FieldKind::Object(inner) if inner.full_name.ends_with("Item.Detail.Bonus")
            ));
        }
        other => panic!("detail must be an object, got {other:?}"),
    }
    let deep = new
        .enums
        .iter()
        .find(|e| e.proto_type_name == "Item.Detail.Kind")
        .or_else(|| {
            new.enums
                .iter()
                .find(|e| e.proto_type_name == "Item.Rarity2")
        });
    assert!(deep.is_some(), "nested enum must be collected into catalog");
    assert!(new.find_object_type("Item.Detail.Bonus").is_some());

    // 应用启动路径：sync_schema（而非手工重建）也能无损迁移出新增的列。
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();
    assert!(db.raw_integrity_check().unwrap().is_empty());
    let after = db.query_rows_sorted(&new, "ItemTable", None, None).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0]["rarity2"], "RarityUnknown");
    assert_eq!(after[0]["detail"]["power"], 0);
    assert_eq!(after[0]["detail"]["note"], "");
    assert_eq!(after[0]["detail"]["bonus"]["value"], 0);
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["name"], old_row["name"]);
    }
    let mut row = after[0].clone();
    row["rarity2"] = serde_json::json!("Rare");
    row["detail"]["power"] = serde_json::json!(42);
    row["detail"]["bonus"]["value"] = serde_json::json!(7);
    db.upsert_row(&new, "ItemTable", &row).unwrap();
    let edited = db.query_rows_sorted(&new, "ItemTable", None, None).unwrap();
    assert_eq!(edited[0]["detail"]["power"], 42);
    assert_eq!(edited[0]["detail"]["bonus"]["value"], 7);

    // 再打开一次：嵌套树在 editable workspace 中完整保留
    let ws2 = ProtoWorkspace::from_catalog(&new);
    let item_msg = ws2.find_message("Item").unwrap();
    assert!(item_msg.nested_enums.iter().any(|e| e.name == "Rarity2"));
    let detail_msg = ws2.find_message("Item.Detail").unwrap();
    assert_eq!(detail_msg.fields.len(), 3);
    assert!(
        detail_msg
            .nested_messages
            .iter()
            .any(|m| m.name == "Item.Detail.Bonus")
    );
    assert!(ws2.find_message("Item.Detail.Bonus").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editing_nested_object_field_type_resets_only_that_subfield_in_sqlite() {
    let (dir, db_path) = temp_workspace("edit_nested_field");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = seeded_db(&dir, &db_path, &old);
    let before = db.query_rows_sorted(&old, "TaskTable", None, None).unwrap();
    assert!(before.iter().all(|r| r["condition"]["min_level"].is_i64()));

    let mut ws = ProtoWorkspace::from_catalog(&old);
    // TaskCondition 是顶层值对象，这里测试的是它内部字段的编辑 API 与嵌套迁移。
    let mut min_level = ws
        .find_message("TaskCondition")
        .unwrap()
        .fields
        .iter()
        .find(|f| f.name == "min_level")
        .cloned()
        .unwrap();
    min_level.field_type = EditableFieldType::Scalar(ScalarType::String);
    ws.update_object_field("TaskCondition", "min_level", min_level)
        .unwrap();
    let new = ws.validate_and_save(&dir, "tables.proto").unwrap();
    db.sync_schema(&new).unwrap();
    db.validate_all(&new).unwrap();

    let after = db.query_rows_sorted(&new, "TaskTable", None, None).unwrap();
    for (old_row, new_row) in before.iter().zip(after.iter()) {
        assert_eq!(new_row["condition"]["min_level"], "");
        assert_eq!(
            new_row["condition"]["target_count"],
            old_row["condition"]["target_count"]
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn object_field_add_rename_delete_roundtrip_without_touching_other_fields() {
    let (dir, _) = temp_workspace("object_field_crud");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut ws = ProtoWorkspace::from_catalog(&old);

    ws.add_field_to_object("Reward", scalar_field("note", 9, ScalarType::String))
        .unwrap();
    let mut renamed = ws
        .find_message("Reward")
        .unwrap()
        .fields
        .iter()
        .find(|f| f.name == "note")
        .cloned()
        .unwrap();
    renamed.name = "memo".to_string();
    ws.update_object_field("Reward", "note", renamed).unwrap();
    assert!(
        ws.find_message("Reward")
            .unwrap()
            .fields
            .iter()
            .any(|f| f.name == "memo")
    );
    assert!(
        !ws.add_field_to_object("Reward", scalar_field("memo", 10, ScalarType::Int32))
            .is_ok()
    );
    ws.delete_object_field("Reward", "memo").unwrap();
    assert!(
        !ws.find_message("Reward")
            .unwrap()
            .fields
            .iter()
            .any(|f| f.name == "memo")
    );
    let new = ws.validate_and_save(&dir, "tables.proto").unwrap();
    let reward = new.find_object_type("Reward").unwrap();
    assert_eq!(reward.fields.len(), 2);
    // 通过表字段引用其它嵌套对象的旧断言仍成立。
    assert!(new.find_table("TaskTable").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repeated_nested_object_fields_still_flatten_with_qualified_names() {
    let old = SchemaCatalog::load(Path::new("protobuf"), "tables.proto").unwrap();
    let ws = ProtoWorkspace::from_catalog(&old);
    let task = ws.find_message("Task").unwrap();
    let rewards = task.fields.iter().find(|f| f.name == "rewards").unwrap();
    match &rewards.field_type {
        EditableFieldType::ListObject(name) => assert_eq!(name, "Reward"),
        other => panic!("rewards should be list<Reward>, got {other:?}"),
    }
    let task_schema = old.find_table("TaskTable").unwrap();
    match &task_schema.find_field("rewards").unwrap().kind {
        FieldKind::List(item) => assert!(matches!(item.as_ref(), ListItemKind::Object(_))),
        other => panic!("unexpected kind {other:?}"),
    }
}

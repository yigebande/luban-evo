//! 稀疏网格的数据语义：内部顺序空洞、导出跳过空洞、范围占位和稀疏自增分配。

use std::path::{Path, PathBuf};

use luban_evo::exporter::{export_all_bytes, inspect_bytes};
use luban_evo::schema::SchemaCatalog;
use luban_evo::storage::{ConfigDb, ROW_ORDER_COLUMN};

fn workspace(tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "luban_evo_sparse_grid_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(Path::new("protobuf").join(file), dir.join(file)).unwrap();
    }
    (dir.join("config.db"), dir)
}

fn seeded_db(tag: &str) -> (ConfigDb, SchemaCatalog, PathBuf) {
    let (db_path, dir) = workspace(tag);
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut db = ConfigDb::open(&db_path).unwrap();
    db.init_schema(&catalog, true).unwrap();
    let seed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string("data/seed.json").unwrap()).unwrap();
    db.import_seed(&catalog, &seed).unwrap();
    (db, catalog, dir)
}

fn item(name: &str, pk: Option<i64>) -> serde_json::Value {
    let mut row = serde_json::json!({
        "name": name,
        "description": "",
        "kind": "Currency",
        "quality": "White",
    });
    if let Some(pk) = pk {
        row.as_object_mut()
            .unwrap()
            .insert("id".to_string(), serde_json::json!(pk));
    }
    row
}

#[test]
fn deleting_a_row_leaves_a_hole_that_is_skipped_by_export_and_can_be_reused() {
    let (mut db, catalog, dir) = seeded_db("hole");
    let before: Vec<_> = db
        .query_rows_layout(&catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(
        before.iter().map(|layout| layout.order).collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4]
    );
    // 在中间为一条未引用行腾出槽位，再删除它，保留 order=2 的内部空洞。
    db.make_room_at_order("ItemTable", 2, 1).unwrap();
    let removed_pk = db
        .upsert_row_at(&catalog, "ItemTable", &item("临时行", None), Some(2))
        .unwrap()
        .as_i64()
        .unwrap()
        .to_string();
    assert_eq!(removed_pk, "1004");
    db.delete_row(&catalog, "ItemTable", &removed_pk).unwrap();

    let after_delete: Vec<_> = db
        .query_rows_layout(&catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(
        after_delete
            .iter()
            .map(|layout| layout.order)
            .collect::<Vec<_>>(),
        vec![0, 1, 3, 4, 5],
        "删除行后应保留 order=2 的空洞"
    );

    let out = dir.join("bytes");
    let manifest = export_all_bytes(&db, &catalog, &out).unwrap();
    let entry = manifest
        .tables
        .iter()
        .find(|entry| entry.table == "ItemTable")
        .unwrap();
    assert_eq!(entry.row_count, 5, "空槽不能在导出 manifest 中计为一行");
    let exported = inspect_bytes(&catalog, "ItemTable", &out.join("ItemTable.bytes")).unwrap();
    let rows = exported["items"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert!(!rows.iter().any(|row| row["id"].as_i64() == Some(1004)));

    // 稀疏自增回收主键 1004；显式指定 order=2 可把它放回被删出的空位。
    let pk = db
        .upsert_row_at(&catalog, "ItemTable", &item("填回空槽", None), Some(2))
        .unwrap();
    assert_eq!(pk, serde_json::json!(1004));
    let restored: Vec<_> = db
        .query_rows_layout(&catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(
        restored
            .iter()
            .map(|layout| layout.order)
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4, 5]
    );
    let raw_column = db
        .query_rows(&catalog, "ItemTable", None)
        .unwrap()
        .into_iter()
        .all(|row| row.get(ROW_ORDER_COLUMN).is_none());
    assert!(raw_column, "内部顺序列不能泄漏到导出的行 JSON");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sparse_auto_increment_uses_first_free_key_not_below_minimum_and_moves_positions() {
    let (mut db, catalog, dir) = seeded_db("sparse_auto");
    // Item 的最小键是 1001；前三个连续键已占用，因此下一个键应填 1004，而不是 max+1 的 2003。
    let first = db
        .upsert_row(&catalog, "ItemTable", &item("预留区间后的新行", None))
        .unwrap();
    assert_eq!(first, serde_json::json!(1004));

    // 人工插入预留区间的 1500 后，自动分配仍只关心唯一性与最低下界。
    db.upsert_row(&catalog, "ItemTable", &item("手工预留键", Some(1500)))
        .unwrap();
    let second = db
        .upsert_row(&catalog, "ItemTable", &item("继续填洞", None))
        .unwrap();
    assert_eq!(second, serde_json::json!(1005));

    // ToolTable 不被其它表引用，可直接删除以验证空位复用与最低下界。
    let third_tool = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &serde_json::json!({"item_id": 2001, "durability": 1, "buff_id": 3001}),
        )
        .unwrap();
    assert_eq!(third_tool, serde_json::json!(3));
    db.delete_row(&catalog, "ToolTable", "2").unwrap();
    let reused = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &serde_json::json!({"item_id": 2001, "durability": 2, "buff_id": 3001}),
        )
        .unwrap();
    assert_eq!(reused, serde_json::json!(2), "允许复用中间空洞");
    db.delete_row(&catalog, "ToolTable", "1").unwrap();
    let above_min = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &serde_json::json!({"item_id": 2001, "durability": 3, "buff_id": 3001}),
        )
        .unwrap();
    assert_eq!(
        above_min,
        serde_json::json!(4),
        "新键不能小于当前最小主键 2"
    );

    // 批量写回位置可交换两行；make_room 为从指定槽位插入多行让出连续空间。
    let layouts = db
        .query_rows_layout(&catalog, "ItemTable", None, None)
        .unwrap();
    let a = layouts[0].row["id"].to_string();
    let b = layouts[1].row["id"].to_string();
    let id_a = layouts[0].row["id"].as_i64().unwrap();
    let id_b = layouts[1].row["id"].as_i64().unwrap();
    let order_a = layouts[0].order;
    let order_b = layouts[1].order;
    db.set_row_orders(&catalog, "ItemTable", &[(a, order_b), (b, order_a)])
        .unwrap();
    let swapped = db
        .query_rows_layout(&catalog, "ItemTable", None, None)
        .unwrap();
    assert_eq!(swapped[0].order, 0);
    assert_eq!(swapped[1].order, 1);
    assert_eq!(swapped[0].row["id"].as_i64(), Some(id_b));
    assert_eq!(swapped[1].row["id"].as_i64(), Some(id_a));

    db.make_room_at_order("ItemTable", 1, 2).unwrap();
    let made_room = db
        .query_rows_layout(&catalog, "ItemTable", None, None)
        .unwrap();
    assert!(
        made_room
            .iter()
            .all(|layout| layout.order == 0 || layout.order >= 3)
    );
    assert_eq!(
        made_room.iter().filter(|layout| layout.order >= 3).count(),
        layouts.len() - 1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

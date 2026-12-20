use std::path::Path;

use luban_evo::exporter::{export_all_bytes, inspect_bytes};
use luban_evo::schema::SchemaCatalog;
use luban_evo::storage::ConfigDb;
use serde_json::json;

fn load_workspace_catalog() -> SchemaCatalog {
    SchemaCatalog::load(Path::new("protobuf"), "tables.proto").expect("workspace proto 应合法")
}

#[test]
fn test_topological_order_and_full_pipeline() {
    let catalog = load_workspace_catalog();
    let order: Vec<&str> = catalog.tables.iter().map(|t| t.name.as_str()).collect();
    let idx = |name: &str| order.iter().position(|n| *n == name).unwrap();

    // ItemTable 必须在 TaskTable、ToolTable、ActivityTable 之前
    assert!(idx("ItemTable") < idx("TaskTable"));
    assert!(idx("ItemTable") < idx("ToolTable"));
    assert!(idx("BuffTable") < idx("ToolTable"));
    assert!(idx("TaskTable") < idx("ActivityTable"));

    let mut db = ConfigDb::open_in_memory().unwrap();
    db.init_schema(&catalog, true).unwrap();

    let seed = json!({
        "ItemTable": [
            { "id": 1001, "name": "金币", "description": "通用货币", "kind": "Currency", "quality": "White" },
            { "id": 2001, "name": "铁矿镐", "description": "采矿工具", "kind": "Tool", "quality": "Blue" }
        ],
        "BuffTable": [
            { "id": 3001, "name": "采矿加速", "description": "采矿速度提升20%", "duration": 60, "bonus_value": 20 }
        ],
        "TaskTable": [
            {
                "id": 4001,
                "name": "初次采矿",
                "description": "开采10块铁矿",
                "condition": { "min_level": 5, "target_count": 10 },
                "rewards": [
                    { "item_id": 1001, "count": 500 },
                    { "item_id": 2001, "count": 1 }
                ]
            }
        ],
        "ToolTable": [
            { "item_id": 2001, "durability": 120, "buff_id": 3001 }
        ],
        "ActivityTable": [
            {
                "id": 5001,
                "name": "矿工庆典",
                "task_ids": [4001],
                "final_rewards": [
                    { "item_id": 1001, "count": 2000 }
                ]
            }
        ]
    });

    db.import_seed(&catalog, &seed).unwrap();
    db.validate_all(&catalog).unwrap();

    // 验证 ToolTable 省略 tool_id 时自动分配自增主键 1
    let tools_before = db.query_rows(&catalog, "ToolTable", None).unwrap();
    assert_eq!(tools_before.len(), 1);
    assert_eq!(tools_before[0]["tool_id"], 1);
    assert_eq!(tools_before[0]["item_id"], 2001);

    // 新增第二条 Tool（省略 tool_id）-> 自增为 2；删除 2 后再新增 -> AUTOINCREMENT 不复用 2，分配为 3
    let pk2 = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &json!({ "item_id": 2001, "durability": 200, "buff_id": 3001 }),
        )
        .unwrap();
    assert_eq!(pk2, 2);
    db.delete_row(&catalog, "ToolTable", "2").unwrap();
    let pk3 = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &json!({ "item_id": 2001, "durability": 250, "buff_id": 3001 }),
        )
        .unwrap();
    assert_eq!(pk3, 3);

    // 显式指定 tool_id=1 进行原地更新
    let pk1_upd = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &json!({ "tool_id": 1, "item_id": 2001, "durability": 160, "buff_id": 3001 }),
        )
        .unwrap();
    assert_eq!(pk1_upd, 1);

    // 原地修改 Item 名称不会破坏 ToolTable 的引用（无霰弹枪修改）
    db.upsert_row(
        &catalog,
        "ItemTable",
        &json!({ "id": 2001, "name": "精钢矿镐", "description": "升级版采矿工具", "kind": "Tool", "quality": "Purple" }),
    )
    .unwrap();

    // 删除仍被 ToolTable 引用的 Item 应被 SQLite 外键阻止
    let del_err = db.delete_row(&catalog, "ItemTable", "2001");
    assert!(del_err.is_err(), "被外键引用的行不应允许删除");

    // 导出 .bytes 并反向解码验证内容一致
    let tmp = std::env::temp_dir().join("luban_evo_test_export");
    let _ = std::fs::remove_dir_all(&tmp);
    let manifest = export_all_bytes(&db, &catalog, &tmp).unwrap();
    assert_eq!(manifest.tables.len(), 5);

    let decoded_tools = inspect_bytes(&catalog, "ToolTable", &tmp.join("ToolTable.bytes")).unwrap();
    assert_eq!(decoded_tools["tools"][0]["tool_id"], 1);
    assert_eq!(decoded_tools["tools"][0]["item_id"], 2001);
    assert_eq!(decoded_tools["tools"][0]["durability"], 160);
    assert_eq!(decoded_tools["tools"][0]["buff_id"], 3001);
    assert_eq!(decoded_tools["tools"][1]["tool_id"], 3);

    let decoded_tasks = inspect_bytes(&catalog, "TaskTable", &tmp.join("TaskTable.bytes")).unwrap();
    assert_eq!(decoded_tasks["tasks"][0]["condition"]["min_level"], 5);
    assert_eq!(decoded_tasks["tasks"][0]["rewards"][0]["item_id"], 1001);
    assert_eq!(decoded_tasks["tasks"][0]["rewards"][0]["count"], 500);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_reject_invalid_tool_item_filter_and_empty_ref() {
    let catalog = load_workspace_catalog();
    let mut db = ConfigDb::open_in_memory().unwrap();
    db.init_schema(&catalog, true).unwrap();

    db.upsert_row(
        &catalog,
        "ItemTable",
        &json!({ "id": 1002, "name": "生命药水", "description": "回复HP", "kind": "Consumable", "quality": "Green" }),
    )
    .unwrap();
    db.upsert_row(
        &catalog,
        "BuffTable",
        &json!({ "id": 3001, "name": "采矿加速", "description": "加速", "duration": 60, "bonus_value": 20 }),
    )
    .unwrap();

    // 1. 尝试让 Tool.item_id 引用 Consumable 类型道具 -> 必须被过滤条件拒绝
    let err = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &json!({ "item_id": 1002, "durability": 50, "buff_id": 3001 }),
        )
        .unwrap_err();
    let msg = format!("{err:#}");
    assert!(
        msg.contains("kind = Tool"),
        "错误信息应指出违反 kind = Tool 过滤条件，实际: {msg}"
    );

    // 2. 尝试空引用 (buff_id = 0) -> 必须拒绝
    db.upsert_row(
        &catalog,
        "ItemTable",
        &json!({ "id": 2001, "name": "木镐", "description": "基础工具", "kind": "Tool", "quality": "White" }),
    )
    .unwrap();
    let empty_err = db
        .upsert_row(
            &catalog,
            "ToolTable",
            &json!({ "item_id": 2001, "durability": 50, "buff_id": 0 }),
        )
        .unwrap_err();
    assert!(format!("{empty_err:#}").contains("空引用"));
}

#[test]
fn test_schema_rejects_nested_ref_and_cycle_and_map() {
    let base = std::env::temp_dir().join("luban_evo_schema_neg_tests");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();

    let luban_proto = std::fs::read_to_string("protobuf/luban_evo.proto").unwrap();

    // Case 1: 嵌套引用（引用目标字段本身是 ref）-> 拒绝
    let case1 = base.join("nested_ref");
    std::fs::create_dir_all(&case1).unwrap();
    std::fs::write(case1.join("luban_evo.proto"), &luban_proto).unwrap();
    std::fs::write(
        case1.join("schema.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "luban_evo.proto";

message A { int32 id = 1 [(luban_evo.field).primary_key = true]; }
message B {
    int32 id = 1 [(luban_evo.field).primary_key = true];
    int32 a_id = 2 [(luban_evo.field) = {
        ref: { table: "ATable", field: "id" }
    }];
}
message C {
    int32 id = 1 [(luban_evo.field).primary_key = true];
    int32 b_ref = 2 [(luban_evo.field) = {
        ref: { table: "BTable", field: "a_id" }
    }];
}
"#,
    )
    .unwrap();
    std::fs::write(
        case1.join("tables.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "schema.proto";
message ATable { repeated A rows = 1; }
message BTable { repeated B rows = 1; }
message CTable { repeated C rows = 1; }
"#,
    )
    .unwrap();
    let err1 = SchemaCatalog::load(&case1, "tables.proto").unwrap_err();
    assert!(
        format!("{err1:#}").contains("嵌套引用"),
        "应拒绝嵌套引用，实际: {err1:#}"
    );

    // Case 2: 循环引用 (A <-> B) -> 拒绝
    let case2 = base.join("cycle_ref");
    std::fs::create_dir_all(&case2).unwrap();
    std::fs::write(case2.join("luban_evo.proto"), &luban_proto).unwrap();
    std::fs::write(
        case2.join("schema.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "luban_evo.proto";

message A {
    int32 id = 1 [(luban_evo.field).primary_key = true];
    int32 b_id = 2 [(luban_evo.field) = { ref: { table: "BTable", field: "id" } }];
}
message B {
    int32 id = 1 [(luban_evo.field).primary_key = true];
    int32 a_id = 2 [(luban_evo.field) = { ref: { table: "ATable", field: "id" } }];
}
"#,
    )
    .unwrap();
    std::fs::write(
        case2.join("tables.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "schema.proto";
message ATable { repeated A rows = 1; }
message BTable { repeated B rows = 1; }
"#,
    )
    .unwrap();
    let err2 = SchemaCatalog::load(&case2, "tables.proto").unwrap_err();
    assert!(
        format!("{err2:#}").contains("循环引用"),
        "应拒绝循环引用，实际: {err2:#}"
    );

    // Case 3: 使用 map 容器 -> 拒绝
    let case3 = base.join("map_container");
    std::fs::create_dir_all(&case3).unwrap();
    std::fs::write(case3.join("luban_evo.proto"), &luban_proto).unwrap();
    std::fs::write(
        case3.join("schema.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "luban_evo.proto";

message A {
    int32 id = 1 [(luban_evo.field).primary_key = true];
    map<string, int32> attrs = 2;
}
"#,
    )
    .unwrap();
    std::fs::write(
        case3.join("tables.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "schema.proto";
message ATable { repeated A rows = 1; }
"#,
    )
    .unwrap();
    let err3 = SchemaCatalog::load(&case3, "tables.proto").unwrap_err();
    assert!(
        format!("{err3:#}").contains("map"),
        "应拒绝 map 容器，实际: {err3:#}"
    );

    // Case 4: 直接将独立配置表行类型嵌入其他表（而非用 ref 引用）-> 拒绝
    let case4 = base.join("embed_table_row");
    std::fs::create_dir_all(&case4).unwrap();
    std::fs::write(case4.join("luban_evo.proto"), &luban_proto).unwrap();
    std::fs::write(
        case4.join("schema.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "luban_evo.proto";

message Item { int32 id = 1 [(luban_evo.field).primary_key = true]; }
message Task {
    int32 id = 1 [(luban_evo.field).primary_key = true];
    repeated Item rewards = 2;
}
"#,
    )
    .unwrap();
    std::fs::write(
        case4.join("tables.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "schema.proto";
message ItemTable { repeated Item items = 1; }
message TaskTable { repeated Task tasks = 1; }
"#,
    )
    .unwrap();
    let err4 = SchemaCatalog::load(&case4, "tables.proto").unwrap_err();
    assert!(
        format!("{err4:#}").contains("禁止将独立配置表行类型"),
        "应拒绝直接嵌入表行类型，实际: {err4:#}"
    );

    // Case 5: 使用外键引用字段作为当前表主键 -> 拒绝（推广到所有表）
    let case5 = base.join("ref_as_pk");
    std::fs::create_dir_all(&case5).unwrap();
    std::fs::write(case5.join("luban_evo.proto"), &luban_proto).unwrap();
    std::fs::write(
        case5.join("schema.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "luban_evo.proto";

message Item { int32 id = 1 [(luban_evo.field).primary_key = true]; }
message Tool {
    int32 item_id = 1 [(luban_evo.field) = {
        primary_key: true,
        ref: { table: "ItemTable", field: "id" }
    }];
    int32 durability = 2;
}
"#,
    )
    .unwrap();
    std::fs::write(
        case5.join("tables.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "schema.proto";
message ItemTable { repeated Item items = 1; }
message ToolTable { repeated Tool tools = 1; }
"#,
    )
    .unwrap();
    let err5 = SchemaCatalog::load(&case5, "tables.proto").unwrap_err();
    assert!(
        format!("{err5:#}").contains("不能同时声明为外键引用"),
        "应拒绝外键作为当前表主键，实际: {err5:#}"
    );

    // Case 6: 字符串主键开启 auto_increment -> 拒绝
    let case6 = base.join("string_auto_inc");
    std::fs::create_dir_all(&case6).unwrap();
    std::fs::write(case6.join("luban_evo.proto"), &luban_proto).unwrap();
    std::fs::write(
        case6.join("schema.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "luban_evo.proto";

message Bad {
    string code = 1 [(luban_evo.field) = { primary_key: true, auto_increment: true }];
}
"#,
    )
    .unwrap();
    std::fs::write(
        case6.join("tables.proto"),
        r#"
syntax = "proto3";
package test_pkg;
import "schema.proto";
message BadTable { repeated Bad rows = 1; }
"#,
    )
    .unwrap();
    let err6 = SchemaCatalog::load(&case6, "tables.proto").unwrap_err();
    assert!(
        format!("{err6:#}").contains("必须是整数类型"),
        "应拒绝非整数类型的自增主键，实际: {err6:#}"
    );

    let _ = std::fs::remove_dir_all(&base);
}

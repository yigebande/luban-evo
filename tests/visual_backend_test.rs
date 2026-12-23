//! 可视化编辑器所依赖的后端行为测试：导出端裁剪、全局索引搜索、列排序、外键反查、
//! 表头工作区原子落盘与字段草稿转换。

use std::path::{Path, PathBuf};

use luban_evo::codegen::generate_ts_scoped;
use luban_evo::exporter::{export_all_bytes_scoped, inspect_bytes};
use luban_evo::proto_writer::{
    EditableEnum, EditableField, EditableFieldType, EditableTable, ProtoWorkspace,
};
use luban_evo::schema::{
    ExportScope, ExportTarget, FieldKind, FilterOp, ScalarType, SchemaCatalog, parse_ref_filter,
};
use luban_evo::storage::{ConfigDb, SortDir};
use luban_evo::ui::field_form::{FieldDraft, FieldTypeChoice};
use luban_evo::ui::filter_builder::FilterClauseDraft;

fn load_catalog() -> SchemaCatalog {
    SchemaCatalog::load(Path::new("protobuf"), "tables.proto").expect("workspace proto 应合法")
}

fn seeded_db(catalog: &SchemaCatalog) -> ConfigDb {
    let mut db = ConfigDb::open_in_memory().unwrap();
    db.init_schema(catalog, true).unwrap();
    let raw = std::fs::read_to_string("data/seed.json").unwrap();
    let seed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    db.import_seed(catalog, &seed).unwrap();
    db
}

fn temp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("luban_evo_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn interface_block<'a>(source: &'a str, name: &str) -> &'a str {
    let needle = format!("export interface {name} {{");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("缺少接口 {name}"));
    let rest = &source[start..];
    let end = rest.find("\n}\n").map(|i| i + 2).unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn export_targets_trim_bytes_and_generated_types() {
    let catalog = load_catalog();
    assert_eq!(ExportTarget::parse_str("c").unwrap(), ExportTarget::Client);
    assert_eq!(ExportTarget::parse_str("s").unwrap(), ExportTarget::Server);
    assert_eq!(ExportTarget::parse_str("c,s").unwrap(), ExportTarget::Both);
    assert_eq!(ExportTarget::parse_str("").unwrap(), ExportTarget::Both);
    assert!(ExportTarget::parse_str("x").is_err());

    let buff = catalog.find_table("BuffTable").unwrap();
    assert_eq!(
        buff.find_field("description").unwrap().export,
        ExportTarget::Client
    );
    assert_eq!(
        buff.find_field("duration").unwrap().export,
        ExportTarget::Both
    );

    let db = seeded_db(&catalog);
    let base = temp_dir("export_scope");
    let all_dir = base.join("all");
    let client_dir = base.join("client");
    let server_dir = base.join("server");

    let all = export_all_bytes_scoped(&db, &catalog, &all_dir, ExportScope::All).unwrap();
    let client = export_all_bytes_scoped(&db, &catalog, &client_dir, ExportScope::Client).unwrap();
    let server = export_all_bytes_scoped(&db, &catalog, &server_dir, ExportScope::Server).unwrap();
    assert_eq!(all.target, "all");
    assert_eq!(client.target, "c");
    assert_eq!(server.target, "s");

    let buff_all = inspect_bytes(&catalog, "BuffTable", &all_dir.join("BuffTable.bytes")).unwrap();
    let buff_client =
        inspect_bytes(&catalog, "BuffTable", &client_dir.join("BuffTable.bytes")).unwrap();
    let buff_server =
        inspect_bytes(&catalog, "BuffTable", &server_dir.join("BuffTable.bytes")).unwrap();

    assert_eq!(
        buff_all["buffs"][0]["description"],
        "手持矿镐时，采矿速度与暴击产出提升"
    );
    assert_eq!(
        buff_client["buffs"][0]["description"], "手持矿镐时，采矿速度与暴击产出提升",
        "仅前端字段 description 在 c 范围应保留"
    );
    assert_eq!(buff_client["buffs"][0]["duration"], 120);
    assert_eq!(
        buff_server["buffs"][0]["description"]
            .as_str()
            .unwrap_or(""),
        "",
        "description 标注 export c，在 s 范围必须被裁剪掉"
    );

    // 生成的 TypeScript 声明也按导出端裁剪：client 有 description、server 没有，但共有字段始终保留。
    let ts_all = base.join("ts_all");
    let ts_client = base.join("ts_client");
    let ts_server = base.join("ts_server");
    generate_ts_scoped(&catalog, &ts_all, ExportScope::All).unwrap();
    generate_ts_scoped(&catalog, &ts_client, ExportScope::Client).unwrap();
    generate_ts_scoped(&catalog, &ts_server, ExportScope::Server).unwrap();
    let dts_all = std::fs::read_to_string(ts_all.join("game_tables.d.ts")).unwrap();
    let dts_client = std::fs::read_to_string(ts_client.join("game_tables.d.ts")).unwrap();
    let dts_server = std::fs::read_to_string(ts_server.join("game_tables.d.ts")).unwrap();
    assert!(interface_block(&dts_all, "Buff").contains("description"));
    assert!(interface_block(&dts_client, "Buff").contains("description"));
    assert!(!interface_block(&dts_server, "Buff").contains("description"));
    assert!(interface_block(&dts_server, "Buff").contains("duration"));
    let item_description_exported_to_server = catalog
        .find_table("ItemTable")
        .and_then(|table| {
            table
                .fields
                .iter()
                .find(|field| field.name == "description")
        })
        .is_some_and(|field| field.export.includes_server());
    assert_eq!(
        interface_block(&dts_server, "Item").contains("description"),
        item_description_exported_to_server,
        "Item.description 是否出现在服务端声明中应与其当前 export 元数据一致"
    );
    assert!(interface_block(&dts_client, "Item").contains("description"));
    assert!(interface_block(&dts_server, "Item").contains("quality"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn global_search_sort_and_backlinks_work_on_seed_data() {
    let catalog = load_catalog();
    let db = seeded_db(&catalog);

    // 按主键 ID 精确命中时排在最前面，命中不区分表。
    let by_pk = db.global_search(&catalog, "2001", 40).unwrap();
    assert_eq!(by_pk[0].table_name, "ItemTable");
    assert_eq!(by_pk[0].pk_display, "2001");
    assert_eq!(by_pk[0].name, "精钢矿镐");
    assert!(by_pk[0].matched_by_pk);

    let by_pk2 = db.global_search(&catalog, "3001", 40).unwrap();
    assert_eq!(by_pk2[0].table_name, "BuffTable");
    assert_eq!(by_pk2[0].name, "采矿精通");

    // name 也参与全局搜索。
    let by_name = db.global_search(&catalog, "矿镐", 40).unwrap();
    assert!(by_name.iter().any(|h| {
        h.table_name == "ItemTable"
            && h.pk_display == "2001"
            && h.name == "精钢矿镐"
            && !h.matched_by_pk
    }));

    // 按枚举列排序：quality 的整数值 White(1) < Green(2) < Blue(3) < Purple(4) < Golden(5)。
    let asc = db
        .query_rows_sorted(&catalog, "ItemTable", None, Some(("quality", SortDir::Asc)))
        .unwrap();
    let asc_ids: Vec<i64> = asc.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(asc_ids, vec![1001, 1003, 2001, 1002, 2002]);

    let desc = db
        .query_rows_sorted(
            &catalog,
            "ItemTable",
            None,
            Some(("quality", SortDir::Desc)),
        )
        .unwrap();
    let desc_ids: Vec<i64> = desc.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(desc_ids, vec![2002, 1002, 2001, 1003, 1001]);

    // 基本数值列也可升/降序；不存在的列报错。
    let num_asc = db
        .query_rows_sorted(
            &catalog,
            "BuffTable",
            None,
            Some(("duration", SortDir::Asc)),
        )
        .unwrap();
    assert_eq!(num_asc[0]["duration"], 120);
    let num_desc = db
        .query_rows_sorted(
            &catalog,
            "BuffTable",
            None,
            Some(("duration", SortDir::Desc)),
        )
        .unwrap();
    assert_eq!(num_desc[0]["duration"], 180);
    assert!(
        db.query_rows_sorted(
            &catalog,
            "ItemTable",
            None,
            Some(("no_such_col", SortDir::Asc))
        )
        .is_err()
    );

    // 反向引用：ToolTable.item_id 与 TaskTable.rewards.item_id 都指向 Item #2001。
    let backlinks = db.find_backlinks(&catalog, "ItemTable", "2001").unwrap();
    assert!(
        backlinks
            .iter()
            .any(|b| b.source_table == "ToolTable" && b.source_field == "item_id")
    );
    assert!(
        backlinks
            .iter()
            .any(|b| b.source_table == "TaskTable" && b.source_field == "rewards.item_id")
    );
}

#[test]
fn proto_workspace_roundtrip_with_new_types_and_nested_export() {
    let base = temp_dir("workspace");
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(Path::new("protobuf").join(file), base.join(file)).unwrap();
    }

    let catalog = SchemaCatalog::load(&base, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);

    // 表头下拉可直接修改对象子字段的导出端。
    let changed = workspace
        .update_field_export_by_path(
            "TaskTable",
            &["condition".to_string(), "min_level".to_string()],
            ExportTarget::Client,
        )
        .unwrap();
    assert!(changed);
    assert!(
        !workspace
            .update_field_export_by_path(
                "TaskTable",
                &["condition".to_string(), "min_level".to_string()],
                ExportTarget::Client,
            )
            .unwrap()
    );
    assert!(
        workspace
            .update_field_export_by_path(
                "TaskTable",
                &["condition".to_string(), "not_exists".to_string()],
                ExportTarget::Server,
            )
            .is_err()
    );

    // 先定义枚举与值对象，再新建配置表复用它们。
    workspace
        .upsert_top_enum(EditableEnum {
            name: "TestRarity".to_string(),
            owner_message: None,
            variants: vec![("None".to_string(), 0), ("Rare".to_string(), 1)],
        })
        .unwrap();
    workspace
        .upsert_value_object(
            "TestBundle".to_string(),
            vec![EditableField {
                name: "rarity".to_string(),
                number: 1,
                primary_key: false,
                auto_increment: false,
                auto_increment_start: None,
                index: false,
                export: ExportTarget::Both,
                desc: "测试品质".to_string(),
                field_type: EditableFieldType::Enum("TestRarity".to_string()),
            }],
        )
        .unwrap();

    let fields = vec![
        EditableField {
            name: "id".to_string(),
            number: 1,
            primary_key: true,
            auto_increment: true,
            auto_increment_start: None,
            index: false,
            export: ExportTarget::Both,
            desc: "主键".to_string(),
            field_type: EditableFieldType::Scalar(ScalarType::Int32),
        },
        EditableField {
            name: "title".to_string(),
            number: 2,
            primary_key: false,
            auto_increment: false,
            auto_increment_start: None,
            index: true,
            export: ExportTarget::Both,
            desc: "标题".to_string(),
            field_type: EditableFieldType::Scalar(ScalarType::String),
        },
        EditableField {
            name: "item_id".to_string(),
            number: 3,
            primary_key: false,
            auto_increment: false,
            auto_increment_start: None,
            index: false,
            export: ExportTarget::Client,
            desc: "仅前端使用的引用".to_string(),
            field_type: EditableFieldType::Ref {
                scalar_type: ScalarType::Int32,
                target_table: "ItemTable".to_string(),
                target_field: "id".to_string(),
                filter: "kind = Tool".to_string(),
            },
        },
        EditableField {
            name: "rarity".to_string(),
            number: 4,
            primary_key: false,
            auto_increment: false,
            auto_increment_start: None,
            index: false,
            export: ExportTarget::Both,
            desc: String::new(),
            field_type: EditableFieldType::Enum("TestRarity".to_string()),
        },
        EditableField {
            name: "bundle".to_string(),
            number: 5,
            primary_key: false,
            auto_increment: false,
            auto_increment_start: None,
            index: false,
            export: ExportTarget::Both,
            desc: String::new(),
            field_type: EditableFieldType::Object("TestBundle".to_string()),
        },
    ];
    workspace
        .add_table(
            EditableTable {
                name: "TestTable".to_string(),
                desc: "工作区往返测试".to_string(),
                folder: "测试/装备".to_string(),
                order: None,
                list_field_name: "tests".to_string(),
                row_message_name: "TestRow".to_string(),
            },
            fields,
        )
        .unwrap();

    let reloaded = workspace.validate_and_save(&base, "tables.proto").unwrap();
    let task = reloaded.find_table("TaskTable").unwrap();
    let cond = task.find_field("condition").unwrap();
    match &cond.kind {
        FieldKind::Object(obj) => {
            let min = obj.fields.iter().find(|f| f.name == "min_level").unwrap();
            assert_eq!(min.export, ExportTarget::Client);
        }
        other => panic!("condition 应为对象字段，实际 {other:?}"),
    }

    let table = reloaded.find_table("TestTable").unwrap();
    assert_eq!(table.folder, "测试/装备");
    assert_eq!(table.primary_key_field, "id");
    assert!(table.primary_key_auto_increment);
    let item_id = table.find_field("item_id").unwrap();
    match &item_id.kind {
        FieldKind::Ref(r) => {
            assert_eq!(r.target_table, "ItemTable");
            assert_eq!(r.raw_filter.as_deref(), Some("kind = Tool"));
        }
        other => panic!("item_id 应为引用字段，实际 {other:?}"),
    }
    assert_eq!(
        reloaded
            .find_value_object("TestBundle")
            .unwrap()
            .fields
            .len(),
        1
    );
    assert!(reloaded.find_enum("TestRarity").is_some());

    // 同步到 SQLite：新表与展平后的对象子列应可直接使用。
    let mut db = ConfigDb::open_in_memory().unwrap();
    db.init_schema(&reloaded, true).unwrap();
    assert_eq!(db.table_row_count("TestTable").unwrap(), 0);
    db.sync_schema(&reloaded).unwrap();

    let proto_text = std::fs::read_to_string(base.join("game_config.proto")).unwrap();
    assert!(proto_text.contains("message TestRow {"));
    assert!(proto_text.contains("TestBundle bundle = 5"));
    let tables_text = std::fs::read_to_string(base.join("tables.proto")).unwrap();
    assert!(tables_text.contains("message TestTable {"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn field_draft_builds_typed_fields_with_reference_filter() {
    let catalog = load_catalog();

    let pk = FieldDraft::new_primary_key(1);
    let pk_field = pk.to_editable(true, &catalog).unwrap();
    assert!(pk_field.primary_key);
    assert!(pk_field.auto_increment);
    assert_eq!(pk_field.export, ExportTarget::Both);

    let mut draft = FieldDraft::new(3);
    draft.name = "item_id".to_string();
    draft.type_choice = FieldTypeChoice::Ref;
    draft.ref_table = "ItemTable".to_string();
    draft.export = ExportTarget::Client;
    draft.normalize(&catalog);
    draft.filter.clauses.push(FilterClauseDraft {
        column: "kind".to_string(),
        op: FilterOp::Eq,
        single_value: "Tool".to_string(),
        multi_values: Vec::new(),
    });
    let field = draft.to_editable(false, &catalog).unwrap();
    assert_eq!(field.export, ExportTarget::Client);
    match field.field_type {
        EditableFieldType::Ref {
            scalar_type,
            target_table,
            target_field,
            filter,
        } => {
            assert_eq!(scalar_type, ScalarType::Int32);
            assert_eq!(target_table, "ItemTable");
            assert_eq!(target_field, "id");
            assert_eq!(filter, "kind = Tool");
        }
        other => panic!("期望 Ref，实际 {other:?}"),
    }

    // 非法字段名 / 空枚举都在写 proto 之前被表单层尽早拦截。
    let mut bad_name = draft.clone();
    bad_name.name = "1bad-name".to_string();
    assert!(
        bad_name
            .to_editable(false, &catalog)
            .unwrap_err()
            .contains("字段名")
    );

    let mut enum_draft = FieldDraft::new(4);
    enum_draft.name = "quality".to_string();
    enum_draft.type_choice = FieldTypeChoice::Enum;
    enum_draft.normalize(&catalog);
    let enum_field = enum_draft.to_editable(false, &catalog).unwrap();
    assert!(matches!(enum_field.field_type, EditableFieldType::Enum(_)));
}

#[test]
fn field_draft_scope_allows_table_lists_but_not_object_lists_or_self_refs() {
    let catalog = load_catalog();

    let mut list = FieldDraft::new(4);
    list.name = "tags".to_string();
    list.type_choice = FieldTypeChoice::ListScalar;
    list.scalar = ScalarType::String;
    list.normalize(&catalog);
    let field = list.to_editable_for_scope(false, true, &catalog).unwrap();
    assert!(matches!(
        field.field_type,
        EditableFieldType::ListScalar(ScalarType::String)
    ));
    assert!(!field.primary_key);
    assert!(
        list.to_editable_for_scope(false, false, &catalog)
            .unwrap_err()
            .contains("值对象")
    );

    let mut pk = FieldDraft::new_primary_key(1);
    pk.name = "id".to_string();
    assert!(
        pk.to_editable_for_scope(true, true, &catalog)
            .unwrap()
            .primary_key
    );
    assert!(
        !pk.to_editable_for_scope(false, true, &catalog)
            .unwrap()
            .primary_key
    );

    let mut reference = FieldDraft::new(2);
    reference.name = "item_id".to_string();
    reference.type_choice = FieldTypeChoice::Ref;
    reference.normalize_excluding(&catalog, Some("ItemTable"));
    assert!(!reference.ref_table.is_empty());
    assert_ne!(reference.ref_table, "ItemTable");
}

#[test]
fn ref_candidates_filter_in_rust_without_changing_semantics() {
    let catalog = load_catalog();
    let db = seeded_db(&catalog);
    let tool = catalog.find_table("ToolTable").unwrap();
    let FieldKind::Ref(base) = &tool.find_field("item_id").unwrap().kind else {
        panic!("ToolTable.item_id 应为引用字段");
    };
    let items = catalog.find_table("ItemTable").unwrap();

    let candidates = db.query_ref_candidates(&catalog, base).unwrap();
    let pks: Vec<&str> = candidates.iter().map(|c| c.pk_display.as_str()).collect();
    assert_eq!(pks, ["2001", "2002"]);
    assert!(candidates.iter().all(|c| !c.display_name.is_empty()));

    let mut range = base.clone();
    range.raw_filter = Some("kind IN (Material, Consumable)".to_string());
    range.filter = Some(
        parse_ref_filter(
            "ToolTable",
            "item_id",
            items,
            "kind IN (Material, Consumable)",
        )
        .unwrap(),
    );
    let pks: Vec<String> = db
        .query_ref_candidates(&catalog, &range)
        .unwrap()
        .into_iter()
        .map(|c| c.pk_display)
        .collect();
    assert_eq!(pks, ["1002", "1003"]);

    let mut golden = base.clone();
    golden.raw_filter = Some("quality = Golden".to_string());
    golden.filter =
        Some(parse_ref_filter("ToolTable", "item_id", items, "quality = Golden").unwrap());
    let pks: Vec<String> = db
        .query_ref_candidates(&catalog, &golden)
        .unwrap()
        .into_iter()
        .map(|c| c.pk_display)
        .collect();
    assert_eq!(pks, ["2002"]);
}

#[test]
fn repeated_children_are_loaded_in_a_single_batch_and_keep_sequence_order() {
    let catalog = load_catalog();
    let db = seeded_db(&catalog);
    let tasks = db
        .query_rows_sorted(&catalog, "TaskTable", None, None)
        .unwrap();
    let rewards = tasks[0]["rewards"].as_array().unwrap();
    assert_eq!(rewards.len(), 2);
    assert_eq!(rewards[0]["item_id"], 1001);
    assert_eq!(rewards[1]["item_id"], 2001);
    let activity = db
        .query_rows_sorted(&catalog, "ActivityTable", None, None)
        .unwrap();
    assert_eq!(activity[0]["task_ids"], serde_json::json!([4001, 4002]));
    assert_eq!(activity[0]["final_rewards"].as_array().unwrap().len(), 2);

    // WHERE 命中的父行只加载自己的子项（子表过滤走父主键子查询），且保留原顺序。
    let second_id = tasks[1]["id"].as_i64().unwrap();
    let filtered_tasks = db
        .query_rows_sorted(
            &catalog,
            "TaskTable",
            Some(&format!("id = {second_id}")),
            None,
        )
        .unwrap();
    assert_eq!(filtered_tasks.len(), 1);
    assert_eq!(filtered_tasks[0]["rewards"], tasks[1]["rewards"]);

    let activity_id = activity[0]["id"].as_i64().unwrap();
    let filtered_activity = db
        .query_rows_sorted(
            &catalog,
            "ActivityTable",
            Some(&format!("id = {activity_id}")),
            None,
        )
        .unwrap();
    assert_eq!(filtered_activity.len(), 1);
    assert_eq!(
        filtered_activity[0]["task_ids"],
        serde_json::json!([4001, 4002])
    );
    assert_eq!(
        filtered_activity[0]["final_rewards"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // WHERE 尾随行注释只由主查询求值一次；子表按命中父键参数化加载，不会被注释吞掉。
    let first_id = tasks[0]["id"].as_i64().unwrap();
    let commented = db
        .query_rows_sorted(
            &catalog,
            "TaskTable",
            Some(&format!("id = {first_id} --")),
            None,
        )
        .unwrap();
    assert_eq!(commented.len(), 1);
    assert_eq!(commented[0]["rewards"], tasks[0]["rewards"]);
}

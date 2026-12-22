//! 目录管理：空目录持久化、重命名、删除（表移上一级）与输入校验。

use std::collections::BTreeMap;
use std::path::PathBuf;

use luban_evo::proto_writer::ProtoWorkspace;
use luban_evo::schema::SchemaCatalog;

fn temp_workspace(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "luban_evo_folder_management_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(std::path::Path::new("protobuf").join(file), dir.join(file)).unwrap();
    }
    dir
}

fn table_paths(workspace: &ProtoWorkspace) -> BTreeMap<String, (String, Option<i32>)> {
    workspace
        .tables
        .iter()
        .map(|table| (table.name.clone(), (table.folder.clone(), table.order)))
        .collect()
}

#[test]
fn empty_and_nested_folders_roundtrip_through_proto_and_catalog() {
    let dir = temp_workspace("roundtrip");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&old);
    let table_paths_before = table_paths(&workspace);
    assert!(workspace.folders.contains(&"核心".to_string()));
    assert!(workspace.folders.contains(&"核心/道具".to_string()));

    assert_eq!(workspace.create_folder("", "新目录").unwrap(), "新目录");
    assert_eq!(
        workspace.create_folder("运营", "新子/更深").unwrap(),
        "运营/新子/更深"
    );
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    for folder in [
        "新目录",
        "运营/新子",
        "运营/新子/更深",
        "核心",
        "核心/道具",
        "战斗/效果",
    ] {
        assert!(
            new_catalog.folders.contains(&folder.to_string()),
            "missing folder {folder}"
        );
        assert!(
            new_catalog.all_folders().contains(&folder.to_string()),
            "all_folders missing {folder}"
        );
    }
    assert_eq!(table_paths(&workspace), table_paths_before);
    let tables_text = std::fs::read_to_string(dir.join("tables.proto")).unwrap();
    assert!(tables_text.contains("option (luban_evo.folders)"));
    assert!(tables_text.contains("paths: \"新目录\""));
    assert!(tables_text.contains("paths: \"运营/新子/更深\""));

    let reloaded = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    assert_eq!(reloaded.folders, new_catalog.folders);
    let mut reloaded_ws = ProtoWorkspace::from_catalog(&reloaded);
    assert_eq!(
        reloaded_ws.create_folder("新目录", "下一级").unwrap(),
        "新目录/下一级"
    );
    let reloaded_ws = reloaded_ws.validate_and_save(&dir, "tables.proto").unwrap();
    assert!(reloaded_ws.folders.contains(&"新目录/下一级".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renaming_folder_rebases_all_descendant_folders_and_table_paths() {
    let dir = temp_workspace("rename");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&old);
    let order_before = workspace.table_names_in_display_order();
    workspace.create_folder("运营", "暂存").unwrap();

    assert_eq!(workspace.rename_folder("运营", "业务").unwrap(), "业务");
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let task = new_catalog.find_table("TaskTable").unwrap();
    let activity = new_catalog.find_table("ActivityTable").unwrap();
    assert_eq!(task.folder, "业务/玩法");
    assert_eq!(activity.folder, "业务/玩法");
    assert_eq!(
        new_catalog.find_table("ItemTable").unwrap().folder,
        "核心/道具"
    );
    assert_eq!(
        new_catalog.find_table("BuffTable").unwrap().folder,
        "战斗/效果"
    );
    for folder in ["业务", "业务/玩法", "业务/暂存"] {
        assert!(new_catalog.folders.contains(&folder.to_string()));
    }
    for folder in ["运营", "运营/玩法", "运营/暂存"] {
        assert!(!new_catalog.folders.contains(&folder.to_string()));
    }
    assert_eq!(
        workspace.table_names_in_display_order(),
        order_before,
        "重命名目录不应改变表的展示顺序"
    );

    let reloaded = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    assert_eq!(
        reloaded.find_table("TaskTable").unwrap().folder,
        "业务/玩法"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deleting_folder_moves_subtree_tables_to_parent_and_keeps_siblings() {
    let dir = temp_workspace("delete");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&old);
    let order_before = workspace.table_names_in_display_order();
    assert_eq!(
        workspace.create_folder("核心", "空子").unwrap(),
        "核心/空子"
    );

    assert_eq!(workspace.delete_folder("核心/道具").unwrap(), 2);
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    assert_eq!(new_catalog.find_table("ItemTable").unwrap().folder, "核心");
    assert_eq!(new_catalog.find_table("ToolTable").unwrap().folder, "核心");
    assert_eq!(
        new_catalog.find_table("BuffTable").unwrap().folder,
        "战斗/效果"
    );
    assert!(new_catalog.folders.contains(&"核心".to_string()));
    assert!(new_catalog.folders.contains(&"核心/空子".to_string()));
    assert!(!new_catalog.folders.contains(&"核心/道具".to_string()));
    assert_eq!(workspace.table_names_in_display_order(), order_before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn folder_operations_reject_invalid_or_conflicting_input_without_mutation() {
    let dir = temp_workspace("validation");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&old);
    let folders_before = workspace.folders.clone();
    let tables_before = table_paths(&workspace);

    assert!(workspace.create_folder("", "核心").is_err(), "duplicate");
    assert!(workspace.create_folder("", "..").is_err(), "dotdot");
    assert!(
        workspace.create_folder("", "a/../b").is_err(),
        "inner dotdot"
    );
    assert!(
        workspace.create_folder("", "bad\nname").is_err(),
        "control char"
    );
    assert!(
        workspace.create_folder("不存在的父", "子").is_err(),
        "missing parent"
    );
    assert!(
        workspace.rename_folder("战斗", "核心").is_err(),
        "existing target"
    );
    assert!(
        workspace.rename_folder("核心/道具", "a/b").is_err(),
        "rename with slash"
    );
    assert!(
        workspace.rename_folder("核心/道具", "..").is_err(),
        "rename dotdot"
    );
    assert!(
        workspace.rename_folder("不存在", "新名").is_err(),
        "missing source"
    );
    assert!(workspace.delete_folder("不存在").is_err(), "missing delete");
    assert!(workspace.delete_folder("").is_err(), "root delete");
    assert!(workspace.rename_folder("", "x").is_err(), "root rename");
    assert_eq!(workspace.folders, folders_before);
    assert_eq!(table_paths(&workspace), tables_before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn updating_description_keeps_folder_metadata_and_tables_stable() {
    let dir = temp_workspace("desc");
    let old = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&old);
    let folders_before = workspace.folders.clone();
    workspace
        .update_table_meta(
            "ItemTable",
            "核心/道具".to_string(),
            "  新的道具说明  ".to_string(),
        )
        .unwrap();
    let new_catalog = workspace.validate_and_save(&dir, "tables.proto").unwrap();
    let item = new_catalog.find_table("ItemTable").unwrap();
    assert_eq!(item.desc, "新的道具说明");
    assert_eq!(item.folder, "核心/道具");
    assert_eq!(workspace.folders, folders_before);
    let _ = std::fs::remove_dir_all(&dir);
}

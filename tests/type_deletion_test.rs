//! 枚举 / 值对象删除：未使用定义可删除，仍被字段引用时编译校验拒绝。

use std::path::{Path, PathBuf};

use luban_evo::proto_writer::{EditableEnum, EditableField, EditableFieldType, ProtoWorkspace};
use luban_evo::schema::{ExportTarget, ScalarType, SchemaCatalog};

fn workspace(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "luban_evo_type_delete_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["luban_evo.proto", "game_config.proto", "tables.proto"] {
        std::fs::copy(Path::new("protobuf").join(file), dir.join(file)).unwrap();
    }
    dir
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
fn unused_enum_and_value_object_can_be_deleted_but_referenced_types_are_protected() {
    let dir = workspace("unused_and_used");
    let catalog = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    let mut ws = ProtoWorkspace::from_catalog(&catalog);

    ws.upsert_top_enum(EditableEnum {
        name: "TemporaryMode".to_string(),
        owner_message: None,
        variants: vec![("Inactive".to_string(), 0), ("Active".to_string(), 1)],
    })
    .unwrap();
    ws.upsert_value_object(
        "TemporaryPayload".to_string(),
        vec![scalar_field("count", 1, ScalarType::Int32)],
    )
    .unwrap();
    let saved = ws.validate_and_save(&dir, "tables.proto").unwrap();
    assert!(saved.find_enum("TemporaryMode").is_some());
    assert!(
        saved
            .value_objects
            .iter()
            .any(|object| object.name == "TemporaryPayload")
    );

    ws.delete_enum("TemporaryMode").unwrap();
    ws.delete_value_object("TemporaryPayload").unwrap();
    let deleted = ws.validate_and_save(&dir, "tables.proto").unwrap();
    assert!(deleted.find_enum("TemporaryMode").is_none());
    assert!(
        !deleted
            .value_objects
            .iter()
            .any(|object| object.name == "TemporaryPayload")
    );
    let reloaded = SchemaCatalog::load(&dir, "tables.proto").unwrap();
    assert!(reloaded.find_enum("TemporaryMode").is_none());
    assert!(
        !reloaded
            .value_objects
            .iter()
            .any(|object| object.name == "TemporaryPayload")
    );

    // Quality / BuffType 与 Item.ItemEnum 正被配置表使用，删除后在编译校验阶段拒绝。
    for used in ["Quality", "BuffType", "Item.ItemEnum"] {
        let mut invalid = ProtoWorkspace::from_catalog(&reloaded);
        let err = invalid.delete_enum(used).unwrap_err();
        assert!(err.to_string().contains("仍被字段引用"), "got {err:#}");
    }
    let mut invalid_object = ProtoWorkspace::from_catalog(&reloaded);
    let err = invalid_object.delete_value_object("Reward").unwrap_err();
    assert!(err.to_string().contains("仍被字段引用"), "got {err:#}");
    let _ = std::fs::remove_dir_all(&dir);
}

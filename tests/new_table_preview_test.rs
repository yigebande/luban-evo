use std::path::Path;

use luban_evo::proto_writer::{
    EditableField, EditableFieldType, EditableTable, ProtoWorkspace, render_new_table_preview,
};
use luban_evo::schema::{ExportTarget, ScalarType, SchemaCatalog};
use luban_evo::ui::new_table::preview_code_canvas_size;

#[test]
fn preview_matches_the_generated_proto_for_the_new_table() {
    let catalog = SchemaCatalog::load(Path::new("protobuf"), "tables.proto").unwrap();
    let mut workspace = ProtoWorkspace::from_catalog(&catalog);
    let table = EditableTable {
        name: "PreviewProbeTable".to_string(),
        desc: "预览专用表".to_string(),
        folder: "测试/预览".to_string(),
        order: None,
        list_field_name: "previewProbes".to_string(),
        row_message_name: "PreviewProbe".to_string(),
    };
    let fields = vec![
        EditableField {
            name: "id".to_string(),
            number: 1,
            primary_key: true,
            auto_increment: true,
            auto_increment_start: Some(10),
            index: false,
            export: ExportTarget::Both,
            desc: "主键 ID".to_string(),
            field_type: EditableFieldType::Scalar(ScalarType::Int32),
        },
        EditableField {
            name: "title".to_string(),
            number: 2,
            primary_key: false,
            auto_increment: false,
            auto_increment_start: None,
            index: true,
            export: ExportTarget::Client,
            desc: "显示名称".to_string(),
            field_type: EditableFieldType::Scalar(ScalarType::String),
        },
    ];

    let preview = render_new_table_preview(&table, &fields);
    let (message_preview, table_preview) = preview.split_once("\n\n").unwrap();

    workspace.add_table(table.clone(), fields.clone()).unwrap();
    let game_config = workspace.render_game_config_proto();
    let tables = workspace.render_tables_proto();

    assert!(message_preview.contains("message PreviewProbe {"));
    assert!(message_preview.contains("auto_increment_start: 10"));
    assert!(message_preview.contains("export: \"c\""));
    assert!(table_preview.contains("option (luban_evo.table)"));
    assert!(table_preview.contains("desc: \"预览专用表\""));
    assert!(table_preview.contains("repeated PreviewProbe previewProbes = 1;"));
    assert!(game_config.ends_with(&format!("{message_preview}\n")));
    assert!(tables.ends_with(table_preview));
}

#[test]
fn preview_canvas_reports_real_horizontal_and_vertical_scroll_ranges() {
    let short = preview_code_canvas_size("message A {}\n");
    let wide = preview_code_canvas_size(&format!("message A {{ {} }}\n", "x".repeat(160)));
    let tall = preview_code_canvas_size(&"field = 1;\n".repeat(48));

    assert!(wide.0 > short.0, "最长行必须撑开横向内容宽度");
    assert!(tall.1 > 684., "大量字段必须超过默认代码视口高度");
}

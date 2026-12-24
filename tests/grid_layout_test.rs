use std::collections::BTreeMap;

use luban_evo::schema::{ExportTarget, ScalarType};
use luban_evo::storage::LeafKind;
use luban_evo::ui::grid_layout::{
    ColumnAlign, ColumnStyle, MAX_COLUMN_WIDTH, MIN_NEW_TABLE_LEFT_WIDTH,
    MIN_NEW_TABLE_PREVIEW_WIDTH, NEW_TABLE_SPLIT_HANDLE_WIDTH, auto_fit_width,
    default_column_align, resolve_new_table_split, sync_column_styles,
};
use luban_evo::ui::table_view::{GridColumn, GridKind};
use serde_json::json;

fn column(name: &str, kind: GridKind) -> GridColumn {
    GridColumn {
        col_name: name.to_string(),
        path: vec![name.to_string()],
        label: name.to_string(),
        kind,
        primary_key: false,
        export: ExportTarget::Both,
        desc: String::new(),
        sortable: true,
    }
}

#[test]
fn numeric_defaults_right_and_alignment_cycles_through_three_states() {
    let id = column("id", GridKind::Leaf(LeafKind::Scalar(ScalarType::Int32)));
    let name = column("name", GridKind::Leaf(LeafKind::Scalar(ScalarType::String)));
    assert_eq!(default_column_align(&id), ColumnAlign::Right);
    assert_eq!(default_column_align(&name), ColumnAlign::Left);
    assert_eq!(ColumnAlign::Left.next(), ColumnAlign::Center);
    assert_eq!(ColumnAlign::Center.next(), ColumnAlign::Right);
    assert_eq!(ColumnAlign::Right.next(), ColumnAlign::Left);
}

#[test]
fn text_width_caps_at_thirty_characters_while_short_text_stays_compact() {
    let name = column("name", GridKind::Leaf(LeafKind::Scalar(ScalarType::String)));
    let names = BTreeMap::new();
    let short = auto_fit_width(&name, &[json!({ "name": "短文本" })], &names);
    let long = auto_fit_width(&name, &[json!({ "name": "长".repeat(80) })], &names);
    let exact_limit = auto_fit_width(&name, &[json!({ "name": "字".repeat(30) })], &names);
    assert_eq!(long, exact_limit);
    assert!(long > short);
    assert!(long <= MAX_COLUMN_WIDTH);
}

#[test]
fn sync_creates_missing_styles_and_prunes_removed_columns() {
    let id = column("id", GridKind::Leaf(LeafKind::Scalar(ScalarType::Int32)));
    let name = column("name", GridKind::Leaf(LeafKind::Scalar(ScalarType::String)));
    let rows = vec![json!({ "id": 42, "name": "金币" })];
    let mut styles = BTreeMap::from([(
        "obsolete".to_string(),
        ColumnStyle {
            width: 120.,
            align: ColumnAlign::Center,
        },
    )]);
    sync_column_styles(&mut styles, &[id, name], &rows, &BTreeMap::new());
    assert!(!styles.contains_key("obsolete"));
    assert_eq!(styles.len(), 2);
    styles.get_mut("name").unwrap().width = 300.;
    sync_column_styles(
        &mut styles,
        &[column(
            "name",
            GridKind::Leaf(LeafKind::Scalar(ScalarType::String)),
        )],
        &rows,
        &BTreeMap::new(),
    );
    assert_eq!(styles.get("name").unwrap().width, 300.);
    assert_eq!(styles.len(), 1);
}

#[test]
fn new_table_split_preserves_requested_width_and_minimum_preview_space() {
    let (default_left, default_preview) = resolve_new_table_split(1200., None);
    assert_eq!(
        default_left + default_preview + NEW_TABLE_SPLIT_HANDLE_WIDTH,
        1200.
    );
    assert!(default_left > default_preview);

    let (left, preview) = resolve_new_table_split(1200., Some(800.));
    assert_eq!((left, preview), (800., 392.));

    let (left, preview) = resolve_new_table_split(800., Some(1000.));
    assert_eq!(left + preview + NEW_TABLE_SPLIT_HANDLE_WIDTH, 800.);
    assert!(preview >= MIN_NEW_TABLE_PREVIEW_WIDTH);
    assert!(left >= MIN_NEW_TABLE_LEFT_WIDTH);
}

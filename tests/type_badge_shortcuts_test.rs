//! 回归：类型徽标在默认网格表头与表结构页中完整显示，且应用级快捷键在没有焦点节点时仍生效。

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::base::Root;
use gpui_kit::component::input::InputState;
use gpui_kit::test::{TestEventExt, TestWindowExt};
use gpui_kit::{AppContext, Entity, Subscription, TestAppContext, WindowHandle, font, px, size};
use luban_evo::schema::SchemaCatalog;
use luban_evo::ui::EditorConfig;
use luban_evo::ui::app::{LubanEvoApp, palette};
use luban_evo::ui::components::{CODE_FONT, set_active_palette, sync_gpui_theme};
use luban_evo::ui::grid_layout::auto_fit_width;
use luban_evo::ui::install_global_shortcuts;
use luban_evo::ui::table_view::build_grid_columns;
use luban_evo::ui::type_badge::{TYPE_BADGE_FONT_SIZE, TYPE_BADGE_HEIGHT, TYPE_BADGE_PADDING_X};

static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

struct IsolatedWorkspace {
    root: PathBuf,
    config: EditorConfig,
}

impl IsolatedWorkspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "luban-evo-type-badge-ui-{}-{}",
            std::process::id(),
            NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let protobuf = root.join("protobuf");
        copy_dir_all(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("protobuf"),
            &protobuf,
        )
        .expect("copy isolated protobuf fixture");
        let config = EditorConfig {
            proto_dir: protobuf,
            tables_proto: "tables.proto".to_string(),
            db_path: root.join("config.db"),
        };
        Self { root, config }
    }
}

impl Drop for IsolatedWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_dir_all(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn open_harness(
    cx: &mut TestAppContext,
    workspace: &IsolatedWorkspace,
    table: &str,
) -> (WindowHandle<Root>, Entity<LubanEvoApp>, Subscription) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let palette = palette(false);
        set_active_palette(palette);
        sync_gpui_theme(false, &palette, cx);
    });

    let config = workspace.config.clone();
    let table = table.to_string();
    let mut app_entity = None;
    let mut shortcut_subscription = None;
    let window = cx.open_window(size(px(1480.), px(920.)), |window, cx| {
        let sidebar_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选表 / 目录"));
        let quick_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选当前表…"));
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索主键 ID / 名称"));
        let app = cx.new(|cx| {
            LubanEvoApp::new(
                cx,
                config,
                Some(table),
                sidebar_filter_input,
                quick_filter_input,
                search_input,
            )
            .expect("build isolated LubanEvoApp")
        });
        shortcut_subscription = Some(install_global_shortcuts(&app, cx));
        app_entity = Some(app.clone());
        Root::new(app, window, cx)
    });
    (
        window,
        app_entity.expect("app entity built with window"),
        shortcut_subscription.expect("global shortcut interceptor installed"),
    )
}

fn assert_badge_fits_label(window: &gpui_kit::Window, element_id: &str, label: &str) {
    let bounds = window.find(element_id.to_string()).bounds();
    let mut measured_font = font(CODE_FONT);
    measured_font.weight = gpui_kit::FontWeight::MEDIUM;
    let run = gpui_kit::TextRun {
        len: label.len(),
        font: measured_font,
        ..Default::default()
    };
    let text_width = window
        .text_system()
        .layout_line(label, px(TYPE_BADGE_FONT_SIZE), &[run], None)
        .width;
    let required_width = text_width + px(TYPE_BADGE_PADDING_X * 2.);
    assert!(
        bounds.size.width + px(1.) >= required_width,
        "{element_id} 的徽标宽度 {:?} 不足以完整显示 {label:?}（至少需要 {:?}）",
        bounds.size.width,
        required_width
    );
    assert!(
        (bounds.size.height - px(TYPE_BADGE_HEIGHT)).abs() <= px(1.),
        "{element_id} 应使用统一的 {TYPE_BADGE_HEIGHT}px 徽标高度，实际 {:?}",
        bounds.size.height
    );
}

#[gpui_kit::test]
fn reference_columns_fit_type_badges_in_default_grid_and_schema_rows(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app, _shortcut) = open_harness(cx, &workspace, "ToolTable");
    let catalog = SchemaCatalog::load(&workspace.config.proto_dir, "tables.proto").unwrap();
    let table = catalog.find_table("ToolTable").unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for col in build_grid_columns(table) {
            let label = col.type_label();
            let badge_id = format!("grid-type-{}", col.col_name);
            assert_badge_fits_label(window, &badge_id, &label);
            let badge = window.find(badge_id.clone()).bounds();
            let export = window.find(format!("export-{}", col.col_name)).bounds();
            assert!(
                badge.right() <= export.left() + px(1.),
                "{} 的类型徽标不得被导出端控件挤压：badge.right={:?}, export.left={:?}",
                col.col_name,
                badge.right(),
                export.left()
            );
        }

        // 表结构草稿页复用 editable_type_badge；引用字段的完整说明（含 WHERE）也必须完整放入徽标。
        window.click("table-structure", cx);
        window.render_frame(cx);
        for (idx, field) in table.fields.iter().enumerate() {
            let label = luban_evo::ui::field_form::describe_schema_type(&field.kind);
            let badge_id = format!("schema-field-type-{idx}");
            assert_badge_fits_label(window, &badge_id, &label);
        }
    })
    .expect("window remains open");

    // 自然宽度必须同时覆盖两行表头（字段名 + 类型徽标 + 导出胶囊），
    // 不能只按当前单元格内容估算。
    for col in build_grid_columns(table) {
        let natural = auto_fit_width(&col, &[], &Default::default());
        let mut measured_type_chars = 0usize;
        for ch in col.type_label().chars() {
            measured_type_chars += if ch.is_ascii() { 1 } else { 2 };
        }
        let conservative_type_width = measured_type_chars as f32 * 5.6 + TYPE_BADGE_PADDING_X * 2.;
        assert!(
            natural >= conservative_type_width,
            "{} 的默认列宽 {natural}px 未纳入类型徽标宽度 {conservative_type_width}px",
            col.col_name
        );
    }
}

#[gpui_kit::test]
fn global_shortcuts_work_without_focus_and_keep_text_input_alive(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app, _shortcut) = open_harness(cx, &workspace, "ItemTable");
    let observed_keys = Rc::new(RefCell::new(Vec::<String>::new()));
    let observed_for_callback = observed_keys.clone();
    let _observer = cx.update(|cx| {
        cx.observe_keystrokes(move |event, _, _| {
            observed_for_callback
                .borrow_mut()
                .push(event.keystroke.key.clone());
        })
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // 模拟窗口刚打开或点击非焦点区域后没有任何焦点节点的情况。
        window.blur(cx);
        window.render_frame(cx);
        assert!(window.try_find("search-card").is_none());

        window.key_down("ctrl-k", false, cx);
        assert!(
            window.try_find("search-card").is_some(),
            "无焦点节点时 Ctrl+K 仍必须打开全局搜索"
        );

        // 搜索框处于 Input 焦点时，普通字符不能被全局拦截器吞掉：观察者只会在
        // interceptor 未消费该 keystroke 时收到事件。
        window.input("2001", cx);
        let observed = observed_keys.borrow();
        for key in ["2", "0", "1"] {
            assert!(
                observed.iter().any(|item| item == key),
                "普通输入字符 {key:?} 不应被全局快捷键拦截器吞掉，实际观察 {observed:?}"
            );
        }
        drop(observed);

        window.key_down("escape", false, cx);
        assert!(
            window.try_find("search-card").is_none(),
            "Escape 应关闭全局搜索浮层"
        );

        // 打开新建表标签后，文字必须照常进入自动聚焦的输入框；
        // 同时全局 Ctrl+K 仍应在输入框持有焦点时可用。
        window.click("tab-new-table", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("new-table-metadata-table").focused(),
            Some(true),
            "新建表标签应聚焦表名输入框"
        );
        window.input("EquipmentTable", cx);
        assert_eq!(
            window.find("new-table-metadata-table").value(),
            Some("EquipmentTable"),
            "输入框聚焦时普通字符必须完整进入输入框"
        );
        let observed_before_undo = observed_keys.borrow().len();
        window.key_down("ctrl-z", false, cx);
        assert!(
            observed_keys
                .borrow()
                .iter()
                .skip(observed_before_undo)
                .any(|key| key == "z"),
            "输入框聚焦时 Ctrl+Z 应作为文本撤销交给输入框，而不是被行级撤销拦截"
        );
        window.key_down("ctrl-k", false, cx);
        assert!(
            window.try_find("search-card").is_some(),
            "文本输入框聚焦时 Ctrl+K 仍必须打开全局搜索"
        );
        window.key_down("escape", false, cx);
        assert!(window.try_find("search-card").is_none());

        window.key_down("f1", false, cx);
        assert!(
            window.try_find("dialog-help").is_some(),
            "无焦点节点时 F1 仍必须打开帮助"
        );
        window.key_down("escape", false, cx);
        assert!(
            window.try_find("dialog-help").is_none(),
            "Escape 应关闭帮助弹窗"
        );
    })
    .expect("window remains open");
}

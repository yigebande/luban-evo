use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::base::Root;
use gpui_kit::component::input::InputState;
use gpui_kit::test::{TestEventExt, TestWindowExt};
use gpui_kit::{AppContext, Entity, MouseButton, TestAppContext, WindowHandle, point, px, size};
use luban_evo::ui::EditorConfig;
use luban_evo::ui::app::{LubanEvoApp, palette};
use luban_evo::ui::components::{set_active_palette, sync_gpui_theme};

static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

struct IsolatedWorkspace {
    root: PathBuf,
    config: EditorConfig,
}

impl IsolatedWorkspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "luban-evo-new-table-ui-{}-{}",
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

fn open_new_table_harness(
    cx: &mut TestAppContext,
    workspace: &IsolatedWorkspace,
) -> (WindowHandle<Root>, Entity<LubanEvoApp>) {
    open_new_table_harness_with_size(cx, workspace, 1100., 680.)
}

fn open_new_table_harness_with_size(
    cx: &mut TestAppContext,
    workspace: &IsolatedWorkspace,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<LubanEvoApp>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let palette = palette(false);
        set_active_palette(palette);
        sync_gpui_theme(false, &palette, cx);
    });

    let config = workspace.config.clone();
    let mut app_entity = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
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
                None,
                sidebar_filter_input,
                quick_filter_input,
                search_input,
            )
            .expect("build isolated LubanEvoApp")
        });
        app_entity = Some(app.clone());
        Root::new(app, window, cx)
    });
    (window, app_entity.expect("app entity built with window"))
}

fn open_new_table_tab(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("tab-new-table", cx);
        window.render_frame(cx);
    })
    .expect("window remains open");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn metadata_inputs_can_refocus_and_type_after_clicking_card_blank(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app) = open_new_table_harness(cx, &workspace);
    open_new_table_tab(cx, window);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let table_input = window.find("new-table-metadata-table");
        assert_eq!(
            table_input.focused(),
            Some(true),
            "打开新表标签时应自动聚焦表名输入框"
        );

        let panel = window.find("new-table-metadata-panel").bounds();
        let blank = point(panel.left() + px(4.), panel.top() + px(4.));
        window.pointer_move(blank, None, cx);
        window.pointer_down(blank, MouseButton::Left, cx);
        window.pointer_up(blank, MouseButton::Left, cx);
        assert_eq!(
            window.find("new-table-metadata-table").focused(),
            Some(false),
            "点击基础信息卡片空白后应移除输入框焦点"
        );

        window.click("new-table-metadata-row", cx);
        let row_input = window.find("new-table-metadata-row");
        assert_eq!(
            row_input.focused(),
            Some(true),
            "失焦后再点行结构名输入框必须重新获得焦点"
        );
        window.input("EquipmentRow", cx);
        assert_eq!(
            window.find("new-table-metadata-row").value(),
            Some("EquipmentRow"),
            "重新聚焦后输入内容应写入行结构名输入框"
        );

        let panel = window.find("new-table-metadata-panel").bounds();
        let blank = point(panel.left() + px(4.), panel.top() + px(4.));
        window.pointer_move(blank, None, cx);
        window.pointer_down(blank, MouseButton::Left, cx);
        window.pointer_up(blank, MouseButton::Left, cx);
        window.click("new-table-metadata-list", cx);
        assert_eq!(
            window.find("new-table-metadata-list").focused(),
            Some(true),
            "再次点击卡片空白后，其他元数据输入框仍可重新聚焦"
        );
        window.input("equipments", cx);
        assert_eq!(
            window.find("new-table-metadata-list").value(),
            Some("equipments")
        );
    })
    .expect("window remains open");
}

#[gpui_kit::test]
fn preview_scrollbar_survives_hold_then_hides_two_seconds_after_release(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app) = open_new_table_harness(cx, &workspace);
    open_new_table_tab(cx, window);

    let thumb = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let pane = window.find("new-table-tab-proto-pane").bounds();
            let thumb = point(pane.left() + px(24.), pane.bottom() - px(8.));
            window.pointer_move(thumb, None, cx);
            thumb
        })
        .expect("window remains open");

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("new-table-tab-hscroll-hotzone").is_none(),
            "初始滚动条应处于可见态"
        );
        window.pointer_down(thumb, MouseButton::Left, cx);
    })
    .expect("window remains open");

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("new-table-tab-hscroll-hotzone").is_none(),
            "按住滚动条超过两秒时，自动隐藏计时器不得卸载滚动条"
        );
        window.pointer_up(thumb, MouseButton::Left, cx);
    })
    .expect("window remains open");

    cx.executor().advance_clock(Duration::from_millis(1500));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("new-table-tab-hscroll-hotzone").is_none(),
            "松手后尚未满两秒，滚动条仍应可见"
        );
    })
    .expect("window remains open");

    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("new-table-tab-hscroll-hotzone").visible(),
            "松手满两秒后应隐藏滚动条并恢复边槽热区"
        );
        window.click("new-table-tab-hscroll-hotzone", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("new-table-tab-hscroll-hotzone").is_none(),
            "点击隐藏后的边槽应重新显示滚动条"
        );
    })
    .expect("window remains open");
}

#[gpui_kit::test]
fn default_width_new_table_simplifies_only_the_row_that_does_not_fit(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app) = open_new_table_harness(cx, &workspace);
    open_new_table_tab(cx, window);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("schema-field-summary-0").is_some(),
            "1100px 窗口下短字段 id 的完整摘要仍放得下，不应跟着长字段一起简化"
        );
        assert!(
            window.find("schema-field-name-0").bounds().size.height <= px(20.),
            "短字段名保持单行"
        );

        window.click("new-table-add-field-action", cx);
        window.render_frame(cx);
        window.input("very_long_field_name_that_should_be_ellipsized", cx);
        window.render_frame(cx);
        window.click("add-field-save-action", cx);
        window.render_frame(cx);

        let panel = window.find("schema-fields-panel").bounds();
        assert!(
            window.try_find("schema-field-summary-0").is_some(),
            "超长字段所在行被简化时，其他能放下的行必须继续显示完整摘要"
        );
        let short_name = window.find("schema-field-name-0").bounds();
        let short_type = window.find("schema-field-type-0").bounds();
        assert!(
            (short_name.top() - short_type.top()).abs() <= px(4.),
            "短字段的完整摘要必须保持在同一行，不能因字体宽度误差而折行"
        );
        assert!(
            window.try_find("schema-field-summary-1").is_none(),
            "只有放不下的超长字段行降级为仅字段名"
        );
        let long_name = window.find("schema-field-name-1").bounds();
        let content_max = panel.size.width - px(100. + 56.);
        assert!(
            long_name.size.width <= content_max + px(1.),
            "超长字段名必须被约束在名称列可用宽度内，实际 {:?}，上限 {:?}",
            long_name.size.width,
            content_max
        );
        assert!(
            long_name.size.width > px(180.),
            "操作列收缩后应为长字段名释放足够宽度"
        );
        assert!(
            long_name.size.height <= px(20.),
            "超长字段名保持单行，由省略号截断而不是换行撑乱行高"
        );
        assert!(long_name.right() <= panel.right() - px(80.) + px(1.));
    })
    .expect("window remains open");
}

#[gpui_kit::test]
fn minimum_width_keeps_short_row_full_and_ellipsizes_only_the_long_row(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app) = open_new_table_harness(cx, &workspace);
    open_new_table_tab(cx, window);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let handle = window.find("new-table-split-handle").bounds();
        let start = point(handle.left() + px(4.), handle.top() + px(120.));
        let destination = point(start.x - px(240.), start.y);
        window.pointer_move(start, None, cx);
        window.pointer_down(start, MouseButton::Left, cx);
        window.pointer_move(destination, Some(MouseButton::Left), cx);
        window.pointer_up(destination, MouseButton::Left, cx);
        window.render_frame(cx);

        let panel = window.find("schema-fields-panel").bounds();
        assert!(
            panel.size.width <= px(365.),
            "把分栏拖到最左后字段面板应缩到最小宽度"
        );
        assert!(
            window.try_find("schema-field-summary-0").is_some(),
            "删除箭头、编号与导出文字后，短字段在最小宽度仍可保留完整摘要"
        );
        assert!(window.find("schema-field-name-0").bounds().size.height <= px(20.));

        window.click("new-table-add-field-action", cx);
        window.render_frame(cx);
        window.input("very_long_field_name_that_should_be_ellipsized", cx);
        window.render_frame(cx);
        window.click("add-field-save-action", cx);
        window.render_frame(cx);

        let panel = window.find("schema-fields-panel").bounds();
        assert!(window.try_find("schema-field-summary-1").is_none());
        let long_name = window.find("schema-field-name-1").bounds();
        let content_max = panel.size.width - px(100. + 56.);
        assert!(
            long_name.size.width <= content_max + px(1.),
            "超长字段名必须被约束在名称列可用宽度内，实际 {:?}，上限 {:?}",
            long_name.size.width,
            content_max
        );
        assert!(
            long_name.size.width > px(100.),
            "极窄行也应给字段名保留基本可读宽度"
        );
        assert!(long_name.size.height <= px(20.));
        assert!(long_name.right() <= panel.right() - px(80.) + px(1.));
    })
    .expect("window remains open");
}

#[gpui_kit::test]
fn wide_new_table_field_row_keeps_full_metadata(cx: &mut TestAppContext) {
    let workspace = IsolatedWorkspace::new();
    let (window, _app) = open_new_table_harness_with_size(cx, &workspace, 1480., 920.);
    open_new_table_tab(cx, window);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let panel = window.find("schema-fields-panel").bounds();
        assert!(
            panel.size.width >= px(620.),
            "默认 1480px 窗口应保留完整字段行布局"
        );
        assert!(
            window.try_find("schema-field-summary-0").is_some(),
            "宽屏下继续显示字段类型与约束徽标"
        );
        assert!(window.find("schema-field-name-0").bounds().size.height <= px(20.));
    })
    .expect("window remains open");
}

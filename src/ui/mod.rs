//! luban-evo 可视化多维配置表编辑器 —— Rust GPUI 实现。
//!
//! 入口：`luban-evo ui [--table <TableName>]`。
//! 视觉与交互遵循 `.agents/skills/wugan-design/SKILL.md` 的五原则：Zed 式层级（菜单栏 / 活动栏 /
//! 资源管理器 / 标签页 / 编辑器画布 / 检查器 / 状态栏）与 DBX 式高密度数据网格。

pub mod app;
pub mod commands;
pub mod components;
pub mod dialog;
pub mod field_form;
pub mod filter_builder;
pub mod folder_actions;
pub mod grid_context;
pub mod grid_layout;
pub mod grid_ops;
pub mod inspector;
pub mod item_editor;
pub mod menus;
pub mod new_table;
pub mod overlays;
pub mod schema_editor;
pub mod table_actions;
pub mod table_view;
pub mod tabs;
pub mod views;

use std::path::PathBuf;

use gpui_kit::component::input::InputState;
use gpui_kit::*;

use app::LubanEvoApp;

#[derive(Debug, Clone)]
pub struct EditorConfig {
    pub proto_dir: PathBuf,
    pub tables_proto: String,
    pub db_path: PathBuf,
}

/// 启动原生 GPUI 桌面窗口。
pub fn run_editor(config: EditorConfig, initial_table: Option<String>) -> anyhow::Result<()> {
    // 启动前快速失败：schema 或 SQLite 不可用时就给出清晰错误，而不是打开空窗口。
    let catalog = crate::schema::SchemaCatalog::load(&config.proto_dir, &config.tables_proto)?;
    let _ = crate::storage::ConfigDb::open(&config.db_path)?;
    drop(catalog);

    let payload = std::rc::Rc::new(std::cell::RefCell::new(Some((config, initial_table))));

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let initial_palette = app::palette(false);
            components::set_active_palette(initial_palette);
            components::sync_gpui_theme(false, &initial_palette, cx);

            let Some((config, initial_table)) = payload.borrow_mut().take() else {
                return;
            };
            // 最小尺寸不高于可见桌面区域；小屏（1280×720 / 1366×768）也可正常使用。
            let min_window_size = cx
                .primary_display()
                .map(|display| {
                    let visible = display.visible_bounds().size;
                    size(px(1100.).min(visible.width), px(680.).min(visible.height))
                })
                .unwrap_or_else(|| size(px(1100.), px(680.)));
            let bounds = Bounds::centered(None, size(px(1480.), px(920.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // 保证菜单栏、网格与 860px 字段弹窗可用；双面板窄于约 1426 logical 时
                // 仍允许水平滚动（可折叠侧栏 / 抽屉）。
                window_min_size: Some(min_window_size),
                titlebar: Some(TitlebarOptions {
                    title: Some("luban-evo · 多维配置表".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let task = gpui_kit::open_window(options, cx, move |window, cx| {
                let sidebar_filter_input =
                    cx.new(|cx| InputState::new(window, cx).placeholder("筛选表 / 目录"));
                let quick_filter_input =
                    cx.new(|cx| InputState::new(window, cx).placeholder("筛选当前表…"));
                let search_input =
                    cx.new(|cx| InputState::new(window, cx).placeholder("搜索主键 ID / 名称"));
                cx.new(|cx| {
                    match LubanEvoApp::new(
                        cx,
                        config,
                        initial_table,
                        sidebar_filter_input,
                        quick_filter_input,
                        search_input,
                    ) {
                        Ok(app) => app,
                        Err(err) => {
                            eprintln!("luban-evo 初始化失败：{err:#}");
                            std::process::exit(1);
                        }
                    }
                })
            });
            task.detach_and_log_err(cx);
            cx.activate(true);
        });

    Ok(())
}

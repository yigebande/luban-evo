//! luban-evo 的可视化多维配置表编辑器（Rust + egui/eframe 即时模式 GPU 渲染）。
//!
//! 入口：`luban-evo ui [--table <TableName>]`。
//! 设计遵循 `.agents/skills/wugan-design/SKILL.md` 的“无感设计”五原则：
//! - 体力：纯键盘 Ctrl+K 全局搜索、表头一点即排序、双击就地编辑；
//! - 身份：外键显示 `#id 名称`、枚举显示枚举名胶囊、引用条件提前过滤候选项；
//! - 思考：目录定位、面包屑、反向引用跳转、对象/枚举先定义后复用；
//! - 使用：写入前实时校验，保存失败自动回滚，导出端一眼可见并可下拉修改；
//! - 皮肤：暖纸白 / 暗石板两套低噪音配色，细线分隔、克制反馈。

pub mod app;
pub mod dialogs;
pub mod field_form;
pub mod filter_builder;
pub mod inspector;
pub mod search;
pub mod sidebar;
pub mod studio;
pub mod table_view;
pub mod theme;

use std::path::PathBuf;

use anyhow::Context;

#[derive(Debug, Clone)]
pub struct EditorConfig {
    pub proto_dir: PathBuf,
    pub tables_proto: String,
    pub db_path: PathBuf,
}

/// 启动原生桌面编辑器窗口（egui + eframe，默认使用系统 GPU 渲染）。
pub fn run_editor(config: EditorConfig, initial_table: Option<String>) -> anyhow::Result<()> {
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("luban-evo · 多维配置表")
        .with_inner_size([1480.0, 920.0])
        .with_min_inner_size([1120.0, 700.0]);
    viewport = viewport.with_app_id("luban-evo");

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "luban-evo",
        options,
        Box::new(move |cc| {
            let app = app::LubanEvoApp::new(cc, config, initial_table).map_err(|err| {
                let boxed: Box<dyn std::error::Error + Send + Sync> =
                    format!("初始化可视化编辑器失败: {err:#}").into();
                boxed
            })?;
            Ok(Box::new(app))
        }),
    )
    .map_err(|err| anyhow::anyhow!("启动可视化编辑器失败: {err}"))
    .context("luban-evo ui 退出异常")?;
    Ok(())
}

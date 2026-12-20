use std::collections::{BTreeMap, HashSet};

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, Ui,
};

use crate::schema::SchemaCatalog;

use super::theme::{Palette, pill_badge};

#[derive(Debug, Default)]
pub struct SidebarState {
    pub visible: bool,
    pub filter_text: String,
    /// 当前展开的目录完整路径集合（如 "核心", "核心/道具"）
    pub expanded_folders: HashSet<String>,
    /// 触发一次定位并滚动到当前打开的表
    pub pending_locate_table: Option<String>,
    /// 刚定位到的表名，用于给一次极克制的视觉脉冲提示
    pub highlight_table_frames: Option<(String, u8)>,
    initialized: bool,
}

impl SidebarState {
    pub fn new() -> Self {
        Self {
            visible: true,
            ..Self::default()
        }
    }

    pub fn ensure_initialized(&mut self, catalog: &SchemaCatalog) {
        if !self.initialized {
            self.expand_all(catalog);
            self.initialized = true;
        }
    }

    pub fn expand_all(&mut self, catalog: &SchemaCatalog) {
        for folder in catalog.all_folders() {
            self.expanded_folders.insert(folder);
        }
    }

    pub fn collapse_all(&mut self) {
        self.expanded_folders.clear();
    }

    /// 定位指定表：自动展开其所有祖先目录，并滚动高亮至视野中心
    pub fn locate_table(&mut self, catalog: &SchemaCatalog, table_name: &str) {
        if let Some(tbl) = catalog.find_table(table_name) {
            let mut cur = String::new();
            for seg in tbl.folder_segments() {
                if !cur.is_empty() {
                    cur.push('/');
                }
                cur.push_str(seg);
                self.expanded_folders.insert(cur.clone());
            }
            self.pending_locate_table = Some(table_name.to_string());
            self.highlight_table_frames = Some((table_name.to_string(), 24));
        }
    }
}

pub enum SidebarAction {
    SelectTable(String),
    OpenNewTable,
    OpenObjectStudio,
    EditTableMeta(String),
}

#[derive(Default)]
struct FolderNode {
    children: BTreeMap<String, FolderNode>,
    tables: Vec<String>,
}

impl FolderNode {
    fn insert_table(&mut self, segments: &[&str], table_name: String) {
        if let Some((first, rest)) = segments.split_first() {
            self.children
                .entry((*first).to_string())
                .or_default()
                .insert_table(rest, table_name);
        } else {
            self.tables.push(table_name);
        }
    }

    fn total_tables(&self) -> usize {
        self.tables.len()
            + self
                .children
                .values()
                .map(FolderNode::total_tables)
                .sum::<usize>()
    }
}

pub fn render_sidebar(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    row_counts: &BTreeMap<String, usize>,
    active_table: Option<&str>,
    object_studio_active: bool,
    state: &mut SidebarState,
) -> Option<SidebarAction> {
    state.ensure_initialized(catalog);
    let mut action: Option<SidebarAction> = None;

    if let Some((_, ref mut frames)) = state.highlight_table_frames {
        if *frames > 0 {
            *frames -= 1;
            ui.ctx().request_repaint();
        } else {
            state.highlight_table_frames = None;
        }
    }

    // 顶部库标题与配置表数量（品牌位于顶栏，不重复占用侧边栏的视觉重心）
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("配置表")
                .strong()
                .size(15.5)
                .color(palette.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            pill_badge(
                ui,
                &format!("{} 表", catalog.tables.len()),
                palette.bg_header,
                palette.text_muted,
            );
        });
    });

    ui.add_space(6.0);

    // 核心功能入口：对象/枚举库（先定义后使用）+ 新建表
    ui.horizontal(|ui| {
        let studio_btn = egui::Button::new(RichText::new("◇ 对象/枚举库").size(12.5).color(
            if object_studio_active {
                palette.accent_text
            } else {
                palette.text_primary
            },
        ))
        .fill(if object_studio_active {
            palette.accent_soft
        } else {
            palette.bg_canvas
        })
        .stroke(Stroke::new(
            1.0,
            if object_studio_active {
                palette.accent
            } else {
                palette.border_hairline
            },
        ));
        if ui
            .add_sized([124.0, 28.0], studio_btn)
            .on_hover_text("可视化定义可复用的 Object 树与枚举（先定义后使用）")
            .clicked()
        {
            action = Some(SidebarAction::OpenObjectStudio);
        }

        let new_btn = egui::Button::new(
            RichText::new("+ 新建表")
                .size(12.5)
                .color(palette.accent_text),
        )
        .fill(palette.accent_soft)
        .stroke(Stroke::new(1.0, palette.accent));
        if ui
            .add_sized([ui.available_width(), 28.0], new_btn)
            .on_hover_text("创建新配置表并写入 protobuf/*.proto")
            .clicked()
        {
            action = Some(SidebarAction::OpenNewTable);
        }
    });

    ui.add_space(8.0);

    // 侧边栏过滤框
    ui.horizontal(|ui| {
        let available = ui.available_width();
        let reserved = if state.filter_text.is_empty() {
            0.0
        } else {
            24.0
        };
        let _ = ui.add(
            egui::TextEdit::singleline(&mut state.filter_text)
                .desired_width((available - reserved).max(80.0))
                .hint_text("筛选表名、说明或目录..."),
        );
        if !state.filter_text.is_empty() && ui.small_button("×").clicked() {
            state.filter_text.clear();
        }
    });

    ui.add_space(4.0);

    // 目录操作栏：展开全部 / 收起全部 / 定位当前打开的表
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("配置表目录")
                .color(palette.text_muted)
                .size(11.5),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let can_locate = active_table.is_some();
            if ui
                .add_enabled(
                    can_locate,
                    egui::Button::new(RichText::new("◎ 定位").size(11.5)).frame(false),
                )
                .on_hover_text("定位并展开当前打开的配置表所在目录")
                .clicked()
                && let Some(active) = active_table
            {
                state.locate_table(catalog, active);
            }
            if ui
                .add(egui::Button::new(RichText::new("收起").size(11.5)).frame(false))
                .on_hover_text("收起所有目录")
                .clicked()
            {
                state.collapse_all();
            }
            if ui
                .add(egui::Button::new(RichText::new("展开").size(11.5)).frame(false))
                .on_hover_text("展开所有目录")
                .clicked()
            {
                state.expand_all(catalog);
            }
        });
    });

    ui.separator();

    // 构建目录树（应用过滤条件）
    let filter_lc = state.filter_text.trim().to_ascii_lowercase();
    let mut root = FolderNode::default();
    for tbl in &catalog.tables {
        if !filter_lc.is_empty() {
            let matched = tbl.name.to_ascii_lowercase().contains(&filter_lc)
                || tbl.desc.to_ascii_lowercase().contains(&filter_lc)
                || tbl.folder.to_ascii_lowercase().contains(&filter_lc);
            if !matched {
                continue;
            }
        }
        let segs = tbl.folder_segments();
        root.insert_table(&segs, tbl.name.clone());
    }

    let force_expand = !filter_lc.is_empty();

    egui::ScrollArea::vertical()
        .id_salt("sidebar_tree_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            render_folder_node(
                ui,
                palette,
                catalog,
                row_counts,
                active_table,
                object_studio_active,
                state,
                &root,
                "",
                0,
                force_expand,
                &mut action,
            );
            if root.total_tables() == 0 {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("无匹配的配置表")
                            .color(palette.text_muted)
                            .size(12.5),
                    );
                });
            }
        });

    // 消耗一次性的 pending_locate_table（已经在树渲染中完成滚动）
    state.pending_locate_table = None;

    action
}

#[allow(clippy::too_many_arguments)]
fn render_folder_node(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    row_counts: &BTreeMap<String, usize>,
    active_table: Option<&str>,
    object_studio_active: bool,
    state: &mut SidebarState,
    node: &FolderNode,
    path_prefix: &str,
    depth: usize,
    force_expand: bool,
    action: &mut Option<SidebarAction>,
) {
    // 1. 子目录
    for (folder_name, child) in &node.children {
        let full_path = if path_prefix.is_empty() {
            folder_name.clone()
        } else {
            format!("{path_prefix}/{folder_name}")
        };
        let is_expanded = force_expand || state.expanded_folders.contains(&full_path);

        let indent = (depth as f32) * 14.0;
        let row_resp = Frame::new()
            .fill(Color32::TRANSPARENT)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    let arrow = if is_expanded { "▾" } else { "▸" };
                    ui.label(RichText::new(arrow).color(palette.text_muted).size(12.0));
                    ui.label(
                        RichText::new(folder_name)
                            .color(palette.text_secondary)
                            .strong()
                            .size(12.5),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}", child.total_tables()))
                                .color(palette.text_muted)
                                .size(11.0),
                        );
                    });
                });
            })
            .response
            .interact(Sense::click());

        if row_resp.hovered() {
            ui.painter().rect_filled(
                row_resp.rect,
                CornerRadius::same(6),
                palette.bg_row_hover.gamma_multiply(0.55),
            );
        }

        if row_resp.clicked() && !force_expand {
            if is_expanded {
                state.expanded_folders.remove(&full_path);
            } else {
                state.expanded_folders.insert(full_path.clone());
            }
        }

        if is_expanded {
            render_folder_node(
                ui,
                palette,
                catalog,
                row_counts,
                active_table,
                object_studio_active,
                state,
                child,
                &full_path,
                depth + 1,
                force_expand,
                action,
            );
        }
    }

    // 2. 当前目录下的表
    let mut sorted_tables = node.tables.clone();
    sorted_tables.sort();

    for table_name in sorted_tables {
        let is_active = !object_studio_active && active_table == Some(table_name.as_str());
        let is_pulsing = state
            .highlight_table_frames
            .as_ref()
            .is_some_and(|(n, _)| n == &table_name);
        let indent = (depth as f32) * 14.0 + 12.0;
        let desc = catalog
            .find_table(&table_name)
            .map(|t| t.desc.as_str())
            .unwrap_or("");
        let count = row_counts.get(&table_name).copied().unwrap_or(0);

        let bg = if is_pulsing {
            palette.accent.gamma_multiply(0.22)
        } else if is_active {
            palette.accent_soft
        } else {
            Color32::TRANSPARENT
        };

        let frame_resp = Frame::new()
            .fill(bg)
            .stroke(if is_pulsing {
                Stroke::new(1.2, palette.accent)
            } else {
                Stroke::NONE
            })
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(6, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    ui.label(
                        RichText::new("▤")
                            .color(if is_active {
                                palette.accent
                            } else {
                                palette.text_muted
                            })
                            .size(12.0),
                    );
                    ui.label(
                        RichText::new(&table_name)
                            .color(if is_active {
                                palette.accent_text
                            } else {
                                palette.text_primary
                            })
                            .size(13.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{count}"))
                                .monospace()
                                .color(palette.text_muted)
                                .size(11.0),
                        );
                    });
                });
            })
            .response
            .interact(Sense::click());

        if state.pending_locate_table.as_deref() == Some(table_name.as_str()) {
            frame_resp.scroll_to_me(Some(Align::Center));
        }

        let hover_text = if desc.is_empty() {
            format!("{table_name} ({count} 行) — 右键可修改所在目录与说明")
        } else {
            format!("{table_name}：{desc} ({count} 行)\n右键可修改所在目录与说明")
        };
        let frame_resp = frame_resp.on_hover_text(hover_text);

        if frame_resp.clicked() {
            *action = Some(SidebarAction::SelectTable(table_name.clone()));
        }

        frame_resp.context_menu(|ui| {
            if ui.button("修改所在目录 / 说明...").clicked() {
                *action = Some(SidebarAction::EditTableMeta(table_name.clone()));
                ui.close();
            }
        });
    }
}

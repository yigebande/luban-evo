use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Id, Key, Margin, Modal, RichText, Sense, Stroke,
};

use crate::schema::SchemaCatalog;
use crate::storage::{ConfigDb, GlobalSearchHit};

use super::theme::Palette;

#[derive(Debug, Default)]
pub struct GlobalSearchState {
    pub open: bool,
    pub query: String,
    pub hits: Vec<GlobalSearchHit>,
    pub selected_idx: usize,
    pub needs_focus: bool,
    last_query: String,
}

impl GlobalSearchState {
    pub fn open_palette(&mut self) {
        self.open = true;
        self.needs_focus = true;
        self.selected_idx = 0;
        self.last_query.clear();
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// 渲染 Ctrl+K 全局搜索面板：按主键 ID 和 name 跨全表检索，结果严格仅展示主键 id 与 name
pub fn render_global_search(
    ctx: &egui::Context,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    state: &mut GlobalSearchState,
) -> Option<GlobalSearchHit> {
    if !state.open {
        return None;
    }

    let mut chosen: Option<GlobalSearchHit> = None;

    // 刷新搜索结果（仅当输入变化时）
    if state.query != state.last_query {
        state.last_query = state.query.clone();
        state.hits = if state.query.trim().is_empty() {
            Vec::new()
        } else {
            db.global_search(catalog, &state.query, 40)
                .unwrap_or_default()
        };
        state.selected_idx = 0;
    }

    // 键盘导航（体力无感：纯键盘上下回车直达）
    let mut press_enter = false;
    let mut press_esc = false;
    ctx.input(|i| {
        if i.key_pressed(Key::Escape) {
            press_esc = true;
        }
        if i.key_pressed(Key::ArrowDown) && !state.hits.is_empty() {
            state.selected_idx = (state.selected_idx + 1).min(state.hits.len() - 1);
        }
        if i.key_pressed(Key::ArrowUp) && state.selected_idx > 0 {
            state.selected_idx -= 1;
        }
        if i.key_pressed(Key::Enter) && !state.hits.is_empty() {
            press_enter = true;
        }
    });

    if press_esc {
        state.close();
        return None;
    }
    if press_enter && let Some(hit) = state.hits.get(state.selected_idx).cloned() {
        state.close();
        return Some(hit);
    }

    let modal_frame = Frame::new()
        .fill(palette.bg_canvas)
        .stroke(Stroke::new(1.0, palette.border_strong))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
        .shadow(egui::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(if palette.dark { 140 } else { 42 }),
        });

    let resp = Modal::new(Id::unique("luban_evo_global_search"))
        .frame(modal_frame)
        .backdrop_color(Color32::from_black_alpha(if palette.dark {
            120
        } else {
            55
        }))
        .show(ctx, |ui| {
            ui.set_width(540.0);

            // 搜索框
            ui.horizontal(|ui| {
                ui.label(RichText::new("⌘").color(palette.accent).size(16.0));
                let input = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .desired_width(470.0)
                        .frame(egui::Frame::NONE)
                        .font(egui::FontId::proportional(15.0))
                        .hint_text("输入主键 ID 或名称 (name) 全局搜索..."),
                );
                if state.needs_focus {
                    input.request_focus();
                    state.needs_focus = false;
                }
                if !state.query.is_empty() && ui.small_button("×").clicked() {
                    state.query.clear();
                    state.needs_focus = true;
                }
            });

            ui.add_space(4.0);
            ui.separator();

            // 列头提示（严格仅展示主键 id 与 name）
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("主键 ID")
                        .color(palette.text_muted)
                        .size(11.5),
                );
                ui.add_space(56.0);
                ui.label(
                    RichText::new("名称 (name)")
                        .color(palette.text_muted)
                        .size(11.5),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("↑↓ 选择 · Enter 跳转 · Esc 关闭")
                            .color(palette.text_muted)
                            .size(11.0),
                    );
                });
            });
            ui.add_space(4.0);

            if state.query.trim().is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(
                            "输入任意主键 ID（如 2001、3001）或名称关键词（如 矿镐、金币）",
                        )
                        .color(palette.text_muted)
                        .size(12.5),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("基于 SQLite 主键索引与 name 索引实时检索全库")
                            .color(palette.text_muted)
                            .size(11.5),
                    );
                });
                ui.add_space(18.0);
            } else if state.hits.is_empty() {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!("未找到匹配 '{}' 的主键或名称", state.query.trim()))
                            .color(palette.text_muted)
                            .size(13.0),
                    );
                });
                ui.add_space(18.0);
            } else {
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        for (idx, hit) in state.hits.iter().enumerate() {
                            let is_sel = idx == state.selected_idx;
                            let bg = if is_sel {
                                palette.bg_row_selected
                            } else {
                                Color32::TRANSPARENT
                            };
                            let row_resp = Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        // 仅展示主键 ID 和 name（右侧仅用极轻量表名标签提示所属位置）
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(96.0, 20.0),
                                            egui::Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("#{}", hit.pk_display))
                                                        .monospace()
                                                        .strong()
                                                        .color(if is_sel {
                                                            palette.accent_text
                                                        } else {
                                                            palette.text_primary
                                                        }),
                                                );
                                            },
                                        );

                                        ui.label(
                                            RichText::new(&hit.name)
                                                .color(palette.text_primary)
                                                .size(13.5),
                                        );
                                    });
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_text(format!(
                                    "所属配置表：{}（{}）",
                                    hit.table_name,
                                    if hit.table_desc.is_empty() {
                                        "点击跳转并选中该行"
                                    } else {
                                        hit.table_desc.as_str()
                                    }
                                ));

                            if row_resp.hovered() {
                                state.selected_idx = idx;
                            }
                            if row_resp.clicked() {
                                chosen = Some(hit.clone());
                            }
                        }
                    });
            }
        });

    if resp.should_close() {
        state.close();
    }
    if chosen.is_some() {
        state.close();
    }

    chosen
}

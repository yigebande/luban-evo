use std::path::Path;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Frame, Margin, RichText,
    Stroke, Style, TextStyle, Ui, Visuals,
};

use crate::schema::ExportTarget;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_topbar: Color32,
    pub bg_header: Color32,
    pub bg_card: Color32,
    pub bg_row_alt: Color32,
    pub bg_row_hover: Color32,
    pub bg_row_selected: Color32,
    pub border_hairline: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub accent_text: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warn: Color32,
    pub warn_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
}

impl Palette {
    /// 默认暖纸白主题（皮肤无感：低噪音、柔和对比度、长时间高密度配表不累眼）
    pub fn daylight() -> Self {
        Self {
            dark: false,
            bg_canvas: Color32::from_rgb(255, 255, 255),
            bg_sidebar: Color32::from_rgb(247, 248, 250),
            bg_topbar: Color32::from_rgb(252, 252, 253),
            bg_header: Color32::from_rgb(245, 247, 250),
            bg_card: Color32::from_rgb(250, 251, 253),
            bg_row_alt: Color32::from_rgb(251, 252, 254),
            bg_row_hover: Color32::from_rgb(241, 245, 253),
            bg_row_selected: Color32::from_rgb(232, 240, 254),
            border_hairline: Color32::from_rgb(231, 235, 241),
            border_strong: Color32::from_rgb(209, 216, 226),
            text_primary: Color32::from_rgb(28, 35, 48),
            text_secondary: Color32::from_rgb(82, 95, 117),
            text_muted: Color32::from_rgb(138, 149, 168),
            accent: Color32::from_rgb(66, 99, 235),
            accent_soft: Color32::from_rgb(235, 240, 255),
            accent_text: Color32::from_rgb(47, 79, 206),
            success: Color32::from_rgb(22, 138, 88),
            success_soft: Color32::from_rgb(232, 248, 240),
            warn: Color32::from_rgb(180, 110, 18),
            warn_soft: Color32::from_rgb(254, 244, 224),
            danger: Color32::from_rgb(205, 58, 58),
            danger_soft: Color32::from_rgb(253, 236, 236),
        }
    }

    /// 护眼暗石板主题（低眩光、克制灰度层次）
    pub fn midnight() -> Self {
        Self {
            dark: true,
            bg_canvas: Color32::from_rgb(22, 25, 31),
            bg_sidebar: Color32::from_rgb(18, 21, 26),
            bg_topbar: Color32::from_rgb(25, 29, 36),
            bg_header: Color32::from_rgb(29, 33, 42),
            bg_card: Color32::from_rgb(28, 32, 40),
            bg_row_alt: Color32::from_rgb(25, 28, 35),
            bg_row_hover: Color32::from_rgb(35, 42, 56),
            bg_row_selected: Color32::from_rgb(40, 54, 82),
            border_hairline: Color32::from_rgb(42, 48, 59),
            border_strong: Color32::from_rgb(62, 70, 86),
            text_primary: Color32::from_rgb(232, 237, 245),
            text_secondary: Color32::from_rgb(163, 174, 194),
            text_muted: Color32::from_rgb(112, 123, 143),
            accent: Color32::from_rgb(108, 140, 255),
            accent_soft: Color32::from_rgb(38, 49, 78),
            accent_text: Color32::from_rgb(154, 177, 255),
            success: Color32::from_rgb(66, 196, 138),
            success_soft: Color32::from_rgb(26, 56, 44),
            warn: Color32::from_rgb(236, 174, 72),
            warn_soft: Color32::from_rgb(62, 48, 24),
            danger: Color32::from_rgb(240, 106, 106),
            danger_soft: Color32::from_rgb(68, 32, 34),
        }
    }

    pub fn export_badge_colors(&self, target: ExportTarget) -> (Color32, Color32) {
        match (self.dark, target) {
            (false, ExportTarget::Both) => (
                Color32::from_rgb(236, 240, 247),
                Color32::from_rgb(71, 85, 105),
            ),
            (false, ExportTarget::Client) => (
                Color32::from_rgb(227, 242, 253),
                Color32::from_rgb(21, 101, 192),
            ),
            (false, ExportTarget::Server) => (
                Color32::from_rgb(252, 238, 221),
                Color32::from_rgb(168, 85, 16),
            ),
            (true, ExportTarget::Both) => (
                Color32::from_rgb(44, 51, 64),
                Color32::from_rgb(186, 198, 218),
            ),
            (true, ExportTarget::Client) => (
                Color32::from_rgb(28, 52, 78),
                Color32::from_rgb(122, 188, 255),
            ),
            (true, ExportTarget::Server) => (
                Color32::from_rgb(66, 46, 26),
                Color32::from_rgb(244, 180, 102),
            ),
        }
    }

    pub fn enum_pill_colors(&self, variant: &str) -> (Color32, Color32) {
        // 识别常见游戏品质与语义，给出克制且易读的柔和色胶囊
        match (self.dark, variant) {
            (false, "Unknown") => (
                Color32::from_rgb(241, 243, 246),
                Color32::from_rgb(120, 130, 146),
            ),
            (false, "White") => (
                Color32::from_rgb(242, 244, 248),
                Color32::from_rgb(78, 88, 104),
            ),
            (false, "Green") => (
                Color32::from_rgb(230, 247, 237),
                Color32::from_rgb(24, 128, 72),
            ),
            (false, "Blue") => (
                Color32::from_rgb(230, 241, 255),
                Color32::from_rgb(31, 98, 196),
            ),
            (false, "Purple") => (
                Color32::from_rgb(243, 234, 255),
                Color32::from_rgb(116, 56, 196),
            ),
            (false, "Golden") => (
                Color32::from_rgb(254, 243, 216),
                Color32::from_rgb(168, 104, 12),
            ),
            (true, "Unknown") => (
                Color32::from_rgb(44, 49, 58),
                Color32::from_rgb(142, 152, 170),
            ),
            (true, "White") => (
                Color32::from_rgb(52, 58, 68),
                Color32::from_rgb(212, 220, 232),
            ),
            (true, "Green") => (
                Color32::from_rgb(26, 58, 42),
                Color32::from_rgb(102, 214, 150),
            ),
            (true, "Blue") => (
                Color32::from_rgb(28, 49, 78),
                Color32::from_rgb(118, 182, 255),
            ),
            (true, "Purple") => (
                Color32::from_rgb(54, 34, 78),
                Color32::from_rgb(198, 148, 255),
            ),
            (true, "Golden") => (
                Color32::from_rgb(68, 52, 22),
                Color32::from_rgb(248, 198, 92),
            ),
            _ => {
                // 其他枚举使用稳定的温和哈希色
                let hash = variant.bytes().fold(0usize, |acc, b| {
                    acc.wrapping_mul(31).wrapping_add(b as usize)
                });
                let light_set = [
                    (
                        Color32::from_rgb(234, 242, 252),
                        Color32::from_rgb(44, 96, 168),
                    ),
                    (
                        Color32::from_rgb(233, 246, 242),
                        Color32::from_rgb(28, 118, 96),
                    ),
                    (
                        Color32::from_rgb(244, 238, 252),
                        Color32::from_rgb(104, 68, 168),
                    ),
                    (
                        Color32::from_rgb(252, 242, 232),
                        Color32::from_rgb(158, 86, 32),
                    ),
                    (
                        Color32::from_rgb(238, 243, 248),
                        Color32::from_rgb(64, 86, 112),
                    ),
                ];
                let dark_set = [
                    (
                        Color32::from_rgb(32, 48, 68),
                        Color32::from_rgb(142, 188, 244),
                    ),
                    (
                        Color32::from_rgb(28, 54, 48),
                        Color32::from_rgb(118, 208, 182),
                    ),
                    (
                        Color32::from_rgb(48, 36, 68),
                        Color32::from_rgb(186, 152, 240),
                    ),
                    (
                        Color32::from_rgb(64, 46, 30),
                        Color32::from_rgb(236, 174, 114),
                    ),
                    (
                        Color32::from_rgb(42, 50, 62),
                        Color32::from_rgb(174, 192, 214),
                    ),
                ];
                if self.dark {
                    dark_set[hash % dark_set.len()]
                } else {
                    light_set[hash % light_set.len()]
                }
            }
        }
    }
}

/// 加载系统 CJK 字体，确保中文字体在 Windows / macOS / Linux 下清晰无方块
pub fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let cjk_candidates: &[&str] = &[
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\NotoSansSC-VF.ttf",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    ];

    for path_str in cjk_candidates {
        let p = Path::new(path_str);
        if p.exists()
            && let Ok(bytes) = std::fs::read(p)
        {
            fonts
                .font_data
                .insert("cjk_sans".to_owned(), Arc::new(FontData::from_owned(bytes)));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                fam.insert(0, "cjk_sans".to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.push("cjk_sans".to_owned());
            }
            break;
        }
    }

    let mono_candidates: &[&str] = &[
        r"C:\Windows\Fonts\consola.ttf",
        "/System/Library/Fonts/Menlo.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ];
    for path_str in mono_candidates {
        let p = Path::new(path_str);
        if p.exists()
            && let Ok(bytes) = std::fs::read(p)
        {
            fonts.font_data.insert(
                "mono_latin".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.insert(0, "mono_latin".to_owned());
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}

/// 应用“无感设计”克制视觉样式
pub fn apply_theme(ctx: &egui::Context, p: &Palette) {
    // egui 0.38 keeps separate light/dark styles and may follow the system theme by default.
    // Pin the preference explicitly so the palette always applies to the active style.
    ctx.set_theme(if p.dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });

    let mut visuals = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_canvas;
    visuals.extreme_bg_color = p.bg_card;
    visuals.faint_bg_color = p.bg_row_alt;
    visuals.override_text_color = Some(p.text_primary);
    visuals.window_stroke = Stroke::new(1.0, p.border_hairline);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);

    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.weak_bg_fill = p.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_hairline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = p.bg_card;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_hairline);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.weak_bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.accent_text);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);

    // 表格专用配色：细描边 + 极浅斑马纹 + 克制选中/悬停高亮。
    visuals.table.stripe_fill = Some(p.bg_row_alt);
    visuals.table.header_fill = p.bg_header;
    visuals.table.hovered_row_fill = Some(p.bg_row_hover);
    visuals.table.selected_row_fill = Some(p.bg_row_selected);
    visuals.table.outer_stroke = Stroke::new(1.0, p.border_hairline);
    visuals.table.header_stroke = Stroke::new(1.0, p.border_hairline);
    visuals.table.column_stroke = Stroke::new(1.0, p.border_hairline);
    visuals.table.corner_radius = CornerRadius::same(8);

    let mut style = Style {
        visuals,
        ..(*ctx.global_style()).clone()
    };

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 26.0;
    style.spacing.scroll.bar_width = 8.0;

    style.text_styles.insert(
        TextStyle::Heading,
        egui::FontId::new(17.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        egui::FontId::new(13.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        egui::FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        egui::FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        egui::FontId::new(12.5, FontFamily::Monospace),
    );

    ctx.set_global_style(style);
}

pub fn pill_badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).size(11.5));
        });
}

pub fn card_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0, p.border_hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_theme_sets_selection_fill() {
        let ctx = egui::Context::default();
        let p = Palette::daylight();
        apply_theme(&ctx, &p);
        assert_eq!(ctx.global_style().visuals.selection.bg_fill, p.accent_soft);
        assert_eq!(
            ctx.global_style().visuals.table.selected_row_fill,
            Some(p.bg_row_selected)
        );
        assert_eq!(ctx.global_style().visuals.panel_fill, p.bg_canvas);
    }
}

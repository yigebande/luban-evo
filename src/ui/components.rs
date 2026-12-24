//! 轻量、低栈帧的 UI 基础组件与主题同步工具。
//!
//! 采用轻量 `Stateful<Div>` 按钮与独立 `#[inline(never)]` 构造器，既保持与 DBX 暗色/亮色
//! 调色板高度统一，又把单个渲染函数的 Debug 栈帧体积控制在极低水平（避免 `gpui_component::Button`
//! 在巨型 match 中累积数百 KB 栈空间）。

use std::cell::RefCell;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable, Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{LubanEvoApp, Palette};

/// 界面正文与标题的中文无衬线字体。Codex / Antigravity 并未内嵌专用中文字体，
/// 中文均回退到系统无衬线；这里选用微软雅黑之外更接近现代工具观感的 Noto Sans SC。
pub const UI_FONT: &str = "Noto Sans SC";
/// 英文代码、字段名、类型与数字统一使用 Consolas。
pub const CODE_FONT: &str = "Consolas";

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

thread_local! {
    /// The currently active palette for the lightweight `Button` wrapper (GPUI renders on this thread).
    static ACTIVE_PALETTE: RefCell<Option<Palette>> = const { RefCell::new(None) };
}

/// Called at the beginning of each render and when the theme changes.
pub fn set_active_palette(p: Palette) {
    ACTIVE_PALETTE.with(|slot| *slot.borrow_mut() = Some(p));
}

pub fn active_palette() -> Palette {
    ACTIVE_PALETTE.with(|slot| slot.borrow().unwrap_or_else(|| super::app::palette(false)))
}

/// 统一尺寸与着色的 Lucide 图标；全应用只从这里取图标，避免各处字号漂移。
pub fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).with_size(px(size)).text_color(color)
}

/// 浮层（对话框、菜单、右键菜单）共用的一组低对比投影。
pub fn popover_shadow(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.0, 0.0, 0.0, if p.dark { 0.44 } else { 0.16 }),
        offset: point(px(0.), px(10.)),
        blur_radius: px(30.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// 将 `gpui-component` 全局主题（Input / Scrollbar / Focus Ring 等）与本地 DBX 调色板同步，
/// 消除组件库默认的纯白 Primary 按钮/刺眼边框与暗石板底色的冲突。
pub fn sync_gpui_theme(dark: bool, p: &Palette, cx: &mut App) {
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let accent = p.accent;
    let accent_hover = if dark {
        rgb(0x4f92ff).into()
    } else {
        rgb(0x1d4ed8).into()
    };
    let accent_active = if dark {
        rgb(0x2563eb).into()
    } else {
        rgb(0x1e40af).into()
    };
    let white: Hsla = rgb(0xffffff).into();
    let bg = p.bg;
    let panel = p.panel;
    let border = p.border;
    let border_strong = p.border_strong;
    let text = p.text;
    let muted = p.muted;
    let hover = p.hover;
    let danger = p.danger;

    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT.into();
        theme.mono_font_family = CODE_FONT.into();
        theme.radius = px(6.);
        theme.radius_lg = px(10.);
        theme.colors.background = bg;
        theme.colors.foreground = text;
        theme.colors.border = border;
        theme.colors.input = border_strong;
        theme.colors.ring = accent;
        theme.colors.primary = accent;
        theme.colors.primary_hover = accent_hover;
        theme.colors.primary_active = accent_active;
        theme.colors.primary_foreground = white;
        theme.colors.button_primary = accent;
        theme.colors.button_primary_hover = accent_hover;
        theme.colors.button_primary_active = accent_active;
        theme.colors.button_primary_foreground = white;
        theme.colors.secondary = panel;
        theme.colors.secondary_hover = hover;
        theme.colors.secondary_foreground = text;
        theme.colors.accent = hover;
        theme.colors.accent_foreground = text;
        theme.colors.muted = panel;
        theme.colors.muted_foreground = muted;
        theme.colors.danger = danger;
        theme.colors.danger_foreground = white;
        theme.colors.caret = accent;
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnVariant {
    Primary,
    Outline,
    Ghost,
    Danger,
    SubtleAccent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BackdropTarget {
    Overlay,
    Dialog,
    Search,
    ListItem,
}

/// 轻量、统一风格的交互按钮（低栈占用 + 克制 DBX 视觉语言）。
#[inline(never)]
pub fn ui_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    variant: BtnVariant,
    compact: bool,
    disabled: bool,
    p: &Palette,
) -> Stateful<Div> {
    let white: Hsla = rgb(0xffffff).into();
    let (bg, hover_bg, fg, border_col) = if disabled {
        (p.header, p.header, p.muted, Some(p.border))
    } else {
        match variant {
            BtnVariant::Primary => (
                p.accent,
                if p.dark {
                    rgb(0x4f92ff).into()
                } else {
                    rgb(0x1d4ed8).into()
                },
                white,
                None,
            ),
            BtnVariant::Outline => (p.panel, p.hover, p.text, Some(p.border_strong)),
            BtnVariant::Ghost => (gpui_kit::transparent_black(), p.hover, p.text2, None),
            BtnVariant::Danger => (p.danger_soft, p.danger, p.danger, Some(p.danger)),
            BtnVariant::SubtleAccent => (p.accent_soft, p.selected, p.accent_text, Some(p.accent)),
        }
    };

    let height = if compact { px(24.) } else { px(28.) };
    let px_pad = if compact { px(8.) } else { px(11.) };
    let font_sz = if compact { px(11.5) } else { px(12.) };

    let label: SharedString = label.into();
    let multiline = label.contains('\n');

    let mut el = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded(px(6.))
        .bg(bg)
        .text_color(fg)
        .text_size(font_sz)
        .font_weight(if variant == BtnVariant::Primary {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .whitespace_nowrap()
        .when_some(border_col, |d, bc| d.border_1().border_color(bc));
    if multiline {
        el = el.min_h(height).px(px_pad).py(px(4.));
    } else {
        el = el.h(height).px(px_pad);
    }
    let label_el: AnyElement = if multiline {
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(1.))
            .children(
                label
                    .split('\n')
                    .map(|line| div().child(SharedString::from(line.to_string())))
                    .collect::<Vec<_>>(),
            )
            .into_any_element()
    } else {
        div().child(label.clone()).into_any_element()
    };
    if let Some(icon) = icon {
        el = el
            .gap(px(5.))
            .child(
                Icon::new(icon)
                    .with_size(px(if compact { 13. } else { 14. }))
                    .text_color(fg),
            )
            .child(label_el);
    } else {
        el = el.child(label_el);
    }

    if disabled {
        el = el.cursor(CursorStyle::OperationNotAllowed).opacity(0.65);
    } else {
        let hover_fg = if variant == BtnVariant::Danger {
            white
        } else {
            fg
        };
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg));
    }
    // 按钮自己的按下事件不冒泡到“点击卡片空白处则失焦 / 清空选区”的容器处理器。
    el = el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    el
}

/// Drop-in lightweight replacement for `gpui_component::button::Button`.
///
/// The real `Button` is a large generic builder struct whose values accumulate in the stack frame of
/// every enclosing render function. In debug builds on Windows that can exceed the 1 MB main-thread
/// stack (most visibly in the list editor overlay). This wrapper keeps only the four fields that we
/// actually use and renders the same DBX-styled `Stateful<Div>` as `ui_btn`.
pub struct Button {
    id: ElementId,
    label: SharedString,
    variant: BtnVariant,
    compact: bool,
    disabled: bool,
    full_width: bool,
    fixed_width: Option<Pixels>,
    icon: Option<IconName>,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: SharedString::default(),
            variant: BtnVariant::Outline,
            compact: false,
            disabled: false,
            full_width: false,
            fixed_width: None,
            icon: None,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Compatibility with the old `.small()` builder; the lightweight button is already small.
    pub fn small(self) -> Self {
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn primary(mut self) -> Self {
        self.variant = BtnVariant::Primary;
        self
    }

    pub fn outline(mut self) -> Self {
        self.variant = BtnVariant::Outline;
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = BtnVariant::Ghost;
        self
    }

    pub fn danger(mut self) -> Self {
        self.variant = BtnVariant::Danger;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn w_full(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// 固定按钮外框宽度，供操作列等需要跨行逐列对齐的场景使用。
    pub fn w(mut self, width: Pixels) -> Self {
        self.fixed_width = Some(width);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl IntoElement for Button {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        let p = active_palette();
        let Button {
            id,
            label,
            variant,
            compact,
            disabled,
            full_width,
            fixed_width,
            icon,
            on_click,
        } = self;
        let mut el = ui_btn(id, label, icon, variant, compact, disabled, &p);
        if let Some(width) = fixed_width {
            el = el.w(width);
        }
        if full_width {
            el = el.w_full();
        }
        if let Some(handler) = on_click
            && !disabled
        {
            el = el.on_click(move |event, window, cx| handler(event, window, cx));
        }
        el.test_support().into_any_element()
    }
}

/// 轻量选项胶囊（用于表单类型、导出端、条件运算符、枚举/布尔过滤选项）。
#[inline(never)]
pub fn ui_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    p: &Palette,
) -> Stateful<Div> {
    let variant = if selected {
        BtnVariant::SubtleAccent
    } else {
        BtnVariant::Outline
    };
    ui_btn(id, label, None, variant, true, false, p)
}

/// 图标按钮的轻量悬停提示（VSCode 风格图标操作的可读性补充）。
pub struct TextTooltip {
    pub text: &'static str,
}

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette();
        div()
            .px_2()
            .py_1()
            .rounded(px(4.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .text_color(p.text)
            .text_size(px(11.))
            .child(self.text)
    }
}

/// 无边框方形图标按钮（不使用文本标签，悬停时显示提示）。
pub fn icon_button(id: impl Into<ElementId>, tooltip: &'static str, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(26.))
        .h(px(26.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(move |style| style.bg(p.hover))
        .tooltip(move |_, cx| cx.new(|_| TextTooltip { text: tooltip }).into())
}

/// 统一的半透明模态遮罩：按 `BackdropTarget` 准确关闭对应的浮层、弹窗或搜索框。
#[inline(never)]
pub fn modal_backdrop(
    id: impl Into<ElementId>,
    target: BackdropTarget,
    p: Palette,
    cx: &mut Context<LubanEvoApp>,
    card: AnyElement,
) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.02, if p.dark { 0.62 } else { 0.30 }))
        .occlude()
        .on_click(cx.listener(move |this, _, window, cx| {
            match target {
                BackdropTarget::Overlay => this.overlay = None,
                BackdropTarget::Dialog => this.dialog = None,
                BackdropTarget::Search => this.close_search(window, cx),
                BackdropTarget::ListItem => this.cancel_list_item_edit(cx),
            }
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

#[inline(never)]
pub fn modal_card(
    id: impl Into<ElementId>,
    width: f32,
    p: Palette,
    cx: &mut Context<LubanEvoApp>,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .relative()
        .flex()
        .flex_col()
        .w(px(width))
        // 跟随窗口高度：小屏 / 最小窗口下弹窗不超出可视区域，避免底部按钮被裁掉。
        .max_h(relative(0.92))
        .max_w(relative(0.96))
        .bg(p.panel)
        .border_1()
        .border_color(p.border_strong)
        .rounded(px(10.))
        .overflow_hidden()
        .shadow(popover_shadow(&p))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            // 输入框/按钮会先消费自己的 mouse down 并 prevent_default；只有卡片内未被控件接管的
            // 空白区域才让当前输入框失焦，避免透明兄弟层在输入框取得焦点后再次把它 blur 掉。
            if !window.default_prevented() {
                window.blur(cx);
            }
            cx.stop_propagation();
        })
        .on_click(cx.listener(|_, _, _, cx| {
            cx.stop_propagation();
        }))
}

#[inline(never)]
pub fn overlay_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    p: Palette,
) -> AnyElement {
    let subtitle: SharedString = subtitle.into();
    let mut header = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(p.border)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .text_color(p.text)
                .child(title.into()),
        );
    if !subtitle.is_empty() {
        header = header.child(
            div()
                .text_color(p.muted)
                .text_size(px(11.5))
                .child(subtitle),
        );
    }
    header.into_any_element()
}

/// 与 [`overlay_header`] 相同的标题排版，但副标题可传入徽标等任意元素。
pub fn overlay_header_with_content(
    title: impl Into<SharedString>,
    subtitle: impl IntoElement,
    p: Palette,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(p.border)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .text_color(p.text)
                .child(title.into()),
        )
        .child(subtitle)
        .into_any_element()
}

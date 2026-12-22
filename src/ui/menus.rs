//! 应用级菜单栏、下拉菜单与共享的菜单条目样式。
//!
//! 菜单动作统一引用 [`AppCommand`]，不再为每个入口复制一份闭包逻辑。

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{LubanEvoApp, Palette};
use super::commands::AppCommand;
use super::components::{CODE_FONT, UI_FONT, icon, popover_shadow};

pub(crate) const MENU_BAR_HEIGHT: f32 = 36.0;
const MENU_START_X: f32 = 120.0;
const MENU_ITEM_WIDTH: f32 = 52.0;
const MENU_PANEL_WIDTH: f32 = 252.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopMenu {
    File,
    Edit,
    View,
    Data,
    Build,
    Help,
}

impl TopMenu {
    pub(crate) const ALL: [Self; 6] = [
        Self::File,
        Self::Edit,
        Self::View,
        Self::Data,
        Self::Build,
        Self::Help,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::File => "文件",
            Self::Edit => "编辑",
            Self::View => "视图",
            Self::Data => "数据",
            Self::Build => "构建",
            Self::Help => "帮助",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Edit => "edit",
            Self::View => "view",
            Self::Data => "data",
            Self::Build => "build",
            Self::Help => "help",
        }
    }

    fn anchor_x(self) -> f32 {
        let index = Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0);
        MENU_START_X + index as f32 * MENU_ITEM_WIDTH
    }
}

#[derive(Clone, Copy)]
enum MenuEntry {
    Action(&'static str, AppCommand),
    Separator,
    Section(&'static str),
}

fn menu_entries(menu: TopMenu) -> &'static [MenuEntry] {
    use AppCommand::*;
    use MenuEntry::*;

    const FILE: &[MenuEntry] = &[
        Action("新建配置表…", NewTable),
        Action("新建目录…", NewFolder),
        Separator,
        Action("关闭标签页", CloseTab),
    ];
    const EDIT: &[MenuEntry] = &[
        Action("撤销", Undo),
        Action("重做", Redo),
        Separator,
        Action("搜索配置…", Search),
        Action("清除筛选", ClearFilter),
    ];
    const VIEW: &[MenuEntry] = &[
        Action("侧栏", ToggleSidebar),
        Action("属性面板", ToggleInspector),
        Separator,
        Action("对象与枚举库", OpenStudio),
        Action("展开全部目录", ExpandAllFolders),
        Action("折叠全部目录", CollapseAllFolders),
        Action("定位当前表", LocateTable),
        Separator,
        Section("外观"),
        Action("亮色主题", SetThemeLight),
        Action("暗色主题", SetThemeDark),
    ];
    const DATA: &[MenuEntry] = &[
        Action("新增行", AddRow),
        Action("添加字段…", AddField),
        Action("表结构…", OpenStructure),
        Separator,
        Action("返回数据视图", ShowTableData),
    ];
    const BUILD: &[MenuEntry] = &[
        Action("校验全库", Validate),
        Action("导出 .bytes", ExportBytes),
        Separator,
        Section("导出范围"),
        Action("全部（c,s）", ScopeAll),
        Action("仅前端（c）", ScopeClient),
        Action("仅后端（s）", ScopeServer),
    ];
    const HELP: &[MenuEntry] = &[Action("快捷键与关于…", Help)];

    match menu {
        TopMenu::File => FILE,
        TopMenu::Edit => EDIT,
        TopMenu::View => VIEW,
        TopMenu::Data => DATA,
        TopMenu::Build => BUILD,
        TopMenu::Help => HELP,
    }
}

impl LubanEvoApp {
    pub(crate) fn render_menu_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_0()
            .w_full()
            .h(px(MENU_BAR_HEIGHT))
            .flex_none()
            .px_3()
            .bg(p.topbar)
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .w(px(108.))
                    .h_full()
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.))
                            .h(px(22.))
                            .rounded(px(5.))
                            .bg(p.accent)
                            .text_color(rgb(0xffffff))
                            .text_size(px(9.5))
                            .font_family(UI_FONT)
                            .font_weight(FontWeight::BOLD)
                            .child("LE"),
                    )
                    .child(
                        div()
                            .font_family(UI_FONT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .text_color(p.text)
                            .whitespace_nowrap()
                            .child("luban-evo"),
                    ),
            );

        for menu in TopMenu::ALL {
            let open = self.open_menu == Some(menu);
            let item = div()
                .id(SharedString::from(format!("app-menu-{}", menu.id())))
                .flex()
                .items_center()
                .justify_center()
                .w(px(MENU_ITEM_WIDTH))
                .h(px(28.))
                .flex_none()
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(if open { p.text } else { p.text2 })
                .when(open, |el| el.bg(p.hover))
                .hover(move |style| style.bg(p.hover).text_color(p.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_menu = if this.open_menu == Some(menu) {
                        None
                    } else {
                        Some(menu)
                    };
                    cx.notify();
                }))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && this.open_menu.is_some() && this.open_menu != Some(menu) {
                        this.open_menu = Some(menu);
                        cx.notify();
                    }
                }))
                .child(menu.label());
            bar = bar.child(item);
        }

        let search = div()
            .id("menu-search")
            .ml_auto()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w(px(192.))
            .h(px(26.))
            .px_2()
            .rounded(px(6.))
            .bg(p.bg)
            .border_1()
            .border_color(p.border)
            .cursor_pointer()
            .hover(move |style| style.border_color(p.border_strong).bg(p.panel))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_menu = None;
                this.open_search(window, cx);
            }))
            .child(icon(IconName::Search, 13., p.muted))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text2)
                    .child("搜索配置"),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(p.header)
                    .border_1()
                    .border_color(p.border)
                    .font_family(CODE_FONT)
                    .text_size(px(9.5))
                    .text_color(p.muted)
                    .child("Ctrl K"),
            );
        bar.child(search).into_any_element()
    }

    pub(crate) fn render_menu_overlay(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(menu) = self.open_menu else {
            return Vec::new();
        };
        let p = self.palette;
        let entries = menu_entries(menu);
        let mut panel = div()
            .id("app-menu-panel")
            .occlude()
            .absolute()
            .top(px(MENU_BAR_HEIGHT))
            .left(px(menu.anchor_x()))
            .w(px(MENU_PANEL_WIDTH))
            .flex()
            .flex_col()
            .py(px(4.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .rounded(px(8.))
            .overflow_hidden()
            .shadow(popover_shadow(&p))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            );

        for (index, entry) in entries.iter().enumerate() {
            match entry {
                MenuEntry::Separator => {
                    panel = panel.child(menu_divider(p));
                }
                MenuEntry::Section(title) => {
                    panel = panel.child(
                        div()
                            .px(px(12.))
                            .pt(px(5.))
                            .pb(px(2.))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted)
                            .child(*title),
                    );
                }
                MenuEntry::Action(label, command) => {
                    let enabled = command.is_enabled(self);
                    let checked = command.is_checked(self);
                    let item = app_menu_item(
                        SharedString::from(format!("app-menu-{}-{index}", menu.id())),
                        label,
                        command.shortcut(),
                        checked,
                        enabled,
                        p,
                    );
                    let item = if enabled {
                        let command = *command;
                        item.on_click(cx.listener(move |this, _, window, cx| {
                            this.execute_command(command, window, cx);
                        }))
                    } else {
                        item
                    };
                    panel = panel.child(item);
                }
            }
        }

        let backdrop = div()
            .id("app-menu-backdrop")
            .absolute()
            .top(px(MENU_BAR_HEIGHT))
            .left_0()
            .size_full()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.open_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.open_menu = None;
                    cx.notify();
                }),
            );

        vec![backdrop.into_any_element(), panel.into_any_element()]
    }
}

#[inline(never)]
fn app_menu_item(
    id: impl Into<ElementId>,
    label: &str,
    shortcut: Option<&str>,
    checked: bool,
    enabled: bool,
    p: Palette,
) -> Stateful<Div> {
    let fg = if enabled { p.text } else { p.muted };
    let mut item = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .h(px(30.))
        .mx_1()
        .px_2()
        .rounded(px(5.))
        .text_size(px(12.))
        .text_color(fg)
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(checked, |el| {
                    el.child(icon(IconName::Check, 13., p.accent_text))
                }),
        )
        .child(div().flex_1().child(label.to_string()));
    if let Some(shortcut) = shortcut {
        item = item.child(
            div()
                .font_family(CODE_FONT)
                .text_size(px(10.5))
                .text_color(p.muted)
                .child(shortcut.to_string()),
        );
    }
    if enabled {
        item.cursor_pointer().hover(move |style| style.bg(p.hover))
    } else {
        item.opacity(0.44).cursor(CursorStyle::OperationNotAllowed)
    }
}

/// 右键菜单条目（侧栏表 / 目录与表菜单共用）。
#[inline(never)]
pub(crate) fn menu_item(
    id: impl Into<ElementId>,
    label: &str,
    hint: Option<&str>,
    danger: bool,
    disabled: bool,
    p: Palette,
) -> Stateful<Div> {
    let fg = if danger { p.danger } else { p.text };
    let hover_bg = if danger { p.danger_soft } else { p.hover };
    let mut item = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .h(px(30.))
        .mx_1()
        .px_2()
        .rounded(px(5.))
        .text_size(px(12.))
        .text_color(fg)
        .child(div().flex_1().child(label.to_string()));
    if let Some(hint) = hint {
        item = item.child(
            div()
                .flex_none()
                .font_family(CODE_FONT)
                .text_color(p.muted)
                .text_size(px(10.))
                .child(hint.to_string()),
        );
    }
    if disabled {
        item.opacity(0.42).cursor(CursorStyle::OperationNotAllowed)
    } else {
        item.cursor_pointer().hover(move |style| style.bg(hover_bg))
    }
}

pub(crate) fn menu_divider(p: Palette) -> AnyElement {
    div()
        .h(px(1.))
        .mx_2()
        .my_1()
        .bg(p.border)
        .into_any_element()
}

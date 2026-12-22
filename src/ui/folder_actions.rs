//! 侧边栏目录的右键菜单入口。目录的新建 / 重命名 / 删除数据操作在
//! `proto_writer::ProtoWorkspace` 上完成，并随 `tables.proto` 一起保存。

use gpui_kit::*;

use super::app::LubanEvoApp;
use super::components::CODE_FONT;
use super::table_actions::{menu_divider, menu_item};

#[derive(Clone, Debug)]
pub(crate) struct FolderContextMenu {
    pub folder: String,
    pub x: f32,
    pub y: f32,
}

impl LubanEvoApp {
    pub(crate) fn open_folder_context_menu(
        &mut self,
        folder: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if folder.is_empty() || !self.catalog.folders.iter().any(|name| name == folder) {
            return;
        }
        self.overlay = None;
        self.dialog = None;
        self.search.open = false;
        self.drag_hover = None;
        self.context_menu = None;
        let viewport = window.viewport_size();
        let x = f32::from(position.x).clamp(8.0, (f32::from(viewport.width) - 236.0).max(8.0));
        let y = f32::from(position.y).clamp(8.0, (f32::from(viewport.height) - 210.0).max(8.0));
        self.folder_context_menu = Some(FolderContextMenu {
            folder: folder.to_string(),
            x,
            y,
        });
        cx.notify();
    }

    pub(crate) fn render_folder_context_menu(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.folder_context_menu.clone()?;
        let p = self.palette;
        if !self.catalog.folders.iter().any(|name| name == &menu.folder) {
            self.folder_context_menu = None;
            return None;
        }
        let prefix = format!("{}/", menu.folder);
        let table_count = self
            .catalog
            .tables
            .iter()
            .filter(|table| table.folder == menu.folder || table.folder.starts_with(&prefix))
            .count();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_family(CODE_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .child(menu.folder.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child(format!("{table_count} 张表")),
            );

        let parent = menu.folder.clone();
        let new_item = menu_item("ctx-folder-new", "新建子目录…", None, false, false, p).on_click(
            cx.listener(move |this, _, window, cx| {
                this.folder_context_menu = None;
                super::dialog::open_new_folder_dialog(this, Some(&parent), window, cx);
            }),
        );
        let old_path = menu.folder.clone();
        let rename_item = menu_item("ctx-folder-rename", "重命名…", None, false, false, p)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.folder_context_menu = None;
                super::dialog::open_rename_folder_dialog(this, &old_path, window, cx);
            }));
        let old_path = menu.folder.clone();
        let delete_item = menu_item("ctx-folder-delete", "删除目录…", None, true, false, p)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.folder_context_menu = None;
                super::dialog::open_delete_folder_dialog(this, &old_path, window, cx);
            }));

        let card = div()
            .id("folder-context-menu")
            .occlude()
            .absolute()
            .left(px(menu.x))
            .top(px(menu.y))
            .w(px(218.))
            .flex()
            .flex_col()
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .rounded(px(9.))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if p.dark { 0.46 } else { 0.17 }),
                offset: point(px(0.), px(10.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(header)
            .child(menu_divider(p))
            .child(new_item)
            .child(rename_item)
            .child(menu_divider(p))
            .child(delete_item)
            .child(div().h(px(4.)));

        Some(
            div()
                .id("folder-context-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.folder_context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.folder_context_menu = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
}

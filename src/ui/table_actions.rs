//! 配置表管理：侧栏右键菜单、拖放移动与重命名/删除的 UI 入口。

use gpui_kit::*;

use super::app::{LubanEvoApp, MainView, Palette};
use super::components::{CODE_FONT, active_palette};

#[derive(Clone, Debug)]
pub(crate) struct TableContextMenu {
    pub table_name: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TableDropHover {
    OnTable { table_name: String, before: bool },
    InFolder(String),
    RootFolder,
}

#[derive(Clone, Debug)]
pub(crate) struct TableDragPayload {
    pub table_name: String,
}

/// 跟随指针的轻量拖动预览。
pub(crate) struct TableDragPreview {
    pub label: String,
    pub offset: Point<Pixels>,
}

impl Render for TableDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette();
        div()
            .pl(self.offset.x + px(14.))
            .pt(self.offset.y + px(12.))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.accent)
                    .text_color(p.text)
                    .text_size(px(12.))
                    .font_family(CODE_FONT)
                    .shadow(vec![BoxShadow {
                        color: hsla(0.0, 0.0, 0.0, if p.dark { 0.38 } else { 0.16 }),
                        offset: point(px(0.), px(5.)),
                        blur_radius: px(16.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(self.label.clone()),
            )
    }
}

impl LubanEvoApp {
    pub(crate) fn open_table_context_menu(
        &mut self,
        table_name: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.catalog.find_table(table_name).is_none() {
            return;
        }
        // 菜单是互斥浮层：打开时关闭会与之竞争焦点的临时状态。
        self.overlay = None;
        self.dialog = None;
        self.search.open = false;
        self.drag_hover = None;
        let viewport = window.viewport_size();
        let x = f32::from(position.x).clamp(8.0, (f32::from(viewport.width) - 236.0).max(8.0));
        let y = f32::from(position.y).clamp(8.0, (f32::from(viewport.height) - 286.0).max(8.0));
        self.context_menu = Some(TableContextMenu {
            table_name: table_name.to_string(),
            x,
            y,
        });
        cx.notify();
    }

    pub(crate) fn render_table_context_menu(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.context_menu.clone()?;
        let p = self.palette;
        let Some(table) = self.catalog.find_table(&menu.table_name).cloned() else {
            self.context_menu = None;
            return None;
        };
        let table_name = table.name.clone();
        let row_count = self.row_counts.get(&table_name).copied().unwrap_or(0);
        let referencing = tables_referencing(&self.catalog, &table_name);
        let delete_hint = if !referencing.is_empty() {
            Some("仍被引用")
        } else if self.catalog.tables.len() <= 1 {
            Some("唯一表")
        } else {
            None
        };
        let can_delete = delete_hint.is_none();
        let has_folder = !table.folder.is_empty();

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
                    .child(table_name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child(format!("{row_count} 行")),
            );

        let target = table_name.clone();
        let open_item = menu_item("ctx-table-open", "打开", None, false, false, p).on_click(
            cx.listener(move |this, _, window, cx| {
                this.context_menu = None;
                this.activate_table(&target, window, cx);
            }),
        );
        let target = table_name.clone();
        let structure_item = menu_item("ctx-table-structure", "表结构…", None, false, false, p)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.context_menu = None;
                this.activate_table(&target, window, cx);
                this.view = MainView::Schema;
                cx.notify();
            }));
        let target = table_name.clone();
        let rename_item = menu_item("ctx-table-rename", "重命名…", None, false, false, p).on_click(
            cx.listener(move |this, _, window, cx| {
                this.context_menu = None;
                super::dialog::open_rename_table_dialog(this, &target, window, cx);
            }),
        );
        let target = table_name.clone();
        let meta_item = menu_item("ctx-table-meta", "表设置…", None, false, false, p).on_click(
            cx.listener(move |this, _, window, cx| {
                this.context_menu = None;
                if this.active_table.as_deref() != Some(target.as_str()) {
                    this.activate_table(&target, window, cx);
                }
                super::dialog::open_table_meta_dialog(this, window, cx);
            }),
        );
        let target = table_name.clone();
        let copy_item = menu_item("ctx-table-copy", "复制表名", None, false, false, p).on_click(
            cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                cx.write_to_clipboard(ClipboardItem::new_string(target.clone()));
                this.set_toast(false, format!("已复制表名 {target}"));
                cx.notify();
            }),
        );

        let mut card = div()
            .id("table-context-menu")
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
            .child(open_item)
            .child(structure_item)
            .child(rename_item)
            .child(meta_item);

        if has_folder {
            let target = table_name.clone();
            let root_item = menu_item("ctx-table-root", "移出目录", None, false, false, p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.move_table_to_folder(&target, "", None, cx);
                }));
            card = card.child(root_item);
        }
        card = card.child(copy_item).child(menu_divider(p));

        let delete_item = menu_item(
            "ctx-table-delete",
            "删除表…",
            delete_hint,
            true,
            !can_delete,
            p,
        );
        if can_delete {
            let target = table_name.clone();
            let delete_item = delete_item.on_click(cx.listener(move |this, _, window, cx| {
                this.context_menu = None;
                super::dialog::open_delete_table_dialog(this, &target, window, cx);
            }));
            card = card.child(delete_item);
        } else {
            card = card.child(delete_item);
        }
        card = card.child(div().h(px(4.)));

        Some(
            div()
                .id("table-context-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    /// 完成一次拖放：读取最近一次 `on_drag_move` 命中的落点并提交持久化。
    pub(crate) fn finish_table_drag(&mut self, dragged: &str, cx: &mut Context<Self>) {
        let Some(hover) = self.drag_hover.clone() else {
            return;
        };
        self.drag_hover = None;
        if self.catalog.find_table(dragged).is_none() {
            cx.notify();
            return;
        }
        match hover {
            TableDropHover::OnTable { table_name, before } => {
                if table_name == dragged {
                    cx.notify();
                    return;
                }
                let Some(target) = self.catalog.find_table(&table_name).cloned() else {
                    cx.notify();
                    return;
                };
                let target_folder = target.folder.clone();
                let before_name = if before {
                    Some(table_name.clone())
                } else {
                    self.next_sibling_in_folder(&table_name, &target_folder, dragged)
                };
                self.move_table_to_folder(dragged, &target_folder, before_name.as_deref(), cx);
            }
            TableDropHover::InFolder(folder) => {
                self.move_table_to_folder(dragged, &folder, None, cx);
            }
            TableDropHover::RootFolder => {
                self.move_table_to_folder(dragged, "", None, cx);
            }
        }
    }

    fn next_sibling_in_folder(
        &self,
        target_name: &str,
        folder: &str,
        dragged: &str,
    ) -> Option<String> {
        let siblings: Vec<&str> = self
            .catalog
            .tables_in_display_order()
            .into_iter()
            .filter(|table| table.folder == folder && table.name != dragged)
            .map(|table| table.name.as_str())
            .collect();
        let index = siblings.iter().position(|name| *name == target_name)?;
        siblings.get(index + 1).map(|name| (*name).to_string())
    }

    pub(crate) fn move_table_to_folder(
        &mut self,
        table_name: &str,
        target_folder: &str,
        before_table: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.catalog.find_table(table_name).cloned() else {
            return;
        };
        let normalized_target = target_folder
            .replace('\\', "/")
            .split('/')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        let same_folder = source.folder == normalized_target;
        let mut workspace = self.workspace.clone();
        let moved = match workspace.move_table(table_name, &normalized_target, before_table) {
            Ok(moved) => moved,
            Err(err) => {
                self.drag_hover = None;
                self.context_menu = None;
                self.set_toast(true, format!("移动失败：{err:#}"));
                cx.notify();
                return;
            }
        };
        if !moved {
            self.drag_hover = None;
            self.context_menu = None;
            cx.notify();
            return;
        }
        self.context_menu = None;
        self.drag_hover = None;
        match self.persist_workspace(workspace, false) {
            Ok(()) => {
                let toast = if normalized_target.is_empty() {
                    format!("已移出目录：{table_name}")
                } else if same_folder {
                    format!("已调整 {table_name} 的顺序")
                } else {
                    format!("已移动到 {normalized_target}：{table_name}")
                };
                self.set_toast(false, toast);
            }
            Err(err) => self.set_toast(true, format!("移动失败：{err:#}")),
        }
        cx.notify();
    }
}

fn tables_referencing(catalog: &crate::schema::SchemaCatalog, target: &str) -> Vec<String> {
    catalog
        .tables
        .iter()
        .filter(|table| {
            table.name != target && super::app::table_mentions_target(&table.fields, target)
        })
        .map(|table| table.name.clone())
        .collect()
}

#[inline(never)]
fn menu_item(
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

fn menu_divider(p: Palette) -> AnyElement {
    div()
        .h(px(1.))
        .mx_2()
        .my_1()
        .bg(p.border)
        .into_any_element()
}

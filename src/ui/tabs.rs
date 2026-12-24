//! 工作区标签页：每个配置表 / 对象库保留独立的筛选、排序、选中行、属性抽屉与撤销栈。
//!
//! 当前活动标签的工作状态仍保存在 `LubanEvoApp` 的扁平字段中（避免所有渲染路径都穿透一层
//! `tabs[active]`）；切换标签时在这里做一次显式快照 / 恢复，保证行为可预测。

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{LubanEvoApp, MainView};
use super::components::{CODE_FONT, UI_FONT, icon, icon_button};
use super::grid_layout::ColumnStyle;
use super::grid_ops::GridSelection;
use super::new_table::{NEW_TABLE_KEY, NewTableEditorState, default_new_table_draft};
use super::table_view::{SortSpec, UndoStack};

#[derive(Clone)]
pub(crate) struct TableTabState {
    pub table: String,
    pub view: MainView,
    pub sort: Option<SortSpec>,
    pub quick_filter: String,
    pub selected_pk: Option<String>,
    pub focus_field: Option<String>,
    pub grid_selection: Option<Box<GridSelection>>,
    pub column_styles: std::collections::BTreeMap<String, ColumnStyle>,
    pub undo: Box<UndoStack>,
    /// 每标签独立的虚拟列表滚动句柄；切换回来时恢复上次位置。
    pub scroll: UniformListScrollHandle,
    pub hscroll: ScrollHandle,
    /// 新建配置表标签页的元数据输入与预览滚动状态；普通表为 None。
    pub new_table: Option<Box<NewTableEditorState>>,
}

impl TableTabState {
    pub(crate) fn new(table: impl Into<String>) -> Self {
        Self {
            table: table.into(),
            view: MainView::Table,
            sort: None,
            quick_filter: String::new(),
            selected_pk: None,
            focus_field: None,
            grid_selection: None,
            column_styles: std::collections::BTreeMap::new(),
            undo: Box::default(),
            scroll: UniformListScrollHandle::new(),
            hscroll: ScrollHandle::new(),
            new_table: None,
        }
    }
}

#[derive(Clone)]
pub(crate) enum WorkspaceTab {
    Table(TableTabState),
    Studio,
}

impl WorkspaceTab {
    pub(crate) fn table_name(&self) -> Option<&str> {
        match self {
            Self::Table(state) => Some(&state.table),
            Self::Studio => None,
        }
    }
}

impl LubanEvoApp {
    /// 把当前活动标签的工作字段写回标签快照。切换 / 关闭标签前必须调用。
    pub(crate) fn save_active_tab_state(&mut self) {
        let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if let Some(table) = &self.active_table {
            state.table = table.clone();
        }
        if self.view != MainView::Studio {
            state.view = self.view;
        }
        state.sort = self.sort.clone();
        state.quick_filter = self.quick_filter.clone();
        state.selected_pk = self.selected_pk.clone();
        state.focus_field = self.focus_field.clone();
        state.grid_selection = self.grid_selection.clone().map(Box::new);
        state.column_styles = self.column_styles.clone();
        *state.undo = self.undo.clone();
        state.scroll = self.grid_scroll.clone();
        state.hscroll = self.grid_hscroll.clone();
        if state.table == NEW_TABLE_KEY {
            state.new_table = self.new_table_editor.clone().map(Box::new);
        }
    }

    fn clear_transient_ui(&mut self) {
        self.open_menu = None;
        self.overlay = None;
        self.dialog = None;
        self.search.open = false;
        self.context_menu = None;
        self.grid_context_menu = None;
        self.folder_context_menu = None;
        self.editing = None;
        self.table_desc_edit = None;
        self.clear_inspector_edit_state();
        self.drag_hover = None;
        self.grid_selection = None;
        self.schema_field_drag = None;
        self.new_table_editor = None;
    }

    /// 将指定标签的工作快照装载到扁平字段中，并重新加载当前表的行数据。
    pub(crate) fn restore_tab_state(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(index).cloned() else {
            return;
        };
        self.active_tab = index;
        self.clear_transient_ui();
        match tab {
            WorkspaceTab::Table(state) => {
                if state.table == NEW_TABLE_KEY {
                    self.active_table = Some(NEW_TABLE_KEY.to_string());
                    self.view = MainView::Schema;
                    self.new_table_editor = state.new_table.map(|editor| *editor);
                    if !self.schema_drafts.contains_key(NEW_TABLE_KEY) {
                        self.schema_drafts
                            .insert(NEW_TABLE_KEY.to_string(), default_new_table_draft());
                    }
                    self.editing = None;
                    self.table_desc_edit = None;
                    self.reveal_new_table_scrollbars(cx);
                    return;
                }
                self.last_table = Some(state.table.clone());
                self.active_table = Some(state.table);
                self.view = state.view;
                self.sort = state.sort;
                self.quick_filter = state.quick_filter;
                self.selected_pk = state.selected_pk;
                self.focus_field = state.focus_field;
                self.grid_selection = state.grid_selection.map(|selection| *selection);
                self.column_styles = state.column_styles;
                self.undo = *state.undo;
                let has_saved_scroll = state.scroll.0.borrow().base_handle.offset().y < px(0.);
                self.quick_filter_input.update(cx, |input, cx| {
                    input.set_value(self.quick_filter.clone(), window, cx)
                });
                self.grid_scroll = state.scroll;
                self.grid_hscroll = state.hscroll;
                self.reload_table();
                if !has_saved_scroll
                    && let Some(pk) = self.selected_pk.clone()
                    && let Some(table) = self.active_table_schema()
                    && let Some(row) = self.visible_row_index_for_pk(&table, &pk)
                {
                    self.grid_scroll.scroll_to_item(row, ScrollStrategy::Center);
                }
            }
            WorkspaceTab::Studio => {
                if self
                    .active_table
                    .as_deref()
                    .is_none_or(|name| self.catalog.find_table(name).is_none())
                {
                    self.active_table = self
                        .catalog
                        .tables_in_display_order()
                        .first()
                        .map(|table| table.name.clone());
                }
                self.view = MainView::Studio;
                self.editing = None;
                self.ensure_studio_selection();
            }
        }
        cx.notify();
    }

    pub(crate) fn switch_to_tab(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.tabs.len() || index == self.active_tab {
            return;
        }
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.save_active_tab_state();
        self.restore_tab_state(index, window, cx);
    }

    /// 打开（或激活）一张表的标签；保留该标签原有的筛选 / 排序 / 撤销状态。
    pub(crate) fn open_table_tab(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.catalog.find_table(name).is_none() {
            return false;
        }
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.table_name() == Some(name))
        {
            if index != self.active_tab {
                if !self.flush_pending_edits(cx) {
                    return false;
                }
                self.save_active_tab_state();
                self.restore_tab_state(index, window, cx);
            }
            cx.notify();
            return true;
        }
        if !self.flush_pending_edits(cx) {
            return false;
        }
        self.save_active_tab_state();
        self.tabs
            .push(WorkspaceTab::Table(TableTabState::new(name)));
        let index = self.tabs.len() - 1;
        self.restore_tab_state(index, window, cx);
        true
    }

    /// 侧栏 / 右键菜单的「打开」：激活标签并确保处于数据视图。
    pub(crate) fn activate_table(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open_table_tab(name, window, cx) {
            return;
        }
        if self.view != MainView::Table {
            self.view = MainView::Table;
            if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) {
                state.view = MainView::Table;
            }
            self.schema_field_drag = None;
            self.editing = None;
            self.table_desc_edit = None;
            cx.notify();
        }
    }

    /// 打开（或激活）唯一的对象 / 枚举库标签；不重复创建标签。
    pub(crate) fn open_studio_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Studio))
        {
            if index != self.active_tab {
                if !self.flush_pending_edits(cx) {
                    return;
                }
                self.save_active_tab_state();
                self.restore_tab_state(index, window, cx);
            } else {
                self.view = MainView::Studio;
                self.ensure_studio_selection();
                cx.notify();
            }
            return;
        }
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.save_active_tab_state();
        self.tabs.push(WorkspaceTab::Studio);
        let index = self.tabs.len() - 1;
        self.restore_tab_state(index, window, cx);
    }

    /// 从对象库返回最近的配置表标签；没有标签时打开目录中的第一张表。
    pub(crate) fn return_to_table_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let recent = self.last_table.as_deref().and_then(|name| {
            self.tabs
                .iter()
                .position(|tab| tab.table_name() == Some(name))
        });
        if let Some(index) = recent.or_else(|| {
            self.tabs.iter().position(
                |tab| matches!(tab, WorkspaceTab::Table(state) if state.table != NEW_TABLE_KEY),
            )
        }) {
            self.switch_to_tab(index, window, cx);
            return true;
        }
        if let Some(name) = self
            .catalog
            .tables_in_display_order()
            .first()
            .map(|table| table.name.clone())
        {
            self.open_table_tab(&name, window, cx);
            return true;
        }
        false
    }

    /// 从表结构草稿页回到同一张表的数据网格。
    pub(crate) fn show_table_data_view(&mut self, cx: &mut Context<Self>) {
        if self.view == MainView::Studio {
            return;
        }
        self.view = MainView::Table;
        if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) {
            state.view = MainView::Table;
        }
        self.schema_field_drag = None;
        self.editing = None;
        self.table_desc_edit = None;
        cx.notify();
    }

    pub(crate) fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len();
        if count <= 1 {
            return;
        }
        let next = (self.active_tab as isize + delta).rem_euclid(count as isize) as usize;
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.save_active_tab_state();
        self.restore_tab_state(next, window, cx);
    }

    pub(crate) fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return;
        }
        let closing_new_table =
            self.tabs.get(index).and_then(WorkspaceTab::table_name) == Some(NEW_TABLE_KEY);
        if closing_new_table {
            self.schema_drafts.remove(NEW_TABLE_KEY);
            if index == self.active_tab {
                self.new_table_editor = None;
            }
        }
        if index == self.active_tab {
            if !self.flush_pending_edits(cx) {
                return;
            }
            self.tabs.remove(index);
            let next = index.min(self.tabs.len() - 1);
            self.restore_tab_state(next, window, cx);
            return;
        }
        self.save_active_tab_state();
        self.tabs.remove(index);
        if index < self.active_tab {
            self.active_tab -= 1;
        }
        cx.notify();
    }

    pub(crate) fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab(self.active_tab, window, cx);
    }

    /// 表结构或数据迁移后，所有标签里的行级撤销快照都可能失效，统一清空。
    /// 只清空指定表的行级撤销历史；其它表的快照仍与新 Schema 兼容，保留。
    pub(crate) fn clear_row_history_for_table(&mut self, table_name: &str) {
        for tab in &mut self.tabs {
            if let WorkspaceTab::Table(state) = tab
                && state.table == table_name
            {
                state.undo.clear();
            }
        }
        if self.active_table.as_deref() == Some(table_name) {
            self.undo.clear();
        }
    }

    /// 表重命名后同步所有标签与撤销栈（撤销快照与旧表名绑定，必须一并失效）。
    pub(crate) fn retarget_table_tab(&mut self, old_name: &str, new_name: &str) {
        let mut active_changed = false;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if let WorkspaceTab::Table(state) = tab
                && state.table == old_name
            {
                state.table = new_name.to_string();
                state.undo.clear();
                active_changed |= index == self.active_tab;
            }
        }
        if self.active_table.as_deref() == Some(old_name) {
            self.active_table = Some(new_name.to_string());
            active_changed = true;
        }
        if self.last_table.as_deref() == Some(old_name) {
            self.last_table = Some(new_name.to_string());
        }
        if active_changed {
            self.undo.clear();
        }
    }

    /// 表删除成功后移除对应标签；若删的是当前标签则切到相邻标签，没有标签时回到对象库。
    pub(crate) fn remove_table_tabs(
        &mut self,
        table_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_active = self
            .tabs
            .get(self.active_tab)
            .and_then(WorkspaceTab::table_name)
            == Some(table_name);
        let active_before = self.active_tab;
        let mut removed_before = 0usize;
        let mut index = 0usize;
        while index < self.tabs.len() {
            if self.tabs[index].table_name() == Some(table_name) {
                if index < active_before {
                    removed_before += 1;
                }
                self.tabs.remove(index);
            } else {
                index += 1;
            }
        }
        if self.tabs.is_empty() {
            self.tabs.push(WorkspaceTab::Studio);
            self.restore_tab_state(0, window, cx);
            return;
        }
        self.active_tab = active_before
            .saturating_sub(removed_before)
            .min(self.tabs.len() - 1);
        if was_active {
            self.restore_tab_state(self.active_tab, window, cx);
        } else {
            cx.notify();
        }
    }

    /// 工作区标签栏：配置表 / 对象库，每个标签独立保留自己的编辑上下文。
    pub(crate) fn render_tab_strip(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let count = self.tabs.len();
        let mut tabs = div()
            .id("workspace-tabs")
            .flex()
            .flex_row()
            .items_stretch()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_x_scroll();

        for index in 0..count {
            let is_active = index == self.active_tab;
            let (title, icon_name, dirty, is_studio) = match &self.tabs[index] {
                WorkspaceTab::Studio => ("对象与枚举".to_string(), IconName::Shapes, false, true),
                WorkspaceTab::Table(state) => {
                    if state.table == NEW_TABLE_KEY {
                        let dirty = self
                            .schema_drafts
                            .get(NEW_TABLE_KEY)
                            .is_some_and(|draft| draft.is_dirty());
                        (
                            "新建配置表".to_string(),
                            IconName::TableProperties,
                            dirty,
                            false,
                        )
                    } else {
                        let view = if is_active { self.view } else { state.view };
                        let dirty = self
                            .schema_drafts
                            .get(&state.table)
                            .is_some_and(|draft| draft.is_dirty());
                        let icon_name = if view == MainView::Schema {
                            IconName::TableProperties
                        } else {
                            IconName::Table2
                        };
                        (state.table.clone(), icon_name, dirty, false)
                    }
                }
            };
            let fg = if is_active { p.text } else { p.text2 };
            let icon_color = if is_active { p.accent_text } else { p.muted };
            let title_font = if is_studio
                || matches!(&self.tabs[index], WorkspaceTab::Table(state) if state.table == NEW_TABLE_KEY)
            {
                UI_FONT
            } else {
                CODE_FONT
            };

            let mut tab = div()
                .id(SharedString::from(format!("workspace-tab-{index}")))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .h_full()
                .min_w(px(134.))
                .max_w(px(224.))
                .flex_none()
                .pl_3()
                .pr_2()
                .bg(if is_active { p.bg } else { p.topbar })
                .border_r_1()
                .border_color(p.border)
                .cursor_pointer()
                .when(is_active, |el| el.text_color(p.text))
                .hover(move |style| {
                    style
                        .bg(if is_active { p.bg } else { p.hover })
                        .text_color(p.text)
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.switch_to_tab(index, window, cx);
                }))
                .child(icon(icon_name, 14., icon_color))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .font_family(title_font)
                        .text_size(px(12.))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(fg)
                        .child(title),
                );
            if dirty {
                tab = tab.child(
                    div()
                        .id(SharedString::from(format!("workspace-tab-dirty-{index}")))
                        .flex_none()
                        .w(px(6.))
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(p.warn)
                        .tooltip(|_, cx| {
                            cx.new(|_| super::components::TextTooltip {
                                text: "表结构草稿有未保存更改",
                            })
                            .into()
                        }),
                );
            }
            if count > 1 {
                tab = tab.child(
                    div()
                        .id(SharedString::from(format!("workspace-tab-close-{index}")))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(22.))
                        .h(px(22.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_color(p.muted)
                        .hover(move |style| style.bg(p.hover).text_color(p.text))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, window, cx);
                        }))
                        .child(icon(IconName::X, 12., p.muted)),
                );
            }
            if is_active {
                tab = tab.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.))
                        .bg(p.accent),
                );
            }
            tabs = tabs.child(tab);
        }

        let new_table = icon_button("tab-new-table", "新建配置表  Ctrl+N", p)
            .on_click(cx.listener(|this, _, window, cx| {
                super::new_table::open_new_table_tab(this, window, cx);
            }))
            .child(icon(IconName::Plus, 14., p.text2))
            .test_support();

        div()
            .flex()
            .flex_row()
            .items_stretch()
            .w_full()
            .h(px(36.))
            .flex_none()
            .bg(p.topbar)
            .border_b_1()
            .border_color(p.border)
            .child(tabs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .border_l_1()
                    .border_color(p.border)
                    .child(new_table),
            )
            .into_any_element()
    }
}

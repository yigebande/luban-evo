//! 应用级命令注册表：菜单、快捷键与帮助页共用同一份命令定义，
//! 避免同一个动作在多个入口出现不一致的可用状态或行为。

use gpui_kit::*;

use super::app::{LubanEvoApp, MainView};
use super::dialog::Dialog;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppCommand {
    NewTable,
    NewFolder,
    CloseTab,
    NextTab,
    PrevTab,
    Undo,
    Redo,
    Search,
    ClearFilter,
    ToggleSidebar,
    ToggleInspector,
    OpenStudio,
    ShowTableData,
    OpenStructure,
    AddField,
    AddRow,
    ExpandAllFolders,
    CollapseAllFolders,
    LocateTable,
    SetThemeLight,
    SetThemeDark,
    Validate,
    ExportBytes,
    ScopeAll,
    ScopeClient,
    ScopeServer,
    Help,
}

/// 纯函数形式的 Ctrl/⌘ 快捷键映射，便于单独测试，不依赖 GPUI 事件分派。
pub(crate) fn command_for_shortcut(
    key: &str,
    control: bool,
    shift: bool,
    alt: bool,
) -> Option<AppCommand> {
    if !control || alt {
        return None;
    }
    match (key, shift) {
        ("k", _) => Some(AppCommand::Search),
        ("w", _) => Some(AppCommand::CloseTab),
        ("b", _) => Some(AppCommand::ToggleSidebar),
        ("tab", false) => Some(AppCommand::NextTab),
        ("tab", true) => Some(AppCommand::PrevTab),
        ("n", false) => Some(AppCommand::NewTable),
        ("n", true) => Some(AppCommand::NewFolder),
        ("i", true) => Some(AppCommand::ToggleInspector),
        ("enter", false) => Some(AppCommand::AddRow),
        ("z", false) => Some(AppCommand::Undo),
        ("z", true) => Some(AppCommand::Redo),
        ("y", _) => Some(AppCommand::Redo),
        _ => None,
    }
}

impl AppCommand {
    pub(crate) fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::NewTable => Some("Ctrl+N"),
            Self::NewFolder => Some("Ctrl+Shift+N"),
            Self::CloseTab => Some("Ctrl+W"),
            Self::NextTab => Some("Ctrl+Tab"),
            Self::PrevTab => Some("Ctrl+Shift+Tab"),
            Self::Undo => Some("Ctrl+Z"),
            Self::Redo => Some("Ctrl+Shift+Z"),
            Self::Search => Some("Ctrl+K"),
            Self::ToggleSidebar => Some("Ctrl+B"),
            Self::ToggleInspector => Some("Ctrl+Shift+I"),
            Self::AddRow => Some("Ctrl+Enter"),
            Self::Help => Some("F1"),
            _ => None,
        }
    }

    pub(crate) fn is_enabled(self, app: &LubanEvoApp) -> bool {
        let has_table = app
            .active_table
            .as_deref()
            .is_some_and(|name| app.catalog.find_table(name).is_some());
        let table_view = has_table && app.view != MainView::Studio;
        let table_data = has_table && app.view == MainView::Table;
        match self {
            Self::CloseTab | Self::NextTab | Self::PrevTab => app.tabs.len() > 1,
            Self::Undo => {
                app.view == MainView::Table
                    && app.undo.can_undo()
                    && app.editing.is_none()
                    && app.table_desc_edit.is_none()
            }
            Self::Redo => {
                app.view == MainView::Table
                    && app.undo.can_redo()
                    && app.editing.is_none()
                    && app.table_desc_edit.is_none()
            }
            Self::ClearFilter => table_data && !app.quick_filter.trim().is_empty(),
            Self::ToggleInspector => table_data && app.selected_pk.is_some(),
            Self::ShowTableData => has_table && app.view == MainView::Schema,
            Self::OpenStructure => table_view && app.view != MainView::Schema,
            Self::AddField => table_view,
            Self::AddRow => table_data,
            Self::LocateTable => table_view,
            Self::ExpandAllFolders | Self::CollapseAllFolders => !app.catalog.folders.is_empty(),
            Self::NewTable
            | Self::NewFolder
            | Self::Search
            | Self::ToggleSidebar
            | Self::OpenStudio
            | Self::SetThemeLight
            | Self::SetThemeDark
            | Self::Validate
            | Self::ExportBytes
            | Self::ScopeAll
            | Self::ScopeClient
            | Self::ScopeServer
            | Self::Help => true,
        }
    }

    pub(crate) fn is_checked(self, app: &LubanEvoApp) -> bool {
        match self {
            Self::ToggleSidebar => app.view != MainView::Studio && app.sidebar_open,
            Self::ToggleInspector => app.view == MainView::Table && app.inspector_open,
            Self::OpenStudio => app.view == MainView::Studio,
            Self::SetThemeLight => !app.dark,
            Self::SetThemeDark => app.dark,
            Self::ScopeAll => app.export_scope == crate::schema::ExportScope::All,
            Self::ScopeClient => app.export_scope == crate::schema::ExportScope::Client,
            Self::ScopeServer => app.export_scope == crate::schema::ExportScope::Server,
            _ => false,
        }
    }
}

impl LubanEvoApp {
    pub(crate) fn execute_command(
        &mut self,
        command: AppCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        if !command.is_enabled(self) {
            return;
        }
        if !matches!(command, AppCommand::Undo | AppCommand::Redo) && !self.flush_pending_edits(cx)
        {
            return;
        }
        match command {
            AppCommand::NewTable => super::dialog::open_new_table_dialog(self, window, cx),
            AppCommand::NewFolder => super::dialog::open_new_folder_dialog(self, None, window, cx),
            AppCommand::CloseTab => self.close_active_tab(window, cx),
            AppCommand::NextTab => self.cycle_tab(1, window, cx),
            AppCommand::PrevTab => self.cycle_tab(-1, window, cx),
            AppCommand::Undo => self.undo_row(window, cx),
            AppCommand::Redo => self.redo_row(window, cx),
            AppCommand::Search => self.open_search(window, cx),
            AppCommand::ClearFilter => {
                self.clear_quick_filter(window, cx);
            }
            AppCommand::ToggleSidebar => {
                if self.view == MainView::Studio {
                    self.sidebar_open = true;
                    self.return_to_table_tab(window, cx);
                } else {
                    self.sidebar_open = !self.sidebar_open;
                }
                cx.notify();
            }
            AppCommand::ToggleInspector => {
                self.inspector_open = !self.inspector_open;
                if !self.inspector_open {
                    self.focus_field = None;
                }
                cx.notify();
            }
            AppCommand::OpenStudio => self.open_studio_tab(window, cx),
            AppCommand::ShowTableData => self.show_table_data_view(cx),
            AppCommand::OpenStructure => {
                if let Some(table) = self.active_table.clone() {
                    self.open_table_structure(&table, window, cx);
                }
            }
            AppCommand::AddField => super::dialog::open_add_field_dialog(self, window, cx),
            AppCommand::AddRow => self.add_row(window, cx),
            AppCommand::ExpandAllFolders => {
                self.sidebar.expanded = super::app::all_folder_paths(&self.catalog);
                cx.notify();
            }
            AppCommand::CollapseAllFolders => {
                self.sidebar.expanded.clear();
                cx.notify();
            }
            AppCommand::LocateTable => {
                if let Some(table) = self.active_table.clone() {
                    self.locate_sidebar_table(&table);
                    self.sidebar_open = true;
                    cx.notify();
                }
            }
            AppCommand::SetThemeLight => self.set_theme(false, cx),
            AppCommand::SetThemeDark => self.set_theme(true, cx),
            AppCommand::Validate => self.validate_db(cx),
            AppCommand::ExportBytes => self.export_bytes(cx),
            AppCommand::ScopeAll => self.set_export_scope(crate::schema::ExportScope::All, cx),
            AppCommand::ScopeClient => {
                self.set_export_scope(crate::schema::ExportScope::Client, cx)
            }
            AppCommand::ScopeServer => {
                self.set_export_scope(crate::schema::ExportScope::Server, cx)
            }
            AppCommand::Help => {
                self.dialog = Some(Dialog::Help);
                cx.notify();
            }
        }
    }

    pub(crate) fn set_export_scope(
        &mut self,
        scope: crate::schema::ExportScope,
        cx: &mut Context<Self>,
    ) {
        self.export_scope = scope;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{AppCommand, command_for_shortcut};

    #[test]
    fn ctrl_shortcuts_map_to_expected_commands() {
        assert_eq!(
            command_for_shortcut("k", true, false, false),
            Some(AppCommand::Search)
        );
        assert_eq!(
            command_for_shortcut("tab", true, false, false),
            Some(AppCommand::NextTab)
        );
        assert_eq!(
            command_for_shortcut("tab", true, true, false),
            Some(AppCommand::PrevTab)
        );
        assert_eq!(
            command_for_shortcut("n", true, true, false),
            Some(AppCommand::NewFolder)
        );
        assert_eq!(
            command_for_shortcut("z", true, true, false),
            Some(AppCommand::Redo)
        );
        assert_eq!(
            command_for_shortcut("y", true, false, false),
            Some(AppCommand::Redo)
        );
    }

    #[test]
    fn shortcuts_require_control_and_do_not_steal_modified_keys() {
        assert_eq!(command_for_shortcut("k", false, false, false), None);
        assert_eq!(command_for_shortcut("k", true, false, true), None);
        assert_eq!(command_for_shortcut("i", true, false, false), None);
        assert_eq!(command_for_shortcut("f5", true, false, false), None);
    }
}

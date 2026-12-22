//! GPUI 可视化配置表编辑器的根应用：状态、数据重载、写入与回滚、主界面布局。
//! 默认白色工作台：高信息密度、克制的蓝色强调、紧凑树 + 数据网格 + 属性抽屉；可手动切换深色。

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use anyhow::Context as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::exporter::export_all_bytes_scoped;
use crate::proto_writer::ProtoWorkspace;
use crate::schema::{
    ExportScope, ExportTarget, FieldKind, ListItemKind, ScalarType, SchemaCatalog, TableSchema,
};
use crate::storage::{BacklinkHit, ConfigDb, GlobalSearchHit, LeafKind, SortDir};

use super::EditorConfig;
use super::components::{Button, CODE_FONT, UI_FONT, icon_button};
use super::dialog::Dialog;
use super::field_form::default_scalar_json;
use super::folder_actions::FolderContextMenu;
use super::overlays::{EnumPicker, ExportMenu, Overlay, RefPicker};
use super::schema_editor::{SchemaFieldDrop, TableSchemaDraft};
use super::table_actions::{TableContextMenu, TableDragPayload, TableDragPreview, TableDropHover};
use super::table_view::{
    GridColumn, GridKind, SortSpec, UndoEntry, build_grid_columns, get_json_path, json_val_plain,
    row_pk_display, set_json_path,
};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Hsla,
    pub sidebar: Hsla,
    pub panel: Hsla,
    pub topbar: Hsla,
    pub header: Hsla,
    pub row_alt: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_text: Hsla,
    pub success: Hsla,
    pub success_soft: Hsla,
    pub warn: Hsla,
    pub warn_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub export_c: Hsla,
    pub export_s: Hsla,
    pub export_both: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        // 暗石板 —— 参考 DBX 深色主题：低对比背景层次 + 蓝色强调
        Palette {
            dark: true,
            bg: c(0x0f131a),
            sidebar: c(0x11161f),
            panel: c(0x141a24),
            topbar: c(0x11161f),
            header: c(0x18202c),
            row_alt: c(0x121822),
            hover: c(0x1c2635),
            selected: c(0x1c3350),
            border: c(0x232d3d),
            border_strong: c(0x35445b),
            text: c(0xe6edf5),
            text2: c(0x9fb0c4),
            muted: c(0x6f8197),
            accent: c(0x3b82f6),
            accent_soft: c(0x1b2c45),
            accent_text: c(0x7db4ff),
            success: c(0x3fcf8e),
            success_soft: c(0x163a2c),
            warn: c(0xf0b455),
            warn_soft: c(0x46351b),
            danger: c(0xf87171),
            danger_soft: c(0x462126),
            export_c: c(0x67b7f7),
            export_s: c(0xf0b455),
            export_both: c(0x9eacc0),
        }
    } else {
        // 白色 —— 默认外观：纯白画布、近白侧栏与极浅的中性分层，蓝色只用于选中/强调。
        Palette {
            dark: false,
            bg: c(0xffffff),
            sidebar: c(0xfafafa),
            panel: c(0xffffff),
            topbar: c(0xffffff),
            header: c(0xf7f7f8),
            row_alt: c(0xfcfcfd),
            hover: c(0xf4f4f5),
            selected: c(0xebf3ff),
            border: c(0xe8e8eb),
            border_strong: c(0xd4d4d8),
            text: c(0x18181b),
            text2: c(0x52525b),
            muted: c(0x8a8a93),
            accent: c(0x2563eb),
            accent_soft: c(0xeff5ff),
            accent_text: c(0x1d4ed8),
            success: c(0x15804b),
            success_soft: c(0xe9f7ef),
            warn: c(0xa66212),
            warn_soft: c(0xfff5df),
            danger: c(0xc93c3c),
            danger_soft: c(0xfdeeee),
            export_c: c(0x1f65ae),
            export_s: c(0xa66212),
            export_both: c(0x52525b),
        }
    }
}

pub fn export_colors(p: &Palette, target: ExportTarget) -> (Hsla, Hsla) {
    match target {
        ExportTarget::Client => (p.accent_soft, p.export_c),
        ExportTarget::Server => (p.warn_soft, p.export_s),
        ExportTarget::Both => (
            if p.dark { c(0x202938) } else { c(0xf1f2f4) },
            p.export_both,
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    Table,
    Schema,
    Studio,
}

#[derive(Clone, PartialEq, Eq)]
pub enum StudioSelection {
    Object(String),
    Enum(String),
}

/// Schema 变更需要配套执行的 SQLite 迁移。所有分支都会先通过 proto 暂存校验，
/// 迁移失败时由 `persist_workspace_with_migration` 恢复 proto 与数据库文件。
pub(crate) enum WorkspaceDbMigration {
    None,
    Sync,
    RenameTable { old_name: String, new_name: String },
    DropTable { table_name: String },
    RebuildTable { table_name: String },
}

pub struct SearchState {
    pub open: bool,
    pub hits: Vec<GlobalSearchHit>,
    pub selected: usize,
    pub confirm_requested: bool,
}

pub struct SidebarState {
    pub expanded: HashSet<String>,
    pub filter: String,
    pub highlight: Option<(String, u8)>,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
}

pub struct CellEdit {
    pub pk: String,
    pub col_name: String,
    pub path: Vec<String>,
    pub scalar: ScalarType,
    pub input: Entity<InputState>,
}

pub struct TableDescEdit {
    pub table_name: String,
    pub input: Entity<InputState>,
}

pub struct LubanEvoApp {
    pub(crate) config: EditorConfig,
    pub(crate) catalog: SchemaCatalog,
    pub(crate) workspace: ProtoWorkspace,
    pub(crate) db: ConfigDb,
    pub(crate) dark: bool,
    pub(crate) palette: Palette,
    pub(crate) view: MainView,
    pub(crate) active_table: Option<String>,
    pub(crate) sidebar: SidebarState,
    pub(crate) sidebar_filter_input: Entity<InputState>,
    pub(crate) quick_filter_input: Entity<InputState>,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) search: SearchState,
    pub(crate) rows: Vec<JsonValue>,
    pub(crate) total_rows: usize,
    pub(crate) grid_columns: Vec<GridColumn>,
    pub(crate) display_names: BTreeMap<String, BTreeMap<String, String>>,
    pub(crate) backlinks: Vec<BacklinkHit>,
    pub(crate) row_counts: BTreeMap<String, usize>,
    pub(crate) sort: Option<SortSpec>,
    pub(crate) quick_filter: String,
    pub(crate) selected_pk: Option<String>,
    pub(crate) inspector_open: bool,
    pub(crate) focus_field: Option<String>,
    pub(crate) editing: Option<CellEdit>,
    pub(crate) table_desc_edit: Option<TableDescEdit>,
    pub(crate) studio_selected: Option<StudioSelection>,
    pub(crate) overlay: Option<Overlay>,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) context_menu: Option<TableContextMenu>,
    pub(crate) folder_context_menu: Option<FolderContextMenu>,
    pub(crate) drag_hover: Option<TableDropHover>,
    pub(crate) schema_drafts: BTreeMap<String, TableSchemaDraft>,
    pub(crate) schema_field_drop: Option<SchemaFieldDrop>,
    pub(crate) export_scope: ExportScope,
    pub(crate) undo: super::table_view::UndoStack,
    pub(crate) toast: Option<Toast>,
    pub(crate) _subs: Vec<Subscription>,
}

impl LubanEvoApp {
    pub fn new(
        cx: &mut Context<Self>,
        config: EditorConfig,
        initial_table: Option<String>,
        sidebar_filter_input: Entity<InputState>,
        quick_filter_input: Entity<InputState>,
        search_input: Entity<InputState>,
    ) -> anyhow::Result<Self> {
        let catalog = SchemaCatalog::load(&config.proto_dir, &config.tables_proto)?;
        let mut db = ConfigDb::open(&config.db_path)?;
        db.sync_schema(&catalog)?;
        let workspace = ProtoWorkspace::from_catalog(&catalog);

        let requested_missing = initial_table
            .as_deref()
            .is_some_and(|n| catalog.find_table(n).is_none());
        let missing_name = initial_table.clone().unwrap_or_default();
        let active_table = initial_table
            .as_ref()
            .filter(|n| catalog.find_table(n).is_some())
            .cloned()
            .or_else(|| {
                catalog
                    .tables_in_display_order()
                    .first()
                    .map(|t| t.name.clone())
            });

        let mut app = Self {
            config,
            catalog,
            workspace,
            db,
            dark: false,
            palette: palette(false),
            view: MainView::Table,
            active_table,
            sidebar: SidebarState {
                expanded: HashSet::new(),
                filter: String::new(),
                highlight: None,
            },
            sidebar_filter_input,
            quick_filter_input,
            search_input,
            search: SearchState {
                open: false,
                hits: Vec::new(),
                selected: 0,
                confirm_requested: false,
            },
            rows: Vec::new(),
            total_rows: 0,
            grid_columns: Vec::new(),
            display_names: BTreeMap::new(),
            backlinks: Vec::new(),
            row_counts: BTreeMap::new(),
            sort: None,
            quick_filter: String::new(),
            selected_pk: None,
            inspector_open: false,
            focus_field: None,
            editing: None,
            table_desc_edit: None,
            studio_selected: None,
            overlay: None,
            dialog: None,
            context_menu: None,
            folder_context_menu: None,
            drag_hover: None,
            schema_drafts: BTreeMap::new(),
            schema_field_drop: None,
            export_scope: ExportScope::All,
            undo: super::table_view::UndoStack::default(),
            toast: None,
            _subs: Vec::new(),
        };

        // 首屏默认展开全部目录（与 DBX 一样，打开就能看到库里的表）
        app.sidebar.expanded = all_folder_paths(&app.catalog);
        app.reload_row_counts();
        if app.active_table.is_some() {
            app.reload_table();
        } else {
            app.view = MainView::Studio;
        }
        app.ensure_studio_selection();

        // 订阅三个常驻输入框
        let search_sub = cx.subscribe(&app.search_input, |this, _state, event, cx| match event {
            InputEvent::Change => {
                this.refresh_global_search(cx);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                this.search.confirm_requested = true;
                cx.notify();
            }
            _ => {}
        });
        let quick_sub = cx.subscribe(&app.quick_filter_input, |this, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.quick_filter = state.read(cx).value().to_string();
                this.reload_table();
                cx.notify();
            }
        });
        let sidebar_sub = cx.subscribe(&app.sidebar_filter_input, |this, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.sidebar.filter = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        app._subs.extend([search_sub, quick_sub, sidebar_sub]);

        if requested_missing {
            app.set_toast(
                true,
                format!("未找到请求的表 {missing_name}，已打开默认表。"),
            );
        }
        if let Err(err) = app.db.validate_all(&app.catalog) {
            app.set_toast(true, format!("启动校验发现数据问题：{err:#}"));
        }
        Ok(app)
    }

    pub(crate) fn set_toast(&mut self, error: bool, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            error,
        });
    }

    pub(crate) fn reload_row_counts(&mut self) {
        let mut counts = BTreeMap::new();
        for t in &self.catalog.tables {
            counts.insert(
                t.name.clone(),
                self.db.table_row_count(&t.name).unwrap_or(0),
            );
        }
        self.row_counts = counts;
    }

    pub(crate) fn reload_table(&mut self) {
        self.editing = None;
        let Some(name) = self.active_table.clone() else {
            self.rows.clear();
            self.total_rows = 0;
            self.display_names.clear();
            self.backlinks.clear();
            self.grid_columns.clear();
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            self.rows.clear();
            self.total_rows = 0;
            self.grid_columns.clear();
            return;
        };
        let columns = build_grid_columns(&table);
        if let Some(sort) = &self.sort {
            if !columns
                .iter()
                .any(|c| c.col_name == sort.col_name && c.sortable)
            {
                self.sort = None;
            }
        }
        let sort_arg = self.sort.as_ref().map(|s| (s.col_name.clone(), s.dir));
        let mut rows = match self.db.query_rows_sorted(
            &self.catalog,
            &name,
            None,
            sort_arg.as_ref().map(|(c, d)| (c.as_str(), *d)),
        ) {
            Ok(rows) => rows,
            Err(_) => {
                self.sort = None;
                self.db
                    .query_rows_sorted(&self.catalog, &name, None, None)
                    .unwrap_or_default()
            }
        };
        let total_rows = rows.len();
        let quick = self.quick_filter.trim().to_lowercase();
        if !quick.is_empty() {
            rows.retain(|row| {
                let pk_text = row_pk_display(&table, row).to_lowercase();
                let name_match = row
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_lowercase().contains(&quick))
                    .unwrap_or(false);
                pk_text.contains(&quick) || name_match
            });
        }
        self.rows = rows;
        self.total_rows = total_rows;

        let mut display_names = BTreeMap::new();
        for t in &self.catalog.tables {
            let referenced = self
                .catalog
                .tables
                .iter()
                .any(|src| table_mentions_target(&src.fields, &t.name));
            if t.has_name_field() || referenced {
                if let Ok(map) = self.db.load_display_name_map(&self.catalog, &t.name) {
                    display_names.insert(t.name.clone(), map);
                }
            }
        }
        self.display_names = display_names;

        if let Some(sel) = self.selected_pk.clone() {
            let still_visible = self.rows.iter().any(|r| row_pk_display(&table, r) == sel);
            if !still_visible {
                self.selected_pk = None;
                self.focus_field = None;
                self.inspector_open = false;
                self.backlinks.clear();
            }
        }
        self.refresh_backlinks();
        self.grid_columns = columns;
        self.row_counts.insert(name, total_rows);
    }

    pub(crate) fn refresh_backlinks(&mut self) {
        self.backlinks.clear();
        if let (Some(name), Some(pk)) = (self.active_table.clone(), self.selected_pk.clone()) {
            if let Ok(hits) = self.db.find_backlinks(&self.catalog, &name, &pk) {
                self.backlinks = hits;
            }
        }
    }

    pub(crate) fn active_table_schema(&self) -> Option<TableSchema> {
        self.active_table
            .as_ref()
            .and_then(|n| self.catalog.find_table(n))
            .cloned()
    }

    pub(crate) fn refresh_global_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_input.read(cx).value().to_string();
        if q.trim().is_empty() {
            self.search.hits.clear();
            self.search.selected = 0;
            return;
        }
        match self.db.global_search(&self.catalog, &q, 40) {
            Ok(hits) => self.search.hits = hits,
            Err(err) => {
                self.search.hits.clear();
                self.set_toast(true, format!("搜索失败：{err:#}"));
            }
        }
        self.search.selected = 0;
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.open = true;
        self.search.hits.clear();
        self.search.selected = 0;
        self.search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.search_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search.open = false;
        self.search.hits.clear();
        cx.notify();
    }

    pub(crate) fn choose_search_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.confirm_requested = false;
        if let Some(hit) = self.search.hits.get(self.search.selected).cloned() {
            self.search.open = false;
            self.jump_to_row(&hit.table_name, &hit.pk_display, window, cx);
        }
    }

    pub(crate) fn jump_to_row(
        &mut self,
        table_name: &str,
        pk_display: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.catalog.find_table(table_name).is_none() {
            self.set_toast(true, format!("找不到目标表 {table_name}"));
            return;
        }
        let switching_table = self.active_table.as_deref() != Some(table_name);
        if switching_table {
            self.undo.clear();
        }
        self.view = MainView::Table;
        self.active_table = Some(table_name.to_string());
        self.sort = None;
        self.quick_filter.clear();
        self.quick_filter_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.selected_pk = Some(pk_display.to_string());
        self.focus_field = None;
        self.inspector_open = true;
        self.search.open = false;
        self.locate_sidebar_table(table_name);
        self.reload_table();
        if self.selected_pk.is_none() {
            self.set_toast(
                true,
                format!("在 {table_name} 中未找到主键为 {pk_display} 的行"),
            );
        }
        cx.notify();
    }

    pub(crate) fn locate_sidebar_table(&mut self, table_name: &str) {
        if let Some(tbl) = self.catalog.find_table(table_name) {
            // 只保留当前表的祖先目录展开：在长列表中天然把当前文件“定位”出来
            self.sidebar.expanded.clear();
            let mut cur = String::new();
            for seg in tbl.folder_segments() {
                if !cur.is_empty() {
                    cur.push('/');
                }
                cur.push_str(seg);
                self.sidebar.expanded.insert(cur.clone());
            }
            if !tbl.folder.is_empty() {
                self.sidebar.expanded.insert(tbl.folder.clone());
            }
            self.sidebar.highlight = Some((table_name.to_string(), 1));
        }
    }

    pub(crate) fn activate_table(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.catalog.find_table(name).is_none() {
            return;
        }
        let switching_table = self.active_table.as_deref() != Some(name);
        if switching_table {
            self.undo.clear();
        }
        self.view = MainView::Table;
        self.active_table = Some(name.to_string());
        self.sort = None;
        self.quick_filter.clear();
        self.quick_filter_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.selected_pk = None;
        self.focus_field = None;
        self.editing = None;
        self.table_desc_edit = None;
        self.inspector_open = false;
        self.overlay = None;
        self.reload_table();
        cx.notify();
    }

    pub(crate) fn select_row(
        &mut self,
        pk: String,
        focus_field: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.selected_pk.as_deref() != Some(pk.as_str()) {
            self.editing = None;
            self.backlinks.clear();
        }
        self.selected_pk = Some(pk);
        self.focus_field = focus_field;
        self.inspector_open = true;
        self.refresh_backlinks();
        cx.notify();
    }

    pub(crate) fn toggle_sort(&mut self, col_name: &str, cx: &mut Context<Self>) {
        let Some(col) = self
            .grid_columns
            .iter()
            .find(|c| c.col_name == col_name && c.sortable)
        else {
            return;
        };
        let col_name = col.col_name.clone();
        let next = match &self.sort {
            Some(s) if s.col_name == col_name => match s.dir {
                SortDir::Asc => Some(SortSpec {
                    col_name,
                    dir: SortDir::Desc,
                }),
                SortDir::Desc => None,
            },
            _ => Some(SortSpec {
                col_name,
                dir: SortDir::Asc,
            }),
        };
        self.sort = next;
        self.editing = None;
        self.reload_table();
        cx.notify();
    }

    pub(crate) fn commit_cell_value(
        &mut self,
        pk: &str,
        path: &[String],
        value: JsonValue,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = self.active_table.clone() else {
            return false;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return false;
        };
        let Some(mut row) = self
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == pk)
            .cloned()
        else {
            return false;
        };
        let before_row = row.clone();
        if !set_json_path(&mut row, path, value) {
            self.set_toast(true, "无法定位要修改的字段路径。");
            return false;
        }
        match self.db.upsert_row(&self.catalog, &name, &row) {
            Ok(_) => {
                self.undo.push(UndoEntry::Update {
                    table_name: name.clone(),
                    pk: pk.to_string(),
                    before: before_row,
                    after: row,
                    label: format!("编辑 {}", path.join(".")),
                });
                self.editing = None;
                self.reload_table();
                self.selected_pk = Some(pk.to_string());
                self.refresh_backlinks();
                self.set_toast(false, format!("已写入 {} 并通过全库校验。", path.join(".")));
                cx.notify();
                true
            }
            Err(err) => {
                self.set_toast(true, format!("写入失败：{err:#}"));
                cx.notify();
                false
            }
        }
    }

    pub(crate) fn start_cell_edit(
        &mut self,
        pk: &str,
        col_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(col) = self
            .grid_columns
            .iter()
            .find(|c| c.col_name == col_name)
            .cloned()
        else {
            return;
        };
        if col.primary_key {
            return;
        }
        let Some(row) = self
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == pk)
            .cloned()
        else {
            return;
        };
        let value = get_json_path(&row, &col.path)
            .cloned()
            .unwrap_or(JsonValue::Null);
        let Some(GridKind::Leaf(LeafKind::Scalar(st))) = Some(&col.kind) else {
            return;
        };
        if *st == ScalarType::Bytes {
            self.set_toast(true, "bytes 字段暂不支持在表格内编辑。");
            return;
        }
        if *st == ScalarType::Bool {
            let next = !value.as_bool().unwrap_or(false);
            self.commit_cell_value(pk, &col.path, JsonValue::Bool(next), cx);
            return;
        }
        let buffer = json_val_plain(&value);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(buffer));
        let sub = cx.subscribe(&input, |this, state, event, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.commit_inline_edit(cx);
            }
            InputEvent::Blur => {
                this.commit_inline_edit(cx);
            }
            _ => {
                let _ = state;
            }
        });
        self._subs.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some(CellEdit {
            pk: pk.to_string(),
            col_name: col.col_name.clone(),
            path: col.path.clone(),
            scalar: *st,
            input,
        });
        self.selected_pk = Some(pk.to_string());
        self.focus_field = None;
        self.refresh_backlinks();
        cx.notify();
    }

    pub(crate) fn commit_inline_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let raw = edit.input.read(cx).value().to_string();
        let Some(value) = super::table_view::parse_scalar_str(edit.scalar, &raw) else {
            self.set_toast(
                true,
                format!("无法解析为 {}：{}", edit.scalar.display_name(), raw.trim()),
            );
            return;
        };
        let pk = edit.pk.clone();
        let path = edit.path.clone();
        self.commit_cell_value(&pk, &path, value, cx);
    }

    /// 表页标题行里的表说明：点击后在原位变成输入框，Enter 或失焦保存。
    pub(crate) fn start_table_desc_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(table.desc.clone())
                .placeholder("表说明（可选）")
        });
        let sub = cx.subscribe(&input, |this, _state, event, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                this.commit_table_desc_edit(cx);
            }
            _ => {}
        });
        self._subs.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.table_desc_edit = Some(TableDescEdit {
            table_name: table.name.clone(),
            input,
        });
        cx.notify();
    }

    pub(crate) fn commit_table_desc_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.table_desc_edit.as_ref() else {
            return;
        };
        let table_name = edit.table_name.clone();
        let raw = edit.input.read(cx).value().trim().to_string();
        let Some(table) = self.catalog.find_table(&table_name).cloned() else {
            self.table_desc_edit = None;
            cx.notify();
            return;
        };
        if raw == table.desc {
            self.table_desc_edit = None;
            cx.notify();
            return;
        }
        let mut workspace = self.workspace.clone();
        let result: anyhow::Result<()> = (|| {
            workspace.update_table_meta(&table_name, table.folder.clone(), raw.clone())?;
            self.persist_workspace(workspace, false)
        })();
        match result {
            Ok(()) => {
                self.table_desc_edit = None;
                self.set_toast(false, format!("已更新 {table_name} 的表说明"));
            }
            Err(err) => self.set_toast(true, format!("保存表说明失败：{err:#}")),
        }
        cx.notify();
    }

    pub(crate) fn cancel_table_desc_edit(&mut self, cx: &mut Context<Self>) {
        self.table_desc_edit = None;
        cx.notify();
    }

    /// Apply one undo/redo entry directly to SQLite. Returns the primary key to select afterwards
    /// (or `None` when the row no longer exists, e.g. after undoing an insert).
    fn apply_history_entry(
        &mut self,
        entry: &UndoEntry,
        undo: bool,
    ) -> anyhow::Result<Option<String>> {
        match entry {
            UndoEntry::Update {
                table_name,
                pk,
                before,
                after,
                ..
            } => {
                let target = if undo { before } else { after };
                self.db.upsert_row(&self.catalog, table_name, target)?;
                Ok(Some(pk.clone()))
            }
            UndoEntry::Insert {
                table_name,
                pk,
                row,
                ..
            } => {
                if undo {
                    self.db.delete_row(&self.catalog, table_name, pk)?;
                    Ok(None)
                } else {
                    self.db.upsert_row(&self.catalog, table_name, row)?;
                    Ok(Some(pk.clone()))
                }
            }
            UndoEntry::Delete {
                table_name,
                pk,
                row,
                ..
            } => {
                if undo {
                    self.db.upsert_row(&self.catalog, table_name, row)?;
                    Ok(Some(pk.clone()))
                } else {
                    self.db.delete_row(&self.catalog, table_name, pk)?;
                    Ok(None)
                }
            }
        }
    }

    fn after_history_apply(
        &mut self,
        table_name: &str,
        select_pk: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = None;
        self.dialog = None;
        self.editing = None;
        self.table_desc_edit = None;
        self.view = MainView::Table;
        self.sort = None;
        self.quick_filter.clear();
        self.quick_filter_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        let switching_table = self.active_table.as_deref() != Some(table_name);
        self.active_table = Some(table_name.to_string());
        self.selected_pk = select_pk.map(|s| s.to_string());
        self.focus_field = None;
        self.inspector_open = select_pk.is_some();
        if self.catalog.find_table(table_name).is_some() {
            if switching_table {
                self.locate_sidebar_table(table_name);
            }
            self.reload_table();
            self.refresh_backlinks();
        }
        cx.notify();
    }

    /// Ctrl+Z / toolbar 撤销：回放最近一次行级编辑（更新字段 / 新增行 / 删除行）。
    pub(crate) fn undo_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some()
            || self.overlay.is_some()
            || self.search.open
            || self.editing.is_some()
        {
            return;
        }
        let Some(entry) = self.undo.pop_undo() else {
            self.set_toast(false, "没有可撤销的行编辑");
            cx.notify();
            return;
        };
        let table_name = entry.table_name().to_string();
        let message = format!("已撤销：{}", entry.label());
        match self.apply_history_entry(&entry, true) {
            Ok(select_pk) => {
                self.undo.push_redo(entry);
                self.after_history_apply(&table_name, select_pk.as_deref(), window, cx);
                self.set_toast(false, message);
            }
            Err(err) => {
                self.undo.push_undo_only(entry);
                self.set_toast(true, format!("撤销失败：{err:#}"));
            }
        }
        cx.notify();
    }

    /// Ctrl+Shift+Z / Ctrl+Y / toolbar 重做。
    pub(crate) fn redo_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some()
            || self.overlay.is_some()
            || self.search.open
            || self.editing.is_some()
        {
            return;
        }
        let Some(entry) = self.undo.pop_redo() else {
            self.set_toast(false, "没有可重做的行编辑");
            cx.notify();
            return;
        };
        let table_name = entry.table_name().to_string();
        let message = format!("已重做：{}", entry.label());
        match self.apply_history_entry(&entry, false) {
            Ok(select_pk) => {
                self.undo.push_undo_only(entry);
                self.after_history_apply(&table_name, select_pk.as_deref(), window, cx);
                self.set_toast(false, message);
            }
            Err(err) => {
                self.undo.push_redo(entry);
                self.set_toast(true, format!("重做失败：{err:#}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn open_enum_picker(
        &mut self,
        pk: &str,
        col: &GridColumn,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(GridKind::Leaf(LeafKind::Enum(en))) = Some(&col.kind) else {
            return;
        };
        let row = self.rows.iter().find(|r| row_pk_display(&table, r) == pk);
        let current = row
            .and_then(|r| get_json_path(r, &col.path))
            .map(json_val_plain)
            .unwrap_or_default();
        self.overlay = Some(Overlay::Enum(EnumPicker {
            table_name: table.name.clone(),
            pk: pk.to_string(),
            path: col.path.clone(),
            field_label: col.label.clone(),
            variants: en.variants.clone(),
            current,
        }));
        self.selected_pk = Some(pk.to_string());
        self.refresh_backlinks();
        cx.notify();
    }

    pub(crate) fn open_ref_picker(
        &mut self,
        pk: &str,
        path: &[String],
        field_label: &str,
        target_table: &str,
        target_field: &str,
        filter: &crate::schema::RefSchema,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let row = self.rows.iter().find(|r| row_pk_display(&table, r) == pk);
        let current = row
            .and_then(|r| get_json_path(r, path))
            .map(json_val_plain)
            .unwrap_or_default();
        let candidates = self
            .db
            .query_ref_candidates(&self.catalog, filter)
            .unwrap_or_default();
        self.overlay = Some(Overlay::Ref(RefPicker {
            table_name: table.name.clone(),
            pk: pk.to_string(),
            path: path.to_vec(),
            field_label: field_label.to_string(),
            target_table: target_table.to_string(),
            target_field: target_field.to_string(),
            filter_text: filter.raw_filter.clone(),
            candidates,
            current,
        }));
        let _ = window;
        self.selected_pk = Some(pk.to_string());
        self.refresh_backlinks();
        cx.notify();
    }

    pub(crate) fn open_export_menu(
        &mut self,
        table_name: &str,
        path: Vec<String>,
        label: String,
        current: ExportTarget,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Some(Overlay::Export(ExportMenu {
            table_name: table_name.to_string(),
            path,
            label,
            current,
        }));
        cx.notify();
    }

    pub(crate) fn set_field_export(
        &mut self,
        table_name: &str,
        path: &[String],
        export: ExportTarget,
        cx: &mut Context<Self>,
    ) {
        let mut ws = self.workspace.clone();
        if let Err(err) = ws.update_field_export_by_path(table_name, path, export) {
            self.set_toast(true, format!("修改导出端失败：{err:#}"));
            self.overlay = None;
            cx.notify();
            return;
        }
        match self.persist_workspace(ws, false) {
            Ok(()) => {
                self.overlay = None;
                self.set_toast(
                    false,
                    format!(
                        "已将 {} 的导出端设为 {}（已写回 proto）。",
                        path.join("."),
                        export.as_str()
                    ),
                );
            }
            Err(err) => {
                self.overlay = None;
                self.set_toast(true, format!("保存失败：{err:#}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn persist_workspace(
        &mut self,
        candidate: ProtoWorkspace,
        migrate_db: bool,
    ) -> anyhow::Result<()> {
        let migration = if migrate_db {
            WorkspaceDbMigration::Sync
        } else {
            WorkspaceDbMigration::None
        };
        self.persist_workspace_with_migration(candidate, migration)
    }

    pub(crate) fn persist_workspace_with_migration(
        &mut self,
        candidate: ProtoWorkspace,
        migration: WorkspaceDbMigration,
    ) -> anyhow::Result<()> {
        let old_workspace = self.workspace.clone();
        let old_catalog = self.catalog.clone();
        let game_path = self.config.proto_dir.join("game_config.proto");
        let tables_path = self.config.proto_dir.join(&self.config.tables_proto);
        let old_game = std::fs::read(&game_path).ok();
        let old_tables = std::fs::read(&tables_path).ok();
        let touches_db = !matches!(migration, WorkspaceDbMigration::None);
        let old_db_bytes = if touches_db {
            std::fs::read(&self.config.db_path).ok()
        } else {
            None
        };

        let attempt: anyhow::Result<SchemaCatalog> = (|| {
            let new_catalog =
                candidate.validate_and_save(&self.config.proto_dir, &self.config.tables_proto)?;
            match &migration {
                WorkspaceDbMigration::None => {}
                WorkspaceDbMigration::Sync => {
                    self.db.sync_schema(&new_catalog)?;
                    self.db.validate_all(&new_catalog)?;
                }
                WorkspaceDbMigration::RenameTable { old_name, new_name } => {
                    self.db
                        .rename_table(&new_catalog, old_name, new_name)
                        .with_context(|| format!("重命名数据库表 {old_name} → {new_name} 失败"))?;
                    self.db.validate_all(&new_catalog)?;
                }
                WorkspaceDbMigration::DropTable { table_name } => {
                    self.db
                        .drop_table(&old_catalog, &new_catalog, table_name)
                        .with_context(|| format!("删除数据库表 {table_name} 失败"))?;
                    self.db.validate_all(&new_catalog)?;
                }
                WorkspaceDbMigration::RebuildTable { table_name } => {
                    self.db
                        .migrate_table_schema(&old_catalog, &new_catalog, table_name)
                        .with_context(|| format!("重建配置表 {table_name} 的 SQLite 结构失败"))?;
                    self.db.validate_all(&new_catalog)?;
                }
            }
            Ok(new_catalog)
        })();

        match attempt {
            Ok(new_catalog) => {
                self.catalog = new_catalog;
                self.workspace = candidate;
                // Row snapshots in the undo stack may no longer match the schema after a schema edit.
                self.undo.clear();
                self.after_schema_changed();
                Ok(())
            }
            Err(err) => {
                if let Some(bytes) = &old_game {
                    let _ = std::fs::write(&game_path, bytes);
                }
                if let Some(bytes) = &old_tables {
                    let _ = std::fs::write(&tables_path, bytes);
                }
                if let Some(bytes) = &old_db_bytes {
                    if let Ok(placeholder) = ConfigDb::open_in_memory() {
                        let old_conn = std::mem::replace(&mut self.db, placeholder);
                        drop(old_conn);
                    }
                    let _ = std::fs::write(&self.config.db_path, bytes);
                    if let Ok(db) = ConfigDb::open(&self.config.db_path) {
                        self.db = db;
                    }
                }
                self.catalog = old_catalog;
                self.workspace = old_workspace;
                self.after_schema_changed();
                Err(err)
            }
        }
    }

    pub(crate) fn after_schema_changed(&mut self) {
        self.reload_row_counts();
        let active_missing = self
            .active_table
            .as_ref()
            .is_some_and(|n| self.catalog.find_table(n).is_none());
        if active_missing || self.active_table.is_none() {
            self.active_table = self
                .catalog
                .tables_in_display_order()
                .first()
                .map(|t| t.name.clone());
            self.selected_pk = None;
            self.inspector_open = false;
        }
        self.ensure_studio_selection();
        self.sync_schema_drafts();
        if let Some(table_name) = self.active_table.clone() {
            self.sidebar.expanded = all_folder_paths(&self.catalog);
            let _ = table_name;
        }
        self.reload_table();
        self.overlay = None;
    }

    pub(crate) fn ensure_studio_selection(&mut self) {
        let valid = match &self.studio_selected {
            Some(StudioSelection::Object(name)) => {
                self.catalog.value_objects.iter().any(|o| o.name == *name)
            }
            Some(StudioSelection::Enum(proto_name)) => self
                .catalog
                .enums
                .iter()
                .any(|e| e.proto_type_name == *proto_name),
            None => false,
        };
        if !valid {
            self.studio_selected = self
                .catalog
                .value_objects
                .first()
                .map(|o| StudioSelection::Object(o.name.clone()))
                .or_else(|| {
                    self.catalog
                        .enums
                        .first()
                        .map(|e| StudioSelection::Enum(e.proto_type_name.clone()))
                });
        }
    }

    // ---------------------------------------------------------------------
    // 行 / 默认值 / 校验 / 导出
    // ---------------------------------------------------------------------

    pub(crate) fn build_default_row(
        &self,
        table: &TableSchema,
        pk_override: Option<JsonValue>,
    ) -> anyhow::Result<JsonValue> {
        let mut map = JsonMap::new();
        for field in &table.fields {
            if field.primary_key {
                if let Some(pk) = &pk_override {
                    map.insert(field.name.clone(), pk.clone());
                } else if field.auto_increment {
                    // 省略主键，让 SQLite AUTOINCREMENT 分配。
                } else {
                    anyhow::bail!(
                        "表 {} 的主键 {} 未启用自增，请提供主键值后再新增行",
                        table.name,
                        field.name
                    );
                }
                continue;
            }
            map.insert(
                field.name.clone(),
                self.default_json_for_field(&field.name, &field.kind)?,
            );
        }
        Ok(JsonValue::Object(map))
    }

    pub(crate) fn default_json_for_field(
        &self,
        field_label: &str,
        kind: &FieldKind,
    ) -> anyhow::Result<JsonValue> {
        match kind {
            FieldKind::Scalar(st) => Ok(default_scalar_json(*st)),
            FieldKind::Enum(en) => Ok(JsonValue::String(
                en.variants
                    .iter()
                    .find(|(_, n)| *n == 0)
                    .or_else(|| en.variants.first())
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default(),
            )),
            FieldKind::Ref(r) => {
                let candidates = self.db.query_ref_candidates(&self.catalog, r)?;
                candidates
                    .into_iter()
                    .next()
                    .map(|c| c.pk_json)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "字段 `{field_label}` 是必填引用（→ {}.{}），但目标表没有满足过滤条件的候选行；请先创建目标表数据。",
                            r.target_table,
                            r.target_field
                        )
                    })
            }
            FieldKind::Object(obj) => {
                let mut map = JsonMap::new();
                for sub in &obj.fields {
                    map.insert(
                        sub.name.clone(),
                        self.default_json_for_field(
                            &format!("{field_label}.{}", sub.name),
                            &sub.kind,
                        )?,
                    );
                }
                Ok(JsonValue::Object(map))
            }
            FieldKind::List(_) => Ok(JsonValue::Array(Vec::new())),
        }
    }

    pub(crate) fn insert_default_row(
        &mut self,
        table: &TableSchema,
        pk_override: Option<JsonValue>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        let row = self.build_default_row(table, pk_override)?;
        let pk_json = self.db.upsert_row(&self.catalog, &table.name, &row)?;
        let pk_display = json_val_plain(&pk_json);
        let mut stored_row = row.clone();
        if let Some(obj) = stored_row.as_object_mut() {
            obj.insert(table.primary_key_field.clone(), pk_json.clone());
        }
        self.undo.push(UndoEntry::Insert {
            table_name: table.name.clone(),
            pk: pk_display.clone(),
            row: stored_row,
            label: format!("新增行 #{pk_display}"),
        });
        self.quick_filter.clear();
        self.reload_table();
        self.selected_pk = Some(pk_display.clone());
        self.focus_field = None;
        self.inspector_open = true;
        self.refresh_backlinks();
        cx.notify();
        Ok(pk_display)
    }

    pub(crate) fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        if table.primary_key_auto_increment {
            match self.insert_default_row(&table, None, cx) {
                Ok(pk) => self.set_toast(false, format!("已新增行 #{pk}（自增主键）")),
                Err(err) => self.set_toast(true, format!("新增行失败：{err:#}")),
            }
            cx.notify();
        } else {
            super::dialog::open_new_row_dialog(self, &table.name, window, cx);
        }
    }

    pub(crate) fn validate_db(&mut self, cx: &mut Context<Self>) {
        match self.db.validate_all(&self.catalog) {
            Ok(_) => {
                let rows: usize = self.row_counts.values().sum();
                self.set_toast(
                    false,
                    format!(
                        "全库校验通过 · {} 张表 · {} 行数据",
                        self.catalog.tables.len(),
                        rows
                    ),
                );
            }
            Err(err) => self.set_toast(true, format!("校验失败：{err:#}")),
        }
        cx.notify();
    }

    pub(crate) fn export_bytes(&mut self, cx: &mut Context<Self>) {
        let out_dir = PathBuf::from("build/bytes");
        match export_all_bytes_scoped(&self.db, &self.catalog, &out_dir, self.export_scope) {
            Ok(manifest) => {
                let bytes: usize = manifest.tables.iter().map(|t| t.byte_size).sum();
                self.set_toast(
                    false,
                    format!(
                        "已导出 {} 张表（范围 {}，{} 字节）→ {}",
                        manifest.tables.len(),
                        manifest.target,
                        bytes,
                        out_dir.display()
                    ),
                );
            }
            Err(err) => self.set_toast(true, format!("导出失败：{err:#}")),
        }
        cx.notify();
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.dark = !self.dark;
        self.palette = palette(self.dark);
        super::components::set_active_palette(self.palette);
        super::components::sync_gpui_theme(self.dark, &self.palette, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 全局键盘快捷键
    // ---------------------------------------------------------------------

    pub(crate) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_lowercase();
        let mods = event.keystroke.modifiers;
        if (mods.control || mods.platform) && key == "k" {
            self.open_search(window, cx);
            return;
        }
        if (mods.control || mods.platform) && !mods.alt && key == "z" {
            if mods.shift {
                self.redo_row(window, cx);
            } else {
                self.undo_row(window, cx);
            }
            return;
        }
        if (mods.control || mods.platform) && !mods.alt && key == "y" {
            self.redo_row(window, cx);
            return;
        }
        if key == "escape" {
            if self.folder_context_menu.is_some() {
                self.folder_context_menu = None;
                cx.notify();
            } else if self.context_menu.is_some() {
                self.context_menu = None;
                cx.notify();
            } else if self.overlay.is_some() {
                if matches!(self.overlay.as_ref(), Some(Overlay::ListItem(_))) {
                    self.cancel_list_item_edit(cx);
                } else {
                    self.overlay = None;
                    cx.notify();
                }
            } else if self.dialog.is_some() {
                self.dialog = None;
                cx.notify();
            } else if self.search.open {
                self.close_search(cx);
            } else if self.editing.is_some() {
                self.editing = None;
                cx.notify();
            } else if self.table_desc_edit.is_some() {
                self.cancel_table_desc_edit(cx);
            }
            return;
        }
        if self.search.open && !self.search.hits.is_empty() {
            if key == "down" {
                self.search.selected = (self.search.selected + 1).min(self.search.hits.len() - 1);
                cx.notify();
            } else if key == "up" {
                self.search.selected = self.search.selected.saturating_sub(1);
                cx.notify();
            }
        }
    }
}

pub fn all_folder_paths(catalog: &SchemaCatalog) -> HashSet<String> {
    catalog.all_folders().into_iter().collect()
}

pub fn table_mentions_target(fields: &[crate::schema::FieldSchema], target: &str) -> bool {
    fields
        .iter()
        .any(|f| field_mentions_target(&f.kind, target))
}

pub fn field_mentions_target(kind: &FieldKind, target: &str) -> bool {
    match kind {
        FieldKind::Ref(r) => r.target_table == target,
        FieldKind::Object(obj) => table_mentions_target(&obj.fields, target),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Ref(r) => r.target_table == target,
            ListItemKind::Object(obj) => table_mentions_target(&obj.fields, target),
            _ => false,
        },
        _ => false,
    }
}

pub(crate) fn table_folder_label(t: &TableSchema) -> String {
    if t.folder.is_empty() {
        "未分组".to_string()
    } else {
        t.folder.clone()
    }
}

// -------------------------------------------------------------------------
// GPUI 渲染
// -------------------------------------------------------------------------

impl Render for LubanEvoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.search.confirm_requested) {
            self.choose_search_hit(window, cx);
        }
        if let Some((_, frames)) = &mut self.sidebar.highlight {
            if *frames > 0 {
                *frames = frames.saturating_sub(1);
                window.request_animation_frame();
            } else {
                self.sidebar.highlight = None;
            }
        }
        let p = self.palette;
        super::components::set_active_palette(p);
        let topbar = self.render_topbar(cx);
        let sidebar = self.render_sidebar(cx);
        let main = self.render_main(window, cx);
        let status = self.render_statusbar();
        let inspector = if self.view == MainView::Table && self.inspector_open {
            Some(self.render_inspector(window, cx))
        } else {
            None
        };
        let overlays = self.render_overlays(window, cx);
        let dialog = self.render_dialog(window, cx);
        let context_menu = self.render_table_context_menu(window, cx);
        let folder_context_menu = self.render_folder_context_menu(window, cx);

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text)
            .font_family(UI_FONT)
            .text_size(px(13.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_down(event, window, cx);
            }))
            .child(topbar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(sidebar)
                    .child(main)
                    .when_some(inspector, |el, inspector| el.child(inspector)),
            )
            .child(status)
            .children(overlays)
            .when_some(dialog, |el, dialog| el.child(dialog))
            .when_some(context_menu, |el, menu| el.child(menu))
            .when_some(folder_context_menu, |el, menu| el.child(menu))
    }
}

impl LubanEvoApp {
    fn render_topbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let breadcrumb = match self.view {
            MainView::Studio => "对象 / 枚举库".to_string(),
            MainView::Table | MainView::Schema => match self.active_table_schema() {
                Some(t) => {
                    let mut parts: Vec<String> =
                        t.folder_segments().iter().map(|s| s.to_string()).collect();
                    parts.push(t.name.clone());
                    if self.view == MainView::Schema {
                        parts.push("表结构".to_string());
                    }
                    parts.join("  /  ")
                }
                None => "配置表".to_string(),
            },
        };
        let scope = self.export_scope;

        let mut right = div().flex().flex_row().items_center().gap_2().flex_none();
        right = right.child(
            Button::new("top-search")
                .outline()
                .small()
                .label("⌕ 搜索  Ctrl K")
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
        );
        right = right.child(div().w(px(1.)).h(px(18.)).bg(p.border));
        for (label, s) in [
            ("全部", ExportScope::All),
            ("前端 c", ExportScope::Client),
            ("后端 s", ExportScope::Server),
        ] {
            let selected = scope == s;
            let mut b = Button::new(SharedString::from(format!("scope-{label}")))
                .small()
                .label(label);
            b = if selected { b.primary() } else { b.ghost() };
            right = right.child(b.on_click(cx.listener(move |this, _, _, cx| {
                this.export_scope = s;
                cx.notify();
            })));
        }
        right = right.child(
            Button::new("top-validate")
                .ghost()
                .small()
                .label("✓ 校验")
                .on_click(cx.listener(|this, _, _, cx| this.validate_db(cx))),
        );
        right = right.child(
            Button::new("top-export")
                .outline()
                .small()
                .label("⇩ 导出 .bytes")
                .on_click(cx.listener(|this, _, _, cx| this.export_bytes(cx))),
        );
        right = right.child(
            Button::new("top-theme")
                .ghost()
                .small()
                .label(if self.dark {
                    "☀ 亮色"
                } else {
                    "☾ 暗色"
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
        );

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .h(px(44.))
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
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(6.))
                            .bg(p.accent)
                            .text_color(rgb(0xffffff))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .child("LE"),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child("luban-evo"),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(p.border))
                    .child(
                        div()
                            .text_color(p.text2)
                            .text_size(px(12.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(breadcrumb),
                    ),
            )
            .child(right)
            .into_any_element()
    }

    fn render_statusbar(&mut self) -> AnyElement {
        let p = self.palette;
        let (text, color, dot) = match &self.toast {
            Some(t) if t.error => (t.text.clone(), p.danger, p.danger),
            Some(t) => (t.text.clone(), p.text2, p.success),
            None => (
                format!("就绪 · SQLite {}", self.config.db_path.display()),
                p.muted,
                p.success,
            ),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(26.))
            .px_3()
            .bg(p.topbar)
            .border_t_1()
            .border_color(p.border)
            .text_size(px(11.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(6.)).h(px(6.)).rounded(px(3.)).bg(dot))
                    .child(div().text_color(color).child(text)),
            )
            .into_any_element()
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let filter = self.sidebar.filter.trim().to_lowercase();
        let active = self.active_table.clone();
        let view = self.view;
        let expanded = self.sidebar.expanded.clone();
        let highlight = self.sidebar.highlight.clone();
        let row_counts = self.row_counts.clone();
        let catalog = self.catalog.clone();

        let mut tree = FolderNode::default();
        if filter.is_empty() {
            for folder in &catalog.folders {
                let segments: Vec<&str> = folder.split('/').collect();
                tree.insert_folder(&segments);
            }
        }
        for tbl in catalog.tables_in_display_order() {
            if !filter.is_empty() {
                let hit = tbl.name.to_lowercase().contains(&filter)
                    || tbl.desc.to_lowercase().contains(&filter)
                    || tbl.folder.to_lowercase().contains(&filter);
                if !hit {
                    continue;
                }
            }
            tree.insert(&tbl.folder_segments(), tbl.name.clone());
        }
        let force_expand = !filter.is_empty();

        let mut list = div()
            .id("sidebar-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_0()
            .pt_1()
            .on_aux_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.is_right_click() {
                    this.open_root_context_menu(event.position(), window, cx);
                }
            }));
        list = list.child(self.render_folder_tree(
            cx,
            0,
            "",
            &tree,
            &expanded,
            force_expand,
            active.as_deref(),
            view == MainView::Studio,
            &row_counts,
            highlight.as_ref(),
        ));

        let obj_count = catalog.value_objects.len();
        let enum_count = catalog.enums.len();
        let studio_active = view == MainView::Studio;
        let root_drop_active =
            cx.has_active_drag() && self.drag_hover == Some(TableDropHover::RootFolder);

        div()
            .flex()
            .flex_col()
            .w(px(252.))
            .flex_none()
            .h_full()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(p.muted)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("数据库  DATABASE"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(10.))
                                            .text_color(p.success)
                                            .child(
                                                div()
                                                    .w(px(5.))
                                                    .h(px(5.))
                                                    .rounded(px(3.))
                                                    .bg(p.success),
                                            )
                                            .child("已连接"),
                                    )
                                    .child(
                                        icon_button("sidebar-new-table", "新建表", p)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                super::dialog::open_new_table_dialog(
                                                    this, window, cx,
                                                );
                                            }))
                                            .child(
                                                Icon::new(gpui_kit::assets::IconName::FilePlus)
                                                    .with_size(px(15.))
                                                    .text_color(p.text2),
                                            ),
                                    )
                                    .child(
                                        icon_button("sidebar-new-folder", "新建目录", p)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                super::dialog::open_new_folder_dialog(
                                                    this, None, window, cx,
                                                );
                                            }))
                                            .child(
                                                Icon::new(gpui_kit::assets::IconName::FolderPlus)
                                                    .with_size(px(15.))
                                                    .text_color(p.text2),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_2()
                            .rounded(px(7.))
                            .bg(p.panel)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(26.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .bg(p.accent_soft)
                                    .text_color(p.accent_text)
                                    .child("▣"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(12.5))
                                            .child("config.db"),
                                    )
                                    .child(
                                        div()
                                            .text_color(p.muted)
                                            .text_size(px(10.5))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child("SQLite · luban-evo local"),
                                    ),
                            ),
                    )
                    .child(
                        Input::new(&self.sidebar_filter_input)
                            .small()
                            .cleanable(true)
                            .w_full(),
                    )
                    .child(
                        div()
                            .id("sidebar-root-drop")
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt_1()
                            .px_1()
                            .rounded(px(4.))
                            .when(root_drop_active, |el| el.bg(p.accent_soft))
                            .on_drag_move(cx.listener(
                                |this, event: &DragMoveEvent<TableDragPayload>, _, cx| {
                                    if !event.bounds.contains(&event.event.position) {
                                        return;
                                    }
                                    let next = Some(TableDropHover::RootFolder);
                                    if this.drag_hover != next {
                                        this.drag_hover = next;
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_drop(cx.listener(|this, drag: &TableDragPayload, _, cx| {
                                this.finish_table_drag(&drag.table_name, cx);
                            }))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.muted)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("配置表  ·  {} 张", catalog.tables.len())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("sidebar-expand")
                                            .ghost()
                                            .small()
                                            .compact()
                                            .label("展开")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sidebar.filter.clear();
                                                this.sidebar.expanded =
                                                    all_folder_paths(&this.catalog);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("sidebar-collapse")
                                            .ghost()
                                            .small()
                                            .compact()
                                            .label("收起")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sidebar.expanded.clear();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("sidebar-locate")
                                            .ghost()
                                            .small()
                                            .compact()
                                            .label("◎ 定位")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(active) = this.active_table.clone() {
                                                    this.locate_sidebar_table(&active);
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(div().h(px(1.)).w_full().bg(p.border))
            .child(list)
            .child(
                div().border_t_1().border_color(p.border).p_2().child(
                    div()
                        .id("open-studio")
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_2()
                        .rounded(px(7.))
                        .cursor_pointer()
                        .when(studio_active, |el| el.bg(p.accent_soft))
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.view = MainView::Studio;
                            this.ensure_studio_selection();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_color(p.accent_text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("◇ 对象 / 枚举库"),
                        )
                        .child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(10.5))
                                .child(format!("{obj_count} 对象 · {enum_count} 枚举")),
                        ),
                ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_folder_tree(
        &mut self,
        cx: &mut Context<Self>,
        depth: usize,
        prefix: &str,
        node: &FolderNode,
        expanded: &HashSet<String>,
        force_expand: bool,
        active_table: Option<&str>,
        studio_active: bool,
        row_counts: &BTreeMap<String, usize>,
        highlight: Option<&(String, u8)>,
    ) -> AnyElement {
        let p = self.palette;
        let dragging = cx.has_active_drag();
        let drop_hover = self.drag_hover.clone();
        let mut col = div().flex().flex_col().gap_0().w_full();
        for (folder_name, child) in &node.children {
            let full_path = if prefix.is_empty() {
                folder_name.clone()
            } else {
                format!("{prefix}/{folder_name}")
            };
            let is_expanded = force_expand || expanded.contains(&full_path);
            let count = child.total_tables();
            let path_for_click = full_path.clone();
            let path_for_menu = full_path.clone();
            let folder_drop_path = full_path.clone();
            let folder_drop_hover =
                dragging && drop_hover == Some(TableDropHover::InFolder(full_path.clone()));
            let arrow = if is_expanded { "▾" } else { "▸" };
            col = col.child(
                div()
                    .id(SharedString::from(format!("folder-{full_path}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .h(px(25.))
                    .pl(px(10. + depth as f32 * 14.))
                    .pr_2()
                    .cursor_pointer()
                    .rounded(px(4.))
                    .when(folder_drop_hover, |el| el.bg(p.accent_soft))
                    .hover(|s| s.bg(p.hover))
                    .child(div().text_color(p.muted).text_size(px(10.)).child(arrow))
                    .child(
                        div()
                            .text_color(p.text2)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(folder_name.clone()),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .text_color(p.muted)
                            .text_size(px(10.))
                            .child(count.to_string()),
                    )
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<TableDragPayload>, _, cx| {
                            if !event.bounds.contains(&event.event.position) {
                                return;
                            }
                            let next = Some(TableDropHover::InFolder(folder_drop_path.clone()));
                            if this.drag_hover != next {
                                this.drag_hover = next;
                                cx.notify();
                            }
                        },
                    ))
                    .on_drop(cx.listener(|this, drag: &TableDragPayload, _, cx| {
                        this.finish_table_drag(&drag.table_name, cx);
                    }))
                    .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.is_right_click() {
                            cx.stop_propagation();
                            this.open_folder_context_menu(
                                &path_for_menu,
                                event.position(),
                                window,
                                cx,
                            );
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.sidebar.expanded.contains(&path_for_click) {
                            this.sidebar.expanded.remove(&path_for_click);
                        } else {
                            this.sidebar.expanded.insert(path_for_click.clone());
                        }
                        cx.notify();
                    })),
            );
            if is_expanded {
                col = col.child(self.render_folder_tree(
                    cx,
                    depth + 1,
                    &full_path,
                    child,
                    expanded,
                    force_expand,
                    active_table,
                    studio_active,
                    row_counts,
                    highlight,
                ));
            }
        }
        for table_name in &node.tables {
            let is_active = !studio_active && active_table == Some(table_name.as_str());
            let is_pulsing = highlight.is_some_and(|(n, _)| n == table_name);
            let count = row_counts.get(table_name).copied().unwrap_or(0);
            let is_drop_before = dragging
                && matches!(
                    drop_hover.as_ref(),
                    Some(TableDropHover::OnTable { table_name: target, before: true })
                        if target == table_name
                );
            let is_drop_after = dragging
                && matches!(
                    drop_hover.as_ref(),
                    Some(TableDropHover::OnTable { table_name: target, before: false })
                        if target == table_name
                );
            let is_drop_target = is_drop_before || is_drop_after;
            let desc = self
                .catalog
                .find_table(table_name)
                .map(|t| t.desc.clone())
                .unwrap_or_default();
            let name_for_click = table_name.clone();
            let name_for_context = table_name.clone();
            let name_for_hover = table_name.clone();
            col = col.child(
                div()
                    .id(SharedString::from(format!("table-{table_name}")))
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(27.))
                    .pl(px(22. + depth as f32 * 14.))
                    .pr_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(p.selected))
                    .when(is_pulsing, |el| {
                        el.bg(p.accent_soft).border_l_1().border_color(p.accent)
                    })
                    .when(is_drop_target, |el| el.bg(p.accent_soft))
                    .hover(|s| s.bg(if is_active { p.selected } else { p.hover }))
                    .on_drag(
                        TableDragPayload {
                            table_name: table_name.clone(),
                        },
                        |drag: &TableDragPayload, offset, _, cx| {
                            cx.stop_propagation();
                            cx.new(|_| TableDragPreview {
                                label: drag.table_name.clone(),
                                offset,
                            })
                        },
                    )
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<TableDragPayload>, _, cx| {
                            if !event.bounds.contains(&event.event.position) {
                                return;
                            }
                            let dragged = event.drag(cx).table_name.clone();
                            let next = if dragged == name_for_hover {
                                None
                            } else {
                                let pointer_y = f32::from(event.event.position.y);
                                let center_y = f32::from(event.bounds.origin.y)
                                    + f32::from(event.bounds.size.height) * 0.5;
                                Some(TableDropHover::OnTable {
                                    table_name: name_for_hover.clone(),
                                    before: pointer_y < center_y,
                                })
                            };
                            if this.drag_hover != next {
                                this.drag_hover = next;
                                cx.notify();
                            }
                        },
                    ))
                    .on_drop(cx.listener(|this, drag: &TableDragPayload, _, cx| {
                        this.finish_table_drag(&drag.table_name, cx);
                    }))
                    .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.is_right_click() {
                            cx.stop_propagation();
                            this.open_table_context_menu(
                                &name_for_context,
                                event.position(),
                                window,
                                cx,
                            );
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_table(&name_for_click, window, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(if is_active { p.accent_text } else { p.muted })
                            .child("▤"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(12.))
                            .font_family(CODE_FONT)
                            .text_color(if is_active { p.accent_text } else { p.text })
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(table_name.clone()),
                    )
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_size(px(10.))
                            .font_family(CODE_FONT)
                            .child(count.to_string()),
                    )
                    .when(is_drop_before, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(14.))
                                .right(px(4.))
                                .h(px(2.))
                                .rounded(px(1.))
                                .bg(p.accent),
                        )
                    })
                    .when(is_drop_after, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(14.))
                                .right(px(4.))
                                .h(px(2.))
                                .rounded(px(1.))
                                .bg(p.accent),
                        )
                    }),
            );
            let _ = &desc;
        }
        col.into_any_element()
    }
}

#[derive(Default)]
pub struct FolderNode {
    pub children: BTreeMap<String, FolderNode>,
    pub tables: Vec<String>,
}

impl FolderNode {
    pub fn insert_folder(&mut self, segments: &[&str]) {
        if let Some((first, rest)) = segments.split_first() {
            self.children
                .entry((*first).to_string())
                .or_default()
                .insert_folder(rest);
        }
    }

    pub fn insert(&mut self, segments: &[&str], table_name: String) {
        if let Some((first, rest)) = segments.split_first() {
            self.children
                .entry((*first).to_string())
                .or_default()
                .insert(rest, table_name);
        } else {
            self.tables.push(table_name);
        }
    }

    pub fn total_tables(&self) -> usize {
        self.tables.len()
            + self
                .children
                .values()
                .map(FolderNode::total_tables)
                .sum::<usize>()
    }
}

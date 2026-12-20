//! 可视化编辑器根应用：把 Schema（proto 表头）、SQLite 表内容与对象树/枚举库编织成
//! 一张可编辑的多维表格。所有写操作都走 “校验 → 落盘/落库 → 失败回滚” 的原子路径。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::anyhow;
use eframe::egui::{self, Align, Frame, Key, Layout, Margin, RichText, Stroke, Ui};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::exporter::export_all_bytes_scoped;
use crate::proto_writer::ProtoWorkspace;
use crate::schema::{
    ExportScope, ExportTarget, FieldKind, ListItemKind, ScalarType, SchemaCatalog, TableSchema,
};
use crate::storage::{ConfigDb, GlobalSearchHit, LeafKind, SortDir};

use super::EditorConfig;
use super::dialogs::Dialogs;
use super::inspector::{
    InspectorAction, default_scalar_json, json_val_plain, render_row_inspector,
};
use super::search::{GlobalSearchState, render_global_search};
use super::sidebar::{SidebarAction, SidebarState, render_sidebar};
use super::studio::{StudioAction, StudioState, render_studio};
use super::table_view::{
    CellEdit, EditKind, GridColumn, SortSpec, TableAction, TableViewState, build_grid_columns,
    get_json_path, render_table_view, row_pk_display, set_json_path,
};
use super::theme::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    Table,
    Studio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Info,
    Success,
    Error,
}

pub(crate) struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub expires_at: Instant,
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
    pub(crate) table: TableViewState,
    pub(crate) grid_columns: Vec<GridColumn>,
    pub(crate) search: GlobalSearchState,
    pub(crate) inspector_open: bool,
    pub(crate) studio: StudioState,
    pub(crate) dialogs: Dialogs,
    pub(crate) row_counts: BTreeMap<String, usize>,
    pub(crate) export_scope: ExportScope,
    pub(crate) toast: Option<Toast>,
}

impl LubanEvoApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: EditorConfig,
        initial_table: Option<String>,
    ) -> anyhow::Result<Self> {
        theme::setup_fonts(&cc.egui_ctx);

        let catalog = SchemaCatalog::load(&config.proto_dir, &config.tables_proto)?;
        let mut db = ConfigDb::open(&config.db_path)?;
        // 首次启动或 proto 新增表/列时，无损对齐 SQLite 结构（不删除已有列）。
        db.sync_schema(&catalog)?;
        let workspace = ProtoWorkspace::from_catalog(&catalog);

        let palette = Palette::daylight();
        theme::apply_theme(&cc.egui_ctx, &palette);

        let requested_missing = initial_table
            .as_deref()
            .is_some_and(|n| catalog.find_table(n).is_none());
        let missing_name = initial_table.clone().unwrap_or_default();
        let active_table = initial_table
            .as_ref()
            .filter(|n| catalog.find_table(n).is_some())
            .cloned()
            .or_else(|| catalog.tables.first().map(|t| t.name.clone()));

        let mut app = Self {
            config,
            catalog,
            workspace,
            db,
            dark: false,
            palette,
            view: MainView::Table,
            active_table,
            sidebar: SidebarState::new(),
            table: TableViewState::default(),
            grid_columns: Vec::new(),
            search: GlobalSearchState::default(),
            inspector_open: false,
            studio: StudioState::default(),
            dialogs: Dialogs::default(),
            row_counts: BTreeMap::new(),
            export_scope: ExportScope::All,
            toast: None,
        };

        app.reload_row_counts();
        if app.active_table.is_some() {
            app.reload_table();
        } else {
            app.view = MainView::Studio;
        }
        app.sidebar.ensure_initialized(&app.catalog);
        app.studio.ensure_valid(&app.catalog);

        if requested_missing {
            app.set_toast(
                ToastKind::Info,
                format!("未找到请求的表 {}，已打开默认表。", missing_name),
            );
        }

        // 启动时做一次只读校验提示；不阻塞进入编辑器。
        let startup_check = app.db.validate_all(&app.catalog);
        if let Err(err) = startup_check {
            app.set_toast(ToastKind::Error, format!("启动校验发现数据问题：{err:#}"));
        }

        Ok(app)
    }

    // ---------------------------------------------------------------------
    // 状态与数据重载
    // ---------------------------------------------------------------------

    pub(crate) fn set_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let secs = match kind {
            ToastKind::Error => 9,
            ToastKind::Success => 4,
            ToastKind::Info => 5,
        };
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            expires_at: Instant::now() + Duration::from_secs(secs),
        });
    }

    fn expire_toast(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if let Some(t) = &self.toast {
            if now >= t.expires_at {
                self.toast = None;
            } else {
                ctx.request_repaint_after(t.expires_at.saturating_duration_since(now));
            }
        }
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

    /// 重载当前表：排序（SQLite ORDER BY）→ 当前表快速筛选（主键 ID / name）→ 外键名字映射与反向引用。
    pub(crate) fn reload_table(&mut self) {
        self.table.editing = None;

        let Some(name) = self.active_table.clone() else {
            self.table.rows.clear();
            self.table.total_rows = 0;
            self.table.display_names.clear();
            self.table.backlinks.clear();
            self.grid_columns.clear();
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            self.table.rows.clear();
            self.table.total_rows = 0;
            self.grid_columns.clear();
            return;
        };

        let columns = build_grid_columns(&table);
        if let Some(sort) = &self.table.sort {
            let valid = columns
                .iter()
                .any(|c| c.col_name == sort.col_name && c.sortable);
            if !valid {
                self.table.sort = None;
            }
        }

        let sort_arg = self
            .table
            .sort
            .as_ref()
            .map(|s| (s.col_name.clone(), s.dir));
        let mut rows = match self.db.query_rows_sorted(
            &self.catalog,
            &name,
            None,
            sort_arg.as_ref().map(|(c, d)| (c.as_str(), *d)),
        ) {
            Ok(rows) => rows,
            Err(_) => {
                self.table.sort = None;
                self.db
                    .query_rows_sorted(&self.catalog, &name, None, None)
                    .unwrap_or_default()
            }
        };
        let total_rows = rows.len();

        let quick = self.table.quick_filter.trim().to_lowercase();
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
        self.table.rows = rows;
        self.table.total_rows = total_rows;

        // 外键显示名称映射：每张有 name 或作为引用目标的表都缓存 pk -> 名称。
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
        self.table.display_names = display_names;

        if let Some(sel) = self.table.selected_pk.clone() {
            let still_visible = self
                .table
                .rows
                .iter()
                .any(|r| row_pk_display(&table, r) == sel);
            if !still_visible {
                self.table.selected_pk = None;
                self.table.focus_field = None;
                self.inspector_open = false;
                self.table.backlinks.clear();
            }
        }
        self.refresh_backlinks();
        self.grid_columns = columns;
        self.row_counts.insert(name, total_rows);
    }

    pub(crate) fn refresh_backlinks(&mut self) {
        self.table.backlinks.clear();
        if let (Some(name), Some(pk)) = (self.active_table.clone(), self.table.selected_pk.clone())
            && let Ok(hits) = self.db.find_backlinks(&self.catalog, &name, &pk)
        {
            self.table.backlinks = hits;
        }
    }

    /// 保存候选工作区：先做 staging 编译 → 写入 proto →（可选）SQLite 同步与全库校验。
    /// 任一步失败时恢复真实的 .proto 文件与 SQLite 备份，保证界面状态与磁盘一致。
    pub(crate) fn persist_workspace(
        &mut self,
        candidate: ProtoWorkspace,
        migrate_db: bool,
    ) -> anyhow::Result<()> {
        let old_workspace = self.workspace.clone();
        let old_catalog = self.catalog.clone();
        let game_path = self.config.proto_dir.join("game_config.proto");
        let tables_path = self.config.proto_dir.join(&self.config.tables_proto);
        let old_game = std::fs::read(&game_path).ok();
        let old_tables = std::fs::read(&tables_path).ok();
        let old_db_bytes = if migrate_db {
            std::fs::read(&self.config.db_path).ok()
        } else {
            None
        };

        let attempt: anyhow::Result<SchemaCatalog> = (|| {
            let new_catalog =
                candidate.validate_and_save(&self.config.proto_dir, &self.config.tables_proto)?;
            if migrate_db {
                self.db.sync_schema(&new_catalog)?;
                self.db.validate_all(&new_catalog)?;
            }
            Ok(new_catalog)
        })();

        match attempt {
            Ok(new_catalog) => {
                self.catalog = new_catalog;
                self.workspace = candidate;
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
                    // 先释放旧连接，写回备份后再重新打开。
                    let placeholder = ConfigDb::open_in_memory()?;
                    let old_conn = std::mem::replace(&mut self.db, placeholder);
                    drop(old_conn);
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
            self.active_table = self.catalog.tables.first().map(|t| t.name.clone());
            self.table.selected_pk = None;
            self.inspector_open = false;
        }
        self.studio.ensure_valid(&self.catalog);
        self.sidebar.ensure_initialized(&self.catalog);
        self.reload_table();
    }

    /// 切换到一张表（重置筛选、排序、选中与详情状态）。
    pub(crate) fn activate_table(&mut self, name: &str) {
        if self.catalog.find_table(name).is_none() {
            return;
        }
        self.view = MainView::Table;
        self.active_table = Some(name.to_string());
        self.table.sort = None;
        self.table.quick_filter.clear();
        self.table.selected_pk = None;
        self.table.editing = None;
        self.table.focus_field = None;
        self.table.scroll_to_pk = None;
        self.inspector_open = false;
        self.reload_table();
    }

    // ---------------------------------------------------------------------
    // eframe 根 UI
    // ---------------------------------------------------------------------

    fn render_top_bar(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let mut validate_clicked = false;
        let mut export_clicked = false;
        let mut search_clicked = false;
        let mut theme_clicked = false;

        let breadcrumb = match self.view {
            MainView::Studio => "对象 / 枚举库".to_string(),
            MainView::Table => match self
                .active_table
                .as_deref()
                .and_then(|n| self.catalog.find_table(n))
            {
                Some(t) => {
                    let mut parts: Vec<String> =
                        t.folder_segments().iter().map(|s| s.to_string()).collect();
                    parts.push(t.name.clone());
                    parts.join("  /  ")
                }
                None => "配置表".to_string(),
            },
        };

        egui::Panel::top("luban_topbar")
            .frame(
                Frame::new()
                    .fill(palette.bg_topbar)
                    .inner_margin(Margin::symmetric(16, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("luban-evo")
                            .strong()
                            .size(16.5)
                            .color(palette.accent_text),
                    );
                    ui.label(RichText::new("/").color(palette.text_muted).size(12.0));
                    ui.label(
                        RichText::new(breadcrumb)
                            .size(12.5)
                            .color(palette.text_secondary),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let theme_label = if self.dark {
                            "☀ 亮色"
                        } else {
                            "☾ 暗色"
                        };
                        if ui
                            .button(RichText::new(theme_label).size(12.0))
                            .on_hover_text("切换暖纸白 / 暗石板主题")
                            .clicked()
                        {
                            theme_clicked = true;
                        }
                        if ui
                            .button(RichText::new("校验").size(12.0))
                            .on_hover_text("全库校验：外键 / 引用条件 / 枚举 / 空引用")
                            .clicked()
                        {
                            validate_clicked = true;
                        }
                        if ui
                            .button(RichText::new("导出 .bytes").size(12.0))
                            .on_hover_text("按当前导出端范围生成 Protobuf 二进制文件到 build/bytes")
                            .clicked()
                        {
                            export_clicked = true;
                        }
                        egui::ComboBox::from_id_salt("luban_export_scope")
                            .width(108.0)
                            .selected_text(RichText::new(scope_short(self.export_scope)).size(12.0))
                            .show_ui(ui, |ui| {
                                for scope in
                                    [ExportScope::All, ExportScope::Client, ExportScope::Server]
                                {
                                    ui.selectable_value(
                                        &mut self.export_scope,
                                        scope,
                                        scope_long(scope),
                                    );
                                }
                            })
                            .response
                            .on_hover_text(
                                "导出范围：全部字段 / 前端 c / 后端 s（与表头导出端下拉联动）",
                            );
                        let search_btn = egui::Button::new(
                            RichText::new("全局搜索  Ctrl K")
                                .size(12.0)
                                .color(palette.text_secondary),
                        )
                        .fill(palette.bg_canvas)
                        .stroke(Stroke::new(1.0, palette.border_hairline));
                        if ui
                            .add(search_btn)
                            .on_hover_text(
                                "按主键 ID 或 name 跨全表索引搜索；结果只展示主键 ID 与 name",
                            )
                            .clicked()
                        {
                            search_clicked = true;
                        }
                    });
                });
            });

        if search_clicked {
            self.search.open_palette();
        }
        if validate_clicked {
            self.validate_db();
        }
        if export_clicked {
            self.export_bytes();
        }
        if theme_clicked {
            self.dark = !self.dark;
            self.palette = if self.dark {
                Palette::midnight()
            } else {
                Palette::daylight()
            };
            theme::apply_theme(ui.ctx(), &self.palette);
        }
    }

    fn render_status_bar(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        egui::Panel::bottom("luban_statusbar")
            .frame(
                Frame::new()
                    .fill(palette.bg_topbar)
                    .inner_margin(Margin::symmetric(16, 5)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(t) = &self.toast {
                        let color = match t.kind {
                            ToastKind::Success => palette.success,
                            ToastKind::Error => palette.danger,
                            ToastKind::Info => palette.text_secondary,
                        };
                        ui.label(RichText::new(&t.text).size(11.5).color(color));
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "就绪 · SQLite {}",
                                self.config.db_path.display()
                            ))
                            .size(11.0)
                            .color(palette.text_muted),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(
                                "Ctrl+K 全局搜索 · 双击基本类型/枚举格就地编辑 · 表头下拉修改导出端",
                            )
                            .size(10.5)
                            .color(palette.text_muted),
                        );
                    });
                });
            });
    }

    fn render_inspector_panel(&mut self, ui: &mut Ui) {
        if self.view != MainView::Table || !self.inspector_open {
            return;
        }
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let Some(pk) = self.table.selected_pk.clone() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return;
        };
        let Some(row) = self
            .table
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == pk)
            .cloned()
        else {
            self.inspector_open = false;
            return;
        };

        let palette = self.palette;
        let mut action: Option<InspectorAction> = None;
        {
            let catalog = &self.catalog;
            let db = &self.db;
            let display_names = &self.table.display_names;
            let backlinks = &self.table.backlinks;
            let focus_field = self.table.focus_field.as_deref();
            egui::Panel::right("luban_inspector")
                .default_size(382.0)
                .min_size(330.0)
                .max_size(620.0)
                .resizable(true)
                .frame(
                    Frame::new()
                        .fill(palette.bg_canvas)
                        .inner_margin(Margin::symmetric(12, 10)),
                )
                .show(ui, |ui| {
                    action = render_row_inspector(
                        ui,
                        &palette,
                        catalog,
                        db,
                        &table,
                        &row,
                        display_names,
                        backlinks,
                        focus_field,
                    );
                });
        }
        if let Some(action) = action {
            self.handle_inspector_action(action);
        }
    }

    // ---------------------------------------------------------------------
    // 动作处理：表视图 / 详情 / 侧边栏 / 工作室 / 全局搜索
    // ---------------------------------------------------------------------

    fn handle_table_actions(&mut self, actions: Vec<TableAction>) {
        for action in actions {
            match action {
                TableAction::SelectRow {
                    pk_display,
                    focus_field,
                } => {
                    self.select_row(pk_display, focus_field);
                }
                TableAction::StartEdit {
                    pk_display,
                    col_name,
                } => self.start_cell_edit(&pk_display, &col_name),
                TableAction::CommitCell {
                    pk_display,
                    path,
                    value,
                } => self.commit_cell_edit(&pk_display, &path, value),
                TableAction::CancelCellEdit => {
                    self.table.editing = None;
                }
                TableAction::ToggleSort { col_name } => self.toggle_sort(&col_name),
                TableAction::QuickFilterChanged => {
                    self.table.editing = None;
                    self.reload_table();
                }
                TableAction::AddRow => self.add_row(),
                TableAction::OpenAddField => {
                    if let Some(name) = self.active_table.clone() {
                        self.open_add_field_dialog(&name);
                    }
                }
                TableAction::EditTableMeta => {
                    if let Some(name) = self.active_table.clone() {
                        self.open_table_meta_dialog(&name);
                    }
                }
                TableAction::EditField { path } => {
                    if path.len() == 1
                        && let Some(name) = self.active_table.clone()
                    {
                        self.open_edit_field_dialog(&name, &path[0]);
                    }
                }
                TableAction::SetExport { path, export } => self.set_field_export(&path, export),
            }
        }
    }

    fn handle_sidebar_action(&mut self, action: SidebarAction) {
        match action {
            SidebarAction::SelectTable(name) => self.activate_table(&name),
            SidebarAction::OpenNewTable => self.open_new_table_dialog(),
            SidebarAction::OpenObjectStudio => {
                self.view = MainView::Studio;
                self.studio.ensure_valid(&self.catalog);
            }
            SidebarAction::EditTableMeta(name) => self.open_table_meta_dialog(&name),
        }
    }

    fn handle_studio_action(&mut self, action: StudioAction) {
        match action {
            StudioAction::Select(sel) => self.studio.selected = Some(sel),
            StudioAction::NewEnum => self.open_new_enum_dialog(),
            StudioAction::NewObject => self.open_new_object_dialog(),
            StudioAction::EditEnum(proto_name) => self.open_edit_enum_dialog(&proto_name),
            StudioAction::AddObjectField(name) => self.open_add_object_field_dialog(&name),
            StudioAction::OpenTable(name) => self.activate_table(&name),
        }
    }

    fn handle_search_hit(&mut self, hit: GlobalSearchHit) {
        self.jump_to_row(&hit.table_name, &hit.pk_display);
    }

    fn select_row(&mut self, pk_display: String, focus_field: Option<String>) {
        if self.table.selected_pk.as_deref() != Some(pk_display.as_str()) {
            self.table.editing = None;
            self.table.backlinks.clear();
        }
        self.table.selected_pk = Some(pk_display);
        self.table.focus_field = focus_field;
        self.inspector_open = true;
        self.refresh_backlinks();
    }

    fn start_cell_edit(&mut self, pk_display: &str, col_name: &str) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return;
        };
        let Some(row) = self
            .table
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == pk_display)
            .cloned()
        else {
            return;
        };
        let Some(col) = self.grid_columns.iter().find(|c| c.col_name == col_name) else {
            return;
        };
        if col.primary_key {
            return;
        }
        let kind = match &col.kind {
            super::table_view::GridKind::Leaf(LeafKind::Scalar(st)) if *st != ScalarType::Bytes => {
                EditKind::Scalar(*st)
            }
            super::table_view::GridKind::Leaf(LeafKind::Enum(en)) => EditKind::Enum(en.clone()),
            _ => return,
        };
        let value = get_json_path(&row, &col.path)
            .cloned()
            .unwrap_or(JsonValue::Null);
        let buffer = match &kind {
            EditKind::Enum(_) => value.as_str().unwrap_or("").to_string(),
            EditKind::Scalar(_) => json_val_plain(&value),
        };
        self.table.editing = Some(CellEdit {
            pk_display: pk_display.to_string(),
            col_name: col_name.to_string(),
            path: col.path.clone(),
            kind,
            buffer,
            error: None,
            needs_focus: true,
        });
        self.table.selected_pk = Some(pk_display.to_string());
        self.table.focus_field = None;
        self.refresh_backlinks();
    }

    fn commit_cell_edit(&mut self, pk_display: &str, path: &[String], value: JsonValue) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return;
        };
        let Some(mut row) = self
            .table
            .rows
            .iter()
            .find(|r| row_pk_display(&table, r) == pk_display)
            .cloned()
        else {
            self.table.editing = None;
            return;
        };
        if !set_json_path(&mut row, path, value) {
            self.set_toast(ToastKind::Error, "无法定位要修改的字段路径。");
            return;
        }
        match self.db.upsert_row(&self.catalog, &name, &row) {
            Ok(_) => {
                self.table.editing = None;
                self.reload_table();
                self.table.selected_pk = Some(pk_display.to_string());
                self.refresh_backlinks();
                self.set_toast(
                    ToastKind::Success,
                    format!("已写入 {} 并通过全库校验。", path.join(".")),
                );
            }
            Err(err) => {
                if let Some(edit) = self.table.editing.as_mut() {
                    edit.error = Some(format!("写入失败：{err:#}"));
                    edit.needs_focus = true;
                }
                self.set_toast(ToastKind::Error, format!("写入失败：{err:#}"));
            }
        }
    }

    fn toggle_sort(&mut self, col_name: &str) {
        let Some(col) = self
            .grid_columns
            .iter()
            .find(|c| c.col_name == col_name && c.sortable)
        else {
            return;
        };
        let col_name = col.col_name.clone();
        let next = match &self.table.sort {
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
        self.table.sort = next;
        self.table.editing = None;
        self.reload_table();
    }

    fn add_row(&mut self) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            return;
        };
        if table.primary_key_auto_increment {
            match self.insert_default_row(&table, None) {
                Ok(pk) => self.set_toast(ToastKind::Success, format!("已新增行 #{pk}（自增主键）")),
                Err(err) => self.set_toast(ToastKind::Error, format!("新增行失败：{err:#}")),
            }
        } else {
            self.open_new_row_dialog(&name);
        }
    }

    /// 按表头为一行填充默认值；引用字段自动取第一个满足过滤条件的候选（没有则明确报错）。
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

    fn default_json_for_field(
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
                        anyhow!(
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

    /// 插入一行默认值（自增主键传 None；非自增主键传 Some(pk)）。成功后选中并滚动到新行。
    pub(crate) fn insert_default_row(
        &mut self,
        table: &TableSchema,
        pk_override: Option<JsonValue>,
    ) -> anyhow::Result<String> {
        let row = self.build_default_row(table, pk_override)?;
        let pk_json = self.db.upsert_row(&self.catalog, &table.name, &row)?;
        let pk_display = json_val_plain(&pk_json);
        self.table.quick_filter.clear();
        self.reload_table();
        self.table.selected_pk = Some(pk_display.clone());
        self.table.focus_field = None;
        self.table.scroll_to_pk = Some(pk_display.clone());
        self.inspector_open = true;
        self.refresh_backlinks();
        Ok(pk_display)
    }

    fn jump_to_row(&mut self, table_name: &str, pk_display: &str) {
        if self.catalog.find_table(table_name).is_none() {
            self.set_toast(ToastKind::Error, format!("找不到目标表 {table_name}"));
            return;
        }
        self.view = MainView::Table;
        self.active_table = Some(table_name.to_string());
        self.table.sort = None;
        self.table.quick_filter.clear();
        self.table.editing = None;
        self.table.selected_pk = Some(pk_display.to_string());
        self.table.focus_field = None;
        self.table.scroll_to_pk = Some(pk_display.to_string());
        self.inspector_open = true;
        self.sidebar.locate_table(&self.catalog, table_name);
        self.reload_table();
        if self.table.selected_pk.is_none() {
            self.set_toast(
                ToastKind::Error,
                format!("在 {} 中未找到主键为 {pk_display} 的行", table_name),
            );
        }
        if let Some(name) = self.active_table.clone()
            && let Some(table) = self.catalog.find_table(&name).cloned()
            && let Some(row) = self
                .table
                .rows
                .iter()
                .find(|r| row_pk_display(&table, r) == pk_display)
        {
            let _ = row; // 选中与滚动已由 reload_table / scroll_to_pk 完成
        }
    }

    fn handle_inspector_action(&mut self, action: InspectorAction) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        match action {
            InspectorAction::CommitRow(row) => {
                match self.db.upsert_row(&self.catalog, &name, &row) {
                    Ok(_) => {
                        self.reload_table();
                        self.refresh_backlinks();
                        self.set_toast(ToastKind::Success, "已保存行修改并同步校验。");
                    }
                    Err(err) => {
                        self.set_toast(ToastKind::Error, format!("保存失败：{err:#}"));
                    }
                }
            }
            InspectorAction::JumpToRow {
                table_name,
                pk_display,
            } => self.jump_to_row(&table_name, &pk_display),
            InspectorAction::DeleteRow(pk) => match self.db.delete_row(&self.catalog, &name, &pk) {
                Ok(n) => {
                    self.table.selected_pk = None;
                    self.table.focus_field = None;
                    self.inspector_open = false;
                    self.reload_table();
                    self.set_toast(
                        ToastKind::Success,
                        format!("已从 {name} 删除 {n} 行（主键 {pk}）。"),
                    );
                }
                Err(err) => {
                    self.set_toast(ToastKind::Error, format!("删除失败：{err:#}"));
                }
            },
            InspectorAction::Close => {
                self.inspector_open = false;
                self.table.focus_field = None;
            }
        }
    }

    fn set_field_export(&mut self, path: &[String], export: ExportTarget) {
        let Some(name) = self.active_table.clone() else {
            return;
        };
        let mut ws = self.workspace.clone();
        if let Err(err) = ws.update_field_export_by_path(&name, path, export) {
            self.set_toast(ToastKind::Error, format!("修改导出端失败：{err:#}"));
            return;
        }
        match self.persist_workspace(ws, false) {
            Ok(()) => self.set_toast(
                ToastKind::Success,
                format!(
                    "已将 {} 的导出端设为 {}（已写回 proto）。",
                    path.join("."),
                    export.as_str()
                ),
            ),
            Err(err) => self.set_toast(ToastKind::Error, format!("保存失败：{err:#}")),
        }
    }

    fn validate_db(&mut self) {
        match self.db.validate_all(&self.catalog) {
            Ok(report) => {
                let rows: usize = self.row_counts.values().sum();
                let extra = if report.is_empty() {
                    String::new()
                } else {
                    format!("（{} 条提示）", report.len())
                };
                self.set_toast(
                    ToastKind::Success,
                    format!(
                        "全库校验通过 · {} 张表 · {} 行数据{extra}",
                        self.catalog.tables.len(),
                        rows
                    ),
                );
            }
            Err(err) => self.set_toast(ToastKind::Error, format!("校验失败：{err:#}")),
        }
    }

    fn export_bytes(&mut self) {
        let out_dir = PathBuf::from("build/bytes");
        match export_all_bytes_scoped(&self.db, &self.catalog, &out_dir, self.export_scope) {
            Ok(manifest) => {
                let bytes: usize = manifest.tables.iter().map(|t| t.byte_size).sum();
                self.set_toast(
                    ToastKind::Success,
                    format!(
                        "已导出 {} 张表（范围 {}，{} 字节）→ {}",
                        manifest.tables.len(),
                        manifest.target,
                        bytes,
                        out_dir.display()
                    ),
                );
            }
            Err(err) => self.set_toast(ToastKind::Error, format!("导出失败：{err:#}")),
        }
    }
}

impl eframe::App for LubanEvoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // 纯键盘全局搜索入口
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::K)) {
            self.search.open_palette();
        }
        self.expire_toast(&ctx);

        self.render_top_bar(ui);
        self.render_status_bar(ui);

        let palette = self.palette;

        // 左侧：目录 + 当前文件定位
        let mut sidebar_action: Option<SidebarAction> = None;
        {
            let catalog = &self.catalog;
            let row_counts = &self.row_counts;
            let active = if self.view == MainView::Table {
                self.active_table.as_deref()
            } else {
                None
            };
            let studio_active = self.view == MainView::Studio;
            let sidebar_state = &mut self.sidebar;
            egui::Panel::left("luban_sidebar")
                .default_size(264.0)
                .min_size(228.0)
                .max_size(380.0)
                .resizable(true)
                .frame(
                    Frame::new()
                        .fill(palette.bg_sidebar)
                        .inner_margin(Margin::symmetric(12, 10)),
                )
                .show(ui, |ui| {
                    sidebar_action = render_sidebar(
                        ui,
                        &palette,
                        catalog,
                        row_counts,
                        active,
                        studio_active,
                        sidebar_state,
                    );
                });
        }
        if let Some(action) = sidebar_action {
            self.handle_sidebar_action(action);
        }

        // 右侧：选中行的详情抽屉（含复杂字段编辑与反向引用）
        self.render_inspector_panel(ui);

        // 中央：多维表格 或 对象/枚举库
        let mut table_actions: Vec<TableAction> = Vec::new();
        let mut studio_action: Option<StudioAction> = None;
        {
            let catalog = &self.catalog;
            let table_state = &mut self.table;
            let grid_columns = &self.grid_columns;
            let studio_state = &mut self.studio;
            let view = self.view;
            let active_table = self.active_table.clone();
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(palette.bg_canvas)
                        .inner_margin(Margin::symmetric(16, 12)),
                )
                .show(ui, |ui| match view {
                    MainView::Table => {
                        if let Some(name) = active_table
                            && let Some(table) = catalog.find_table(&name).cloned()
                        {
                            render_table_view(
                                ui,
                                &palette,
                                catalog,
                                &table,
                                grid_columns,
                                table_state,
                                &mut table_actions,
                            );
                        } else {
                            ui.vertical_centered(|ui| {
                                ui.add_space(80.0);
                                ui.label(
                                    RichText::new("还没有配置表")
                                        .strong()
                                        .size(18.0)
                                        .color(palette.text_primary),
                                );
                                ui.label(
                                    RichText::new("点击左侧「+ 新建表」开始设计第一张表。")
                                        .color(palette.text_muted)
                                        .size(12.5),
                                );
                            });
                        }
                    }
                    MainView::Studio => {
                        studio_action = render_studio(ui, &palette, catalog, studio_state);
                    }
                });
        }
        if !table_actions.is_empty() {
            self.handle_table_actions(table_actions);
        }
        if let Some(action) = studio_action {
            self.handle_studio_action(action);
        }

        // Ctrl+K 全局搜索（模态框覆盖在面板上方）
        if self.search.open {
            let palette = self.palette;
            let chosen =
                render_global_search(&ctx, &palette, &self.catalog, &self.db, &mut self.search);
            if let Some(hit) = chosen {
                self.handle_search_hit(hit);
            }
        }

        // 所有编辑表头 / 新建表 / 枚举编辑器等弹窗
        self.render_dialogs(&ctx);
    }
}

// -------------------------------------------------------------------------
// 作用域与表头辅助函数
// -------------------------------------------------------------------------

fn scope_short(scope: ExportScope) -> &'static str {
    match scope {
        ExportScope::All => "导出：全部",
        ExportScope::Client => "导出：前端 c",
        ExportScope::Server => "导出：后端 s",
    }
}

fn scope_long(scope: ExportScope) -> &'static str {
    match scope {
        ExportScope::All => "全部字段（不裁剪）",
        ExportScope::Client => "前端 c（仅导出 include 前端的字段）",
        ExportScope::Server => "后端 s（仅导出 include 后端的字段）",
    }
}

fn table_mentions_target(fields: &[crate::schema::FieldSchema], target: &str) -> bool {
    fields
        .iter()
        .any(|f| field_mentions_target(&f.kind, target))
}

fn field_mentions_target(kind: &FieldKind, target: &str) -> bool {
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

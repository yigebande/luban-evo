//! GPUI 可视化配置表编辑器的根应用：状态、数据重载、写入与回滚、主界面布局。
//! 默认白色工作台：高信息密度、克制的蓝色强调、紧凑树 + 数据网格 + 属性抽屉；可手动切换深色。

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use anyhow::Context as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::exporter::export_all_bytes_scoped;
use crate::proto_writer::ProtoWorkspace;
use crate::schema::{
    ExportScope, ExportTarget, FieldKind, FieldSchema, ListItemKind, ScalarType, SchemaCatalog,
    TableSchema,
};
use crate::storage::{BacklinkHit, ConfigDb, GlobalSearchHit, LeafKind, SortDir};

use super::EditorConfig;
use super::commands::{AppCommand, command_for_shortcut};
use super::components::{CODE_FONT, UI_FONT, icon, icon_button};
use super::dialog::Dialog;
use super::field_form::default_scalar_json;
use super::folder_actions::FolderContextMenu;
use super::grid_context::GridContextMenu;
use super::grid_layout::{
    ActiveResize, ColumnStyle, DEFAULT_INSPECTOR_WIDTH, DEFAULT_SIDEBAR_WIDTH, RESIZE_HANDLE_WIDTH,
    ResizeTarget, sync_column_styles,
};
use super::grid_ops::{GridClipboard, GridSelection, GridSlot};
use super::inspector::{InspectorEnumDropdown, InspectorTextEdit};
use super::menus::TopMenu;
use super::new_table::NewTableEditorState;
use super::overlays::{
    EnumPicker, ExportMenu, Overlay, RefPicker, ref_candidate_search_key, ref_search_key_matches,
};
use super::schema_editor::{SchemaFieldDragState, SchemaRowMotion, TableSchemaDraft};
use super::table_actions::{TableContextMenu, TableDragPayload, TableDragPreview, TableDropHover};
use super::table_view::{
    GridColumn, GridKind, SortSpec, UndoEntry, build_grid_columns, get_json_path, json_val_plain,
    row_pk_display, set_json_path,
};
use super::tabs::{TableTabState, WorkspaceTab};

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
    pub warn: Hsla,
    pub warn_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub export_c: Hsla,
    pub export_s: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        // 中性深色 —— 参考 Zed 的暗色编辑器：层次靠明度而不是高饱和描边。
        Palette {
            dark: true,
            bg: c(0x1b1c20),
            sidebar: c(0x18191c),
            panel: c(0x202125),
            topbar: c(0x16171a),
            header: c(0x222327),
            row_alt: c(0x1d1e22),
            hover: c(0x2a2c31),
            selected: c(0x24354e),
            border: c(0x2b2d33),
            border_strong: c(0x3b3e46),
            text: c(0xe7e9ed),
            text2: c(0xa6abb5),
            muted: c(0x8a919d),
            accent: c(0x4c8df6),
            accent_soft: c(0x1e2d44),
            accent_text: c(0x8cbcff),
            success: c(0x48c78e),
            warn: c(0xe8b45a),
            warn_soft: c(0x41331b),
            danger: c(0xf07373),
            danger_soft: c(0x422226),
            export_c: c(0x7eb8f7),
            export_s: c(0xe8b45a),
        }
    } else {
        // 浅色 —— 默认外观：白色编辑画布 + 浅灰工作区外壳，层级由明度、留白和细线表达。
        Palette {
            dark: false,
            bg: c(0xffffff),
            sidebar: c(0xf7f7f8),
            panel: c(0xffffff),
            topbar: c(0xf6f6f7),
            header: c(0xf8f8f9),
            row_alt: c(0xfbfbfc),
            hover: c(0xededf0),
            selected: c(0xe8f1ff),
            border: c(0xe6e6e9),
            border_strong: c(0xd3d5da),
            text: c(0x1b1c1f),
            text2: c(0x52555c),
            muted: c(0x63666e),
            accent: c(0x2563eb),
            accent_soft: c(0xeaf2ff),
            accent_text: c(0x1d4ed8),
            success: c(0x15804b),
            warn: c(0x8a4f0b),
            warn_soft: c(0xfff3da),
            danger: c(0xc93c3c),
            danger_soft: c(0xfdeeee),
            export_c: c(0x1f65ae),
            export_s: c(0xa66212),
        }
    }
}

pub fn export_colors(p: &Palette, target: ExportTarget) -> (Hsla, Hsla) {
    match target {
        ExportTarget::Client => (p.accent_soft, p.export_c),
        ExportTarget::Server => (p.warn_soft, p.export_s),
        ExportTarget::Both => (p.header, p.muted),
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
    pub pending: bool,
    pub scroll: ScrollHandle,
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
    _sub: Subscription,
}

pub struct TableDescEdit {
    pub table_name: String,
    pub input: Entity<InputState>,
    _sub: Subscription,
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
    /// 最近一次查看的表；从 Studio 返回时优先回到它。
    pub(crate) last_table: Option<String>,
    pub(crate) tabs: Vec<WorkspaceTab>,
    pub(crate) active_tab: usize,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) inspector_width: f32,
    pub(crate) open_menu: Option<TopMenu>,
    pub(crate) sidebar: SidebarState,
    pub(crate) sidebar_filter_input: Entity<InputState>,
    pub(crate) quick_filter_input: Entity<InputState>,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) search: SearchState,
    /// 当前排序下的完整行快照；快速筛选只改 `row_indices`，不重查 SQLite。
    pub(crate) all_rows: Vec<JsonValue>,
    /// 与 `all_rows` 对齐的内部显示顺序；该列不进入 JSON 与导出。
    pub(crate) all_orders: Vec<i64>,
    /// 当前快速筛选命中行在 `all_rows` 中的索引（保持排序顺序）。
    pub(crate) row_indices: Vec<usize>,
    /// 网格实际渲染的槽位：默认视图包含有序空洞，排序 / 筛选后压缩为实际命中行。
    pub(crate) grid_slots: Vec<GridSlot>,
    pub(crate) next_append_order: i64,
    pub(crate) grid_selection: Option<GridSelection>,
    pub(crate) grid_clipboard: Option<GridClipboard>,
    pub(crate) total_rows: usize,
    pub(crate) grid_columns: Vec<GridColumn>,
    pub(crate) display_names: BTreeMap<String, BTreeMap<String, String>>,
    pub(crate) backlinks: Vec<BacklinkHit>,
    pub(crate) row_counts: BTreeMap<String, usize>,
    pub(crate) sort: Option<SortSpec>,
    pub(crate) quick_filter: String,
    pub(crate) selected_pk: Option<String>,
    pub(crate) focus_field: Option<String>,
    pub(crate) editing: Option<CellEdit>,
    pub(crate) table_desc_edit: Option<TableDescEdit>,
    /// 属性抽屉里常驻的标量输入框（与 `inspector_enum_dropdown` 一起构成就地编辑状态）。
    pub(crate) inspector_text_edits: Vec<InspectorTextEdit>,
    pub(crate) inspector_enum_dropdown: Option<InspectorEnumDropdown>,
    pub(crate) studio_selected: Option<StudioSelection>,
    pub(crate) overlay: Option<Overlay>,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) context_menu: Option<TableContextMenu>,
    pub(crate) grid_context_menu: Option<GridContextMenu>,
    pub(crate) folder_context_menu: Option<FolderContextMenu>,
    pub(crate) drag_hover: Option<TableDropHover>,
    pub(crate) schema_drafts: BTreeMap<String, TableSchemaDraft>,
    /// 当前活动的新建配置表标签页状态；字段草稿仍保存在 `schema_drafts[NEW_TABLE_KEY]`。
    pub(crate) new_table_editor: Option<NewTableEditorState>,
    pub(crate) schema_field_drag: Option<SchemaFieldDragState>,
    /// 表结构行换位后的滑动动画状态，按 protobuf 字段编号索引。
    pub(crate) schema_row_motions: BTreeMap<u32, SchemaRowMotion>,
    pub(crate) schema_row_motion_seq: u64,
    pub(crate) export_scope: ExportScope,
    pub(crate) undo: super::table_view::UndoStack,
    pub(crate) grid_scroll: UniformListScrollHandle,
    pub(crate) grid_hscroll: ScrollHandle,
    /// 列宽与列内容对齐方式；按当前表标签保存，切表后恢复。
    pub(crate) column_styles: BTreeMap<String, ColumnStyle>,
    /// 当前正在拖动的分栏或列边界；鼠标释放后清空。
    pub(crate) active_resize: Option<ActiveResize>,
    /// 每次搜索输入变化递增；只有最新一次 debounce 结果可以写入 hits。
    search_epoch: u64,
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
        let db_existed = config.db_path.exists();
        let mut db = ConfigDb::open(&config.db_path)?;
        let sync_log = db.sync_schema(&catalog)?;
        let sync_toast = (db_existed && !sync_log.is_empty()).then(|| Toast {
            text: format!(
                "已按 Proto 自动对齐 SQLite 结构（{} 项调整），现有数据保留",
                sync_log.len()
            ),
            error: false,
        });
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
        let tabs = match &active_table {
            Some(name) => vec![WorkspaceTab::Table(TableTabState::new(name.clone()))],
            None => vec![WorkspaceTab::Studio],
        };
        let view = if active_table.is_some() {
            MainView::Table
        } else {
            MainView::Studio
        };

        let mut app = Self {
            config,
            catalog,
            workspace,
            db,
            dark: false,
            palette: palette(false),
            view,
            last_table: active_table.clone(),
            active_table,
            tabs,
            active_tab: 0,
            sidebar_open: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            open_menu: None,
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
                pending: false,
                scroll: ScrollHandle::new(),
            },
            all_rows: Vec::new(),
            all_orders: Vec::new(),
            row_indices: Vec::new(),
            grid_slots: Vec::new(),
            next_append_order: 0,
            grid_selection: None,
            grid_clipboard: None,
            total_rows: 0,
            grid_columns: Vec::new(),
            display_names: BTreeMap::new(),
            backlinks: Vec::new(),
            row_counts: BTreeMap::new(),
            sort: None,
            quick_filter: String::new(),
            selected_pk: None,
            focus_field: None,
            editing: None,
            table_desc_edit: None,
            inspector_text_edits: Vec::new(),
            inspector_enum_dropdown: None,
            studio_selected: None,
            overlay: None,
            dialog: None,
            context_menu: None,
            grid_context_menu: None,
            folder_context_menu: None,
            drag_hover: None,
            schema_drafts: BTreeMap::new(),
            new_table_editor: None,
            schema_field_drag: None,
            schema_row_motions: BTreeMap::new(),
            schema_row_motion_seq: 0,
            export_scope: ExportScope::All,
            undo: super::table_view::UndoStack::default(),
            grid_scroll: UniformListScrollHandle::new(),
            grid_hscroll: ScrollHandle::new(),
            column_styles: BTreeMap::new(),
            active_resize: None,
            search_epoch: 0,
            toast: sync_toast,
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
        let search_sub = cx.subscribe(&app.search_input, |this, state, event, cx| match event {
            InputEvent::Change => {
                let query = state.read(cx).value().to_string();
                this.search_epoch = this.search_epoch.wrapping_add(1);
                let epoch = this.search_epoch;
                if query.trim().is_empty() {
                    this.search.hits.clear();
                    this.search.selected = 0;
                    this.search.pending = false;
                    this.search.scroll.scroll_to_top_of_item(0);
                    cx.notify();
                    return;
                }
                // 新查询立即清空旧结果并进入 pending，避免在 debounce 窗口里 Enter 命中旧结果。
                this.search.hits.clear();
                this.search.selected = 0;
                this.search.pending = true;
                this.search.scroll.scroll_to_top_of_item(0);
                cx.notify();
                // 尾沿 debounce：连续输入只在停顿后查询一次，旧 epoch 的结果丢弃。
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(140))
                        .await;
                    if let Some(this) = this.upgrade() {
                        this.update(cx, |app, cx| {
                            if app.search_epoch == epoch && app.search.open {
                                app.refresh_global_search(cx);
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
            InputEvent::PressEnter { .. } => {
                let query = state.read(cx).value().to_string();
                if !query.trim().is_empty() && (this.search.pending || this.search.hits.is_empty())
                {
                    // Enter 不等待 debounce：立即用当前输入强制查询一次。
                    this.search_epoch = this.search_epoch.wrapping_add(1);
                    this.refresh_global_search(cx);
                }
                this.search.confirm_requested = true;
                cx.notify();
            }
            _ => {}
        });
        let quick_sub = cx.subscribe(&app.quick_filter_input, |this, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                let value = state.read(cx).value().to_string();
                if value == this.quick_filter {
                    return;
                }
                if this.editing.is_some() || this.table_desc_edit.is_some() {
                    // 焦点已离开原输入（blur 提交失败）并开始在筛选框输入：放弃未解析编辑，
                    // 否则筛选可能隐藏编辑行且后续导航都被 flush 阻塞。
                    let parse_failed = this.editing.as_ref().is_some_and(|edit| {
                        let raw = edit.input.read(cx).value().to_string();
                        super::table_view::parse_scalar_str(edit.scalar, &raw).is_none()
                    });
                    let reason = if this.editing.is_some() && parse_failed {
                        "已放弃无法解析的编辑并应用筛选。"
                    } else {
                        "编辑未能写入，已放弃并应用筛选。"
                    };
                    this.editing = None;
                    this.table_desc_edit = None;
                    this.set_toast(true, reason);
                }
                this.quick_filter = value;
                if let Some(table) = this.active_table_schema() {
                    this.apply_quick_filter(&table, cx);
                } else {
                    cx.notify();
                }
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
            self.all_rows.clear();
            self.all_orders.clear();
            self.row_indices.clear();
            self.grid_slots.clear();
            self.grid_selection = None;
            self.total_rows = 0;
            self.display_names.clear();
            self.backlinks.clear();
            self.grid_columns.clear();
            return;
        };
        let Some(table) = self.catalog.find_table(&name).cloned() else {
            self.all_rows.clear();
            self.all_orders.clear();
            self.row_indices.clear();
            self.grid_slots.clear();
            self.grid_selection = None;
            self.total_rows = 0;
            self.grid_columns.clear();
            return;
        };
        let columns = build_grid_columns(&table);
        if let Some(sort) = &self.sort
            && !columns
                .iter()
                .any(|c| c.col_name == sort.col_name && c.sortable)
        {
            self.sort = None;
        }
        let sort_arg = self.sort.as_ref().map(|s| (s.col_name.clone(), s.dir));
        let layouts = match self.db.query_rows_layout(
            &self.catalog,
            &name,
            None,
            sort_arg.as_ref().map(|(c, d)| (c.as_str(), *d)),
        ) {
            Ok(rows) => rows,
            Err(_) => {
                self.sort = None;
                self.db
                    .query_rows_layout(&self.catalog, &name, None, None)
                    .unwrap_or_default()
            }
        };
        self.total_rows = layouts.len();
        self.all_orders = layouts.iter().map(|layout| layout.order).collect();
        self.all_rows = layouts.into_iter().map(|layout| layout.row).collect();
        self.refresh_display_names_for(&table);
        self.update_visible_rows(&table);
        self.refresh_backlinks();
        self.grid_columns = columns;
        self.sync_grid_column_styles();
        self.row_counts.insert(name, self.total_rows);
    }

    pub(crate) fn sync_grid_column_styles(&mut self) {
        sync_column_styles(
            &mut self.column_styles,
            &self.grid_columns,
            &self.all_rows,
            &self.display_names,
        );
    }

    pub(crate) fn auto_fit_column(&mut self, col_name: &str) {
        let Some(column) = self
            .grid_columns
            .iter()
            .find(|column| column.col_name == col_name)
            .cloned()
        else {
            return;
        };
        let width =
            super::grid_layout::auto_fit_width(&column, &self.all_rows, &self.display_names);
        if let Some(style) = self.column_styles.get_mut(col_name) {
            style.width = width;
        }
    }

    /// 按当前快速筛选重建可见行索引；选中行被筛掉时同步关闭检查器。
    fn update_visible_rows(&mut self, table: &TableSchema) {
        let quick = self.quick_filter.trim().to_lowercase();
        self.row_indices.clear();
        if quick.is_empty() {
            self.row_indices.extend(0..self.all_rows.len());
        } else {
            for (index, row) in self.all_rows.iter().enumerate() {
                let pk_match = row_pk_display(table, row).to_lowercase().contains(&quick);
                let name_match = row
                    .get("name")
                    .and_then(|value| value.as_str())
                    .is_some_and(|name| name.to_lowercase().contains(&quick));
                if pk_match || name_match {
                    self.row_indices.push(index);
                }
            }
        }
        self.grid_slots.clear();
        let compact = !quick.is_empty() || self.sort.is_some();
        if compact {
            for row_index in &self.row_indices {
                self.grid_slots.push(GridSlot::Row {
                    row_index: *row_index,
                    order: self.all_orders.get(*row_index).copied().unwrap_or(0),
                });
            }
            // 过滤 / 排序结果紧凑排列；尾部空槽用于继续粘贴或追加。
            self.grid_slots.sort_by_key(|slot| match slot {
                GridSlot::Row { row_index, .. } => *row_index,
                GridSlot::Blank { .. } => usize::MAX,
            });
        } else {
            let mut by_order = BTreeMap::new();
            for row_index in &self.row_indices {
                if let Some(order) = self.all_orders.get(*row_index) {
                    by_order.insert(*order, *row_index);
                }
            }
            if let Some(max_order) = by_order.keys().next_back().copied() {
                for order in 0..=max_order {
                    self.grid_slots.push(match by_order.get(&order) {
                        Some(row_index) => GridSlot::Row {
                            row_index: *row_index,
                            order,
                        },
                        None => GridSlot::Blank { order },
                    });
                }
            }
        }
        self.next_append_order = self
            .all_orders
            .iter()
            .max()
            .and_then(|max| max.checked_add(1))
            .unwrap_or(0);
        if let Some(selected) = self.selected_pk.as_deref()
            && self.visible_row_index_for_pk(table, selected).is_none()
        {
            self.selected_pk = None;
            self.focus_field = None;
            self.clear_inspector_edit_state();
            self.backlinks.clear();
        }
        if let Some(edit) = &self.editing
            && self.visible_row_index_for_pk(table, &edit.pk).is_none()
        {
            self.editing = None;
            self.set_toast(true, "筛选后已退出未保存的单元格编辑。");
        }
    }

    /// 快速筛选只过滤内存行快照，不重查 SQLite、不重建显示名映射。
    pub(crate) fn apply_quick_filter(&mut self, table: &TableSchema, cx: &mut Context<Self>) {
        self.grid_selection = None;
        self.update_visible_rows(table);
        cx.notify();
    }

    pub(crate) fn visible_row_count(&self) -> usize {
        self.row_indices.len()
    }

    pub(crate) fn find_row(&self, table: &TableSchema, pk: &str) -> Option<&JsonValue> {
        self.all_rows
            .iter()
            .find(|row| row_pk_display(table, row) == pk)
    }

    pub(crate) fn visible_row_index_for_pk(&self, table: &TableSchema, pk: &str) -> Option<usize> {
        self.row_indices.iter().position(|row_index| {
            self.all_rows
                .get(*row_index)
                .is_some_and(|row| row_pk_display(table, row) == pk)
        })
    }

    /// 只加载当前表字段树实际引用到的目标表显示名，避免每次重载都扫描全库。
    fn refresh_display_names_for(&mut self, table: &TableSchema) {
        let mut targets = HashSet::new();
        collect_ref_targets(&table.fields, &mut targets);
        let mut display_names = BTreeMap::new();
        for target in targets {
            if self.catalog.find_table(&target).is_some()
                && let Ok(map) = self.db.load_display_name_map(&self.catalog, &target)
            {
                display_names.insert(target, map);
            }
        }
        self.display_names = display_names;
    }

    pub(crate) fn refresh_backlinks(&mut self) {
        self.backlinks.clear();
        if let (Some(name), Some(pk)) = (self.active_table.clone(), self.selected_pk.clone())
            && let Ok(hits) = self.db.find_backlinks(&self.catalog, &name, &pk)
        {
            self.backlinks = hits;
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
        self.search.pending = false;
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
        self.search.scroll.scroll_to_top_of_item(0);
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.open_menu = None;
        self.context_menu = None;
        self.grid_context_menu = None;
        self.folder_context_menu = None;
        self.drag_hover = None;
        self.search_epoch = self.search_epoch.wrapping_add(1);
        self.search.open = true;
        self.search.hits.clear();
        self.search.selected = 0;
        self.search.pending = false;
        self.search.scroll.scroll_to_top_of_item(0);
        self.search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.search_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_epoch = self.search_epoch.wrapping_add(1);
        self.search.open = false;
        self.search.hits.clear();
        self.search.pending = false;
        window.blur(cx);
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
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.search.open = false;
        self.search.hits.clear();
        self.search_epoch = self.search_epoch.wrapping_add(1);
        // 搜索框随浮层隐藏后清除其焦点，方向键可立即继续切换刚跳到的行。
        window.blur(cx);

        // 直接把目标标签的状态改好再恢复，避免「先全量恢复旧筛选 / 排序 → 再全量重载」
        // 的重复读取；同标签则只重载一次。
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.table_name() == Some(table_name))
        {
            if index == self.active_tab {
                self.view = MainView::Table;
                self.sort = None;
                self.quick_filter.clear();
                self.quick_filter_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.selected_pk = Some(pk_display.to_string());
                self.focus_field = None;
                self.editing = None;
                self.table_desc_edit = None;
                if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) {
                    state.view = MainView::Table;
                    state.sort = None;
                    state.quick_filter.clear();
                    state.selected_pk = Some(pk_display.to_string());
                    state.focus_field = None;
                }
                self.reload_table();
            } else {
                self.save_active_tab_state();
                if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(index) {
                    state.view = MainView::Table;
                    state.sort = None;
                    state.quick_filter.clear();
                    state.selected_pk = Some(pk_display.to_string());
                    state.focus_field = None;
                }
                self.restore_tab_state(index, window, cx);
            }
        } else {
            self.save_active_tab_state();
            let mut state = TableTabState::new(table_name);
            state.selected_pk = Some(pk_display.to_string());
            self.tabs.push(WorkspaceTab::Table(state));
            let index = self.tabs.len() - 1;
            self.restore_tab_state(index, window, cx);
        }
        self.locate_sidebar_table(table_name);
        if self.selected_pk.is_none() {
            self.set_toast(
                true,
                format!("在 {table_name} 中未找到主键为 {pk_display} 的行"),
            );
        } else {
            self.scroll_to_selected_row();
        }
        cx.notify();
    }

    /// 把虚拟列表滚动到当前选中行（搜索跳转、撤销 / 重做、键盘导航共用）。
    pub(crate) fn scroll_to_selected_row(&mut self) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(pk) = self.selected_pk.as_deref() else {
            return;
        };
        if let Some(index) = self.visible_row_index_for_pk(&table, pk) {
            self.grid_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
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

    pub(crate) fn select_row(
        &mut self,
        pk: String,
        focus_field: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.select_row_inner(pk, focus_field, cx);
    }

    fn select_row_inner(
        &mut self,
        pk: String,
        focus_field: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.selected_pk.as_deref() != Some(pk.as_str());
        if changed && !self.flush_pending_edits(cx) {
            return;
        }
        if changed {
            self.editing = None;
            self.clear_inspector_edit_state();
            self.backlinks.clear();
        }
        self.selected_pk = Some(pk);
        self.focus_field = focus_field;
        if changed {
            self.refresh_backlinks();
        }
        cx.notify();
    }

    /// 键盘 ↑/↓ 在当前筛选结果中移动活动行；右侧属性面板常驻，布局不会随选择变化。
    pub(crate) fn move_row_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let actual_slots: Vec<usize> = self
            .grid_slots
            .iter()
            .enumerate()
            .filter_map(|(slot, item)| matches!(item, GridSlot::Row { .. }).then_some(slot))
            .collect();
        if actual_slots.is_empty() {
            return;
        }
        // 搜索跳转 / 撤销重做只设置 selected_pk 时，方向键必须从属性栏正在展示的那一行
        // 继续，而不是从旧选区或第一行重新开始。
        let selected_slot = self.selected_pk.as_deref().and_then(|pk| {
            actual_slots.iter().copied().find(|slot| {
                self.grid_slot_row(*slot)
                    .is_some_and(|row| row_pk_display(&table, row) == pk)
            })
        });
        let current_slot = selected_slot.or_else(|| {
            self.grid_selection
                .as_ref()
                .map(|selection| selection.focus.slot)
        });
        let position =
            current_slot.and_then(|slot| actual_slots.iter().position(|item| *item == slot));
        let next_position = match position {
            Some(index) => {
                (index as isize + delta).clamp(0, actual_slots.len() as isize - 1) as usize
            }
            None if delta < 0 => actual_slots.len() - 1,
            None => 0,
        };
        let slot = actual_slots[next_position];
        let Some(row) = self.grid_slot_row(slot).cloned() else {
            return;
        };
        let pk = row_pk_display(&table, &row);
        if pk.is_empty() {
            return;
        }
        self.grid_selection = Some(GridSelection {
            anchor: super::grid_ops::GridCellPos { slot, column: 0 },
            focus: super::grid_ops::GridCellPos { slot, column: 0 },
            mode: super::grid_ops::GridSelectionMode::Rows,
        });
        self.select_row_inner(pk, None, cx);
        self.grid_scroll
            .scroll_to_item(slot, ScrollStrategy::Nearest);
    }

    /// 清空当前网格选区与属性面板中展示的行，使“未选中任何单元格”成为可恢复状态。
    pub(crate) fn clear_grid_selection(&mut self, cx: &mut Context<Self>) {
        if self.grid_selection.is_none() && self.selected_pk.is_none() {
            return;
        }
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.grid_selection = None;
        self.selected_pk = None;
        self.focus_field = None;
        self.editing = None;
        self.clear_inspector_edit_state();
        self.backlinks.clear();
        cx.notify();
    }

    /// 点击无业务含义的空白区域：先让输入框失焦并提交 / 还原，再退出选区。
    pub(crate) fn clear_selection_on_blank_click(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.blur(cx);
        self.clear_grid_selection(cx);
    }

    /// 网格 / 行号等非输入区域接管键盘，使方向键、Delete 与全局快捷键立即生效。
    pub(crate) fn focus_workspace_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
    }

    pub(crate) fn toggle_sort(&mut self, col_name: &str, cx: &mut Context<Self>) {
        if !self.flush_pending_edits(cx) {
            return;
        }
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
        self.grid_selection = None;
        self.reload_table();
        self.scroll_to_selected_row();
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
        let Some(mut row) = self.find_row(&table, pk).cloned() else {
            return false;
        };
        let before_row = row.clone();
        if !set_json_path(&mut row, path, value) {
            self.set_toast(true, "无法定位要修改的字段路径。");
            return false;
        }
        if row == before_row {
            self.editing = None;
            cx.notify();
            return true;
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
                self.selected_pk = Some(pk.to_string());
                self.reload_table();
                self.scroll_to_selected_row();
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

    /// Bool 单元格双击：先提交仍在编辑的输入，再基于最新行取反，避免用旧行覆盖刚写入的值。
    pub(crate) fn toggle_bool_cell(&mut self, pk: &str, path: &[String], cx: &mut Context<Self>) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let current = self
            .find_row(&table, pk)
            .and_then(|row| get_json_path(row, path))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        self.commit_cell_value(pk, path, JsonValue::Bool(!current), cx);
    }

    /// 属性抽屉里的 Bool 胶囊：先提交待写输入，再把单元格设为点击的目标值。
    pub(crate) fn set_bool_cell(
        &mut self,
        pk: &str,
        path: &[String],
        value: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.commit_cell_value(pk, path, JsonValue::Bool(value), cx);
    }

    pub(crate) fn start_cell_edit(
        &mut self,
        pk: &str,
        col_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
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
        let Some(row) = self.find_row(&table, pk).cloned() else {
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
        input.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some(CellEdit {
            pk: pk.to_string(),
            col_name: col.col_name.clone(),
            path: col.path.clone(),
            scalar: *st,
            input,
            _sub: sub,
        });
        self.selected_pk = Some(pk.to_string());
        self.focus_field = None;
        self.refresh_backlinks();
        cx.notify();
    }

    pub(crate) fn commit_inline_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self.editing.as_ref() else {
            return true;
        };
        let raw = edit.input.read(cx).value().to_string();
        let Some(value) = super::table_view::parse_scalar_str(edit.scalar, &raw) else {
            self.set_toast(
                true,
                format!("无法解析为 {}：{}", edit.scalar.display_name(), raw.trim()),
            );
            // 调用方大多只是中止切换；这里主动重绘，保证错误 toast 真正显示。
            cx.notify();
            return false;
        };
        let pk = edit.pk.clone();
        let path = edit.path.clone();
        self.commit_cell_value(&pk, &path, value, cx)
    }

    /// 表页标题行里的表说明：点击后在原位变成输入框，Enter 或失焦保存。
    pub(crate) fn start_table_desc_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_pending_edits(cx) {
            return;
        }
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
        input.update(cx, |state, cx| state.focus(window, cx));
        self.table_desc_edit = Some(TableDescEdit {
            table_name: table.name.clone(),
            input,
            _sub: sub,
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

    /// 切换行 / 标签 / 视图 / 打开弹窗前提交仍在编辑中的单元格与表说明。
    /// 解析或校验失败时返回 `false`，调用方必须中止后续状态变更，避免静默丢输入。
    pub(crate) fn flush_pending_edits(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editing.is_some() && !self.commit_inline_edit(cx) {
            cx.notify();
            return false;
        }
        if self.table_desc_edit.is_some() {
            self.commit_table_desc_edit(cx);
            if self.table_desc_edit.is_some() {
                cx.notify();
                return false;
            }
        }
        if !self.flush_inspector_text_edits(cx) {
            cx.notify();
            return false;
        }
        true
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
                order,
                ..
            } => {
                if undo {
                    self.db.delete_row(&self.catalog, table_name, pk)?;
                    Ok(None)
                } else {
                    self.db
                        .upsert_row_at(&self.catalog, table_name, row, Some(*order))?;
                    Ok(Some(pk.clone()))
                }
            }
            UndoEntry::Delete {
                table_name,
                pk,
                row,
                order,
                ..
            } => {
                if undo {
                    self.db
                        .upsert_row_at(&self.catalog, table_name, row, Some(*order))?;
                    Ok(Some(pk.clone()))
                } else {
                    self.db.delete_row(&self.catalog, table_name, pk)?;
                    Ok(None)
                }
            }
            UndoEntry::Reorder {
                table_name,
                before,
                after,
                ..
            } => {
                let orders = if undo { before } else { after };
                self.db.set_row_orders(&self.catalog, table_name, orders)?;
                Ok(orders.first().map(|(pk, _)| pk.clone()))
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
        self.activate_table(table_name, window, cx);
        self.overlay = None;
        self.dialog = None;
        self.editing = None;
        self.table_desc_edit = None;
        self.view = MainView::Table;
        if let Some(WorkspaceTab::Table(state)) = self.tabs.get_mut(self.active_tab) {
            state.view = MainView::Table;
        }
        self.sort = None;
        self.quick_filter.clear();
        self.quick_filter_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.selected_pk = select_pk.map(|s| s.to_string());
        self.focus_field = None;
        if self.catalog.find_table(table_name).is_some() {
            self.locate_sidebar_table(table_name);
            self.reload_table();
            self.grid_selection = select_pk.and_then(|pk| {
                let table = self.active_table_schema()?;
                let slot = self.grid_slots.iter().position(|slot| match slot {
                    GridSlot::Row { row_index, .. } => self
                        .all_rows
                        .get(*row_index)
                        .is_some_and(|row| row_pk_display(&table, row) == pk),
                    GridSlot::Blank { .. } => false,
                })?;
                Some(GridSelection {
                    anchor: super::grid_ops::GridCellPos { slot, column: 0 },
                    focus: super::grid_ops::GridCellPos { slot, column: 0 },
                    mode: super::grid_ops::GridSelectionMode::Rows,
                })
            });
            self.scroll_to_selected_row();
        }
        cx.notify();
    }

    /// Ctrl+Z / toolbar 撤销：回放最近一次行级编辑（更新字段 / 新增行 / 删除行）。
    pub(crate) fn undo_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 属性抽屉的常驻输入框没有独立的「编辑模式」：先落盘未提交的文本，再回放历史。
        if !self.flush_inspector_text_edits(cx) {
            return;
        }
        if self.view != MainView::Table
            || self.dialog.is_some()
            || self.overlay.is_some()
            || self.search.open
            || self.context_menu.is_some()
            || self.grid_context_menu.is_some()
            || self.folder_context_menu.is_some()
            || self.editing.is_some()
            || self.table_desc_edit.is_some()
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
        if !self.flush_inspector_text_edits(cx) {
            return;
        }
        if self.view != MainView::Table
            || self.dialog.is_some()
            || self.overlay.is_some()
            || self.search.open
            || self.context_menu.is_some()
            || self.grid_context_menu.is_some()
            || self.folder_context_menu.is_some()
            || self.editing.is_some()
            || self.table_desc_edit.is_some()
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
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(GridKind::Leaf(LeafKind::Enum(en))) = Some(&col.kind) else {
            return;
        };
        let row = self.find_row(&table, pk);
        let current = row
            .and_then(|r| get_json_path(r, &col.path))
            .map(json_val_plain)
            .unwrap_or_default();
        self.overlay = Some(Overlay::Enum(EnumPicker {
            table_name: table.name.clone(),
            pk: pk.to_string(),
            path: col.path.clone(),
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
        reference: &crate::schema::RefSchema,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let row = self.find_row(&table, pk);
        let current = row
            .and_then(|r| get_json_path(r, path))
            .map(json_val_plain)
            .unwrap_or_default();
        let candidates = match self.db.query_ref_candidates(&self.catalog, reference) {
            Ok(candidates) => candidates,
            Err(err) => {
                self.set_toast(true, format!("读取引用候选失败：{err:#}"));
                cx.notify();
                return;
            }
        };
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("按主键 / 名称筛选候选 · 输入后 Enter 选择首项")
        });
        let search_sub = cx.subscribe(&search_input, |this, state, event, cx| match event {
            InputEvent::Change => {
                if let Some(Overlay::Ref(picker)) = this.overlay.as_mut() {
                    let value = state.read(cx).value().to_string();
                    if value != picker.search {
                        picker.search = value;
                        picker.scroll.scroll_to_top_of_item(0);
                    }
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } => {
                let Some(Overlay::Ref(picker)) = this.overlay.as_ref() else {
                    return;
                };
                let query = picker.search.trim().to_lowercase();
                // 空查询按 Enter 不隐式选定第一项；只有明确输入筛选词后才用 Enter 选择首项。
                if query.is_empty() {
                    return;
                }
                let Some(index) = picker
                    .search_keys
                    .iter()
                    .position(|key| ref_search_key_matches(key, &query))
                else {
                    return;
                };
                let hit = picker.candidates[index].clone();
                let pk = picker.pk.clone();
                let path = picker.path.clone();
                if this.commit_cell_value(&pk, &path, hit.pk_json, cx) {
                    this.overlay = None;
                }
                cx.notify();
            }
            _ => {}
        });
        let search_keys = candidates.iter().map(ref_candidate_search_key).collect();
        self.overlay = Some(Overlay::Ref(RefPicker {
            table_name: table.name.clone(),
            pk: pk.to_string(),
            path: path.to_vec(),
            field_label: field_label.to_string(),
            target_table: reference.target_table.clone(),
            target_field: reference.target_field.clone(),
            filter_text: reference.raw_filter.clone(),
            candidates,
            current,
            search: String::new(),
            search_keys,
            search_input: search_input.clone(),
            scroll: ScrollHandle::new(),
            _sub: search_sub,
        }));
        search_input.update(cx, |state, cx| state.focus(window, cx));
        self.selected_pk = Some(pk.to_string());
        self.refresh_backlinks();
        cx.notify();
    }

    pub(crate) fn open_export_menu(
        &mut self,
        table_name: &str,
        path: Vec<String>,
        current: ExportTarget,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        self.overlay = Some(Overlay::Export(ExportMenu {
            table_name: table_name.to_string(),
            path,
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
                }
            }
            Ok(new_catalog)
        })();

        match attempt {
            Ok(new_catalog) => {
                let affected_tables = match &migration {
                    WorkspaceDbMigration::Sync => {
                        changed_tables_for_sync(&old_catalog, &new_catalog)
                    }
                    // 重建会重建全部表，且主键改名会改写其它表的 Ref 目标；统一用 Schema diff。
                    WorkspaceDbMigration::RebuildTable { .. } => {
                        changed_tables_for_sync(&old_catalog, &new_catalog)
                    }
                    _ => Vec::new(),
                };
                self.catalog = new_catalog;
                self.workspace = candidate;
                if matches!(&migration, WorkspaceDbMigration::None) {
                    // 说明 / 目录 / 顺序 / 导出端只改 proto 元数据：不重查 SQLite 行、不重算行数。
                    // 已打开的字段草稿以新底稿做三方合并，保留 pending 编辑。
                    self.rebase_schema_drafts_after_metadata();
                    self.ensure_studio_selection();
                    if let Some(table) = self.active_table_schema() {
                        self.grid_columns = build_grid_columns(&table);
                        self.sync_grid_column_styles();
                    }
                    return Ok(());
                }
                if let WorkspaceDbMigration::RenameTable { old_name, new_name } = &migration {
                    self.retarget_table_tab(old_name, new_name);
                    if let Some(draft) = self.schema_drafts.remove(old_name) {
                        self.schema_drafts.insert(new_name.clone(), draft);
                    }
                }
                // 只让真正发生结构变化（或其依赖对象 / 枚举变化）的表失效；
                // 新建表、未使用的新枚举 / 值对象不会误伤其它表的撤销历史。
                for table_name in &affected_tables {
                    self.clear_row_history_for_table(table_name);
                }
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
        }
        self.ensure_studio_selection();
        self.sync_schema_drafts();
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
                    // 省略主键，让存储层按“最小主键下界 + 首个空洞”分配。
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        let row = self.build_default_row(table, pk_override)?;
        let order = self.next_append_order;
        let pk_json = self
            .db
            .upsert_row_at(&self.catalog, &table.name, &row, Some(order))?;
        let pk_display = json_val_plain(&pk_json);
        let mut stored_row = row.clone();
        if let Some(obj) = stored_row.as_object_mut() {
            obj.insert(table.primary_key_field.clone(), pk_json.clone());
        }
        self.undo.push(UndoEntry::Insert {
            table_name: table.name.clone(),
            pk: pk_display.clone(),
            row: stored_row,
            order,
            label: format!("新增行 #{pk_display}"),
        });
        self.quick_filter.clear();
        self.quick_filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.selected_pk = Some(pk_display.clone());
        self.focus_field = None;
        self.reload_table();
        self.scroll_to_selected_row();
        cx.notify();
        Ok(pk_display)
    }

    pub(crate) fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        if table.primary_key_auto_increment {
            match self.insert_default_row(&table, None, window, cx) {
                Ok(pk) => self.set_toast(false, format!("已新增行 #{pk}（自增主键）")),
                Err(err) => self.set_toast(true, format!("新增行失败：{err:#}")),
            }
            cx.notify();
        } else {
            super::dialog::open_new_row_dialog(self, &table.name, window, cx);
        }
    }

    /// 清空快速筛选，并让输入框与内部状态保持一致。
    pub(crate) fn clear_quick_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_filter.clear();
        self.quick_filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if let Some(table) = self.active_table_schema() {
            self.update_visible_rows(&table);
        }
        cx.notify();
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

    pub(crate) fn set_theme(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.dark == dark {
            return;
        }
        self.dark = dark;
        self.palette = palette(self.dark);
        super::components::set_active_palette(self.palette);
        super::components::sync_gpui_theme(self.dark, &self.palette, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 全局键盘快捷键
    // ---------------------------------------------------------------------

    pub(crate) fn handle_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = keystroke.key.to_lowercase();
        let mods = keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        let modal_open = self.dialog.is_some()
            || self.overlay.is_some()
            || self.search.open
            || self.context_menu.is_some()
            || self.grid_context_menu.is_some()
            || self.folder_context_menu.is_some();
        let text_focus = self.editing.is_some()
            || self.table_desc_edit.is_some()
            || self.inspector_text_focus(window, cx);
        // 没有焦点节点时网格拥有键盘；侧栏筛选、快速筛选等 Input 聚焦时
        // 方向键 / Delete / 剪贴板组合键应留给文本输入。
        let workspace_has_focus = window.focused(cx).is_none();

        if key == "escape" {
            if self.open_menu.is_some() {
                self.open_menu = None;
                cx.notify();
            } else if self.folder_context_menu.is_some() {
                self.folder_context_menu = None;
                cx.notify();
            } else if self.grid_context_menu.is_some() {
                self.grid_context_menu = None;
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
                let has_subform = matches!(
                    self.dialog.as_ref(),
                    Some(Dialog::NewObject(d)) if d.form.is_some()
                );
                if has_subform {
                    // Esc 先收起字段子表单并把焦点还给弹窗名称，不关闭整个弹窗。
                    self.cancel_new_object_field_form(window, cx);
                } else {
                    self.dialog = None;
                    cx.notify();
                }
            } else if self.search.open {
                self.close_search(window, cx);
            } else if self.editing.is_some() {
                self.editing = None;
                cx.notify();
            } else if self.table_desc_edit.is_some() {
                self.cancel_table_desc_edit(cx);
            } else if self.inspector_enum_dropdown.is_some() {
                self.close_inspector_enum_dropdown(cx);
            } else if self.cancel_focused_inspector_text(window, cx) {
                // 已把聚焦输入框还原为当前行值；不再关闭抽屉。
            } else if self.view == MainView::Table
                && (self.grid_selection.is_some() || self.selected_pk.is_some())
            {
                self.clear_grid_selection(cx);
            }
            return true;
        }

        if self.open_menu.is_some() {
            return true;
        }
        if self.search.open {
            if !self.search.hits.is_empty() && key == "down" {
                self.search.selected = (self.search.selected + 1).min(self.search.hits.len() - 1);
                self.search.scroll.scroll_to_item(self.search.selected);
                cx.notify();
                return true;
            } else if !self.search.hits.is_empty() && key == "up" {
                self.search.selected = self.search.selected.saturating_sub(1);
                self.search.scroll.scroll_to_item(self.search.selected);
                cx.notify();
                return true;
            }
            // 其余按键（文字、Enter、组合键）交给搜索输入框自己的处理。
            return false;
        }
        if ctrl
            && !mods.alt
            && !modal_open
            && !text_focus
            && workspace_has_focus
            && self.view == MainView::Table
            && !self.inspector_text_focus(window, cx)
        {
            let handled = match key.as_str() {
                "c" => self.copy_grid_selection(false, cx),
                "x" => self.copy_grid_selection(true, cx),
                "v" => self.paste_grid_clipboard(cx),
                _ => false,
            };
            if handled || matches!(key.as_str(), "c" | "x" | "v") {
                return true;
            }
        }
        if ctrl && let Some(command) = command_for_shortcut(&key, ctrl, mods.shift, mods.alt) {
            // 文本输入框聚焦时，撤销 / 重做属于输入框自己的文本历史；不要把 Ctrl+Z
            // 误当成行级撤销而吞掉，否则新建表名称等输入将无法正常文本撤销。
            if matches!(command, AppCommand::Undo | AppCommand::Redo) && !workspace_has_focus {
                return false;
            }
            let allowed = match command {
                AppCommand::Search => self.dialog.is_none() && self.overlay.is_none(),
                AppCommand::Undo | AppCommand::Redo => true,
                // 编辑中也可提交后切标签 / 关标签 / 创建等；解析失败会由 flush 拦截。
                _ => !modal_open,
            };
            if allowed {
                self.execute_command(command, window, cx);
                return true;
            }
            // 模态输入框内不成立的全局命令（例如 Ctrl+Enter）继续交给当前控件。
            return false;
        }
        if key == "f1" {
            if !modal_open {
                self.execute_command(AppCommand::Help, window, cx);
            }
            return true;
        }
        if modal_open || text_focus || mods.alt {
            return false;
        }
        if self.view == MainView::Table && workspace_has_focus {
            if key == "up" {
                self.move_row_selection(-1, cx);
                return true;
            } else if key == "down" {
                self.move_row_selection(1, cx);
                return true;
            } else if key == "delete" || key == "backspace" {
                self.delete_grid_selection(cx);
                return true;
            }
        }
        false
    }
}

/// `Sync` 迁移后哪些已有表的行快照需要失效。新增表没有历史；未变化的表（包括
/// 仅新增未使用的枚举 / 值对象、创建目录）保留自己的撤销栈。
fn changed_tables_for_sync(old: &SchemaCatalog, new: &SchemaCatalog) -> Vec<String> {
    let mut changed = Vec::new();
    for table in &new.tables {
        if let Some(old_table) = old.find_table(&table.name)
            && old_table != table
        {
            changed.push(table.name.clone());
        }
    }
    changed
}

pub fn all_folder_paths(catalog: &SchemaCatalog) -> HashSet<String> {
    catalog.all_folders().into_iter().collect()
}

pub fn table_mentions_target(fields: &[crate::schema::FieldSchema], target: &str) -> bool {
    fields
        .iter()
        .any(|f| field_mentions_target(&f.kind, target))
}

#[cfg(test)]
mod tests {
    use super::changed_tables_for_sync;
    use crate::schema::{FieldKind, SchemaCatalog};
    use std::path::Path;

    #[test]
    fn sync_scope_ignores_new_and_unchanged_tables() {
        let base =
            SchemaCatalog::load(Path::new("protobuf"), "tables.proto").expect("proto 应合法");

        let mut only_new = base.clone();
        let mut extra = base.tables[0].clone();
        extra.name = "BrandNewTable".to_string();
        only_new.tables.push(extra);
        assert!(changed_tables_for_sync(&base, &only_new).is_empty());

        let mut edited = base.clone();
        let table = edited
            .tables
            .iter_mut()
            .find(|table| table.name == "ItemTable")
            .expect("ItemTable 应存在");
        table.desc.push('!');
        assert_eq!(
            changed_tables_for_sync(&base, &edited),
            vec!["ItemTable".to_string()]
        );

        let mut enum_changed = base.clone();
        let item_table = enum_changed
            .tables
            .iter_mut()
            .find(|table| table.name == "ItemTable")
            .expect("ItemTable 应存在");
        let kind_field = item_table
            .fields
            .iter_mut()
            .find(|field| field.name == "kind")
            .expect("ItemTable.kind 应存在");
        let FieldKind::Enum(enumeration) = &mut kind_field.kind else {
            panic!("ItemTable.kind 应为枚举字段");
        };
        enumeration.variants.push(("NewVariant".to_string(), 99));
        // ItemEnum 只被 ItemTable.kind 使用；嵌入枚举变化应让 ItemTable 失效。
        assert_eq!(
            changed_tables_for_sync(&base, &enum_changed),
            vec!["ItemTable".to_string()]
        );
    }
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

fn collect_ref_targets(fields: &[FieldSchema], targets: &mut HashSet<String>) {
    for field in fields {
        match &field.kind {
            FieldKind::Ref(reference) => {
                targets.insert(reference.target_table.clone());
            }
            FieldKind::Object(object) => collect_ref_targets(&object.fields, targets),
            FieldKind::List(item) => match item.as_ref() {
                ListItemKind::Ref(reference) => {
                    targets.insert(reference.target_table.clone());
                }
                ListItemKind::Object(object) => collect_ref_targets(&object.fields, targets),
                _ => {}
            },
            _ => {}
        }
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
        let menu_bar = self.render_menu_bar(cx);
        let rail = self.render_activity_rail(cx);
        let show_sidebar = self.view != MainView::Studio && self.sidebar_open;
        let sidebar = if show_sidebar {
            Some(self.render_sidebar(cx))
        } else {
            None
        };
        let tab_strip = self.render_tab_strip(cx);
        let main = self.render_main(window, cx);
        let status = self.render_statusbar(cx);
        let inspector = (self.view == MainView::Table).then(|| self.render_inspector(window, cx));
        let overlays = self.render_overlays(window, cx);
        let dialog = self.render_dialog(window, cx);
        let context_menu = self.render_table_context_menu(window, cx);
        let grid_context_menu = self.render_grid_context_menu(cx);
        let folder_context_menu = self.render_folder_context_menu(window, cx);
        let menu_overlay = self.render_menu_overlay(cx);

        let editor = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .child(tab_strip)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(main)
                    .when_some(inspector, |el, inspector| el.child(inspector)),
            );
        let workspace = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(rail)
            .when_some(sidebar, |el, sidebar| el.child(sidebar))
            .child(editor);

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text)
            .font_family(UI_FONT)
            .text_size(px(13.))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.dragging() {
                    this.update_active_resize(event.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_resize(cx)),
            )
            .child(menu_bar)
            .child(workspace)
            .child(status)
            .children(overlays)
            .when_some(dialog, |el, dialog| el.child(dialog))
            .when_some(context_menu, |el, menu| el.child(menu))
            .when_some(grid_context_menu, |el, menu| el.child(menu))
            .when_some(folder_context_menu, |el, menu| el.child(menu))
            .children(menu_overlay)
    }
}

impl LubanEvoApp {
    /// 左侧 46px 活动栏：配置表 / 对象与枚举 / 搜索，对应 Zed 的 activity dock 层级。
    fn render_activity_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let table_active = self.view != MainView::Studio;
        let studio_active = self.view == MainView::Studio;
        let explorer = rail_button("rail-explorer", table_active, IconName::Database, p);
        // 当前视图的图标不再弹 tooltip：它会在点击后压在左栏标题与 CTA 上。
        let explorer = if table_active {
            explorer
        } else {
            explorer.tooltip(|_, cx| {
                cx.new(|_| super::components::TextTooltip {
                    text: "配置表与目录  Ctrl+B",
                })
                .into()
            })
        };
        let explorer = explorer.on_click(cx.listener(|this, _, window, cx| {
            if this.view == MainView::Studio {
                this.sidebar_open = true;
                if !this.return_to_table_tab(window, cx) {
                    this.sidebar_open = false;
                    this.set_toast(false, "还没有可打开的配置表");
                    cx.notify();
                }
            } else {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }
        }));
        let studio = rail_button("rail-studio", studio_active, IconName::Shapes, p);
        let studio = if studio_active {
            studio
        } else {
            studio.tooltip(|_, cx| {
                cx.new(|_| super::components::TextTooltip {
                    text: "对象与枚举库",
                })
                .into()
            })
        };
        let studio = studio.on_click(cx.listener(|this, _, window, cx| {
            this.open_studio_tab(window, cx);
        }));
        let search = rail_button("rail-search", false, IconName::Search, p)
            .tooltip(|_, cx| {
                cx.new(|_| super::components::TextTooltip {
                    text: "搜索配置  Ctrl+K",
                })
                .into()
            })
            .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)));

        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .w(px(46.))
            .h_full()
            .flex_none()
            .py_2()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(explorer)
            .child(studio)
            .child(div().w(px(22.)).h(px(1.)).my_1().bg(p.border))
            .child(search)
            .into_any_element()
    }

    fn render_statusbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (text, color, dot) = match &self.toast {
            Some(t) if t.error => (t.text.clone(), p.danger, p.danger),
            Some(t) => (t.text.clone(), p.text2, p.success),
            None => (
                format!("就绪 · SQLite · {}", self.config.db_path.display()),
                p.muted,
                p.success,
            ),
        };
        let mut right = div().flex().flex_row().items_center().gap_2().flex_none();
        if self.view != MainView::Studio {
            let visible = self.visible_row_count();
            let label = if visible == self.total_rows {
                format!("{} 行", self.total_rows)
            } else {
                format!("筛选 {} / {} 行", visible, self.total_rows)
            };
            right = right
                .child(div().font_family(CODE_FONT).child(label))
                .child(div().w(px(1.)).h(px(12.)).bg(p.border));
        }
        right = right.child(
            div()
                .text_size(px(10.5))
                .text_color(p.muted)
                .child("导出范围"),
        );
        for (id, label, command) in [
            ("status-scope-all", "全部", AppCommand::ScopeAll),
            ("status-scope-client", "前端 c", AppCommand::ScopeClient),
            ("status-scope-server", "后端 s", AppCommand::ScopeServer),
        ] {
            let selected = self.export_scope
                == match command {
                    AppCommand::ScopeAll => ExportScope::All,
                    AppCommand::ScopeClient => ExportScope::Client,
                    _ => ExportScope::Server,
                };
            let chip = div()
                .id(id)
                .flex()
                .items_center()
                .h(px(19.))
                .px(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_size(px(11.))
                .when(selected, |el| {
                    el.bg(p.accent_soft)
                        .text_color(p.accent_text)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!selected, |el| el.text_color(p.muted))
                .hover(move |style| {
                    if selected {
                        style.bg(p.accent_soft).text_color(p.accent_text)
                    } else {
                        style.bg(p.hover).text_color(p.text2)
                    }
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.execute_command(command, window, cx);
                }))
                .child(label);
            right = right.child(chip);
        }

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .h(px(26.))
            .flex_none()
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
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .w(px(5.))
                            .h(px(5.))
                            .rounded(px(3.))
                            .flex_none()
                            .bg(dot),
                    )
                    .child(
                        div()
                            .text_color(color)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(text),
                    ),
            )
            .child(right)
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

        let mut tree = FolderNode::default();
        if filter.is_empty() {
            for folder in &self.catalog.folders {
                let segments: Vec<&str> = folder.split('/').collect();
                tree.insert_folder(&segments);
            }
        }
        for tbl in self.catalog.tables_in_display_order() {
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
        let table_count = self.catalog.tables.len();
        let db_name = self
            .config
            .db_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.db")
            .to_string();
        let root_drop_active =
            cx.has_active_drag() && self.drag_hover == Some(TableDropHover::RootFolder);
        let dragging = cx.has_active_drag();

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .h(px(42.))
            .px_3()
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(icon(IconName::Database, 14., p.muted))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("配置库"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.muted)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(format!("{db_name} · {table_count} 张表")),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .flex_none()
                    .child(
                        icon_button("sidebar-new-table", "新建配置表  Ctrl+N", p)
                            .on_click(cx.listener(|this, _, window, cx| {
                                super::new_table::open_new_table_tab(this, window, cx);
                            }))
                            .child(icon(IconName::FilePlus, 15., p.text2)),
                    )
                    .child(
                        icon_button("sidebar-new-folder", "新建目录  Ctrl+Shift+N", p)
                            .on_click(cx.listener(|this, _, window, cx| {
                                super::dialog::open_new_folder_dialog(this, None, window, cx);
                            }))
                            .child(icon(IconName::FolderPlus, 15., p.text2)),
                    ),
            );

        let mut list = div()
            .id("sidebar-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt(px(2.))
            .on_aux_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.is_right_click() {
                    this.open_root_context_menu(event.position(), window, cx);
                }
            }));
        list = list
            .child(self.render_folder_tree(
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
            ))
            .child(div().flex_1().min_h(px(24.)));

        let sidebar_width = self.sidebar_width;
        div()
            .relative()
            .flex()
            .flex_col()
            .w(px(sidebar_width))
            .flex_none()
            .h_full()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(header)
            .child(
                div().px_2().pb_2().flex_none().child(
                    Input::new(&self.sidebar_filter_input)
                        .small()
                        .cleanable(true)
                        .w_full(),
                ),
            )
            .child(list)
            .child(
                div()
                    .id("sidebar-root-drop")
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(30.))
                    .px_3()
                    .border_t_1()
                    .border_color(p.border)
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
                    .on_aux_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        if event.is_right_click() {
                            cx.stop_propagation();
                            this.open_root_context_menu(event.position(), window, cx);
                        }
                    }))
                    .child(icon(IconName::FolderInput, 13., p.muted))
                    .child(div().text_size(px(11.)).text_color(p.muted).child("根目录"))
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child(if dragging {
                                "释放以移出目录"
                            } else {
                                "SQLite"
                            }),
                    ),
            )
            .child(
                div()
                    .id("sidebar-resize-handle")
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(px(RESIZE_HANDLE_WIDTH))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .hover(move |style| style.bg(p.accent))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, _, cx| {
                            this.begin_resize(ResizeTarget::Sidebar, sidebar_width, event, cx)
                        }),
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
            col = col.child(
                div()
                    .id(SharedString::from(format!("folder-{full_path}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.))
                    .h(px(26.))
                    .pl(px(8. + depth as f32 * 14.))
                    .pr_2()
                    .cursor_pointer()
                    .rounded(px(4.))
                    .when(folder_drop_hover, |el| el.bg(p.accent_soft))
                    .hover(|s| s.bg(p.hover))
                    .child(icon(
                        if is_expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        12.,
                        p.muted,
                    ))
                    .child(icon(
                        if is_expanded {
                            IconName::FolderOpen
                        } else {
                            IconName::FolderClosed
                        },
                        13.,
                        p.muted,
                    ))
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
                            .text_size(px(10.5))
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
                    .child(icon(
                        IconName::Table2,
                        13.,
                        if is_active { p.accent_text } else { p.muted },
                    ))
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
                            .text_size(px(10.5))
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
        }
        col.into_any_element()
    }
}

fn rail_button(
    id: impl Into<ElementId>,
    active: bool,
    icon_name: IconName,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(34.))
        .h(px(34.))
        .flex_none()
        .rounded(px(7.))
        .cursor_pointer()
        .when(active, |el| el.bg(p.selected))
        .hover(move |style| style.bg(if active { p.selected } else { p.hover }))
        .child(icon(
            icon_name,
            17.,
            if active { p.accent_text } else { p.text2 },
        ))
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

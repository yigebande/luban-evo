//! 数据网格的列布局、自动列宽、对齐方式与可拖动分隔条。
//!
//! 这里只保存会话内偏好：列宽和分栏宽度不写回 proto / SQLite，也不跨重启持久化。

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::assets::IconName;
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::ScalarType;
use crate::storage::LeafKind;

use super::app::LubanEvoApp;
use super::table_view::{GridColumn, GridKind, cell_display_text};
use super::type_badge::TYPE_BADGE_PADDING_X;

pub const ROW_HEADER_WIDTH: f32 = 40.;
pub const MIN_COLUMN_WIDTH: f32 = 84.;
pub const MAX_COLUMN_WIDTH: f32 = 680.;
pub const RESIZE_HANDLE_WIDTH: f32 = 6.;

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 248.;
pub const MIN_SIDEBAR_WIDTH: f32 = 190.;
pub const MAX_SIDEBAR_WIDTH: f32 = 360.;
pub const DEFAULT_INSPECTOR_WIDTH: f32 = 344.;
pub const MIN_INSPECTOR_WIDTH: f32 = 280.;
pub const MAX_INSPECTOR_WIDTH: f32 = 480.;

/// 新建配置表标签页左右卡片的可拖动分隔条与最小宽度约束。
pub const NEW_TABLE_SPLIT_HANDLE_WIDTH: f32 = 8.;
pub const MIN_NEW_TABLE_LEFT_WIDTH: f32 = 360.;
pub const MIN_NEW_TABLE_PREVIEW_WIDTH: f32 = 320.;
pub const MAX_NEW_TABLE_LEFT_WIDTH: f32 = 1600.;

/// 文本列按 30 个字符计算自然宽度；超过后保持 30 字符宽度并用省略号显示余下内容。
const TEXT_FIT_CHAR_LIMIT: usize = 30;
/// 数字、枚举、引用与列表等非纯文本列留出更宽松的完整显示空间，同时避免异常数据撑破布局。
const OTHER_FIT_CHAR_LIMIT: usize = 48;
const PIXELS_PER_UNIT: f32 = 7.1;
const HEADER_META_PIXELS_PER_UNIT: f32 = 6.0;
const CELL_HORIZONTAL_PADDING: f32 = 28.;
const HEADER_ALIGNMENT_RESERVE: f32 = 26.;
/// 表头列自身的左右内边距（`px_2`，各 8px）。
const HEADER_HORIZONTAL_PADDING: f32 = 16.;
/// 类型徽标与导出端胶囊之间的 `gap_1`。
const HEADER_META_GAP: f32 = 4.;
/// 导出端胶囊左右内边距（`px(5.)`，各 5px）。
const EXPORT_CHIP_HORIZONTAL_PADDING: f32 = 10.;
/// 导出控件文本为 `c,s ▾`：空格占一个单位，箭头按全角占两个单位。
const EXPORT_CHEVRON_UNITS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnAlign {
    Left,
    Center,
    Right,
}

impl ColumnAlign {
    pub fn next(self) -> Self {
        match self {
            Self::Left => Self::Center,
            Self::Center => Self::Right,
            Self::Right => Self::Left,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "左对齐",
            Self::Center => "居中",
            Self::Right => "右对齐",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Left => IconName::AlignStartHorizontal,
            Self::Center => IconName::AlignCenterHorizontal,
            Self::Right => IconName::AlignEndHorizontal,
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Left => "列内容：左对齐 · 点击切换",
            Self::Center => "列内容：居中 · 点击切换",
            Self::Right => "列内容：右对齐 · 点击切换",
        }
    }

    pub fn text_align(self) -> TextAlign {
        match self {
            Self::Left => TextAlign::Left,
            Self::Center => TextAlign::Center,
            Self::Right => TextAlign::Right,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnStyle {
    pub width: f32,
    pub align: ColumnAlign,
}

pub fn default_column_align(col: &GridColumn) -> ColumnAlign {
    if matches!(
        &col.kind,
        GridKind::Leaf(LeafKind::Scalar(scalar)) if scalar.is_numeric()
    ) {
        ColumnAlign::Right
    } else {
        ColumnAlign::Left
    }
}

fn is_text_column(col: &GridColumn) -> bool {
    matches!(
        &col.kind,
        GridKind::Leaf(LeafKind::Scalar(ScalarType::String)) | GridKind::List(_)
    )
}

fn char_units(ch: char) -> usize {
    if ch.is_ascii() || ch == '…' { 1 } else { 2 }
}

fn capped_units(text: &str, char_limit: usize) -> usize {
    text.chars().take(char_limit).map(char_units).sum()
}

/// 按字段类型、两行表头与当前整表内容计算一列的自然宽度。
///
/// 第一行保留字段名、排序箭头与对齐按钮；第二行必须同时容纳类型徽标和导出端胶囊，
/// 因此类型文字的真实内边距、两者间距与列内边距都计入。中文等全角字符按两个显示单位计；
/// 纯文本列只测量前 30 个字符，因此超长说明不会把列无限撑宽。
pub fn auto_fit_width(
    col: &GridColumn,
    rows: &[JsonValue],
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
) -> f32 {
    let char_limit = if is_text_column(col) {
        TEXT_FIT_CHAR_LIMIT
    } else {
        OTHER_FIT_CHAR_LIMIT
    };
    let cell_units = rows
        .iter()
        .map(|row| capped_units(&cell_display_text(col, row, display_names), char_limit))
        .max()
        .unwrap_or(0);
    let title_px = capped_units(&col.label, OTHER_FIT_CHAR_LIMIT) as f32 * PIXELS_PER_UNIT
        + HEADER_ALIGNMENT_RESERVE;
    let type_px = capped_units(&col.type_label(), OTHER_FIT_CHAR_LIMIT) as f32
        * HEADER_META_PIXELS_PER_UNIT
        + TYPE_BADGE_PADDING_X * 2.;
    let export_px = (capped_units(col.export.as_str(), OTHER_FIT_CHAR_LIMIT) + EXPORT_CHEVRON_UNITS)
        as f32
        * HEADER_META_PIXELS_PER_UNIT
        + EXPORT_CHIP_HORIZONTAL_PADDING;
    let meta_px = type_px + export_px + HEADER_META_GAP + HEADER_HORIZONTAL_PADDING;
    let cell_px = cell_units as f32 * PIXELS_PER_UNIT + CELL_HORIZONTAL_PADDING;
    (cell_px.max(title_px + CELL_HORIZONTAL_PADDING).max(meta_px))
        .clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)
}

/// 给新出现的列建立自然宽度与默认对齐；已有列保留用户拖动或重置后的选择。
/// 字段被删除或改名后，旧键会从会话状态中清除。
pub fn sync_column_styles(
    styles: &mut BTreeMap<String, ColumnStyle>,
    columns: &[GridColumn],
    rows: &[JsonValue],
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
) {
    let valid: BTreeSet<&str> = columns.iter().map(|col| col.col_name.as_str()).collect();
    styles.retain(|name, _| valid.contains(name.as_str()));
    for col in columns {
        styles
            .entry(col.col_name.clone())
            .or_insert_with(|| ColumnStyle {
                width: auto_fit_width(col, rows, display_names),
                align: default_column_align(col),
            });
    }
}

/// 把新表标签页的可用宽度分配给结构化编辑卡片与 Proto 预览卡片。
/// 未拖动时左侧占 58%；拖动后优先使用保存的左宽，但始终给预览保留最小宽度。
pub fn resolve_new_table_split(
    content_width: f32,
    preferred_left_width: Option<f32>,
) -> (f32, f32) {
    let available = (content_width - NEW_TABLE_SPLIT_HANDLE_WIDTH)
        .max(MIN_NEW_TABLE_LEFT_WIDTH + MIN_NEW_TABLE_PREVIEW_WIDTH);
    let max_left = (available - MIN_NEW_TABLE_PREVIEW_WIDTH).max(MIN_NEW_TABLE_LEFT_WIDTH);
    let default_left = (available * 0.58).clamp(MIN_NEW_TABLE_LEFT_WIDTH, max_left);
    let left = preferred_left_width
        .unwrap_or(default_left)
        .clamp(MIN_NEW_TABLE_LEFT_WIDTH, max_left)
        .round();
    (left, (available - left).round())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResizeTarget {
    Sidebar,
    Inspector,
    Column(String),
    NewTableSplit,
}

#[derive(Debug, Clone)]
pub struct ActiveResize {
    pub target: ResizeTarget,
    pub origin_x: f32,
    pub start_width: f32,
}

impl LubanEvoApp {
    /// 按下分隔条时记录起点；后续鼠标移动由根视图统一接收，因此指针离开 6px 热区也不会丢拖动。
    pub(crate) fn begin_resize(
        &mut self,
        target: ResizeTarget,
        start_width: f32,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.active_resize = Some(ActiveResize {
            target,
            origin_x: f32::from(event.position.x),
            start_width,
        });
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn update_active_resize(&mut self, pointer_x: Pixels, cx: &mut Context<Self>) {
        let Some(resize) = self.active_resize.clone() else {
            return;
        };
        let delta_x = f32::from(pointer_x) - resize.origin_x;
        match resize.target {
            ResizeTarget::Sidebar => {
                let next = (resize.start_width + delta_x)
                    .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
                    .round();
                if self.sidebar_width != next {
                    self.sidebar_width = next;
                    cx.notify();
                }
            }
            ResizeTarget::Inspector => {
                let next = (resize.start_width - delta_x)
                    .clamp(MIN_INSPECTOR_WIDTH, MAX_INSPECTOR_WIDTH)
                    .round();
                if self.inspector_width != next {
                    self.inspector_width = next;
                    cx.notify();
                }
            }
            ResizeTarget::Column(col_name) => {
                let next = (resize.start_width + delta_x)
                    .clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)
                    .round();
                if let Some(style) = self.column_styles.get_mut(&col_name)
                    && style.width != next
                {
                    style.width = next;
                    cx.notify();
                }
            }
            ResizeTarget::NewTableSplit => {
                let next = (resize.start_width + delta_x)
                    .clamp(MIN_NEW_TABLE_LEFT_WIDTH, MAX_NEW_TABLE_LEFT_WIDTH)
                    .round();
                if let Some(editor) = self.new_table_editor.as_mut()
                    && editor.left_width != Some(next)
                {
                    editor.left_width = Some(next);
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if self.active_resize.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn cycle_column_alignment(&mut self, col_name: &str, cx: &mut Context<Self>) {
        if let Some(style) = self.column_styles.get_mut(col_name) {
            style.align = style.align.next();
            cx.notify();
        }
    }
}

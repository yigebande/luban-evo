//! 浮层：全库搜索、枚举 / 引用选择器、导出端菜单、列表编辑与标量输入。

use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::{ExportTarget, ListItemKind, ScalarType};
use crate::storage::{GlobalSearchHit, RefCandidate};

use super::app::LubanEvoApp;
use super::components::{
    BackdropTarget, Button, CODE_FONT, icon, modal_backdrop, modal_card, overlay_header,
};
use super::item_editor::ListItemEditorState;
use super::table_view::{
    format_object_item_summary, format_ref_value, json_val_plain, parse_scalar_str,
};

pub struct ExportMenu {
    pub table_name: String,
    pub path: Vec<String>,
    pub label: String,
    pub current: ExportTarget,
}

pub struct EnumPicker {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub field_label: String,
    pub variants: Vec<(String, i32)>,
    pub current: String,
}

pub struct RefPicker {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub field_label: String,
    pub target_table: String,
    pub target_field: String,
    pub filter_text: Option<String>,
    pub candidates: Vec<RefCandidate>,
    pub current: String,
    pub search: String,
    /// 与 `candidates` 对齐的小写检索键（主键 / 显示名 / 摘要），打开时算一次。
    pub search_keys: Vec<String>,
    pub search_input: Entity<InputState>,
    pub scroll: ScrollHandle,
    pub(crate) _sub: Subscription,
}

pub struct ValueInputState {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub field_label: String,
    pub scalar: ScalarType,
    pub input: Entity<InputState>,
    pub error: Option<String>,
    _sub: Subscription,
}

pub struct ListEditorState {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub field_name: String,
    pub item_kind: ListItemKind,
    pub items: Vec<JsonValue>,
    pub add_input: Option<Entity<InputState>>,
    pub ref_candidates: Vec<RefCandidate>,
    pub ref_candidate_total: usize,
    pub error: Option<String>,
}

pub enum Overlay {
    Export(ExportMenu),
    Enum(EnumPicker),
    Ref(RefPicker),
    Value(ValueInputState),
    List(ListEditorState),
    ListItem(Box<ListItemEditorState>),
}

/// 引用选择器 / 列表引用候选的本地检索键：打开时预计算，避免每键对每候选重复 lowercase。
pub(crate) fn ref_candidate_search_key(candidate: &RefCandidate) -> String {
    format!(
        "{}\n{}\n{}",
        candidate.pk_display, candidate.display_name, candidate.extra_summary
    )
    .to_lowercase()
}

pub(crate) fn ref_search_key_matches(search_key: &str, query_lower: &str) -> bool {
    query_lower.is_empty() || search_key.contains(query_lower)
}

impl LubanEvoApp {
    pub(crate) fn render_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if self.search.open {
            out.push(self.render_search_overlay(window, cx));
        }
        if let Some(overlay) = &self.overlay {
            let p = self.palette;
            let el = match overlay {
                Overlay::ListItem(_) => self.render_list_item_overlay(cx),
                Overlay::Export(m) => {
                    let table_name = m.table_name.clone();
                    let path = m.path.clone();
                    let label = m.label.clone();
                    let current = m.current;
                    let mut items = div().flex().flex_col().gap_1().p_3();
                    for (target, title) in [
                        (ExportTarget::Both, "c,s  ·  前后端"),
                        (ExportTarget::Client, "c  ·  仅前端"),
                        (ExportTarget::Server, "s  ·  仅后端"),
                    ] {
                        let selected = target == current;
                        let mut b = Button::new(SharedString::from(format!(
                            "export-opt-{}",
                            target.as_str()
                        )))
                        .small()
                        .label(format!(
                            "{}   {}",
                            if selected { "✓" } else { " " },
                            title
                        ));
                        b = if selected { b.primary() } else { b.ghost() };
                        let t = table_name.clone();
                        let path = path.clone();
                        items =
                            items.child(b.w_full().on_click(cx.listener(move |this, _, _, cx| {
                                this.set_field_export(&t, &path, target, cx);
                            })));
                    }
                    let card = modal_card("overlay-export-card", 390., p, cx)
                        .child(overlay_header(format!("导出端 · {label}"), "", p))
                        .child(items)
                        .into_any_element();
                    modal_backdrop(
                        "overlay-export-backdrop",
                        BackdropTarget::Overlay,
                        p,
                        cx,
                        card,
                    )
                }
                Overlay::Enum(m) => {
                    let pk = m.pk.clone();
                    let path = m.path.clone();
                    let title = format!("选择 · {}", m.field_label);
                    let variants = m.variants.clone();
                    let current = m.current.clone();
                    let mut list = div()
                        .id("enum-picker-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_1();
                    for (vname, num) in variants {
                        let selected = vname == current;
                        let mut b =
                            Button::new(SharedString::from(format!("enum-opt-{num}-{vname}")))
                                .small()
                                .label(format!("{vname}  ({num})"));
                        b = if selected { b.primary() } else { b.ghost() };
                        let pk = pk.clone();
                        let path = path.clone();
                        let v = vname.clone();
                        list =
                            list.child(b.w_full().on_click(cx.listener(move |this, _, _, cx| {
                                if this.commit_cell_value(
                                    &pk,
                                    &path,
                                    JsonValue::String(v.clone()),
                                    cx,
                                ) {
                                    this.overlay = None;
                                }
                                cx.notify();
                            })));
                    }
                    let card = modal_card("overlay-enum-card", 340., p, cx)
                        .child(overlay_header(title, "", p))
                        .child(list)
                        .into_any_element();
                    modal_backdrop(
                        "overlay-enum-backdrop",
                        BackdropTarget::Overlay,
                        p,
                        cx,
                        card,
                    )
                }
                Overlay::Ref(m) => {
                    let pk = m.pk.clone();
                    let path = m.path.clone();
                    let title = format!("选择引用 · {}", m.field_label);
                    let subtitle = match &m.filter_text {
                        Some(f) if !f.trim().is_empty() => {
                            format!("→ {}.{} · {}", m.target_table, m.target_field, f.trim())
                        }
                        _ => format!("→ {}.{}", m.target_table, m.target_field),
                    };
                    let search_query = m.search.trim().to_lowercase();
                    let total = m.candidates.len();
                    let current = m.current.clone();
                    let search_input = m.search_input.clone();
                    let scroll = m.scroll.clone();
                    let matched_total = m
                        .search_keys
                        .iter()
                        .filter(|key| ref_search_key_matches(key, &search_query))
                        .count();
                    let mut candidates: Vec<RefCandidate> = m
                        .candidates
                        .iter()
                        .zip(m.search_keys.iter())
                        .filter(|(_, key)| ref_search_key_matches(key, &search_query))
                        .take(200)
                        .map(|(candidate, _)| candidate.clone())
                        .collect();
                    // 当前值超出前 200 时仍置顶显示，避免用户看不到“当前选中”是哪一项。
                    let mut current_pinned = false;
                    if search_query.is_empty()
                        && !current.is_empty()
                        && !candidates.iter().any(|c| c.pk_display == current)
                        && let Some(pos) = m.candidates.iter().position(|c| c.pk_display == current)
                    {
                        candidates.insert(0, m.candidates[pos].clone());
                        current_pinned = true;
                    }
                    let mut list = div()
                        .id("ref-picker-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .max_h(px(340.))
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .p_3()
                        .gap_1();
                    if total > 0 {
                        let range = if matched_total > 200 {
                            if search_query.is_empty() {
                                if current_pinned {
                                    format!(
                                        "共 {total} 个候选 · 仅显示前 200 个（当前值已置顶），请输入主键或名称缩小范围"
                                    )
                                } else {
                                    format!(
                                        "共 {total} 个候选 · 仅显示前 200 个，请输入主键或名称缩小范围"
                                    )
                                }
                            } else {
                                format!(
                                    "匹配 {matched_total} 个 · 仅显示前 200 个，请继续输入缩小范围"
                                )
                            }
                        } else if search_query.is_empty() {
                            format!("共 {total} 个候选")
                        } else {
                            format!("匹配 {matched_total} / {total} 个候选")
                        };
                        list = list.child(
                            div()
                                .px_1()
                                .pb_1()
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .child(range),
                        );
                    }
                    if candidates.is_empty() {
                        list = list.child(
                            div()
                                .px_1()
                                .py_2()
                                .text_color(if total == 0 { p.warn } else { p.muted })
                                .child(if total == 0 {
                                    "无可用候选"
                                } else {
                                    "没有匹配的候选"
                                }),
                        );
                    }
                    for c in candidates {
                        let selected = c.pk_display == current;
                        let label = if c.extra_summary.is_empty() {
                            format!("#{}   {}", c.pk_display, c.display_name)
                        } else {
                            format!(
                                "#{}   {}   [{}]",
                                c.pk_display, c.display_name, c.extra_summary
                            )
                        };
                        let mut b =
                            Button::new(SharedString::from(format!("ref-opt-{}", c.pk_display)))
                                .small()
                                .label(if selected {
                                    format!("✓ {label}")
                                } else {
                                    label
                                });
                        b = if selected { b.primary() } else { b.ghost() };
                        let pk = pk.clone();
                        let path = path.clone();
                        let value = c.pk_json.clone();
                        list =
                            list.child(b.w_full().on_click(cx.listener(move |this, _, _, cx| {
                                if this.commit_cell_value(&pk, &path, value.clone(), cx) {
                                    this.overlay = None;
                                }
                                cx.notify();
                            })));
                    }
                    let card = modal_card("overlay-ref-card", 480., p, cx)
                        .child(overlay_header(title, subtitle, p))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(p.border)
                                .child(icon(IconName::Search, 14., p.muted))
                                .child(Input::new(&search_input).small().cleanable(true).w_full()),
                        )
                        .child(list)
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .px_4()
                                .py_2()
                                .border_t_1()
                                .border_color(p.border)
                                .child(
                                    Button::new("ref-picker-cancel")
                                        .ghost()
                                        .small()
                                        .label("取消")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element();
                    modal_backdrop("overlay-ref-backdrop", BackdropTarget::Overlay, p, cx, card)
                }
                Overlay::Value(m) => {
                    let state = m.input.clone();
                    let title = format!("编辑 · {}", m.field_label);
                    let subtitle = m.scalar.display_name().to_string();
                    let error = m.error.clone();
                    let mut body = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .child(Input::new(&state).w_full());
                    if let Some(err) = error {
                        body =
                            body.child(div().text_color(p.danger).text_size(px(11.5)).child(err));
                    }
                    body = body.child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .pt_2()
                            .child(
                                Button::new("value-cancel")
                                    .ghost()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.overlay = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("value-save")
                                    .primary()
                                    .small()
                                    .label("保存")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.save_value_overlay(cx)),
                                    ),
                            ),
                    );
                    let card = modal_card("overlay-value-card", 460., p, cx)
                        .child(overlay_header(title, subtitle, p))
                        .child(body)
                        .into_any_element();
                    modal_backdrop(
                        "overlay-value-backdrop",
                        BackdropTarget::Overlay,
                        p,
                        cx,
                        card,
                    )
                }
                Overlay::List(m) => self.render_list_overlay(
                    m.table_name.clone(),
                    m.pk.clone(),
                    m.path.clone(),
                    m.field_name.clone(),
                    m.item_kind.clone(),
                    m.items.clone(),
                    m.add_input.clone(),
                    m.ref_candidates.clone(),
                    m.ref_candidate_total,
                    m.error.clone(),
                    p,
                    cx,
                ),
            };
            out.push(el);
        }
        for (i, _) in self.sidebar.highlight.iter().enumerate() {
            let _ = i;
        }
        out
    }

    fn render_search_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let hits: Vec<GlobalSearchHit> = self.search.hits.clone();
        let selected = self.search.selected;
        let search_scroll = self.search.scroll.clone();
        let query_empty = self.search_input.read(cx).value().trim().is_empty();

        let mut body = div()
            .id("search-results")
            .flex()
            .flex_col()
            .gap(px(2.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .track_scroll(&search_scroll)
            .p_2();
        if query_empty {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py(px(36.))
                    .child(icon(IconName::Search, 24., p.muted))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text2)
                            .child("搜索全库配置行的主键 ID 或名称"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child("例如输入 2001、Tool 或 金币"),
                    ),
            );
        } else if self.search.pending {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py(px(36.))
                    .child(icon(IconName::Search, 24., p.muted))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text2)
                            .child("正在搜索…"),
                    ),
            );
        } else if hits.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py(px(36.))
                    .child(icon(IconName::Search, 24., p.muted))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text2)
                            .child("没有找到匹配的配置行"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child("试试更短的关键词，或检查拼写。"),
                    ),
            );
        } else {
            for (idx, hit) in hits.iter().enumerate() {
                let is_selected = idx == selected;
                let table = hit.table_name.clone();
                let pk = hit.pk_display.clone();
                let mut row = div()
                    .id(SharedString::from(format!("search-hit-{idx}")))
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .min_h(px(40.))
                    .px_3()
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(is_selected, |el| el.bg(p.selected))
                    .hover(move |style| style.bg(if is_selected { p.selected } else { p.hover }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.search.selected = idx;
                        this.search.open = false;
                        this.jump_to_row(&table, &pk, window, cx);
                    }))
                    .child(
                        div()
                            .w(px(84.))
                            .flex_none()
                            .font_family(CODE_FONT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(11.5))
                            .text_color(p.accent_text)
                            .child(format!("#{}", hit.pk_display)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(12.5))
                            .text_color(p.text)
                            .child(hit.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(1.))
                            .w(px(176.))
                            .flex_none()
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .text_size(px(10.5))
                                    .text_color(p.text2)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(hit.table_name.clone()),
                            )
                            .when(!hit.folder.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(p.muted)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(hit.folder.clone()),
                                )
                            }),
                    );
                if is_selected {
                    row = row.child(
                        div()
                            .absolute()
                            .top(px(6.))
                            .bottom(px(6.))
                            .left(px(1.))
                            .w(px(2.))
                            .rounded(px(1.))
                            .bg(p.accent),
                    );
                }
                body = body.child(row);
            }
        }

        let result_count = if hits.is_empty() {
            String::new()
        } else {
            format!("{} 条结果", hits.len())
        };
        let card = modal_card("search-card", 680., p, cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(p.border)
                    .child(icon(IconName::Search, 16., p.accent_text))
                    .child(
                        Input::new(&self.search_input)
                            .small()
                            .cleanable(true)
                            .w_full(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .bg(p.header)
                    .border_b_1()
                    .border_color(p.border)
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(div().w(px(84.)).flex_none().child("主键 ID"))
                    .child(div().flex_1().child("名称"))
                    .child(
                        div()
                            .w(px(176.))
                            .flex_none()
                            .text_align(TextAlign::Right)
                            .child("配置表"),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(p.border)
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(div().child(result_count))
                    .child(div().child("↑↓ 选择  ·  Enter 打开  ·  Esc 关闭")),
            )
            .into_any_element();
        modal_backdrop("search-backdrop", BackdropTarget::Search, p, cx, card)
    }
    pub(crate) fn save_value_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::Value(v)) = &self.overlay else {
            return;
        };
        let raw = v.input.read(cx).value().to_string();
        let Some(value) = parse_scalar_str(v.scalar, &raw) else {
            let msg = format!("无法解析为 {}：{}", v.scalar.display_name(), raw.trim());
            if let Some(Overlay::Value(v)) = self.overlay.as_mut() {
                v.error = Some(msg.clone());
            }
            self.set_toast(true, msg);
            cx.notify();
            return;
        };
        let table_name = v.table_name.clone();
        let pk = v.pk.clone();
        let path = v.path.clone();
        let _ = table_name;
        if self.commit_cell_value(&pk, &path, value, cx) {
            self.overlay = None;
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn render_list_overlay(
        &mut self,
        table_name: String,
        pk: String,
        path: Vec<String>,
        field_name: String,
        item_kind: ListItemKind,
        items: Vec<JsonValue>,
        add_input: Option<Entity<InputState>>,
        ref_candidates: Vec<RefCandidate>,
        ref_candidate_total: usize,
        error: Option<String>,
        p: super::app::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut list = div()
            .id("list-editor-items")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(330.))
            .overflow_y_scroll()
            .p_3();
        if items.is_empty() {
            list = list.child(div().text_color(p.muted).py_2().child("暂无列表项"));
        }
        let display_names = self.display_names.clone();
        for (idx, item) in items.iter().enumerate() {
            let preview = match &item_kind {
                ListItemKind::Object(obj) => format_object_item_summary(obj, item, &display_names),
                ListItemKind::Ref(r) => format_ref_value(r, item, &display_names),
                _ => json_val_plain(item),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("list-row-{idx}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .bg(p.header)
                    .child(
                        div()
                            .w(px(22.))
                            .font_family(CODE_FONT)
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child(format!("{}", idx + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(12.))
                            .child(preview),
                    )
                    .child(
                        Button::new(SharedString::from(format!("list-edit-{idx}")))
                            .outline()
                            .small()
                            .compact()
                            .label("编辑")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                super::item_editor::open_list_item_editor(this, idx, window, cx);
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("list-remove-{idx}")))
                            .ghost()
                            .small()
                            .compact()
                            .label("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Overlay::List(l)) = this.overlay.as_mut()
                                    && idx < l.items.len()
                                {
                                    l.items.remove(idx);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }

        let mut add_area = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(p.border);
        match &item_kind {
            ListItemKind::Scalar(st) => {
                if let Some(input) = &add_input {
                    let input_clone = input.clone();
                    let st_copy = *st;
                    add_area = add_area.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Input::new(input).small().w(px(240.)))
                            .child(
                                Button::new("list-add-scalar")
                                    .outline()
                                    .small()
                                    .label("＋ 添加项")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.add_list_scalar(st_copy, &input_clone, window, cx);
                                    })),
                            ),
                    );
                }
            }
            ListItemKind::Enum(en) => {
                let mut chips = div().flex().flex_wrap().gap_1();
                for (vname, _) in &en.variants {
                    let v = vname.clone();
                    chips = chips.child(
                        Button::new(SharedString::from(format!("list-enum-add-{vname}")))
                            .outline()
                            .small()
                            .label(vname.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Overlay::List(l)) = this.overlay.as_mut() {
                                    l.items.push(JsonValue::String(v.clone()));
                                }
                                cx.notify();
                            })),
                    );
                }
                add_area = add_area.child(chips);
            }
            ListItemKind::Ref(_) => {
                let mut chips = div().flex().flex_wrap().gap_1();
                for c in ref_candidates {
                    let label = if c.display_name.is_empty() {
                        format!("#{}", c.pk_display)
                    } else {
                        format!("#{} {}", c.pk_display, c.display_name)
                    };
                    let value = c.pk_json.clone();
                    chips = chips.child(
                        Button::new(SharedString::from(format!("list-ref-add-{}", c.pk_display)))
                            .outline()
                            .small()
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Overlay::List(l)) = this.overlay.as_mut() {
                                    l.items.push(value.clone());
                                }
                                cx.notify();
                            })),
                    );
                }
                add_area = add_area
                    .child(chips)
                    .when(ref_candidate_total > 24, |area| {
                        area.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .child(format!("仅显示前 24 / 共 {ref_candidate_total} 个候选")),
                        )
                    });
            }
            ListItemKind::Object(obj) => {
                let obj_name = obj.name.clone();
                add_area = add_area.child(
                    Button::new("list-add-object")
                        .outline()
                        .small()
                        .label(format!("＋ 添加默认 {}", obj_name))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let kind = match this.overlay.as_ref() {
                                Some(Overlay::List(l)) => Some(l.item_kind.clone()),
                                _ => None,
                            };
                            if let Some(kind) = kind {
                                match this.default_list_item_json(&kind) {
                                    Ok(v) => {
                                        if let Some(Overlay::List(l)) = this.overlay.as_mut() {
                                            l.items.push(v);
                                        }
                                    }
                                    Err(err) => {
                                        this.set_toast(true, format!("无法添加列表项：{err:#}"))
                                    }
                                }
                            }
                            cx.notify();
                        })),
                );
            }
        }
        if let Some(err) = &error {
            add_area = add_area.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        let table_for_save = table_name.clone();
        let pk_for_save = pk.clone();
        let path_for_save = path.clone();
        let card = modal_card("overlay-list-card", 620., p, cx)
            .child(overlay_header(
                format!("编辑列表 · {}", field_name.clone()),
                format!("{} · {} 项", pretty_item_kind(&item_kind), items.len()),
                p,
            ))
            .child(list)
            .child(add_area)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(p.border)
                    .child(
                        Button::new("list-cancel")
                            .ghost()
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlay = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("list-save")
                            .primary()
                            .small()
                            .label("保存列表")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let items = match this.overlay.as_ref() {
                                    Some(Overlay::List(l)) => l.items.clone(),
                                    _ => return,
                                };
                                if this.commit_cell_value(
                                    &pk_for_save,
                                    &path_for_save,
                                    JsonValue::Array(items),
                                    cx,
                                ) {
                                    this.overlay = None;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element();
        let _ = (&table_for_save, &table_name);
        modal_backdrop(
            "overlay-list-backdrop",
            BackdropTarget::Overlay,
            p,
            cx,
            card,
        )
    }

    fn add_list_scalar(
        &mut self,
        st: ScalarType,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = input.read(cx).value().to_string();
        let Some(v) = parse_scalar_str(st, &raw) else {
            if let Some(Overlay::List(l)) = self.overlay.as_mut() {
                l.error = Some(format!("无法解析为 {}：{}", st.display_name(), raw.trim()));
            }
            self.set_toast(true, format!("无法解析为 {}", st.display_name()));
            cx.notify();
            return;
        };
        if let Some(Overlay::List(l)) = self.overlay.as_mut() {
            l.items.push(v);
            l.error = None;
        }
        input.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn default_list_item_json(&self, kind: &ListItemKind) -> anyhow::Result<JsonValue> {
        match kind {
            ListItemKind::Scalar(st) => Ok(super::field_form::default_scalar_json(*st)),
            ListItemKind::Enum(en) => Ok(JsonValue::String(
                en.variants
                    .iter()
                    .find(|(_, n)| *n == 0)
                    .or_else(|| en.variants.first())
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default(),
            )),
            ListItemKind::Ref(r) => self
                .db
                .query_ref_candidates(&self.catalog, r)?
                .into_iter()
                .next()
                .map(|c| c.pk_json)
                .ok_or_else(|| anyhow::anyhow!("没有满足过滤条件的候选行")),
            ListItemKind::Object(_) => self.default_json_for_field(
                "item",
                &crate::schema::FieldKind::Object(match kind {
                    ListItemKind::Object(o) => o.clone(),
                    _ => unreachable!(),
                }),
            ),
        }
    }

    /// 供属性抽屉打开标量值编辑浮层
    pub(crate) fn open_value_input(
        &mut self,
        pk: &str,
        path: &[String],
        field_label: &str,
        scalar: ScalarType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(row) = self.find_row(&table, pk) else {
            return;
        };
        let current = super::table_view::get_json_path(row, path)
            .map(json_val_plain)
            .unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        input.update(cx, |state, cx| state.focus(window, cx));
        let sub = cx.subscribe(&input, |this, _state, event, cx| {
            if matches!(
                event,
                gpui_kit::component::input::InputEvent::PressEnter { .. }
            ) {
                this.save_value_overlay(cx);
            }
        });
        self.overlay = Some(Overlay::Value(ValueInputState {
            table_name: table.name,
            pk: pk.to_string(),
            path: path.to_vec(),
            field_label: field_label.to_string(),
            scalar,
            input,
            error: None,
            _sub: sub,
        }));
        cx.notify();
    }

    pub(crate) fn open_list_editor(
        &mut self,
        pk: &str,
        col: &super::table_view::GridColumn,
        field: &crate::schema::FieldSchema,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_pending_edits(cx) {
            return;
        }
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(crate::schema::FieldKind::List(item_kind)) = Some(&field.kind) else {
            return;
        };
        let Some(row) = self.find_row(&table, pk) else {
            return;
        };
        let items = super::table_view::get_json_path(row, &col.path)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let add_input = if matches!(item_kind.as_ref(), ListItemKind::Scalar(_)) {
            Some(cx.new(|cx| InputState::new(window, cx).placeholder("输入值")))
        } else {
            None
        };
        let mut ref_candidates = Vec::new();
        let mut ref_candidate_total = 0;
        if let ListItemKind::Ref(reference) = item_kind.as_ref() {
            match self.db.query_ref_candidates(&self.catalog, reference) {
                Ok(mut candidates) => {
                    ref_candidate_total = candidates.len();
                    candidates.truncate(24);
                    ref_candidates = candidates;
                }
                Err(err) => {
                    self.set_toast(true, format!("读取引用候选失败：{err:#}"));
                    cx.notify();
                    return;
                }
            }
        }
        self.overlay = Some(Overlay::List(ListEditorState {
            table_name: table.name,
            pk: pk.to_string(),
            path: col.path.clone(),
            field_name: col.label.clone(),
            item_kind: item_kind.as_ref().clone(),
            items,
            add_input,
            ref_candidates,
            ref_candidate_total,
            error: None,
        }));
        self.selected_pk = Some(pk.to_string());
        self.refresh_backlinks();
        cx.notify();
    }
}

pub(crate) fn pretty_item_kind(kind: &ListItemKind) -> String {
    match kind {
        ListItemKind::Scalar(st) => format!("list<{}>", st.display_name()),
        ListItemKind::Enum(en) => format!("list<enum {}>", en.proto_type_name),
        ListItemKind::Ref(r) => format!(
            "list<{} → {}.{}>",
            r.scalar_type.display_name(),
            r.target_table,
            r.target_field
        ),
        ListItemKind::Object(o) => format!("list<object {}>", o.name),
    }
}

#[cfg(test)]
mod tests {
    use super::{ref_candidate_search_key, ref_search_key_matches};
    use crate::storage::RefCandidate;
    use serde_json::json;

    fn candidate() -> RefCandidate {
        RefCandidate {
            pk_json: json!(2001),
            pk_display: "2001".to_string(),
            display_name: "精钢矿镐".to_string(),
            extra_summary: "Tool · Blue".to_string(),
        }
    }

    #[test]
    fn ref_candidate_filter_matches_pk_name_summary_and_is_case_insensitive() {
        let candidate = candidate();
        let key = ref_candidate_search_key(&candidate);
        assert!(ref_search_key_matches(&key, ""));
        assert!(ref_search_key_matches(&key, "200"));
        assert!(ref_search_key_matches(&key, "矿镐"));
        assert!(ref_search_key_matches(&key, "tool"));
        assert!(ref_search_key_matches(&key, "blue"));
        assert!(!ref_search_key_matches(&key, "不存在"));
    }
}

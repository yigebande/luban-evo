//! 浮层：全库搜索、枚举 / 引用选择器、导出端菜单、列表编辑与标量输入。

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::{ExportTarget, ListItemKind, ScalarType};
use crate::storage::{GlobalSearchHit, RefCandidate};

use super::app::LubanEvoApp;
use super::table_view::{json_val_plain, parse_scalar_str};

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
}

pub struct ValueInputState {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub field_label: String,
    pub scalar: ScalarType,
    pub input: Entity<InputState>,
    pub error: Option<String>,
}

pub struct ListEditorState {
    pub table_name: String,
    pub pk: String,
    pub path: Vec<String>,
    pub field_name: String,
    pub item_kind: ListItemKind,
    pub items: Vec<JsonValue>,
    pub add_input: Option<Entity<InputState>>,
    pub error: Option<String>,
}

pub enum Overlay {
    Export(ExportMenu),
    Enum(EnumPicker),
    Ref(RefPicker),
    Value(ValueInputState),
    List(ListEditorState),
}

pub(crate) fn backdrop(
    id: impl Into<ElementId>,
    palette: super::app::Palette,
    cx: &mut Context<LubanEvoApp>,
    card: AnyElement,
) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.02, if palette.dark { 0.62 } else { 0.32 }))
        .occlude()
        .on_click(cx.listener(|this, _, _, cx| {
            this.overlay = None;
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

pub(crate) fn modal_card(
    id: impl Into<ElementId>,
    width: f32,
    palette: super::app::Palette,
    cx: &mut Context<LubanEvoApp>,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_col()
        .w(px(width))
        .max_h(px(720.))
        .bg(palette.panel)
        .border_1()
        .border_color(palette.border_strong)
        .rounded(px(10.))
        .overflow_hidden()
        .shadow(vec![gpui_kit::BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.35),
            offset: point(px(0.), px(14.)),
            blur_radius: px(36.),
            spread_radius: px(0.),
            inset: false,
        }])
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
            }),
        )
}

pub(crate) fn overlay_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    p: super::app::Palette,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(p.border)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .child(title.into()),
        )
        .child(
            div()
                .text_color(p.muted)
                .text_size(px(11.5))
                .child(subtitle.into()),
        )
        .into_any_element()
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
                Overlay::Export(m) => {
                    let table_name = m.table_name.clone();
                    let path = m.path.clone();
                    let label = m.label.clone();
                    let current = m.current;
                    let mut items = div().flex().flex_col().gap_1().p_3();
                    for (target, title, sub) in [
                        (
                            ExportTarget::Both,
                            "c,s  ·  前后端",
                            "默认。c 与 s 两侧都导出该字段",
                        ),
                        (
                            ExportTarget::Client,
                            "c  ·  仅前端",
                            "只进入前端 .bytes / TypeScript 类型",
                        ),
                        (
                            ExportTarget::Server,
                            "s  ·  仅后端",
                            "只进入后端 .bytes / Rust 类型",
                        ),
                    ] {
                        let selected = target == current;
                        let mut b = Button::new(SharedString::from(format!(
                            "export-opt-{}",
                            target.as_str()
                        )))
                        .small()
                        .label(format!(
                            "{}   {}\n{}",
                            if selected { "✓" } else { " " },
                            title,
                            sub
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
                        .child(overlay_header(
                            format!("导出端 · {label}"),
                            "点击选项立即写回 protobuf/game_config.proto",
                            p,
                        ))
                        .child(items)
                        .into_any_element();
                    backdrop("overlay-export-backdrop", p, cx, card)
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
                                .label(format!("{}  {}", vname, format!("({num})")));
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
                        .child(overlay_header(title, "单击立即写入该行；Esc 取消", p))
                        .child(list)
                        .into_any_element();
                    backdrop("overlay-enum-backdrop", p, cx, card)
                }
                Overlay::Ref(m) => {
                    let pk = m.pk.clone();
                    let path = m.path.clone();
                    let title = format!("选择引用 · {}", m.field_label);
                    let subtitle = match &m.filter_text {
                        Some(f) if !f.trim().is_empty() => {
                            format!(
                                "→ {}.{}   仅显示满足 `{}` 的候选",
                                m.target_table, m.target_field, f
                            )
                        }
                        _ => format!("→ {}.{}   显示全部候选行", m.target_table, m.target_field),
                    };
                    let candidates = m.candidates.clone();
                    let current = m.current.clone();
                    let mut list = div()
                        .id("ref-picker-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_1();
                    if candidates.is_empty() {
                        list = list.child(
                            div()
                                .text_color(p.warn)
                                .child("目标表没有满足当前过滤条件的候选行。请先去目标表创建数据，或调整引用条件。"),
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
                    backdrop("overlay-ref-backdrop", p, cx, card)
                }
                Overlay::Value(m) => {
                    let state = m.input.clone();
                    let title = format!("编辑 · {}", m.field_label);
                    let subtitle = format!(
                        "{} 字段；输入新值后按 Enter 或点击保存",
                        m.scalar.display_name()
                    );
                    let error = m.error.clone();
                    let mut body = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .child(Input::new(&state).w_full())
                        .child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(11.))
                                .child("Enter 保存 · Esc 关闭"),
                        );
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
                    backdrop("overlay-value-backdrop", p, cx, card)
                }
                Overlay::List(m) => self.render_list_overlay(
                    m.table_name.clone(),
                    m.pk.clone(),
                    m.path.clone(),
                    m.field_name.clone(),
                    m.item_kind.clone(),
                    m.items.clone(),
                    m.add_input.clone(),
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
        let query_empty = self.search_input.read(cx).value().trim().is_empty();

        let mut body = div()
            .id("search-results")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(430.))
            .overflow_y_scroll()
            .p_2();
        if query_empty {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .py_8()
                    .child(
                        div()
                            .text_color(p.text2)
                            .text_size(px(16.))
                            .child("输入主键 ID 或名称 (name) 全库搜索"),
                    )
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_size(px(11.5))
                            .child("例如 2001、3001、矿镐、金币 · 基于 SQLite 主键与 name 索引"),
                    ),
            );
        } else if hits.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .justify_center()
                    .py_8()
                    .text_color(p.muted)
                    .child("没有匹配的主键 ID 或 name"),
            );
        } else {
            for (idx, hit) in hits.iter().enumerate() {
                let is_sel = idx == selected;
                let t = hit.table_name.clone();
                let pk = hit.pk_display.clone();
                body = body.child(
                    div()
                        .id(SharedString::from(format!("search-hit-{idx}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(is_sel, |el| el.bg(p.selected))
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.search.selected = idx;
                            this.search.open = false;
                            this.jump_to_row(&t, &pk, window, cx);
                        }))
                        // 结果只展示主键 ID 与 name（所属表不作为结果列显示）
                        .child(
                            div()
                                .w(px(96.))
                                .font_family("Consolas")
                                .font_weight(FontWeight::SEMIBOLD)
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
                                .child(hit.name.clone()),
                        ),
                );
            }
        }

        let card = modal_card("search-card", 620., p, cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_color(p.accent_text)
                            .text_size(px(18.))
                            .child("⌕"),
                    )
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
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .child(div().w(px(96.)).child("主键 ID"))
                    .child(div().flex_1().child("名称 (name)"))
                    .child(div().child("↑↓ 选择 · Enter 跳转 · Esc 关闭")),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(p.border)
                    .text_size(px(10.5))
                    .text_color(p.muted)
                    .child("跨全库索引搜索 · 结果只显示主键 ID 与 name")
                    .child("点击一行跳转并选中该记录"),
            )
            .into_any_element();
        backdrop("search-backdrop", p, cx, card)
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
            list = list.child(
                div()
                    .text_color(p.muted)
                    .py_2()
                    .child("空列表 · 使用下方按钮添加第一项"),
            );
        }
        for (idx, item) in items.iter().enumerate() {
            let preview = match &item_kind {
                ListItemKind::Object(_) => serde_json::to_string(item).unwrap_or_default(),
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
                            .font_family("Consolas")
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
                        Button::new(SharedString::from(format!("list-remove-{idx}")))
                            .ghost()
                            .small()
                            .compact()
                            .label("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Overlay::List(l)) = this.overlay.as_mut() {
                                    if idx < l.items.len() {
                                        l.items.remove(idx);
                                    }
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
                add_area = add_area
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_size(px(11.))
                            .child("点击枚举项追加："),
                    )
                    .child(chips);
            }
            ListItemKind::Ref(r) => {
                let cands = self
                    .db
                    .query_ref_candidates(&self.catalog, r)
                    .unwrap_or_default();
                let mut chips = div().flex().flex_wrap().gap_1();
                for c in cands.into_iter().take(24) {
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
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_size(px(11.))
                            .child("点击候选追加（已按引用条件过滤）："),
                    )
                    .child(chips);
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
                format!("{} · {} 项 · 支持增删；保存时整行校验", pretty_item_kind(&item_kind), items.len()),
                p,
            ))
            .child(list)
            .when(item_kind_is_object(&item_kind), |el| el.child(div().px_4().py_2().text_color(p.muted).text_size(px(11.)).child("对象列表项以表头默认值添加，可在表格中查看其它行的结构；当前编辑器支持增删项。")))
            .child(add_area)
            .child(
                div().flex().justify_end().gap_2().px_4().py_3().border_t_1().border_color(p.border)
                    .child(Button::new("list-cancel").ghost().small().label("取消")
                        .on_click(cx.listener(|this, _, _, cx| { this.overlay = None; cx.notify(); })))
                    .child(Button::new("list-save").primary().small().label("保存列表")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let items = match this.overlay.as_ref() {
                                Some(Overlay::List(l)) => l.items.clone(),
                                _ => return,
                            };
                            if this.commit_cell_value(&pk_for_save, &path_for_save, JsonValue::Array(items), cx) {
                                this.overlay = None;
                            }
                            cx.notify();
                        }))),
            )
            .into_any_element();
        let _ = (&table_for_save, &table_name);
        backdrop("overlay-list-backdrop", p, cx, card)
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
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(row) = self
            .rows
            .iter()
            .find(|r| super::table_view::row_pk_display(&table, r) == pk)
        else {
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
        self._subs.push(sub);
        self.overlay = Some(Overlay::Value(ValueInputState {
            table_name: table.name,
            pk: pk.to_string(),
            path: path.to_vec(),
            field_label: field_label.to_string(),
            scalar,
            input,
            error: None,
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
        let Some(table) = self.active_table_schema() else {
            return;
        };
        let Some(crate::schema::FieldKind::List(item_kind)) = Some(&field.kind) else {
            return;
        };
        let Some(row) = self
            .rows
            .iter()
            .find(|r| super::table_view::row_pk_display(&table, r) == pk)
        else {
            return;
        };
        let items = super::table_view::get_json_path(row, &col.path)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let add_input = if matches!(item_kind.as_ref(), ListItemKind::Scalar(_)) {
            Some(cx.new(|cx| InputState::new(window, cx).placeholder("输入新值后点击添加")))
        } else {
            None
        };
        self.overlay = Some(Overlay::List(ListEditorState {
            table_name: table.name,
            pk: pk.to_string(),
            path: col.path.clone(),
            field_name: col.label.clone(),
            item_kind: item_kind.as_ref().clone(),
            items,
            add_input,
            error: None,
        }));
        self.selected_pk = Some(pk.to_string());
        self.refresh_backlinks();
        cx.notify();
    }
}

fn pretty_item_kind(kind: &ListItemKind) -> String {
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

fn item_kind_is_object(kind: &ListItemKind) -> bool {
    matches!(kind, ListItemKind::Object(_))
}

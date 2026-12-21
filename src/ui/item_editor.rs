//! 列表项编辑器：对 `list<object>` 的每个对象逐字段修改，也支持标量 / 枚举 / 引用列表项的就地改写。
//!
//! 列表编辑器先在一份 `items` 草稿上工作；点击某一项的「编辑」进入本编辑器，保存后回到列表编辑器，
//! 只有再点击「保存列表」才真正写回 SQLite 并触发全库校验。这样取消编辑不会丢失已经排好的其它项。

use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;
use serde_json::Value as JsonValue;

use crate::schema::{FieldKind, FieldSchema, ListItemKind, RefSchema, ScalarType};
use crate::storage::RefCandidate;

use super::app::LubanEvoApp;
use super::components::{
    BackdropTarget, Button, modal_backdrop, modal_card, overlay_header, ui_chip,
};
use super::field_form::default_scalar_json;
use super::overlays::{ListEditorState, Overlay, pretty_item_kind};
use super::table_view::{get_json_path, json_val_plain, parse_scalar_str, set_json_path};

#[derive(Clone)]
pub struct ItemLeafEditor {
    /// 相对列表项根节点的 JSON 路径；空路径表示标量 / 枚举 / 引用列表项本身。
    pub path: Vec<String>,
    pub label: String,
    pub desc: String,
    pub kind: ItemLeafKind,
    /// 文本型标量编辑框（Bool / 枚举 / 引用 / bytes 由按钮胶囊控制或只读）。
    pub input: Option<Entity<InputState>>,
}

#[derive(Clone)]
pub enum ItemLeafKind {
    Scalar {
        scalar: ScalarType,
        editable: bool,
    },
    Bool,
    Enum {
        variants: Vec<(String, i32)>,
    },
    Ref {
        target_table: String,
        target_field: String,
        filter_text: Option<String>,
        candidates: Vec<RefCandidate>,
    },
}

pub struct ListItemEditorState {
    /// 进入本编辑器时的列表编辑器快照；保存 / 取消后会把它的 items 更新或原样放回。
    pub list: ListEditorState,
    pub index: usize,
    pub item: JsonValue,
    pub leaves: Vec<ItemLeafEditor>,
    pub error: Option<String>,
}

struct LeafSeed {
    path: Vec<String>,
    label: String,
    desc: String,
    kind: ItemLeafKind,
}

fn candidates_for(app: &LubanEvoApp, schema: &RefSchema) -> Vec<RefCandidate> {
    app.db
        .query_ref_candidates(&app.catalog, schema)
        .unwrap_or_default()
}

/// 将字段树（只含 Scalar / Enum / Ref / Object，值对象不允许列表）拆成可编辑的叶子列表。
fn collect_field_seeds(
    fields: &[FieldSchema],
    path_prefix: &[String],
    label_prefix: &[String],
    app: &LubanEvoApp,
    out: &mut Vec<LeafSeed>,
) {
    for field in fields {
        let mut path = path_prefix.to_vec();
        path.push(field.name.clone());
        let mut label_parts = label_prefix.to_vec();
        label_parts.push(field.name.clone());
        let label = label_parts.join(".");
        match &field.kind {
            FieldKind::Scalar(st) => out.push(LeafSeed {
                path,
                label,
                desc: field.desc.clone(),
                kind: if *st == ScalarType::Bool {
                    ItemLeafKind::Bool
                } else {
                    ItemLeafKind::Scalar {
                        scalar: *st,
                        editable: *st != ScalarType::Bytes,
                    }
                },
            }),
            FieldKind::Enum(en) => out.push(LeafSeed {
                path,
                label,
                desc: field.desc.clone(),
                kind: ItemLeafKind::Enum {
                    variants: en.variants.clone(),
                },
            }),
            FieldKind::Ref(r) => out.push(LeafSeed {
                path,
                label,
                desc: field.desc.clone(),
                kind: ItemLeafKind::Ref {
                    target_table: r.target_table.clone(),
                    target_field: r.target_field.clone(),
                    filter_text: r.raw_filter.clone(),
                    candidates: candidates_for(app, r),
                },
            }),
            FieldKind::Object(obj) => {
                collect_field_seeds(&obj.fields, &path, &label_parts, app, out);
            }
            // 值对象内部不支持列表（schema 层已拦截）；防御性忽略。
            FieldKind::List(_) => {}
        }
    }
}

fn build_seeds(app: &LubanEvoApp, item_kind: &ListItemKind) -> Vec<LeafSeed> {
    let mut seeds = Vec::new();
    match item_kind {
        ListItemKind::Object(obj) => {
            collect_field_seeds(&obj.fields, &[], &[], app, &mut seeds);
        }
        ListItemKind::Scalar(st) => seeds.push(LeafSeed {
            path: Vec::new(),
            label: "值".to_string(),
            desc: String::new(),
            kind: if *st == ScalarType::Bool {
                ItemLeafKind::Bool
            } else {
                ItemLeafKind::Scalar {
                    scalar: *st,
                    editable: *st != ScalarType::Bytes,
                }
            },
        }),
        ListItemKind::Enum(en) => seeds.push(LeafSeed {
            path: Vec::new(),
            label: "值".to_string(),
            desc: String::new(),
            kind: ItemLeafKind::Enum {
                variants: en.variants.clone(),
            },
        }),
        ListItemKind::Ref(r) => seeds.push(LeafSeed {
            path: Vec::new(),
            label: "值".to_string(),
            desc: String::new(),
            kind: ItemLeafKind::Ref {
                target_table: r.target_table.clone(),
                target_field: r.target_field.clone(),
                filter_text: r.raw_filter.clone(),
                candidates: candidates_for(app, r),
            },
        }),
    }
    seeds
}

fn leaf_value(item: &JsonValue, path: &[String]) -> JsonValue {
    if path.is_empty() {
        item.clone()
    } else {
        get_json_path(item, path)
            .cloned()
            .unwrap_or(JsonValue::Null)
    }
}

fn set_leaf_value(overlay: &mut Option<Overlay>, path: &[String], value: JsonValue) {
    let Some(Overlay::ListItem(state)) = overlay.as_mut() else {
        return;
    };
    if path.is_empty() {
        state.item = value;
    } else if !set_json_path(&mut state.item, path, value) {
        state.error = Some("无法写入该字段路径（对象结构可能已变化）。".to_string());
        return;
    }
    state.error = None;
}

/// 进入某一项的编辑器；父列表状态（含未保存的其它项修改）会暂存在此编辑器中。
pub(crate) fn open_list_item_editor(
    app: &mut LubanEvoApp,
    index: usize,
    window: &mut Window,
    cx: &mut Context<LubanEvoApp>,
) {
    let Some(Overlay::List(list)) = app.overlay.take() else {
        return;
    };
    let Some(item) = list.items.get(index).cloned() else {
        app.overlay = Some(Overlay::List(list));
        return;
    };
    let seeds = build_seeds(app, &list.item_kind);
    let mut leaves = Vec::with_capacity(seeds.len());
    for seed in seeds {
        let input = match &seed.kind {
            ItemLeafKind::Scalar { scalar, editable } if *editable => {
                let current = leaf_value(&item, &seed.path);
                let mut raw = json_val_plain(&current);
                if raw.is_empty() && !current.is_string() {
                    raw = json_val_plain(&default_scalar_json(*scalar));
                }
                let raw_for_input = if matches!(current, JsonValue::Null) {
                    json_val_plain(&default_scalar_json(*scalar))
                } else {
                    raw
                };
                let input = cx.new(|cx| InputState::new(window, cx).default_value(raw_for_input));
                Some(input)
            }
            _ => None,
        };
        leaves.push(ItemLeafEditor {
            path: seed.path,
            label: seed.label,
            desc: seed.desc,
            kind: seed.kind,
            input,
        });
    }
    app.overlay = Some(Overlay::ListItem(Box::new(ListItemEditorState {
        list,
        index,
        item,
        leaves,
        error: None,
    })));
    cx.notify();
}

impl LubanEvoApp {
    /// 取消编辑某一项：回到列表编辑器，保留进入前未保存的 items 草稿（此前的增删不会丢）。
    pub(crate) fn cancel_list_item_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::ListItem(state)) = self.overlay.take() else {
            return;
        };
        let mut list = state.list;
        list.error = None;
        self.overlay = Some(Overlay::List(list));
        cx.notify();
    }

    /// 把叶子输入框 / 胶囊选择合入当前列表项，然后回到列表编辑器；最后仍需「保存列表」才写库。
    pub(crate) fn save_list_item_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::ListItem(state)) = self.overlay.take() else {
            return;
        };
        let state = *state;
        let mut updates: Vec<(Vec<String>, JsonValue)> = Vec::new();
        let mut error: Option<String> = None;
        for leaf in &state.leaves {
            if let ItemLeafKind::Scalar { scalar, editable } = &leaf.kind {
                if *editable {
                    let raw = leaf
                        .input
                        .as_ref()
                        .map(|input| input.read(cx).value().to_string())
                        .unwrap_or_default();
                    match parse_scalar_str(*scalar, &raw) {
                        Some(value) => updates.push((leaf.path.clone(), value)),
                        None => {
                            error = Some(format!(
                                "字段 `{}` 的值无法解析为 {}：{}",
                                leaf.label,
                                scalar.display_name(),
                                raw.trim()
                            ));
                            break;
                        }
                    }
                }
            }
        }
        if let Some(error) = error {
            let mut state = state;
            state.error = Some(error);
            self.overlay = Some(Overlay::ListItem(Box::new(state)));
            cx.notify();
            return;
        }

        let ListItemEditorState {
            list,
            index,
            mut item,
            ..
        } = state;
        let mut failed = None;
        for (path, value) in updates {
            if path.is_empty() {
                item = value;
            } else if !set_json_path(&mut item, &path, value) {
                failed = Some("无法写入该字段路径（对象结构可能已变化）。".to_string());
                break;
            }
        }
        if let Some(error) = failed {
            // 理论上只有对象结构在编辑期间被改变才会走到这里；回到列表编辑器并报告错误。
            let mut list = list;
            list.error = Some(error);
            self.overlay = Some(Overlay::List(list));
            cx.notify();
            return;
        }
        let mut list = list;
        if let Some(slot) = list.items.get_mut(index) {
            *slot = item;
        }
        list.error = None;
        self.overlay = Some(Overlay::List(list));
        self.set_toast(
            false,
            format!("已更新列表第 {} 项；点击「保存列表」写回此行。", index + 1),
        );
        cx.notify();
    }

    pub(crate) fn render_list_item_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(Overlay::ListItem(state)) = self.overlay.as_ref() else {
            return div().into_any_element();
        };
        let index = state.index;
        let item = state.item.clone();
        let leaves = state.leaves.clone();
        let error = state.error.clone();
        let kind_label = pretty_item_kind(&state.list.item_kind);
        let field_name = state.list.field_name.clone();

        let mut body = div()
            .id("list-item-editor-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .p_4();
        for (li, leaf) in leaves.iter().enumerate() {
            let value = leaf_value(&item, &leaf.path);
            let type_label = match &leaf.kind {
                ItemLeafKind::Scalar { scalar, editable } => {
                    if *editable {
                        scalar.display_name().to_string()
                    } else {
                        format!("{} · 只读", scalar.display_name())
                    }
                }
                ItemLeafKind::Bool => "bool".to_string(),
                ItemLeafKind::Enum { variants } => format!("enum · {} 项", variants.len()),
                ItemLeafKind::Ref {
                    target_table,
                    target_field,
                    ..
                } => format!("→ {target_table}.{target_field}"),
            };
            let mut card = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.))
                .bg(p.panel)
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(12.))
                                .child(leaf.label.clone()),
                        )
                        .child(
                            div()
                                .font_family("Consolas")
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .child(type_label),
                        ),
                );
            if !leaf.desc.is_empty() {
                card = card.child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(10.5))
                        .child(leaf.desc.clone()),
                );
            }
            match &leaf.kind {
                ItemLeafKind::Scalar { scalar, editable } => {
                    if *editable {
                        if let Some(input) = &leaf.input {
                            card = card.child(Input::new(input).small().w(px(340.)));
                        }
                    } else if *scalar == ScalarType::Bytes {
                        let n = value.as_array().map(|a| a.len()).unwrap_or(0);
                        card = card.child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(11.5))
                                .child(format!("<{n} bytes> · bytes 暂不支持编辑")),
                        );
                    } else {
                        card = card.child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(11.5))
                                .child("该字段暂不支持编辑"),
                        );
                    }
                }
                ItemLeafKind::Bool => {
                    let current = value.as_bool().unwrap_or(false);
                    let mut row = div().flex().items_center().gap_2();
                    for option in [true, false] {
                        let path = leaf.path.clone();
                        let selected = current == option;
                        row = row.child(
                            ui_chip(
                                SharedString::from(format!("item-bool-{li}-{option}")),
                                if option { "true" } else { "false" },
                                selected,
                                &p,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    set_leaf_value(
                                        &mut this.overlay,
                                        &path,
                                        JsonValue::Bool(option),
                                    );
                                    cx.notify();
                                },
                            )),
                        );
                    }
                    card = card.child(row);
                }
                ItemLeafKind::Enum { variants } => {
                    let current = json_val_plain(&value);
                    let mut row = div().flex().flex_wrap().gap_1();
                    for (vname, num) in variants {
                        let vname = vname.clone();
                        let path = leaf.path.clone();
                        let selected = current == vname;
                        row = row.child(
                            ui_chip(
                                SharedString::from(format!("item-enum-{li}-{vname}")),
                                format!("{vname} ({num})"),
                                selected,
                                &p,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    set_leaf_value(
                                        &mut this.overlay,
                                        &path,
                                        JsonValue::String(vname.clone()),
                                    );
                                    cx.notify();
                                },
                            )),
                        );
                    }
                    card = card.child(row);
                }
                ItemLeafKind::Ref {
                    target_table,
                    target_field,
                    filter_text,
                    candidates,
                } => {
                    let current = json_val_plain(&value);
                    if let Some(filter) = filter_text.as_ref().filter(|s| !s.trim().is_empty()) {
                        card =
                            card.child(div().text_color(p.accent_text).text_size(px(10.5)).child(
                                format!("仅允许满足 `{filter}` 的 {target_table}.{target_field}"),
                            ));
                    }
                    if candidates.is_empty() {
                        card = card.child(
                            div()
                                .text_color(p.warn)
                                .text_size(px(11.5))
                                .child("目标表当前没有满足引用条件的候选行。"),
                        );
                    } else {
                        let mut row = div().flex().flex_wrap().gap_1();
                        for candidate in candidates {
                            let path = leaf.path.clone();
                            let selected = candidate.pk_display == current;
                            let label = if candidate.display_name.is_empty() {
                                format!("#{}", candidate.pk_display)
                            } else {
                                format!("#{} {}", candidate.pk_display, candidate.display_name)
                            };
                            let v = candidate.pk_json.clone();
                            row = row.child(
                                ui_chip(
                                    SharedString::from(format!(
                                        "item-ref-{li}-{}",
                                        candidate.pk_display
                                    )),
                                    label,
                                    selected,
                                    &p,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        set_leaf_value(&mut this.overlay, &path, v.clone());
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        card = card.child(row);
                    }
                }
            }
            body = body.child(card);
        }
        if let Some(err) = &error {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .text_size(px(11.5))
                    .child(err.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("item-editor-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_list_item_edit(cx))),
                )
                .child(
                    Button::new("item-editor-save")
                        .primary()
                        .small()
                        .label("保存此项")
                        .on_click(cx.listener(|this, _, _, cx| this.save_list_item_edit(cx))),
                ),
        );

        let card = modal_card("overlay-list-item-card", 720., p, cx)
            .child(overlay_header(
                format!("编辑列表项 · {} #{}", field_name, index + 1),
                format!("{kind_label} · 修改字段后点击「保存此项」，再点「保存列表」写回整行"),
                p,
            ))
            .child(body)
            .into_any_element();
        modal_backdrop(
            "overlay-list-item-backdrop",
            BackdropTarget::ListItem,
            p,
            cx,
            card,
        )
    }
}

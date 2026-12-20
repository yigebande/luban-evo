use std::collections::BTreeMap;

use eframe::egui::{self, Align, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::schema::{
    FieldKind, FieldSchema, ListItemKind, ObjectSchema, RefSchema, ScalarType, SchemaCatalog,
    TableSchema,
};
use crate::storage::{BacklinkHit, ConfigDb, RefCandidate};

use super::theme::{Palette, card_frame, pill_badge};

pub enum InspectorAction {
    CommitRow(JsonValue),
    JumpToRow {
        table_name: String,
        pk_display: String,
    },
    DeleteRow(String),
    Close,
}

/// 右侧抽屉：行详情编辑、复杂容器（repeated Object / Ref / Scalar）编辑与“谁引用了我”反向引用跳转
#[allow(clippy::too_many_arguments)]
pub fn render_row_inspector(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    table: &TableSchema,
    row_json: &JsonValue,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
    backlinks: &[BacklinkHit],
    focus_field: Option<&str>,
) -> Option<InspectorAction> {
    let mut action: Option<InspectorAction> = None;
    let pk_display = row_json
        .get(&table.primary_key_field)
        .map(json_val_plain)
        .unwrap_or_default();
    let title_name = row_json.get("name").and_then(|v| v.as_str()).unwrap_or("");

    // 抽屉顶栏
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} #{pk_display}", table.row_message_name))
                        .strong()
                        .size(15.0),
                );
                if !title_name.is_empty() {
                    ui.label(
                        RichText::new(format!("· {title_name}"))
                            .color(palette.text_secondary)
                            .size(13.5),
                    );
                }
            });
            if let Some(ff) = focus_field {
                ui.label(
                    RichText::new(format!("当前聚焦字段: {ff}"))
                        .color(palette.accent_text)
                        .size(11.5),
                );
            }
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("×").on_hover_text("关闭详情面板").clicked() {
                action = Some(InspectorAction::Close);
            }
        });
    });

    ui.separator();

    let mut working_row = row_json.clone();
    let mut modified = false;

    egui::ScrollArea::vertical()
        .id_salt("row_inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for field in &table.fields {
                let is_focused = focus_field == Some(field.name.as_str());
                let frame = if is_focused {
                    Frame::new()
                        .fill(palette.bg_card)
                        .stroke(Stroke::new(1.2, palette.accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                } else {
                    card_frame(palette)
                };

                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&field.name).strong().size(13.0));
                        let (ebg, efg) = palette.export_badge_colors(field.export);
                        pill_badge(ui, field.export.as_str(), ebg, efg);
                        if field.primary_key {
                            pill_badge(
                                ui,
                                if field.auto_increment {
                                    "PK·自增"
                                } else {
                                    "PK"
                                },
                                palette.accent_soft,
                                palette.accent_text,
                            );
                        }
                        if !field.desc.is_empty() {
                            ui.label(
                                RichText::new(&field.desc)
                                    .color(palette.text_muted)
                                    .size(11.5),
                            );
                        }
                    });
                    ui.add_space(4.0);

                    if let Some(obj) = working_row.as_object_mut() {
                        let cur_val = obj.get(&field.name).cloned().unwrap_or(JsonValue::Null);
                        if let Some(updated) = render_field_editor(
                            ui,
                            palette,
                            catalog,
                            db,
                            display_names,
                            field,
                            &cur_val,
                            &format!("insp_{}_{}", pk_display, field.name),
                            &mut action,
                        ) {
                            obj.insert(field.name.clone(), updated);
                            modified = true;
                        }
                    }
                });
                ui.add_space(6.0);
            }

            // 反向引用区（解决霰弹枪修改心智负担）
            ui.add_space(6.0);
            card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("谁引用了我（反向引用）").strong().size(13.0));
                    pill_badge(
                        ui,
                        &format!("{} 处", backlinks.len()),
                        if backlinks.is_empty() {
                            palette.bg_header
                        } else {
                            palette.accent_soft
                        },
                        if backlinks.is_empty() {
                            palette.text_muted
                        } else {
                            palette.accent_text
                        },
                    );
                });
                ui.add_space(4.0);
                if backlinks.is_empty() {
                    ui.label(
                        RichText::new("暂无其他配置表引用此行，可安全删除。")
                            .color(palette.text_muted)
                            .size(12.0),
                    );
                } else {
                    for hit in backlinks {
                        ui.horizontal(|ui| {
                            if ui
                                .link(
                                    RichText::new(format!(
                                        "{} #{} ({})",
                                        hit.source_table, hit.source_pk_display, hit.source_name
                                    ))
                                    .size(12.5),
                                )
                                .clicked()
                            {
                                action = Some(InspectorAction::JumpToRow {
                                    table_name: hit.source_table.clone(),
                                    pk_display: hit.source_pk_display.clone(),
                                });
                            }
                            ui.label(
                                RichText::new(format!("via {}", hit.source_field))
                                    .color(palette.text_muted)
                                    .size(11.5),
                            );
                        });
                    }
                }
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let del_enabled = backlinks.is_empty();
                let btn = egui::Button::new(RichText::new("删除当前行").color(if del_enabled {
                    palette.danger
                } else {
                    palette.text_muted
                }))
                .fill(if del_enabled {
                    palette.danger_soft
                } else {
                    palette.bg_header
                });
                let resp = ui.add_enabled(del_enabled, btn);
                if !del_enabled {
                    resp.on_disabled_hover_text("此行仍被上述配置表外键引用，无法删除");
                } else if resp.clicked() {
                    action = Some(InspectorAction::DeleteRow(pk_display.clone()));
                }
            });
        });

    if modified && action.is_none() {
        action = Some(InspectorAction::CommitRow(working_row));
    }

    action
}

#[allow(clippy::too_many_arguments)]
fn render_field_editor(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
    field: &FieldSchema,
    val: &JsonValue,
    id_salt: &str,
    action: &mut Option<InspectorAction>,
) -> Option<JsonValue> {
    if field.primary_key {
        ui.label(
            RichText::new(format!(
                "#{} （主键{}，只读；如需新行请使用「新增行」）",
                json_val_plain(val),
                if field.auto_increment { "·自增" } else { "" }
            ))
            .monospace()
            .color(palette.text_secondary),
        );
        return None;
    }

    match &field.kind {
        FieldKind::Scalar(st) => render_scalar_editor(ui, *st, val, id_salt),
        FieldKind::Enum(en) => {
            let cur_str = val.as_str().unwrap_or("Unknown").to_string();
            let mut next = cur_str.clone();
            egui::ComboBox::from_id_salt(id_salt)
                .width(ui.available_width().min(220.0))
                .selected_text(&next)
                .show_ui(ui, |ui| {
                    for (vname, num) in &en.variants {
                        ui.selectable_value(&mut next, vname.clone(), format!("{vname} ({num})"));
                    }
                });
            if next != cur_str {
                Some(JsonValue::String(next))
            } else {
                None
            }
        }
        FieldKind::Ref(r) => render_ref_picker(
            ui,
            palette,
            catalog,
            db,
            display_names,
            r,
            val,
            id_salt,
            action,
        ),
        FieldKind::Object(obj_schema) => render_object_editor(
            ui,
            palette,
            catalog,
            db,
            display_names,
            obj_schema,
            val,
            id_salt,
            action,
        ),
        FieldKind::List(item_kind) => render_list_editor(
            ui,
            palette,
            catalog,
            db,
            display_names,
            item_kind,
            val,
            id_salt,
            action,
        ),
    }
}

fn render_scalar_editor(
    ui: &mut Ui,
    st: ScalarType,
    val: &JsonValue,
    id_salt: &str,
) -> Option<JsonValue> {
    match st {
        ScalarType::Bool => {
            let mut b = val.as_bool().unwrap_or(false);
            let label = if b { "true" } else { "false" };
            if ui.checkbox(&mut b, label).changed() {
                return Some(JsonValue::Bool(b));
            }
            None
        }
        ScalarType::String => {
            let cur = val.as_str().unwrap_or("").to_string();
            let id = ui.make_persistent_id(format!("{id_salt}_buf"));
            let mut buf: String = ui
                .data_mut(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| cur.clone());
            let resp = ui.add(
                egui::TextEdit::multiline(&mut buf)
                    .desired_rows(2)
                    .desired_width(ui.available_width()),
            );
            if resp.changed() {
                ui.data_mut(|d| d.insert_temp(id, buf.clone()));
            }
            if resp.lost_focus() && buf != cur {
                ui.data_mut(|d| d.remove::<String>(id));
                return Some(JsonValue::String(buf));
            }
            if !resp.has_focus() && buf != cur {
                ui.data_mut(|d| d.remove::<String>(id));
            }
            None
        }
        ScalarType::Int32
        | ScalarType::Int64
        | ScalarType::Uint32
        | ScalarType::Uint64
        | ScalarType::Float
        | ScalarType::Double => {
            let cur = json_val_plain(val);
            let id = ui.make_persistent_id(format!("{id_salt}_num"));
            let mut buf: String = ui
                .data_mut(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| cur.clone());
            let resp = ui.add(
                egui::TextEdit::singleline(&mut buf).desired_width(ui.available_width().min(200.0)),
            );
            if resp.changed() {
                ui.data_mut(|d| d.insert_temp(id, buf.clone()));
            }
            let commit = resp.lost_focus()
                || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if commit && buf != cur {
                ui.data_mut(|d| d.remove::<String>(id));
                return parse_scalar_str(st, &buf);
            }
            if !resp.has_focus() && buf != cur {
                ui.data_mut(|d| d.remove::<String>(id));
            }
            None
        }
        ScalarType::Bytes => {
            ui.label(RichText::new("<bytes 字段>").small());
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_ref_picker(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
    r: &RefSchema,
    val: &JsonValue,
    id_salt: &str,
    action: &mut Option<InspectorAction>,
) -> Option<JsonValue> {
    let cur_pk = json_val_plain(val);
    let cur_name = display_names
        .get(&r.target_table)
        .and_then(|m| m.get(&cur_pk))
        .cloned()
        .unwrap_or_default();
    let selected_label = if cur_name.is_empty() {
        format!("#{cur_pk}")
    } else {
        format!("#{cur_pk} {cur_name}")
    };

    let mut chosen: Option<JsonValue> = None;

    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(id_salt)
            .width((ui.available_width() - 36.0).max(160.0))
            .selected_text(&selected_label)
            .show_ui(ui, |ui| {
                if let Some(f) = &r.filter {
                    ui.label(
                        RichText::new(format!("已按条件筛选: {}", f.raw_expr))
                            .color(palette.accent_text)
                            .size(11.0),
                    );
                    ui.separator();
                }
                let candidates = db.query_ref_candidates(catalog, r).unwrap_or_default();
                if candidates.is_empty() {
                    ui.label(
                        RichText::new("目标表中无满足过滤条件的候选项")
                            .color(palette.danger)
                            .size(12.0),
                    );
                } else {
                    for cand in candidates {
                        let label = format_candidate_label(&cand);
                        let is_cur = cand.pk_display == cur_pk;
                        if ui.selectable_label(is_cur, label).clicked() && !is_cur {
                            chosen = Some(cand.pk_json);
                        }
                    }
                }
            });

        if ui
            .small_button("↗")
            .on_hover_text(format!("跳转到 {} #{cur_pk}", r.target_table))
            .clicked()
        {
            *action = Some(InspectorAction::JumpToRow {
                table_name: r.target_table.clone(),
                pk_display: cur_pk,
            });
        }
    });

    if let Some(f) = &r.filter {
        ui.label(
            RichText::new(format!("约束: {} WHERE {}", r.target_table, f.raw_expr))
                .color(palette.text_muted)
                .size(11.0),
        );
    }

    chosen
}

#[allow(clippy::too_many_arguments)]
fn render_object_editor(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
    obj_schema: &ObjectSchema,
    val: &JsonValue,
    id_salt: &str,
    action: &mut Option<InspectorAction>,
) -> Option<JsonValue> {
    let mut map = val.as_object().cloned().unwrap_or_default();
    let mut changed = false;

    ui.indent(id_salt, |ui| {
        for sub in &obj_schema.fields {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&sub.name)
                        .color(palette.text_secondary)
                        .size(12.0),
                );
                if !sub.desc.is_empty() {
                    ui.label(
                        RichText::new(&sub.desc)
                            .color(palette.text_muted)
                            .size(11.0),
                    );
                }
            });
            let cur = map.get(&sub.name).cloned().unwrap_or(JsonValue::Null);
            if let Some(upd) = render_field_editor(
                ui,
                palette,
                catalog,
                db,
                display_names,
                sub,
                &cur,
                &format!("{id_salt}_{}", sub.name),
                action,
            ) {
                map.insert(sub.name.clone(), upd);
                changed = true;
            }
        }
    });

    if changed {
        Some(JsonValue::Object(map))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn render_list_editor(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    display_names: &BTreeMap<String, BTreeMap<String, String>>,
    item_kind: &ListItemKind,
    val: &JsonValue,
    id_salt: &str,
    action: &mut Option<InspectorAction>,
) -> Option<JsonValue> {
    let mut items = val.as_array().cloned().unwrap_or_default();
    let mut changed = false;
    let mut remove_idx: Option<usize> = None;
    let mut move_up_idx: Option<usize> = None;
    let mut move_down_idx: Option<usize> = None;
    let item_count = items.len();

    for (idx, item) in items.iter_mut().enumerate() {
        Frame::new()
            .fill(palette.bg_canvas)
            .stroke(Stroke::new(1.0, palette.border_hairline))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("#{}", idx + 1))
                            .monospace()
                            .color(palette.text_muted)
                            .size(11.5),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button(RichText::new("×").color(palette.danger))
                            .on_hover_text("删除此项")
                            .clicked()
                        {
                            remove_idx = Some(idx);
                        }
                        if idx + 1 < item_count
                            && ui.small_button("↓").on_hover_text("下移").clicked()
                        {
                            move_down_idx = Some(idx);
                        }
                        if idx > 0 && ui.small_button("↑").on_hover_text("上移").clicked() {
                            move_up_idx = Some(idx);
                        }
                    });
                });

                let item_salt = format!("{id_salt}_item_{idx}");
                match item_kind {
                    ListItemKind::Scalar(st) => {
                        if let Some(upd) = render_scalar_editor(ui, *st, item, &item_salt) {
                            *item = upd;
                            changed = true;
                        }
                    }
                    ListItemKind::Enum(en) => {
                        let cur_str = item.as_str().unwrap_or("Unknown").to_string();
                        let mut next = cur_str.clone();
                        egui::ComboBox::from_id_salt(&item_salt)
                            .selected_text(&next)
                            .show_ui(ui, |ui| {
                                for (vname, num) in &en.variants {
                                    ui.selectable_value(
                                        &mut next,
                                        vname.clone(),
                                        format!("{vname} ({num})"),
                                    );
                                }
                            });
                        if next != cur_str {
                            *item = JsonValue::String(next);
                            changed = true;
                        }
                    }
                    ListItemKind::Ref(r) => {
                        if let Some(upd) = render_ref_picker(
                            ui,
                            palette,
                            catalog,
                            db,
                            display_names,
                            r,
                            item,
                            &item_salt,
                            action,
                        ) {
                            *item = upd;
                            changed = true;
                        }
                    }
                    ListItemKind::Object(obj_schema) => {
                        if let Some(upd) = render_object_editor(
                            ui,
                            palette,
                            catalog,
                            db,
                            display_names,
                            obj_schema,
                            item,
                            &item_salt,
                            action,
                        ) {
                            *item = upd;
                            changed = true;
                        }
                    }
                }
            });
        ui.add_space(4.0);
    }

    if let Some(idx) = remove_idx {
        items.remove(idx);
        changed = true;
    } else if let Some(idx) = move_up_idx {
        items.swap(idx, idx - 1);
        changed = true;
    } else if let Some(idx) = move_down_idx {
        items.swap(idx, idx + 1);
        changed = true;
    }

    if ui.small_button("+ 添加列表项").clicked()
        && let Some(default_elem) = default_list_item_json(catalog, db, item_kind)
    {
        items.push(default_elem);
        changed = true;
    }

    if changed {
        Some(JsonValue::Array(items))
    } else {
        None
    }
}

pub fn default_list_item_json(
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    item_kind: &ListItemKind,
) -> Option<JsonValue> {
    match item_kind {
        ListItemKind::Scalar(st) => Some(default_scalar_json(*st)),
        ListItemKind::Enum(en) => Some(JsonValue::String(
            en.variants
                .first()
                .map(|(n, _)| n.clone())
                .unwrap_or_default(),
        )),
        ListItemKind::Ref(r) => db
            .query_ref_candidates(catalog, r)
            .ok()
            .and_then(|mut c| c.drain(..).next())
            .map(|c| c.pk_json),
        ListItemKind::Object(obj) => default_object_json(catalog, db, obj),
    }
}

pub fn default_object_json(
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    obj: &ObjectSchema,
) -> Option<JsonValue> {
    let mut map = JsonMap::new();
    for f in &obj.fields {
        let val = match &f.kind {
            FieldKind::Scalar(st) => {
                if f.name == "count" && st.is_integer() {
                    JsonValue::from(1)
                } else {
                    default_scalar_json(*st)
                }
            }
            FieldKind::Enum(en) => JsonValue::String(
                en.variants
                    .first()
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default(),
            ),
            FieldKind::Ref(r) => db
                .query_ref_candidates(catalog, r)
                .ok()
                .and_then(|mut c| c.drain(..).next())
                .map(|c| c.pk_json)?,
            FieldKind::Object(sub) => default_object_json(catalog, db, sub)?,
            FieldKind::List(_) => JsonValue::Array(Vec::new()),
        };
        map.insert(f.name.clone(), val);
    }
    Some(JsonValue::Object(map))
}

pub fn default_scalar_json(st: ScalarType) -> JsonValue {
    match st {
        ScalarType::Int32 | ScalarType::Int64 | ScalarType::Uint32 | ScalarType::Uint64 => {
            JsonValue::from(0)
        }
        ScalarType::Float | ScalarType::Double => JsonValue::from(0.0),
        ScalarType::Bool => JsonValue::Bool(false),
        ScalarType::String => JsonValue::String(String::new()),
        ScalarType::Bytes => JsonValue::Array(Vec::new()),
    }
}

pub fn format_candidate_label(c: &RefCandidate) -> String {
    if c.extra_summary.is_empty() {
        if c.display_name.is_empty() {
            format!("#{}", c.pk_display)
        } else {
            format!("#{}  {}", c.pk_display, c.display_name)
        }
    } else if c.display_name.is_empty() {
        format!("#{}  [{}]", c.pk_display, c.extra_summary)
    } else {
        format!(
            "#{}  {}  [{}]",
            c.pk_display, c.display_name, c.extra_summary
        )
    }
}

pub fn parse_scalar_str(st: ScalarType, raw: &str) -> Option<JsonValue> {
    let t = raw.trim();
    match st {
        ScalarType::Int32 => t.parse::<i32>().ok().map(JsonValue::from),
        ScalarType::Int64 => t.parse::<i64>().ok().map(JsonValue::from),
        ScalarType::Uint32 => t.parse::<u32>().ok().map(JsonValue::from),
        ScalarType::Uint64 => t.parse::<u64>().ok().map(JsonValue::from),
        ScalarType::Float => t.parse::<f32>().ok().map(JsonValue::from),
        ScalarType::Double => t.parse::<f64>().ok().map(JsonValue::from),
        ScalarType::Bool => match t.to_ascii_lowercase().as_str() {
            "true" | "1" => Some(JsonValue::Bool(true)),
            "false" | "0" => Some(JsonValue::Bool(false)),
            _ => None,
        },
        ScalarType::String => Some(JsonValue::String(raw.to_string())),
        ScalarType::Bytes => None,
    }
}

pub fn json_val_plain(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => String::new(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Number(n) => n.to_string(),
        JsonValue::String(s) => s.clone(),
        other => other.to_string(),
    }
}

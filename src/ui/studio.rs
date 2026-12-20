//! 对象树 / 枚举库：坚持“先定义，后使用”。复杂表头字段可复用这里定义的对象和枚举；
//! 只使用基本类型时可直接在新建表/添加字段的表单里选择，无需先来这里。

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui,
};

use crate::schema::{
    EnumSchema, FieldKind, FieldSchema, ListItemKind, ObjectSchema, SchemaCatalog, TableSchema,
};

use super::field_form::describe_schema_type;
use super::theme::{Palette, card_frame, pill_badge};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioSelection {
    Object(String),
    Enum(String),
}

#[derive(Debug, Default)]
pub struct StudioState {
    pub selected: Option<StudioSelection>,
}

impl StudioState {
    pub fn ensure_valid(&mut self, catalog: &SchemaCatalog) {
        let valid = match &self.selected {
            Some(StudioSelection::Object(name)) => {
                catalog.value_objects.iter().any(|o| o.name == *name)
            }
            Some(StudioSelection::Enum(proto_name)) => catalog
                .enums
                .iter()
                .any(|e| e.proto_type_name == *proto_name),
            None => false,
        };
        if !valid {
            self.selected = catalog
                .value_objects
                .first()
                .map(|o| StudioSelection::Object(o.name.clone()))
                .or_else(|| {
                    catalog
                        .enums
                        .first()
                        .map(|e| StudioSelection::Enum(e.proto_type_name.clone()))
                });
        }
    }
}

pub enum StudioAction {
    Select(StudioSelection),
    NewEnum,
    NewObject,
    EditEnum(String),
    AddObjectField(String),
    OpenTable(String),
}

/// 渲染对象与枚举库主界面：左侧是库列表，右侧是选中项的树形详情。
pub fn render_studio(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    state: &mut StudioState,
) -> Option<StudioAction> {
    state.ensure_valid(catalog);
    let mut action: Option<StudioAction> = None;

    let full_height = ui.available_height();
    let full_width = ui.available_width();

    ui.horizontal_top(|ui| {
        // 左：库列表
        Frame::new()
            .fill(palette.bg_sidebar)
            .stroke(Stroke::new(1.0, palette.border_hairline))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(282.0);
                ui.set_min_height((full_height - 28.0).max(300.0));
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    render_library_panel(ui, palette, catalog, state, &mut action);
                });
            });

        ui.add_space(10.0);

        // 右：详情
        let right_width = (full_width - 330.0).max(320.0);
        Frame::new()
            .fill(palette.bg_canvas)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(4))
            .show(ui, |ui| {
                ui.set_width(right_width);
                ui.set_min_height((full_height - 16.0).max(300.0));
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("studio_detail_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            render_detail(
                                ui,
                                palette,
                                catalog,
                                state.selected.as_ref(),
                                &mut action,
                            );
                        });
                });
            });
    });

    action
}

fn render_library_panel(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    state: &StudioState,
    action: &mut Option<StudioAction>,
) {
    ui.label(
        RichText::new("对象与枚举库")
            .strong()
            .size(17.5)
            .color(palette.text_primary),
    );
    ui.add_space(2.0);
    ui.label(
        RichText::new("先定义可复用的表头，再在新建表 / 添加字段时选用。")
            .color(palette.text_muted)
            .size(11.5),
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let obj_btn = egui::Button::new(
            RichText::new("＋ 新建对象")
                .size(12.0)
                .color(palette.accent_text),
        )
        .fill(palette.accent_soft)
        .stroke(Stroke::new(1.0, palette.accent));
        if ui.add(obj_btn).clicked() {
            *action = Some(StudioAction::NewObject);
        }
        let enum_btn = egui::Button::new(RichText::new("＋ 新建枚举").size(12.0))
            .fill(palette.bg_canvas)
            .stroke(Stroke::new(1.0, palette.border_hairline));
        if ui.add(enum_btn).clicked() {
            *action = Some(StudioAction::NewEnum);
        }
    });
    ui.add_space(8.0);
    ui.separator();

    egui::ScrollArea::vertical()
        .id_salt("studio_library_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("值对象 OBJECT")
                        .color(palette.text_muted)
                        .strong()
                        .size(11.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    pill_badge(
                        ui,
                        &format!("{}", catalog.value_objects.len()),
                        palette.bg_header,
                        palette.text_muted,
                    );
                });
            });
            ui.add_space(2.0);
            if catalog.value_objects.is_empty() {
                ui.label(
                    RichText::new("还没有自定义对象。\n把多个相关字段（例如奖励 { item_id, count }）定义成对象，就能在多张表里复用。")
                        .color(palette.text_muted)
                        .size(11.5),
                );
                ui.add_space(6.0);
            }
            for obj in &catalog.value_objects {
                let selected = state.selected == Some(StudioSelection::Object(obj.name.clone()));
                if library_item(
                    ui,
                    palette,
                    &obj.name,
                    &format!("{} 个字段", obj.fields.len()),
                    "◇",
                    selected,
                ) {
                    *action = Some(StudioAction::Select(StudioSelection::Object(obj.name.clone())));
                }
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("枚举 ENUM")
                        .color(palette.text_muted)
                        .strong()
                        .size(11.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    pill_badge(
                        ui,
                        &format!("{}", catalog.enums.len()),
                        palette.bg_header,
                        palette.text_muted,
                    );
                });
            });
            ui.add_space(2.0);
            if catalog.enums.is_empty() {
                ui.label(
                    RichText::new("还没有枚举。可以先用 Quality / ItemKind 这类枚举约束字段取值。")
                        .color(palette.text_muted)
                        .size(11.5),
                );
            }
            for en in &catalog.enums {
                let selected = state
                    .selected
                    .as_ref()
                    .is_some_and(|s| s == &StudioSelection::Enum(en.proto_type_name.clone()));
                let title = if en.owner_message.is_some() {
                    format!("{}", en.proto_type_name)
                } else {
                    en.name.clone()
                };
                let subtitle = format!("{} 项{}", en.variants.len(), if en.owner_message.is_some() { " · 嵌套" } else { "" });
                if library_item(ui, palette, &title, &subtitle, "◆", selected) {
                    *action = Some(StudioAction::Select(StudioSelection::Enum(
                        en.proto_type_name.clone(),
                    )));
                }
            }
            ui.add_space(10.0);
        });
}

fn library_item(
    ui: &mut Ui,
    palette: &Palette,
    title: &str,
    subtitle: &str,
    glyph: &str,
    selected: bool,
) -> bool {
    let bg = if selected {
        palette.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0, palette.accent)
    } else {
        Stroke::NONE
    };
    let resp = Frame::new()
        .fill(bg)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).size(11.0).color(if selected {
                    palette.accent
                } else {
                    palette.text_muted
                }));
                ui.label(RichText::new(title).size(12.5).color(if selected {
                    palette.accent_text
                } else {
                    palette.text_primary
                }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(subtitle).size(10.5).color(palette.text_muted));
                });
            });
        })
        .response
        .interact(Sense::click());

    if resp.hovered() && !selected {
        ui.painter().rect_filled(
            resp.rect,
            CornerRadius::same(6),
            palette.bg_row_hover.gamma_multiply(0.6),
        );
    }
    resp.clicked()
}

fn render_detail(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    selected: Option<&StudioSelection>,
    action: &mut Option<StudioAction>,
) {
    match selected {
        Some(StudioSelection::Object(name)) => {
            if let Some(obj) = catalog.find_value_object(name) {
                render_object_detail(ui, palette, catalog, obj, action);
            } else {
                render_empty_detail(ui, palette);
            }
        }
        Some(StudioSelection::Enum(proto_name)) => {
            if let Some(en) = catalog
                .enums
                .iter()
                .find(|e| e.proto_type_name == *proto_name)
            {
                render_enum_detail(ui, palette, catalog, en, action);
            } else {
                render_empty_detail(ui, palette);
            }
        }
        None => render_empty_detail(ui, palette),
    }
}

fn render_empty_detail(ui: &mut Ui, palette: &Palette) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new("把复杂表头变成可复用的积木")
                .strong()
                .size(20.0)
                .color(palette.text_primary),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "1. 在这里定义「值对象」（可嵌套的字段组）或「枚举」。\n\
                 2. 新建表 / 添加字段时选择这些已定义的类型，表头会自动展开为列。\n\
                 3. 如果只用基本类型（int32 / string / bool …），直接在表头字段里选择即可。",
            )
            .color(palette.text_secondary)
            .size(13.0),
        );
        ui.add_space(12.0);
        ui.label(
            RichText::new("对象树按引用复用，不做数据复制：改一处定义，所有使用它的表头同步更新。")
                .color(palette.text_muted)
                .size(12.0),
        );
    });
}

fn render_object_detail(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    obj: &ObjectSchema,
    action: &mut Option<StudioAction>,
) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&obj.name)
                .strong()
                .size(21.0)
                .color(palette.text_primary),
        );
        pill_badge(ui, "值对象", palette.accent_soft, palette.accent_text);
        pill_badge(
            ui,
            &format!("{} 个字段", obj.fields.len()),
            palette.bg_header,
            palette.text_muted,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button(RichText::new("＋ 添加字段").size(12.5))
                .on_hover_text("为这个可复用对象追加字段（所有使用它的表头会同步新增列）")
                .clicked()
            {
                *action = Some(StudioAction::AddObjectField(obj.name.clone()));
            }
        });
    });
    ui.label(
        RichText::new("可复用的表头对象树：被配置表字段选用后，所有叶子字段会展开为表头列。")
            .color(palette.text_muted)
            .size(12.0),
    );
    ui.add_space(10.0);

    if obj.fields.is_empty() {
        ui.label(
            RichText::new("这个对象还没有字段，点击右上角「添加字段」开始。")
                .color(palette.text_muted)
                .size(12.5),
        );
    }
    for field in &obj.fields {
        render_schema_field_tree(ui, palette, field, 0);
        ui.add_space(6.0);
    }

    ui.add_space(12.0);
    render_usage(
        ui,
        palette,
        catalog,
        "使用此对象的配置表",
        object_usage(catalog, &obj.name),
        action,
    );

    ui.add_space(12.0);
    card_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("对象与表头的关系")
                .strong()
                .size(12.5)
                .color(palette.text_primary),
        );
        ui.label(
            RichText::new(
                "• 在「新建表」或「添加字段」里选择「自定义对象」即可复用这里定义的对象；\n\
                 • 嵌套对象会以 `父字段.子字段` 展平为列；\n\
                 • 「列表 · 自定义对象」会以重复子表保存，不会挤在主表里。",
            )
            .color(palette.text_secondary)
            .size(12.0),
        );
    });
}

fn render_schema_field_tree(ui: &mut Ui, palette: &Palette, field: &FieldSchema, depth: usize) {
    let is_container = matches!(field.kind, FieldKind::Object(_) | FieldKind::List(_));
    Frame::new()
        .fill(if is_container {
            palette.bg_card
        } else {
            palette.bg_canvas
        })
        .stroke(Stroke::new(1.0, palette.border_hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(&field.name)
                        .strong()
                        .size(13.0)
                        .color(palette.text_primary),
                );
                pill_badge(
                    ui,
                    &describe_schema_type(&field.kind),
                    palette.bg_header,
                    palette.text_secondary,
                );
                let (bg, fg) = palette.export_badge_colors(field.export);
                pill_badge(ui, field.export.as_str(), bg, fg);
                if field.index {
                    pill_badge(ui, "索引", palette.bg_header, palette.text_muted);
                }
                if field.primary_key {
                    pill_badge(ui, "PK", palette.accent_soft, palette.accent_text);
                }
                if !field.desc.is_empty() {
                    ui.label(
                        RichText::new(&field.desc)
                            .color(palette.text_muted)
                            .size(11.5),
                    );
                }
            });

            // 引用条件：把“提前帮用户过滤”的约束放在字段身边，而不是埋在别处。
            if let Some((target, raw)) = ref_filter_info(&field.kind) {
                ui.label(
                    RichText::new(format!(
                        "仅允许引用 {target} 中满足 `{raw}` 的行；下拉候选项已按此过滤。"
                    ))
                    .color(palette.accent_text)
                    .size(11.5),
                );
            }
            if let Some(en) = enum_of_kind(&field.kind) {
                let mut preview = en
                    .variants
                    .iter()
                    .take(8)
                    .map(|(n, v)| format!("{n}={v}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                if en.variants.len() > 8 {
                    preview.push_str("  …");
                }
                ui.label(
                    RichText::new(preview)
                        .monospace()
                        .size(10.5)
                        .color(palette.text_muted),
                );
            }

            match &field.kind {
                FieldKind::Object(sub) => {
                    ui.add_space(4.0);
                    ui.indent(format!("studio_obj_{}_{}", field.name, depth), |ui| {
                        for child in &sub.fields {
                            render_schema_field_tree(ui, palette, child, depth + 1);
                            ui.add_space(4.0);
                        }
                    });
                }
                FieldKind::List(item) => {
                    if let ListItemKind::Object(sub) = item.as_ref() {
                        ui.add_space(4.0);
                        ui.indent(format!("studio_list_{}_{}", field.name, depth), |ui| {
                            for child in &sub.fields {
                                render_schema_field_tree(ui, palette, child, depth + 1);
                                ui.add_space(4.0);
                            }
                        });
                    }
                }
                _ => {}
            }
        });
}

fn render_enum_detail(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    en: &EnumSchema,
    action: &mut Option<StudioAction>,
) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&en.name)
                .strong()
                .size(21.0)
                .color(palette.text_primary),
        );
        pill_badge(ui, "枚举", palette.accent_soft, palette.accent_text);
        if let Some(owner) = &en.owner_message {
            pill_badge(
                ui,
                &format!("嵌套于 {owner}"),
                palette.bg_header,
                palette.text_muted,
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button(RichText::new("编辑枚举…").size(12.5))
                .on_hover_text("修改枚举项名称与整数值（保存前会校验已写入的数据）")
                .clicked()
            {
                *action = Some(StudioAction::EditEnum(en.proto_type_name.clone()));
            }
        });
    });
    ui.label(
        RichText::new(format!(
            "Protobuf 类型路径：{} · {} 个枚举项",
            en.proto_type_name,
            en.variants.len()
        ))
        .color(palette.text_muted)
        .size(12.0),
    );
    ui.add_space(10.0);

    for (name, num) in &en.variants {
        Frame::new()
            .fill(palette.bg_card)
            .stroke(Stroke::new(1.0, palette.border_hairline))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (bg, fg) = palette.enum_pill_colors(name);
                    pill_badge(ui, name, bg, fg);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{num}"))
                                .monospace()
                                .size(12.5)
                                .color(palette.text_secondary),
                        );
                        if *num == 0 {
                            pill_badge(ui, "默认值", palette.bg_header, palette.text_muted);
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }

    ui.add_space(8.0);
    render_usage(
        ui,
        palette,
        catalog,
        "使用此枚举的配置表",
        enum_usage(catalog, &en.proto_type_name),
        action,
    );

    ui.add_space(12.0);
    card_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("枚举值即约束")
                .strong()
                .size(12.5)
                .color(palette.text_primary),
        );
        ui.label(
            RichText::new(
                "• 枚举字段在表头显示枚举名（而非冰冷数字），单元格用胶囊控件切换；\n\
                 • 写入与导出前会校验每个值都在枚举定义中；\n\
                 • 删除仍被现有数据使用的枚举项会被保存校验拦截并回滚。",
            )
            .color(palette.text_secondary)
            .size(12.0),
        );
    });
}

fn render_usage(
    ui: &mut Ui,
    palette: &Palette,
    _catalog: &SchemaCatalog,
    title: &str,
    users: Vec<&TableSchema>,
    action: &mut Option<StudioAction>,
) {
    Frame::new()
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.0, palette.border_hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(title)
                        .strong()
                        .size(12.5)
                        .color(palette.text_primary),
                );
                if users.is_empty() {
                    ui.label(
                        RichText::new("暂未被任何配置表使用")
                            .color(palette.text_muted)
                            .size(12.0),
                    );
                } else {
                    for table in users {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("▤ {}", table.name))
                                        .size(11.5)
                                        .color(palette.accent_text),
                                )
                                .fill(palette.accent_soft)
                                .stroke(Stroke::new(1.0, palette.border_hairline)),
                            )
                            .on_hover_text("打开这张表")
                            .clicked()
                        {
                            *action = Some(StudioAction::OpenTable(table.name.clone()));
                        }
                    }
                }
            });
        });
}

// ---------- 使用关系查询（供“谁在用我”与保存后联动） ----------

fn ref_filter_info(kind: &FieldKind) -> Option<(String, String)> {
    match kind {
        FieldKind::Ref(r) => r
            .raw_filter
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| (format!("{}.{}", r.target_table, r.target_field), s.clone())),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Ref(r) => r
                .raw_filter
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| (format!("{}.{}", r.target_table, r.target_field), s.clone())),
            _ => None,
        },
        _ => None,
    }
}

fn enum_of_kind(kind: &FieldKind) -> Option<&EnumSchema> {
    match kind {
        FieldKind::Enum(en) => Some(en),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Enum(en) => Some(en),
            _ => None,
        },
        _ => None,
    }
}

pub fn kind_uses_object(kind: &FieldKind, name: &str) -> bool {
    match kind {
        FieldKind::Object(obj) => object_schema_uses(obj, name),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Object(obj) => object_schema_uses(obj, name),
            _ => false,
        },
        _ => false,
    }
}

fn object_schema_uses(obj: &ObjectSchema, name: &str) -> bool {
    obj.name == name || obj.fields.iter().any(|f| kind_uses_object(&f.kind, name))
}

pub fn kind_uses_enum(kind: &FieldKind, proto_name: &str) -> bool {
    match kind {
        FieldKind::Enum(en) => en.proto_type_name == proto_name,
        FieldKind::Object(obj) => obj
            .fields
            .iter()
            .any(|f| kind_uses_enum(&f.kind, proto_name)),
        FieldKind::List(item) => match item.as_ref() {
            ListItemKind::Enum(en) => en.proto_type_name == proto_name,
            ListItemKind::Object(obj) => obj
                .fields
                .iter()
                .any(|f| kind_uses_enum(&f.kind, proto_name)),
            _ => false,
        },
        _ => false,
    }
}

pub fn object_usage<'a>(catalog: &'a SchemaCatalog, name: &str) -> Vec<&'a TableSchema> {
    catalog
        .tables
        .iter()
        .filter(|t| t.fields.iter().any(|f| kind_uses_object(&f.kind, name)))
        .collect()
}

pub fn enum_usage<'a>(catalog: &'a SchemaCatalog, proto_name: &str) -> Vec<&'a TableSchema> {
    catalog
        .tables
        .iter()
        .filter(|t| t.fields.iter().any(|f| kind_uses_enum(&f.kind, proto_name)))
        .collect()
}

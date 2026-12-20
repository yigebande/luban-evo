use eframe::egui::{self, CornerRadius, Margin, RichText, Ui};

use crate::schema::{
    FieldKind, FilterOp, FilterValue, RefFilter, RefSchema, ScalarType, SchemaCatalog, TableSchema,
};
use crate::storage::ConfigDb;

use super::theme::{Palette, pill_badge};

#[derive(Debug, Clone)]
pub struct FilterClauseDraft {
    pub column: String,
    pub op: FilterOp,
    pub single_value: String,
    pub multi_values: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FilterDraft {
    pub clauses: Vec<FilterClauseDraft>,
}

impl FilterDraft {
    pub fn from_ref_filter(filter: Option<&RefFilter>, target_table: Option<&TableSchema>) -> Self {
        let Some(filter) = filter else {
            return Self::default();
        };
        let clauses = filter
            .clauses
            .iter()
            .map(|c| {
                let enum_schema =
                    target_table
                        .and_then(|t| t.find_field(&c.column))
                        .and_then(|f| match &f.kind {
                            FieldKind::Enum(en) => Some(en),
                            _ => None,
                        });
                let rendered: Vec<String> = c
                    .values
                    .iter()
                    .map(|v| match v {
                        FilterValue::Int(n) => {
                            if let Some(en) = enum_schema
                                && let Some(name) = en.name_of(*n as i32)
                            {
                                return name.to_string();
                            }
                            n.to_string()
                        }
                        FilterValue::Float(f) => f.to_string(),
                        FilterValue::Text(s) => s.clone(),
                    })
                    .collect();

                if c.op.is_set_op() {
                    FilterClauseDraft {
                        column: c.column.clone(),
                        op: c.op,
                        single_value: String::new(),
                        multi_values: rendered,
                    }
                } else {
                    FilterClauseDraft {
                        column: c.column.clone(),
                        op: c.op,
                        single_value: rendered.into_iter().next().unwrap_or_default(),
                        multi_values: Vec::new(),
                    }
                }
            })
            .collect();
        Self { clauses }
    }

    pub fn from_raw_str(raw: &str, target_table: Option<&TableSchema>) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::default();
        }
        if let Some(target) = target_table
            && let Ok(parsed) =
                crate::schema::parse_ref_filter("Draft", "ref_field", target, trimmed)
        {
            return Self::from_ref_filter(Some(&parsed), Some(target));
        }
        Self::default()
    }

    pub fn to_filter_expr(&self, target_table: &TableSchema) -> String {
        let mut parts = Vec::new();
        for c in &self.clauses {
            let Some(field) = target_table.find_field(&c.column) else {
                continue;
            };
            let is_string = matches!(field.kind, FieldKind::Scalar(ScalarType::String));
            if c.op.is_set_op() {
                let vals: Vec<String> = c
                    .multi_values
                    .iter()
                    .map(|v| v.trim())
                    .filter(|v| !v.is_empty())
                    .map(|v| {
                        if is_string {
                            format!("'{}'", v.replace('\'', ""))
                        } else {
                            v.to_string()
                        }
                    })
                    .collect();
                if vals.is_empty() {
                    continue;
                }
                parts.push(format!(
                    "{} {} ({})",
                    c.column,
                    c.op.symbol(),
                    vals.join(", ")
                ));
            } else {
                let val = c.single_value.trim();
                if val.is_empty() && !is_string {
                    continue;
                }
                let formatted = if is_string {
                    format!("'{}'", val.replace('\'', ""))
                } else {
                    val.to_string()
                };
                parts.push(format!("{} {} {}", c.column, c.op.symbol(), formatted));
            }
        }
        parts.join(" AND ")
    }
}

/// 可视化外键过滤条件构建器（支持 `=`、`!=`、`>`、`>=`、`<`、`<=`、`IN`、`NOT IN` 多条件 AND，带实时匹配数预览）
pub fn render_filter_builder(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &SchemaCatalog,
    db: &ConfigDb,
    target_table_name: &str,
    draft: &mut FilterDraft,
    id_salt: &str,
) -> String {
    let Some(target_table) = catalog.find_table(target_table_name) else {
        ui.label(
            RichText::new("请先选择有效的目标表以配置引用条件")
                .color(palette.text_muted)
                .small(),
        );
        return String::new();
    };

    let filterable_fields: Vec<&crate::schema::FieldSchema> = target_table
        .fields
        .iter()
        .filter(|f| !FilterOp::allowed_for_kind(&f.kind).is_empty())
        .collect();

    if filterable_fields.is_empty() {
        ui.label(
            RichText::new("目标表没有可用于条件过滤的基本类型或枚举列")
                .color(palette.text_muted)
                .small(),
        );
        return String::new();
    }

    egui::Frame::new()
        .fill(palette.bg_card)
        .stroke(egui::Stroke::new(1.0, palette.border_hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("引用条件过滤 ({})", target_table.name))
                        .strong()
                        .size(12.5),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("+ 添加条件 (AND)").clicked() {
                        let default_field = filterable_fields
                            .iter()
                            .find(|f| matches!(f.kind, FieldKind::Enum(_)))
                            .or_else(|| filterable_fields.first())
                            .unwrap();
                        let default_val = default_value_for_field(default_field);
                        draft.clauses.push(FilterClauseDraft {
                            column: default_field.name.clone(),
                            op: FilterOp::Eq,
                            single_value: default_val,
                            multi_values: Vec::new(),
                        });
                    }
                });
            });

            if draft.clauses.is_empty() {
                ui.label(
                    RichText::new(
                        "无过滤条件（允许引用目标表中的全部行）。可添加按枚举、品质或数值区间筛选的条件。",
                    )
                    .color(palette.text_muted)
                    .size(11.5),
                );
            } else {
                let mut remove_idx: Option<usize> = None;

                for (idx, clause) in draft.clauses.iter_mut().enumerate() {
                    if idx > 0 {
                        ui.horizontal(|ui| {
                            pill_badge(ui, "AND", palette.accent_soft, palette.accent_text);
                        });
                    }

                    // 确保列有效
                    if !filterable_fields.iter().any(|f| f.name == clause.column) {
                        clause.column = filterable_fields[0].name.clone();
                    }
                    let field = filterable_fields
                        .iter()
                        .find(|f| f.name == clause.column)
                        .copied()
                        .unwrap();

                    let allowed_ops = FilterOp::allowed_for_kind(&field.kind);
                    if !allowed_ops.contains(&clause.op) {
                        clause.op = allowed_ops[0];
                    }

                    ui.horizontal_wrapped(|ui| {
                        // 1) 目标字段下拉
                        egui::ComboBox::from_id_salt(format!("{id_salt}_col_{idx}"))
                            .width(125.0)
                            .selected_text(&clause.column)
                            .show_ui(ui, |ui| {
                                for f in &filterable_fields {
                                    let kind_hint = match &f.kind {
                                        FieldKind::Enum(en) => format!("{} ({})", f.name, en.name),
                                        FieldKind::Scalar(st) => {
                                            format!("{} ({})", f.name, st.display_name())
                                        }
                                        _ => f.name.clone(),
                                    };
                                    if ui
                                        .selectable_value(
                                            &mut clause.column,
                                            f.name.clone(),
                                            kind_hint,
                                        )
                                        .changed()
                                    {
                                        clause.single_value = default_value_for_field(f);
                                        clause.multi_values.clear();
                                        let new_ops = FilterOp::allowed_for_kind(&f.kind);
                                        if !new_ops.contains(&clause.op) {
                                            clause.op = new_ops[0];
                                        }
                                    }
                                }
                            });

                        // 重新查找可能切换后的字段
                        let field = filterable_fields
                            .iter()
                            .find(|f| f.name == clause.column)
                            .copied()
                            .unwrap();
                        let allowed_ops = FilterOp::allowed_for_kind(&field.kind);

                        // 2) 运算符下拉
                        egui::ComboBox::from_id_salt(format!("{id_salt}_op_{idx}"))
                            .width(128.0)
                            .selected_text(clause.op.label())
                            .show_ui(ui, |ui| {
                                for &op in allowed_ops {
                                    if ui
                                        .selectable_value(&mut clause.op, op, op.label())
                                        .changed()
                                        && op.is_set_op()
                                        && clause.multi_values.is_empty()
                                        && !clause.single_value.is_empty()
                                    {
                                        clause.multi_values.push(clause.single_value.clone());
                                    }
                                }
                            });

                        // 3) 自适应值选择器
                        match (&field.kind, clause.op.is_set_op()) {
                            (FieldKind::Enum(en), false) => {
                                if !en.variants.iter().any(|(n, _)| n == &clause.single_value)
                                    && let Some((first_name, _)) = en.variants.first()
                                {
                                    clause.single_value = first_name.clone();
                                }
                                egui::ComboBox::from_id_salt(format!("{id_salt}_val_{idx}"))
                                    .width(130.0)
                                    .selected_text(&clause.single_value)
                                    .show_ui(ui, |ui| {
                                        for (vname, num) in &en.variants {
                                            ui.selectable_value(
                                                &mut clause.single_value,
                                                vname.clone(),
                                                format!("{vname} ({num})"),
                                            );
                                        }
                                    });
                            }
                            (FieldKind::Enum(en), true) => {
                                // 多选枚举胶囊：直接点击选中/取消（思考无感 + 体力无感）
                                for (vname, _) in &en.variants {
                                    let selected = clause.multi_values.contains(vname);
                                    let (bg, fg) = if selected {
                                        (palette.accent_soft, palette.accent_text)
                                    } else {
                                        (palette.bg_canvas, palette.text_secondary)
                                    };
                                    let btn = egui::Button::new(
                                        RichText::new(vname).color(fg).size(11.5),
                                    )
                                    .fill(bg)
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        if selected {
                                            palette.accent
                                        } else {
                                            palette.border_hairline
                                        },
                                    ));
                                    if ui.add(btn).clicked() {
                                        if selected {
                                            clause.multi_values.retain(|x| x != vname);
                                        } else {
                                            clause.multi_values.push(vname.clone());
                                        }
                                    }
                                }
                            }
                            (FieldKind::Scalar(ScalarType::Bool), false) => {
                                if clause.single_value != "true" && clause.single_value != "false" {
                                    clause.single_value = "true".to_string();
                                }
                                egui::ComboBox::from_id_salt(format!("{id_salt}_bool_{idx}"))
                                    .width(90.0)
                                    .selected_text(&clause.single_value)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut clause.single_value,
                                            "true".to_string(),
                                            "true",
                                        );
                                        ui.selectable_value(
                                            &mut clause.single_value,
                                            "false".to_string(),
                                            "false",
                                        );
                                    });
                            }
                            (FieldKind::Scalar(_), false) => {
                                ui.add(
                                    egui::TextEdit::singleline(&mut clause.single_value)
                                        .desired_width(120.0)
                                        .hint_text("输入比较值"),
                                );
                            }
                            (FieldKind::Scalar(_), true) => {
                                let mut joined = clause.multi_values.join(", ");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut joined)
                                            .desired_width(180.0)
                                            .hint_text("逗号分隔，如 10, 20, 30"),
                                    )
                                    .changed()
                                {
                                    clause.multi_values = joined
                                        .split(',')
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                }
                            }
                            _ => {}
                        }

                        if ui
                            .small_button(RichText::new("×").color(palette.danger))
                            .on_hover_text("移除此条件")
                            .clicked()
                        {
                            remove_idx = Some(idx);
                        }
                    });
                }

                if let Some(idx) = remove_idx {
                    draft.clauses.remove(idx);
                }
            }

            let expr = draft.to_filter_expr(target_table);
            if !expr.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("表达式:").color(palette.text_muted).size(11.5));
                    ui.label(
                        RichText::new(&expr)
                            .monospace()
                            .size(11.5)
                            .color(palette.accent_text),
                    );

                    // 实时预览在 SQLite 中匹配的目标行数
                    match crate::schema::parse_ref_filter("Preview", "ref", target_table, &expr) {
                        Ok(parsed) => {
                            let temp_ref = RefSchema {
                                scalar_type: target_table.primary_key_type,
                                target_table: target_table.name.clone(),
                                target_field: target_table.primary_key_field.clone(),
                                raw_filter: Some(expr.clone()),
                                filter: Some(parsed),
                            };
                            if let Ok(cands) = db.query_ref_candidates(catalog, &temp_ref) {
                                let total = db.table_row_count(&target_table.name).unwrap_or(0);
                                pill_badge(
                                    ui,
                                    &format!("当前匹配 {}/{} 行", cands.len(), total),
                                    palette.success_soft,
                                    palette.success,
                                );
                            }
                        }
                        Err(e) => {
                            pill_badge(
                                ui,
                                &format!("语法待完善: {e}"),
                                palette.danger_soft,
                                palette.danger,
                            );
                        }
                    }
                });
            }
        });

    draft.to_filter_expr(target_table)
}

fn default_value_for_field(f: &crate::schema::FieldSchema) -> String {
    match &f.kind {
        FieldKind::Enum(en) => en
            .variants
            .get(1)
            .or_else(|| en.variants.first())
            .map(|(n, _)| n.clone())
            .unwrap_or_default(),
        FieldKind::Scalar(ScalarType::Bool) => "true".to_string(),
        FieldKind::Scalar(st) if st.is_numeric() => "0".to_string(),
        _ => String::new(),
    }
}

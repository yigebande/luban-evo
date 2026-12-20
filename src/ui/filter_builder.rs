//! 引用条件草稿模型：可视化条件构造器与 `RefSchema` 解析结果之间的转换。

use crate::schema::{
    FieldKind, FilterOp, FilterValue, RefFilter, RefSchema, ScalarType, TableSchema,
};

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

pub fn default_value_for_field(f: &crate::schema::FieldSchema) -> String {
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

pub fn field_filterable(table: &TableSchema, column: &str) -> bool {
    table
        .find_field(column)
        .is_some_and(|f| !FilterOp::allowed_for_kind(&f.kind).is_empty())
}

#[allow(dead_code)]
pub fn _ref_filter_type_check(_: &RefSchema) {}

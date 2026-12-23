//! 引用条件草稿模型：可视化条件构造器与 `RefSchema` 解析结果之间的转换。

use crate::schema::{FieldKind, FilterOp, FilterValue, RefFilter, ScalarType, TableSchema};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterClauseDraft {
    pub column: String,
    pub op: FilterOp,
    pub single_value: String,
    pub multi_values: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
                    .filter(|v| is_string || !v.trim().is_empty())
                    .map(|v| {
                        if is_string {
                            format!("'{}'", v.replace('\'', "''"))
                        } else {
                            v.trim().to_string()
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
                let val = if is_string {
                    c.single_value.as_str()
                } else {
                    c.single_value.trim()
                };
                if val.is_empty() && !is_string {
                    continue;
                }
                let formatted = if is_string {
                    format!("'{}'", val.replace('\'', "''"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn string_filter_roundtrip_keeps_quotes_and_padding() {
        let catalog = crate::schema::SchemaCatalog::load(Path::new("protobuf"), "tables.proto")
            .expect("proto 应合法");
        let item = catalog.find_table("ItemTable").expect("ItemTable 应存在");

        let quoted = FilterDraft::from_raw_str("name = 'O''Brien'", Some(item));
        assert_eq!(quoted.clauses[0].single_value, "O'Brien");
        assert_eq!(quoted.to_filter_expr(item), "name = 'O''Brien'");

        let spaced = FilterDraft::from_raw_str("name = ' padded '", Some(item));
        assert_eq!(spaced.clauses[0].single_value, " padded ");
        assert_eq!(spaced.to_filter_expr(item), "name = ' padded '");

        let set = FilterDraft::from_raw_str("name IN ('O''Brien', ' padded ')", Some(item));
        assert_eq!(
            set.clauses[0].multi_values,
            vec!["O'Brien".to_string(), " padded ".to_string()]
        );
        assert_eq!(set.to_filter_expr(item), "name IN ('O''Brien', ' padded ')");

        // 反斜杠按字面量处理：结尾的反斜杠不能吞掉闭合引号。
        let trailing_slash = FilterDraft::from_raw_str(r"name = 'C:\'", Some(item));
        assert_eq!(trailing_slash.clauses[0].single_value, r"C:\");
        assert_eq!(trailing_slash.to_filter_expr(item), r"name = 'C:\'");

        let slash_quote = "a\\'b";
        let slash_quote_expr = format!("name = '{}'", slash_quote.replace('\'', "''"));
        let parsed = FilterDraft::from_raw_str(&slash_quote_expr, Some(item));
        assert_eq!(parsed.clauses[0].single_value, slash_quote);
        assert_eq!(parsed.to_filter_expr(item), slash_quote_expr);

        let set_slash = FilterDraft::from_raw_str(r"name IN ('C:\', ' padded ')", Some(item));
        assert_eq!(
            set_slash.clauses[0].multi_values,
            vec![r"C:\".to_string(), " padded ".to_string()]
        );
        assert_eq!(
            set_slash.to_filter_expr(item),
            r"name IN ('C:\', ' padded ')"
        );

        // IN / NOT IN 必须能表示空字符串（单值 `name = ''` 一直是合法的）。
        let only_empty = FilterDraft::from_raw_str("name IN ('')", Some(item));
        assert_eq!(only_empty.clauses[0].multi_values, vec!["".to_string()]);
        assert_eq!(only_empty.to_filter_expr(item), "name IN ('')");

        let empty_first = FilterDraft::from_raw_str("name IN ('', 'a')", Some(item));
        assert_eq!(
            empty_first.clauses[0].multi_values,
            vec!["".to_string(), "a".to_string()]
        );
        assert_eq!(empty_first.to_filter_expr(item), "name IN ('', 'a')");

        let empty_last = FilterDraft::from_raw_str("name IN ('a', '')", Some(item));
        assert_eq!(
            empty_last.clauses[0].multi_values,
            vec!["a".to_string(), "".to_string()]
        );
        assert_eq!(empty_last.to_filter_expr(item), "name IN ('a', '')");

        // 旧式反斜杠引号转义在严格解析失败时回退兼容读取；重写时改为 SQL 双写。
        let legacy = FilterDraft::from_raw_str(r"name = 'a\'b'", Some(item));
        assert_eq!(legacy.clauses[0].single_value, r"a\'b");
        assert_eq!(legacy.to_filter_expr(item), "name = 'a\\''b'");
    }
}

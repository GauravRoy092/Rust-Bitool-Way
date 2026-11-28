//! Worksheet compiler: Tableau-style shelves → DuckDB SQL + visual encoding.

use anyhow::{anyhow, bail, Result};

use crate::models::{
    Aggregation, ChartType, Encoding, Filter, Measure, MarkType, QueryMode, Widget, Worksheet,
};
use crate::show_me;

pub struct CompiledSpec {
    pub sql: String,
    pub chart_type: ChartType,
    pub mark_type: MarkType,
    pub encoding: Encoding,
    pub y_aliases: Vec<String>,
}

/// Compile a worksheet's shelves and marks into a read-only SQL query.
pub fn compile_worksheet(sheet: &Worksheet, table_name: &str) -> Result<CompiledSpec> {
    check_ident(table_name)?;
    let mark_type = show_me::resolve_mark_type(&sheet.shelves, &sheet.marks);
    let chart_type = mark_type.chart_type();
    let raw_mode = matches!(mark_type, MarkType::Circle | MarkType::Square);

    let mut select: Vec<String> = Vec::new();
    let mut group: Vec<String> = Vec::new();
    let mut order: Vec<String> = Vec::new();
    let mut aliases: Vec<String> = Vec::new();
    let mut encoding = Encoding::default();

    // Columns shelf → X axis. Every column is selected and grouped so an
    // aggregate on Rows can be computed per x-value (e.g. a time-series line:
    // SELECT date, SUM(amount) ... GROUP BY date ORDER BY date). Continuous
    // fields additionally drive the sort order. Previously continuous fields
    // were selected but NOT grouped, which DuckDB rejects with a binder error.
    for field in &sheet.shelves.columns {
        if field.name.trim().is_empty() {
            continue;
        }
        let ident = quote_ident(&field.name);
        select.push(ident.clone());
        group.push(ident.clone());
        if !field.discrete {
            order.push(format!("{} ASC", ident));
        }
        encoding.x.push(field.name.clone());
    }

    // Rows shelf → Y measures.
    for field in &sheet.shelves.rows {
        if field.name.trim().is_empty() {
            continue;
        }
        let agg = field.aggregation.unwrap_or_default();
        let alias = match agg {
            Aggregation::CountDistinct if !raw_mode => {
                format!("COUNT_DISTINCT_{}", field.name)
            }
            _ if raw_mode || field.role == crate::models::FieldRole::Measure && !field.discrete => {
                if raw_mode {
                    field.name.clone()
                } else {
                    format!("{}_{}", agg.sql(), field.name)
                }
            }
            _ => field.name.clone(),
        };

        let value_expr = measure_value_expr(&field.name);
        if raw_mode {
            select.push(value_expr);
        } else if agg == Aggregation::CountDistinct {
            select.push(format!(
                "COUNT(DISTINCT {}) AS \"{}\"",
                value_expr,
                alias.replace('"', "\"\"")
            ));
        } else if agg == Aggregation::Count {
            // COUNT should preserve the field's null/non-null semantics.
            select.push(format!(
                "COUNT({}) AS \"{}\"",
                quote_ident(&field.name),
                alias.replace('"', "\"\"")
            ));
        } else {
            select.push(format!(
                "{}({}) AS \"{}\"",
                agg.sql(),
                value_expr,
                alias.replace('"', "\"\"")
            ));
        }
        aliases.push(alias.clone());
        encoding.y.push(Measure {
            field: field.name.clone(),
            agg: if raw_mode {
                "NONE".to_string()
            } else {
                agg.sql().to_string()
            },
            alias: Some(alias),
        });
    }

    // Detail (level of detail) adds grouping columns.
    for field in &sheet.marks.detail {
        if field.name.trim().is_empty() {
            continue;
        }
        let ident = quote_ident(&field.name);
        select.push(ident.clone());
        group.push(ident);
        encoding.tooltip.push(field.name.clone());
    }

    // Color / Size / Label channels.
    if let Some(field) = &sheet.marks.color {
        if !field.name.trim().is_empty() {
            let ident = quote_ident(&field.name);
            select.push(ident.clone());
            group.push(ident);
            encoding.color.push(field.name.clone());
        }
    }
    if let Some(field) = &sheet.marks.size {
        if !field.name.trim().is_empty() {
            let ident = quote_ident(&field.name);
            select.push(ident.clone());
            group.push(ident);
            encoding.size.push(field.name.clone());
        }
    }
    if let Some(field) = &sheet.marks.label {
        if !field.name.trim().is_empty() {
            let ident = quote_ident(&field.name);
            select.push(ident.clone());
            group.push(ident);
            encoding.tooltip.push(field.name.clone());
        }
    }
    for field in &sheet.marks.tooltip {
        if !field.name.trim().is_empty() {
            let ident = quote_ident(&field.name);
            select.push(ident.clone());
            group.push(ident);
            encoding.tooltip.push(field.name.clone());
        }
    }

    if select.is_empty() {
        select.push("*".to_string());
    }

    let mut sql = format!("SELECT {} FROM {}", select.join(", "), table_name);

    let mut where_parts: Vec<String> = Vec::new();
    for spec in &sheet.shelves.filters {
        if spec.field.trim().is_empty() {
            continue;
        }
        let op = spec.op.to_ascii_uppercase();
        let allowed = ["=", "!=", ">", "<", ">=", "<=", "<>", "LIKE", "NOT LIKE"];
        if !allowed.contains(&op.as_str()) {
            bail!("Unsupported filter operator: {}", spec.op);
        }
        where_parts.push(format!(
            "{} {} '{}'",
            quote_ident(&spec.field),
            op,
            spec.value.replace('\'', "''")
        ));
        encoding.filters.push(Filter {
            field: spec.field.clone(),
            op: spec.op.clone(),
            value: spec.value.clone(),
        });
    }
    if !where_parts.is_empty() {
        sql.push_str(&format!(" WHERE {}", where_parts.join(" AND ")));
    }

    let has_aggregate = !raw_mode && !sheet.shelves.rows.is_empty();
    if has_aggregate && !group.is_empty() {
        sql.push_str(&format!(" GROUP BY {}", group.join(", ")));
    }
    if !order.is_empty() {
        sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
    }
    sql.push_str(" LIMIT 5000");

    Ok(CompiledSpec {
        sql,
        chart_type,
        mark_type,
        encoding,
        y_aliases: aliases,
    })
}

/// Build the runtime Widget used by the existing engine and renderer.
pub fn worksheet_to_widget(sheet: &Worksheet, table_name: &str) -> Result<Widget> {
    let spec = compile_worksheet(sheet, table_name)?;
    let mut widget = Widget::new(sheet.source_id.clone(), &[]);
    // Keep the bridge widget's identity tied to the worksheet. Widget::new
    // generates a random UUID, which would make egui think the preview table
    // is a brand-new Grid every frame and spam `request_discard`.
    widget.id = sheet.id.clone();
    widget.title = sheet.name.clone();
    widget.kind = spec.chart_type;
    widget.encoding = spec.encoding;
    widget.format = sheet.format.clone();
    widget.analytics = sheet.analytics.clone();
    widget.query_mode = QueryMode::Sql(spec.sql);
    widget.worksheet_id = Some(sheet.id.clone());
    Ok(widget)
}

fn check_ident(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(anyhow!("Invalid table name: {}", name));
    }
    Ok(())
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// CSV and XLSX imports intentionally keep source columns as VARCHAR so that
/// mixed-value files do not fail at import time. Measures still need a
/// numeric expression when they are aggregated. DuckDB's TRY_CAST makes
/// numeric text chartable while turning an occasional bad cell into NULL
/// instead of failing the whole visual.
fn measure_value_expr(name: &str) -> String {
    format!("TRY_CAST({} AS DOUBLE)", quote_ident(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{FieldRole, MarksShelf, Shelves};

    fn sheet() -> Worksheet {
        let mut ws = Worksheet::new("Sales by region", "ds1");
        ws.shelves = Shelves {
            columns: vec![crate::models::ShelfField::new(
                "region",
                FieldRole::Dimension,
                true,
            )],
            rows: vec![crate::models::ShelfField::new(
                "amount",
                FieldRole::Measure,
                false,
            )],
            ..Default::default()
        };
        ws.marks = MarksShelf::default();
        ws
    }

    #[test]
    fn compiles_grouped_sql() {
        let spec = compile_worksheet(&sheet(), "t_data").unwrap();
        assert_eq!(spec.chart_type, ChartType::Bar);
        assert!(spec
            .sql
            .contains("SELECT \"region\", SUM(TRY_CAST(\"amount\" AS DOUBLE)) AS \"SUM_amount\""));
        assert!(spec.sql.contains("GROUP BY \"region\""));
        assert!(spec.sql.ends_with("LIMIT 5000"));
    }

    #[test]
    fn compiles_filter_and_detail() {
        let mut ws = sheet();
        ws.shelves.filters.push(crate::models::FilterSpec {
            field: "amount".to_string(),
            op: ">".to_string(),
            value: "100".to_string(),
            ..Default::default()
        });
        let spec = compile_worksheet(&ws, "t_data").unwrap();
        assert!(spec.sql.contains("WHERE \"amount\" > '100'"));
    }

    #[test]
    fn continuous_column_is_grouped_when_aggregating() {
        // A continuous dimension on Columns with a measure on Rows must
        // appear in GROUP BY; otherwise DuckDB rejects the SQL with a binder
        // error ("column must appear in GROUP BY clause").
        let mut ws = sheet();
        ws.shelves.columns[0].discrete = false;
        let spec = compile_worksheet(&ws, "t_data").unwrap();
        assert!(
            spec.sql.contains("GROUP BY \"region\""),
            "continuous column must be grouped: {}",
            spec.sql
        );
        assert!(spec.sql.contains("ORDER BY \"region\" ASC"));
    }

    #[test]
    fn bridge_widget_keeps_stable_worksheet_id() {
        let ws = sheet();
        let id = ws.id.clone();
        let a = worksheet_to_widget(&ws, "t_data").unwrap();
        let b = worksheet_to_widget(&ws, "t_data").unwrap();
        assert_eq!(a.id, id);
        assert_eq!(b.id, id);
        assert_eq!(a.worksheet_id.as_deref(), Some(id.as_str()));
    }
}

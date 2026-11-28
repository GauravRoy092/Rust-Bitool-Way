//! Embedded, file-backed analytical engine. Data survives restarts because the
//! DuckDB database lives in `data/analytics.duckdb`. All queries run locally.

use anyhow::{anyhow, bail, Context, Result};
use duckdb::Connection;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::analytics;
use crate::models::{
    AnalyticsResult, ChartType, ColumnDef, ColumnType, Filter, QueryResult, Widget,
};

const ALLOWED_AGGS: [&str; 6] = ["SUM", "AVG", "COUNT", "MIN", "MAX", "MEDIAN"];

#[derive(Clone)]
pub struct QueryEngine {
    conn: Arc<Mutex<Connection>>,
}

impl QueryEngine {
    pub fn new(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open DuckDB at {}", db_path.display()))?;
        conn.execute_batch("PRAGMA threads=2;")?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Register a local file as a table and return (row_count, columns).
    pub fn register_file(&self, table_name: &str, file_path: &Path) -> Result<(i64, Vec<String>)> {
        check_ident(table_name)?;

        let conn = self.conn.lock().unwrap();
        let path = file_path
            .to_str()
            .context("File path is not valid UTF-8")?
            .replace('\'', "''");

        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let reader = match ext.as_str() {
            "csv" | "txt" => format!("read_csv_auto('{}', header=true)", path),
            // DuckDB does NOT treat backslash as an escape in standard string
            // literals, so '\\t' is the two-character string "\" + "t".
            // E'\\t' is the proper tab escape.
            "tsv" => format!(
                "read_csv_auto('{}', header=true, delim=E'\\t')",
                path
            ),
            "parquet" => format!("read_parquet('{}')", path),
            "json" | "ndjson" | "jsonl" => format!("read_json_auto('{}')", path),
            other => return Err(anyhow!("Unsupported file type: .{}", other)),
        };

        conn.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {} AS SELECT * FROM {}",
            table_name, reader
        ))
        .with_context(|| format!("Failed to load {} into DuckDB", file_path.display()))?;

        self.table_info(&conn, table_name)
    }

    /// Create a table from already-parsed rows (used for XLSX via calamine).
    /// Uses bulk INSERT with string-quoted values instead of per-row prepared
    /// statement calls with dynamic `&dyn ToSql` trait objects. The latter
    /// caused segfaults in DuckDB's C library when reading through mixed
    /// vtable pointers on long XLSX imports.
    pub fn register_rows(
        &self,
        table_name: &str,
        headers: &[String],
        rows: &[Vec<String>],
    ) -> Result<(i64, Vec<String>)> {
        check_ident(table_name)?;
        let conn = self.conn.lock().unwrap();

        if headers.is_empty() {
            bail!("The spreadsheet has no header columns");
        }
        // Spreadsheet headers may be blank or duplicated. Give every source
        // column a unique, stable identifier before building the SQL schema.
        let mut seen = std::collections::HashSet::new();
        let cols: Vec<String> = headers
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let base = if h.trim().is_empty() {
                    format!("col_{}", i + 1)
                } else {
                    h.trim().to_string()
                };
                let mut name = base.clone();
                let mut suffix = 2;
                while !seen.insert(name.to_ascii_lowercase()) {
                    name = format!("{}_{}", base, suffix);
                    suffix += 1;
                }
                quote_ident(&name)
            })
            .collect();

        let create = format!(
            "CREATE OR REPLACE TABLE {} ({})",
            table_name,
            cols.iter()
                .map(|c| format!("{} VARCHAR", c))
                .collect::<Vec<_>>()
                .join(", ")
        );
        conn.execute_batch(&create)?;

        // Bulk INSERT: build one VALUES clause per batch of rows, escaping
        // single quotes. No dynamic trait objects → no C FFI vtable confusion.
        const BATCH_SIZE: usize = 500;
        for chunk in rows.chunks(BATCH_SIZE) {
            let mut values_sql: Vec<String> = Vec::with_capacity(chunk.len());
            for row in chunk {
                let row_vals: Vec<String> = (0..cols.len())
                    .map(|i| {
                        let val = row.get(i).map_or("", |v| v.as_str());
                        let escaped = val.replace('\'', "''");
                        format!("'{}'", escaped)
                    })
                    .collect();
                values_sql.push(format!("({})", row_vals.join(", ")));
            }
            let insert_sql = format!(
                "INSERT INTO {} VALUES {}",
                table_name,
                values_sql.join(", ")
            );
            conn.execute_batch(&insert_sql)?;
        }

        self.table_info(&conn, table_name)
    }

    pub fn drop_table(&self, table_name: &str) -> Result<()> {
        check_ident(table_name)?;
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", table_name))?;
        Ok(())
    }

    fn table_info(&self, conn: &Connection, table_name: &str) -> Result<(i64, Vec<String>)> {
        let row_count: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM {}", table_name),
            [],
            |row| row.get(0),
        )?;

        let mut stmt = conn.prepare(&format!("DESCRIBE {}", table_name))?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok((row_count, columns))
    }

    /// Column names, inferred types and a sample value for the Data tab.
    pub fn column_defs(&self, table_name: &str) -> Result<Vec<ColumnDef>> {
        check_ident(table_name)?;
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("DESCRIBE {}", table_name))?;
        let described: Vec<(String, String)> = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut defs = Vec::with_capacity(described.len());
        for (name, dtype) in described {
            let sample = conn
                .query_row(
                    &format!(
                        "SELECT CAST(\"{}\" AS VARCHAR) FROM {} WHERE \"{}\" IS NOT NULL LIMIT 1",
                        name.replace('"', "\"\""),
                        table_name,
                        name.replace('"', "\"\"")
                    ),
                    [],
                    |row| row.get::<_, String>(0),
                )
                .unwrap_or_default();
            let inferred = ColumnType::from_sql_type(&dtype);
            defs.push(ColumnDef {
                dtype: inferred,
                name,
                sample,
            });
        }
        Ok(defs)
    }

    /// Run arbitrary read-only SQL.
    pub fn execute_sql(&self, sql: &str, limit: usize) -> Result<QueryResult> {
        validate_read_only(sql)?;
        let started = Instant::now();
        let conn = self.conn.lock().unwrap();
        self.run_sql(&conn, sql, limit, started)
    }

    /// Execute a visual: generate SQL from its encoding (or use its SQL mode),
    /// then compute the configured analytics on the result.
    pub fn execute_widget(
        &self,
        table_name: &str,
        widget: &Widget,
    ) -> Result<(QueryResult, AnalyticsResult, Vec<String>)> {
        let (sql, aliases) = if let Some(sql) = widget.sql() {
            (sql, widget_y_aliases(widget))
        } else {
            widget_sql(table_name, widget)?
        };
        let limit = widget
            .transform
            .top_n
            .unwrap_or(widget.limit.max(1) as usize)
            .clamp(1, 100_000);
        let result = self.execute_sql(&sql, limit)?;
        let analytics_result = analytics::compute(&result, &widget.analytics, &aliases);
        Ok((result, analytics_result, aliases))
    }

    #[allow(dead_code)]
    pub fn execute_query(
        &self,
        table_name: &str,
        dimensions: &[String],
        metrics: &[crate::models::Metric],
        filters: &[Filter],
        limit: i64,
    ) -> Result<QueryResult> {
        let mut widget = Widget::new(table_name.to_string(), dimensions);
        widget.encoding.x = dimensions.to_vec();
        widget.encoding.y = metrics
            .iter()
            .map(|m| crate::models::Measure {
                field: m.field.clone(),
                agg: m.agg.clone(),
                alias: m.alias.clone(),
            })
            .collect();
        widget.encoding.filters = filters.to_vec();
        widget.limit = limit;
        let (sql, _) = widget_sql(table_name, &widget)?;
        self.execute_sql(&sql, limit.max(1) as usize)
    }

    fn run_sql(
        &self,
        conn: &Connection,
        sql: &str,
        limit: usize,
        started: Instant,
    ) -> Result<QueryResult> {
        let mut stmt = conn.prepare(sql)?;
        let col_count = stmt.column_count();

        let mut rows = Vec::new();
        {
            let mut mapped = stmt.query_map([], |row| {
                let mut values = Vec::with_capacity(col_count);
                for i in 0..col_count {
                    values.push(read_value(row, i));
                }
                Ok(values)
            })?;

            for row in mapped.by_ref() {
                rows.push(row?);
                if rows.len() >= limit {
                    break;
                }
            }
        }
        let column_names: Vec<String> = stmt.column_names();

        Ok(QueryResult {
            columns: column_names,
            rows,
            execution_time_ms: started.elapsed().as_millis() as u64,
        })
    }
}

fn widget_y_aliases(widget: &Widget) -> Vec<String> {
    widget
        .encoding
        .y
        .iter()
        .map(|m| {
            m.alias.clone().unwrap_or_else(|| {
                if m.agg.eq_ignore_ascii_case("NONE") {
                    m.field.clone()
                } else {
                    format!("{}_{}", m.agg, m.field)
                }
            })
        })
        .collect()
}

/// Build a read-only SQL statement from a visual's field encoding.
pub fn widget_sql(table_name: &str, widget: &Widget) -> Result<(String, Vec<String>)> {
    check_ident(table_name)?;
    let enc = &widget.encoding;
    let mut select: Vec<String> = Vec::new();
    let mut group: Vec<String> = Vec::new();
    let mut aliases: Vec<String> = Vec::new();
    let mut has_agg = false;

    for column in &enc.x {
        if column.trim().is_empty() {
            continue;
        }
        match widget.transform.renames.get(column) {
            Some(alias) if !alias.trim().is_empty() => {
                select.push(format!(
                    "{} AS \"{}\"",
                    quote_ident(column),
                    alias.replace('"', "\"\"")
                ));
            }
            _ => select.push(quote_ident(column)),
        }
        group.push(quote_ident(column));
    }

    let raw_mode = matches!(widget.kind, ChartType::Scatter);
    for measure in &enc.y {
        if measure.field.trim().is_empty() {
            continue;
        }
        let agg = measure.agg.to_ascii_uppercase();
        let alias = measure.alias.clone().unwrap_or_else(|| {
            if agg == "NONE" {
                measure.field.clone()
            } else {
                format!("{}_{}", agg, measure.field)
            }
        });
        if raw_mode || agg == "NONE" {
            select.push(quote_ident(&measure.field));
        } else {
            if !ALLOWED_AGGS.contains(&agg.as_str()) {
                bail!("Unsupported aggregation: {}", measure.agg);
            }
            select.push(format!(
                "{}({}) AS \"{}\"",
                agg,
                quote_ident(&measure.field),
                alias.replace('"', "\"\"")
            ));
            has_agg = true;
        }
        aliases.push(alias);
    }

    for column in &enc.color {
        if column.trim().is_empty() {
            continue;
        }
        select.push(quote_ident(column));
        group.push(quote_ident(column));
    }
    for column in &enc.tooltip {
        if column.trim().is_empty() {
            continue;
        }
        select.push(quote_ident(column));
        group.push(quote_ident(column));
    }
    for column in &enc.size {
        if column.trim().is_empty() {
            continue;
        }
        select.push(quote_ident(column));
        group.push(quote_ident(column));
    }

    if select.is_empty() {
        select.push("*".to_string());
    }

    let mut sql = format!("SELECT {} FROM {}", select.join(", "), table_name);

    let mut where_parts: Vec<String> = Vec::new();
    for filter in enc.filters.iter().chain(widget.transform.row_filters.iter()) {
        if filter.field.trim().is_empty() {
            continue;
        }
        where_parts.push(filter_sql(filter)?);
    }
    if !where_parts.is_empty() {
        sql.push_str(&format!(" WHERE {}", where_parts.join(" AND ")));
    }

    if has_agg && !group.is_empty() {
        sql.push_str(&format!(" GROUP BY {}", group.join(", ")));
    }

    if let Some(sort) = &widget.transform.sort {
        if !sort.field.trim().is_empty() {
            let direction = if sort.ascending { "ASC" } else { "DESC" };
            sql.push_str(&format!(" ORDER BY {} {}", quote_ident(&sort.field), direction));
        }
    }

    let limit = widget
        .transform
        .top_n
        .unwrap_or(widget.limit.max(1) as usize)
        .clamp(1, 100_000);
    sql.push_str(&format!(" LIMIT {}", limit));

    Ok((sql, aliases))
}

fn filter_sql(filter: &Filter) -> Result<String> {
    let op = filter.op.to_ascii_uppercase();
    let allowed = ["=", "!=", ">", "<", ">=", "<=", "<>", "LIKE", "NOT LIKE"];
    if !allowed.contains(&op.as_str()) {
        bail!("Unsupported filter operator: {}", filter.op);
    }
    let value = filter.value.replace('\'', "''");
    Ok(format!(
        "{} {} '{}'",
        quote_ident(&filter.field),
        op,
        value
    ))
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

fn read_value(row: &duckdb::Row<'_>, index: usize) -> Value {
    // Inspect the *actual* ValueRef variant instead of probing with
    // row.get::<Option<i64>>() first. The latter performs permissive casts
    // that truncated doubles (10.5 -> 10), turned DATEs into raw day counts,
    // and rounded DECIMALs — silently corrupting every query result.
    use duckdb::types::{TimeUnit, ValueRef};
    let Ok(vref) = row.get_ref(index) else {
        return Value::Null;
    };
    match vref {
        ValueRef::Null => Value::Null,
        ValueRef::Boolean(b) => json!(b),
        ValueRef::TinyInt(i) => json!(i),
        ValueRef::SmallInt(i) => json!(i),
        ValueRef::Int(i) => json!(i),
        ValueRef::BigInt(i) => json!(i),
        ValueRef::HugeInt(i) => json!(i),
        ValueRef::UHugeInt(i) => json!(i),
        ValueRef::UTinyInt(i) => json!(i),
        ValueRef::USmallInt(i) => json!(i),
        ValueRef::UInt(i) => json!(i),
        ValueRef::UBigInt(i) => json!(i),
        ValueRef::Float(f) => json!(f as f64),
        ValueRef::Double(f) => json!(f),
        ValueRef::Decimal(d) => {
            // Render the decimal exactly using its scale (no float truncation).
            json!(d.to_string())
        }
        ValueRef::Timestamp(unit, raw) => {
            let micros = match unit {
                TimeUnit::Second => raw.saturating_mul(1_000_000),
                TimeUnit::Millisecond => raw.saturating_mul(1_000),
                TimeUnit::Microsecond => raw,
                TimeUnit::Nanosecond => raw / 1_000,
            };
            match chrono::DateTime::from_timestamp_micros(micros) {
                Some(dt) => json!(dt.format("%Y-%m-%d %H:%M:%S").to_string()),
                None => json!(raw),
            }
        }
        ValueRef::Date32(days) => {
            match chrono::DateTime::from_timestamp(days as i64 * 86_400, 0) {
                Some(dt) => json!(dt.format("%Y-%m-%d").to_string()),
                None => json!(days),
            }
        }
        ValueRef::Time64(unit, raw) => {
            let micros = match unit {
                TimeUnit::Second => raw.saturating_mul(1_000_000),
                TimeUnit::Millisecond => raw.saturating_mul(1_000),
                TimeUnit::Microsecond => raw,
                TimeUnit::Nanosecond => raw / 1_000,
            };
            let (secs, sub) = (micros / 1_000_000, micros % 1_000_000);
            match chrono::DateTime::from_timestamp(secs, (sub * 1_000) as u32) {
                Some(dt) => json!(dt.format("%H:%M:%S").to_string()),
                None => json!(raw),
            }
        }
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) | ValueRef::Geometry(bytes) => {
            match std::str::from_utf8(bytes) {
                Ok(s) => json!(s),
                Err(_) => json!(bytes),
            }
        }
        // Fallback for nested types (lists, structs, maps, enums, intervals):
        // use the Debug representation so no data is silently lost.
        other => json!(format!("{:?}", other)),
    }
}

/// Reject writes and multi-statement SQL for the SQL editor.
fn validate_read_only(sql: &str) -> Result<()> {
    let cleaned = strip_sql_noise(sql);
    let trimmed = cleaned.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        return Err(anyhow!("Empty SQL statement"));
    }
    if trimmed.contains(';') {
        return Err(anyhow!("Only one SQL statement is allowed at a time"));
    }

    let first = trimmed
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let allowed = ["SELECT", "WITH", "DESCRIBE", "DESC", "SHOW", "EXPLAIN", "VALUES"];
    if !allowed.contains(&first.as_str()) {
        return Err(anyhow!(
            "Only read-only queries are allowed (SELECT, WITH, DESCRIBE, SHOW, EXPLAIN, VALUES)"
        ));
    }

    let dangerous = [
        "INSERT", "UPDATE", "DELETE", "DROP", "CREATE", "ALTER", "TRUNCATE", "COPY", "ATTACH",
        "DETACH", "INSTALL", "LOAD", "REPLACE", "EXPORT", "IMPORT", "CALL", "VACUUM",
        "CHECKPOINT", "RESET",
    ];
    for word in cleaned.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        let word = word.to_ascii_uppercase();
        if dangerous.contains(&word.as_str()) {
            return Err(anyhow!("Disallowed SQL keyword: {}", word));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ChartType, Encoding, Measure, WidgetFormat};

    fn widget() -> Widget {
        let mut encoding = Encoding::default();
        encoding.x = vec!["region".to_string()];
        encoding.y = vec![Measure::new("amount")];
        encoding.filters = vec![Filter {
            field: "amount".to_string(),
            op: ">".to_string(),
            value: "100".to_string(),
        }];
        Widget {
            id: "w1".to_string(),
            title: "Sales by region".to_string(),
            kind: ChartType::Bar,
            dataset_id: "ds1".to_string(),
            dimensions: Vec::new(),
            metrics: Vec::new(),
            filters: Vec::new(),
            limit: 500,
            encoding,
            format: WidgetFormat::default(),
            analytics: Default::default(),
            transform: Default::default(),
            layout: Default::default(),
            query_mode: Default::default(),
            worksheet_id: None,
        }
    }

    #[test]
    fn generates_grouped_sql() {
        let (sql, aliases) = widget_sql("t_data", &widget()).unwrap();
        assert!(sql.contains("SELECT \"region\", SUM(\"amount\") AS \"SUM_amount\""));
        assert!(sql.contains("WHERE \"amount\" > '100'"));
        assert!(sql.contains("GROUP BY \"region\""));
        assert!(sql.ends_with("LIMIT 500"));
        assert_eq!(aliases, vec!["SUM_amount".to_string()]);
    }

    #[test]
    fn rejects_unsafe_filter_ops() {
        let mut w = widget();
        w.encoding.filters[0].op = "DROP".to_string();
        assert!(widget_sql("t_data", &w).is_err());
    }

    #[test]
    fn sql_lab_rejects_mutating_pragmas() {
        assert!(validate_read_only("PRAGMA threads=8").is_err());
        assert!(validate_read_only("SELECT 1").is_ok());
    }

    #[test]
    fn sql_lab_rejects_hidden_multi_statements() {
        // Regression: E'...' and $$...$$ strings used to fool the sanitizer,
        // letting a second statement slip past validation.
        assert!(validate_read_only("SELECT E'a\\''; DROP TABLE t; --").is_err());
        assert!(validate_read_only("SELECT $$it's$$; DROP TABLE t; --").is_err());
        // Quoted identifiers containing keywords must not be rejected.
        assert!(validate_read_only("SELECT \"create\" FROM t").is_ok());
    }

    #[test]
    fn csv_import_infers_numeric_and_date_columns() {
        let root = std::env::temp_dir().join(format!("bitool-csv-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("typed.csv");
        std::fs::write(&file, "region,amount,ordered_at\nEast,10.5,2026-01-02\nWest,7,2026-01-03\n").unwrap();
        let engine = QueryEngine::new(&root.join("test.duckdb")).unwrap();
        engine.register_file("t_typed", &file).unwrap();
        let defs = engine.column_defs("t_typed").unwrap();
        assert_eq!(defs.iter().find(|c| c.name == "amount").unwrap().dtype, ColumnType::Number);
        assert_eq!(defs.iter().find(|c| c.name == "ordered_at").unwrap().dtype, ColumnType::Date);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn spreadsheet_headers_are_unique_and_empty_headers_get_names() {
        let path = std::env::temp_dir().join(format!("bitool-xlsx-rows-{}.duckdb", uuid::Uuid::new_v4()));
        let engine = QueryEngine::new(&path).unwrap();
        let (_, columns) = engine.register_rows(
            "t_headers",
            &["Name".into(), "name".into(), "".into()],
            &[vec!["a".into(), "b".into(), "c".into()]],
        ).unwrap();
        assert_eq!(columns, vec!["Name", "name_2", "col_3"]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn register_rows_handles_empty_dataset() {
        let path = std::env::temp_dir().join(format!(
            "bitool-empty-rows-{}.duckdb",
            uuid::Uuid::new_v4()
        ));
        let engine = QueryEngine::new(&path).unwrap();
        let (count, columns) = engine
            .register_rows("t_empty", &["a".into(), "b".into()], &[])
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(columns, vec!["a", "b"]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn query_results_preserve_decimals_and_dates() {
        // Regression: read_value() probed i64 first, which truncated doubles
        // (10.5 -> 10), converted DATEs to raw day counts, and rounded
        // DECIMALs. Verify actual ValueRef-based decoding keeps them intact.
        let path = std::env::temp_dir().join(format!(
            "bitool-read-value-{}.duckdb",
            uuid::Uuid::new_v4()
        ));
        let engine = QueryEngine::new(&path).unwrap();
        let result = engine
            .execute_sql(
                "SELECT 10.5 AS price, DATE '2026-01-02' AS d, 3.14159::DECIMAL(8,5) AS pi",
                10,
            )
            .unwrap();
        assert_eq!(result.rows.len(), 1);
        let row = &result.rows[0];
        assert_eq!(QueryResult::number(row, 0), 10.5, "double was truncated");
        assert_eq!(row[1], json!("2026-01-02"), "date became a day count");
        // DECIMAL is rendered exactly as text (preserves all digits).
        assert_eq!(row[2], json!("3.14159"), "decimal lost precision");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn register_rows_escapes_quotes_and_special_characters() {
        let path = std::env::temp_dir().join(format!(
            "bitool-escape-test-{}.duckdb",
            uuid::Uuid::new_v4()
        ));
        let engine = QueryEngine::new(&path).unwrap();
        engine
            .register_rows(
                "t_escape",
                &["name".into(), "note".into()],
                &[
                    vec!["O'Brien".into(), "line1\nline2".into()],
                    vec!["say \"hi\"".into(), "it's fine".into()],
                ],
            )
            .unwrap();
        let result = engine
            .execute_sql("SELECT name, note FROM t_escape ORDER BY name", 100)
            .unwrap();
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0][0], json!("O'Brien"));
        assert_eq!(result.rows[0][1], json!("line1\nline2"));
        assert_eq!(result.rows[1][0], json!("say \"hi\""));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn register_rows_handles_multiple_batches() {
        let path = std::env::temp_dir().join(format!(
            "bitool-batch-test-{}.duckdb",
            uuid::Uuid::new_v4()
        ));
        let engine = QueryEngine::new(&path).unwrap();
        let rows: Vec<Vec<String>> = (0..1203)
            .map(|i| vec![format!("row{}", i), i.to_string()])
            .collect();
        let (count, _) = engine
            .register_rows("t_batch", &["label".into(), "n".into()], &rows)
            .unwrap();
        assert_eq!(count, 1203);
        let result = engine
            .execute_sql("SELECT COUNT(*) AS c FROM t_batch", 100)
            .unwrap();
        assert_eq!(QueryResult::number(&result.rows[0], 0), 1203.0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn widget_sql_escapes_filter_values() {
        let mut w = widget();
        w.encoding.filters[0].value = "100' OR '1'='1".to_string();
        let (sql, _) = widget_sql("t_data", &w).unwrap();
        assert!(sql.contains("'100'' OR ''1''=''1'"));
    }

    #[test]
    fn worksheet_measure_can_aggregate_imported_text_numbers() {
        let path = std::env::temp_dir().join(format!(
            "bitool-engine-test-{}.duckdb",
            uuid::Uuid::new_v4()
        ));
        let engine = QueryEngine::new(&path).unwrap();
        engine
            .register_rows(
                "t_text_numbers",
                &["region".to_string(), "amount".to_string()],
                &[
                    vec!["East".to_string(), "10.5".to_string()],
                    vec!["East".to_string(), "2.5".to_string()],
                    vec!["West".to_string(), "7".to_string()],
                ],
            )
            .unwrap();

        let mut sheet = crate::models::Worksheet::new("Sales", "ds1");
        sheet.shelves.columns = vec![crate::models::ShelfField::new(
            "region",
            crate::models::FieldRole::Dimension,
            true,
        )];
        sheet.shelves.rows = vec![crate::models::ShelfField::new(
            "amount",
            crate::models::FieldRole::Measure,
            false,
        )];
        let visual = crate::spec::worksheet_to_widget(&sheet, "t_text_numbers").unwrap();
        let (result, _, _) = engine.execute_widget("t_text_numbers", &visual).unwrap();

        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.columns.len(), 2);
        assert_eq!(QueryResult::number(&result.rows[0], 1), 13.0);
        let _ = std::fs::remove_file(path);
    }
}

fn strip_sql_noise(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    // quote: '\'' (standard), '"' (identifier), 'e' (E'...' escape string),
    // or 'd' ($$ dollar-quoted string).
    let mut quote: Option<char> = None;
    let mut dollar_tag = String::new();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            match q {
                'd' => {
                    // Dollar-quoted string: consume until the matching tag.
                    if c == '$' {
                        let mut tag = String::new();
                        while let Some(&n) = chars.peek() {
                            if n == '$' {
                                chars.next();
                                break;
                            }
                            tag.push(n);
                            chars.next();
                        }
                        if tag == dollar_tag {
                            quote = None;
                        }
                    }
                }
                'e' => {
                    // E'...' strings allow backslash escapes (\' does not end it).
                    if c == '\\' {
                        chars.next();
                    } else if c == '\'' {
                        quote = None;
                    }
                }
                _ => {
                    // Standard string or quoted identifier. Doubling escapes.
                    if c == q {
                        if chars.peek() == Some(&q) {
                            chars.next();
                        } else {
                            quote = None;
                        }
                    }
                }
            }
            out.push(' ');
            continue;
        }
        match c {
            '\'' => {
                quote = Some('\'');
                out.push(' ');
            }
            '"' => {
                quote = Some('"');
                out.push(' ');
            }
            // E'...' escape string literal.
            'e' | 'E' if chars.peek() == Some(&'\'') => {
                chars.next();
                quote = Some('e');
                out.push(' ');
                out.push(' ');
            }
            // $$...$$ dollar-quoted string literal.
            '$' if chars.peek() == Some(&'$') => {
                chars.next();
                dollar_tag.clear();
                quote = Some('d');
                out.push(' ');
                out.push(' ');
            }
            '-' if chars.peek() == Some(&'-') => {
                chars.next();
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
                out.push(' ');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = '\0';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

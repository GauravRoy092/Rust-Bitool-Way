use anyhow::{Context, Result};
use calamine::{open_workbook_auto, Data, Reader};
use std::path::Path;

/// Read the first worksheet of a spreadsheet into raw string rows.
/// The first non-empty row is treated as the header row.
/// Uses the auto-detecting opener so both .xlsx and legacy .xls work.
pub fn read_xlsx(path: &Path) -> Result<(String, Vec<Vec<String>>)> {
    let mut workbook =
        open_workbook_auto(path).with_context(|| format!("Cannot open workbook {}", path.display()))?;

    let names: Vec<String> = workbook.sheet_names();
    let sheet_name = names
        .first()
        .cloned()
        .unwrap_or_else(|| "Sheet1".to_string());

    let range = workbook
        .worksheet_range(&sheet_name)
        .with_context(|| format!("Cannot read sheet '{}'", sheet_name))?;

    let mut rows: Vec<Vec<String>> = Vec::new();
    for row in range.rows() {
        let values: Vec<String> = row.iter().map(cell_to_string).collect();
        // Skip completely empty rows.
        if values.iter().all(|v| v.trim().is_empty()) {
            continue;
        }
        rows.push(values);
    }

    if rows.is_empty() {
        anyhow::bail!("The worksheet '{}' is empty", sheet_name);
    }

    // Normalize every row to the widest row, not the header's width. Using
    // the header width silently truncated data rows that had extra cells.
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
    for row in rows.iter_mut() {
        row.resize(width, String::new());
    }

    Ok((sheet_name, rows))
}

fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::String(s) => s.clone(),
        Data::Float(f) => format_number(*f),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        // Excel stores dates as serial numbers; convert to ISO so the column
        // is recognized as a Date and renders on a proper date axis.
        Data::DateTime(d) => d
            .as_datetime()
            .map(|dt| {
                if dt.time() == chrono::NaiveTime::MIN {
                    dt.format("%Y-%m-%d").to_string()
                } else {
                    dt.format("%Y-%m-%d %H:%M:%S").to_string()
                }
            })
            .unwrap_or_else(|| format_number(d.as_f64())),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => e.to_string(),
        Data::Empty => String::new(),
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}

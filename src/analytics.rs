//! Analytics computed locally in Rust from an already-executed query result.
//!
//! Everything here runs in the same process as DuckDB — no sidecar, no network.
//! Results are small (a few lines and one color per row), so we keep them as
//! plain data and let the chart layer draw them.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AnalyticsConfig, QueryResult, RefKind, RefLineConfig, TrendConfig};
    use serde_json::json;

    fn result() -> QueryResult {
        QueryResult {
            columns: vec!["region".to_string(), "SUM_amount".to_string()],
            rows: vec![
                vec![json!("West"), json!(100.0)],
                vec![json!("East"), json!(200.0)],
                vec![json!("North"), json!(300.0)],
                vec![json!("South"), json!(400.0)],
            ],
            execution_time_ms: 1,
        }
    }

    #[test]
    fn computes_reference_lines() {
        let mut cfg = AnalyticsConfig::default();
        cfg.ref_lines.push(RefLineConfig {
            kind: RefKind::Average,
            value: 0.0,
            label: String::new(),
            color: "#ff0000".to_string(),
        });
        let out = compute(&result(), &cfg, &["SUM_amount".to_string()]);
        assert_eq!(out.ref_lines.len(), 1);
        assert!((out.ref_lines[0].value - 250.0).abs() < 1e-9);
        assert!(out.ref_lines[0].label.contains("Average"));
    }

    #[test]
    fn computes_linear_trend() {
        let mut cfg = AnalyticsConfig::default();
        cfg.trend = Some(TrendConfig::default());
        let out = compute(&result(), &cfg, &["SUM_amount".to_string()]);
        let trend = out.trend.expect("trend should be fitted");
        assert!(trend.points.0.len() >= 2);
        assert!((trend.r2 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn applies_conditional_colors() {
        let mut cfg = AnalyticsConfig::default();
        cfg.conditional.push(crate::models::CondRule {
            field: "SUM_amount".to_string(),
            op: CmpOp::Gt,
            value: 250.0,
            color: "#00ff00".to_string(),
        });
        let out = compute(&result(), &cfg, &["SUM_amount".to_string()]);
        let colors: Vec<_> = out
            .row_colors
            .iter()
            .map(|c| c.clone().unwrap_or_default())
            .collect();
        assert_eq!(colors[0], "");
        assert_eq!(colors[3], "#00ff00");
    }
}

use crate::models::{
    AnalyticsConfig, AnalyticsResult, CmpOp, QueryResult, RefKind, RefLineResult, TrendConfig,
    TrendModel, TrendResult,
};

/// Compute all configured analytics for a widget result.
pub fn compute(
    result: &QueryResult,
    cfg: &AnalyticsConfig,
    y_aliases: &[String],
) -> AnalyticsResult {
    let numeric = numeric_columns(result);
    let series_col = pick_series_column(result, &numeric, y_aliases, cfg);

    let values: Vec<(f64, f64)> = match series_col {
        Some(col) => result
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let y = QueryResult::number(row, col);
                if y.is_finite() {
                    Some((i as f64, y))
                } else {
                    None
                }
            })
            .collect(),
        None => Vec::new(),
    };

    let trend = cfg
        .trend
        .as_ref()
        .and_then(|t| fit_trend(&values, t));

    let ref_lines = cfg
        .ref_lines
        .iter()
        .filter_map(|r| {
            let value = match r.kind {
                RefKind::Average => average(&values),
                RefKind::Median => median(&values),
                RefKind::Min => values.iter().map(|(_, y)| *y).fold(f64::INFINITY, f64::min),
                RefKind::Max => {
                    values.iter().map(|(_, y)| *y).fold(f64::NEG_INFINITY, f64::max)
                }
                RefKind::Quantile => quantile(&values, 0.9),
                RefKind::StdDev => {
                    let avg = average(&values);
                    avg + stddev(&values, avg)
                }
                RefKind::Constant => r.value,
            };
            // A constant line is user-defined and must survive even when the
            // result has no numeric series; data-derived lines need data.
            if !value.is_finite() || (values.is_empty() && r.kind != RefKind::Constant) {
                return None;
            }
            let label = if r.label.trim().is_empty() {
                format!("{}: {}", r.kind.label(), format_value(value))
            } else {
                r.label.clone()
            };
            Some(RefLineResult {
                value,
                label,
                color: r.color.clone(),
            })
        })
        .collect();

    let row_colors = (0..result.rows.len())
        .map(|row_index| {
            cfg.conditional.iter().find_map(|rule| {
                let col = if rule.field.is_empty() {
                    series_col
                } else {
                    result.column_index(&rule.field).or(series_col)
                }?;
                let value = QueryResult::number(&result.rows[row_index], col);
                let matched = match rule.op {
                    CmpOp::Gt => value > rule.value,
                    CmpOp::Lt => value < rule.value,
                    CmpOp::Ge => value >= rule.value,
                    CmpOp::Le => value <= rule.value,
                    CmpOp::Eq => (value - rule.value).abs() < 1e-9,
                };
                if matched {
                    Some(rule.color.clone())
                } else {
                    None
                }
            })
        })
        .collect();

    AnalyticsResult {
        trend,
        ref_lines,
        row_colors,
    }
}

fn format_value(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{:.2}", value)
    }
}

/// Column indices whose values are mostly numeric. Column 0 is usually the
/// category / label column, so it is considered last.
fn numeric_columns(result: &QueryResult) -> Vec<usize> {
    let mut out = Vec::new();
    if result.rows.is_empty() {
        return out;
    }
    for col in 0..result.columns.len() {
        let numeric = result
            .rows
            .iter()
            .filter(|row| {
                match row.get(col) {
                    Some(serde_json::Value::Number(_)) => true,
                    Some(serde_json::Value::String(s)) => s.trim().parse::<f64>().is_ok(),
                    _ => false,
                }
            })
            .count();
        if numeric * 2 >= result.rows.len() && numeric > 0 {
            out.push(col);
        }
    }
    out.sort_by_key(|c| if *c == 0 { usize::MAX } else { *c });
    out
}

fn pick_series_column(
    result: &QueryResult,
    numeric: &[usize],
    y_aliases: &[String],
    cfg: &AnalyticsConfig,
) -> Option<usize> {
    if let Some(alias) = y_aliases.get(cfg.trend.as_ref().map(|t| t.series).unwrap_or(0)) {
        if let Some(idx) = result.column_index(alias) {
            return Some(idx);
        }
    }
    numeric.first().copied()
}

fn average(values: &[(f64, f64)]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.iter().map(|(_, y)| y).sum::<f64>() / values.len() as f64
}

fn median(values: &[(f64, f64)]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut ys: Vec<f64> = values.iter().map(|(_, y)| *y).collect();
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = ys.len() / 2;
    if ys.len() % 2 == 0 {
        (ys[mid - 1] + ys[mid]) / 2.0
    } else {
        ys[mid]
    }
}

fn stddev(values: &[(f64, f64)], avg: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let variance = values
        .iter()
        .map(|(_, y)| (y - avg) * (y - avg))
        .sum::<f64>()
        / (values.len() - 1) as f64;
    variance.sqrt()
}

fn quantile(values: &[(f64, f64)], q: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut ys: Vec<f64> = values.iter().map(|(_, y)| *y).collect();
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pos = (q * (ys.len() - 1) as f64).clamp(0.0, (ys.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    ys[lo] + (ys[hi] - ys[lo]) * (pos - lo as f64)
}

/// Fit a trend model using ordinary least squares and return a sampled curve.
fn fit_trend(values: &[(f64, f64)], cfg: &TrendConfig) -> Option<TrendResult> {
    if values.len() < 2 {
        return None;
    }
    let degree = match cfg.model {
        TrendModel::Poly => cfg.degree.clamp(1, 6) as usize,
        _ => 1,
    };

    // Transform for linearisation: (x', y') such that y' = a + b*x'.
    let points: Vec<(f64, f64, f64)> = values
        .iter()
        .filter_map(|(x, y)| {
            let xx = match cfg.model {
                TrendModel::Log | TrendModel::Power => (x + 1.0).max(1e-9).ln(),
                _ => *x,
            };
            let yy = match cfg.model {
                TrendModel::Exp | TrendModel::Power => y.max(1e-9).ln(),
                _ => *y,
            };
            if xx.is_finite() && yy.is_finite() {
                Some((xx, yy, *x))
            } else {
                None
            }
        })
        .collect();
    if points.len() < 2 {
        return None;
    }

    let coeffs = fit_polynomial(&points, degree)?;

    let x_min = points.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
    let x_max = points.iter().map(|p| p.2).fold(f64::NEG_INFINITY, f64::max);
    let steps = if degree > 1 { 40 } else { 2 };
    let mut xs = Vec::with_capacity(steps + 1);
    let mut ys = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let x = x_min + (x_max - x_min) * i as f64 / steps as f64;
        let xt = match cfg.model {
            TrendModel::Log | TrendModel::Power => (x + 1.0).max(1e-9).ln(),
            _ => x,
        };
        let mut y = eval_polynomial(&coeffs, xt);
        y = match cfg.model {
            TrendModel::Exp | TrendModel::Power => y.exp(),
            _ => y,
        };
        if y.is_finite() {
            xs.push(x);
            ys.push(y);
        }
    }
    if xs.len() < 2 {
        return None;
    }

    // R² against the original y values.
    let avg_y = average(values);
    let mut ss_res = 0.0;
    let mut ss_tot = 0.0;
    for (x, y) in values {
        let xt = match cfg.model {
            TrendModel::Log | TrendModel::Power => (x + 1.0).max(1e-9).ln(),
            _ => *x,
        };
        let mut pred = eval_polynomial(&coeffs, xt);
        pred = match cfg.model {
            TrendModel::Exp | TrendModel::Power => pred.exp(),
            _ => pred,
        };
        ss_res += (y - pred) * (y - pred);
        ss_tot += (y - avg_y) * (y - avg_y);
    }
    let r2 = if ss_tot.abs() < 1e-12 {
        1.0
    } else {
        (1.0 - ss_res / ss_tot).clamp(0.0, 1.0)
    };

    let label = if cfg.show_r2 {
        format!("{} trend · R²={:.3}", cfg.model.label(), r2)
    } else {
        format!("{} trend", cfg.model.label())
    };

    Some(TrendResult {
        points: (xs, ys),
        r2,
        label,
    })
}

fn eval_polynomial(coeffs: &[f64], x: f64) -> f64 {
    coeffs
        .iter()
        .rev()
        .fold(0.0, |acc, &c| acc * x + c)
}

fn fit_polynomial(points: &[(f64, f64, f64)], degree: usize) -> Option<Vec<f64>> {
    let terms = degree + 1;
    if points.len() < terms {
        let degree = points.len().saturating_sub(1);
        if degree == 0 {
            return None;
        }
        return fit_polynomial(points, degree);
    }

    let mut normal = vec![vec![0.0; terms]; terms];
    let mut rhs = vec![0.0; terms];
    for (x, y, _) in points {
        let mut powers = vec![1.0; terms];
        for i in 1..terms {
            powers[i] = powers[i - 1] * x;
        }
        for i in 0..terms {
            rhs[i] += powers[i] * y;
            for j in 0..terms {
                normal[i][j] += powers[i] * powers[j];
            }
        }
    }

    // Gaussian elimination with partial pivoting.
    let n = terms;
    let mut aug: Vec<Vec<f64>> = normal
        .iter()
        .zip(rhs.iter())
        .map(|(row, &b)| {
            let mut r = row.clone();
            r.push(b);
            r
        })
        .collect();

    for col in 0..n {
        let mut pivot = col;
        for row in col + 1..n {
            if aug[row][col].abs() > aug[pivot][col].abs() {
                pivot = row;
            }
        }
        if aug[pivot][col].abs() < 1e-12 {
            return None;
        }
        aug.swap(col, pivot);
        let p = aug[col][col];
        for j in col..=n {
            aug[col][j] /= p;
        }
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = aug[row][col];
            if factor.abs() < 1e-12 {
                continue;
            }
            for j in col..=n {
                aug[row][j] -= factor * aug[col][j];
            }
        }
    }

    Some((0..n).map(|i| aug[i][n]).collect())
}


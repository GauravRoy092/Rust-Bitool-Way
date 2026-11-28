//! Native chart rendering. Format settings and computed analytics are applied
//! here so what the user configures in the right pane is what they see.

use eframe::egui;
use egui_plot::{
    Bar, BarChart, Corner, HLine, Legend, Line, LineStyle, Plot, PlotPoints, Points, Polygon,
    Text,
};

use crate::models::{
    AnalyticsResult, ChartType, LabelPosition, LegendPosition, NumberFormat, Widget,
};

use crate::models::QueryResult;

pub fn draw_chart(
    ui: &mut egui::Ui,
    widget: &Widget,
    result: &QueryResult,
    analytics: &AnalyticsResult,
    id: &str,
) {
    if result.rows.is_empty() || result.columns.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(egui::RichText::new("No data").weak().italics());
        });
        return;
    }

    if matches!(
        widget.kind,
        ChartType::Bar | ChartType::Line | ChartType::Area | ChartType::Combo
    ) && widget.encoding.y.is_empty()
    {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new("Add a measure to Rows to draw this chart")
                    .weak()
                    .italics(),
            );
        });
        return;
    }

    let fmt = &widget.format;
    let palette = &fmt.colors;

    if let Some(bg) = &fmt.background {
        if let Some(color) = hex_color(bg) {
            ui.painter().rect_filled(ui.available_rect_before_wrap(), 4.0, color);
        }
    }

    if fmt.title.show && !widget.title.is_empty() {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(&widget.title)
                    .size(fmt.title.font_size)
                    .strong()
                    .color(hex_color(&fmt.title.color).unwrap_or(egui::Color32::WHITE)),
            );
        });
    }

    let mut plot = Plot::new(id).view_aspect(1.9);
    if fmt.x_axis.grid || fmt.y_axis.grid {
        plot = plot.show_grid(true);
    } else {
        plot = plot.show_grid(false);
    }
    if fmt.legend.show {
        let corner = match fmt.legend.position {
            LegendPosition::Bottom => Corner::LeftBottom,
            LegendPosition::Top => Corner::LeftTop,
            LegendPosition::Left | LegendPosition::Right => Corner::RightTop,
        };
        plot = plot.legend(Legend::default().position(corner));
    }

    match widget.kind {
        ChartType::Table => draw_table(ui, result, analytics, widget),
        ChartType::Kpi => draw_kpi(ui, result, fmt.y_axis.format, analytics),
        ChartType::Pie => draw_pie(ui, result, palette, fmt.legend.show),
        ChartType::Scatter => draw_scatter(ui, result, analytics, palette, plot, widget),
        ChartType::Bar => draw_bar(ui, result, analytics, palette, plot, widget),
        ChartType::Line | ChartType::Area => {
            draw_line(ui, result, analytics, palette, plot, widget, false)
        }
        ChartType::Combo => draw_line(ui, result, analytics, palette, plot, widget, true),
    }
}

fn draw_bar(
    ui: &mut egui::Ui,
    result: &QueryResult,
    analytics: &AnalyticsResult,
    palette: &[String],
    plot: Plot,
    widget: &Widget,
) {
    let bar_width = widget.format.plot.bar_width;
    // With a dimension, column 0 is the category and values start at 1.
    // With only a measure, the aggregate itself is column 0.
    let has_category = result.columns.len() > 1;
    let series_count = if has_category {
        result.columns.len() - 1
    } else {
        1
    };
    plot.show(ui, |plot_ui| {
        for series_index in 0..series_count {
            let col = if has_category { series_index + 1 } else { 0 };
            let base_color = hex_color(
                palette
                    .get(series_index % palette.len().max(1))
                    .map(|s| s.as_str())
                    .unwrap_or("#00a3e0"),
            )
            .unwrap_or(egui::Color32::from_rgb(0, 163, 224));
            let bars: Vec<Bar> = result
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let value = QueryResult::number(row, col);
                    let color = analytics
                        .row_colors
                        .get(i)
                        .and_then(|c| c.as_ref())
                        .and_then(|c| hex_color(c))
                        .unwrap_or(base_color);
                    Bar::new(i as f64, value)
                        .name(&result.columns[col])
                        .fill(color)
                        .width(bar_width as f64)
                })
                .collect();
            plot_ui.bar_chart(BarChart::new(bars));
        }
        draw_analytics(plot_ui, analytics, result, &widget.format);
    });
    if has_category {
        draw_category_strip(ui, result);
    }
}

fn draw_line(
    ui: &mut egui::Ui,
    result: &QueryResult,
    analytics: &AnalyticsResult,
    palette: &[String],
    plot: Plot,
    widget: &Widget,
    combo: bool,
) {
    let fmt = &widget.format.plot;
    let has_category = result.columns.len() > 1;
    let series_count = if has_category {
        result.columns.len() - 1
    } else {
        1
    };
    let area = widget.kind == ChartType::Area;

    plot.show(ui, |plot_ui| {
        for series_index in 0..series_count {
            let col = if has_category { series_index + 1 } else { 0 };
            let color = hex_color(
                palette
                    .get(series_index % palette.len().max(1))
                    .map(|s| s.as_str())
                    .unwrap_or("#00a3e0"),
            )
            .unwrap_or(egui::Color32::from_rgb(0, 163, 224));
            let points: Vec<[f64; 2]> = result
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| [i as f64, QueryResult::number(row, col)])
                .collect();

            if combo && series_index == 0 {
                let bars: Vec<Bar> = result
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(i, row)| {
                        Bar::new(i as f64, QueryResult::number(row, col))
                            .name(&result.columns[col])
                            .fill(color)
                    })
                    .collect();
                plot_ui.bar_chart(BarChart::new(bars));
                continue;
            }

            if area {
                let mut polygon_points = Vec::with_capacity(points.len() + 2);
                if let Some(first) = points.first() {
                    polygon_points.push([first[0], 0.0]);
                }
                polygon_points.extend(points.iter().copied());
                if let Some(last) = points.last() {
                    polygon_points.push([last[0], 0.0]);
                }
                plot_ui.polygon(
                    Polygon::new(PlotPoints::new(polygon_points))
                        .fill_color(color.gamma_multiply(0.28))
                        .stroke(egui::Stroke::NONE),
                );
            }

            let mut line = Line::new(PlotPoints::new(points.clone()))
                .name(result.columns[col].clone())
                .width(fmt.line_width)
                .color(color);
            if fmt.interpolation == crate::models::Interpolation::Step {
                // egui_plot has no spline; step is approximated by a dense
                // point list so the line still looks stepped.
                let mut stepped = Vec::with_capacity(points.len() * 2);
                for pair in points.windows(2) {
                    stepped.push(pair[0]);
                    stepped.push([pair[1][0], pair[0][1]]);
                }
                if let Some(last) = points.last() {
                    stepped.push(*last);
                }
                line = Line::new(PlotPoints::new(stepped))
                    .name(result.columns[col].clone())
                    .width(fmt.line_width)
                    .color(color);
            }
            plot_ui.line(line);

            if fmt.markers {
                let points_item = Points::new(PlotPoints::new(points))
                    .name(result.columns[col].clone())
                    .radius(fmt.marker_size)
                    .color(color)
                    .filled(true);
                plot_ui.points(points_item);
            }
        }
        draw_analytics(plot_ui, analytics, result, &widget.format);
    });
    draw_category_strip(ui, result);
}

fn draw_scatter(
    ui: &mut egui::Ui,
    result: &QueryResult,
    analytics: &AnalyticsResult,
    palette: &[String],
    plot: Plot,
    widget: &Widget,
) {
    plot.show(ui, |plot_ui| {
        let color = hex_color(palette.first().map(|s| s.as_str()).unwrap_or("#00a3e0"))
            .unwrap_or(egui::Color32::from_rgb(0, 163, 224));
        let points: Vec<[f64; 2]> = result
            .rows
            .iter()
            .map(|row| {
                (
                    QueryResult::number(row, 0),
                    QueryResult::number(row, 1.min(result.columns.len() - 1)),
                )
            })
            .map(|(x, y)| [x, y])
            .collect();
        let mut item = Points::new(PlotPoints::new(points))
            .name(
                result
                    .columns
                    .get(1)
                    .cloned()
                    .unwrap_or_else(|| "value".to_string()),
            )
            .radius(4.0_f32)
            .filled(true);
        if let Some(first) = analytics.row_colors.first() {
            if let Some(c) = first {
                if let Some(color) = hex_color(c) {
                    item = item.color(color);
                }
            }
        }
        plot_ui.points(item.color(color));
        draw_analytics(plot_ui, analytics, result, &widget.format);
    });
}

fn draw_analytics(
    plot_ui: &mut egui_plot::PlotUi,
    analytics: &AnalyticsResult,
    result: &QueryResult,
    format: &crate::models::WidgetFormat,
) {
    if let Some(trend) = &analytics.trend {
        let points: Vec<[f64; 2]> = trend
            .points
            .0
            .iter()
            .zip(trend.points.1.iter())
            .map(|(x, y)| [*x, *y])
            .collect();
        plot_ui.line(
            Line::new(PlotPoints::new(points))
                .name(&trend.label)
                .width(2.0_f32)
                .color(egui::Color32::from_rgb(255, 107, 107))
                .style(LineStyle::Dashed { length: 6.0 }),
        );
    }
    for line in &analytics.ref_lines {
        plot_ui.hline(
            HLine::new(line.value)
                .name(&line.label)
                .width(1.5_f32)
                .color(hex_color(&line.color).unwrap_or(egui::Color32::RED))
                .style(LineStyle::Dashed { length: 5.0 }),
        );
    }

    let labels = &format.data_labels;
    if labels.show && result.rows.len() <= 80 {
        let bounds = plot_ui.plot_bounds();
        let span = (bounds.max()[1] - bounds.min()[1]).abs().max(1.0);
        let dy = span * 0.018;
        let color = hex_color(&labels.color).unwrap_or(egui::Color32::WHITE);
        let end = result.columns.len().min(4);
        let start = if end > 1 { 1 } else { 0 };
        for col in start..end {
            for (i, row) in result.rows.iter().enumerate() {
                let value = QueryResult::number(row, col);
                let (y, anchor) = match labels.position {
                    LabelPosition::Outside => (value + dy, egui::Align2::CENTER_BOTTOM),
                    LabelPosition::Above => (value + dy, egui::Align2::CENTER_BOTTOM),
                    LabelPosition::Inside => (value - dy, egui::Align2::CENTER_TOP),
                    LabelPosition::Below => (value - dy, egui::Align2::CENTER_TOP),
                    LabelPosition::Center => (value, egui::Align2::CENTER_CENTER),
                };
                let text = labels.format.format(value);
                plot_ui.text(
                    Text::new(egui_plot::PlotPoint::new(i as f64, y), text)
                        .color(color)
                        .anchor(anchor)
                        .allow_hover(false),
                );
            }
        }
    }
}

fn draw_category_strip(ui: &mut egui::Ui, result: &QueryResult) {
    if result.rows.len() > 40 {
        return;
    }
    egui::ScrollArea::horizontal().id_salt("category_strip").show(ui, |ui| {
        ui.horizontal(|ui| {
            for row in &result.rows {
                ui.label(egui::RichText::new(QueryResult::cell(row, 0)).small().weak());
            }
        });
    });
}

fn draw_pie(ui: &mut egui::Ui, result: &QueryResult, palette: &[String], show_legend: bool) {
    let values: Vec<f64> = result
        .rows
        .iter()
        .map(|row| QueryResult::number(row, 1.min(result.columns.len() - 1)).abs())
        .collect();
    let labels: Vec<String> = result
        .rows
        .iter()
        .map(|row| QueryResult::cell(row, 0))
        .collect();
    let total: f64 = values.iter().sum();

    ui.horizontal(|ui| {
        let size = 160.0_f32;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        let painter = ui.painter();
        let center = rect.center();
        let radius = size * 0.45;

        if total > 0.0 {
            let mut start = -std::f64::consts::FRAC_PI_2;
            for (i, value) in values.iter().enumerate() {
                let sweep = (*value / total) * std::f64::consts::TAU;
                if sweep <= 0.0 {
                    continue;
                }
                let mut points = vec![center];
                let steps = ((sweep / std::f64::consts::TAU) * 64.0).ceil() as usize + 1;
                for k in 0..=steps {
                    let angle = start + (sweep * k as f64 / steps as f64);
                    points.push(
                        center
                            + egui::vec2(
                                (angle.cos() * radius as f64) as f32,
                                (angle.sin() * radius as f64) as f32,
                            ),
                    );
                }
                let color = hex_color(
                    palette
                        .get(i % palette.len().max(1))
                        .map(|s| s.as_str())
                        .unwrap_or("#00a3e0"),
                )
                .unwrap_or(egui::Color32::from_rgb(0, 163, 224));
                painter.add(egui::Shape::convex_polygon(
                    points,
                    color,
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(30)),
                ));
                start += sweep;
            }
        } else {
            painter.circle_filled(center, radius, egui::Color32::from_gray(60));
        }

        if show_legend {
            ui.vertical(|ui| {
                egui::ScrollArea::vertical().id_salt("pie_legend").max_height(size).show(ui, |ui| {
                    for (i, label) in labels.iter().enumerate().take(30) {
                        let color = hex_color(
                            palette
                                .get(i % palette.len().max(1))
                                .map(|s| s.as_str())
                                .unwrap_or("#00a3e0"),
                        )
                        .unwrap_or(egui::Color32::WHITE);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("    ").background_color(color));
                            ui.label(format!(
                                "{}  {:.0}",
                                label,
                                values.get(i).copied().unwrap_or(0.0)
                            ));
                        });
                    }
                });
            });
        }
    });
}

fn draw_kpi(ui: &mut egui::Ui, result: &QueryResult, format: NumberFormat, analytics: &AnalyticsResult) {
    let last = result.columns.len().saturating_sub(1);
    let value = result
        .rows
        .first()
        .map(|r| QueryResult::number(r, last))
        .unwrap_or(0.0);

    ui.vertical_centered(|ui| {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(format.format(value))
                .size(42.0)
                .strong()
                .color(egui::Color32::from_rgb(0, 163, 224)),
        );
        ui.label(
            egui::RichText::new(result.columns.get(last).cloned().unwrap_or_default()).weak(),
        );
        for line in &analytics.ref_lines {
            ui.label(
                egui::RichText::new(&line.label)
                    .small()
                    .color(hex_color(&line.color).unwrap_or(egui::Color32::RED)),
            );
        }
    });
}

pub fn draw_table(
    ui: &mut egui::Ui,
    result: &QueryResult,
    analytics: &AnalyticsResult,
    widget: &Widget,
) {
    let mut order: Vec<usize> = (0..result.columns.len()).collect();
    if let Some(sort) = &widget.transform.sort {
        if let Some(idx) = result.column_index(&sort.field) {
            order.sort_by_key(|&i| {
                if i == idx {
                    0
                } else {
                    1
                }
            });
        }
    }

    egui::ScrollArea::both().id_salt(("table", &widget.id)).show(ui, |ui| {
        egui::Grid::new(format!("result_grid_{}", widget.id))
            .striped(true)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                for &i in &order {
                    let name = widget
                        .transform
                        .renames
                        .get(&result.columns[i])
                        .cloned()
                        .unwrap_or_else(|| result.columns[i].clone());
                    ui.strong(name);
                }
                ui.end_row();

                for (row_index, row) in result.rows.iter().enumerate() {
                    let tint = analytics
                        .row_colors
                        .get(row_index)
                        .and_then(|c| c.as_ref())
                        .and_then(|c| hex_color(c));
                    for &i in &order {
                        let cell = QueryResult::cell(row, i);
                        let text = match tint {
                            Some(color) => egui::RichText::new(cell).background_color(color),
                            None => egui::RichText::new(cell),
                        };
                        ui.label(text);
                    }
                    ui.end_row();
                }
            });
    });
}

/// Standalone table renderer used by the Data and SQL tabs.
pub fn draw_plain_table(ui: &mut egui::Ui, result: &QueryResult) {
    egui::ScrollArea::both().id_salt("plain_table").show(ui, |ui| {
        egui::Grid::new("result_grid_plain")
            .striped(true)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                for col in &result.columns {
                    ui.strong(col);
                }
                ui.end_row();
                for row in &result.rows {
                    for i in 0..result.columns.len() {
                        ui.label(QueryResult::cell(row, i));
                    }
                    ui.end_row();
                }
            });
    });
}

pub fn hex_color(hex: &str) -> Option<egui::Color32> {
    let value = hex.trim().trim_start_matches('#');
    // Slice bytes, not str indices: a 6-byte string can contain multibyte
    // UTF-8 characters, and `&value[0..2]` would panic at a non-char boundary.
    let bytes = value.as_bytes();
    if bytes.len() != 6 || !bytes.is_ascii() {
        return None;
    }
    let pair = |a: usize, b: usize| -> Option<u8> {
        let s = std::str::from_utf8(&bytes[a..b]).ok()?;
        u8::from_str_radix(s, 16).ok()
    };
    Some(egui::Color32::from_rgb(pair(0, 2)?, pair(2, 4)?, pair(4, 6)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_color_does_not_panic_on_multibyte_input() {
        // Regression: 'a' + 'é' (2 bytes) + 'bc1' = 6 bytes but indexing
        // value[0..2] split 'é', causing a GUI crash while typing a color.
        assert_eq!(hex_color("aébc1"), None);
        assert_eq!(hex_color("ééé"), None);
        assert_eq!(hex_color("日本a"), None);
    }

    #[test]
    fn hex_color_parses_valid_colors() {
        assert_eq!(hex_color("#ff0000"), Some(egui::Color32::from_rgb(255, 0, 0)));
        assert_eq!(hex_color("00ff00"), Some(egui::Color32::from_rgb(0, 255, 0)));
        assert_eq!(hex_color("#0000ff"), Some(egui::Color32::from_rgb(0, 0, 255)));
    }

    #[test]
    fn hex_color_rejects_malformed_input() {
        assert_eq!(hex_color(""), None);
        assert_eq!(hex_color("fff"), None);
        assert_eq!(hex_color("gggggg"), None);
        assert_eq!(hex_color("#1234567"), None);
    }
}

#[allow(dead_code)]
fn label_position_offset(position: LabelPosition) -> egui::Vec2 {
    match position {
        LabelPosition::Outside => egui::vec2(0.0, -8.0),
        LabelPosition::Inside => egui::vec2(0.0, 8.0),
        LabelPosition::Center => egui::Vec2::ZERO,
        LabelPosition::Above => egui::vec2(0.0, -10.0),
        LabelPosition::Below => egui::vec2(0.0, 10.0),
    }
}

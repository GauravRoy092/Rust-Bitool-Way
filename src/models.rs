//! Shared data model for BiTool.
//!
//! Everything that describes a dashboard, a visual, its encoding, its format and
//! its analytics is plain serde data. That makes dashboards portable (`.bitool`
//! files) and lets old dashboards load after the model grows new fields.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Number of columns in the dashboard grid. Kept here (rather than importing
/// from the UI layer) so data-model validation stays independent of the UI.
pub const GRID_COLS_BOUND: usize = 24;

/// Default row limit for deserialized legacy widgets. A plain `#[serde(default)]`
/// would yield 0 (rendered as a single row) when an old file omits `limit`.
fn default_limit() -> i64 {
    500
}

// ---------------------------------------------------------------------------
// Datasets and columns
// ---------------------------------------------------------------------------

/// A loaded data source (CSV / XLSX / XLS / TSV / Parquet / JSON).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dataset {
    pub id: String,
    pub name: String,
    /// Sheet name for spreadsheets, empty otherwise.
    pub sheet: String,
    pub file_path: String,
    pub table_name: String,
    pub row_count: i64,
    pub columns: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ColumnType {
    Text,
    #[default]
    Number,
    Date,
    Bool,
    Other,
}

impl ColumnType {
    pub fn label(&self) -> &'static str {
        match self {
            ColumnType::Text => "text",
            ColumnType::Number => "number",
            ColumnType::Date => "date",
            ColumnType::Bool => "bool",
            ColumnType::Other => "other",
        }
    }

    /// Infer a coarse type from DuckDB's `DESCRIBE` output.
    pub fn from_sql_type(sql_type: &str) -> Self {
        let t = sql_type.to_ascii_lowercase();
        if t.contains("date") || t.contains("time") || t.contains("timestamp") {
            ColumnType::Date
        } else if t.contains("bool") {
            ColumnType::Bool
        } else if (t.contains("int") || t.contains("float") || t.contains("double")
            || t.contains("decimal") || t.contains("real") || t.contains("numeric")
            || t.contains("hugeint"))
            && !t.contains("interval")
        {
            ColumnType::Number
        } else if t.contains("char") || t.contains("text") || t.contains("string") {
            ColumnType::Text
        } else {
            ColumnType::Other
        }
    }
}

/// A column as shown in the right pane's Data tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnDef {
    pub name: String,
    pub dtype: ColumnType,
    pub sample: String,
}

// ---------------------------------------------------------------------------
// Visual types and field encoding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ChartType {
    #[default]
    #[serde(alias = "Bar")]
    Bar,
    #[serde(alias = "Line")]
    Line,
    #[serde(alias = "Area")]
    Area,
    #[serde(alias = "Combo")]
    Combo,
    #[serde(alias = "Scatter")]
    Scatter,
    #[serde(alias = "Pie")]
    Pie,
    #[serde(alias = "Table")]
    Table,
    #[serde(alias = "Kpi")]
    Kpi,
}

impl ChartType {
    pub const ALL: [ChartType; 8] = [
        ChartType::Bar,
        ChartType::Line,
        ChartType::Area,
        ChartType::Combo,
        ChartType::Scatter,
        ChartType::Pie,
        ChartType::Table,
        ChartType::Kpi,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            ChartType::Bar => "Bar",
            ChartType::Line => "Line",
            ChartType::Area => "Area",
            ChartType::Combo => "Combo",
            ChartType::Scatter => "Scatter",
            ChartType::Pie => "Pie",
            ChartType::Table => "Table",
            ChartType::Kpi => "KPI card",
        }
    }

    /// Simple glyph used as a gallery icon (no image assets needed).
    pub fn icon(&self) -> &'static str {
        match self {
            ChartType::Bar => "▮",
            ChartType::Line => "⌁",
            ChartType::Area => "◺",
            ChartType::Combo => "▥",
            ChartType::Scatter => "⠿",
            ChartType::Pie => "◕",
            ChartType::Table => "▦",
            ChartType::Kpi => "123",
        }
    }

    /// Which drop zones this chart type understands.
    pub fn zones(&self) -> &'static [&'static str] {
        match self {
            ChartType::Bar | ChartType::Line | ChartType::Area | ChartType::Combo => {
                &["X-axis", "Y-axis", "Legend / color", "Filters"]
            }
            ChartType::Scatter => &[
                "X value",
                "Y value",
                "Color by",
                "Bubble size",
                "Filters",
            ],
            ChartType::Table => &["Rows", "Values", "Columns", "Filters"],
            ChartType::Pie => &["Category", "Value", "Filters"],
            ChartType::Kpi => &["Value", "Filters"],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Measure {
    pub field: String,
    /// SUM, AVG, COUNT, MIN, MAX, MEDIAN or NONE (raw value).
    pub agg: String,
    pub alias: Option<String>,
}

impl Measure {
    pub fn new(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            agg: "SUM".to_string(),
            alias: None,
        }
    }

    pub fn raw(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            agg: "NONE".to_string(),
            alias: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Filter {
    pub field: String,
    /// =, !=, >, <, >=, <=, LIKE, NOT LIKE
    pub op: String,
    pub value: String,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            field: String::new(),
            op: "=".to_string(),
            value: String::new(),
        }
    }
}

/// Field wells. Fields are column names; measures carry an aggregation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Encoding {
    #[serde(default)]
    pub x: Vec<String>,
    #[serde(default)]
    pub y: Vec<Measure>,
    #[serde(default)]
    pub color: Vec<String>,
    #[serde(default)]
    pub size: Vec<String>,
    #[serde(default)]
    pub tooltip: Vec<String>,
    #[serde(default)]
    pub filters: Vec<Filter>,
}

// ---------------------------------------------------------------------------
// Format (the "paint roller")
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NumberFormat {
    #[default]
    Auto,
    Currency,
    Percent,
    Number,
    Date,
}

impl NumberFormat {
    pub fn label(&self) -> &'static str {
        match self {
            NumberFormat::Auto => "Auto",
            NumberFormat::Currency => "Currency",
            NumberFormat::Percent => "Percent",
            NumberFormat::Number => "Number",
            NumberFormat::Date => "Date",
        }
    }

    pub const ALL: [NumberFormat; 5] = [
        NumberFormat::Auto,
        NumberFormat::Currency,
        NumberFormat::Percent,
        NumberFormat::Number,
        NumberFormat::Date,
    ];

    pub fn format(&self, value: f64) -> String {
        match self {
            NumberFormat::Auto => super_format(value),
            NumberFormat::Currency => format!("${}", super_format(value)),
            NumberFormat::Percent => format!("{:.1}%", value * 100.0),
            NumberFormat::Number => format!("{:.2}", value),
            NumberFormat::Date => super_format(value),
        }
    }
}

fn super_format(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{:.2}", value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LabelPosition {
    #[default]
    Outside,
    Inside,
    Center,
    Above,
    Below,
}

impl LabelPosition {
    pub fn label(&self) -> &'static str {
        match self {
            LabelPosition::Outside => "Outside end",
            LabelPosition::Inside => "Inside end",
            LabelPosition::Center => "Center",
            LabelPosition::Above => "Above",
            LabelPosition::Below => "Below",
        }
    }
    pub const ALL: [LabelPosition; 5] = [
        LabelPosition::Outside,
        LabelPosition::Inside,
        LabelPosition::Center,
        LabelPosition::Above,
        LabelPosition::Below,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LegendPosition {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl LegendPosition {
    pub fn label(&self) -> &'static str {
        match self {
            LegendPosition::Bottom => "Bottom",
            LegendPosition::Top => "Top",
            LegendPosition::Left => "Left",
            LegendPosition::Right => "Right",
        }
    }
    pub const ALL: [LegendPosition; 4] = [
        LegendPosition::Bottom,
        LegendPosition::Top,
        LegendPosition::Left,
        LegendPosition::Right,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Interpolation {
    #[default]
    Linear,
    Step,
}

impl Interpolation {
    pub fn label(&self) -> &'static str {
        match self {
            Interpolation::Linear => "Linear",
            Interpolation::Step => "Step",
        }
    }
    pub const ALL: [Interpolation; 2] = [Interpolation::Linear, Interpolation::Step];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TitleFormat {
    pub show: bool,
    pub text: String,
    pub font_size: f32,
    pub color: String,
}

impl Default for TitleFormat {
    fn default() -> Self {
        Self {
            show: true,
            text: String::new(),
            font_size: 16.0,
            color: "#dce6ee".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxisFormat {
    pub show: bool,
    pub title: String,
    pub format: NumberFormat,
    pub rotation: f32,
    pub grid: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub log: bool,
}

impl Default for AxisFormat {
    fn default() -> Self {
        Self {
            show: true,
            title: String::new(),
            format: NumberFormat::Auto,
            rotation: 0.0,
            grid: true,
            min: None,
            max: None,
            log: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataLabelFormat {
    pub show: bool,
    pub position: LabelPosition,
    pub format: NumberFormat,
    pub font_size: f32,
    pub color: String,
    pub background: bool,
    pub overlap_hide: bool,
}

impl Default for DataLabelFormat {
    fn default() -> Self {
        Self {
            show: false,
            position: LabelPosition::Outside,
            format: NumberFormat::Auto,
            font_size: 11.0,
            color: "#ffffff".to_string(),
            background: true,
            overlap_hide: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LegendFormat {
    pub show: bool,
    pub position: LegendPosition,
}

impl Default for LegendFormat {
    fn default() -> Self {
        Self {
            show: true,
            position: LegendPosition::Bottom,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TooltipFormat {
    pub show: bool,
    pub custom_fields: Vec<String>,
}

impl Default for TooltipFormat {
    fn default() -> Self {
        Self {
            show: true,
            custom_fields: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlotFormat {
    pub bar_width: f32,
    pub line_width: f32,
    pub markers: bool,
    pub marker_size: f32,
    pub fill: bool,
    pub interpolation: Interpolation,
    pub stacked: bool,
}

impl Default for PlotFormat {
    fn default() -> Self {
        Self {
            bar_width: 0.7,
            line_width: 2.0,
            markers: false,
            marker_size: 4.0,
            fill: false,
            interpolation: Interpolation::Linear,
            stacked: false,
        }
    }
}

/// All presentation settings for one visual.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetFormat {
    pub title: TitleFormat,
    pub x_axis: AxisFormat,
    pub y_axis: AxisFormat,
    pub data_labels: DataLabelFormat,
    pub legend: LegendFormat,
    pub tooltip: TooltipFormat,
    pub plot: PlotFormat,
    pub colors: Vec<String>,
    pub background: Option<String>,
}

impl Default for WidgetFormat {
    fn default() -> Self {
        Self {
            title: TitleFormat::default(),
            x_axis: AxisFormat::default(),
            y_axis: AxisFormat::default(),
            data_labels: DataLabelFormat::default(),
            legend: LegendFormat::default(),
            tooltip: TooltipFormat::default(),
            plot: PlotFormat::default(),
            colors: default_palette(),
            background: None,
        }
    }
}

pub fn default_palette() -> Vec<String> {
    vec![
        "#00a3e0".to_string(),
        "#f5a623".to_string(),
        "#28c76f".to_string(),
        "#e01e5a".to_string(),
        "#7b61ff".to_string(),
        "#00d0c0".to_string(),
        "#ff6b6b".to_string(),
        "#9ccc65".to_string(),
    ]
}

// ---------------------------------------------------------------------------
// Analytics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TrendModel {
    #[default]
    Linear,
    Log,
    Exp,
    Power,
    Poly,
}

impl TrendModel {
    pub fn label(&self) -> &'static str {
        match self {
            TrendModel::Linear => "Linear",
            TrendModel::Log => "Logarithmic",
            TrendModel::Exp => "Exponential",
            TrendModel::Power => "Power",
            TrendModel::Poly => "Polynomial",
        }
    }
    pub const ALL: [TrendModel; 5] = [
        TrendModel::Linear,
        TrendModel::Log,
        TrendModel::Exp,
        TrendModel::Power,
        TrendModel::Poly,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendConfig {
    pub model: TrendModel,
    pub degree: u32,
    pub show_r2: bool,
    pub series: usize,
}

impl Default for TrendConfig {
    fn default() -> Self {
        Self {
            model: TrendModel::Linear,
            degree: 2,
            show_r2: true,
            series: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    #[default]
    Average,
    Median,
    Min,
    Max,
    Quantile,
    StdDev,
    Constant,
}

impl RefKind {
    pub fn label(&self) -> &'static str {
        match self {
            RefKind::Average => "Average",
            RefKind::Median => "Median",
            RefKind::Min => "Min",
            RefKind::Max => "Max",
            RefKind::Quantile => "Quantile (P90)",
            RefKind::StdDev => "Std dev (+1σ)",
            RefKind::Constant => "Constant",
        }
    }
    pub const ALL: [RefKind; 7] = [
        RefKind::Average,
        RefKind::Median,
        RefKind::Min,
        RefKind::Max,
        RefKind::Quantile,
        RefKind::StdDev,
        RefKind::Constant,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefLineConfig {
    pub kind: RefKind,
    pub value: f64,
    pub label: String,
    pub color: String,
}

impl Default for RefLineConfig {
    fn default() -> Self {
        Self {
            kind: RefKind::Average,
            value: 0.0,
            label: String::new(),
            color: "#ff6b6b".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CmpOp {
    #[default]
    Gt,
    Lt,
    Ge,
    Le,
    Eq,
}

impl CmpOp {
    pub fn label(&self) -> &'static str {
        match self {
            CmpOp::Gt => ">",
            CmpOp::Lt => "<",
            CmpOp::Ge => ">=",
            CmpOp::Le => "<=",
            CmpOp::Eq => "=",
        }
    }
    pub const ALL: [CmpOp; 5] = [CmpOp::Gt, CmpOp::Lt, CmpOp::Ge, CmpOp::Le, CmpOp::Eq];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CondRule {
    pub field: String,
    pub op: CmpOp,
    pub value: f64,
    pub color: String,
}

impl Default for CondRule {
    fn default() -> Self {
        Self {
            field: String::new(),
            op: CmpOp::Gt,
            value: 0.0,
            color: "#e01e5a".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnalyticsConfig {
    #[serde(default)]
    pub trend: Option<TrendConfig>,
    #[serde(default)]
    pub ref_lines: Vec<RefLineConfig>,
    #[serde(default)]
    pub conditional: Vec<CondRule>,
}

/// Computed analytics results (runtime only, never serialized).
#[derive(Debug, Clone, Default)]
pub struct AnalyticsResult {
    pub trend: Option<TrendResult>,
    pub ref_lines: Vec<RefLineResult>,
    pub row_colors: Vec<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct TrendResult {
    pub points: (Vec<f64>, Vec<f64>),
    #[allow(dead_code)]
    pub r2: f64,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct RefLineResult {
    pub value: f64,
    pub label: String,
    pub color: String,
}

// ---------------------------------------------------------------------------
// Transform
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SortConfig {
    pub field: String,
    pub ascending: bool,
}

impl Default for SortConfig {
    fn default() -> Self {
        Self {
            field: String::new(),
            ascending: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TransformConfig {
    #[serde(default)]
    pub sort: Option<SortConfig>,
    #[serde(default)]
    pub top_n: Option<usize>,
    #[serde(default)]
    pub row_filters: Vec<Filter>,
    #[serde(default)]
    pub renames: HashMap<String, String>,
}

// ---------------------------------------------------------------------------
// Widget / Dashboard
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueryMode {
    #[default]
    Builder,
    Sql(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WidgetLayout {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Default for WidgetLayout {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            w: 8,
            h: 10,
        }
    }
}

/// One visual on a dashboard. Legacy fields are retained with defaults so
/// dashboards saved by older builds still deserialize; `migrate` folds them
/// into the new encoding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    pub title: String,
    pub kind: ChartType,
    pub dataset_id: String,
    #[serde(default)]
    pub dimensions: Vec<String>,
    #[serde(default)]
    pub metrics: Vec<Metric>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub encoding: Encoding,
    #[serde(default)]
    pub format: WidgetFormat,
    #[serde(default)]
    pub analytics: AnalyticsConfig,
    #[serde(default)]
    pub transform: TransformConfig,
    #[serde(default)]
    pub layout: WidgetLayout,
    #[serde(default)]
    pub query_mode: QueryMode,
    /// When set, this dashboard item is an instance of a saved Worksheet.
    #[serde(default)]
    pub worksheet_id: Option<String>,
}

/// Legacy measure struct kept only for migration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metric {
    pub field: String,
    pub agg: String,
    pub alias: Option<String>,
}

impl Widget {
    pub fn new(dataset_id: String, columns: &[String]) -> Self {
        let first = columns.first().cloned().unwrap_or_default();
        let mut encoding = Encoding::default();
        if !first.is_empty() {
            encoding.x = vec![first.clone()];
            encoding.y = vec![Measure::new(first)];
        }
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: "New visual".to_string(),
            kind: ChartType::Bar,
            dataset_id,
            dimensions: Vec::new(),
            metrics: Vec::new(),
            filters: Vec::new(),
            limit: 500,
            encoding,
            format: WidgetFormat::default(),
            analytics: AnalyticsConfig::default(),
            transform: TransformConfig::default(),
            layout: WidgetLayout::default(),
            query_mode: QueryMode::Builder,
            worksheet_id: None,
        }
    }

    pub fn migrate(&mut self) {
        if !self.dimensions.is_empty() && self.encoding.x.is_empty() {
            self.encoding.x = self.dimensions.clone();
        }
        if !self.metrics.is_empty() && self.encoding.y.is_empty() {
            self.encoding.y = self
                .metrics
                .iter()
                .map(|m| Measure {
                    field: m.field.clone(),
                    agg: m.agg.clone(),
                    alias: m.alias.clone(),
                })
                .collect();
        }
        if !self.filters.is_empty() && self.encoding.filters.is_empty() {
            self.encoding.filters = self.filters.clone();
        }
        self.dimensions.clear();
        self.metrics.clear();
        self.filters.clear();
        if self.layout.w == 0 || self.layout.h == 0 {
            self.layout = WidgetLayout::default();
        }
        if self.format.colors.is_empty() {
            self.format.colors = default_palette();
        }
    }

    pub fn sql(&self) -> Option<String> {
        match &self.query_mode {
            QueryMode::Sql(sql) => Some(sql.clone()),
            QueryMode::Builder => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dashboard {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub widgets: Vec<Widget>,
    #[serde(default)]
    pub mode: DashboardMode,
    #[serde(default)]
    pub tiled_root: Option<LayoutNode>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Dashboard {
    pub fn new(title: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.into(),
            widgets: Vec::new(),
            mode: DashboardMode::Floating,
            tiled_root: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// Migrate legacy visuals and make sure every visual has a distinct slot.
    pub fn normalize(&mut self) {
        let widget_count = self.widgets.len();
        let mut occupied: Vec<WidgetLayout> = Vec::new();
        for (index, w) in self.widgets.iter_mut().enumerate() {
            w.migrate();
            // Clamp every value to safe grid bounds. Layouts can come from a
            // hand-edited .bitool file; unchecked usize math on x + w / y can
            // overflow and panic in debug builds (or mis-place in release).
            if w.layout.x >= GRID_COLS_BOUND {
                w.layout.x = 0;
            }
            if w.layout.w == 0 || w.layout.w > GRID_COLS_BOUND {
                w.layout.w = 8;
            }
            // Keep widgets fully on-grid: x + w must not exceed the grid width.
            if w.layout.x + w.layout.w > GRID_COLS_BOUND {
                w.layout.x = GRID_COLS_BOUND - w.layout.w;
            }
            if w.layout.h == 0 || w.layout.h > 1000 {
                w.layout.h = 10;
            }
            if w.layout.y > 100_000 {
                w.layout.y = index * 10;
            }

            // Push down while overlapping another widget. The bound scales with
            // the number of widgets (each is at most 1000 rows tall) rather than
            // a fixed 500 that fails for large dashboards.
            let max_iterations = widget_count.saturating_mul(1001).max(1000);
            let mut guard = 0;
            loop {
                guard += 1;
                if guard > max_iterations {
                    break;
                }
                let hit = occupied.iter().any(|o| {
                    w.layout.x < o.x.saturating_add(o.w)
                        && w.layout.x.saturating_add(w.layout.w) > o.x
                        && w.layout.y < o.y.saturating_add(o.h)
                        && w.layout.y.saturating_add(w.layout.h) > o.y
                });
                if !hit {
                    break;
                }
                w.layout.y = w.layout.y.saturating_add(1);
            }
            occupied.push(w.layout);
        }
    }
}

// ---------------------------------------------------------------------------
// V3 — Tableau-style Worksheets, shelves, marks and dashboard layout
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FieldRole {
    #[default]
    Dimension,
    Measure,
}

impl FieldRole {
    pub fn label(&self) -> &'static str {
        match self {
            FieldRole::Dimension => "Dimension",
            FieldRole::Measure => "Measure",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Aggregation {
    #[default]
    Sum,
    Avg,
    Count,
    CountDistinct,
    Min,
    Max,
    Median,
}

impl Aggregation {
    pub fn label(&self) -> &'static str {
        match self {
            Aggregation::Sum => "SUM",
            Aggregation::Avg => "AVG",
            Aggregation::Count => "COUNT",
            Aggregation::CountDistinct => "COUNT DISTINCT",
            Aggregation::Min => "MIN",
            Aggregation::Max => "MAX",
            Aggregation::Median => "MEDIAN",
        }
    }
    pub fn sql(&self) -> &'static str {
        match self {
            Aggregation::Sum => "SUM",
            Aggregation::Avg => "AVG",
            Aggregation::Count => "COUNT",
            // Kept distinct so aliases and encoding.y agree with the SQL
            // expression COUNT(DISTINCT ...) emitted by compile_worksheet().
            Aggregation::CountDistinct => "COUNT_DISTINCT",
            Aggregation::Min => "MIN",
            Aggregation::Max => "MAX",
            Aggregation::Median => "MEDIAN",
        }
    }
    pub const ALL: [Aggregation; 7] = [
        Aggregation::Sum,
        Aggregation::Avg,
        Aggregation::Count,
        Aggregation::CountDistinct,
        Aggregation::Min,
        Aggregation::Max,
        Aggregation::Median,
    ];
}

/// A field pill on a shelf. `discrete` controls the blue/green pill styling:
/// blue solid = discrete dimension, green gradient = continuous measure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfField {
    pub name: String,
    pub role: FieldRole,
    pub discrete: bool,
    #[serde(default)]
    pub aggregation: Option<Aggregation>,
    #[serde(default)]
    pub calculation: Option<String>,
}

impl ShelfField {
    pub fn new(name: impl Into<String>, role: FieldRole, discrete: bool) -> Self {
        Self {
            name: name.into(),
            role,
            discrete,
            aggregation: if role == FieldRole::Measure {
                Some(Aggregation::Sum)
            } else {
                None
            },
            calculation: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MarkType {
    #[default]
    Auto,
    Bar,
    Line,
    Area,
    Circle,
    Square,
    Text,
    Table,
    Pie,
}

impl MarkType {
    pub fn label(&self) -> &'static str {
        match self {
            MarkType::Auto => "Automatic",
            MarkType::Bar => "Bar",
            MarkType::Line => "Line",
            MarkType::Area => "Area",
            MarkType::Circle => "Circle (scatter)",
            MarkType::Square => "Square",
            MarkType::Text => "Text",
            MarkType::Table => "Table",
            MarkType::Pie => "Pie",
        }
    }
    pub fn icon(&self) -> &'static str {
        match self {
            MarkType::Auto => "✦",
            MarkType::Bar => "▮",
            MarkType::Line => "⌁",
            MarkType::Area => "◺",
            MarkType::Circle => "●",
            MarkType::Square => "■",
            MarkType::Text => "T",
            MarkType::Table => "▦",
            MarkType::Pie => "◕",
        }
    }
    pub const ALL: [MarkType; 9] = [
        MarkType::Auto,
        MarkType::Bar,
        MarkType::Line,
        MarkType::Area,
        MarkType::Circle,
        MarkType::Square,
        MarkType::Text,
        MarkType::Table,
        MarkType::Pie,
    ];

    /// Map a Tableau mark type to the renderer's chart type.
    pub fn chart_type(&self) -> ChartType {
        match self {
            MarkType::Bar => ChartType::Bar,
            MarkType::Line => ChartType::Line,
            MarkType::Area => ChartType::Area,
            MarkType::Circle | MarkType::Square => ChartType::Scatter,
            MarkType::Text | MarkType::Table => ChartType::Table,
            MarkType::Pie => ChartType::Pie,
            MarkType::Auto => ChartType::Bar,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MarksShelf {
    #[serde(default)]
    pub mark_type: MarkType,
    #[serde(default)]
    pub color: Option<ShelfField>,
    #[serde(default)]
    pub size: Option<ShelfField>,
    #[serde(default)]
    pub label: Option<ShelfField>,
    #[serde(default)]
    pub detail: Vec<ShelfField>,
    #[serde(default)]
    pub tooltip: Vec<ShelfField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FilterType {
    #[default]
    Categorical,
    Range,
    TopN,
    RelativeDate,
}

impl FilterType {
    pub fn label(&self) -> &'static str {
        match self {
            FilterType::Categorical => "Categorical",
            FilterType::Range => "Range",
            FilterType::TopN => "Top N",
            FilterType::RelativeDate => "Relative date",
        }
    }
    pub const ALL: [FilterType; 4] = [
        FilterType::Categorical,
        FilterType::Range,
        FilterType::TopN,
        FilterType::RelativeDate,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterSpec {
    pub field: String,
    #[serde(default)]
    pub filter_type: FilterType,
    #[serde(default)]
    pub op: String,
    #[serde(default)]
    pub value: String,
}

impl Default for FilterSpec {
    fn default() -> Self {
        Self {
            field: String::new(),
            filter_type: FilterType::Categorical,
            op: "=".to_string(),
            value: String::new(),
        }
    }
}

impl From<&FilterSpec> for Filter {
    fn from(f: &FilterSpec) -> Self {
        Filter {
            field: f.field.clone(),
            op: f.op.clone(),
            value: f.value.clone(),
        }
    }
}

/// The Tableau "shelves" — the user-facing input to a worksheet.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Shelves {
    #[serde(default)]
    pub columns: Vec<ShelfField>,
    #[serde(default)]
    pub rows: Vec<ShelfField>,
    #[serde(default)]
    pub pages: Option<ShelfField>,
    #[serde(default)]
    pub filters: Vec<FilterSpec>,
}

/// A saved, reusable visual. Dashboards reference worksheets by ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Worksheet {
    pub id: String,
    pub name: String,
    pub source_id: String,
    #[serde(default)]
    pub shelves: Shelves,
    #[serde(default)]
    pub marks: MarksShelf,
    #[serde(default)]
    pub format: WidgetFormat,
    #[serde(default)]
    pub analytics: AnalyticsConfig,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Worksheet {
    pub fn new(name: impl Into<String>, source_id: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            source_id: source_id.into(),
            shelves: Shelves::default(),
            marks: MarksShelf::default(),
            format: WidgetFormat::default(),
            analytics: AnalyticsConfig::default(),
            created_at: now,
            updated_at: now,
        }
    }

    /// Build a worksheet from a v2 widget so existing dashboards survive.
    pub fn from_widget(widget: &Widget) -> Self {
        let mut shelves = Shelves::default();
        for column in &widget.encoding.x {
            shelves.columns.push(ShelfField::new(column, FieldRole::Dimension, true));
        }
        for measure in &widget.encoding.y {
            let agg = match measure.agg.to_ascii_uppercase().as_str() {
                "AVG" => Some(Aggregation::Avg),
                "COUNT" => Some(Aggregation::Count),
                "MIN" => Some(Aggregation::Min),
                "MAX" => Some(Aggregation::Max),
                "MEDIAN" => Some(Aggregation::Median),
                _ => Some(Aggregation::Sum),
            };
            shelves.rows.push(ShelfField {
                name: measure.field.clone(),
                role: FieldRole::Measure,
                discrete: false,
                aggregation: agg,
                calculation: None,
            });
        }
        // Color is carried on the marks shelf (below), not as an X grouping
        // key. Adding it to shelves.columns as well emitted the field twice in
        // SELECT/GROUP BY and produced a wrong chart shape for legacy widgets.
        shelves.filters = widget
            .encoding
            .filters
            .iter()
            .map(|f| FilterSpec {
                field: f.field.clone(),
                filter_type: FilterType::Categorical,
                op: f.op.clone(),
                value: f.value.clone(),
            })
            .collect();

        let mut marks = MarksShelf::default();
        marks.mark_type = match widget.kind {
            ChartType::Bar => MarkType::Bar,
            ChartType::Line => MarkType::Line,
            ChartType::Area => MarkType::Area,
            ChartType::Scatter => MarkType::Circle,
            ChartType::Pie => MarkType::Pie,
            ChartType::Table => MarkType::Table,
            ChartType::Kpi => MarkType::Text,
            ChartType::Combo => MarkType::Bar,
        };
        marks.color = widget
            .encoding
            .color
            .first()
            .map(|f| ShelfField::new(f, FieldRole::Dimension, true));
        marks.size = widget
            .encoding
            .size
            .first()
            .map(|f| ShelfField::new(f, FieldRole::Measure, false));
        marks.tooltip = widget
            .encoding
            .tooltip
            .iter()
            .map(|f| ShelfField::new(f, FieldRole::Dimension, true))
            .collect();

        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: widget.title.clone(),
            source_id: widget.dataset_id.clone(),
            shelves,
            marks,
            format: widget.format.clone(),
            analytics: widget.analytics.clone(),
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDirection {
    #[default]
    Horizontal,
    Vertical,
}

impl LayoutDirection {
    pub fn label(&self) -> &'static str {
        match self {
            LayoutDirection::Horizontal => "Horizontal",
            LayoutDirection::Vertical => "Vertical",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerStyle {
    pub background: String,
    pub border: bool,
    pub padding: f32,
}

impl Default for ContainerStyle {
    fn default() -> Self {
        Self {
            background: "#20262b".to_string(),
            border: false,
            padding: 6.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum SizingRule {
    Fixed(f32),
    Weight(f32),
    Auto,
}

impl Default for SizingRule {
    fn default() -> Self {
        SizingRule::Weight(1.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutChild {
    pub node: Box<LayoutNode>,
    #[serde(default)]
    pub weight: f32,
    #[serde(default)]
    pub min_size: f32,
}

/// A tiled dashboard layout tree. Item nodes reference a Widget instance by id.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum LayoutNode {
    Container {
        id: String,
        direction: LayoutDirection,
        children: Vec<LayoutChild>,
        #[serde(default)]
        style: ContainerStyle,
    },
    Item {
        id: String,
        widget_id: String,
        #[serde(default)]
        sizing: SizingRule,
    },
}

impl LayoutNode {
    pub fn id(&self) -> &str {
        match self {
            LayoutNode::Container { id, .. } => id,
            LayoutNode::Item { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DashboardMode {
    #[default]
    Floating,
    Tiled,
}

impl DashboardMode {
    pub fn label(&self) -> &'static str {
        match self {
            DashboardMode::Floating => "Floating",
            DashboardMode::Tiled => "Tiled",
        }
    }
}

/// Portable dashboard file (`*.bitool`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitoolFile {
    pub version: u32,
    pub title: String,
    pub sources: Vec<BitoolSource>,
    pub dashboards: Vec<Dashboard>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitoolSource {
    pub id: String,
    pub name: String,
    pub file_name: String,
    pub columns: Vec<String>,
    pub row_count: i64,
}

#[derive(Debug, Clone)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub execution_time_ms: u64,
}

impl QueryResult {
    /// Convert a cell into a display string.
    pub fn cell(row: &[serde_json::Value], index: usize) -> String {
        match row.get(index) {
            Some(serde_json::Value::Null) | None => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
        }
    }

    /// Convert a cell into f64 for charting.
    pub fn number(row: &[serde_json::Value], index: usize) -> f64 {
        match row.get(index) {
            Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(serde_json::Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_dashboard_json_loads_and_migrates() {
        let json = r#"{
            "id":"d","title":"Old dashboard",
            "widgets":[{"id":"w","title":"Sales","kind":"Bar","dataset_id":"ds",
            "dimensions":["region"],"metrics":[{"field":"amount","agg":"SUM","alias":null}],
            "filters":[],"limit":500}],
            "created_at":"2024-01-01T00:00:00Z","updated_at":"2024-01-01T00:00:00Z"
        }"#;
        let mut dashboard: Dashboard = serde_json::from_str(json).unwrap();
        dashboard.normalize();
        assert_eq!(dashboard.widgets.len(), 1);
        assert_eq!(dashboard.mode, DashboardMode::Floating);
        let sheet = Worksheet::from_widget(&dashboard.widgets[0]);
        assert_eq!(sheet.shelves.columns.len(), 1);
        assert_eq!(sheet.shelves.rows.len(), 1);
        assert_eq!(sheet.marks.mark_type, MarkType::Bar);
    }

    #[test]
    fn normalize_resolves_overlapping_widgets() {
        let mut dash = Dashboard::new("Overlap");
        for _ in 0..4 {
            // All four widgets start at exactly the same slot.
            let mut w = Widget::new("ds".into(), &[]);
            w.layout = WidgetLayout { x: 0, y: 0, w: 8, h: 10 };
            dash.widgets.push(w);
        }
        dash.normalize();
        // No two widgets may overlap after normalization.
        for i in 0..dash.widgets.len() {
            for j in (i + 1)..dash.widgets.len() {
                let a = dash.widgets[i].layout;
                let b = dash.widgets[j].layout;
                let overlap = a.x < b.x + b.w && a.x + a.w > b.x
                    && a.y < b.y + b.h && a.y + a.h > b.y;
                assert!(!overlap, "widgets {} and {} overlap", i, j);
            }
        }
    }

    #[test]
    fn normalize_repairs_invalid_layout() {
        let mut dash = Dashboard::new("Invalid");
        let mut w = Widget::new("ds".into(), &[]);
        w.layout = WidgetLayout { x: 100, y: 0, w: 0, h: 0 };
        dash.widgets.push(w);
        dash.normalize();
        let l = dash.widgets[0].layout;
        assert_eq!(l.x, 0);
        assert_eq!(l.w, 8);
        assert_eq!(l.h, 10);
    }

    #[test]
    fn normalize_handles_many_colliding_widgets() {
        let mut dash = Dashboard::new("Big overlap");
        for _ in 0..60 {
            let mut w = Widget::new("ds".into(), &[]);
            w.layout = WidgetLayout { x: 0, y: 0, w: 8, h: 10 };
            dash.widgets.push(w);
        }
        dash.normalize();
        for i in 0..dash.widgets.len() {
            for j in (i + 1)..dash.widgets.len() {
                let a = dash.widgets[i].layout;
                let b = dash.widgets[j].layout;
                let overlap = a.x < b.x.saturating_add(b.w)
                    && a.x.saturating_add(a.w) > b.x
                    && a.y < b.y.saturating_add(b.h)
                    && a.y.saturating_add(a.h) > b.y;
                assert!(!overlap, "widgets {} and {} overlap", i, j);
            }
        }
    }

    #[test]
    fn normalize_clamps_widget_to_grid() {
        let mut dash = Dashboard::new("Off grid");
        let mut w = Widget::new("ds".into(), &[]);
        w.layout = WidgetLayout { x: 16, y: 0, w: 16, h: 10 };
        dash.widgets.push(w);
        dash.normalize();
        let l = dash.widgets[0].layout;
        assert!(l.x.saturating_add(l.w) <= GRID_COLS_BOUND);
    }

    #[test]
    fn worksheet_from_widget_preserves_title_and_dataset() {
        let mut w = Widget::new("ds-42".into(), &["region".into()]);
        w.title = "Revenue".into();
        let sheet = Worksheet::from_widget(&w);
        assert_eq!(sheet.name, "Revenue");
        assert_eq!(sheet.source_id, "ds-42");
    }
}

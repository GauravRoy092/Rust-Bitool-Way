//! Native UI: left sidebar, right pane, dashboard canvas, visual builder, SQL lab.

use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::charts::{draw_chart, draw_plain_table};
use crate::db;
use crate::engine::QueryEngine;
use crate::ingest;
use crate::models::{
    Aggregation, AnalyticsResult, BitoolFile, BitoolSource, ChartType, ColumnDef, CondRule,
    ContainerStyle, Dashboard, DashboardMode, Dataset, Encoding, FieldRole, Filter, FilterSpec,
    LabelPosition, LayoutChild, LayoutDirection, LayoutNode, LegendPosition, Measure,
    MarkType, NumberFormat, QueryResult, RefKind, RefLineConfig, ShelfField, Shelves,
    SizingRule, SortConfig, TrendConfig, TrendModel, Widget, WidgetLayout, Worksheet,
};
use crate::{show_me, spec};

const GRID_COLS: usize = 24;
const ROW_H: f32 = 30.0;
const GAP: f32 = 6.0;

/// A combo box for a Copy/PartialEq enum that writes straight back to a field.
macro_rules! combo_enum {
    ($ui:expr, $label:expr, $slot:expr, $all:expr, $text:expr) => {{
        let mut selected = $slot;
        let id = $ui.id().with($label);
        egui::ComboBox::from_id_salt(id)
            .selected_text($text(&selected))
            .show_ui($ui, |ui| {
                for value in $all {
                    if ui.selectable_label(selected == value, $text(&value)).clicked() {
                        selected = value;
                    }
                }
            });
        $slot = selected;
    }};
}

// Drag payloads must be distinct types so the canvas and the field wells don't
// react to each other's drags.
struct FieldPayload(String);
struct ChartPayload(ChartType);
struct WorksheetPayload(String);
struct PillPayload(ShelfField);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RightTab {
    Data,
    Build,
    Format,
    Analytics,
    Transform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Data,
    Dashboard,
    Worksheet,
    SqlLab,
    Settings,
}

/// Where a dropped worksheet should land.
#[derive(Debug, Clone, Copy)]
enum DropPlacement {
    /// Insert at an explicit row index (Tiled mode).
    TiledInsert(usize),
    /// Place at grid coordinates (Freeform mode).
    Grid(usize, usize),
}

#[derive(Debug, Clone)]
enum CanvasAction {
    Delete(String),
    Duplicate(String),
    Edit(String),
    ResetDrag,
    Move { id: String, dx: isize, dy: isize },
    Resize { id: String, dx: isize, dy: isize },
    AddAt(ChartType, usize, usize),
}

pub struct BiToolApp {
    runtime: tokio::runtime::Runtime,
    engine: QueryEngine,
    db: sqlx::SqlitePool,
    upload_dir: PathBuf,

    datasets: Vec<Dataset>,
    dashboards: Vec<Dashboard>,
    active_dashboard: Option<String>,

    // V3: worksheets are first-class, saved and reusable.
    worksheets: Vec<Worksheet>,
    active_worksheet: Option<String>,
    draft_worksheet: Option<Worksheet>,
    worksheet_search: String,
    worksheet_preview_error: Option<String>,

    screen: Screen,
    selected_dataset: Option<String>,
    preview: Option<QueryResult>,
    column_cache: HashMap<String, Vec<ColumnDef>>,

    sql: String,
    sql_result: Option<QueryResult>,

    // right pane
    selected_widget: Option<String>,
    right_tab: RightTab,
    show_right_pane: bool,
    field_search: String,

    // canvas
    selected_widgets: HashSet<String>,
    drag_accum: egui::Vec2,

    widget_results: HashMap<String, (QueryResult, AnalyticsResult, Vec<String>)>,
    dirty: bool,
    layout_changed: bool,
    dashboard_save_deadline: Option<std::time::Instant>,

    sidebar_expanded: bool,
    confirm_delete_dataset: Option<String>,
    pending_drops: Vec<PathBuf>,

    theme_dark: bool,
    auto_save: bool,
    message: Option<(String, bool)>,
}

impl BiToolApp {
    pub fn new(db: sqlx::SqlitePool, engine: QueryEngine, upload_dir: PathBuf) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");

        let mut app = Self {
            runtime,
            engine,
            db,
            upload_dir,
            datasets: Vec::new(),
            dashboards: Vec::new(),
            active_dashboard: None,
            worksheets: Vec::new(),
            active_worksheet: None,
            draft_worksheet: None,
            worksheet_search: String::new(),
            worksheet_preview_error: None,
            screen: Screen::Dashboard,
            selected_dataset: None,
            preview: None,
            column_cache: HashMap::new(),
            sql: String::new(),
            sql_result: None,
            selected_widget: None,
            right_tab: RightTab::Build,
            show_right_pane: true,
            field_search: String::new(),
            selected_widgets: HashSet::new(),
            drag_accum: egui::Vec2::ZERO,
            widget_results: HashMap::new(),
            dirty: true,
            layout_changed: false,
            dashboard_save_deadline: None,
            sidebar_expanded: true,
            confirm_delete_dataset: None,
            pending_drops: Vec::new(),
            theme_dark: true,
            auto_save: true,
            message: None,
        };

        app.refresh_data();
        if let Some(ds) = app.datasets.first() {
            let id = ds.id.clone();
            app.select_dataset(&id);
        }
        if let Some(d) = app.dashboards.first() {
            app.active_dashboard = Some(d.id.clone());
        }
        app
    }

    // ---------- helpers ----------

    fn set_error(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), true));
    }

    fn set_info(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }

    fn refresh_data(&mut self) {
        match self.runtime.block_on(db::list_datasets(&self.db)) {
            Ok(list) => self.datasets = list,
            Err(e) => self.set_error(format!("Failed to load datasets: {}", e)),
        }
        match self.runtime.block_on(db::list_worksheets(&self.db)) {
            Ok(list) => self.worksheets = list,
            Err(e) => self.set_error(format!("Failed to load worksheets: {}", e)),
        }
        match self.runtime.block_on(db::list_dashboards(&self.db)) {
            Ok(mut list) => {
                for d in &mut list {
                    d.normalize();
                }
                self.dashboards = list;
            }
            Err(e) => self.set_error(format!("Failed to load dashboards: {}", e)),
        }
        self.migrate_widgets_to_worksheets();
    }

    /// Turn legacy inline widgets into saved worksheets so v2 dashboards keep working.
    fn migrate_widgets_to_worksheets(&mut self) {
        let mut created: Vec<Worksheet> = Vec::new();
        let mut changed = false;
        for dashboard in &mut self.dashboards {
            for widget in &mut dashboard.widgets {
                if widget.worksheet_id.is_some() {
                    continue;
                }
                let existing = self
                    .worksheets
                    .iter()
                    .find(|w| w.name == widget.title && w.source_id == widget.dataset_id)
                    .cloned();
                let sheet = existing.unwrap_or_else(|| Worksheet::from_widget(widget));
                widget.worksheet_id = Some(sheet.id.clone());
                created.push(sheet);
                changed = true;
            }
        }
        for sheet in created {
            if !self.worksheets.iter().any(|w| w.id == sheet.id) {
                if let Err(e) = self.runtime.block_on(db::insert_worksheet(&self.db, &sheet)) {
                    self.set_error(format!("Could not migrate visual: {}", e));
                    continue;
                }
                self.worksheets.push(sheet);
            }
        }
        if changed {
            for dashboard in self.dashboards.clone() {
                let _ = self.runtime.block_on(db::insert_dashboard(&self.db, &dashboard));
            }
        }
    }

    fn worksheet(&self, id: &str) -> Option<&Worksheet> {
        self.worksheets.iter().find(|w| w.id == id)
    }

    fn save_worksheet(&mut self, sheet: &Worksheet) {
        let mut sheet = sheet.clone();
        sheet.updated_at = chrono::Utc::now();
        let id = sheet.id.clone();
        match self.runtime.block_on(db::insert_worksheet(&self.db, &sheet)) {
            Ok(()) => {
                if let Some(slot) = self.worksheets.iter_mut().find(|w| w.id == id) {
                    *slot = sheet;
                } else {
                    self.worksheets.push(sheet);
                }
                self.active_worksheet = Some(id);
            }
            Err(e) => self.set_error(format!("Could not save worksheet: {}", e)),
        }
    }

    fn dataset(&self, id: &str) -> Option<&Dataset> {
        self.datasets.iter().find(|d| d.id == id)
    }

    fn active_dashboard_mut(&mut self) -> Option<&mut Dashboard> {
        let id = self.active_dashboard.as_ref()?;
        self.dashboards.iter_mut().find(|d| d.id == *id)
    }

    fn active_dashboard(&self) -> Option<&Dashboard> {
        let id = self.active_dashboard.as_ref()?;
        self.dashboards.iter().find(|d| d.id == *id)
    }

    fn columns(&mut self, dataset_id: &str) -> Vec<ColumnDef> {
        if let Some(cols) = self.column_cache.get(dataset_id) {
            return cols.clone();
        }
        let Some(ds) = self.dataset(dataset_id) else {
            return Vec::new();
        };
        match self.engine.column_defs(&ds.table_name) {
            Ok(cols) => {
                self.column_cache
                    .insert(dataset_id.to_string(), cols.clone());
                cols
            }
            Err(e) => {
                eprintln!("column introspection failed: {}", e);
                Vec::new()
            }
        }
    }

    fn select_dataset(&mut self, id: &str) {
        self.selected_dataset = Some(id.to_string());
        if let Some(ds) = self.dataset(id) {
            let table = ds.table_name.clone();
            if let Ok(r) = self.engine.execute_sql(&format!("SELECT * FROM {} LIMIT 100", table), 200) {
                self.preview = Some(r);
            }
            if self.sql.trim().is_empty() {
                self.sql = format!("SELECT * FROM {}\nLIMIT 100;", table);
            }
        }
    }

    fn import_file(&mut self, path: &Path) -> Option<String> {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "data.csv".to_string());
        let stem = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "dataset".to_string());
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "bitool" {
            self.import_bitool(path);
            return None;
        }

        let id = uuid::Uuid::new_v4().to_string();
        let table_name = format!("t_{}", id.replace('-', "_"));
        let saved = self.upload_dir.join(format!("{}_{}", id, file_name));
        if let Err(e) = std::fs::copy(path, &saved) {
            self.set_error(format!("Could not copy file: {}", e));
            return None;
        }

        let result = if ext == "xlsx" || ext == "xls" {
            match ingest::read_xlsx(&saved) {
                Ok((sheet, rows)) => {
                    let headers = rows.first().cloned().unwrap_or_default();
                    let body = if rows.len() > 1 { &rows[1..] } else { &[] };
                    self.engine
                        .register_rows(&table_name, &headers, body)
                        .map(|r| (r, sheet))
                }
                Err(e) => Err(e),
            }
        } else {
            self.engine
                .register_file(&table_name, &saved)
                .map(|r| (r, String::new()))
        };

        let ((row_count, columns), sheet) = match result {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&saved);
                self.set_error(format!("Could not import '{}': {}", file_name, e));
                return None;
            }
        };

        let dataset = Dataset {
            id: id.clone(),
            name: stem,
            sheet,
            file_path: saved.to_string_lossy().to_string(),
            table_name,
            row_count,
            columns,
            created_at: chrono::Utc::now(),
        };

        if let Err(e) = self.runtime.block_on(db::insert_dataset(&self.db, &dataset)) {
            // Import has already created both the DuckDB table and the local
            // file copy. Roll those back when metadata persistence fails so
            // a retry cannot leave invisible data behind.
            let _ = self.engine.drop_table(&dataset.table_name);
            let _ = std::fs::remove_file(&dataset.file_path);
            self.set_error(format!("Could not save dataset: {}", e));
            return None;
        }

        self.column_cache.remove(&id);
        self.refresh_data();
        self.select_dataset(&id);
        self.dirty = true;
        self.set_info(format!(
            "Imported {} — {} rows, {} columns",
            file_name,
            row_count,
            dataset.columns.len()
        ));
        Some(id)
    }

    fn delete_dataset(&mut self, id: &str) {
        let Some(ds) = self.dataset(id).cloned() else { return };
        let _ = self.engine.drop_table(&ds.table_name);
        let _ = std::fs::remove_file(&ds.file_path);
        if let Err(e) = self.runtime.block_on(db::delete_dataset(&self.db, id)) {
            self.set_error(format!("Could not delete dataset: {}", e));
        }
        self.column_cache.remove(id);
        if self.selected_dataset.as_deref() == Some(id) {
            self.selected_dataset = None;
            self.preview = None;
        }
        self.dirty = true;
        self.refresh_data();
        self.set_info(format!("Deleted dataset '{}'", ds.name));
    }

    fn save_dashboard(&mut self) {
        let Some(mut d) = self.active_dashboard().cloned() else {
            self.set_error("Create a dashboard first");
            return;
        };
        d.updated_at = chrono::Utc::now();
        match self.runtime.block_on(db::insert_dashboard(&self.db, &d)) {
            Ok(()) => {
                if let Some(slot) = self.dashboards.iter_mut().find(|x| x.id == d.id) {
                    *slot = d;
                }
                self.set_info("Dashboard saved");
                self.dashboard_save_deadline = None;
            }
            Err(e) => self.set_error(format!("Could not save dashboard: {}", e)),
        }
    }

    /// Recompile worksheet-backed visuals, then execute every dashboard visual.
    fn refresh_widgets(&mut self) {
        let mut widgets: Vec<Widget> = self
            .active_dashboard()
            .map(|d| d.widgets.clone())
            .unwrap_or_default();

        for widget in &mut widgets {
            let sheet_id = widget.worksheet_id.clone();
            let Some(sheet_id) = sheet_id else { continue };
            let Some(sheet) = self.worksheet(&sheet_id).cloned() else { continue };
            let Some(ds) = self.dataset(&sheet.source_id).cloned() else { continue };
            if let Ok(compiled) = spec::worksheet_to_widget(&sheet, &ds.table_name) {
                widget.kind = compiled.kind;
                widget.encoding = compiled.encoding;
                widget.format = compiled.format;
                widget.analytics = compiled.analytics;
                widget.query_mode = compiled.query_mode;
                widget.title = compiled.title;
            }
        }

        for widget in &widgets {
            let Some(ds) = self.dataset(&widget.dataset_id).cloned() else {
                self.widget_results.remove(&widget.id);
                continue;
            };
            match self.engine.execute_widget(&ds.table_name, widget) {
                Ok((result, analytics, aliases)) => {
                    self.widget_results
                        .insert(widget.id.clone(), (result, analytics, aliases));
                }
                Err(e) => {
                    // Drop the stale result so the chart shows an error state
                    // rather than data from a previous, now-invalid query.
                    self.widget_results.remove(&widget.id);
                    self.set_error(format!("Visual '{}': {}", widget.title, e));
                }
            }
        }

        if let Some(d) = self.active_dashboard_mut() {
            for (slot, compiled) in d.widgets.iter_mut().zip(widgets.iter()) {
                *slot = compiled.clone();
            }
        }

        // Worksheet builder preview uses its own cache key.
        self.worksheet_preview_error = None;
        if let Some(sheet) = self.draft_worksheet.clone() {
            if let Some(ds) = self.dataset(&sheet.source_id).cloned() {
                match spec::worksheet_to_widget(&sheet, &ds.table_name) {
                    Ok(widget) => match self.engine.execute_widget(&ds.table_name, &widget) {
                        Ok((result, analytics, aliases)) => {
                            self.widget_results.insert(
                                format!("draft_{}", sheet.id),
                                (result, analytics, aliases),
                            );
                        }
                        Err(e) => {
                            self.worksheet_preview_error = Some(e.to_string());
                        }
                    },
                    Err(e) => {
                        self.worksheet_preview_error = Some(e.to_string());
                    }
                }
            } else {
                self.worksheet_preview_error =
                    Some("Select a dataset for this worksheet.".to_string());
            }
        }

        // Stale results were removed above, so failed widgets now show an
        // error/empty state instead of outdated data.
        self.dirty = false;
        self.layout_changed = false;
    }

    fn selected_widget(&mut self) -> Option<Widget> {
        if self.screen == Screen::Worksheet {
            return None;
        }
        let id = self.selected_widget.clone()?;
        self.active_dashboard()?
            .widgets
            .iter()
            .find(|w| w.id == id)
            .cloned()
    }

    fn commit_widget(&mut self, widget: &Widget) {
        if let Some(d) = self.active_dashboard_mut() {
            if let Some(slot) = d.widgets.iter_mut().find(|w| w.id == widget.id) {
                *slot = widget.clone();
                d.updated_at = chrono::Utc::now();
            }
        }
        self.dirty = true;
        self.schedule_dashboard_save();
    }

    /// Create a visual with sensible default fields for a dataset.
    fn make_widget(&mut self, ds_id: &str, kind: ChartType) -> Widget {
        let defs = self.columns(ds_id);
        let columns: Vec<String> = defs.iter().map(|c| c.name.clone()).collect();
        let numerics: Vec<String> = defs
            .iter()
            .filter(|c| c.dtype == crate::models::ColumnType::Number)
            .map(|c| c.name.clone())
            .collect();
        let mut widget = Widget::new(ds_id.to_string(), &columns);
        widget.kind = kind;
        if kind == ChartType::Scatter {
            if let Some(x) = numerics.first() {
                widget.encoding.x = vec![x.clone()];
                widget.encoding.y = vec![Measure::raw(numerics.get(1).unwrap_or(x).clone())];
            } else if columns.len() >= 2 {
                widget.encoding.y = vec![Measure::raw(columns[1].clone())];
            }
        } else if let Some(measure) = numerics.first() {
            widget.encoding.y = vec![Measure::new(measure)];
        }
        widget
    }

    fn add_widget(&mut self, kind: ChartType, cell: Option<(usize, usize)>) {
        if !self.ensure_dashboard() { return; }
        let ds_id = self
            .selected_dataset
            .clone()
            .or_else(|| self.datasets.first().map(|d| d.id.clone()));
        let Some(ds_id) = ds_id else {
            self.set_error("Import a dataset before adding visuals");
            return;
        };
        let mut widget = self.make_widget(&ds_id, kind);
        let sheet = Worksheet::from_widget(&widget);
        self.save_worksheet(&sheet);
        widget.worksheet_id = Some(sheet.id.clone());
        if let Some(ds) = self.dataset(&ds_id).cloned() {
            if let Ok(compiled) = spec::worksheet_to_widget(&sheet, &ds.table_name) {
                widget.kind = compiled.kind;
                widget.encoding = compiled.encoding;
                widget.format = compiled.format;
                widget.analytics = compiled.analytics;
                widget.query_mode = compiled.query_mode;
            }
        }
        let (x, y) = cell.unwrap_or_else(|| self.first_free_cell());
        widget.layout = WidgetLayout {
            x,
            y,
            w: 8,
            h: 10,
        };
        let id = widget.id.clone();
        if let Some(d) = self.active_dashboard_mut() {
            d.widgets.push(widget);
            d.updated_at = chrono::Utc::now();
        }
        self.selected_widget = Some(id.clone());
        self.right_tab = RightTab::Format;
        let tiled = self
            .active_dashboard()
            .map(|d| d.mode == DashboardMode::Tiled)
            .unwrap_or(false);
        if tiled {
            self.tiled_add_widget(&id);
        }
        self.dirty = true;
        self.schedule_dashboard_save();
    }

    /// Place a saved worksheet on the active dashboard as a new instance.
    fn add_worksheet_to_dashboard(&mut self, sheet_id: &str, cell: Option<(usize, usize)>) {
        if !self.ensure_dashboard() { return; }
        let Some(sheet) = self.worksheet(sheet_id).cloned() else {
            self.set_error("Worksheet not found");
            return;
        };
        let (x, y) = cell.unwrap_or_else(|| self.first_free_cell());
        let mut widget = Widget::new(sheet.source_id.clone(), &[]);
        widget.title = sheet.name.clone();
        widget.worksheet_id = Some(sheet.id.clone());
        widget.layout = WidgetLayout {
            x,
            y,
            w: 8,
            h: 10,
        };
        let id = widget.id.clone();
        if let Some(d) = self.active_dashboard_mut() {
            d.widgets.push(widget);
            d.updated_at = chrono::Utc::now();
        }
        self.selected_widget = Some(id.clone());
        let tiled = self
            .active_dashboard()
            .map(|d| d.mode == DashboardMode::Tiled)
            .unwrap_or(false);
        if tiled {
            self.tiled_add_widget(&id);
        }
        self.dirty = true;
        self.schedule_dashboard_save();
    }

    /// Add a worksheet from a completed sidebar drag-drop.
    /// Uses a placement decided at drop time so the instance lands in the
    /// correct slot (Metabase-style: drop where you see the preview).
    fn add_worksheet_from_drop(&mut self, sheet_id: &str, placement: DropPlacement) {
        match placement {
            DropPlacement::TiledInsert(pos) => {
                self.add_worksheet_to_dashboard_at_position(sheet_id, pos)
            }
            DropPlacement::Grid(x, y) => self.add_worksheet_to_dashboard(sheet_id, Some((x, y))),
        }
    }

    /// Insert a worksheet instance at a specific position in the tiled flow.
    fn add_worksheet_to_dashboard_at_position(&mut self, sheet_id: &str, insert_at: usize) {
        if !self.ensure_dashboard() {
            return;
        }
        let Some(sheet) = self.worksheet(sheet_id).cloned() else {
            self.set_error("Worksheet not found");
            return;
        };
        let mut widget = Widget::new(sheet.source_id.clone(), &[]);
        widget.title = sheet.name.clone();
        widget.worksheet_id = Some(sheet.id.clone());
        widget.layout = WidgetLayout {
            x: 0,
            y: insert_at,
            w: 8,
            h: 10,
        };
        let id = widget.id.clone();
        if let Some(d) = self.active_dashboard_mut() {
            if insert_at >= d.widgets.len() {
                d.widgets.push(widget);
            } else {
                d.widgets.insert(insert_at, widget);
            }
            d.updated_at = chrono::Utc::now();
        }
        self.selected_widget = Some(id.clone());
        let tiled = self
            .active_dashboard()
            .map(|d| d.mode == DashboardMode::Tiled)
            .unwrap_or(false);
        if tiled {
            // Keep the layout tree in the same order as the widgets vector,
            // otherwise the widget appears at the bottom regardless of where
            // it was dropped (the tiled renderer uses children order).
            self.tiled_add_widget_at(&id, Some(insert_at));
        }
        self.dirty = true;
        self.schedule_dashboard_save();
    }

    fn first_free_cell(&self) -> (usize, usize) {
        let Some(d) = self.active_dashboard() else {
            return (0, 0);
        };
        // Collect occupied row bands in one pass with saturating math, then
        // scan for the first gap. Avoids the old fixed 500-row ceiling that
        // caused new worksheets to stack on occupied rows in big dashboards.
        let bands: Vec<(usize, usize)> = d.widgets.iter()
            .filter(|w| w.layout.x < 8 && w.layout.x.saturating_add(w.layout.w) > 0)
            .map(|w| (w.layout.y, w.layout.y.saturating_add(w.layout.h)))
            .collect();
        let mut row = 0usize;
        loop {
            let occupied = bands.iter().any(|&(start, end)| start <= row && row < end);
            if !occupied {
                return (0, row);
            }
            row = row.saturating_add(1);
            // Generous safety bound: one widget can be at most 100 rows tall.
            if row > 100_000 {
                return (0, row);
            }
        }
    }

    fn export_bitool(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("BiTool dashboard", &["bitool"])
            .set_file_name("dashboard.bitool")
            .save_file()
        else {
            return;
        };
        let sources: Vec<BitoolSource> = self
            .datasets
            .iter()
            .map(|ds| BitoolSource {
                id: ds.id.clone(),
                name: ds.name.clone(),
                file_name: original_file_name(ds),
                columns: ds.columns.clone(),
                row_count: ds.row_count,
            })
            .collect();
        let title = self
            .active_dashboard()
            .map(|d| d.title.clone())
            .unwrap_or_else(|| "BiTool export".to_string());
        let file = BitoolFile {
            version: 1,
            title,
            sources,
            dashboards: self.dashboards.clone(),
        };
        match serde_json::to_string_pretty(&file) {
            Ok(json) => match std::fs::write(&path, json) {
                Ok(()) => self.set_info(format!("Exported {}", path.display())),
                Err(e) => self.set_error(format!("Could not export: {}", e)),
            },
            Err(e) => self.set_error(format!("Could not serialize: {}", e)),
        }
    }

    fn import_bitool(&mut self, path: &Path) {
        let data = match std::fs::read_to_string(path) {
            Ok(d) => d,
            Err(e) => {
                self.set_error(format!("Could not read .bitool file: {}", e));
                return;
            }
        };
        let file: BitoolFile = match serde_json::from_str(&data) {
            Ok(f) => f,
            Err(e) => {
                self.set_error(format!("Invalid .bitool file: {}", e));
                return;
            }
        };

        let mut id_map: HashMap<String, String> = HashMap::new();
        for source in &file.sources {
            let candidates = [
                self.upload_dir.join(&source.file_name),
                path.parent()
                    .map(|p| p.join(&source.file_name))
                    .unwrap_or_default(),
            ];
            let Some(found) = candidates.iter().find(|p| p.exists()) else {
                self.set_error(format!(
                    "Missing source file '{}' — keep it next to the .bitool file",
                    source.file_name
                ));
                continue;
            };
            if let Some(new_id) = self.import_file(found) {
                id_map.insert(source.id.clone(), new_id);
            }
        }

        let mut imported = 0;
        for mut dashboard in file.dashboards {
            if self.dashboards.iter().any(|d| d.id == dashboard.id) {
                dashboard.id = uuid::Uuid::new_v4().to_string();
            }
            dashboard.normalize();
            for widget in &mut dashboard.widgets {
                if let Some(new_id) = id_map.get(&widget.dataset_id) {
                    widget.dataset_id = new_id.clone();
                }
                widget.id = uuid::Uuid::new_v4().to_string();
            }
            dashboard.updated_at = chrono::Utc::now();
            if self
                .runtime
                .block_on(db::insert_dashboard(&self.db, &dashboard))
                .is_ok()
            {
                self.dashboards.push(dashboard);
                imported += 1;
            }
        }
        self.active_dashboard = self.dashboards.first().map(|d| d.id.clone());
        self.dirty = true;
        self.set_info(format!(
            "Imported {} dashboard(s), {} dataset(s)",
            imported,
            id_map.len()
        ));
    }
}

fn original_file_name(ds: &Dataset) -> String {
    let name = Path::new(&ds.file_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "data.csv".to_string());
    let prefix = format!("{}_", ds.id);
    name.strip_prefix(&prefix).unwrap_or(&name).to_string()
}

impl eframe::App for BiToolApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        for file in &raw_input.dropped_files {
            if let Some(path) = &file.path {
                self.pending_drops.push(path.clone());
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.theme_dark {
            ctx.set_visuals(egui::Visuals::dark());
        } else {
            ctx.set_visuals(egui::Visuals::light());
        }

        let drops = std::mem::take(&mut self.pending_drops);
        for path in drops {
            self.import_file(&path);
        }

        if self.dirty || self.layout_changed {
            self.refresh_widgets();
        }

        self.ui_top_bar(ctx);
        self.ui_filmstrip(ctx);
        self.ui_left_sidebar(ctx);
        self.ui_right_pane(ctx);

        match self.screen {
            Screen::Data => self.ui_data_screen(ctx),
            Screen::Dashboard => self.ui_dashboard(ctx),
            Screen::Worksheet => self.ui_worksheet(ctx),
            Screen::SqlLab => self.ui_sql_lab(ctx),
            Screen::Settings => self.ui_settings(ctx),
        }

        self.ui_status_strip(ctx);

        if let Some(deadline) = self.dashboard_save_deadline {
            if self.auto_save {
                if std::time::Instant::now() >= deadline {
                    self.persist_dashboard_silently();
                } else {
                    ctx.request_repaint_after(deadline.saturating_duration_since(std::time::Instant::now()));
                }
            } else {
                self.dashboard_save_deadline = None;
            }
        }

        // Shelf/mark edits happen while the UI is being drawn. Their query
        // runs at the start of the following frame, so explicitly request it;
        // otherwise a worksheet can show the selected Bar mark but no preview
        // until the user moves the mouse or clicks something else.
        if self.dirty || self.layout_changed {
            ctx.request_repaint();
        }

        if let Some((text, is_error)) = &self.message {
            let text = text.clone();
            let is_error = *is_error;
            egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if is_error {
                        ui.colored_label(egui::Color32::from_rgb(220, 160, 0), "⚠");
                    } else {
                        ui.colored_label(egui::Color32::from_rgb(120, 200, 120), "✓");
                    }
                    ui.label(&text);
                    if ui.button("Dismiss").clicked() {
                        self.message = None;
                    }
                });
            });
        }
    }
}

impl BiToolApp {
    fn schedule_dashboard_save(&mut self) {
        if self.auto_save {
            self.dashboard_save_deadline = Some(std::time::Instant::now() + std::time::Duration::from_millis(700));
        }
    }

    fn create_dashboard(&mut self) {
        if self.dashboard_save_deadline.is_some() {
            self.persist_dashboard_silently();
        }
        let dashboard = Dashboard::new("Untitled dashboard");
        let id = dashboard.id.clone();
        match self.runtime.block_on(db::insert_dashboard(&self.db, &dashboard)) {
            Ok(()) => {
                self.dashboards.push(dashboard);
                self.active_dashboard = Some(id);
                self.selected_widget = None;
                self.selected_widgets.clear();
                self.screen = Screen::Dashboard;
                self.set_info("Dashboard created");
            }
            Err(e) => self.set_error(format!("Could not create dashboard: {}", e)),
        }
    }

    fn ensure_dashboard(&mut self) -> bool {
        if self.active_dashboard().is_some() { true } else {
            self.create_dashboard();
            self.active_dashboard().is_some()
        }
    }

    fn persist_dashboard_silently(&mut self) {
        let Some(mut dashboard) = self.active_dashboard().cloned() else {
            self.dashboard_save_deadline = None;
            return;
        };
        dashboard.updated_at = chrono::Utc::now();
        match self.runtime.block_on(db::insert_dashboard(&self.db, &dashboard)) {
            Ok(()) => {
                if let Some(slot) = self.dashboards.iter_mut().find(|d| d.id == dashboard.id) {
                    *slot = dashboard;
                }
                self.dashboard_save_deadline = None;
            }
            Err(e) => {
                self.dashboard_save_deadline = None;
                self.set_error(format!("Auto-save failed: {}", e));
            }
        }
    }

    fn ui_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("BiTool").color(egui::Color32::from_rgb(0, 163, 224)));
                ui.label(egui::RichText::new("local analytics studio").weak());
                ui.separator();
                if ui.button("＋ Import file").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "Data files",
                            &["csv", "tsv", "txt", "xlsx", "xls", "parquet", "json", "jsonl"],
                        )
                        .pick_file()
                    {
                        self.import_file(&path);
                    }
                }
                if ui.button("Export .bitool").clicked() {
                    self.export_bitool();
                }
                if ui.button("Open .bitool").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("BiTool dashboard", &["bitool"])
                        .pick_file()
                    {
                        self.import_bitool(&path);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("100% local · no signup · no cloud").weak());
                });
            });
        });
    }

    fn ui_data_screen(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Data sources");
            ui.label(egui::RichText::new("Imported files are available to every worksheet.").weak());
            ui.separator();
            if let Some(id) = self.selected_dataset.clone() {
                if let Some(ds) = self.dataset(&id).cloned() {
                    ui.horizontal(|ui| {
                        ui.strong(&ds.name);
                        ui.label(egui::RichText::new(format!("{} rows · {} columns", ds.row_count, ds.columns.len())).weak());
                    });
                }
            }
            ui.separator();
            if let Some(result) = &self.preview {
                draw_plain_table(ui, result);
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label("Import a CSV or Excel file from the left sidebar.");
                });
            }
        });
    }

    fn ui_filmstrip(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("filmstrip").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let tabs = [
                    ("📁 Data Sources", Screen::Data),
                    ("🎨 Worksheets", Screen::Worksheet),
                    ("📊 Dashboards", Screen::Dashboard),
                ];
                for (label, screen) in tabs {
                    if ui
                        .selectable_label(self.screen == screen, label)
                        .clicked()
                    {
                        self.screen = screen;
                        if screen == Screen::Worksheet && self.draft_worksheet.is_none() {
                            if let Some(ds_id) = self
                                .selected_dataset
                                .clone()
                                .or_else(|| self.datasets.first().map(|d| d.id.clone()))
                            {
                                self.draft_worksheet = Some(Worksheet::new("New worksheet", ds_id));
                            }
                        }
                    }
                }
                ui.separator();
                ui.label(
                    egui::RichText::new(format!(
                        "{} sources · {} worksheets · {} dashboards",
                        self.datasets.len(),
                        self.worksheets.len(),
                        self.dashboards.len()
                    ))
                    .small()
                    .weak(),
                );
            });
        });
    }

    fn ui_status_strip(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_strip").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let rows: usize = self.widget_results.values().map(|(r, _, _)| r.rows.len()).sum();
                let ms: u64 = self
                    .widget_results
                    .values()
                    .map(|(r, _, _)| r.execution_time_ms)
                    .sum();
                let filters: usize = self
                    .active_dashboard()
                    .map(|d| {
                        d.widgets
                            .iter()
                            .map(|w| {
                                w.encoding.filters.len() + w.transform.row_filters.len()
                            })
                            .sum()
                    })
                    .unwrap_or(0);
                let mode = self
                    .active_dashboard()
                    .map(|d| d.mode.label())
                    .unwrap_or("—");
                ui.label(egui::RichText::new(format!("{} rows", rows)).small().weak());
                ui.separator();
                ui.label(egui::RichText::new(format!("{} ms total query time", ms)).small().weak());
                ui.separator();
                ui.label(egui::RichText::new(format!("{} active filters", filters)).small().weak());
                ui.separator();
                ui.label(egui::RichText::new(format!("Canvas: {}", mode)).small().weak());
            });
        });
    }

    fn ui_left_sidebar(&mut self, ctx: &egui::Context) {
        let width = if self.sidebar_expanded { 280.0 } else { 52.0 };
        egui::SidePanel::left("left_sidebar")
            .resizable(false)
            .exact_width(width)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(if self.sidebar_expanded { "«" } else { "»" }).clicked() {
                        self.sidebar_expanded = !self.sidebar_expanded;
                    }
                    if self.sidebar_expanded {
                        ui.strong("BiTool");
                    }
                });
                ui.separator();

                if !self.sidebar_expanded {
                    if ui.button("📁").clicked() {
                        self.sidebar_expanded = true;
                    }
                    if ui.button("📊").clicked() {
                        self.screen = Screen::Dashboard;
                    }
                    if ui.button("🎨").clicked() {
                        // Match the expanded sidebar behaviour: initialize a
                        // draft from the active or first worksheet.
                        if self.draft_worksheet.is_none() {
                            if let Some(ws) = self.worksheet(
                                self.active_worksheet.as_deref()
                                    .unwrap_or_else(|| self.worksheets.first().map(|w| w.id.as_str()).unwrap_or("")),
                            ).cloned() {
                                self.draft_worksheet = Some(ws);
                            }
                        }
                        self.screen = Screen::Worksheet;
                    }
                    if ui.button("🛠").clicked() {
                        self.screen = Screen::SqlLab;
                    }
                    if ui.button("⚙").clicked() {
                        self.screen = Screen::Settings;
                    }
                    return;
                }

                egui::ScrollArea::vertical().id_salt("data_sources").show(ui, |ui| {
                    ui.strong("Data sources");
                    if ui.button("＋ Import CSV / Excel").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter(
                                "Data files",
                                &["csv", "tsv", "txt", "xlsx", "xls", "parquet", "json", "jsonl"],
                            )
                            .pick_file()
                        {
                            self.import_file(&path);
                        }
                    }
                    ui.label(egui::RichText::new("Tip: drag a CSV onto the window").small().weak());
                    ui.add_space(6.0);
                    let ids: Vec<String> = self.datasets.iter().map(|d| d.id.clone()).collect();
                    for id in ids {
                        let ds = self.dataset(&id).unwrap().clone();
                        let selected = self.selected_dataset.as_deref() == Some(id.as_str());
                        if ui.selectable_label(selected, &ds.name).clicked() && !selected {
                            self.select_dataset(&id);
                        }
                        ui.label(
                            egui::RichText::new(format!("{} rows · {} cols", ds.row_count, ds.columns.len()))
                                .small()
                                .weak(),
                        );
                        if self.confirm_delete_dataset.as_deref() == Some(id.as_str()) {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("Delete?").small().color(egui::Color32::from_gray(160)));
                                if ui.small_button("Yes").clicked() {
                                    self.delete_dataset(&id);
                                    self.confirm_delete_dataset = None;
                                }
                                if ui.small_button("No").clicked() {
                                    self.confirm_delete_dataset = None;
                                }
                            });
                        } else if ui.small_button("Remove").clicked() {
                            self.confirm_delete_dataset = Some(id.clone());
                        }
                    }

                    ui.separator();
                    ui.strong("Workspace");
                    if ui.selectable_label(self.screen == Screen::Dashboard, "📊 Dashboards").clicked() {
                        self.screen = Screen::Dashboard;
                    }
                    if ui.selectable_label(self.screen == Screen::Worksheet, "🎨 Worksheet builder").clicked() {
                        self.screen = Screen::Worksheet;
                        if self.draft_worksheet.is_none() {
                            if let Some(ds_id) = self
                                .selected_dataset
                                .clone()
                                .or_else(|| self.datasets.first().map(|d| d.id.clone()))
                            {
                                self.draft_worksheet = Some(Worksheet::new("New worksheet", ds_id));
                            }
                        }
                    }
                    if ui.selectable_label(self.screen == Screen::SqlLab, "🛠 SQL Lab").clicked() {
                        self.screen = Screen::SqlLab;
                    }
                    if ui.selectable_label(self.screen == Screen::Settings, "⚙ Settings").clicked() {
                        self.screen = Screen::Settings;
                    }

                    ui.separator();
                    ui.strong(format!("Worksheets ({})", self.worksheets.len()));
                    let sheet_ids: Vec<String> = self.worksheets.iter().map(|w| w.id.clone()).collect();
                    for id in sheet_ids {
                        let sheet = self.worksheet(&id).unwrap().clone();
                        ui.horizontal(|ui| {
                            // Visible drag grip — colored, larger, clearly draggable.
                            let grip = ui.add(
                                egui::Button::new("⠿").fill(egui::Color32::from_rgb(0, 163, 224))
                                    .min_size(egui::vec2(24.0, 24.0)),
                            );
                            grip.on_hover_text("Drag onto the dashboard to add an instance");
                            // Single widget: click the name to open the worksheet builder,
                            // drag the grip to add an instance to the dashboard.
                            let drag_resp = ui.dnd_drag_source(
                                ui.id().with(("worksheet", &id)),
                                WorksheetPayload(id.clone()),
                                |ui| {
                                    let is_active = self.active_worksheet.as_deref() == Some(id.as_str());
                                    let _ = ui.selectable_label(
                                        is_active,
                                        egui::RichText::new(&sheet.name).strong().size(13.0),
                                    );
                                },
                            );
                            let clicked = drag_resp.response.clicked();
                            drag_resp.response.on_hover_text("Click to open builder · drag grip to add to dashboard");
                            if clicked {
                                self.active_worksheet = Some(id.clone());
                                self.draft_worksheet = Some(sheet.clone());
                                self.screen = Screen::Worksheet;
                                self.dirty = true;
                            }
                            if ui.small_button("✕").on_hover_text("Delete this worksheet").clicked() {
                                let references = self.dashboards.iter().filter(|d| d.widgets.iter().any(|w| w.worksheet_id.as_deref() == Some(id.as_str()))).count();
                                if references > 0 {
                                    self.set_error(format!("This worksheet is used by {} dashboard(s). Remove it from those dashboards first.", references));
                                } else {
                                    match self.runtime.block_on(db::delete_worksheet(&self.db, &id)) {
                                        Ok(()) => {
                                            self.worksheets.retain(|w| w.id != id);
                                            if self.active_worksheet.as_deref() == Some(id.as_str()) {
                                                self.active_worksheet = None;
                                                self.draft_worksheet = None;
                                            }
                                        }
                                        Err(e) => self.set_error(format!("Could not delete worksheet: {}", e)),
                                    }
                                }
                            }
                        });
                    }
                    if ui.button("＋ New worksheet").clicked() {
                        // Auto-save the current draft before creating a new one.
                        if let Some(current) = self.draft_worksheet.clone() {
                            let has_content = current.name != "New worksheet"
                                || !current.shelves.columns.is_empty()
                                || !current.shelves.rows.is_empty()
                                || !current.shelves.filters.is_empty();
                            if has_content {
                                self.save_worksheet(&current);
                            }
                        }
                        if let Some(ds_id) = self
                            .selected_dataset
                            .clone()
                            .or_else(|| self.datasets.first().map(|d| d.id.clone()))
                        {
                            let sheet = Worksheet::new("New worksheet", ds_id);
                            self.active_worksheet = Some(sheet.id.clone());
                            self.draft_worksheet = Some(sheet);
                            self.screen = Screen::Worksheet;
                        } else {
                            self.set_error("Import a dataset before creating a worksheet");
                        }
                    }

                    ui.separator();
                    ui.strong("Dashboards");
                    let ids: Vec<String> = self.dashboards.iter().map(|d| d.id.clone()).collect();
                    for id in ids {
                        let d = self.dashboards.iter().find(|d| d.id == id).unwrap();
                        let selected = self.active_dashboard.as_deref() == Some(id.as_str());
                        if ui.selectable_label(selected, &d.title).clicked() {
                            if self.dashboard_save_deadline.is_some() {
                                self.persist_dashboard_silently();
                            }
                            self.active_dashboard = Some(id.clone());
                            self.selected_widget = None;
                            self.selected_widgets.clear();
                            self.screen = Screen::Dashboard;
                        }
                    }
                    if ui.button("＋ New dashboard").clicked() {
                        self.create_dashboard();
                    }
                });
            });
    }

    // ------------------------------------------------------------------
    // Right pane
    // ------------------------------------------------------------------

    fn ui_right_pane(&mut self, ctx: &egui::Context) {
        if self.screen != Screen::Dashboard {
            return;
        }
        if !self.show_right_pane {
            return;
        }
        let Some(widget) = self.selected_widget() else { return };
        let mut widget = widget;

        egui::SidePanel::right("right_pane")
            .resizable(true)
            .default_width(340.0)
            .min_width(280.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("Visual settings");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✕").on_hover_text("Close visual settings").clicked() {
                            self.show_right_pane = false;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.right_tab, RightTab::Data, "📋 Data");
                    ui.selectable_value(&mut self.right_tab, RightTab::Build, "📈 Build");
                    ui.selectable_value(&mut self.right_tab, RightTab::Format, "🎨 Format");
                });
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.right_tab, RightTab::Analytics, "📊 Analytics");
                    ui.selectable_value(&mut self.right_tab, RightTab::Transform, "🔧 Transform");
                });
                ui.separator();

                match self.right_tab {
                    RightTab::Data => self.ui_data_tab(ui, &widget),
                    RightTab::Build => self.ui_build_tab(ui, &mut widget),
                    RightTab::Format => self.ui_format_tab(ui, &mut widget),
                    RightTab::Analytics => self.ui_analytics_tab(ui, &mut widget),
                    RightTab::Transform => self.ui_transform_tab(ui, &mut widget),
                }
            });

        let changed = self
            .selected_widget()
            .map(|original| format!("{:?}", original) != format!("{:?}", widget))
            .unwrap_or(false);
        if changed {
            self.commit_widget(&widget);
        }
    }

    fn ui_data_tab(&mut self, ui: &mut egui::Ui, widget: &Widget) {
        ui.label(egui::RichText::new("Fields in the selected dataset").weak());
        ui.add(
            egui::TextEdit::singleline(&mut self.field_search)
                .hint_text("Search fields…")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.0);
        egui::ScrollArea::vertical().id_salt("field_search").show(ui, |ui| {
            let cols = self.columns(&widget.dataset_id);
            for col in cols {
                if !self.field_search.is_empty()
                    && !col.name.to_lowercase().contains(&self.field_search.to_lowercase())
                {
                    continue;
                }
                let color = match col.dtype {
                    crate::models::ColumnType::Number => egui::Color32::from_rgb(0, 163, 224),
                    crate::models::ColumnType::Date => egui::Color32::from_rgb(40, 199, 111),
                    crate::models::ColumnType::Text => egui::Color32::from_rgb(245, 166, 35),
                    _ => egui::Color32::GRAY,
                };
                ui.dnd_drag_source(ui.id().with(&col.name), FieldPayload(col.name.clone()), |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_gray(38))
                        .rounding(4.0)
                        .inner_margin(egui::vec2(6.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("●").color(color));
                                ui.label(&col.name);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(egui::RichText::new(col.dtype.label()).small().weak());
                                });
                            });
                            if !col.sample.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!("e.g. {}", truncate(&col.sample, 28)))
                                        .small()
                                        .weak(),
                                );
                            }
                        });
                });
            }
        });
    }

    fn ui_build_tab(&mut self, ui: &mut egui::Ui, widget: &mut Widget) {
        if widget.worksheet_id.is_some() {
            ui.colored_label(
                egui::Color32::from_gray(160),
                "This visual is a worksheet instance — edit its shelves in the Worksheet builder.",
            );
            ui.separator();
        }
        ui.strong("Chart type");
        ui.horizontal_wrapped(|ui| {
            for kind in ChartType::ALL {
                let selected = widget.kind == kind;
                ui.dnd_drag_source(ui.id().with(("chart", kind as u8)), ChartPayload(kind), |ui| {
                    if ui
                        .selectable_label(selected, format!("{} {}", kind.icon(), kind.label()))
                        .clicked()
                    {
                        widget.kind = kind;
                        widget.format.title.text = kind.label().to_string();
                    }
                });
            }
        });
        ui.label(egui::RichText::new("Click to change type, or drag onto the canvas").small().weak());
        ui.separator();

        ui.horizontal(|ui| {
            ui.label("Title");
            ui.text_edit_singleline(&mut widget.format.title.text);
        });
        ui.horizontal(|ui| {
            ui.label("Dataset");
            let ds_name = self
                .dataset(&widget.dataset_id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "—".to_string());
            egui::ComboBox::from_id_salt("dataset_picker")
                .selected_text(ds_name)
                .show_ui(ui, |ui| {
                    let options: Vec<(String, String)> = self
                        .datasets
                        .iter()
                        .map(|ds| (ds.id.clone(), ds.name.clone()))
                        .collect();
                    let mut picked: Option<String> = None;
                    for (id, name) in &options {
                        if ui.selectable_label(widget.dataset_id == *id, name).clicked() {
                            picked = Some(id.clone());
                        }
                    }
                    if let Some(id) = picked {
                        widget.dataset_id = id.clone();
                        widget.encoding = Encoding::default();
                        let cols: Vec<String> = self.columns(&id).into_iter().map(|c| c.name).collect();
                        if let Some(c) = cols.first() {
                            widget.encoding.x = vec![c.clone()];
                            widget.encoding.y = vec![Measure::new(c)];
                        }
                    }
                });
        });
        ui.separator();

        let zones: Vec<&str> = widget.kind.zones().to_vec();
        // Use the widget's own dataset (which the picker may have just changed),
        // not the global selection — otherwise click-to-add offers columns
        // from the wrong dataset and the query fails.
        let picker_id = widget.dataset_id.clone();
        let available: Vec<String> = self
            .columns(&picker_id)
            .into_iter()
            .map(|c| c.name)
            .collect();

        for zone in zones {
            self.ui_drop_zone(ui, widget, zone, &available);
        }

        ui.separator();
        ui.strong("Row limit");
        ui.add(egui::Slider::new(&mut widget.limit, 10..=5000));
    }

    fn ui_drop_zone(&self, ui: &mut egui::Ui, widget: &mut Widget, zone: &str, available: &[String]) {
        let target = zone_target(zone, widget.kind);
        let label = format!("{} · {}", zone, target.label());
        let assigned = zone_values(widget, target);

        let frame = egui::Frame::none()
            .fill(egui::Color32::from_gray(32))
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(70)))
            .rounding(5.0)
            .inner_margin(egui::vec2(6.0, 6.0));
        let (_inner, dropped) = ui.dnd_drop_zone::<FieldPayload, _>(frame, |ui| {
            ui.label(egui::RichText::new(&label).small().strong());
            if assigned.is_empty() {
                ui.label(egui::RichText::new("Drop a field here (or use the picker)").small().weak());
            } else {
                ui.horizontal_wrapped(|ui| {
                    for field in assigned {
                        if ui.small_button(format!("{} ✕", field)).clicked() {
                            remove_from_zone(widget, target, &field);
                        }
                    }
                });
            }
        });
        let assigned_after = zone_values(widget, target);
        if let Some(payload) = dropped {
            let field = payload.0.clone();
            if !assigned_after.contains(&field) {
                push_to_zone(widget, target, field, available);
            }
        }

        // Click-to-add fallback.
        let mut selected = assigned_after.first().cloned().unwrap_or_default();
        egui::ComboBox::from_id_salt(ui.id().with(("zone", zone)))
            .selected_text(if selected.is_empty() { "Add field…" } else { &selected })
            .width(150.0)
            .show_ui(ui, |ui| {
                for field in available {
                    if ui.selectable_label(selected == *field, field).clicked() {
                        selected = field.clone();
                    }
                }
            });
        if !selected.is_empty() {
            ui.horizontal(|ui| {
                if ui.small_button("＋ Add").clicked() {
                    if !zone_values(widget, target).contains(&selected) {
                        push_to_zone(widget, target, selected.clone(), available);
                    }
                }
            });
        }
    }

    fn ui_format_tab(&mut self, ui: &mut egui::Ui, widget: &mut Widget) {
        let f = &mut widget.format;
        egui::CollapsingHeader::new("General").default_open(true).show(ui, |ui| {
            ui.checkbox(&mut f.title.show, "Show title");
            ui.horizontal(|ui| {
                ui.label("Title");
                ui.text_edit_singleline(&mut f.title.text);
            });
            ui.add(egui::Slider::new(&mut f.title.font_size, 10.0..=32.0).text("Font size"));
            color_row(ui, "Title color", &mut f.title.color);
            // Don't mutate the widget just by opening the tab: a temporary
            // owned value avoids a spurious dirty flag / autosave. Only write
            // back when the user actually edits the color.
            let original_bg = f.background.clone();
            let mut bg = original_bg.clone().unwrap_or_else(|| "#1e1e1e".to_string());
            color_row(ui, "Background", &mut bg);
            if Some(bg.clone()) != original_bg {
                f.background = Some(bg);
            }
        });

        egui::CollapsingHeader::new("X-axis").show(ui, |ui| axis_ui(ui, &mut f.x_axis));
        egui::CollapsingHeader::new("Y-axis").show(ui, |ui| axis_ui(ui, &mut f.y_axis));

        egui::CollapsingHeader::new("Data labels").show(ui, |ui| {
            ui.checkbox(&mut f.data_labels.show, "Show data labels");
            combo_enum!(ui, "label_pos", f.data_labels.position, LabelPosition::ALL, LabelPosition::label);
            combo_enum!(ui, "label_fmt", f.data_labels.format, NumberFormat::ALL, NumberFormat::label);
            ui.add(egui::Slider::new(&mut f.data_labels.font_size, 8.0..=24.0).text("Font size"));
            color_row(ui, "Color", &mut f.data_labels.color);
            ui.checkbox(&mut f.data_labels.background, "Background box");
            ui.checkbox(&mut f.data_labels.overlap_hide, "Hide overlapping labels");
        });

        egui::CollapsingHeader::new("Legend").show(ui, |ui| {
            ui.checkbox(&mut f.legend.show, "Show legend");
            combo_enum!(ui, "legend_pos", f.legend.position, LegendPosition::ALL, LegendPosition::label);
        });

        egui::CollapsingHeader::new("Tooltip").show(ui, |ui| {
            ui.checkbox(&mut f.tooltip.show, "Show tooltip");
        });

        egui::CollapsingHeader::new("Plot area / shapes").show(ui, |ui| {
            ui.add(egui::Slider::new(&mut f.plot.bar_width, 0.1..=1.0).text("Bar width"));
            ui.add(egui::Slider::new(&mut f.plot.line_width, 0.5..=8.0).text("Line width"));
            ui.checkbox(&mut f.plot.markers, "Show markers");
            ui.add(egui::Slider::new(&mut f.plot.marker_size, 1.0..=12.0).text("Marker size"));
            ui.checkbox(&mut f.plot.fill, "Fill area");
            combo_enum!(ui, "interpolation", f.plot.interpolation, crate::models::Interpolation::ALL, crate::models::Interpolation::label);
            ui.checkbox(&mut f.plot.stacked, "Stack bars");
        });

        egui::CollapsingHeader::new("Series colors").show(ui, |ui| {
            ui.label(egui::RichText::new("Palette used by this visual").small().weak());
            for (i, color) in f.colors.iter_mut().enumerate() {
                color_row(ui, &format!("Series {}", i + 1), color);
            }
            if ui.button("Reset palette").clicked() {
                f.colors = crate::models::default_palette();
            }
        });
    }

    fn ui_analytics_tab(&mut self, ui: &mut egui::Ui, widget: &mut Widget) {
        let a = &mut widget.analytics;
        egui::CollapsingHeader::new("Trend line").show(ui, |ui| {
            let mut enabled = a.trend.is_some();
            if ui.checkbox(&mut enabled, "Enable trend line").clicked() {
                a.trend = if enabled {
                    Some(TrendConfig::default())
                } else {
                    None
                };
            }
            if let Some(trend) = &mut a.trend {
                combo_enum!(ui, "trend_model", trend.model, TrendModel::ALL, TrendModel::label);
                if trend.model == TrendModel::Poly {
                    ui.add(egui::Slider::new(&mut trend.degree, 1..=6).text("Degree"));
                }
                ui.checkbox(&mut trend.show_r2, "Show R²");
                ui.add(egui::Slider::new(&mut trend.series, 0..=5).text("Series index"));
            }
        });

        egui::CollapsingHeader::new("Reference lines").default_open(true).show(ui, |ui| {
            let mut remove_at = None;
            for (i, line) in a.ref_lines.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    combo_enum!(ui, "ref_kind", line.kind, RefKind::ALL, RefKind::label);
                    if ui.small_button("✕").clicked() {
                        remove_at = Some(i);
                    }
                });
                if line.kind == RefKind::Constant {
                    ui.add(egui::DragValue::new(&mut line.value).speed(1.0).prefix("Value: "));
                }
                color_row(ui, "Color", &mut line.color);
                ui.text_edit_singleline(&mut line.label);
                ui.separator();
            }
            if let Some(i) = remove_at {
                a.ref_lines.remove(i);
            }
            if ui.button("＋ Add reference line").clicked() {
                a.ref_lines.push(RefLineConfig::default());
            }
        });

        egui::CollapsingHeader::new("Conditional formatting").show(ui, |ui| {
            let mut remove_at = None;
            for (i, rule) in a.conditional.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut rule.field);
                    combo_enum!(ui, "cond_op", rule.op, COND_OP_ALL, crate::models::CmpOp::label);
                    ui.add(egui::DragValue::new(&mut rule.value).speed(1.0));
                    if ui.small_button("✕").clicked() {
                        remove_at = Some(i);
                    }
                });
                color_row(ui, "Color", &mut rule.color);
                ui.separator();
            }
            if let Some(i) = remove_at {
                a.conditional.remove(i);
            }
            if ui.button("＋ Add rule").clicked() {
                a.conditional.push(CondRule::default());
            }
        });
    }

    fn ui_transform_tab(&mut self, ui: &mut egui::Ui, widget: &mut Widget) {
        let t = &mut widget.transform;
        let columns: Vec<String> = self
            .columns(&widget.dataset_id)
            .into_iter()
            .map(|c| c.name)
            .collect();

        ui.strong("Sort");
        let mut sort_field = t.sort.as_ref().map(|s| s.field.clone()).unwrap_or_default();
        egui::ComboBox::from_id_salt("sort_field")
            .selected_text(if sort_field.is_empty() { "No sorting" } else { &sort_field })
            .show_ui(ui, |ui| {
                for c in &columns {
                    if ui.selectable_label(sort_field == *c, c).clicked() {
                        sort_field = c.clone();
                    }
                }
            });
        if sort_field.is_empty() {
            t.sort = None;
        } else {
            let ascending = t.sort.as_ref().map(|s| s.ascending).unwrap_or(true);
            let mut sort = SortConfig { field: sort_field, ascending };
            ui.checkbox(&mut sort.ascending, "Ascending");
            t.sort = Some(sort);
        }

        ui.separator();
        ui.strong("Top N");
        let mut top = t.top_n.unwrap_or(0);
        ui.add(egui::Slider::new(&mut top, 0..=5000).text("Rows (0 = all)"));
        t.top_n = if top == 0 { None } else { Some(top) };

        ui.separator();
        ui.strong("Row filters");
        for (i, filter) in t.row_filters.iter_mut().enumerate() {
            self.ui_filter_row(ui, filter, &columns);
            if ui.small_button(format!("Remove filter {}", i + 1)).clicked() {
                t.row_filters.remove(i);
                break;
            }
            ui.separator();
        }
        if ui.button("＋ Add row filter").clicked() {
            t.row_filters.push(Filter {
                field: columns.first().cloned().unwrap_or_default(),
                op: "=".to_string(),
                value: String::new(),
            });
        }

        ui.separator();
        ui.strong("Rename fields");
        for (field, alias) in t.renames.iter_mut() {
            ui.horizontal(|ui| {
                ui.label(field);
                ui.label("→");
                ui.text_edit_singleline(alias);
            });
        }
    }

    fn ui_filter_row(&self, ui: &mut egui::Ui, filter: &mut Filter, columns: &[String]) {
        egui::ComboBox::from_id_salt(ui.id().with("filter_field"))
            .selected_text(&filter.field)
            .show_ui(ui, |ui| {
                for c in columns {
                    if ui.selectable_label(filter.field == *c, c).clicked() {
                        filter.field = c.clone();
                    }
                }
            });
        let ops = ["=", "!=", ">", "<", ">=", "<=", "LIKE", "NOT LIKE"];
        egui::ComboBox::from_id_salt(ui.id().with("filter_op"))
            .selected_text(&filter.op)
            .show_ui(ui, |ui| {
                for op in ops {
                    if ui.selectable_label(filter.op == op, op).clicked() {
                        filter.op = op.to_string();
                    }
                }
            });
        ui.text_edit_singleline(&mut filter.value);
    }

    // ------------------------------------------------------------------
    // Tiled dashboard layout
    // ------------------------------------------------------------------

    fn ensure_tiled_root(&mut self) {
        let Some(d) = self.active_dashboard_mut() else { return };
        if d.tiled_root.is_some() {
            return;
        }
        let children: Vec<LayoutChild> = d
            .widgets
            .iter()
            .map(|w| LayoutChild {
                node: Box::new(LayoutNode::Item {
                    id: uuid::Uuid::new_v4().to_string(),
                    widget_id: w.id.clone(),
                    sizing: SizingRule::Weight(1.0),
                }),
                weight: 1.0,
                min_size: 140.0,
            })
            .collect();
        d.tiled_root = Some(LayoutNode::Container {
            id: uuid::Uuid::new_v4().to_string(),
            direction: LayoutDirection::Vertical,
            children,
            style: ContainerStyle::default(),
        });
    }

    /// `insert_at` places the new child at a specific position in a vertical
    /// container (used when dropping a worksheet at a chosen row).
    fn tiled_add_widget_at(&mut self, widget_id: &str, insert_at: Option<usize>) {
        self.ensure_tiled_root();
        let Some(d) = self.active_dashboard_mut() else { return };
        let item = LayoutNode::Item {
            id: uuid::Uuid::new_v4().to_string(),
            widget_id: widget_id.to_string(),
            sizing: SizingRule::Weight(1.0),
        };
        match d.tiled_root.as_mut() {
            Some(LayoutNode::Container { children, .. }) => {
                let child = LayoutChild {
                    node: Box::new(item),
                    weight: 1.0,
                    min_size: 140.0,
                };
                match insert_at {
                    Some(pos) if pos < children.len() => children.insert(pos, child),
                    _ => children.push(child),
                }
            }
            Some(root) => {
                let old = root.clone();
                *root = LayoutNode::Container {
                    id: uuid::Uuid::new_v4().to_string(),
                    direction: LayoutDirection::Vertical,
                    children: vec![
                        LayoutChild {
                            node: Box::new(old),
                            weight: 1.0,
                            min_size: 140.0,
                        },
                        LayoutChild {
                            node: Box::new(item),
                            weight: 1.0,
                            min_size: 140.0,
                        },
                    ],
                    style: ContainerStyle::default(),
                };
            }
            None => d.tiled_root = Some(item),
        }
    }

    fn tiled_add_widget(&mut self, widget_id: &str) {
        self.tiled_add_widget_at(widget_id, None);
    }

    fn ui_tiled_canvas(&mut self, ui: &mut egui::Ui, dash: &Dashboard) {
        let results = self.widget_results.clone();
        let rect = ui.available_rect_before_wrap();
        if let Some(root) = &dash.tiled_root {
            render_tiled_node(ui, root, rect, &dash.widgets, &results);
        } else {
            ui.centered_and_justified(|ui| {
                ui.label("No tiled layout yet — add a visual to get started.");
            });
        }
    }

    // ------------------------------------------------------------------
    // Screens
    // ------------------------------------------------------------------

    fn ui_dashboard(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("dash_toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let title = self
                    .active_dashboard()
                    .map(|d| d.title.clone())
                    .unwrap_or_else(|| "No dashboard".to_string());
                ui.label("Title:");
                let mut new_title = title.clone();
                if ui.text_edit_singleline(&mut new_title).changed() {
                    if let Some(d) = self.active_dashboard_mut() {
                        d.title = new_title;
                        d.updated_at = chrono::Utc::now();
                    }
                    self.layout_changed = true;
                    self.schedule_dashboard_save();
                }
                if ui.button("💾 Save").clicked() {
                    self.save_dashboard();
                }
                if self.auto_save && self.dashboard_save_deadline.is_some() {
                    ui.label(egui::RichText::new("Saving…").small().weak());
                }
                ui.separator();
                ui.menu_button("＋ Add visual", |ui| {
                    for kind in ChartType::ALL {
                        if ui.button(format!("{} {}", kind.icon(), kind.label())).clicked() {
                            self.add_widget(kind, None);
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button("📄 Add worksheet", |ui| {
                    if self.worksheets.is_empty() {
                        ui.label("No worksheets yet — create one in the Worksheet builder.");
                    } else {
                        let sheets: Vec<(String, String)> = self
                            .worksheets
                            .iter()
                            .map(|s| (s.id.clone(), s.name.clone()))
                            .collect();
                        for (id, name) in sheets {
                            if ui.button(&name).clicked() {
                                self.add_worksheet_to_dashboard(&id, None);
                                ui.close_menu();
                            }
                        }
                    }
                });
                ui.separator();
                let current_mode = self
                    .active_dashboard()
                    .map(|d| d.mode)
                    .unwrap_or_default();
                ui.label("Layout:");
                if ui.selectable_label(current_mode == DashboardMode::Floating, "Floating").clicked()
                {
                    if let Some(d) = self.active_dashboard_mut() {
                        d.mode = DashboardMode::Floating;
                    }
                    self.layout_changed = true;
                    self.schedule_dashboard_save();
                }
                if ui.selectable_label(current_mode == DashboardMode::Tiled, "Tiled").clicked() {
                    self.ensure_tiled_root();
                    if let Some(d) = self.active_dashboard_mut() {
                        d.mode = DashboardMode::Tiled;
                    }
                    self.layout_changed = true;
                    self.schedule_dashboard_save();
                }
                let pane_label = if self.show_right_pane { "⚙ Hide settings" } else { "⚙ Visual settings" };
                if ui.button(pane_label).on_hover_text("Show or hide the visual settings panel on the right").clicked() {
                    self.show_right_pane = !self.show_right_pane;
                }
                if ui.button("Delete dashboard").clicked() {
                    if let Some(id) = self.active_dashboard.clone() {
                        if let Err(e) = self.runtime.block_on(db::delete_dashboard(&self.db, &id)) {
                            self.set_error(format!("Could not delete dashboard: {}", e));
                        } else {
                            self.dashboards.retain(|d| d.id != id);
                            self.active_dashboard = self.dashboards.first().map(|d| d.id.clone());
                            self.selected_widget = None;
                            self.dirty = true;
                            self.dashboard_save_deadline = None;
                        }
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new("Drag ⠿ handle to move · corner grip to resize · Ctrl+click to multi-select · drag worksheets from sidebar to add").small().weak());
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(dash) = self.active_dashboard().cloned() else {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new("Start with a dashboard").size(24.0).strong());
                        ui.label("Create a dashboard, then add a chart or a saved worksheet.");
                        ui.add_space(12.0);
                        if ui.button("＋ Create dashboard").clicked() {
                            self.create_dashboard();
                        }
                    });
                });
                return;
            };

            if dash.widgets.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new("Empty dashboard").size(20.0).weak());
                        ui.label("Add a chart to start exploring your data.");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("＋ Add bar chart").clicked() {
                                self.add_widget(ChartType::Bar, None);
                            }
                            if ui.button("＋ Add line chart").clicked() {
                                self.add_widget(ChartType::Line, None);
                            }
                            if ui.button("＋ Add table").clicked() {
                                self.add_widget(ChartType::Table, None);
                            }
                            if ui.button("＋ Add worksheet").clicked() {
                                if let Some(sheet) = self.worksheets.first().cloned() {
                                    self.add_worksheet_to_dashboard(&sheet.id, None);
                                } else if let Some(source) = self.selected_dataset.clone().or_else(|| self.datasets.first().map(|d| d.id.clone())) {
                                    let sheet = Worksheet::new("New worksheet", source);
                                    self.active_worksheet = Some(sheet.id.clone());
                                    self.draft_worksheet = Some(sheet);
                                    self.screen = Screen::Worksheet;
                                } else {
                                    self.set_error("Import a dataset before creating a worksheet");
                                }
                            }
                        });
                    });
                });
                return;
            }

            if dash.mode == DashboardMode::Tiled {
                let rect = ui.available_rect_before_wrap();

                // Peek at the drag payload WITHOUT consuming it, so we can show a
                // preview on every frame while the user drags.
                let dragging = egui::DragAndDrop::payload::<WorksheetPayload>(ctx)
                    .map(|p| p.0.clone());

                if dragging.is_some() {
                    if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                        if rect.contains(pos) {
                            let rel = pos - rect.min;
                            let hover_row = (rel.y / 120.0) as usize;
                            let preview_y = rect.min.y + (hover_row * 120) as f32;
                            let preview_rect = egui::Rect::from_min_size(
                                egui::pos2(rect.min.x, preview_y),
                                egui::vec2(rect.width(), 118.0),
                            );
                            ui.painter().rect_filled(
                                preview_rect,
                                4.0,
                                egui::Color32::from_rgba_premultiplied(0, 20, 28, 31),
                            );
                            ui.painter().rect_stroke(
                                preview_rect,
                                4.0,
                                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(0, 163, 224)),
                            );
                        }
                    }
                }

                self.ui_tiled_canvas(ui, &dash);

                // Only consume the payload on the frame the pointer is released
                // AND it was actually released over the canvas (cancel otherwise).
                // Type-check first: take_payload consumes even on a failed downcast.
                let released = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
                let released_inside = released
                    && ctx.input(|i| i.pointer.latest_pos())
                        .map_or(false, |pos| rect.contains(pos));
                if released_inside {
                    // Use if-let instead of unwrap(): take_payload can return None
                    // if the payload was consumed between the peek and the take
                    // (e.g. a re-render), which would otherwise panic and egui
                    // would display the panic text on screen.
                    if let Some(payload) = egui::DragAndDrop::take_payload::<WorksheetPayload>(ctx) {
                        if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                            let rel = pos - rect.min;
                            let row = (rel.y / 120.0) as usize;
                            let children: Vec<LayoutChild> = dash
                                .tiled_root
                                .as_ref()
                                .map(|root| match root {
                                    LayoutNode::Container { children, .. } => children.clone(),
                                    LayoutNode::Item { .. } => vec![],
                                })
                                .unwrap_or_default();
                            let insert_at = row.min(children.len());
                            self.add_worksheet_from_drop(&payload.0, DropPlacement::TiledInsert(insert_at));
                        }
                    }
                } else if released
                    && egui::DragAndDrop::payload::<WorksheetPayload>(ctx).is_some()
                {
                    // Released outside the canvas: cancel the worksheet drag
                    // cleanly so the payload cannot leak into a later frame.
                    egui::DragAndDrop::clear_payload(ctx);
                }
                return;
            }

            let results = self.widget_results.clone();
            let selected = self.selected_widgets.clone();
            let mut actions: Vec<CanvasAction> = Vec::new();
            let mut cell_w = ui.available_width() / GRID_COLS as f32;
            let mut grid_rect = egui::Rect::NOTHING;

            // IMPORTANT: egui's `take_payload` consumes the payload *before* it
            // downcasts, so the ChartPayload drop zone below would otherwise
            // swallow a WorksheetPayload on the release frame. Peek at the type
            // first (non-consuming), then take it here before the drop zone runs.
            let released = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
            let dropped_worksheet = if released
                && egui::DragAndDrop::payload::<WorksheetPayload>(ctx).is_some()
            {
                egui::DragAndDrop::take_payload::<WorksheetPayload>(ctx)
            } else {
                None
            };

            let (_canvas_inner, dropped_chart) =
                ui.dnd_drop_zone::<ChartPayload, _>(egui::Frame::none(), |ui| {
                egui::ScrollArea::vertical().id_salt("dashboard_canvas").show(ui, |ui| {
                    cell_w = ui.available_width() / GRID_COLS as f32;
                    let max_row = dash
                        .widgets
                        .iter()
                        .map(|w| w.layout.y + w.layout.h)
                        .max()
                        .unwrap_or(20)
                        .max(20);
                    // Fill the full available height so the whole middle area is
                    // immediately usable for drag-drop, not just a small square.
                    let total_h = (max_row as f32 * ROW_H + GAP).max(ui.available_height());
                    grid_rect = ui
                        .allocate_exact_size(
                            egui::vec2(ui.available_width(), total_h),
                            egui::Sense::hover(),
                        )
                        .0;
                    ui.painter().rect_stroke(
                        grid_rect,
                        4.0,
                        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(40)),
                    );

                    // Visual drop preview for sidebar worksheet drags (Freeform).
                    let dragging_ws = egui::DragAndDrop::payload::<WorksheetPayload>(ctx).is_some();
                    if dragging_ws {
                        if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                            if grid_rect.contains(pos) {
                                let px = ((pos.x - grid_rect.min.x) / cell_w)
                                    .max(0.0)
                                    .min((GRID_COLS - 8) as f32) as usize;
                                let py = ((pos.y - grid_rect.min.y) / ROW_H).max(0.0) as usize;
                                let preview_rect = egui::Rect::from_min_size(
                                    egui::pos2(
                                        grid_rect.min.x + px as f32 * cell_w + GAP,
                                        grid_rect.min.y + py as f32 * ROW_H + GAP,
                                    ),
                                    egui::vec2(8.0 * cell_w - GAP * 2.0, 10.0 * ROW_H - GAP * 2.0),
                                );
                                ui.painter().rect_filled(
                                    preview_rect,
                                    4.0,
                                    egui::Color32::from_rgba_premultiplied(0, 20, 28, 31),
                                );
                                ui.painter().rect_stroke(
                                    preview_rect,
                                    4.0,
                                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(0, 163, 224)),
                                );
                            }
                        }
                    }

                    for widget in &dash.widgets {
                        let l = widget.layout;
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(
                                grid_rect.min.x + l.x as f32 * cell_w + GAP,
                                grid_rect.min.y + l.y as f32 * ROW_H + GAP,
                            ),
                            egui::vec2(
                                l.w as f32 * cell_w - GAP * 2.0,
                                l.h as f32 * ROW_H - GAP * 2.0,
                            ),
                        );
                        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect).id_salt(("widget", &widget.id)), |ui| {
                            egui::Frame::group(ui.style())
                                .inner_margin(egui::vec2(8.0, 6.0))
                                .stroke(egui::Stroke::new(
                                    if selected.contains(&widget.id) { 2.0_f32 } else { 1.0_f32 },
                                    if selected.contains(&widget.id) {
                                        egui::Color32::from_rgb(0, 163, 224)
                                    } else {
                                        egui::Color32::from_gray(60)
                                    },
                                ))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        // Visible drag handle — larger, colored, clearly draggable.
                                        let (handle_rect, handle) = ui.allocate_exact_size(
                                            egui::vec2(26.0, 26.0),
                                            egui::Sense::drag(),
                                        );
                                        ui.painter().text(
                                            handle_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "⠿",
                                            egui::FontId { size: 18.0, family: egui::FontFamily::Proportional },
                                            egui::Color32::from_rgb(0, 163, 224),
                                        );
                                        if handle.drag_started() {
                                            actions.push(CanvasAction::ResetDrag);
                                            actions.push(CanvasAction::Edit(widget.id.clone()));
                                        }
                                        if handle.dragged() {
                                            let delta = handle.drag_delta();
                                            actions.push(CanvasAction::Move {
                                                id: widget.id.clone(),
                                                dx: delta.x as isize,
                                                dy: delta.y as isize,
                                            });
                                        }
                                        handle.on_hover_text("Drag to move this visual");
                                        if ui.button(widget.kind.icon()).on_hover_text("Click to edit visual").clicked() {
                                            actions.push(CanvasAction::Edit(widget.id.clone()));
                                        }
                                        ui.label(egui::RichText::new(&widget.title).strong().size(14.0));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                // Subtle icon-only buttons (Metabase pattern):
                                                // no colored fills, just icons with hover tooltips.
                                                if ui.small_button("✕").on_hover_text("Delete this visual from the dashboard").clicked() {
                                                    actions.push(CanvasAction::Delete(widget.id.clone()));
                                                }
                                                if ui.small_button("⧉").on_hover_text("Duplicate this visual (copy with offset)").clicked() {
                                                    actions.push(CanvasAction::Duplicate(widget.id.clone()));
                                                }
                                                if ui.small_button("⚙").on_hover_text("Open visual settings").clicked() {
                                                    actions.push(CanvasAction::Edit(widget.id.clone()));
                                                }
                                            },
                                        );
                                    });
                                    ui.separator();
                                    if let Some((result, analytics, _)) = results.get(&widget.id) {
                                        egui::ScrollArea::both().id_salt(("chart", &widget.id)).show(ui, |ui| {
                                            draw_chart(ui, widget, result, analytics, &widget.id);
                                        });
                                    } else {
                                        ui.centered_and_justified(|ui| {
                                            ui.label(egui::RichText::new("No results").weak());
                                        });
                                    }
                                    // resize grip
                                    let grip = egui::Rect::from_min_size(
                                        rect.max - egui::vec2(18.0, 18.0),
                                        egui::vec2(16.0, 16.0),
                                    );
                                    let response = ui.interact(grip, ui.id().with(("grip", &widget.id)), egui::Sense::drag());
                                    if response.drag_started() {
                                        actions.push(CanvasAction::ResetDrag);
                                    }
                                    if response.dragged() {
                                        let delta = response.drag_delta();
                                        actions.push(CanvasAction::Resize {
                                            id: widget.id.clone(),
                                            dx: delta.x as isize,
                                            dy: delta.y as isize,
                                        });
                                    }
                                    ui.painter().line_segment(
                                        [grip.max - egui::vec2(2.0, 14.0), grip.max - egui::vec2(14.0, 2.0)],
                                        egui::Stroke::new(2.0_f32, egui::Color32::GRAY),
                                    );
                                });
                        });
                    }
                });
            });

            if let Some(payload) = dropped_chart {
                let pos = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(grid_rect.min);
                let x = ((pos.x - grid_rect.min.x) / cell_w)
                    .max(0.0)
                    .min((GRID_COLS - 8) as f32) as usize;
                let y = ((pos.y - grid_rect.min.y) / ROW_H).max(0.0) as usize;
                actions.push(CanvasAction::AddAt(payload.0, x, y));
            }
            // Use the payload taken before the ChartPayload drop zone ran.
            // Only commit when released inside the grid; otherwise the drag is
            // cancelled (matches the visible preview, which is inside-only).
            if let Some(payload) = dropped_worksheet {
                if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                    if grid_rect.contains(pos) {
                        let x = ((pos.x - grid_rect.min.x) / cell_w)
                            .max(0.0)
                            .min((GRID_COLS - 8) as f32) as usize;
                        let y = ((pos.y - grid_rect.min.y) / ROW_H).max(0.0) as usize;
                        self.add_worksheet_from_drop(&payload.0, DropPlacement::Grid(x, y));
                    } else {
                        // Released outside the canvas: cancel cleanly.
                        egui::DragAndDrop::clear_payload(ctx);
                    }
                }
            } else if released
                && egui::DragAndDrop::payload::<WorksheetPayload>(ctx).is_some()
            {
                // Release without a drop target — cancel.
                egui::DragAndDrop::clear_payload(ctx);
            }

            for action in actions {
                match action {
                    CanvasAction::Delete(id) => {
                        if self.selected_widgets.contains(&id) {
                            let ids: Vec<String> = self.selected_widgets.iter().cloned().collect();
                            for wid in ids {
                                self.remove_widget(&wid);
                            }
                            self.selected_widgets.clear();
                        } else {
                            self.remove_widget(&id);
                        }
                    }
                    CanvasAction::Duplicate(id) => {
                        let tiled = self.active_dashboard()
                            .map(|d| d.mode == DashboardMode::Tiled)
                            .unwrap_or(false);
                        let mut new_id = None;
                        if let Some(d) = self.active_dashboard_mut() {
                            if let Some(w) = d.widgets.iter().find(|w| w.id == id).cloned() {
                                let mut copy = w;
                                copy.id = uuid::Uuid::new_v4().to_string();
                                // Saturating subtraction prevents an underflow panic
                                // when a widget is wider than the grid (corrupt file).
                                let max_x = GRID_COLS.saturating_sub(copy.layout.w.max(1));
                                copy.layout.x = copy.layout.x.saturating_add(1).min(max_x);
                                copy.layout.y = copy.layout.y.saturating_add(1);
                                new_id = Some(copy.id.clone());
                                d.widgets.push(copy);
                                d.normalize();
                            }
                        }
                        if let Some(new_id) = new_id {
                            if tiled {
                                self.tiled_add_widget(&new_id);
                            }
                        }
                        self.dirty = true;
                        self.schedule_dashboard_save();
                    }
                    CanvasAction::Edit(id) => {
                        if ui_click_ctrl(ctx) {
                            if self.selected_widgets.contains(&id) {
                                self.selected_widgets.remove(&id);
                            } else {
                                self.selected_widgets.insert(id.clone());
                            }
                        }
                        self.selected_widget = Some(id);
                        self.right_tab = RightTab::Build;
                        self.show_right_pane = true;
                    }
                    CanvasAction::ResetDrag => {
                        self.drag_accum = egui::Vec2::ZERO;
                    }
                    CanvasAction::Move { id, dx, dy } => {
                        self.drag_accum.x += dx as f32;
                        self.drag_accum.y += dy as f32;
                        let step_x = cell_w.max(1.0);
                        let step_y = ROW_H;
                        let cells_x = (self.drag_accum.x / step_x).trunc() as isize;
                        let cells_y = (self.drag_accum.y / step_y).trunc() as isize;
                        if cells_x != 0 || cells_y != 0 {
                            self.drag_accum.x -= cells_x as f32 * step_x;
                            self.drag_accum.y -= cells_y as f32 * step_y;
                            let ids: Vec<String> = if self.selected_widgets.contains(&id) {
                                self.selected_widgets.iter().cloned().collect()
                            } else {
                                vec![id.clone()]
                            };
                            if let Some(d) = self.active_dashboard_mut() {
                                for target in ids {
                                    if let Some(w) = d.widgets.iter_mut().find(|w| w.id == target) {
                                        let max_x = GRID_COLS.saturating_sub(w.layout.w.max(1)) as isize;
                                        w.layout.x = (w.layout.x as isize + cells_x).clamp(0, max_x) as usize;
                                        w.layout.y = (w.layout.y as isize + cells_y).max(0) as usize;
                                    }
                                }
                            }
                            self.layout_changed = true;
                            self.schedule_dashboard_save();
                        }
                    }
                    CanvasAction::Resize { id, dx, dy } => {
                        self.drag_accum.x += dx as f32;
                        self.drag_accum.y += dy as f32;
                        let cells_x = (self.drag_accum.x / cell_w.max(1.0)).trunc() as isize;
                        let cells_y = (self.drag_accum.y / ROW_H).trunc() as isize;
                        if cells_x != 0 || cells_y != 0 {
                            self.drag_accum.x -= cells_x as f32 * cell_w.max(1.0);
                            self.drag_accum.y -= cells_y as f32 * ROW_H;
                            if let Some(dash) = self.active_dashboard_mut() {
                                if let Some(widget) = dash.widgets.iter_mut().find(|w| w.id == id) {
                                    // Cap the width by the remaining grid space;
                                    // .max(4) previously allowed x + w > 24.
                                    let available = GRID_COLS.saturating_sub(widget.layout.x);
                                    let max_w = available.max(4).min(GRID_COLS);
                                    widget.layout.w = (widget.layout.w as isize + cells_x)
                                        .clamp(4.min(max_w as isize), max_w as isize) as usize;
                                    widget.layout.h = (widget.layout.h as isize + cells_y).clamp(5, 100) as usize;
                                    dash.updated_at = chrono::Utc::now();
                                }
                            }
                            self.layout_changed = true;
                            self.schedule_dashboard_save();
                        }
                    }
                    CanvasAction::AddAt(kind, x, y) => {
                        self.add_widget(kind, Some((x, y)));
                    }
                }
            }
        });
    }

    /// Remove the LayoutNode::Item referencing a widget from a tiled tree.
    /// Returns true if this node itself was the matching item.
    fn tiled_remove_widget(node: &mut LayoutNode, widget_id: &str) -> bool {
        match node {
            LayoutNode::Item { widget_id: wid, .. } => wid == widget_id,
            LayoutNode::Container { children, .. } => {
                children.retain_mut(|child| !Self::tiled_remove_widget(&mut child.node, widget_id));
                false
            }
        }
    }

    fn remove_widget(&mut self, id: &str) {
        if let Some(d) = self.active_dashboard_mut() {
            d.widgets.retain(|w| w.id != id);
            if let Some(root) = d.tiled_root.as_mut() {
                Self::tiled_remove_widget(root, id);
            }
            d.updated_at = chrono::Utc::now();
        }
        self.widget_results.remove(id);
        self.selected_widgets.remove(id);
        if self.selected_widget.as_deref() == Some(id) {
            self.selected_widget = None;
        }
        self.dirty = true;
        self.schedule_dashboard_save();
    }

    fn ui_worksheet(&mut self, ctx: &egui::Context) {
        let Some(mut sheet) = self.draft_worksheet.clone() else {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label("Import a dataset, then create a worksheet from the left sidebar.");
                });
            });
            return;
        };
        // Set when "New" is clicked so the trailing write-back below does not
        // overwrite the freshly created draft with this stale `sheet` clone.
        let mut new_worksheet_requested = false;

        // Top toolbar.
        egui::TopBottomPanel::top("worksheet_toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Worksheet builder");
                ui.separator();
                ui.label("Name");
                ui.text_edit_singleline(&mut sheet.name);
                ui.separator();
                if ui.button("💾 Save worksheet").clicked() {
                    self.draft_worksheet = Some(sheet.clone());
                    self.save_worksheet(&sheet);
                    self.dirty = true;
                }
                if ui.button("＋ Add to dashboard").clicked() {
                    self.draft_worksheet = Some(sheet.clone());
                    self.save_worksheet(&sheet);
                    self.add_worksheet_to_dashboard(&sheet.id, None);
                    self.screen = Screen::Dashboard;
                    self.set_info(format!("'{}' added to dashboard", sheet.name));
                }
                if ui.button("New").on_hover_text("Save current worksheet first, then start a new one").clicked() {
                    // Auto-save the current worksheet before creating a new one,
                    // so no work is silently lost when switching drafts.
                    let has_content = sheet.name != "New worksheet"
                        || !sheet.shelves.columns.is_empty()
                        || !sheet.shelves.rows.is_empty()
                        || !sheet.shelves.filters.is_empty();
                    if has_content {
                        self.draft_worksheet = Some(sheet.clone());
                        self.save_worksheet(&sheet);
                    }
                    let source = sheet.source_id.clone();
                    self.draft_worksheet = Some(Worksheet::new("New worksheet", source));
                    self.active_worksheet = None;
                    self.dirty = true;
                    new_worksheet_requested = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let resolved = show_me::resolve_mark_type(&sheet.shelves, &sheet.marks);
                    ui.label(
                        egui::RichText::new(format!("Mark: {}", resolved.label())).small().weak(),
                    );
                });
            });
        });

        // Left: data pane with draggable blue/green pills.
        egui::SidePanel::left("worksheet_data")
            .resizable(true)
            .default_width(230.0)
            .show(ctx, |ui| {
                ui.strong("Data");
                ui.separator();
                let source = sheet.source_id.clone();
                let ds_name = self
                    .dataset(&source)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| "—".to_string());
                egui::ComboBox::from_id_salt("worksheet_source")
                    .selected_text(ds_name)
                    .show_ui(ui, |ui| {
                        for ds in &self.datasets {
                            if ui.selectable_label(sheet.source_id == ds.id, &ds.name).clicked() {
                                sheet.source_id = ds.id.clone();
                                sheet.shelves = Shelves::default();
                                self.dirty = true;
                            }
                        }
                    });
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.worksheet_search)
                        .hint_text("Search fields…")
                        .desired_width(f32::INFINITY),
                );
                ui.separator();
                egui::ScrollArea::vertical().id_salt("worksheet_fields").show(ui, |ui| {
                    let columns = self.columns(&sheet.source_id);
                    for col in columns {
                        if !self.worksheet_search.is_empty()
                            && !col
                                .name
                                .to_lowercase()
                                .contains(&self.worksheet_search.to_lowercase())
                        {
                            continue;
                        }
                        let (role, discrete) = field_role(&col);
                        let field = ShelfField::new(col.name.clone(), role, discrete);
                        let mut label = format!(
                            "{}  {}",
                            if role == FieldRole::Measure { "#" } else { "Abc" },
                            field.name
                        );
                        if role == FieldRole::Measure {
                            label.push_str("  SUM");
                        }
                        let pill_response = ui.add_sized(
                            [ui.available_width(), 26.0],
                            egui::Button::new(label)
                                .fill(pill_color(&field))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    egui::Color32::from_white_alpha(35),
                                ))
                                .sense(egui::Sense::click_and_drag()),
                        );
                        pill_response.dnd_set_drag_payload(PillPayload(field.clone()));
                        // Dragging is the Tableau-style interaction, but a
                        // click is deliberately supported too: it removes a
                        // common failure point on touchpads and makes a first
                        // visual possible without learning drag-and-drop.
                        if pill_response.clicked() {
                            let target = if role == FieldRole::Measure {
                                &mut sheet.shelves.rows
                            } else {
                                &mut sheet.shelves.columns
                            };
                            if !target.iter().any(|item| item.name == field.name) {
                                target.push(field);
                                self.dirty = true;
                            }
                        }
                    }
                });
            });

        // Right: Marks Card + Show Me + Format/Analytics.
        egui::SidePanel::right("worksheet_marks")
            .resizable(true)
            .default_width(320.0)
            .min_width(280.0)
            .show(ctx, |ui| {
                ui.heading("Marks Card");
                ui.separator();
                let mark_before = sheet.marks.mark_type;
                combo_enum!(
                    ui,
                    "mark_type",
                    sheet.marks.mark_type,
                    MarkType::ALL,
                    MarkType::label
                );
                if sheet.marks.mark_type != mark_before {
                    self.dirty = true;
                }
                ui.separator();
                drop_pill_slot(ui, "Color", &mut sheet.marks.color, None, &mut self.dirty);
                drop_pill_slot(ui, "Size", &mut sheet.marks.size, Some(FieldRole::Measure), &mut self.dirty);
                drop_pill_slot(ui, "Label", &mut sheet.marks.label, None, &mut self.dirty);
                drop_pill_list(ui, "Detail (LOD)", &mut sheet.marks.detail, None, &mut self.dirty);
                drop_pill_list(ui, "Tooltip", &mut sheet.marks.tooltip, None, &mut self.dirty);

                ui.separator();
                ui.strong("Show Me");
                let valid = show_me::valid_mark_types(&sheet.shelves);
                ui.horizontal_wrapped(|ui| {
                    for mark in MarkType::ALL {
                        let enabled = valid.contains(&mark) || mark == MarkType::Auto;
                        let button = ui.add_enabled(
                            enabled,
                            egui::Button::new(format!("{} {}", mark.icon(), mark.label()))
                                .selected(sheet.marks.mark_type == mark),
                        );
                        if button.clicked() {
                            sheet.marks.mark_type = mark;
                            self.dirty = true;
                        }
                    }
                });
                ui.label(
                    egui::RichText::new("Greyed-out types are not valid for the current pills")
                        .small()
                        .weak(),
                );

                ui.separator();
                egui::CollapsingHeader::new("Format").show(ui, |ui| {
                    if let Some(ds) = self.dataset(&sheet.source_id).cloned() {
                        if let Ok(mut widget) = spec::worksheet_to_widget(&sheet, &ds.table_name) {
                            let before = format!("{:?}", widget.format);
                            self.ui_format_tab(ui, &mut widget);
                            sheet.format = widget.format.clone();
                            if before != format!("{:?}", sheet.format) {
                                self.dirty = true;
                            }
                        }
                    }
                });
                egui::CollapsingHeader::new("Analytics").show(ui, |ui| {
                    if let Some(ds) = self.dataset(&sheet.source_id).cloned() {
                        if let Ok(mut widget) = spec::worksheet_to_widget(&sheet, &ds.table_name) {
                            let before = format!("{:?}", widget.analytics);
                            self.ui_analytics_tab(ui, &mut widget);
                            sheet.analytics = widget.analytics.clone();
                            if before != format!("{:?}", sheet.analytics) {
                                self.dirty = true;
                            }
                        }
                    }
                });
            });

        // Center: shelves on top, live preview below.
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Columns (X)").strong());
                    drop_pill_list_inline(ui, &mut sheet.shelves.columns, &mut self.dirty);
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Rows (Y)").strong());
                    drop_pill_list_inline(ui, &mut sheet.shelves.rows, &mut self.dirty);
                });
                ui.horizontal(|ui| {
                    ui.label("Pages");
                    drop_pill_slot(ui, "Pages", &mut sheet.shelves.pages, Some(FieldRole::Dimension), &mut self.dirty);
                });
                ui.horizontal(|ui| {
                    ui.label("Filters");
                    for filter in &mut sheet.shelves.filters {
                        ui.horizontal(|ui| {
                            if ui.text_edit_singleline(&mut filter.field).changed()
                                || ui.add(egui::TextEdit::singleline(&mut filter.op).desired_width(40.0)).changed()
                                || ui.text_edit_singleline(&mut filter.value).changed()
                            {
                                self.dirty = true;
                            }
                        });
                    }
                    if ui.button("＋ Filter").clicked() {
                        sheet.shelves.filters.push(FilterSpec::default());
                        self.dirty = true;
                    }
                });
            });
            ui.separator();

            let key = format!("draft_{}", sheet.id);
            let preview = self.widget_results.get(&key).cloned();
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_height(ui.available_height());
                if let Some(error) = &self.worksheet_preview_error {
                    ui.vertical_centered(|ui| {
                        ui.colored_label(egui::Color32::from_gray(160), "Could not render visual");
                        ui.label(egui::RichText::new(error).small());
                        ui.label(
                            egui::RichText::new(
                                "Add one dimension to Columns and one numeric field to Rows.",
                            )
                            .weak(),
                        );
                    });
                } else if let Some((result, analytics, _)) = preview {
                    if let Some(ds) = self.dataset(&sheet.source_id).cloned() {
                        if let Ok(widget) = spec::worksheet_to_widget(&sheet, &ds.table_name) {
                            draw_chart(ui, &widget, &result, &analytics, "worksheet_preview");
                        }
                    }
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(egui::RichText::new("Drag fields onto the shelves to build a visual").weak());
                    });
                }
            });
        });

        if !new_worksheet_requested {
            self.draft_worksheet = Some(sheet);
        }
    }

    fn ui_sql_lab(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("SQL Lab");
            ui.label(egui::RichText::new("Read-only SQL against your local data.").weak());
            ui.separator();
            ui.add(
                egui::TextEdit::multiline(&mut self.sql)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            ui.horizontal(|ui| {
                if ui.button("▶ Run (Ctrl+Enter)").clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.ctrl)
                {
                    match self.engine.execute_sql(&self.sql, 1000) {
                        Ok(r) => self.sql_result = Some(r),
                        Err(e) => self.set_error(format!("SQL error: {}", e)),
                    }
                }
                if ui.button("Send to canvas").clicked() {
                    let ds_id = self
                        .selected_dataset
                        .clone()
                        .or_else(|| self.datasets.first().map(|d| d.id.clone()));
                    if let Some(ds_id) = ds_id {
                        let mut widget = Widget::new(ds_id, &[]);
                        widget.kind = ChartType::Table;
                        widget.query_mode = crate::models::QueryMode::Sql(self.sql.clone());
                        widget.title = "SQL result".to_string();
                        let (x, y) = self.first_free_cell();
                        widget.layout = WidgetLayout { x, y, w: 12, h: 10 };
                        let id = widget.id.clone();
                        let tiled = self.active_dashboard()
                            .map(|d| d.mode == DashboardMode::Tiled)
                            .unwrap_or(false);
                        if let Some(d) = self.active_dashboard_mut() {
                            d.widgets.push(widget);
                            d.updated_at = chrono::Utc::now();
                        }
                        // Register in the tiled tree too, otherwise the new
                        // widget is invisible in Tiled mode.
                        if tiled {
                            self.tiled_add_widget(&id);
                        }
                        self.widget_results.remove(&id);
                        self.selected_widget = Some(id);
                        self.dirty = true;
                        self.schedule_dashboard_save();
                        self.screen = Screen::Dashboard;
                        self.set_info("SQL result sent to canvas");
                    }
                }
                if let Some(r) = &self.sql_result {
                    ui.label(egui::RichText::new(format!("{} rows · {} ms", r.rows.len(), r.execution_time_ms)).weak());
                }
            });
            ui.separator();
            if let Some(r) = &self.sql_result {
                draw_plain_table(ui, r);
            }
        });
    }

    fn ui_settings(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Settings");
            ui.separator();
            ui.checkbox(&mut self.theme_dark, "Dark theme");
            ui.checkbox(&mut self.auto_save, "Auto-save dashboards");
            ui.horizontal(|ui| {
                ui.label("Data folder:");
                ui.label(egui::RichText::new(self.upload_dir.to_string_lossy().to_string()).weak());
            });
            ui.add_space(10.0);
            ui.label("Privacy: this app contains no network code, no authentication and no telemetry.");
            ui.label("All data stays in the folder next to the executable.");
        });
    }
}

// ---------------------------------------------------------------------------
// Small UI helpers
// ---------------------------------------------------------------------------

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

fn color_row(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut color = crate::charts::hex_color(value).unwrap_or(egui::Color32::WHITE);
        if ui.color_edit_button_srgba(&mut color).changed() {
            *value = format!(
                "#{:02x}{:02x}{:02x}",
                color.r(),
                color.g(),
                color.b()
            );
        }
        ui.text_edit_singleline(value);
    });
}

fn axis_ui(ui: &mut egui::Ui, axis: &mut crate::models::AxisFormat) {
    ui.checkbox(&mut axis.show, "Show axis");
    ui.horizontal(|ui| {
        ui.label("Title");
        ui.text_edit_singleline(&mut axis.title);
    });
    combo_enum!(ui, "axis_format", axis.format, NumberFormat::ALL, NumberFormat::label);
    ui.add(egui::Slider::new(&mut axis.rotation, 0.0..=90.0).text("Label rotation"));
    ui.checkbox(&mut axis.grid, "Gridlines");
    ui.checkbox(&mut axis.log, "Logarithmic scale");
}

const COND_OP_ALL: [crate::models::CmpOp; 5] = crate::models::CmpOp::ALL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZoneTarget {
    X,
    Y,
    Color,
    Size,
    Tooltip,
    Filters,
}

impl ZoneTarget {
    fn label(&self) -> &'static str {
        match self {
            ZoneTarget::X => "category / dimension",
            ZoneTarget::Y => "measure",
            ZoneTarget::Color => "series color",
            ZoneTarget::Size => "bubble size",
            ZoneTarget::Tooltip => "tooltip",
            ZoneTarget::Filters => "filter",
        }
    }
}

fn zone_target(zone: &str, kind: ChartType) -> ZoneTarget {
    match zone {
        "X-axis" | "Rows" | "Category" | "X value" => ZoneTarget::X,
        "Y-axis" | "Values" | "Value" | "Y value" => ZoneTarget::Y,
        "Columns" => ZoneTarget::Color,
        "Legend / color" | "Color by" => ZoneTarget::Color,
        "Bubble size" => ZoneTarget::Size,
        "Tooltip" => ZoneTarget::Tooltip,
        "Filters" => ZoneTarget::Filters,
        _ => {
            let _ = kind;
            ZoneTarget::X
        }
    }
}

fn zone_values(widget: &Widget, target: ZoneTarget) -> Vec<String> {
    match target {
        ZoneTarget::X => widget.encoding.x.clone(),
        ZoneTarget::Y => widget
            .encoding
            .y
            .iter()
            .map(|m| m.field.clone())
            .collect(),
        ZoneTarget::Color => widget.encoding.color.clone(),
        ZoneTarget::Size => widget.encoding.size.clone(),
        ZoneTarget::Tooltip => widget.encoding.tooltip.clone(),
        ZoneTarget::Filters => widget
            .encoding
            .filters
            .iter()
            .map(|f| format!("{} {} {}", f.field, f.op, f.value))
            .collect(),
    }
}

fn push_to_zone(widget: &mut Widget, target: ZoneTarget, field: String, _available: &[String]) {
    match target {
        ZoneTarget::X => widget.encoding.x.push(field),
        ZoneTarget::Y => widget.encoding.y.push(Measure::new(field)),
        ZoneTarget::Color => widget.encoding.color.push(field),
        ZoneTarget::Size => widget.encoding.size.push(field),
        ZoneTarget::Tooltip => widget.encoding.tooltip.push(field),
        ZoneTarget::Filters => widget.encoding.filters.push(Filter {
            field,
            op: "=".to_string(),
            value: String::new(),
        }),
    }
}

fn remove_from_zone(widget: &mut Widget, target: ZoneTarget, field: &str) {
    match target {
        ZoneTarget::X => widget.encoding.x.retain(|f| f != field),
        ZoneTarget::Y => widget.encoding.y.retain(|m| m.field != field),
        ZoneTarget::Color => widget.encoding.color.retain(|f| f != field),
        ZoneTarget::Size => widget.encoding.size.retain(|f| f != field),
        ZoneTarget::Tooltip => widget.encoding.tooltip.retain(|f| f != field),
        ZoneTarget::Filters => widget.encoding.filters.retain(|f| f.field != field),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_tiled_node(
    ui: &mut egui::Ui,
    node: &LayoutNode,
    rect: egui::Rect,
    widgets: &[Widget],
    results: &HashMap<String, (QueryResult, AnalyticsResult, Vec<String>)>,
) {
    match node {
        LayoutNode::Container {
            id,
            direction,
            children,
            style,
            ..
        } => {
            let frame = egui::Frame::none()
                .fill(crate::charts::hex_color(&style.background).unwrap_or(egui::Color32::from_gray(30)))
                .inner_margin(style.padding.max(0.0))
                .rounding(4.0);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect).id_salt(("tiled_container", &id)), |ui| {
                frame.show(ui, |ui| {
                    let area = ui.available_rect_before_wrap();
                    let total: f32 = children.iter().map(|c| c.weight.max(0.01)).sum();
                    let mut cursor = area.min;
                    for child in children {
                        let fraction = child.weight.max(0.01) / total.max(0.01);
                        let size = match direction {
                            LayoutDirection::Horizontal => {
                                egui::vec2(area.width() * fraction, area.height())
                            }
                            LayoutDirection::Vertical => {
                                egui::vec2(area.width(), area.height() * fraction)
                            }
                        };
                        let child_rect = egui::Rect::from_min_size(cursor, size);
                        render_tiled_node(ui, &child.node, child_rect, widgets, results);
                        match direction {
                            LayoutDirection::Horizontal => cursor.x += size.x,
                            LayoutDirection::Vertical => cursor.y += size.y,
                        }
                    }
                });
            });
        }
        LayoutNode::Item { id, widget_id, .. } => {
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect).id_salt(("tiled_item", id)), |ui| {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    if let Some(widget) = widgets.iter().find(|w| &w.id == widget_id) {
                        ui.strong(&widget.title);
                        ui.separator();
                        if let Some((result, analytics, _)) = results.get(widget_id) {
                            draw_chart(ui, widget, result, analytics, widget_id);
                        } else {
                            ui.label(egui::RichText::new("No results").weak());
                        }
                    }
                });
            });
        }
    }
}

fn field_role(col: &ColumnDef) -> (FieldRole, bool) {
    match col.dtype {
        crate::models::ColumnType::Number => (FieldRole::Measure, false),
        crate::models::ColumnType::Date => (FieldRole::Dimension, false),
        _ => (FieldRole::Dimension, true),
    }
}

fn pill_color(field: &ShelfField) -> egui::Color32 {
    match (field.role, field.discrete) {
        (FieldRole::Dimension, true) => egui::Color32::from_rgb(50, 120, 228),
        (FieldRole::Dimension, false) => egui::Color32::from_rgb(107, 163, 232),
        (FieldRole::Measure, true) => egui::Color32::from_rgb(26, 170, 85),
        (FieldRole::Measure, false) => egui::Color32::from_rgb(78, 201, 122),
    }
}

fn draw_pill(ui: &mut egui::Ui, field: &mut ShelfField, remove: &mut bool) {
    let color = pill_color(field);
    let inner = egui::Frame::none()
        .fill(color)
        .rounding(4.0)
        .inner_margin(egui::vec2(6.0, 3.0))
        .show(ui, |ui| {
            let icon = match (field.role, field.discrete) {
                (FieldRole::Measure, _) => "#",
                (FieldRole::Dimension, true) => "Abc",
                (FieldRole::Dimension, false) => "◇",
            };
            let response = ui
                .horizontal(|ui| {
                    ui.label(egui::RichText::new(icon).size(10.0).color(egui::Color32::WHITE));
                    ui.label(egui::RichText::new(&field.name).small().color(egui::Color32::WHITE));
                    if let Some(agg) = field.aggregation {
                        ui.label(
                            egui::RichText::new(agg.label())
                                .size(9.0)
                                .color(egui::Color32::from_gray(235)),
                        );
                    }
                    if ui.small_button("×").clicked() {
                        *remove = true;
                    }
                })
                .response;
            response.context_menu(|ui| {
                if ui
                    .button(if field.discrete {
                        "Convert to continuous"
                    } else {
                        "Convert to discrete"
                    })
                    .clicked()
                {
                    field.discrete = !field.discrete;
                    ui.close_menu();
                }
                if field.role == FieldRole::Measure {
                    ui.separator();
                    for agg in Aggregation::ALL {
                        if ui.button(agg.label()).clicked() {
                            field.aggregation = Some(agg);
                            ui.close_menu();
                        }
                    }
                }
            });
        });
    let _ = inner;
}

fn pill_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(egui::Color32::from_gray(32))
        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(70)))
        .rounding(5.0)
        .inner_margin(egui::vec2(6.0, 6.0))
}

fn accepts(accepted: Option<FieldRole>, field: &ShelfField) -> bool {
    accepted.map(|role| role == field.role).unwrap_or(true)
}

fn drop_pill_slot(
    ui: &mut egui::Ui,
    label: &str,
    slot: &mut Option<ShelfField>,
    accepted: Option<FieldRole>,
    dirty: &mut bool,
) {
    let (_inner, dropped) = ui.dnd_drop_zone::<PillPayload, _>(pill_frame(), |ui| {
        ui.label(egui::RichText::new(label).small().strong());
        if let Some(field) = slot {
            let mut remove = false;
            draw_pill(ui, field, &mut remove);
            if remove {
                *slot = None;
                *dirty = true;
            }
        } else {
            ui.label(egui::RichText::new("Drop field here").small().weak());
        }
    });
    if let Some(payload) = dropped {
        let field = payload.0.clone();
        if accepts(accepted, &field) {
            *slot = Some(field);
            *dirty = true;
        }
    }
}

fn drop_pill_list(
    ui: &mut egui::Ui,
    label: &str,
    items: &mut Vec<ShelfField>,
    accepted: Option<FieldRole>,
    dirty: &mut bool,
) {
    let (_inner, dropped) = ui.dnd_drop_zone::<PillPayload, _>(pill_frame(), |ui| {
        ui.label(egui::RichText::new(label).small().strong());
        if items.is_empty() {
            ui.label(egui::RichText::new("Drop field here").small().weak());
        }
        let mut remove_at = None;
        for (i, field) in items.iter_mut().enumerate() {
            let mut remove = false;
            draw_pill(ui, field, &mut remove);
            if remove {
                remove_at = Some(i);
            }
        }
        if let Some(i) = remove_at {
            items.remove(i);
            *dirty = true;
        }
    });
    if let Some(payload) = dropped {
        let field = payload.0.clone();
        if accepts(accepted, &field) {
            items.push(field);
            *dirty = true;
        }
    }
}

fn drop_pill_list_inline(
    ui: &mut egui::Ui,
    items: &mut Vec<ShelfField>,
    dirty: &mut bool,
) {
    let (_inner, dropped) = ui.dnd_drop_zone::<PillPayload, _>(pill_frame(), |ui| {
        ui.horizontal_wrapped(|ui| {
            if items.is_empty() {
                ui.label(egui::RichText::new("Drop fields here").small().weak());
            }
            let mut remove_at = None;
            for (i, field) in items.iter_mut().enumerate() {
                let mut remove = false;
                draw_pill(ui, field, &mut remove);
                if remove {
                    remove_at = Some(i);
                }
            }
            if let Some(i) = remove_at {
                items.remove(i);
                *dirty = true;
            }
        });
    });
    if let Some(payload) = dropped {
        items.push(payload.0.clone());
        *dirty = true;
    }
}

fn ui_click_ctrl(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.modifiers.ctrl || i.modifiers.command)
}

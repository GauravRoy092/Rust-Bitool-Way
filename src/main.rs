use eframe::egui;
use sqlx::sqlite::SqlitePoolOptions;
use std::{num::NonZeroUsize, path::PathBuf};

mod analytics;
mod app;
mod charts;
mod db;
mod engine;
mod ingest;
mod models;
mod show_me;
mod spec;

fn main() -> eframe::Result<()> {
    // All application data lives in a `data` folder next to the executable,
    // so the whole app folder can be moved around without losing anything.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let data_dir = exe_dir.join("data");
    let upload_dir = data_dir.join("uploads");
    std::fs::create_dir_all(&upload_dir).expect("cannot create data directory");

    // Local metadata store (SQLite) and analytical engine (DuckDB).
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");

    let db_path = data_dir.join("metadata.db");
    let url = format!("sqlite://{}?mode=rwc", db_path.to_string_lossy());
    let pool = runtime
        .block_on(SqlitePoolOptions::new().max_connections(5).connect(&url))
        .expect("cannot open metadata database");
    runtime
        .block_on(db::init_db(&pool))
        .expect("cannot initialize metadata database");

    let duckdb_path = data_dir.join("analytics.duckdb");
    let engine = engine::QueryEngine::new(&duckdb_path).expect("cannot open analytical engine");

    // Re-register previously imported files so dashboards survive restarts.
    match runtime.block_on(db::list_datasets(&pool)) {
        Ok(datasets) => {
            for ds in datasets {
                let path = PathBuf::from(&ds.file_path);
                if !path.exists() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let result = if ext == "xlsx" || ext == "xls" {
                    ingest::read_xlsx(&path).and_then(|(_, rows)| {
                        let headers = rows.first().cloned().unwrap_or_default();
                        let body = if rows.len() > 1 { &rows[1..] } else { &[] };
                        engine.register_rows(&ds.table_name, &headers, body).map(|_| ())
                    })
                } else {
                    engine.register_file(&ds.table_name, &path).map(|_| ())
                };
                if let Err(e) = result {
                    eprintln!("Could not restore dataset '{}': {}", ds.name, e);
                }
            }
        }
        Err(e) => eprintln!("Could not list datasets on startup: {}", e),
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("BiTool — Local Analytics Studio"),
        ..Default::default()
    };

    eframe::run_native(
        "BiTool",
        options,
        Box::new(move |cc| {
            // A dashboard editor benefits from predictable single-pass
            // rendering. This also prevents egui's debug PERF WARNING from
            // being shown while a Grid settles after a layout change.
            cc.egui_ctx.options_mut(|options| {
                options.max_passes = NonZeroUsize::new(1).unwrap();
            });
            Ok(Box::new(app::BiToolApp::new(
                pool.clone(),
                engine.clone(),
                upload_dir.clone(),
            )))
        }),
    )
}

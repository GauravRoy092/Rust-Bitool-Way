# BiTool — Offline Desktop Analytics Studio

BiTool is a free, fully offline desktop business-intelligence app built in Rust.
It combines **Metabase-style** quick data exploration and SQL with **Tableau-style**
interactive visual authoring and drag-drop dashboards — all running locally with no
internet, no Docker, no server.

![BiTool screenshot](docs/screenshot.png)

## Features

- **Import local data** — CSV, TSV, XLSX, XLS, Parquet, JSON, NDJSON
- **Worksheet builder** — drag fields onto shelves (Columns, Rows, Pages, Filters),
  choose mark types (bar, line, area, scatter, pie, table, KPI), configure marks
  (color, size, label, detail, tooltip), live preview with generated SQL
- **Show Me** — Tableau-style automatic mark-type suggestions from your shelves
- **Analytics** — trend lines (linear, log, exp, power, polynomial), reference
  lines (average, median, min, max, quantile, stddev, constant), conditional colors
- **Dashboards** — Floating (free-form grid) and Tiled (nested flex) layouts,
  drag/resize/reorder/duplicate widgets, multi-select, undo-friendly
- **SQL Lab** — read-only SQL against local data with validation
- **Visual settings** — per-widget format, axes, labels, legend, tooltips, colors
- **Transforms** — sort, top-N, row filters, field renames
- **Offline-first** — all data in `data/` next to the executable; move the whole
  folder and nothing breaks

## Build & run

### Prerequisites

- Rust (stable) — https://rustup.rs
- On Linux: `sudo dnf install webkit2gtk4.1-devel libsoup3-devel gtk3-devel` (Fedora)
  or `sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libgtk-3-dev` (Debian/Ubuntu)

### Build

```bash
cargo build --release --bin bitool
```

### Run

```bash
./target/release/bitool
```

Data is stored in `./data/` next to the binary. Copy the whole folder to move the app.

### Tests

```bash
cargo test
```

33 tests covering the engine, analytics, spec compilation, models, and database.

## Project structure

```
src/
  main.rs          — app entry point (eframe/egui)
  app.rs           — UI: sidebar, data screen, dashboard canvas, worksheet builder, SQL lab, settings
  engine.rs        — DuckDB query engine (register, execute, SQL generation)
  models.rs        — data structures (Dataset, Widget, Dashboard, Worksheet, etc.)
  db.rs            — SQLite metadata store
  analytics.rs     — trend fitting, reference lines, conditional colors
  spec.rs          — worksheet → SQL compiler
  show_me.rs       — automatic mark-type resolution
  charts.rs        — chart rendering (bar, line, area, scatter, pie, kpi, table)
  ingest.rs        — XLSX/XLS/CSV import (calamine)
```

## Tech stack

| Component | Crate |
|---|---|
| GUI | eframe 0.29 / egui 0.29 |
| Analytics engine | duckdb 1.1 (bundled) |
| Metadata store | sqlx 0.8 + SQLite |
| Excel import | calamine 0.38 (chrono feature) |
| Async runtime | tokio 1.38 |
| Serialization | serde 1.0 + serde_json |

## License

MIT — see LICENSE.
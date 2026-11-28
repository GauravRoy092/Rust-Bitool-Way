# BiTool — Offline Desktop Analytics Studio

<p align="center">
  <strong>Metabase + Tableau, offline, in a single binary.</strong><br>
  <em>Free, open-source, runs entirely on your machine. No server. No Docker. No internet.</em>
</p>

<p align="center">
  <a href="https://github.com/GauravRoy092/Rust-Bitool-Way/releases/tag/v0.1.0">
    <img src="https://img.shields.io/github/v/release/GauravRoy092/Rust-Bitool-Way?label=latest&color=blue" alt="Latest Release">
  </a>
  <a href="https://github.com/GauravRoy092/Rust-Bitool-Way/releases">
    <img src="https://img.shields.io/github/downloads/GauravRoy092/Rust-Bitool-Way/total?color=green" alt="Downloads">
  </a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey" alt="Platforms">
  <img src="https://img.shields.io/badge/license-MIT-blue" alt="License">
  <img src="https://img.shields.io/badge/offline-100%25-brightgreen" alt="Offline">
</p>

---

## What is BiTool?

BiTool is a **desktop business-intelligence application** built in Rust. It gives you the
power of Metabase's question-building and Tableau's visual authoring — but fully offline,
with no server, no Docker, and no cloud account.

Drop a CSV or Excel file, drag fields onto shelves, watch charts build themselves, arrange
dashboards with drag-and-drop, run SQL — all on your own machine, in under a second.

## Download

**[⬇ Download BiTool v0.1.0](https://github.com/GauravRoy092/Rust-Bitool-Way/releases/tag/v0.1.0)**

| Platform | Download | Size |
|---|---|---|
| Linux | [BiTool-Linux.zip](https://github.com/GauravRoy092/Rust-Bitool-Way/releases/download/v0.1.0/BiTool-Linux.zip) | ~30 MB |
| Windows | Coming soon | — |
| macOS | Coming soon | — |

**Linux quick start:**
```bash
unzip BiTool-Linux.zip
chmod +x BiTool/bitool
./BiTool/bitool
```

No installation. No account. No internet. Just run it.

## Features

### Data import
- CSV, TSV, TXT, JSON, NDJSON, Parquet, XLSX, XLS
- Automatic type inference (numbers, dates, booleans)
- Local file storage — your data never leaves your machine

### Worksheet builder (Metabase-style questions)
- Drag fields onto **Columns (X)**, **Rows (Y)**, **Pages**, and **Filters** shelves
- Dimension/measure toggle, discrete/continuous toggle, aggregation select
- **Show Me** — Tableau-style automatic mark-type suggestions
- Marks card: color, size, label, detail, tooltip channels
- Live preview chart + generated SQL panel
- Save and reuse worksheets across dashboards

### Dashboard (Tableau-style authoring)
- **Floating mode** — free-form grid with drag, resize, reorder, duplicate
- **Tiled mode** — nested flex layout (horizontal/vertical containers)
- Drag worksheets from the sidebar onto the dashboard
- Multi-select for bulk operations
- Visual settings panel (format, axes, labels, legend, colors, analytics)
- Auto-save with debounced persistence

### Analytics
- Trend lines: linear, logarithmic, exponential, power, polynomial (with R²)
- Reference lines: average, median, min, max, quantile, stddev, constant
- Conditional row coloring
- Transform: sort, top-N, row filters, field renames

### SQL Lab
- Read-only SQL editor (validated — no writes, no multi-statement)
- Dataset query chips for quick exploration
- Row limit slider + number input
- Execution time display

### Charts
Bar · Line · Area · Combo · Scatter · Pie · Table · KPI

## Screenshots

> _Coming soon — the app in action_

## Build from source

### Prerequisites
- Rust stable (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`)
- Linux: `sudo dnf install webkit2gtk4.1-devel libsoup3-devel gtk3-devel` (Fedora)
  or `sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libgtk-3-dev` (Debian/Ubuntu)

### Build

```bash
git clone https://github.com/GauravRoy092/Rust-Bitool-Way.git
cd Rust-Bitool-Way
cargo build --release --bin bitool
./target/release/bitool
```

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
  show_me.rs       — automatic mark-type resolution (Tableau-style)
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

## Architecture

- **Single binary** — no server, no Docker, no Node.js, no Python
- **Local-first** — all data in `data/` next to the executable
- **Portable** — copy the whole folder, it still works
- **Offline** — zero network calls at runtime

## License

MIT — see [LICENSE](LICENSE).

---

<p align="center">
  <strong>Built with Rust 🦀 — fast, offline, yours.</strong>
</p>

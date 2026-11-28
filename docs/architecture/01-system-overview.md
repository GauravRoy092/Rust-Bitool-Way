# System Overview — BiTool

## Vision

A local-first SQL dashboarding tool that runs on low-end hardware (4 GB RAM,
dual-core) across Windows, macOS and Linux, with no cloud, account or telemetry.

## Principles

1. **SQL is the interface.** Standard DuckDB SQL; no DAX or M-language.
2. **Local by default.** Metadata in SQLite, data in DuckDB/files, both under `data/`.
3. **Read-only by default.** User SQL is validated before execution: one statement
   only, SELECT/WITH/DESCRIBE/SHOW/EXPLAIN/VALUES allowed, write keywords rejected.
4. **Small and fast.** No JS framework, no chart library, no CDN. The UI is three
   static files embedded in the Rust binary.

## Components

| Component | Location | Responsibility |
| --- | --- | --- |
| HTTP API | `src/api.rs` | Routes, multipart upload, embedded UI assets, error mapping |
| Query engine | `src/engine.rs` | File registration in DuckDB, SQL validation, row → JSON mapping |
| Metadata store | `src/db.rs` | SQLite tables `datasets` and `dashboards` |
| Models | `src/models.rs` | Shared serde types |
| Frontend | `frontend/` | Grid canvas, properties drawer, SQL editor, SVG renderers |

## Data flow

```
upload (multipart) → data/uploads/<uuid>_<name>
                   → DuckDB: CREATE TABLE t_<uuid> AS SELECT * FROM read_*('path')
                   → SQLite: dataset row (id, table_name, schema_info, row_count)

dashboard edit → JS state.panels (JSON array) → PUT /api/dashboards/:id → SQLite

panel render → POST /api/sql {sql, limit}
             → validate_read_only → DuckDB prepare/query
             → JSON {columns, rows, execution_time_ms}
             → SVG bar/line/pie/stat or HTML table
```

## Persistence and recovery

- `data/analytics.duckdb` is the analytical store; tables created from uploads live here.
- `data/metadata.db` stores dashboards and dataset records.
- On startup the server re-registers any dataset files whose tables are missing,
  so a copied/incomplete `data/` directory can recover.

## Why not Arrow IPC yet?

The plan calls for Arrow IPC between Rust and the UI to avoid JSON parse cost on
weak CPUs. Today's result sets are capped at 10k rows, where JSON is fast enough and
far simpler. The `QueryResult` shape (`columns`, `rows`) is intentionally stable so
the transport can be swapped later without touching panel definitions.

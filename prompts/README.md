# AI Prompts

Copy-paste prompts for an AI coding assistant working on this repository. Always
ask it to read `README.md`, `docs/architecture/01-system-overview.md` and the
relevant source files before changing anything.

## 1. Add a chart type

> Read `frontend/app.js` and the README. Add a new `scatter` chart type to the
> dashboard UI: a pure-SVG renderer like `barChart`/`lineChart`, an entry in the
> add-panel picker, an entry in the properties dropdown, and handling in
> `renderPanelBody`. Use the first two numeric result columns for X/Y. Keep the
> code dependency-free and support the light/dark CSS variables. Do not change
> the Rust backend.

## 2. Add a file format

> Read `src/engine.rs`. Add support for loading `.xlsb` files (or another format)
> into DuckDB in `register_file`, following the existing `match ext` pattern.
> Add a unit test with a small fixture under `tests/fixtures/`, update the file
> input `accept` attribute in `frontend/index.html`, and document it in the
> README. If DuckDB needs an extension, fail gracefully with a helpful message.

## 3. Tauri shell (next phase)

> Read the README and `plan.txt`. Wrap this Axum-based app in a Tauri 2 shell so
> the Rust engine runs embedded (no separate server process). Keep the existing
> HTTP API working for development. Add `src-tauri/` scaffolding, a build script
> that embeds the frontend assets, and document Windows/macOS/Linux prerequisites.
> Do not rewrite the engine or the UI.

## 4. Arrow IPC transport

> The current `/api/sql` endpoint returns JSON. Add an alternative endpoint that
> returns Arrow IPC bytes from DuckDB `query_arrow`, and a frontend decoder using
> a tiny Arrow JS library, behind a feature flag. Preserve the existing JSON
> endpoint. Benchmark both with 100k rows and document the results in
> `docs/sop/02-performance-benchmarking.md`.

## 5. Variables / slicers

> Add dashboard variables: define `{{region}}` in the top bar, substitute values
> into panel SQL before sending `POST /api/sql`, and provide a dropdown whose
> options come from a `SELECT DISTINCT` query. Store variables in the dashboard
> JSON layout. Never interpolate into the Rust side without escaping — keep all
> substitution in the frontend and keep the read-only SQL validation intact.

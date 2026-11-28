# SOP — Development Workflow

## Local setup

1. Install Rust (stable) via <https://rustup.rs>. Node.js is **not** required for this phase.
2. Clone, then `cargo run` (first build compiles bundled DuckDB C++ and takes several minutes).
3. Open <http://localhost:3000>.

## Branches and commits

- `main` — always runnable.
- `feat/<topic>`, `fix/<topic>`, `docs/<topic>` — short-lived branches.
- Commits: `type(scope): short description` (e.g. `feat(charts): add stacked bars`).

## Before opening a PR

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test --all
```

Manual smoke test:

1. Start the server, upload `sample_sales.csv`.
2. Confirm the starter dashboard renders bar, stat and table panels.
3. Edit one panel's SQL, press Run, save, reload the page — layout must persist.
4. Try `DROP TABLE sales` in a panel: it must be rejected with a clear error.

## Adding a chart type

1. Add a render function in `frontend/app.js` (examples: `barChart`, `pieChart`).
2. Add the type to the picker in `openPanelModal()` and the properties dropdown.
3. Handle the type in `renderPanelBody()`.
4. Add a screenshot or a short note to the PR.

## Adding a data source format

1. Extend the `match ext` in `QueryEngine::register_file`.
2. Add a unit test using a tiny fixture file.
3. Update the `accept` attribute of `#file-input` in `frontend/index.html`.

## Release checklist (pre-Tauri)

- [ ] `cargo build --release` succeeds on Linux, macOS, Windows.
- [ ] `cargo test` passes.
- [ ] UI smoke test on a 4 GB machine / VM.
- [ ] Version bumped in `Cargo.toml`; CHANGELOG entry written.

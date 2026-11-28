# SOP — Performance Benchmarking

Targets from the plan (measure on the oldest laptop available, e.g. i5-4200U / 4 GB / HDD).

| Test | Target | How to measure |
| --- | --- | --- |
| Cold start → interactive | < 1.5 s | `time cargo run --release` after warm build |
| Import 1 GB CSV (50 cols) | < 30 s, < 200 MB RSS | `/usr/bin/time -v` on the server process |
| Open dashboard (10 panels) | < 500 ms | Browser DevTools → Network + Performance |
| Query 10 M rows GROUP BY | < 200 ms | `execution_time_ms` in the API response |
| Idle memory (dashboard open) | < 250 MB RSS | `ps -o rss` / Task Manager |
| JS payload | < 100 KB | `curl -s localhost:3000/app.js | wc -c` plus CSS |

## Current mitigations

- One DuckDB connection with `threads=2` avoids CPU/RAM spikes on dual-core machines.
- `LIMIT` caps results (10k in the UI, 50k hard maximum in the API).
- Tables render at most 200 rows; charts aggregate at most 24 categories (pie: top 7).
- All chart rendering is SVG generated in one pass; no virtual DOM, no animation loop.

## Known next steps

- Stream CSV → Parquet with Polars lazy/chunked reads before DuckDB registration.
- Serve Arrow IPC bytes and decode to TypedArrays in the browser for large results.
- Downsample time series in Rust (LTTB) instead of shipping every point.

#!/usr/bin/env bash
# End-to-end smoke test: requires the server running on :3000
set -euo pipefail
BASE=${BASE:-http://localhost:3000}

echo "→ health"
curl --retry 20 --retry-connrefused --retry-delay 1 -sf "$BASE/api/health"; echo

echo "→ upload sample_sales.csv"
RESP=$(curl -sf -F "name=sample_sales" -F "file=@sample_sales.csv" "$BASE/api/datasets")
echo "$RESP" | head -c 300; echo
DS_ID=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])' <<<"$RESP")

echo "→ raw SQL"
curl -sf -H 'content-type: application/json' \
  -d '{"sql":"SELECT region, SUM(amount) AS total FROM '"$(python3 -c 'import json,sys; print(json.loads(sys.argv[1])["table_name"])' "$RESP")"' GROUP BY 1 ORDER BY 2 DESC"}' \
  "$BASE/api/sql"; echo

echo "→ create dashboard"
BOARD=$(curl -sf -H 'content-type: application/json' \
  -d '{"title":"Smoke test","layout":[{"id":"p1","title":"Total","sql":"SELECT 42 AS answer","dataset_id":"'"$DS_ID"'","chart":{"type":"stat","x":"","y":"answer"},"w":6,"h":12}]}' \
  "$BASE/api/dashboards")
echo "$BOARD" | head -c 300; echo
BOARD_ID=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])' <<<"$BOARD")

echo "→ read dashboard back"
curl -sf "$BASE/api/dashboards/$BOARD_ID" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d["title"], len(d["layout"]), "panel(s)")'

echo "→ UI asset"
curl -sf "$BASE/" | grep -o '<title>[^<]*</title>'

echo "SMOKE TEST OK"

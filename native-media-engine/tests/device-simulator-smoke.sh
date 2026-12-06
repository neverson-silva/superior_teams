#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SOURCE="$SCRIPT_DIR/../tools/device-simulator/device-simulator.swift"
BIN=${1:-"$SOURCE"}
if [ -f "$BIN" ]; then
    BIN=$(mktemp -t device-simulator-smoke)
    swiftc -O -framework AVFoundation -framework CoreGraphics -framework Foundation -o "$BIN" "$SOURCE"
    trap 'rm -f "$BIN"' EXIT
fi

"$BIN" doctor --json | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["builtInMonitorOnline"] is True; assert d["architecture"] in ("arm64", "x86_64"); print("doctor JSON: ok")'
"$BIN" list monitors --json | python3 -c 'import json,sys; ds=json.load(sys.stdin); assert ds; assert any(d["builtIn"] for d in ds); print("monitor inventory/safety marker: ok")'
"$BIN" list cameras --json | python3 -c 'import json,sys; ds=json.load(sys.stdin); assert all("uniqueID" in d for d in ds); print("camera inventory: ok")'

internal_uuid=$("$BIN" list monitors --json | python3 -c 'import json,sys; print(next(d["uuid"] for d in json.load(sys.stdin) if d["builtIn"]))')
if "$BIN" disconnect monitor "$internal_uuid" --dry-run >/dev/null 2>&1; then
    echo "ERRO: monitor interno passou pela proteção" >&2
    exit 1
fi
echo "internal display guard: ok"

camera_id=$("$BIN" list cameras --json | python3 -c 'import json,sys; ds=json.load(sys.stdin); print(next((d["uniqueID"] for d in ds if "C920" in d["name"]), ds[0]["uniqueID"] if ds else "missing"))')
if [ "$camera_id" != "missing" ]; then
    "$BIN" disconnect camera "$camera_id" --dry-run >/dev/null
fi
echo "dry-run camera operation: ok"

watch_output=$(mktemp -t device-simulator-watch)
"$BIN" watch monitors --json >"$watch_output" 2>&1 &
watch_pid=$!
sleep 2
kill -TERM "$watch_pid"
wait "$watch_pid" 2>/dev/null || true
python3 - "$watch_output" <<'PY'
import json, pathlib, sys
content = pathlib.Path(sys.argv[1]).read_text().strip()
assert content == "" or all(isinstance(json.loads(line), dict) for line in content.splitlines())
print("watch JSON stream: ok")
PY
rm -f "$watch_output"

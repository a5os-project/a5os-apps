#!/usr/bin/env bash
# Run the synthetic GTK list test and local sampler benchmarks off the user's desktop.
set -euo pipefail
cd "$(dirname "$0")/../.."
binaries=$(cargo test --locked -j2 --release -p a5os-monitor --no-run --message-format=json |
    python3 -c 'import json, sys
for line in sys.stdin:
    obj = json.loads(line)
    if obj.get("executable") and obj["profile"]["test"]:
        print(obj["executable"])')
mapfile -t tests <<<"$binaries"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
env -i HOME="$sandbox" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$sandbox" \
    XDG_CONFIG_DIRS="$sandbox/system" XDG_CONFIG_HOME="$sandbox/config" XDG_CACHE_HOME="$sandbox/cache" \
    XDG_DATA_HOME="$sandbox/data" XDG_STATE_HOME="$sandbox/state" GSETTINGS_BACKEND=memory \
    GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none GDK_DEBUG=no-portals \
    xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' dbus-run-session -- \
    bash -eu -s -- "${tests[@]}" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
for binary do
    test -x "$binary"
    "$binary" --include-ignored --test-threads=1 --nocapture
done
SESSION

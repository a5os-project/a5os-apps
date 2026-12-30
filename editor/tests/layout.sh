#!/usr/bin/env bash
# Compile outside the private desktop, then launch only the regression test.
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=$(cargo test --locked -p a5os-editor --no-run --message-format=json |
    /usr/bin/python3 -I -c 'import json, sys
[exe] = [v["executable"] for v in map(json.loads, sys.stdin) if v.get("executable")]
print(exe)')
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
mkdir -m 700 home run
env -i HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" PATH=/usr/bin:/bin LANG=C.UTF-8 \
    GDK_BACKEND=x11 GDK_DEBUG=no-portals GTK_A11Y=none GSK_RENDERER=cairo \
    GSETTINGS_BACKEND=memory A5OS_EDITOR_FIXTURE=1 \
    xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' dbus-run-session -- \
    bash -eu -s -- "$binary" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
exec "$1" --ignored --exact find::tests::distant_match_survives_initial_layout
SESSION

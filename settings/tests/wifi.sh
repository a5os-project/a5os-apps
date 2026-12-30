#!/bin/bash
# CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="$PWD/apps/settings/tests/wifi.sh" \
#   cargo test --locked --manifest-path apps/Cargo.toml -p a5os-settings wifi_dialogs -- --ignored
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} != --private ]]; then
    exec "$here/session.sh" bash "$here/wifi.sh" --private "$@"
fi
shift
[[ $GSETTINGS_BACKEND == memory && $XDG_RUNTIME_DIR == "$HOME/runtime" &&
    $DBUS_SYSTEM_BUS_ADDRESS == "$DBUS_SESSION_BUS_ADDRESS" ]]
export A5OS_WIFI_LOG="$HOME/actions"
/usr/bin/python3 "$here/wifi.py" > "$A5OS_WIFI_LOG" &
mock=$!
trap 'kill "$mock" 2>/dev/null || true' EXIT
for ((i=0;i<100;i++)); do
    if grep -q '^ready$' "$A5OS_WIFI_LOG"; then break; fi
    sleep .05
done
grep -q '^ready$' "$A5OS_WIFI_LOG"
"$@"

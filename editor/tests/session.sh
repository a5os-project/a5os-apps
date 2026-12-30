#!/usr/bin/env bash
# Run from apps/ with a built binary, optionally given as the first argument.
set -euo pipefail

binary=$(realpath "${1:-${CARGO_TARGET_DIR:-target}/debug/a5os-editor}")
test -x "$binary"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
export HOME=$sandbox/home XDG_RUNTIME_DIR=$sandbox/run XDG_CONFIG_HOME=$sandbox/config
export XDG_DATA_HOME=$sandbox/data XDG_CACHE_HOME=$sandbox/cache XDG_STATE_HOME=$sandbox/state
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER
export GSETTINGS_BACKEND=memory GDK_BACKEND=x11 GTK_A11Y=none GSK_RENDERER=cairo
export GDK_DEBUG=no-portals XDG_CURRENT_DESKTOP=gtk GIO_USE_VFS=local GIO_USE_VOLUME_MONITOR=unix

cd "$HOME"
timeout 55 xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- bash -eu -s "$binary" <<'SESSION'
openbox >/dev/null 2>&1 &
wm=$!
printf 'alpha alpha\n' > sample.txt
"$1" "file://$HOME/sample.txt" >editor.log 2>&1 &
pid=$!
trap 'kill "$wm" "$pid" 2>/dev/null || true; cat editor.log' EXIT
window() { xdotool search --sync --onlyvisible --name "$1" | head -1; }
keys() { xdotool key --delay 80 "$@"; sleep .3; }
win=$(window 'sample.txt')
xdotool windowactivate --sync "$win"
sleep .4
# A validation failure must not change the document.
keys ctrl+shift+j
keys Return
keys ctrl+s
test "$(cat sample.txt)" = 'alpha alpha'
# Keep input focus and both rows of Find and Replace at a narrow width.
keys ctrl+h
xdotool windowsize --sync "$win" 360 540
sleep .35
xdotool type missing
keys Escape ctrl+Home ctrl+h
xdotool getwindowgeometry --shell "$win" | grep -qx WIDTH=360
xdotool type alpha
keys Tab shift+Tab Return shift+Return Tab
xdotool type beta
keys Return Escape ctrl+s
test "$(cat sample.txt)" = 'beta alpha'
keys ctrl+z ctrl+s
test "$(cat sample.txt)" = 'alpha alpha'
keys ctrl+shift+z ctrl+s
test "$(cat sample.txt)" = 'beta alpha'

# Replace All is a single undo step, even with multiple matches.
keys ctrl+h
keys ctrl+a
xdotool type a
keys Tab ctrl+a
xdotool type X
keys Tab Tab Return
keys Escape ctrl+s
test "$(cat sample.txt)" = 'betX XlphX'
keys ctrl+z ctrl+s
test "$(cat sample.txt)" = 'beta alpha'

# Cancel the dirty-close prompt. A later external write must survive Save.
keys ctrl+End
xdotool type draft
keys ctrl+w
keys Escape
printf 'external' > sample.txt
keys ctrl+s
test "$(cat sample.txt)" = external
# The conflict dialog offers Save As. Cancel the chooser and keep editing.
keys Return
window 'Save As' >/dev/null
keys Escape
xdotool getwindowname "$win" | grep -q '^• sample.txt'
keys ctrl+shift+s
window 'Save As' >/dev/null
keys ctrl+a
xdotool type copy.txt
keys Return
window 'copy.txt' >/dev/null
test "$(cat copy.txt)" = $'beta alpha\ndraft'
test "$(cat sample.txt)" = external
keys ctrl+n
window 'Untitled' >/dev/null
# Paste a complete path into GTK’s chooser to avoid filename completion races.
# Both clipboard endpoints are inside this temporary X server.
xdotool type "$HOME/sample.txt"
keys ctrl+a ctrl+c ctrl+z
keys ctrl+w
xdotool windowactivate --sync "$win"
keys ctrl+o
window 'Open Files' >/dev/null
keys ctrl+l
keys ctrl+a ctrl+v
keys Return
window 'sample.txt' >/dev/null
sleep .4
keys ctrl+End
xdotool type revised
keys ctrl+w
keys Return
test "$(cat sample.txt)" = externalrevised

# Preserve duplicate names and numeric spelling. The command only edits the
# buffer until Save, and a single Undo restores the original bytes.
printf '%s\n' '{"n":1234567890123456789012345,"n":1.2300e+999}' > data.json
cp data.json original
"$1" data.json
window 'data.json' >/dev/null
sleep .4
keys ctrl+shift+j
cmp original data.json
keys ctrl+s
printf '%s\n' '{' '  "n": 1234567890123456789012345,' '  "n": 1.2300e+999' '}' | cmp - data.json
keys ctrl+z ctrl+s
cmp original data.json
keys ctrl+w

# Search across multiple batches of UTF-8 lines and wrap in both directions.
printf 'needle first\n' > events.txt
printf 'café 東京 completed request %s\n' {1..6000} >> events.txt
printf '🎉 needle last\n' >> events.txt
cp events.txt original
"$1" events.txt
window 'events.txt' >/dev/null
sleep .4
keys ctrl+h
xdotool type needle
sleep .4
keys Return Return shift+Return Tab
xdotool type found
keys Return Escape ctrl+s
sed '$s/needle/found/' original | cmp - events.txt
keys ctrl+z ctrl+s
cmp original events.txt
keys ctrl+w
xdotool windowactivate --sync "$win"
keys ctrl+w
wait "$pid"
if grep -E "CRITICAL|panicked" editor.log; then exit 1; fi
echo 'Editor session passed'
SESSION

#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."
if [[ -n ${2:-} ]]; then
    binary=$(realpath "$2")
else
    cargo build --locked -j2 -p a5os-calculator
    binary=$(realpath "${CARGO_TARGET_DIR:-target}/debug/a5os-calculator")
fi
output=$(realpath -m "${1:-../dist/calculator}")
mkdir -p "$output"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
for scheme in light dark; do
    home="$sandbox/$scheme"
    mkdir -m 700 "$home"
    env -i HOME="$home" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$home" \
        XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache" \
        XDG_DATA_HOME="$home/data" XDG_STATE_HOME="$home/state" \
        GTK_USE_PORTAL=0 NO_AT_BRIDGE=1 GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none GSETTINGS_BACKEND=memory \
        XDG_CURRENT_DESKTOP=A5OS:GNOME ADW_DEBUG_COLOR_SCHEME="prefer-$scheme" \
        timeout 40 xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' \
        dbus-run-session -- bash -eu -s -- "$binary" "$output" "$scheme" <<'SESSION'
"$1" >"$HOME/app.log" 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || true; cat "$HOME/app.log"' EXIT
output=$2
window=$(xdotool search --sync --onlyvisible --name '^Calculator$' | head -1)
xdotool windowfocus "$window"
capture() {
    sleep 0.35
    import -window root -trim +repage "$output/$1.png"
}
clipboard() {
    python3 -I - "$1" <<'PYTHON'
import gi
import sys
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, Gdk, GLib
Gtk.init()
loop = GLib.MainLoop()
result = []
def receive(clipboard, task):
    result.append(clipboard.read_text_finish(task))
    loop.quit()
Gdk.Display.get_default().get_clipboard().read_text_async(None, receive)
loop.run()
assert result == [sys.argv[1]], (result, sys.argv[1])
PYTHON
}
result() {
    xdotool key ctrl+c
    sleep .08
    clipboard "$1"
}
click() { xdotool mousemove --window "$window" "$1" "$2" click 1; }
sleep .4
xdotool key ctrl+h
capture "empty-$3"
xdotool key Escape
sleep .3
xdotool type '0.1+0.2'
xdotool key Return
result 0.3
xdotool type '(125+75)*1.25'
xdotool key Return
sleep 1
capture "$3"
result 250
xdotool type '*2'
xdotool key Return
result 500
xdotool type '30/0'
xdotool key Return
capture "error-$3"
# Copying an invalid expression must leave the previous clipboard untouched.
result 500
xdotool key BackSpace 2 Return Return
result 15
xdotool key Escape ctrl+h
capture "history-$3"
# Copy the previous row without replacing the current calculation.
click 220 188
clipboard 500
click 64 131
sleep .5
capture "reuse-$3"
result 15
xdotool key Escape
xdotool type '1/3'
result 0.3333333333333333
xdotool key Return
xdotool type '*3'
xdotool key Return
result 1
xdotool key ctrl+v
sleep .25
# Use the physical X11 keypad plus code. xdotool adds Alt for KP_Add.
xdotool key 86
xdotool key KP_2 KP_Enter
capture "pad-$3"
result 3
xdotool key Escape
xdotool type '240-15%'
xdotool key Return
xdotool mousemove 700 650
xdotool windowsize --sync "$window" 300 504
sleep 1
capture "narrow-$3"
result 204
# Narrow keypad. Clear, then (9 + 2) × 4, with one correction.
click 50 220
click 116 220
click 183 279
click 250 397
click 183 398
click 183 456
click 116 398
click 116 220
click 250 279
click 50 338
click 250 456
capture "buttons-$3"
click 42 145
clipboard 44
xdotool key ctrl+a
xdotool type '12+3'
xdotool key Left BackSpace minus End Return
result 9
xdotool key ctrl+h
sleep .35
click 220 83
sleep .3
xdotool key ctrl+h
capture "cleared-$3"
xdotool key Escape
sleep .3
xdotool key ctrl+w
wait "$app"
if grep -E 'WARNING|CRITICAL|ERROR|parser error' "$HOME/app.log" |
    grep -vE 'Gdk-WARNING .*gdk_frame_timings_submitted\(\) called on submitted frame\.$'; then
    exit 1
fi
SESSION
done
printf 'Calculator checks passed. Captures in %s\n' "$output"

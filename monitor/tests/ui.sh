#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."
if [[ -n ${2:-} ]]; then
    binary=$(realpath "$2")
else
    cargo build --locked -j2 -p a5os-monitor
    binary=$(realpath "${CARGO_TARGET_DIR:-target}/debug/a5os-monitor")
fi
output=$(realpath -m "${1:-../dist/monitor}")
mkdir -p "$output"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
for scheme in light dark; do
    home="$sandbox/$scheme"
    mkdir -m 700 "$home"
    env -i HOME="$home" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$home" \
        XDG_CONFIG_DIRS="$home/system" XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache" \
        XDG_DATA_HOME="$home/data" XDG_STATE_HOME="$home/state" \
        GDK_DEBUG=no-portals GTK_USE_PORTAL=0 NO_AT_BRIDGE=1 GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none GSETTINGS_BACKEND=memory \
        XDG_CURRENT_DESKTOP=A5OS:GNOME ADW_DEBUG_COLOR_SCHEME="prefer-$scheme" \
        timeout 160 xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' \
        dbus-run-session -- bash -eu -s -- "$binary" "$output" "$scheme" "${MONITOR_HISTORY_SECONDS:-6}" "${MONITOR_CAPTURE_GPU:-0}" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
mkdir -p "$XDG_CONFIG_DIRS/autostart"
printf '[Desktop Entry]\nType=Application\nName=Example app\nExec=/bin/true\n' >"$XDG_CONFIG_DIRS/autostart/example.desktop"
python3 -I monitor/tests/services.py >"$HOME/service.log" &
mock=$!
gdbus wait --session --timeout 5 org.freedesktop.systemd1
python3 -I -c 'import time; open("/proc/self/comm","w").write("monitor-fixture"); import threading; threading.Thread(target=time.sleep,args=(180,),name="Render worker",daemon=True).start(); time.sleep(180)' &
child=$!
python3 -I -c 'import time; open("/proc/self/comm","w").write("monitor-fixture"); time.sleep(180)' &
other=$!
"$1" >"$HOME/app.log" 2>&1 &
app=$!
trap 'kill "$app" "$child" "$other" "$mock" 2>/dev/null || true; cat "$HOME/app.log"' EXIT
output=$2
window=$(xdotool search --sync --onlyvisible --name '^System Monitor$' | head -1)
xdotool windowfocus "$window"
capture() {
    sleep .45
    import -window root -trim +repage "$output/$1.png"
}
xdotool mousemove 1200 780
if [[ $3 == dark ]]; then sleep "${4:-6}"; else sleep 6; fi
capture "$3"
xdotool mousemove --window "$window" 1013 102 click 1 mousemove 1200 780
capture "logical-$3"
xdotool mousemove --window "$window" 994 185 click 1
sleep .2
xdotool key End Return
xdotool mousemove 1200 780
capture "long-history-$3"
xdotool mousemove --window "$window" 375 239 click 1 mousemove 1200 780
capture "cpu-thread-$3"
if [[ $5 == 1 ]]; then
    xdotool mousemove --window "$window" 128 309 click 1 mousemove 1200 780
    capture "gpu-$3"
fi
for item in memory:137 disk:194 network:252 cpu:80; do
    xdotool mousemove --window "$window" 128 "${item#*:}" click 1 mousemove 1200 780
    capture "${item%:*}-$3"
done
xdotool key ctrl+m
mini=$(xdotool search --onlyvisible --sync --name '^Mini Monitor$' | head -1)
xdotool windowfocus "$mini"
sleep .35
import -window "$mini" "$output/mini-$3.png"
xdotool key ctrl+m
sleep .35
xdotool windowfocus "$window"
xdotool key ctrl+4
capture "startup-$3"
xdotool mousemove --window "$window" 972 178 click 1
capture "startup-confirm-$3"
xdotool key Tab Return
sleep .5
grep -qx Hidden=true "$XDG_CONFIG_HOME/autostart/example.desktop"
xdotool key ctrl+7
capture "services-$3"
xdotool mousemove --window "$window" 838 178 click 1 mousemove 1200 780
capture "service-info-$3"
grep -qx details "$HOME/service.log"
xdotool key Escape
sleep .35
xdotool mousemove --window "$window" 990 178 click 1
capture "service-confirm-$3"
xdotool key Tab Return
sleep .5
grep -qx stopped "$HOME/service.log"
for page in 3 5 6 1; do
    xdotool key "ctrl+$page"
    sleep 1.2
    xdotool key ctrl+f
    xdotool type 'monitor-fixture'
    capture "page-$page-$3"
    xdotool key Escape
done
xdotool mousemove --window "$window" 450 470 click --repeat 6 5
sleep 1.4
capture "scroll-$3"
xdotool key ctrl+p ctrl+f
xdotool type 'monitor-fixture'
capture "search-$3"
xdotool mousemove --window "$window" 266 166 click 1
capture "group-$3"
xdotool key ctrl+f
xdotool type "$child"
sleep .35
xdotool mousemove --window "$window" 970 166 click 1 mousemove 1200 780
sleep .9
capture "threads-$3"
xdotool type 'Render worker'
capture "thread-filter-$3"
xdotool key Escape
sleep .25
xdotool key Escape
sleep .35
capture "thread-closed-$3"
xdotool mousemove --window "$window" 440 166 click --repeat 2 --delay 70 1 mousemove 1200 780
sleep .5
capture "overview-$3"
xdotool mousemove --window "$window" 752 566 click 1 mousemove 1200 780
capture "controls-$3"
xdotool key Escape
sleep .35
xdotool key Escape
sleep .35
xdotool mousemove --window "$window" 1002 166 click 1
capture "confirm-$3"
# The modal scrim must change the sidebar as well as the process row.
scheme=$3
pixel() { magick "$output/$1-$scheme.png" -format '%[pixel:p{64,480}]' info:; }
[[ $(pixel "confirm") != "$(pixel "search")" ]]
[[ $(pixel "threads") != "$(pixel "thread-closed")" ]]
[[ $(pixel "overview") != "$(pixel "thread-closed")" ]]
[[ $(pixel "controls") != "$(pixel "overview")" ]]
xdotool key Escape
sleep .35
kill -0 "$child"
xdotool key ctrl+f
xdotool type 'no-matching-process'
capture "empty-$3"
xdotool key Escape ctrl+p ctrl+f
xdotool type 'monitor-fixture'
xdotool mousemove --window "$window" 1014 82 click 1 mousemove 1200 780
capture "columns-$3"
# Move from Owner to GPU memory, then allow the next live sample to arrive.
xdotool key Tab Tab Tab Tab space Escape
sleep 1.2
capture "gpu-memory-$3"
xdotool key ctrl+f Escape
sleep 1.2
xdotool mousemove --window "$window" 950 130 click 1
xdotool mousemove 1200 780
xdotool windowsize --sync "$window" 700 510
capture "narrow-processes-$3"
xdotool key ctrl+2
capture "narrow-$3"
xdotool key ctrl+w
wait "$app"
if grep -E 'WARNING|CRITICAL|ERROR|parser error' "$HOME/app.log" |
    grep -vE 'Gdk-WARNING .*gdk_frame_timings_submitted\(\) called on submitted frame\.$'; then
    exit 1
fi
SESSION
done
printf 'Monitor checks passed. Captures in %s\n' "$output"

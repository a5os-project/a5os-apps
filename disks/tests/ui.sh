#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=$(cargo test --locked -p a5os-disks -j2 --no-run --message-format=json |
    /usr/bin/python3 -c 'import json,sys
for record in map(json.loads,sys.stdin):
    if record.get("executable"): print(record["executable"])')
output=$(realpath -m "${1:-../dist/disks}")
mkdir -p "$output"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
# Exclude session auto-activation (portal, file manager, external services).
cat > "$sandbox/bus.conf" <<'BUS'
<busconfig>
  <type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>
  </policy>
</busconfig>
BUS
# Use the packaged icons and session defaults even on a stock Debian builder.
schemas=/usr/share/glib-2.0/schemas
if [[ -n ${2:-} ]]; then
    mkdir -p "$sandbox/data/icons" "$sandbox/schemas"
    ln -s "$2/icons/A5OS" "$sandbox/data/icons/A5OS"
    cp "$schemas"/*.{xml,override} "$sandbox/schemas/"
    schemas=$sandbox/schemas
    cp "$2/glib-2.0/schemas/90_a5os.gschema.override" "$schemas/"
    glib-compile-schemas --strict "$schemas"
fi
env -i GSETTINGS_SCHEMA_DIR="$schemas" HOME="$sandbox" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$sandbox" \
    XDG_CONFIG_HOME="$sandbox/config" XDG_CACHE_HOME="$sandbox/cache" \
    XDG_DATA_HOME="$sandbox/data" XDG_STATE_HOME="$sandbox/state" \
    MESA_SHADER_CACHE_DISABLE=true GIO_USE_VFS=local GDK_DISABLE=gl,vulkan GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none GSETTINGS_BACKEND=memory \
    XDG_CURRENT_DESKTOP=A5OS:GNOME ADW_DEBUG_COLOR_SCHEME=prefer-light \
    timeout 40 xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' \
    dbus-run-session --config-file="$sandbox/bus.conf" -- bash -eu -s -- "$binary" "$output" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
if [[ -L $XDG_DATA_HOME/icons/A5OS ]]; then
    test -s "$XDG_DATA_HOME/icons/A5OS/scalable/actions/folder-open-symbolic.svg"
    test "$(gsettings get org.gnome.desktop.interface icon-theme)" = "'A5OS'"
fi
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME"
cat > "$HOME/record" <<'RECORDER'
#!/bin/sh
echo "$1" > "$HOME/open.log"
RECORDER
chmod +x "$HOME/record"
cat > "$XDG_DATA_HOME/applications/fixture.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Files fixture
Exec=$HOME/record %f
MimeType=inode/directory;
DESKTOP
printf '[Default Applications]\ninode/directory=fixture.desktop;\n' > "$XDG_CONFIG_HOME/mimeapps.list"
export XDG_DATA_DIRS=$HOME/share
mkdir "$XDG_DATA_DIRS"
ln -s /usr/share/icons /usr/share/mime /usr/share/glib-2.0 "$XDG_DATA_DIRS/"
/usr/bin/python3 disks/tests/udisks.py >"$HOME/service.log" 2>&1 &
service=$!
trap 'kill "$service" "${app:-}" 2>/dev/null || true; cat "$HOME/"*.log' EXIT
until grep -qx Ready "$HOME/service.log"; do kill -0 "$service"; sleep 0.05; done
output=$2
start() {
    "$1" --ignored --exact fixture_window --nocapture >>"$HOME/app.log" 2>&1 &
    app=$!
    window=$(xdotool search --sync --onlyvisible --name '^Disks$' | head -1)
    xdotool windowfocus "$window" mousemove 3 3
}
capture() {
    xdotool mousemove 2 2
    sleep 0.55
    import -window root -trim +repage "$output/$1.png"
}
click() { xdotool mousemove --window "$window" "$1" "$2" click 1; }
change() {
    gdbus call --session --dest org.freedesktop.UDisks2 --object-path /org/freedesktop/UDisks2 \
        --method org.a5os.Test.Change "$1" >/dev/null
}
start "$1"
capture normal
before=$(grep -cx Read "$HOME/service.log")
change progress
sleep .4
[[ $(grep -cx Read "$HOME/service.log") == "$before" ]]
# Updating a different drive should leave this page and its usage queries alone.
usage=$(grep -cx Usage "$HOME/app.log")
change other
sleep .4
[[ $(grep -cx Read "$HOME/service.log") == $((before+1)) ]]
[[ $(grep -cx Usage "$HOME/app.log") == "$usage" ]]
change normal
sleep .4
click 876 374
sleep .35
grep -qx / "$HOME/open.log"
click 104 144
capture usb
click 855 300
capture mounted
xdotool windowsize --sync "$window" 360 480
capture narrow
xdotool mousemove --window "$window" 160 385 click --repeat 6 5
capture bottom
click 29 28
capture sidebar
click 334 240
sleep .35
xdotool windowsize --sync "$window" 940 665
sleep .4
change busy
sleep .35
click 800 301
capture busy
grep -qx Busy "$HOME/service.log"
change normal
sleep .35
click 800 301
capture unmounted
click 872 110
capture ejected
diff -u <(printf 'Mount\nBusy\nUnmount\nEject\n') <(grep -E '^(Mount|Busy|Unmount|Eject)$' "$HOME/service.log")
before=$(grep -cx Read "$HOME/service.log")
change empty
capture empty
[[ $(grep -cx Read "$HOME/service.log") == $((before+1)) ]]
change error
capture error
change normal
capture restored
usage=$(grep -cx Usage "$HOME/app.log")
xdotool key ctrl+r
sleep .35
[[ $(grep -cx Read "$HOME/service.log") == $((before+4)) ]]
[[ $(grep -cx Usage "$HOME/app.log") == $((usage+2)) ]]
xdotool key ctrl+q
wait "$app"
export ADW_DEBUG_COLOR_SCHEME=prefer-dark
start "$1"
capture dark
xdotool key ctrl+q
wait "$app"
export ADW_DEBUG_HIGH_CONTRAST=1
start "$1"
capture contrast
xdotool key ctrl+q
wait "$app"
if grep -E 'WARNING|CRITICAL|ERROR|parser error' "$HOME/app.log" |
    grep -vE 'Gdk-WARNING .*gdk_frame_timings_submitted\(\) called on submitted frame\.$'; then exit 1; fi
SESSION

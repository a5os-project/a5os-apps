#!/bin/bash
# Real libmpv, a silent local clip, private X server and session bus.
set -euo pipefail

player=$(realpath "${1:-${CARGO_TARGET_DIR:-target}/release/a5os-player}")
test -x "$player"
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
cd "$temp"
mkdir -m 700 home runtime
ffmpeg -v error -f lavfi -i color=c=lime:s=960x540:r=24 -t 25 -threads 2 \
    -metadata title="Player fixture" -c:v mpeg4 'Test video.mp4'
env -i HOME="$PWD/home" USER="$(id -un)" PATH=/usr/bin:/bin LANG=C.UTF-8 \
    XDG_RUNTIME_DIR="$PWD/runtime" GSETTINGS_BACKEND=memory GTK_A11Y=none \
    LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=gl GDK_BACKEND=x11 \
    LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" PLAYER="$player" \
    xvfb-run -a -s '-screen 0 1280x900x24 +extension GLX -nolisten tcp' \
    dbus-run-session -- timeout 45 bash -eu <<'SESSION'
openbox >/dev/null 2>&1 &
sleep .25
"$PLAYER" 'Test video.mp4' &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
interface=org.mpris.MediaPlayer2.Player
call() {
    gdbus call --session --dest org.mpris.MediaPlayer2.a5osPlayer \
        --object-path /org/mpris/MediaPlayer2 --method "$@"
}
get() { call org.freedesktop.DBus.Properties.Get "$interface" "$1"; }
expect() {
    for attempt in {1..100}; do
        if get "$1" 2>/dev/null | grep -q "$2"; then return; fi
        sleep .05
    done
    get "$1"
    echo "Expected $1 to contain $2" >&2
    exit 1
}
check_video() {
    # Verify a green frame rather than relying solely on libmpv's clock.
    sleep .4
    import -window "$(xdotool getactivewindow)" -gravity center -crop 180x90+0+0 sample.png
    convert sample.png -format '%[fx:mean.g-mean.r]' info: | awk '{exit !($1 > .97)}'
}
expect PlaybackStatus Playing
expect Metadata 'Player fixture'
call "$interface.Pause"
expect PlaybackStatus Paused
call "$interface.Seek" 7000000
expect Position 'int64 [789][0-9]\{6\}'
check_video
xdotool key p
check_video
xdotool getactivewindow getwindowgeometry --shell | grep -E '^WIDTH=4[0-9]{2}$'
xdotool key Escape
sleep .3
# The paused timeline must catch up on return even if no more clock
# updates arrive. Seeking from below halfway to 80% fills its center.
timeline_center() {
    import -window "$(xdotool getactivewindow)" -gravity south -crop 120x30+0+63 "$1"
}
timeline_center before.png
xdotool key f
check_video
xdotool key 8
expect Position 'int64 20[0-9]\{6\}'
expect PlaybackStatus Paused
xdotool key Escape
sleep .3
timeline_center after.png
convert before.png after.png -compose difference -composite -format '%[fx:mean]' info: \
    | awk '{exit !($1 > .01)}'
window=$(xdotool getactivewindow)
xdotool windowsize "$window" 360 360
check_video
xdotool getwindowgeometry --shell "$window" | grep '^WIDTH=360$'
# Exercise real GTK shortcuts and check libmpv state independently via MPRIS.
xdotool key 5
expect Position 'int64 12[0-9]\{6\}'
xdotool key Left
expect Position 'int64 2[0-9]\{6\}'
xdotool key Home
expect Position 'int64 0'
xdotool key Down
expect Volume '0\.9[45]'
xdotool key Up
expect Volume '1\.0'
# Hovering over the narrow timeline must leave playback alone. Clicking
# its midpoint should seek halfway through the 25-second clip.
xdotool mousemove --window "$window" 180 282
sleep .2
expect Position 'int64 0'
xdotool click 1
expect Position 'int64 1[12][0-9]\{6\}'
xdotool mousemove --window "$window" 180 150 click 1
expect PlaybackStatus Playing
xdotool click --repeat 2 --delay 90 1
check_video
xdotool getwindowgeometry --shell "$window" | grep '^WIDTH=1280$'
expect PlaybackStatus Playing
xdotool key Escape
sleep .3
xdotool key ctrl+slash
sleep .2
xdotool key Escape
sleep .2
call "$interface.Pause"
expect PlaybackStatus Paused
xdotool mousemove --window "$window" 180 150 click 1
expect PlaybackStatus Playing
xdotool click 1
expect PlaybackStatus Paused
xdotool key space
expect PlaybackStatus Playing
call "$interface.Stop"
expect PlaybackStatus Stopped
"$PLAYER" 'Test video.mp4'
expect PlaybackStatus Playing
"$PLAYER" missing.mp4
expect PlaybackStatus Stopped
"$PLAYER" "Test video.mp4"
expect PlaybackStatus Playing
# A playlist with the name of a video must not send anything anywhere.
python3 -I -c 'import socket
server = socket.create_server(("127.0.0.1", 0))
print(server.getsockname()[1], file=open("port", "w"), flush=True)
server.accept()
open("visited", "w")' &
server=$!
until [[ -s port ]]; do sleep .05; done
printf '#EXTM3U\nhttp://127.0.0.1:%s/?secret\n' "$(<port)" > clip.mp4
"$PLAYER" clip.mp4
expect PlaybackStatus Stopped
sleep .5
kill "$server"
test ! -e visited
"$PLAYER" "Test video.mp4"
expect PlaybackStatus Playing
call org.mpris.MediaPlayer2.Quit
wait "$pid"
trap - EXIT
SESSION

# Logout can disconnect the session bus before the compositor closes. Keep
# the private display alive long enough to exercise the MPRIS name-lost path.
env -i HOME="$PWD/home" USER="$(id -un)" PATH=/usr/bin:/bin LANG=C.UTF-8 \
    XDG_RUNTIME_DIR="$PWD/runtime" GSETTINGS_BACKEND=memory GTK_A11Y=none \
    LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=gl GDK_BACKEND=x11 \
    LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" PLAYER="$player" \
    xvfb-run -a -s '-screen 0 1280x900x24 +extension GLX -nolisten tcp' \
    timeout 20 bash -eu <<'LOGOUT'
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/player-bus"
dbus-daemon --session --nofork --address="$DBUS_SESSION_BUS_ADDRESS" &
bus=$!
trap 'kill "$bus" 2>/dev/null || true' EXIT
for i in {1..100}; do test -S "$XDG_RUNTIME_DIR/player-bus" && break; sleep .03; done
"$PLAYER" 'Test video.mp4' >logout.log 2>&1 &
pid=$!
trap 'kill "$pid" "$bus" 2>/dev/null || true; cat logout.log' EXIT
gdbus wait --session --timeout 8 org.mpris.MediaPlayer2.a5osPlayer
kill "$bus"
wait "$bus" || true
trap 'kill "$pid" 2>/dev/null || true; cat logout.log' EXIT
sleep .5
if grep -Eq 'panicked|cannot unwind' logout.log; then exit 1; fi
if kill -0 "$pid" 2>/dev/null; then kill "$pid"; fi
wait "$pid" || [[ $? == 143 ]]
trap - EXIT
LOGOUT

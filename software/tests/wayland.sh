#!/usr/bin/env bash
# Launch the real desktop action in a disposable GNOME session.
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=$(realpath "${1:-${CARGO_TARGET_DIR:-target}/debug/a5os-software}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir -m 700 "$tmp"/{home,run,config,cache,data,state,bin}
mkdir -p "$tmp"/{data/applications,data/icons/hicolor/scalable/apps,home/user,home/system}
install -m755 software/tests/{curl,flatpak,soar} "$tmp/bin/"
install -m755 "$binary" "$tmp/bin/a5os-software"
install -m644 software/data/org.a5os.Software.desktop "$tmp/data/applications/"
install -m644 data/org.a5os.Software.svg "$tmp/data/icons/hicolor/scalable/apps/"
if ! env -i HOME="$tmp/home" USER="$(id -un)" PATH="$tmp/bin:/usr/bin:/bin" LANG=C.UTF-8 \
    XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" \
    XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" GSETTINGS_BACKEND=memory \
    FLATPAK_USER_DIR="$tmp/home/user" FLATPAK_SYSTEM_DIR="$tmp/home/system" FLATPAK_CONFIG_DIR="$tmp/etc" \
    XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=A5OS:GNOME WAYLAND_DISPLAY=software-test \
    GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 GDK_BACKEND=wayland GTK_A11Y=atspi \
    timeout 90s dbus-run-session -- bash -eu >"$tmp/session.log" 2>&1 <<'SESSION'
export AT_SPI_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
dbus-update-activation-environment AT_SPI_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS
/usr/libexec/at-spi2-registryd &
registry=$!
gnome-shell --mode=user --headless --no-x11 --virtual-monitor 1080x800@60 --wayland-display="$WAYLAND_DISPLAY" &
shellpid=$!
trap 'kill "$shellpid" "$registry" 2>/dev/null || true; wait "$shellpid" || true' EXIT
gdbus wait --session --timeout 40 org.gnome.Shell
python3 -I - <<'PY'
import os
from pathlib import Path
import time
import gi
gi.require_version("Atspi", "2.0")
gi.require_version("GioUnix", "2.0")
from gi.repository import Atspi, GioUnix, GLib

Atspi.init()
launcher = GioUnix.DesktopAppInfo.new("org.a5os.Software.desktop")
assert Path(launcher.get_filename()).is_relative_to(os.environ["XDG_DATA_HOME"])
assert launcher.get_icon().to_string() == "org.a5os.Software"
assert "Labs" in launcher.list_actions()
launcher.launch_action("Labs", None)

def walk(node):
    if node is None:
        return
    try:
        yield node
        for i in range(node.get_child_count()):
            yield from walk(node.get_child_at_index(i))
    except GLib.Error:
        return

for _ in range(150):
    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if app and app.get_name() == "a5os-software":
            nodes = {n.get_name(): n for n in walk(app)}
            if "Turn On Labs" in nodes:
                assert "Software" in nodes
                assert not (Path.home() / "release-request").exists()
                assert not (Path.home() / "soar-calls").exists()
                assert nodes["Close"].do_action(0)
                print("Wayland Labs desktop action passed.")
                raise SystemExit(0)
    time.sleep(.15)
raise AssertionError("Labs did not open")
PY
SESSION
then
    tail -50 "$tmp/session.log" >&2
    exit 1
fi
grep '^Wayland Labs' "$tmp/session.log"

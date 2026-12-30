#!/usr/bin/env bash
# Cold starts on a bus with only our two service files. Never ask the
# workstation's installed Software, terminal or Flatpak to handle anything.
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=$(realpath "${1:-${CARGO_TARGET_DIR:-target}/debug/a5os-software}")
out=$(realpath -m "${2:-dist/software}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$out" "$tmp"/{bin,data/applications,services,config,cache,state,user,system,etc,fallback}
mkdir -m 700 "$tmp/run"
install -m755 "$binary" "$tmp/bin/a5os-software"
install -m755 software/tests/{flatpak,soar,curl} "$tmp/bin/"
cat >"$tmp/bin/xdg-terminal-exec" <<'TERMINAL'
#!/bin/sh
printf '%s\n' "$@" >"$HOME/terminal"
TERMINAL
chmod +x "$tmp/bin/xdg-terminal-exec"
sed "s|/usr/bin/a5os-software|$tmp/bin/a5os-software|" software/data/org.a5os.Software.service >"$tmp/services/org.a5os.Software.service"
sed "s|/usr/bin/a5os-software|$tmp/bin/a5os-software|" software/data/org.gnome.Software.service >"$tmp/fallback/org.gnome.Software.service"
sed "s|/usr/share/a5os/software/dbus-1/services|$tmp/fallback|" software/data/org.a5os.Software.conf >"$tmp/software.conf"
grep -Fq "<servicedir>$tmp/fallback</servicedir>" "$tmp/software.conf"
cp software/data/org.a5os.Software.desktop "$tmp/data/applications/"
update-desktop-database "$tmp/data/applications"
sed -e "s|<standard_session_servicedirs />|<servicedir>$tmp/services</servicedir><include>$tmp/software.conf</include>|" \
    -e '/<includedir>/d' /usr/share/dbus-1/session.conf >"$tmp/session.conf"
grep -Fq "<servicedir>$tmp/services</servicedir>" "$tmp/session.conf"
env -i HOME="$tmp" PATH="$tmp/bin:/usr/bin:/bin" LANG=C.UTF-8 XDG_RUNTIME_DIR="$tmp/run" \
    XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" \
    FLATPAK_USER_DIR="$tmp/user" FLATPAK_SYSTEM_DIR="$tmp/system" FLATPAK_CONFIG_DIR="$tmp/etc" \
    GDK_BACKEND=x11 GTK_A11Y=atspi GSK_RENDERER=cairo GDK_DISABLE=gl,vulkan GIO_USE_VFS=local \
    GSETTINGS_BACKEND=memory XDG_CURRENT_DESKTOP=A5OS:GNOME MAGICK_THREAD_LIMIT=1 LP_NUM_THREADS=1 \
    timeout 110s xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' \
    dbus-run-session --config-file="$tmp/session.conf" -- bash -eu -s -- "$out" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
dbus-update-activation-environment DBUS_SYSTEM_BUS_ADDRESS AT_SPI_BUS_ADDRESS DISPLAY XAUTHORITY
/usr/libexec/at-spi2-registryd >"$HOME/registry.log" 2>&1 &
registry=$!
trap 'kill "$registry" 2>/dev/null || true' EXIT
python3 -I software/tests/activation.py "$1"
SESSION

#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ -n ${2:-} ]]; then
    binary=$(realpath "$2")
else
    cargo build --locked -p a5os-software
    binary=$(realpath "${CARGO_TARGET_DIR:-target}/debug/a5os-software")
fi
out=$(realpath -m "${1:-dist/software}")
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Run only the test services, without activating installed portals or a keyring.
sed -e '/<standard_session_servicedirs/d' \
    -e 's|<includedir>session.d</includedir>|<includedir>/usr/share/dbus-1/session.d</includedir>|' \
    /usr/share/dbus-1/session.conf >"$tmp/session.conf"
for scheme in light dark; do
    home=$tmp/$scheme
    mkdir -p "$home"/{run,user,system,config/gtk-4.0,schemas,bin}
    install -m755 software/tests/{curl,flatpak,soar} "$home/bin/"
    cp appearance/org.a5os.appearance.gschema.xml "$home/schemas"
    glib-compile-schemas --strict "$home/schemas"
    if [[ $scheme == dark ]]; then
        printf '[Settings]\ngtk-enable-animations=false\ngtk-font-name=Sans 14\n' >"$home/config/gtk-4.0/settings.ini"
    fi
    env -i LABS_ONLY="${LABS_ONLY:-0}" HOME="$home" PATH="$home/bin:/usr/bin:/bin" LANG=C.UTF-8 XDG_RUNTIME_DIR="$home/run" \
        XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache" XDG_DATA_HOME="$home/data" XDG_STATE_HOME="$home/state" \
        FLATPAK_USER_DIR="$home/user" FLATPAK_SYSTEM_DIR="$home/system" FLATPAK_CONFIG_DIR="$home/etc" \
        GTK_USE_PORTAL=0 GIO_USE_VFS=local GTK_A11Y=atspi GDK_BACKEND=x11 GSK_RENDERER=cairo GDK_DISABLE=gl,vulkan \
        GSETTINGS_BACKEND=keyfile GSETTINGS_SCHEMA_DIR="$home/schemas" XDG_CURRENT_DESKTOP=A5OS:GNOME \
        MAGICK_THREAD_LIMIT=1 LP_NUM_THREADS=1 ADW_DEBUG_COLOR_SCHEME="prefer-$scheme" \
        timeout 600s xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' \
        dbus-run-session --config-file="$tmp/session.conf" -- bash -eu -s -- "$binary" "$out" "$scheme" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
dbus-update-activation-environment DBUS_SYSTEM_BUS_ADDRESS AT_SPI_BUS_ADDRESS
/usr/libexec/at-spi2-registryd >"$HOME/registry.log" 2>&1 &
registry=$!
trap 'kill "$registry" 2>/dev/null || true; cat "$HOME/app.log"' EXIT
gsettings set org.a5os.appearance custom-accent "('$(gsettings get org.gnome.desktop.interface accent-color | tr -d "'")', '#126969')"
python3 -I software/tests/ui.py "$@"
if grep -E 'WARNING|CRITICAL|panicked|ERROR' "$HOME/app.log" | grep -vE 'gdk_frame_timings_submitted'; then exit 1; fi
SESSION
done
printf 'Software checks passed. Screenshots in %s\n' "$out"

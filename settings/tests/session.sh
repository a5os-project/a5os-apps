#!/bin/bash
# Cargo test runner. Isolate the GUI process after compilation.
set -eu
private=$(mktemp -d)
cleanup() {
    # The document portal and gvfs leave their mounts behind.
    fusermount3 -uqz "$private/runtime/doc" 2>/dev/null || true
    fusermount3 -uqz "$private/runtime/gvfs" 2>/dev/null || true
    rm -rf --one-file-system -- "$private"
}
trap cleanup EXIT
export HOME=$private XDG_RUNTIME_DIR="$private/runtime" XDG_CONFIG_HOME="$private/config"
export XDG_DATA_HOME="$private/data" XDG_STATE_HOME="$private/state" XDG_CACHE_HOME="$private/cache"
export GSETTINGS_SCHEMA_DIR="$private/schemas"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$GSETTINGS_SCHEMA_DIR"
root=$(cd "$(dirname "$0")/../../.." && pwd)
cp "$root/packages/a5os-desktop/usr/share/glib-2.0/schemas/"org.a5os.*.gschema.xml "$GSETTINGS_SCHEMA_DIR/"
cp "$root/packages/a5os-desktop/usr/share/gnome-shell/extensions/panel@a5os/schemas/"*.xml "$GSETTINGS_SCHEMA_DIR/"
cp "$(dirname "$0")/../../appearance/org.a5os.appearance.gschema.xml" "$GSETTINGS_SCHEMA_DIR/"
glib-compile-schemas --strict "$GSETTINGS_SCHEMA_DIR"
# The live wallpaper draws the shader files of the desktop package.
mkdir -p "$private/share/a5os"
ln -s "$root/packages/a5os-desktop/usr/share/a5os/live" "$private/share/a5os/live"
export XDG_DATA_DIRS="$private/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export GSETTINGS_BACKEND=memory XDG_CURRENT_DESKTOP=A5OS:GNOME
export GDK_BACKEND=x11 GTK_A11Y=none GSK_RENDERER=cairo
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER
# Keep manual testing away from the host system bus and print server too.
export CUPS_SERVER="$private/missing.sock"
# Expand the bus address after dbus-run-session creates it.
# shellcheck disable=SC2016
xvfb-run -a dbus-run-session -- bash -c '
    export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
    exec "$@"
' settings-session "$@"

#!/usr/bin/env bash
# From the repository root, run agent-job bash apps/monitor/tests/speed.sh [release-binary]
# Same launch observer as tests/launch.sh, with a loose binary and installed schemas.
# Requires the UI test tools, libxdo.so.3 and Python GObject bindings for GDK 3.
# MONITOR_EXTENDED=1 adds two live 10 s probes for Processes and Threads.
# WARM_RUNS controls launch repetitions. The separate 20 s probe samples one live CPU view.
set -euo pipefail
cd "$(dirname "$0")/../../.."
target=$(realpath -m "${CARGO_TARGET_DIR:-apps/target}")
if [[ $# == 0 ]]; then
    cargo build --locked -j2 --release --manifest-path apps/Cargo.toml -p a5os-monitor
fi
binary=$(realpath "${1:-$target/release/a5os-monitor}")
cargo build --locked -j2 --release --manifest-path tests/launch/Cargo.toml --target-dir "$target/observer"
observer=$target/observer/release/a5os-launch-test
probe=$PWD/apps/monitor/tests/speed.py
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
mkdir -m 700 home run data config state cache system
mkdir -p usr/bin
ln -s "$binary" usr/bin/a5os-monitor
env -i HOME="$tmp/home" USER="$(id -un)" PATH=/usr/bin:/bin LANG=C.UTF-8 \
    XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" \
    XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" XDG_CONFIG_DIRS="$tmp/system" \
    XDG_CURRENT_DESKTOP=A5OS:GNOME GSETTINGS_BACKEND=memory GSK_RENDERER=cairo \
    GDK_SCALE=1 GTK_A11Y=none GDK_DEBUG=no-portals GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 GIO_USE_VFS=local \
    MONITOR_EXTENDED="${MONITOR_EXTENDED:-0}" A5OS_LAUNCH_TEST=private CLK_TCK="$(getconf CLK_TCK)" WARM_RUNS="${WARM_RUNS:-5}" \
    xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' dbus-run-session -- bash -eu -s -- "$observer" "$probe" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
dbus-update-activation-environment DBUS_SYSTEM_BUS_ADDRESS
"$1" monitor
python3 -I "$2"
SESSION

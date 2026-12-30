#!/usr/bin/env bash
# Check the CLI and JSON used by flatpak.rs with a local app and runtime.
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
mkdir -p home/{user,system,etc} repo app/{files/bin,export} runtime/{usr/bin,files}
env -i HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp" PATH=/usr/bin:/bin LANG=C.UTF-8 \
    XDG_DATA_HOME="$tmp/home/data" XDG_CACHE_HOME="$tmp/home/cache" \
    XDG_CONFIG_HOME="$tmp/home/config" XDG_STATE_HOME="$tmp/home/state" \
    FLATPAK_USER_DIR="$tmp/home/user" FLATPAK_SYSTEM_DIR="$tmp/home/system" \
    FLATPAK_CONFIG_DIR="$tmp/home/etc" dbus-run-session -- bash -eu <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
test "$FLATPAK_USER_DIR" = "$PWD/home/user"
arch=$(flatpak --default-arch)
target="app/org.a5os.Sample/$arch/stable"
cat >runtime/metadata <<METADATA
[Runtime]
name=org.a5os.Runtime
runtime=org.a5os.Runtime/$arch/stable
sdk=org.a5os.Runtime/$arch/stable
METADATA
echo runtime >runtime/usr/bin/sample
cat >app/metadata <<METADATA
[Application]
name=org.a5os.Sample
runtime=org.a5os.Runtime/$arch/stable
sdk=org.a5os.Runtime/$arch/stable
command=sample
METADATA
echo v1 >app/files/bin/sample
flatpak build-export --runtime repo runtime stable
flatpak build-export repo app stable
flatpak remote-add --user --no-gpg-verify scratch "file://$PWD/repo"
installed_apps() {
    flatpak list --user --app --json --columns=application,name,description,arch,branch,version,origin,size,active
}
flatpak install --user --app --noninteractive -y scratch "$target"
installed_apps >installed.json
test "$(cat "$FLATPAK_USER_DIR/$target/active/files/bin/sample")" = v1
echo v2 >app/files/bin/sample
flatpak build-export repo app stable
flatpak remote-ls --user --updates --app --json \
    --columns=application,name,description,arch,branch,version,origin,download-size,installed-size,commit >updates.json
flatpak update --user --app --noninteractive -y "$target"
installed_apps >updated.json
test "$(cat "$FLATPAK_USER_DIR/$target/active/files/bin/sample")" = v2
flatpak uninstall --user --app --noninteractive -y "$target"
installed_apps >removed.json
python3 -I - <<'PY'
import json
from pathlib import Path

def read(name):
    return json.loads(Path(name + ".json").read_text().strip() or "[]")

before, = read("installed")
available, = read("updates")
after, = read("updated")
assert not read("removed")
assert before["active_commit"] != after["active_commit"] == available["commit"]
for app in (before, available, after):
    assert app["origin"] == "scratch" and app["application_id"] == "org.a5os.Sample"
print("Flatpak installation, update and removal passed.")
PY
SESSION

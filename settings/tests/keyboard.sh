#!/bin/bash
# Cargo test runner for Settings > Keyboard. Real layouts from xkb-data, input
# methods from fixtures, a fake systemd-localed and a fake layout viewer.
# Set A5OS_CAPTURES to an absolute directory to keep screenshots.
#   cargo test --locked -p a5os-settings --config \
#     "target.'cfg(unix)'.runner = '$PWD/settings/tests/keyboard.sh'" keyboard_page -- --ignored
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} != --private ]]; then
    exec "$here/session.sh" bash "$here/keyboard.sh" --private "$@"
fi
shift
[[ $GSETTINGS_BACKEND == memory && $XDG_RUNTIME_DIR == "$HOME/runtime" &&
    $DBUS_SYSTEM_BUS_ADDRESS == "$DBUS_SESSION_BUS_ADDRESS" ]]
mkdir "$HOME"/{bin,ibus}
cat > "$HOME/bin/tecla" <<'VIEWER'
#!/bin/sh
echo "$*" >> "$HOME/viewed"
VIEWER
# Debian's Pinyin prints its engines on request. Others list them in the file.
cat > "$HOME/bin/pinyin-engines" <<'LIST'
#!/bin/sh
[ "$*" = --xml ] || exit 1
echo '<engines><engine><name>libpinyin</name><language>zh_CN</language>
<longname>Intelligent Pinyin</longname><rank>99</rank></engine></engines>'
LIST
printf '#!/bin/sh\nexit 1\n' > "$HOME/bin/broken-engines"
chmod +x "$HOME"/bin/*
for name in pinyin broken; do
    echo "<component><engines exec=\"$HOME/bin/$name-engines --xml\"/></component>" > "$HOME/ibus/$name.xml"
done
echo '<component><engines><engine>' > "$HOME/ibus/cut-off.xml"
cat > "$HOME/ibus/unikey.xml" <<'XML'
<component><engines><engine><name>Unikey</name><language>vi</language>
<longname>Unikey</longname><rank>99</rank></engine></engines></component>
XML
# A slow computer would turn one press into a held key.
xset r off
export IBUS_COMPONENT_PATH="$HOME/ibus" ADW_DISABLE_PORTAL=1 PATH="$HOME/bin:/usr/bin:/bin"
/usr/bin/python3 -I "$here/localed.py" dk '' > "$HOME/localed" &
localed=$!
# A window manager gives real key presses a window to go to.
openbox > "$HOME/openbox" 2>&1 &
openbox=$!
trap 'kill "$localed" "$openbox" 2>/dev/null || true' EXIT
for ((i=0; i<100; i++)); do
    if grep -q '^ready$' "$HOME/localed" && xprop -root _NET_SUPPORTING_WM_CHECK | grep -q '#'; then break; fi
    sleep .05
done
grep -q '^ready$' "$HOME/localed"
"$@"

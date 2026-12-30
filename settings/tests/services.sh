#!/bin/bash
# Cargo test runner. Only address fixture services inside session.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} != --private ]]; then
    exec "$here/session.sh" bash "$here/services.sh" --private "$@"
fi
shift
[[ $GSETTINGS_BACKEND == memory && $XDG_RUNTIME_DIR == "$HOME/runtime" && $DBUS_SYSTEM_BUS_ADDRESS == "$DBUS_SESSION_BUS_ADDRESS" ]]
export A5OS_SETTINGS_LOG="$HOME/actions"
mkdir "$HOME/bin"
cat > "$HOME/bin/fixture" <<'SH'
#!/bin/bash
set -eu
case "${0##*/} $1" in
    "lpstat -p") echo 'printer Office is idle.' ;;
    "lpstat -d") echo 'system default destination: Desk' ;;
    "lpstat -u") echo 'Office-13 alex 200' ;;
    "locale -a") printf '%s\n' C.utf8 en_US.utf8 da_DK.utf8 ;;
    "tailscale status")
        if [[ -e "$HOME/connected" ]]; then
            echo '{"BackendState":"Running","CurrentTailnet":{"Name":"Studio"},"TailscaleIPs":["100.70.0.2"]}'
        else
            echo '{"BackendState":"Stopped"}'
        fi ;;
    "tailscale up") touch "$HOME/connected" ;;
    "tailscale down") rm "$HOME/connected" ;;
    *) echo "${0##*/} $*" >> "$A5OS_SETTINGS_LOG" ;;
esac
SH
chmod +x "$HOME/bin/fixture"
for program in lpstat lpoptions cancel nmcli locale tailscale; do
    ln -s fixture "$HOME/bin/$program"
done
echo '{"version":"0.19.0+debian14.3.1","highlights":["Installed feature"],"fixes":[]}' > "$HOME/whats-new.json"
echo testing-legacy > "$HOME/subscription"
cat > "$HOME/bin/fixture-updates" <<'SH'
#!/bin/bash
set -eu
state=$HOME/subscription
security=$HOME/security
if [[ $1 == review ]]; then
    /usr/bin/python3 -c '
import json, sys
selection = json.load(sys.stdin)
assert [p[0] for p in selection] == ["libssl3t64", "a5os-desktop", "a5os-harbor"]
assert selection[1][1:] == ["0.19.0+debian14.3.5", "all"]'
    if [[ -e $HOME/no-notes ]]; then exit 1; fi
    echo '{"bytes":54000000,"notes":{"version":"0.19.0+debian14.3.5","highlights":["Open websites as apps from Start and pin them to the dock.","Add keyboard layouts and input methods in Settings, and edit shortcuts in one place.","Browse Flathub and manage app updates in A5OS Software."],"fixes":["Reduce long shutdown delays when a system service stops responding.","Keep browsing Files while network locations load."]}}'
    exit
fi
if [[ $1 == status ]]; then
    cat "$state"
    echo "security $(cat "$security" 2>/dev/null || echo automatic)"
    if [[ -f $HOME/unchecked ]]; then echo 'unchecked debian'; fi
    exit
fi
echo "$*" >> "$A5OS_SETTINGS_LOG"
[[ $1 == set && $2 == "$(head -n1 "$state")" ]]
if [[ -f $HOME/deny ]]; then rm "$HOME/deny"; exit 126; fi
case "$3" in
    security-*) echo "${3#security-}" > "$security" ;;
    stable|testing|off) echo "$3" > "$state" ;;
    automatic) printf '%s\n' "$2-auto" 'kept-back a5os-desktop a5os-greeter' > "$state" ;;
    manual) echo "${2%-auto}" > "$state" ;;
    *) exit 1 ;;
esac
SH
chmod +x "$HOME/bin/fixture-updates"
export PATH="$HOME/bin:$PATH"
/usr/bin/python3 "$here/mock-services.py" >> "$A5OS_SETTINGS_LOG" &
mock=$!
trap 'kill "$mock" 2>/dev/null || true' EXIT
for ((i=0;i<100;i++)); do
    if grep -q '^ready$' "$A5OS_SETTINGS_LOG"; then break; fi
    sleep .05
done
grep -q '^ready$' "$A5OS_SETTINGS_LOG"
"$@"

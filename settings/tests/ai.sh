#!/bin/bash
# Cargo test runner for Settings > AI. Real agent-tools, fake npm, clients and
# terminal. Set A5OS_CAPTURES to an absolute directory to keep screenshots.
#   cargo test --locked -p a5os-settings --config \
#     "target.'cfg(unix)'.runner = '$PWD/settings/tests/ai.sh'" ai_page -- --ignored
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} != --private ]]; then
    exec "$here/session.sh" bash "$here/ai.sh" --private "$@"
fi
shift
[[ $GSETTINGS_BACKEND == memory && $XDG_RUNTIME_DIR == "$HOME/runtime" &&
    $DBUS_SYSTEM_BUS_ADDRESS == "$DBUS_SESSION_BUS_ADDRESS" ]]
clients=$(realpath "$here/../../clients/tests")
export A5OS_TEST_USR="$HOME/usr" A5OS_FAKE_CLIENT="$clients/fake-client" FAKE="$HOME/npm"
mkdir -p "$HOME"/{bin,npm,.fake}
"$clients/stage-installer" "$HOME/usr" "$FAKE/key.pem"
ln -s "$clients/fake-npm" "$HOME/bin/npm"
touch "$HOME"/usr/lib/a5os/{agent-mcp,agent-actions,agent-state,agent-sandbox,actions}
echo 'latest: 0.180.0
stable: 2.1.352' > "$FAKE/tags"
# Runs the command at once and stays open while the file "terminal" exists.
cat > "$HOME/usr/bin/ghostty" <<'GHOSTTY'
#!/bin/bash
set -eu
[[ $1 == --gtk-single-instance=false && $2 == -e ]]
shift 2
echo "ghostty $*" >> "$HOME/.fake/log"
while [[ -e $HOME/terminal ]]; do sleep .02; done
if [[ -e $HOME/closed-early ]]; then exit; fi
"$@"
GHOSTTY
cat > "$HOME/usr/bin/agent-sandbox" <<'SANDBOX'
#!/bin/bash
set -eu
if [[ $1 == logout ]]; then
    # The real helper also fails if there is nothing to remove.
    if [[ -e $HOME/sandbox-keeps || ! -e $HOME/sandbox-$2 ]]; then exit 1; fi
    rm "$HOME/sandbox-$2"
    echo "sandbox logout $2" >> "$HOME/.fake/log"
    exit
fi
[[ $1 == login ]]
if [[ $2 == --status ]]; then
    if [[ -e $HOME/sandbox-hangs ]]; then sleep 30; fi
    if [[ -e $HOME/sandbox-fails ]]; then exit 1; fi
    if [[ -e $HOME/sandbox-$3 ]]; then echo Ready; else echo 'Sign in to use'; fi
else
    touch "$HOME/sandbox-$2"
fi
SANDBOX
chmod +x "$HOME"/usr/bin/{ghostty,agent-sandbox}
# Follow the test's own GSettings for light, dark and high contrast.
export ADW_DISABLE_PORTAL=1
# Leave out the caller's own clients and their folders.
unset CLAUDE_CONFIG_DIR CODEX_HOME
export PATH="$HOME/bin:/usr/bin:/bin"
/usr/bin/python3 "$here/ai-broker.py" &
broker=$!
trap 'kill "$broker" 2>/dev/null || true' EXIT
for ((i=0; i<100; i++)); do
    if [[ -e $HOME/broker-ready ]]; then break; fi
    sleep .05
done
[[ -e $HOME/broker-ready ]]
"$@"

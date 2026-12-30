#!/usr/bin/env bash
# Run only against the private bus and the loopback fixtures below.
set -euo pipefail
tests=$(dirname "$(realpath "$0")")
app=$(realpath "${1:-$tests/../../target/debug/a5os-mail}")
shots=$(realpath -m "${2:-$tests/../../target/mail-ui}")
mkdir -p "$shots"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
cd "$root"
mkdir -p .config/gtk-4.0
printf '[Settings]\ngtk-enable-animations=%s\ngtk-font-name=Adwaita Sans %s\n' \
   "${ANIMATIONS:-true}" "${FONT_SIZE:-10}" > .config/gtk-4.0/settings.ini
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -keyout key.pem -out cert.pem \
    -subj '/CN=localhost' -addext 'subjectAltName=DNS:localhost' 2>/dev/null
cat > bus.conf <<'BUS'
<busconfig>
  <type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
  <policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>
BUS
env -i HOME="$root" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$root" \
    XDG_CURRENT_DESKTOP=A5OS:GNOME GSETTINGS_BACKEND=keyfile GDK_BACKEND=x11 GTK_A11Y=none \
    GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 GIO_USE_VFS=local GDK_DEBUG=no-portals \
    SSL_CERT_FILE="$root/cert.pem" ADW_DEBUG_COLOR_SCHEME="prefer-${THEME:-light}" \
    ADW_DEBUG_HIGH_CONTRAST="${HIGH_CONTRAST:-0}" tests="$tests" app="$app" shots="$shots" \
    TEST_STARTTLS="${TEST_STARTTLS:-0}" TEST_OAUTH="${TEST_OAUTH:-0}" \
    TEST_ACCENT="${TEST_ACCENT:-0}" \
    SCENARIO="${SCENARIO:-mail}" timeout 200s xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' \
    dbus-run-session --config-file="$root/bus.conf" -- bash -euo pipefail <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
export MAGICK_THREAD_LIMIT=1 OMP_NUM_THREADS=1
if [[ $TEST_ACCENT == 1 ]]; then
    mkdir schemas
    cp "$tests/../../appearance/org.a5os.appearance.gschema.xml" schemas/
    glib-compile-schemas schemas
    export GSETTINGS_SCHEMA_DIR="$HOME/schemas"
    gsettings set org.gnome.desktop.interface accent-color teal
    gsettings set org.a5os.appearance custom-accent "('teal', '#138174')"
fi
wait_file() {
    for _ in {1..70}; do
        if [[ -e "$1" ]] && [[ -z "${2:-}" || $(cat "$1") == "$2" ]]; then sleep .2; return; fi
        sleep .1
    done
    echo "Missing expected $1" >&2
    exit 1
}
wait_draft_text() {
    local folder="$HOME/.local/share/a5os-mail/drafts"
    for _ in {1..70}; do
        if grep -Fq "$1" "$folder"/*.draft 2>/dev/null; then return; fi
        sleep .1
    done
    echo "Expected reply text was not saved" >&2
    shot lost-focus
    exit 1
}
key() { xdotool key --delay 35 "$@"; sleep .35; }
focus() {
    win=$(timeout 20s xdotool search --onlyvisible --sync --name "^$1$" | head -1) || {
        echo "Window did not appear: $1" >&2
        exit 1
    }
    xdotool windowfocus "$win" mousemove 1220 820
    sleep .35
}
shot() {
    sleep .28
    timeout 18s import -window "$win" "$shots/$1.png" || {
        echo "Could not capture $1" >&2
        exit 1
    }
}
if [[ $SCENARIO != filing ]]; then touch empty; fi
python3 -I "$tests/services.py" &
services=$!
trap 'kill "$services" 2>/dev/null || true' EXIT
wait_file ready
"$app" >mail.log 2>&1 &
pid=$!
trap 'kill "$services" "$pid" 2>/dev/null || true; cat mail.log' EXIT
focus Mail
if [[ $SCENARIO == filing || $SCENARIO == drafts ]]; then
    source "$tests/$SCENARIO.sh"
    if grep -Eiv 'gdk_frame_timings_submitted' mail.log | grep -Ei 'critical|warning|panicked'; then exit 1; fi
    exit 0
fi
shot welcome
key ctrl+n
focus 'New Message'
xdotool windowsize "$win" 360 480
shot add-sender
key ctrl+w
focus Mail
rm empty
key 71 # Physical F5 on Xvfb
shot messages
wait_file range 2:41
xdotool mousemove --window "$win" 165 27 click 1
sleep .3
key Down Return
wait_file folder Archive
shot empty-folder
xdotool mousemove --window "$win" 165 27 click 1
sleep .3
key Up Return
wait_file folder INBOX
key ctrl+f
xdotool type 'postcard'
key Return
wait_file hits 101
key Return
wait_file opened 1
shot found-older
rm range
key Escape
wait_file range 2:41
key ctrl+f
xdotool type 'missing'
key Return
wait_file search missing
shot no-matches
key ctrl+f
xdotool type 'coast'
key Return
wait_file search coast
key Return
shot reader
wait_file opened 41
key ctrl+m
key ctrl+d
shot flags
wait_file flags '\Flagged \Seen'
rm range
key Escape
wait_file range 2:41
shot selected
# A focused row takes precedence over the open message. A server may also
# omit the FLAGS response to STORE when another client got there first.
touch omit
key Down ctrl+d
wait_file flagged-id 40
wait_file verified
wait_file flags '\Seen'
rm omit
key ctrl+d
wait_file flags '\Flagged \Seen'
key Up
touch offline
key 71
wait_file offline-error
shot retry
rm offline
touch stall
key 71
wait_file waiting
shot stalled
key Escape
wait_file stopped
rm stall
rm range
key 71
wait_file range 2:41
touch slow
key Down Return
wait_file fetching
key Down Return
wait_file interrupted
wait_file opened 39
rm slow
key Up Up Return
wait_file opened 41
shot restored
touch arrival
key 71
wait_file range 42:81
shot arrival
key ctrl+d
wait_file flagged-id 41
wait_file flags '\Seen'
key ctrl+d
wait_file flags '\Flagged \Seen'
rm arrival
key 71
wait_file range 2:41
touch changed
key ctrl+m
shot changed
test "$(cat flags)" = '\Flagged \Seen'
rm changed
key Escape
key ctrl+shift+f
focus 'New Message'
shot forward
xdotool type 'jo@example.test'
key ctrl+Return
shot confirm-forward
key Tab Return
wait_file received.eml
python3 -I - <<'PY'
import email, email.policy
from pathlib import Path
msg = email.message_from_bytes(Path("received.eml").read_bytes(), policy=email.policy.default)
assert msg["Subject"] == "Fwd: A weekend on the coast"
assert not msg["In-Reply-To"]
assert Path("envelope").read_text() == "jo@example.test"
attachment, = msg.iter_attachments()
assert attachment.get_filename() == "Timetable.txt"
assert attachment.get_payload(decode=True) == b"09:00\n18:45\n"
PY
rm received.eml envelope
focus Mail
key ctrl+shift+r
focus 'New Message'
shot reply-all
key ctrl+shift+b Tab
xdotool type 'broken'
key ctrl+Return
shot invalid-recipient
key Escape
test ! -e received.eml
key ctrl+shift+b Tab
key ctrl+a
xdotool type 'blind@example.test'
key ctrl+Return
shot review-all
key Tab Return
wait_file received.eml
python3 -I - <<'PY'
import email, email.policy
from pathlib import Path
msg = email.message_from_bytes(Path("received.eml").read_bytes(), policy=email.policy.default)
assert msg["To"] == "mira@example.test"
assert msg["Cc"] == "noah@example.test, evelyn@example.test"
assert not msg["Bcc"] and b"blind@example.test" not in Path("received.eml").read_bytes()
assert set(Path("envelope").read_text().splitlines()) == {
    "mira@example.test", "noah@example.test", "evelyn@example.test", "blind@example.test"
}
PY
rm received.eml envelope
focus Mail
key ctrl+r
focus 'New Message'
shot reply
xdotool windowsize "$win" 360 480
shot narrow-reply
xdotool windowsize "$win" 700 590
xdotool type 'See you there!'
# Changing the window width must leave keyboard focus in the message body.
wait_draft_text 'See you there!'
mkdir outgoing
printf 'Return ferry at 18:45' > outgoing/notes.txt
printf 'Meet by the pier' > outgoing/place.txt
key ctrl+shift+a
focus 'Attach Files'
key ctrl+l
key ctrl+a BackSpace
# Send the literal tilde to GTK so path completion stays in the test home.
xdotool type --delay 1 \~/outgoing/
key shift+End Delete
key Return
# The location entry can retain focus until the folder has loaded.
sleep .4
xdotool mousemove --window "$win" 245 98 click 1
key ctrl+a
shot multi
key Return
for _ in {1..30}; do
    xdotool search --onlyvisible --name '^Attach Files$' >/dev/null || break
    sleep .1
done
if xdotool search --onlyvisible --name '^Attach Files$' >/dev/null; then
    shot picker-error
    echo "The file chooser did not accept the test attachment" >&2
    exit 1
fi
focus 'New Message'
shot attached
key ctrl+Return
shot confirm
key Escape
test ! -e received.eml
shot back-to-draft
xdotool type ' Thanks!'
wait_draft_text 'See you there! Thanks!'
touch reject
key ctrl+Return
key Tab Return
wait_file rejected
shot rejected
test ! -e received.eml
key Escape
rm reject
key ctrl+Return
key Tab Return
wait_file received.eml
focus Mail
shot sent
python3 -I - <<'PY'
import email, email.policy
from pathlib import Path
msg = email.message_from_bytes(Path("received.eml").read_bytes(), policy=email.policy.default)
assert msg["Subject"] == "Re: A weekend on the coast"
assert msg["In-Reply-To"] == "<post-41@example.test>"
assert msg["To"] == "mira@example.test"
assert not msg["Cc"] and not msg["Bcc"]
assert Path("envelope").read_text() == "mira@example.test"
assert msg["From"].addresses[0].addr_spec == "casey@example.test"
assert msg.get_body().get_content().startswith("See you there! Thanks!")
attachments = {a.get_filename(): a for a in msg.iter_attachments()}
assert set(attachments) == {"notes.txt", "place.txt"}
assert attachments["notes.txt"].get_content_type() == "text/plain"
assert msg["Message-ID"].endswith("@example.test>")
assert attachments["notes.txt"].get_payload(decode=True) == b"Return ferry at 18:45"
assert attachments["place.txt"].get_payload(decode=True) == b"Meet by the pier"
PY
key ctrl+Page_Down
wait_file range 1:1
key ctrl+Page_Up
wait_file range 2:41
xdotool windowsize "$win" 360 480
shot narrow
rm -f opened
xdotool mousemove --window "$win" 120 176 click 1
wait_file opened 41
shot narrow-reader
key alt+Left
shot back
touch two
"$app" weekend.eml
focus "A weekend on the coast"
shot file
key ctrl+r
focus 'New Message'
shot two-accounts
key ctrl+Return
shot two-review
rm received.eml envelope
key Tab Return
wait_file received.eml
python3 -I - <<'PY'
import email, email.policy
from pathlib import Path
msg = email.message_from_bytes(Path("received.eml").read_bytes(), policy=email.policy.default)
assert msg["From"].addresses[0].addr_spec == "casey@example.test"
PY
focus "A weekend on the coast"
if grep -q 'Adwaita Sans 10$' .config/gtk-4.0/settings.ini; then
    xdotool mousemove --window "$win" 688 243 click 1
    focus 'Save Attachment'
    key ctrl+a BackSpace
    xdotool type --delay 1 "$HOME/saved.txt"
    key Return
    wait_file saved.txt
    printf '09:00\n18:45\n' | cmp - saved.txt
    focus "A weekend on the coast"
    shot saved
fi
key ctrl+w
"$app" invitation.eml
focus "Your workshop invitation"
shot html
if grep -q 'Adwaita Sans 10$' .config/gtk-4.0/settings.ini; then
    xdotool mousemove --window "$win" 312 261 click 1
    focus 'New Message'
    shot html-compose
    key ctrl+w
    focus "Your workshop invitation"
fi
key ctrl+w
"$app" "mailto:avery@example.test?subject=Trip%20notes&body=Packing%20list"
focus 'New Message'
shot link
xdotool type 'New draft'
key ctrl+w
shot discard
key Escape
kill -0 "$pid"
if grep -Eiv 'gdk_frame_timings_submitted' mail.log | grep -Ei 'critical|warning|panicked'; then exit 1; fi
SESSION

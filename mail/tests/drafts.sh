#!/usr/bin/env bash
# Sourced by ui.sh in a private home with synthetic mail and service credentials.
: "${app:?Run via ui.sh}" "${win:?}" "${pid:?}"
[[ $PWD == "$HOME" && -e ready && ${SCENARIO:-} == drafts ]] || exit 1
drafts="$HOME/.local/share/a5os-mail/drafts"
expect_drafts() {
    for _ in {1..70}; do
        if [[ $(find "$drafts" -name '*.draft' 2>/dev/null | wc -l) == "$1" ]]; then return; fi
        sleep .1
    done
    echo "Expected $1 local drafts" >&2
    exit 1
}

key ctrl+shift+d
shot no-drafts
key Escape
rm empty
key 71
wait_file range 2:41
key Return
wait_file opened 41
key ctrl+shift+f
focus 'New Message'
xdotool type 'jo@example.test'
expect_drafts 1
shot autosaved
key ctrl+shift+b Tab
xdotool type 'blind@example.test'
key ctrl+s
key ctrl+shift+b
xdotool type 'extra@example.test'
key ctrl+w
shot keep
key Escape
key ctrl+w
key Return
focus Mail
python3 -I - <<'PY'
import json
from pathlib import Path
folder = Path(".local/share/a5os-mail/drafts")
draft, = folder.glob("*.draft")
assert folder.stat().st_mode & 0o777 == 0o700 and draft.stat().st_mode & 0o777 == 0o600
header, raw = draft.read_bytes().split(b"\n", 1)
assert all(secret not in header for secret in (b"example-token", b"imap-test", b"smtp-test"))
data = json.loads(header)
assert data["sender"][1] == "casey@example.test"
assert data["draft"]["cc"] == "extra@example.test"
assert data["draft"]["bcc"] == "blind@example.test"
assert data["parts"][0]["name"] == "Timetable.txt"
assert raw[data["body_len"]:] == b"09:00\n18:45\n"
PY

# Close Mail entirely. Reopen without the original sender and verify Mail
# doesn't silently pick the only other account.
key ctrl+w
wait "$pid"
touch empty
"$app" >>mail.log 2>&1 &
pid=$!
focus Mail
key ctrl+shift+d
shot drafts
touch two
key Return
focus 'New Message'
shot no-sender
key ctrl+Return
test ! -e received.eml
rm empty
key 71
shot resumed
touch reject
key ctrl+Return
key Tab Return
wait_file rejected
expect_drafts 1
key Escape
rm reject
key ctrl+Return
key Tab Return
wait_file received.eml
focus Mail
expect_drafts 0
python3 -I - <<'PY'
import email, email.policy
from pathlib import Path
msg = email.message_from_bytes(Path("received.eml").read_bytes(), policy=email.policy.default)
assert msg["Subject"] == "Fwd: A weekend on the coast"
assert msg["From"].addresses[0].addr_spec == "casey@example.test"
assert msg["To"] == "jo@example.test" and msg["Cc"] == "extra@example.test"
assert not msg["Bcc"]
assert set(Path("envelope").read_text().splitlines()) == {
    "jo@example.test", "extra@example.test", "blind@example.test"
}
attachment, = msg.iter_attachments()
assert attachment.get_filename() == "Timetable.txt"
assert attachment.get_content_type() == "text/plain"
assert attachment.get_payload(decode=True) == b"09:00\n18:45\n"
PY

# Simulate an unavailable drafts directory. A failed Save & Close must
# leave the message open, including when there are no mail accounts.
rm two
touch empty
key 71
rmdir "$drafts"
touch "$drafts"
key ctrl+n
focus 'New Message'
xdotool type 'work-in-progress@'
key ctrl+w
key Return
shot save-error
key Escape
rm "$drafts"
key ctrl+s
expect_drafts 1
key ctrl+w
focus Mail
xdotool windowsize "$win" 360 480
key ctrl+shift+d
shot narrow-drafts
key Return
focus 'New Message'
xdotool windowsize "$win" 360 480
shot offline-draft
focus Mail
key ctrl+shift+d
key Return
focus 'New Message'
test "$(xdotool search --onlyvisible --name '^New Message$' | wc -l)" = 1
xdotool windowsize "$win" 700 590
sleep .4
key 76 # Physical F10 on Xvfb
win=root shot options
xdotool mousemove --window "$win" 536 122 click 1
sleep .3
shot discard-confirmation
key Tab Return
focus Mail
sleep 1.1
expect_drafts 0
kill -0 "$pid"

#!/usr/bin/env bash
# Sourced by ui.sh on the isolated display, with a stateful mailbox.
: "${pid:?Run via ui.sh}" "${win:?}"
[[ $PWD == "$HOME" && -e ready && ${SCENARIO:-} == filing ]] || exit 1
wait_file rows 140,141
key Return
wait_file opened 141
shot tools
xdotool windowsize "$win" 740 540
shot compact
xdotool windowsize "$win" 1050 710
key ctrl+f
xdotool type 'test'
key Home Delete
test ! -e moved
key Escape
key ctrl+e
wait_file moved INBOX:141:Arkiv:201
wait_file rows 140
shot archived
key ctrl+z
wait_file moved Arkiv:201:INBOX:202
wait_file rows 140,202
shot undone
key Home Delete
wait_file moved INBOX:202:Papirkurv:203
wait_file rows 140
key ctrl+z
wait_file moved Papirkurv:203:INBOX:204
wait_file rows 140,204
key Home ctrl+shift+m
shot move
key Escape
test "$(cat moved)" = Papirkurv:203:INBOX:204
touch deny
key ctrl+e
wait_file denied
shot denied
key Escape
rm deny
touch legacy
key Home ctrl+shift+m
key Tab Return
wait_file moved "INBOX:204:My Trips:205"
wait_file removed 204
wait_file rows 140
touch replaced
key ctrl+z
wait_file checked-validity
shot changed
test "$(cat moved)" = "INBOX:204:My Trips:205"
key Escape
rm replaced legacy
key Home Return
wait_file opened 140
touch new
# Wait for the actual automatic refresh, without sending F5.
for _ in {1..70}; do
    [[ $(cat rows) == 140,900 ]] && break
    sleep 1
done
wait_file rows 140,900
shot synced
key ctrl+e
wait_file moved INBOX:140:Arkiv:206
wait_file rows 900
rm new
key Home Return
wait_file opened 900
touch unsupported
key Delete
wait_file no-move
shot unsupported
key Escape
test "$(cat moved)" = INBOX:140:Arkiv:206
rm unsupported
touch legacy no-receipt
key Delete
wait_file moved INBOX:900:Papirkurv:207
shot copy-only
key Escape
test "$(cat removed)" = 204
rm legacy no-receipt
# A second client removes the open message during a refresh.
touch external
key 71
wait_file deleted-elsewhere
shot removed-elsewhere
key Delete
test "$(cat moved)" = INBOX:900:Papirkurv:207
kill -0 "$pid"

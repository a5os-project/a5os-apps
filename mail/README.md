# Mail

Open Mail to read your inbox, or open a saved `.eml` message directly from
Files. You can read a saved message and save its attachments without an account.
Opening an email link starts an editable draft. Mail asks you to confirm the
sender and recipients before sending.

## Connect an account

Choose **Open Online Accounts** and enable mail for your account. Press **F5**
when you return to Mail. Choose the address below the folder menu to switch
accounts. Mail gets credentials from the desktop on demand. Replies use
the current account. For saved mail, Mail looks for a sending account in
the original To and Cc fields. Otherwise it uses the last successful sender
in this session or asks you to choose when several accounts are available.

Accounts must expose IMAP through GNOME Online Accounts. Sending also needs
SMTP. Both connections require TLS, either on connection or via STARTTLS,
with a certificate trusted by the system. Mail supports password authentication
and XOAUTH2. Accounts that only expose a provider-specific API are unsupported.

## Read and reply

| Action | Shortcut |
| --- | --- |
| New message | Ctrl+N |
| Open a saved message | Ctrl+O |
| Open Local Drafts | Ctrl+Shift+D |
| Search the entire folder for a sender or subject | Ctrl+F, type, then Enter |
| Cancel a load or clear a search | Esc |
| Open the focused message | Enter |
| Return to the message list in a narrow window | Alt+Left or Esc |
| Newer or older messages | Ctrl+Page Up or Ctrl+Page Down |
| Mark read or unread | Ctrl+M |
| Add or remove a star | Ctrl+D |
| Archive | Ctrl+E |
| Move to Trash | Delete |
| Choose a destination folder | Ctrl+Shift+M |
| Undo the last confirmed move when available | Ctrl+Z |
| Reply | Ctrl+R |
| Reply all | Ctrl+Shift+R |
| Forward with attachments | Ctrl+Shift+F |
| Show Cc and Bcc | Ctrl+Shift+B |
| Attach one or more files | Ctrl+Shift+A |
| Save the draft now | Ctrl+S |
| Review and send | Ctrl+Enter |
| Refresh the folder or sender list | F5 |
| Close the window | Ctrl+W |

Mail loads up to 40 headers at a time, newest first. Press Enter to submit
a search to the mail server. Press Enter again to open the focused result.
While a message loads, you can select a different row or stop the request.
If a refresh fails, the current message stays open and you can choose Retry.

While the inbox window is open, Mail checks the active folder, page and
search every minute. When you return to the window, Mail checks again if
at least 30 seconds have passed since the last refresh. New messages leave
the open message in place. Mail stops checking when you close the inbox.
There is no offline mailbox or background service.

Opening a message leaves its read status unchanged. When the list has focus,
shortcuts act on the focused row. Otherwise they act on the open message.
Expand the recipient count to see To and Cc. Use commas or semicolons to
separate addresses in a draft. The review dialog shows delivery addresses,
including blind copies. Recipients cannot see the Bcc header.

Mail displays plain text, including link destinations from HTML, and never
fetches remote images. Web links open in your default browser. Email links
open an editable draft. For bodies over 128 KiB Mail displays links as text.
Use the save button beside an attachment to choose its destination.

## Organize messages

Use the message toolbar or the **More Message Actions** menu in a narrow
window. Delete moves a message to Trash. Mail never empties Trash. Archive
and Trash use the server’s designated folders or common folder names. If Mail
can’t identify the right folder, it asks you to choose one.

Mail uses IMAP MOVE when available. With UIDPLUS it can instead copy the
message and remove only the original after the server identifies the copy.
Other servers require webmail for moves. **Undo** is available when the server
reports the new message identifier. If the server can’t confirm a move, check
both folders before trying again.

## Finish a draft later

After you pause typing for a second, Mail saves the draft on this device.
Choose **Save & Close** to keep your latest changes or **Discard** to remove
the local copy. To resume, choose **Local Drafts** in Mail’s main menu.
You can edit drafts without an account. If the original sender is unavailable,
refresh the accounts or choose another address before sending.

Local drafts include recipients, blind copies, reply headers and copies of
attachments. Mail stores them unencrypted in the user’s private
`$XDG_DATA_HOME/a5os-mail/drafts` folder, normally
`~/.local/share/a5os-mail/drafts`. They stay separate from the server’s
Drafts folder. Mail removes the local draft after a successful send and
keeps it for retry on failure. Check with the provider before retrying if
delivery is uncertain. The provider handles any copy in Sent.

Incoming messages are limited to 25 MiB. Outgoing text and attachments
together can total up to 25 MiB before encoding. The limit is 100 attachments
per message.

## Build and test

Run these commands from the workspace with the [build dependencies](../README.md#build-and-verification)
installed. The UI test also uses Python 3 with PyGObject, OpenSSL, Xvfb,
xauth, xdotool, dbus-run-session and ImageMagick. The custom accent check uses
`glib-compile-schemas` and `gsettings` with a disposable settings store.

```sh
agent-job cargo build --locked -p a5os-mail
agent-job cargo test --locked -p a5os-mail
agent-job bash mail/tests/ui.sh
THEME=dark HIGH_CONTRAST=1 ANIMATIONS=false FONT_SIZE=13 TEST_OAUTH=1 TEST_STARTTLS=1 \
  agent-job bash mail/tests/ui.sh target/debug/a5os-mail target/mail-dark
SCENARIO=filing TEST_ACCENT=1 agent-job bash mail/tests/ui.sh target/debug/a5os-mail target/mail-filing
SCENARIO=drafts agent-job bash mail/tests/ui.sh target/debug/a5os-mail target/mail-drafts
```

The first UI run uses passwords over implicit TLS. The second uses XOAUTH2
and STARTTLS. The UI runner uses a disposable home, display and session bus. The
[test services](tests/services.py) supply synthetic mail over loopback TLS
and capture outgoing messages locally. The runner checks whole-folder search,
interrupted loads, focused-row flags, mailbox replacement, sender selection,
reply and forward recipients, blind-copy delivery, attachment contents,
send cancellation, rejection and retry, and file and link activation.
The filing run uses a custom accent, waits for a one-minute refresh and
checks both IMAP move paths, Undo and server errors. The drafts scenario
restarts Mail and checks permissions, attachment recovery, missing accounts,
failed saves, retry and discard.

Screenshots go to `target/mail-ui` by default. Pass a binary and output
directory to change those paths.

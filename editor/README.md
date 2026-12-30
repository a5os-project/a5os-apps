# Editor

Editor is a native Rust, GTK4 and libadwaita text editor for A5OS. Run
`a5os-editor` for a blank window, or pass one or more paths or GIO URIs.
Each document gets a window. Opening the same location again brings its
window forward.

| Action | Shortcut |
| --- | --- |
| New window, open files | Ctrl+N, Ctrl+O |
| Save, Save As | Ctrl+S, Ctrl+Shift+S |
| Undo, redo | Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y |
| Find, find and replace | Ctrl+F, Ctrl+H |
| Next, previous match | F3, Shift+F3 |
| Next, previous in the Find field | Enter, Shift+Enter |
| Format JSON | Ctrl+Shift+J |
| Main menu | F10 |
| Close search, close window | Escape, Ctrl+W |

Find matches literal, case-sensitive text and wraps at either end. In the
replace panel, Tab moves from the search field to the replacement and
Shift+Tab moves back. Enter in the replacement field replaces the selected
match. Replace All runs on a worker and applies one undoable edit if the
document is unchanged.

Plain text and Markdown open without line numbers. Recognized code files
open with them. Use the menu to toggle line numbers and wrapping. In narrow
windows the menu also provides Open and Find.

The status bar shows the save state, cursor position and a word count for
the selection or whole document. Editor counts whitespace-separated groups
that contain a letter or number, skipping standalone Markdown punctuation.
The count is hidden for ranges over 131,072 characters.

## Format JSON

Choose **Format JSON** from the main menu to indent the whole document
with two spaces per level. You can also paste JSON into a blank window
and use Ctrl+Shift+J. Validation and formatting run locally on a worker
thread. Only whitespace outside strings changes. Key order, duplicate keys,
string escapes and the exact spelling of numbers are preserved.

Review the result before saving. Ctrl+Z reverses the entire edit. Invalid
JSON, a result above 32 MiB or typing while formatting is in progress
leaves the current text untouched.

## File handling

Editor opens regular UTF-8 files up to 32 MiB. It rejects invalid UTF-8
and embedded NULs, preserves a UTF-8 byte order mark and retains uniform
CRLF line endings. Mixed endings are left as read, with LF for new lines.
Wider windows also show the language and encoding in the status bar. Markdown
and common code extensions get simple syntax colors. Highlighting stops
at 8,000 matches and is disabled above 131,072 characters.

Closing a changed document offers Save, Discard and Cancel. A failed or
cancelled save keeps the window open. The editor checks GIO entity tags
when saving back to an opened file. If the file changed, disappeared or
its backend cannot verify the version, choose Save As from the error dialog
to save the draft elsewhere.
Detection depends on the filesystem's metadata. There is no crash recovery.

## Development

From the `apps/` workspace with GTK4 and libadwaita development files installed,
run the following commands.

```sh
cargo build --locked -p a5os-editor
cargo test --locked -p a5os-editor
cargo clippy --locked -p a5os-editor --all-targets --no-deps -- -D warnings
desktop-file-validate editor/data/org.a5os.Editor.desktop
bash editor/tests/session.sh
bash editor/tests/layout.sh
```

The interaction test uses Xvfb, xauth, dbus-run-session, Openbox and xdotool.
It creates a temporary home, private X server and D-Bus session, uses the GTK
file chooser and checks saved file contents. Pass a binary path as its first
argument to exercise a different build.

# Player

A5OS Player opens local video and audio directly in a single GTK4 window.
Open a file from Harbor, drag files onto Player or select **Open Media**.
Multiple files passed together play in order. The subtitles menu loads an
external file, cycles tracks and toggles visibility. A matching sidecar such
as `Film.srt` alongside `Film.mp4` loads automatically.

Player opens local files and nothing else. A playlist, or a text file that only
has the name of a video, does not play, because following it could send
something to an address in it.

Point at the timeline to preview a time, then click or drag to seek.
Click the video once to pause or resume, including in compact view and
fullscreen. The keyboard button beside Subtitles lists playback shortcuts.

| Action | Shortcut |
| --- | --- |
| Open media | Ctrl+O |
| Pause, resume or replay | Space |
| Jump back or forward 10 seconds | Left or Right |
| Go to the beginning | Home or 0 |
| Jump to 10% through 90% | 1 through 9 |
| Raise or lower volume by 5 percentage points | Up or Down |
| Toggle mute | M |
| Toggle subtitles | S |
| Show keyboard shortcuts with the controls visible | Ctrl+/ |
| Compact view, keeping the current position | P |
| Fullscreen | F or double-click the video |
| Leave fullscreen or compact view | Escape |
| Quit | Ctrl+Q |

Tab moves between controls. Enter activates a focused button. When you
tab to a slider, the arrow keys adjust that slider in smaller steps.

Compact view uses the same decoder and window, hides the playback controls
and keeps the title bar for moving the video. The compositor controls window
stacking. Desktop playback controls use the session bus at
`org.mpris.MediaPlayer2.a5osPlayer`.

## Build and test

From the apps directory, use the workspace lockfile and development headers
for GTK4 and libadwaita 1.8 or later. The GL bindings require `libegl-dev` and `libgl-dev`.
Install `libmpv2` at runtime. Player loads its public ABI directly, so no
mpv process, client configuration or scripts are needed.

```sh
cargo build --release --locked -p a5os-player
cargo test --release --locked -p a5os-player
cargo clippy --locked -p a5os-player --all-targets -- -D warnings
desktop-file-validate player/data/org.a5os.Player.desktop
bash player/tests/playback.sh
```

The smoke test accepts an optional absolute path to the executable. It uses
FFmpeg, Xvfb, xauth, Openbox, D-Bus, xdotool, ImageMagick and Mesa software
OpenGL. It generates a silent fixture, measures rendered pixels at several
window sizes, exercises MPRIS, keyboard shortcuts, narrow timeline seeking
and single and double clicks, and checks recovery
after an invalid file and disconnection of the private session bus.
The [packaged Wayland test](https://github.com/a5os-project/a5os/blob/main/tests/apps-wayland.sh) checks a captured
frame on the GNOME desktop. GTK may provide desktop OpenGL or OpenGL ES.
Run `bash tests/apps-default.sh` from the A5OS root to stage the media
libraries and run both checks. Use real hardware to
validate audio output, hardware decoding, display scaling and media keys.

The render loop is callback-driven. libmpv wakes the GTK main context for
events and frames, GTK owns the GL context and the application only sends
asynchronous commands. No timer polls playback position. The FFI declarations
mirror the client and OpenGL rendering interfaces in Debian's libmpv.so.2.

# A5OS Settings

Launch **Settings** or run `a5os-settings`. Press **Ctrl+F** to filter
sections and **Enter** to open the first match. Section names appear above
keyword matches. Press **Ctrl+F** again to replace the search. In a narrow
window, the back button returns to the list. The application ID is
`org.a5os.Settings`.

Press **Super+Ctrl+Space** or run `a5os-settings wallpaper` to open the
[standalone wallpaper picker](https://raw.githubusercontent.com/a5os-project/a5os/main/artwork/previews/wallpaper.png)
(`org.a5os.Wallpaper`). Scroll, press an arrow key or click a side card
to bring it to the center. Hold **Space** while browsing to see the picture
on its own. Type to filter the Day and Dusk pictures and the live
wallpapers by name.

The **Live** cards show the A5 logo on a moving background. The picker finds
them in `a5os/live` below the system data directories and draws the same GLSL
files as GNOME Shell, so the preview matches the desktop. The bar below the
cards sets the colors, speed and logo. **Tab** moves there and the arrow keys
then change the options. Nothing changes on the desktop before **Enter**.
Without the desktop package or OpenGL the picker shows pictures only.

**Enter** or a click on the center card keeps the picture for the active
style. **Esc** cancels. **Shift+Enter** applies the matching day and dusk
pair. Right-click or press **F10** to choose a different target style or
switch between **Crop** and **Fit** for both styles. With **Crop**, the
picker and desktop use native 3440 × 1440 artwork on supported ultrawide
displays. **Ctrl+O** opens a local JPEG, PNG or WebP up to 64 MiB and
64 megapixels. Leave the file in place for future logins.

At sign-in, `a5os-wallpaper.service` starts the picker without opening a
window. It waits on the session bus and keeps the built-in covers
and the current built-in background in temporary files on the user’s
cache filesystem. The picker maps the pixels while open and releases
them when closed. The files have no names and disappear when the service
stops. If the cache is unavailable, the picker loads the original images.
Personal pictures are read on demand and stay out of this cache.

To skip preparation and launch on demand, run
`systemctl --user mask --now a5os-wallpaper.service`.
Use `systemctl --user unmask a5os-wallpaper.service` to restore preparation
at the next sign-in.

- **Appearance** controls style, accent color and animations. The Light and
  Dark cards reflect the built-in pictures chosen in the picker.
  Under **Desktop Controls**, switch the top bar, Control Center, calendar,
  workspace overview, tiling, window switcher, overlays and power menu
  on or off independently for your account. **Desktop and Dialogs** controls
  desktop actions, drive notifications and system prompt styling.
- **Dock** sets the edge, 16–44 px icon limit, opacity and hiding behavior.
- **Workspaces** switches between fixed and dynamic workspaces and chooses
  which displays participate. Under **Window Tiling**, select a default
  layout to rearrange existing tiles. Its preview follows the layout, gaps,
  focus border and accent. Select workspace numbers in **Automatic Tiling**
  to arrange open windows and tile new ones. Deselecting a workspace leaves
  its windows in place. New windows open floating by default.
  In **Floating Apps**, choose an installed app or enter an application ID
  or window class to exclude it from automatic tiling. Use the minus button
  to remove an exception. Set gaps from 0 to 48 logical pixels or turn them
  off without losing the size. **Smart Gaps** removes the outside gap around
  a single full-size tile. **Show Snap Dimensions** displays the target size
  during drags. **Focus Border** sets the width from 0 (hidden) to 4 pixels
  and controls animation and visibility on maximized windows.
- **Super+K** opens [Shortcuts](https://github.com/a5os-project/a5os/blob/main/docs/shortcuts.md).
  Start typing an action or key combination to filter the list. For example,
  search for **width** or **Super+Ctrl+L**. Press **Enter** to edit the first
  matching shortcut. Press the new combination, then **Enter** to set it
  or **Escape** to cancel. Clear the search to restore open groups.
  Settings checks for conflicts with other desktop shortcuts, including the
  physical keys used to resize tiles. Set replaces the first shortcut and
  preserves additional bindings.
  Disable clears the action and Reset restores the schema default. Terminal
  switches add or remove only Super+Enter and F12.
- **Keyboard** adds, removes and orders the layouts and input methods of
  your account. Choose **Add…** and type a language, country or layout name.
  Enter adds the match marked **Enter**. GNOME Shell applies each change at
  once. Move a row with **Alt+Up** or **Alt+Down**, remove it with **Delete**
  and take back a change with **Ctrl+Z**. A new session starts with the layout
  you used last, or with one you have moved to the top since. Entries that
  Settings does not know stay in the list, and the last layout that works
  cannot be removed. **Show Layout** opens a picture of the keys, and the text
  field tries out what you have added. An input method that is not installed
  comes with the command to install it. The page also sets the Compose and
  Caps Lock keys and a separate layout for each window.
  The disk passphrase, sign-in and text consoles use the system keyboard from
  setup. The page shows it and says so if your list no longer contains it. It
  never changes it. Open the page with `a5os-settings input-sources`.
- **Connections** manages Ethernet and Wi-Fi with NetworkManager. Select
  a nearby network, confirm an open connection or enter a personal password.
  Settings sends credentials directly to NetworkManager. New profiles are
  private to the account and saved after a successful connection. Existing
  profiles use the system secret agent. Enterprise networks may require
  a preconfigured profile.
- **Bluetooth** searches for up to 30 seconds. Choose a device to see
  its status, address and reported battery level. Select **Pair** and
  compare codes before confirming. Settings registers a temporary BlueZ
  agent for the selected device and releases it after the attempt.
- **VPN & Networks** activates saved NetworkManager VPN and WireGuard profiles.
  Authentication stays with the desktop secret agent. Expand a saved profile
  to adjust automatic connection, metering, IPv4 and IPv6 default routes and
  additional DNS servers where supported. Enter addresses separated by
  commas. DNS-over-TLS and legacy DNS fields are left untouched.
- **Displays** sets resolution, refresh rate and scale. On extended desktops
  choose the primary display, arrange screens side by side or stacked, and
  move a display to the start of the row or column. The preview shows the
  pending layout. Mutter handles timed confirmation and rollback. Mirrored
  layouts are read-only.
- **Hardware** includes sound, text size, power and input controls.
  Volume changes use WirePlumber.
- **Printers** lists configured CUPS queues, sets the current user's default
  and lets them review and cancel their own pending jobs.
- **Color** enables or disables color management for a device and sets its
  default from assigned ICC profiles.
- **Users** edits account display names. Administrators can change another
  local user's role after confirmation. AccountsService handles authorization.
- **Language & Region** chooses the current user's login language and regional
  formats from installed UTF-8 locales. Sign out and back in to apply.
- **Default Apps** lists installed handlers for individual document, media and
  link types. A selection updates that type for the current account only.
- **AI** chooses who answers `?` questions in Lumen. Nobody is chosen until
  you pick a client. The page also installs Claude Code or Codex after npm
  confirms the signature, signs in through the client's own command in Ghostty
  and updates or removes the copies A5OS installed. Copies from the vendor's
  installer, APT or elsewhere stay under their own updater. Opening the page
  asks npm for a newer version once, and only for a copy A5OS installed.
  Closing Settings stops an install and deletes its partial files. The
  connection switches run the client's own commands after showing them. They
  never replace an entry that differs from the one Settings writes.
- **Privacy** controls history, notifications, camera, microphone, location
  and locking. **System** includes the clock, accessibility, password changes
  through the system prompt and a separate Online Accounts sign-in tool.
- **Updates** offers Stable, Testing and Off for the official A5OS source.
  **Refresh Subscription** expands an older official package list. Daily
  checks notify you of available A5OS updates. Automatic installation is
  opt-in and resets on a channel change. System-wide changes require
  administrator approval. Custom sources are read-only here.
  Choose **Check for Updates** to refresh configured APT sources through
  PackageKit. Expand a package to review its description and versions.
  **Install Updates** asks for confirmation before installing the listed
  updates and required dependencies. Held-back packages stay out of the
  request. The system handles authorization. Cancel is available when
  PackageKit can safely stop. After a failure or cancellation, check again
  to see what remains. Settings never restarts the computer automatically.
  Use **Software** for Flathub apps, including Chromium, and **Firmware**
  for supported devices. See [update paths](https://github.com/a5os-project/a5os/blob/main/docs/updates.md#choose-the-right-updater).
- **Developer** lists installed tools and lets you copy workspace commands.
  **About** shows A5OS Horizon and local system details.

## Desktop integration

GNOME Shell and other apps open settings through `gnome-control-center`.
The desktop package diverts its executable to a rollback copy, routes
the command and Shell panel activation to A5OS Settings and suppresses the
duplicate launcher. Package removal restores the original executable.
The settings daemon and GNOME Shell continue to apply desktop preferences.

Use `a5os-settings background`, `a5os-settings dock`, `a5os-settings network`,
`a5os-settings applications` or `a5os-settings system about` to open a section.
A second invocation switches the existing window. The [route table](src/activation.rs)
maps related Shell requests to the nearest supported section. Try
`display`, `bluetooth`, `vpn`, `printers`, `color`, `users`, `region`, `shortcuts` or `keyboard`.
The app does not create VPN profiles, provision printers, create or delete
users, install language packs or calibrate displays.

The Keyboard page reads `/usr/share/X11/xkb/rules` (xkb-data), names from
iso-codes, the component files of installed IBus engines and, read-only,
systemd-localed. **Show Layout** needs `tecla`, which GNOME Shell brings along.

The new controls use NetworkManager (including `nmcli`), BlueZ, Mutter,
AccountsService, colord, `locale` from libc-bin and CUPS client tools
(`lpstat`, `lpoptions`, `cancel`). A configured print service is needed for
queue operations. Missing services leave other panels usable.

## Development

From the repository’s `apps` directory on Debian 14 with GNOME, run

```sh
cargo fmt -p a5os-settings --check
cargo clippy --locked -p a5os-settings --all-targets -- -D warnings
cargo build --locked -p a5os-settings
desktop-file-validate settings/data/org.a5os.Settings.desktop
cargo test --locked -p a5os-settings \
  --config "target.'cfg(unix)'.runner = '$PWD/settings/tests/session.sh'" \
  desktop_bindings -- --ignored
```

The test runner uses Xvfb, a private D-Bus session, a temporary home,
in-memory GSettings and the checkout’s A5OS schemas, including `org.a5os.dock`.
It also requires the GNOME schemas. The GTK test checks live bindings,
all dock edges, hiding, workspace count, custom shortcut preservation and
missing schema handling. Plain `cargo test` skips the graphical test.

For an isolated manual check, run
`settings/tests/session.sh target/debug/a5os-settings` with the correct
target path for your build and inspect the private display. Verify Shell
activation and dock behavior in a disposable session
before shipping. The isolated test does not run GNOME Shell.

### Mock service checks

With `python3-dbus` and `python3-gi` installed, run the following from `apps`.

```sh
cargo test --locked -p a5os-settings \
  --config "target.'cfg(unix)'.runner = '$PWD/settings/tests/services.sh'" \
  desktop_bindings -- --ignored
```

For the Wi-Fi dialog suite, run the following from the same directory.

```sh
cargo test --locked -p a5os-settings \
  --config "target.'cfg(unix)'.runner = '$PWD/settings/tests/wifi.sh'" \
  wifi_dialogs -- --ignored
```

For the Keyboard page, run

```sh
cargo test --locked -p a5os-settings \
  --config "target.'cfg(unix)'.runner = '$PWD/settings/tests/keyboard.sh'" \
  keyboard_page -- --ignored
```

It presses real keys in a private X session with openbox and xdotool. Layouts
come from the installed xkb-data and iso-codes, input methods from fixtures.
Set `A5OS_CAPTURES` as for the AI page below. It does not run GNOME Shell or
a real input method.

For the AI page, run

```sh
cargo test --locked -p a5os-settings \
  --config "target.'cfg(unix)'.runner = '$PWD/settings/tests/ai.sh'" \
  ai_page -- --ignored
```

It uses the real `agent-tools` with a fake npm, fake clients and a fake
terminal. Set `A5OS_CAPTURES` to an absolute directory to keep a picture of
each state in light, dark and high contrast at both widths.

The service runner uses the private session bus for system calls and substitutes
temporary CUPS, locale and nmcli commands. It exercises display placement,
scaling and simulated rollback, pairing, VPN activation and deactivation,
metering, DNS, account edits, locale changes, ICC profile selection,
authorization failure, printer defaults and job cancellation. It does not
test real authorization agents, physical devices or Mutter's countdown.

For the compositor test, build the release executable and run
`bash tests/shell/displays.sh` from the repository root. It opens Settings on
two virtual Wayland outputs, swaps their positions through AT-SPI and verifies
that Mutter restores both positions after the confirmation timeout.

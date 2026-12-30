<h1 align="center">
  <img src="https://raw.githubusercontent.com/a5os-project/.github/main/profile/assets/banners/a5os-apps.webp" width="100%" alt="A5OS apps">
</h1>

<p align="center">
  <a href="settings/README.md">Settings</a> ·
  <a href="software/README.md">Software</a> ·
  <a href="preview/README.md">Preview</a> ·
  <a href="editor/README.md">Editor</a> ·
  <a href="mail/README.md">Mail</a> ·
  <a href="player/README.md">Player</a> ·
  <a href="calculator/README.md">Calculator</a> ·
  <a href="disks/README.md">Disks</a> ·
  <a href="monitor/README.md">System Monitor</a>
</p>

The [Cargo workspace](Cargo.toml) contains nine desktop applications, a5top
and shared libraries for appearance, desktop actions and clients.
Each application has its own process, icon and launcher. They use the
[Horizon GTK library](https://github.com/a5os-project/a5os-ui).

| Application | Command | Try it |
| --- | --- | --- |
| [Settings](settings/README.md) | `a5os-settings background` | Choose light or dark mode and set the accent color. |
| [Wallpaper](settings/README.md) | `a5os-settings wallpaper` | Browse the pictures and live backgrounds with the arrow keys. Press Enter to keep one or Esc to cancel. |
| [Software](software/README.md) | `a5os-software` | Search Flathub with **Ctrl+F**, compare saved apps with **Ctrl+4** or explore Rust and Blood projects in Labs with **Ctrl+5**. |
| [Editor](editor/README.md) | `a5os-editor notes.json` | Format JSON with **Ctrl+Shift+J**. A single undo restores the input. |
| [Mail](mail/README.md) | `a5os-mail` | Open an inbox or an `.eml` file. Press **Ctrl+R** to reply. |
| [Preview](preview/README.md) | `a5os-preview document.pdf` | Press **Ctrl+C** and drag to copy a region, or use the arrow keys and **Enter**. Use **Ctrl+T** to recognize text locally. |
| [Player](player/README.md) | `a5os-player movie.mp4` | Press **P** to watch in a compact window. Press **Esc** to restore the controls. |
| [Calculator](calculator/README.md) | `a5os-calculator` | Type `0.1+0.2`, press **Enter** and reuse the result. |
| [Terminal monitor](monitor/README.md#terminal-monitor) | `a5top` | Press **/** to find a process and **Enter** for its threads. |
| [System Monitor](monitor/README.md) | `a5os-monitor` | Press **Ctrl+F** to find a process, **Ctrl+M** for Mini Monitor or **Ctrl+I** for Resource Insights. |
| [Disks](disks/README.md) | `a5os-disks` | Check free space and open a mounted volume in Files. |

[Files](https://github.com/a5os-project/harbor) handles folders and archive activation separately.
The archive preview never starts extraction without a user action.
For additional apps, open [A5OS Software](software/README.md).
It manages Flatpaks from Flathub, including the default Chromium browser.

## Build and verification

On Debian 14, install Rust, Cargo, pkg-config, libgtk-4-dev, libadwaita-1-dev, libssl-dev and jq.
For the full Preview tests, install bubblewrap, poppler-utils, python3-cairo,
tesseract-ocr-eng and imagemagick. Use a session that permits unprivileged user namespaces.
Run `cargo test --locked --workspace` or `cargo run --locked -p a5os-calculator`
here. Use an isolated test session for manual checks. Settings writes real user preferences.

For packaging and desktop integration, run `make sources` in the
[A5OS checkout](https://github.com/a5os-project/a5os). It places this repository
in `apps/` alongside the session, schema and service fixtures. Run
`make build` and `bash tests/apps-default.sh` there. See the
[desktop checks](https://github.com/a5os-project/a5os/blob/main/docs/development.md#desktop-application-checks).

## Measuring startup

Use the [packaged launch benchmark](https://github.com/a5os-project/a5os/blob/main/docs/performance.md) to compare the
seven apps it covers. It records window mapping and header drawing separately. Run it
on each candidate under comparable load.

---

Part of [A5OS](https://github.com/a5os-project/a5os), a keyboard-first GNOME desktop on Debian 14. [Report a bug](https://github.com/a5os-project/a5os/issues/new/choose) or read [how to contribute](https://github.com/a5os-project/.github/blob/main/CONTRIBUTING.md).

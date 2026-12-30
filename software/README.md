# A5OS Software

Open **A5OS Software** to find stable apps on Flathub or manage Flatpak apps.
Discover includes project guides with a tool for each step. For example, try
designing a poster. Save an entire guide or star individual apps. The
**Shortlist** compares download size, disk space and license. Saving a
selection never installs anything.

Press **Ctrl+F** to search across categories. Try an app ID, name, task
such as `edit video`, keyword or media type. Software also checks for matching
installed Flatpaks and A5OS tools such as Preview and Editor. Choose **Open**
to use one of them. Press **Enter** to inspect a match. When Labs is
enabled, searching by a project's name opens its source choices.
**Esc** goes back or clears a search. On small screens the sidebar slides
over the content.

| Task | Shortcut | Command |
| --- | --- | --- |
| Discover apps | Ctrl+1 | `a5os-software --mode=overview` |
| Search | Ctrl+F | `a5os-software --search=Krita` |
| Show app details | | `a5os-software --details=org.kde.krita` |
| Open or remove an installed app | Ctrl+2 | `a5os-software --mode=installed` |
| Check for app updates | Ctrl+3 | `a5os-software --mode=updates` |
| Show Update History | | `a5os-software --mode=updated` |
| Compare saved apps | Ctrl+4 | `a5os-software --mode=shortlist` |
| Explore A5OS Labs | Ctrl+5 | `a5os-software --mode=labs` |
| Focus or toggle the sidebar | F9 | |
| Refresh the current view | Ctrl+R | |
| Close Software | Ctrl+W or Ctrl+Q | |

## Sources and changes

Software uses the Flatpak 1.18 command line and Flatpak’s local AppStream
data. It prefers a personal `flathub` remote, then checks the default
system installation. A5OS normally configures the system source. If neither
is available, Software offers to add Flathub for your account. It checks
the repository address and refuses to replace an existing personal source.
It can refresh catalog metadata without changing installed software.

Open an app to check the source, installation scope, version and sizes.
The verification label comes from Flathub’s publisher metadata. A verified
publisher can still request broad permissions. Where available, app details
show release notes and fetch one screenshot at a time from
`https://dl.flathub.org/media/` using curl 8.4 or newer. Only bounded PNG
thumbnails are accepted. Leaving the page cancels pending requests. Screenshots
are optional and kept in memory only. Shortlist IDs are saved in
`$XDG_DATA_HOME/org.a5os.Software/shortlist.json`.

**Requested Access** lists static permissions from the Flatpak metadata.
You can review them in app details or when confirming an individual install
or update. Runtime portal grants and local overrides can differ. Download
sizes cover the app itself. Flatpak may also need runtimes and extensions.

**Install**, **Remove** and **Update** each ask for confirmation. Review
**Just You** or **All Users** before continuing. System changes may require
desktop authorization. You can continue browsing while Software applies
confirmed changes one at a time. The activity bar shows the current step.
Cancel queued changes separately if needed. **Cancel** asks Flatpak to stop
the current change and Software checks the installed state again. A completed
change may already be visible.
Removing an app preserves its saved data.

**Installed** and **Updates** include applications from other configured
Flatpak sources too. The two installations are shown separately. Select an
app to update it individually. **Update All** lists each app and its
destination for review. Checks for available app updates start after the
installed apps load. Refresh to retry a network failure. Software
can show a saved catalog when Flatpak has one. OS packages, firmware,
standalone runtime updates and custom named system installations are outside
this app’s scope.

## Desktop links and Flatpak files

Choose **App details in Software** in Lumen or **App Details** in the
overview. Software looks for an exact match in installed apps and the
catalog. For other desktop launchers it can show read-only details.
AppStream links and Flathub's `flatpak+https` app links also open details.
**Update History** in the main menu shows up to 100 Flatpak changes from
the last 90 days that your account can read in the system journal.

Opening a file asks you to review the next step. Cancel is the default.

- A stable Flathub `.flatpakref` opens the catalog entry using the configured
  source. The file cannot supply a new key for Flathub.
- Local `.flatpak` bundles and other supported HTTPS `.flatpakref` files
  open an interactive Flatpak install for your account if you choose
  **Install in Terminal**. Review the transaction there. This requires
  `xdg-terminal-exec` and a compatible terminal.
- A Flathub `.flatpakrepo` opens the normal Flathub setup. For other
  repositories, check the address and trust the publisher before choosing
  **Add Repository**. Software imports only the HTTPS URL and signing key
  into a personal source. It disables redirects, authenticator installation
  and dependency resolution for unrelated apps. Adding a source does not
  add its whole catalog to Discover.

## A5OS Labs

Press **Ctrl+5** and choose **Turn On Labs** to browse the bundled
[collection](src/sources.rs). Filter by Rust or Blood, or use **Ctrl+F**
to find projects by task, repository, language or name. Try `blood battery`
or `rust local ai`. The selection includes desktop apps and terminal tools.
Some projects only have links to their source code and release history.

Opening a project checks its sources for this computer. Use **Ctrl+R** on
the project to check again. Each provider can fail independently. Review
the build, source, scope and sandbox before confirming a change.

| Source | What Software offers | How to update |
| --- | --- | --- |
| Flathub | Stable Flatpak builds. Open **Details** for permissions, publisher information and screenshots where available. | **Updates** |
| A5OS Labs | Stable Flatpaks from an administrator-configured, signed system remote named `a5os-labs` using HTTPS. The source stays hidden when absent. | **Updates** |
| GitHub Releases | Latest published release information and links. **Install** is available only for [pinned Linux artifacts](src/portable.rs) on the current architecture. | Reopen the project after Software ships a new pin. |
| Soar | An optional Soar 0.15 installation on the command path can manage selected packages from the default `soarpkgs` repository. | Reopen the project to compare the installed and available versions. |

GitHub and Soar builds run with your account's access to files. They have
no Flatpak sandbox. Checksums check the downloaded bytes. They do not
establish the publisher’s identity or guarantee the program is safe.
Software shows when Soar uses checksum verification alone. For GitHub,
Software checks the exact length and SHA-256 before registering a binary.
The release feed cannot select a download or run an installer script.
Upstream releases may be newer than the installable version.

GitHub binaries live under `$XDG_DATA_HOME/org.a5os.Software/labs`. Desktop
apps get a personal launcher and terminal tools get a link under
`~/.local/bin`. Include that directory in your command path to invoke
them by name. Some AppImages require FUSE. Soar manages its own files.
Review or remove these builds in **Installed**. **Update All** applies
only to Flatpaks.

**Turn Off Labs** at the bottom of the page hides projects from search
and stops Soar discovery. It preserves installed software. GitHub builds
remain removable under **Installed**. Use Soar directly or re-enable Labs
to manage Soar builds. Software saves the opt-in locally in
`$XDG_CONFIG_HOME/org.a5os.Software/labs`.

### Preparing a signed repository

Maintainers can use [build-labs-repo.sh](tools/build-labs-repo.sh) with
finished, reviewed Flatpak build directories, a GPG signing key and the
intended HTTPS URL of the repository. Use a new output directory. For
projects with a Flathub ID, use that same application ID. For other projects
use `org.a5os.Labs.<slug>` from the collection.

```sh
bash software/tools/build-labs-repo.sh ./export https://example.org/labs/repo \
    "$GPG_FINGERPRINT" ./finished-app
```

The helper signs stable commits and repository metadata and writes
`export/repo`, a public key and `export/a5os-labs.flatpakrepo`. Publication,
key verification and system provisioning are separate administrative
steps. Software never adds this remote on its own. No production URL or
signing key is bundled.

## Development

Use the [workspace build prerequisites](../README.md#build-and-verification)
and Flatpak 1.18 or later. Install curl 8.4 or later for screenshots and
GitHub Releases. A normal launch uses the account’s real Flatpak configuration. Use the private
runners for development checks.

```sh
cargo fmt --all --check
cargo clippy --locked -p a5os-software --all-targets -- -D warnings
cargo build --locked -p a5os-software
cargo test --locked -p a5os-software
bash software/tests/transactions.sh
bash software/tests/repository.sh
bash software/tests/activation.sh
bash software/tests/ui.sh
bash software/tests/wayland.sh
```

The [transaction test](tests/transactions.sh) uses the real Flatpak CLI
with a temporary installation, private bus and local repository. It installs
a sample app, updates it and removes it, checking files and commit IDs.
The [repository test](tests/repository.sh) generates a temporary GPG key,
exports a signed sample repository and installs its app in a private home.

The [activation test](tests/activation.sh) starts a private D-Bus session
with the two Software services. It checks cold starts, switching between
app details, history, file associations and user consent with isolated
Flatpak and terminal fixtures. It needs the UI test tools, GioUnix and
`update-desktop-database`. Pass the binary and output directory to test a
staged build.

The [UI runner](tests/ui.sh) needs Xvfb, xauth, xdotool, D-Bus,
ImageMagick, Python GI with AT-SPI 2, the AT-SPI registry and GLib schema
tools. It uses temporary homes, private display and bus sessions, disposable
settings, sample artwork and fixtures for [curl](tests/curl),
[Soar](tests/soar) and [Flatpak](tests/flatpak). It checks
first-run consent, offline recovery, project guides, shortlist persistence,
search, categories, screenshots, permissions, concurrent browsing,
cancellation, denial, installation, launching, reopening, removal and
updates. Labs coverage includes opting in and out, language filters,
search, choosing a source, a changed Soar version and an invalid GitHub
download. Set `LABS_ONLY=1` to run just that portion.
It saves light, dark, large-text, narrow and high-contrast captures
in `dist/software`. Pass an output directory and binary path to test a staged
build, for example `bash software/tests/ui.sh dist/software target/release/a5os-software`.

The [Wayland test](tests/wayland.sh) checks **A5OS Labs** through the desktop
entry under headless GNOME Shell with a temporary home and private bus. It
needs Python GI with GioUnix and AT-SPI 2. Pass the binary as the first
argument to test a staged build.

The application ID is `org.a5os.Software`. The [desktop entry](data/org.a5os.Software.desktop)
also provides **Shortlist**, **Installed Apps**, **App Updates** and **A5OS Labs** actions. The
[A5OS package builder](https://github.com/a5os-project/a5os/blob/main/packages/a5os-apps/build-deb)
stages the binary, desktop entry, [icon](../data/org.a5os.Software.svg)
and D-Bus services. Lumen uses the `details` action on `org.a5os.Software`.
In an A5OS session Software also accepts GNOME Shell's `org.gnome.Software`
details action when that name is available.

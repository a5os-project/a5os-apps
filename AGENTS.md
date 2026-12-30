# Building native A5OS apps

Build in **Rust with GTK 4, libadwaita and Horizon**. Open directly into
the task. Give the content the most space, make the next action obvious,
and let people go deeper without cluttering the first view. Someone who
knows one A5OS app should already know how to use the next one.

Design for a keyboard-first, single-user desktop. Open the current user's
workspace directly. Keep command-line tools such as `a5top` and their
shared logic usable without a display.

## Start with the interaction

- Read the [workspace overview](README.md), the app's README and its
  existing controls and tests. Check the branch and local edits first.
  Preserve other work. Use a dedicated worktree for concurrent changes.
- Name the everyday task and the steps this change saves. Build the whole
  path from opening the app to seeing the result, including how to back out.
- Give each view one clear purpose. Put frequent actions within reach.
  Put secondary actions in a menu and advanced options beside the thing
  they affect. Keep useful keyboard shortcuts visible in menus and tooltips.
- Prefer direct manipulation. Let people drag monitors into place and
  fine-tune their position with the arrow keys. Offer precise keyboard
  or text input alongside visual controls.
- Keep a single interaction together. The [accent editor](settings/src/desktop/accent/editor.rs)
  puts the color field, hue, hex input, preview and Apply in one place.
  Cancelling leaves the saved color alone.

## Make it look like A5OS

Use the [Horizon library and gallery](https://github.com/a5os-project/a5os-ui)
as the visual reference. Follow the version pinned in [Cargo.toml](Cargo.toml).
Study [Calculator](calculator/src/main.rs) for a focused utility,
[Preview](preview/src/main.rs) for a content-first window and
[Settings](settings/src/main.rs) for adaptive navigation. Keep the window
controls, typography and interaction patterns familiar across all three.

- Use the workspace dependencies `gtk`, `adw`, `a5os-ui` and `a5os-appearance`.
  Call `a5os_appearance::init()` on the GTK thread at startup. It initializes
  Horizon and follows custom accents. Call `a5os_ui::style_window(&window)`
  on every app window, including secondary windows.
- Reach for Horizon's `header`, `button`, `menu_button`, `primary_button`,
  `empty_state`, `error_dialog` and `confirm_discard` helpers first. Use native
  window controls, menus, popovers and dialogs. Keep a single prominent
  action where the choice needs emphasis.
- Use the desktop font, short headings, quiet secondary text and aligned
  edges. Group by proximity before adding a divider or card. Avoid nested
  cards, oversized banners, decorative gradients and repeated instructions.
  Keep the app's own tools and content visually distinctive.
- Reuse `a5os-page`, `a5os-toolbar`, `a5os-section`, `a5os-muted` and
  `a5os-card`. Use `--a5os-space-*` with `xs`, `sm`, `md`, `lg` or `xl`
  for 4, 8, 12, 16 or 24 px. Use `--a5os-radius-*` with `control`, `card`
  or `large` for 8, 12 or 16 px. Scope local CSS rules to the app
  or component. Put reusable control styling in Horizon.
- Use symbolic icons for actions and recognizable artwork for apps and
  services. Give icon buttons a verb-led tooltip and an accessible name.
  Use **A5OS** in visible text and accessible names.
- Follow light, dark, accent and high-contrast changes while the window is
  open. Use semantic foreground, surface, accent and focus colors. Pair
  `--accent-bg-color` with `--accent-fg-color`. Preserve the system's
  high-contrast palette. Show selection with a check, outline or label as
  well as color. Keep style previews distinct even with identical wallpaper.

## Design motion throughout the app

Plan how each interaction starts, changes and settles. Motion should show
what responded, where something went or how two views relate. Keep it
quick, consistent and interruptible.

| Interaction | Expected behavior |
| --- | --- |
| Hover, press, focus and selection | Give immediate feedback. Reuse Horizon's 120 ms ease-out transitions for buttons and menus. Keep keyboard focus clear. |
| Navigate, go back, expand or collapse | Use native navigation and reveal transitions. Reverse the direction on Back. Keep the selected item and scroll position stable. |
| Change views in the same space | Crossfade related content in place. [System Monitor](monitor/src/graph.rs) uses 110 ms between chart and grid. |
| Drag, scrub, resize or pick a color | Track the pointer directly. Animate any settling after release. The [wallpaper carousel](settings/src/desktop/wallpaper/coverflow.rs) eases into place over 185 ms. |
| Load, complete or fail | Keep existing content steady, show progress near the action and transition to the actual result. Avoid replaying an entrance animation on every refresh. |

Prefer native transitions in `adw::NavigationView`, `gtk::Revealer` and
`gtk::Stack`. For custom motion, use `adw::TimedAnimation` or the GTK frame
clock and elapsed time. Retarget from the current position when input repeats.
Stop callbacks when the widget leaves the screen. Keep typing, shortcuts and
cancellation responsive throughout.

Honor GTK's live `gtk-enable-animations` preference. With motion disabled,
go straight to the same final state. Never depend on an animation finishing
to save a change, release input, move focus or complete a task.

## Make every control work

- Wire the visible control, menu item and shortcut to the same GIO action
  where applicable. Register accelerators so GTK can show them in menus.
  Give every gesture a keyboard path. Set useful initial focus, preserve
  Tab order and return focus when a dialog closes. Let Escape cancel
  temporary modes. Keep destructive choices out of the default response.
- Adapt to narrow windows and large text. Collapse sidebars, wrap labels
  and move secondary actions into overflow before controls collide.
  Keep the main action reachable. Give custom widgets accessible roles,
  names, state and keyboard feedback.
- Use the real service or preference as the source of truth. Reflect
  external changes. Verify writes, restore the actual state on failure
  and explain unavailable controls. See [Settings services](settings/src/services.rs).
  Never ship a switch that only changes its own appearance.
- Make simple, reversible preferences immediate. Preview changes that
  need comparison and commit them on Apply. Protect disruptive changes
  with confirmation and recovery, as in [Displays](settings/src/hardware/display.rs).
- Design the first run, empty state, loading, success, cancellation,
  permission denial and retry. Say what happened and what the person can
  do next. Preserve their input and any unsaved work.

## Keep the implementation small and fast

- Use Rust 2024 and the workspace lockfile. Keep the app native. Avoid
  web views for app chrome, duplicate theme systems and background services
  for work that can run on demand.
- Keep domain logic, service access and widget updates separate. Test logic
  without GTK when possible. Keep GTK objects on the main thread. Use GIO
  async APIs for I/O and bounded workers for expensive work. Present the
  window promptly and load optional pages when opened.
- Cancel stale requests, ignore late results and disconnect handlers and
  timers when their owner goes away. Prefer change notifications to polling.
  Avoid rebuilding lists while someone is typing, selecting or scrolling.
- Use desktop portals for file selection and system prompts for authorization.
  Preserve permissions, user defaults and original files. Keep secrets out
  of logs, screenshots and errors.
- Keep the executable, application ID, desktop entry, [SVG icon](data/)
  and activation behavior aligned. For new apps, register the crate in the
  workspace and check the [A5OS package builder](https://github.com/a5os-project/a5os/blob/main/packages/a5os-apps/build-deb).
  Keep [Settings routes](actions/src/panels.rs) and their
  [search cases](actions/tests/search-v1.tsv) in sync with Lumen.

## Verify before handing off

Run the relevant checks from this workspace. This example uses Calculator.
Use the affected package and its own UI runner for other apps. Prefix heavy
builds and tests with `agent-job` when available.

```sh
cargo fmt --all --check
cargo clippy --locked -p a5os-calculator --all-targets -- -D warnings
cargo build --locked -p a5os-calculator
cargo test --locked -p a5os-calculator
bash calculator/tests/ui.sh
```

- Follow the app's README for its own UI runner and fixtures. Use a private
  display, temporary home and XDG directories, private D-Bus and disposable
  settings. Use simulated services and sample data. Keep the user's session,
  clipboard, accounts, devices and files out of tests.
- Exercise the changed flow with pointer and keyboard. Try rapid repeated
  input, cancellation, failure and reopening. Verify the underlying result
  and persistence. Watch the transitions in motion, then repeat with
  animations off.
- Inspect screenshots at normal and narrow sizes in light and dark modes.
  Try 360 × 480 where supported, large text, high contrast and a custom
  accent. Check clipping, alignment, focus, contrast and scroll reachability.
  Verify desktop integration on Wayland when affected.
- For shared changes, run `cargo test --locked --workspace` and exercise
  affected apps. Preview's decoder tests need unprivileged user namespaces.
  See [CI](.github/workflows/check.yml) for the compile-only fallback and
  report any tests that did not run. Measure performance in release builds.
- Review the diff, update affected documentation and report what you tested
  and what remains unverified. Keep local testing, installation and publishing
  separate. Deploy only when requested.

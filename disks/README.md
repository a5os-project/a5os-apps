# Disks

Open **Disks** (`a5os-disks`, application ID `org.a5os.Disks`) and choose
a drive. Press **F9** to focus the selected drive or toggle the drive list
on small windows. Refreshing the same drive keeps your scroll position.
The map follows physical partition order. Hover over a segment to see its
name and size. Matching dots identify the volumes below. Small partitions have a minimum
visible width. The volume rows give the actual sizes and device paths.
Gaps in the map show space outside volumes, including partition metadata.

- The folder button **Open in Files** opens a mount point with the account’s folder handler.
  Used and free space come from the mounted filesystem. Filesystem capacity
  can differ from partition capacity.
- **Mount** and **Unmount** appear for eligible removable filesystems.
  Close open files before unmounting. Unmount is limited to a single mount
  under `/media`, `/run/media` or `/mnt`.
- **Eject** appears only for media that UDisks reports as ejectable and
  whose data volumes are all unmounted. A USB drive may support unmounting
  alone. Disks never forcibly unmounts a volume or powers off a drive.
- **Ctrl+R** or **F5** refreshes drive and space information.
  **Ctrl+W** or **Ctrl+Q** closes the window.

## Scope and dependencies

The app uses the shared Rust GTK4/libadwaita workspace, `a5os-ui`, GIO
and Debian’s `udisks2` service on the system bus. UDisks and the desktop’s
polkit agent handle authorization. Each operation rechecks the drive,
media, volume and mount state before issuing a single request. Closing a
prompt or a busy filesystem leaves the user free to retry. There is no
formatting, partition editing, unlocking, SMART self-test or background
service supplied by Disks.

The view covers drive-backed block devices with media, their partitions
and whole-device filesystems. It skips loop images and does not traverse
LVM, RAID or unlocked encryption layers. Cached ATA and NVMe SMART data
can indicate warnings and temperature when available. It cannot certify
a disk’s safety. Missing health data is reported separately.

UDisks snapshots and actions run on a worker. Device notifications
coalesce into refreshes. The selected drive’s usage queries run
asynchronously, one at a time, and stop on selection changes.

## Verification

Run from the A5OS root with the workspace toolchain and Debian’s
`python3-dbus`, `python3-gi`, `libglib2.0-bin`, `xvfb`, `xauth`,
`dbus-daemon`, `xdotool` and ImageMagick.

```sh
cargo test --locked --manifest-path apps/Cargo.toml -p a5os-disks -j2
bash apps/disks/tests/ui.sh
```

The UI check runs the test binary in Xvfb with temporary XDG state,
an isolated bus, a mock UDisks service, synthetic space values and a
recording folder handler. It covers normal and narrow layouts, dark and
high-contrast styles, mount, busy-volume recovery, unmount, eject, device
notifications, empty and failed snapshots, recovery and keyboard refresh.
Run `bash tests/apps-default.sh` after `make build` to repeat these checks
using the packaged A5OS icon theme and desktop defaults. Inspect the
captures in `dist/disks/`. No system disk operations are needed. Test
physical devices and real authorization prompts on a disposable target.

"""Private service activation, updates, file consent and desktop links."""
from pathlib import Path
import os
import subprocess as sp
import sys
import time
import gi

gi.require_version("Atspi", "2.0")
gi.require_version("GioUnix", "2.0")
from gi.repository import Atspi, GioUnix, GLib

home = Path.home()
out = Path(sys.argv[1])
assert os.environ["FLATPAK_USER_DIR"] == str(home / "user")
Atspi.init()
root = Atspi.get_desktop(0)


def controls(node):
    if node is None:
        return
    try:
        if name := node.get_name():
            yield name, node
        for i in range(node.get_child_count()):
            yield from controls(node.get_child_at_index(i))
    except GLib.Error:
        pass


def wait(label, *, button=False):
    for _ in range(80):
        visible = list(controls(root))
        for name, node in visible:
            if name == label and (not button or node.get_role() == Atspi.Role.PUSH_BUTTON):
                return node
        time.sleep(.15)
    raise AssertionError((label, [name for name, _ in visible]))


def click(label):
    assert wait(label, button=True).do_action(0)
    time.sleep(.6)


def details(bus, app):
    sp.run(["gdbus", "call", "--session", "--dest", f"org.{bus}.Software",
            "--object-path", f"/org/{bus}/Software", "--method", "org.gtk.Actions.Activate",
            "details", f"[<('{app}.desktop', '')>]", "{}"], check=True, timeout=15)


def run(*args):
    sp.run(args, check=True, timeout=10)
    time.sleep(.4)


def capture(name):
    run("import", "-window", "root", "-trim", "+repage", out / f"{name}.png")


details("gnome", "org.mozilla.firefox")
wait("Technical Details")
wait("Firefox")
window = sp.check_output(["xdotool", "search", "--onlyvisible", "--name", "^Software$"], text=True).splitlines()[0]
run("xdotool", "windowfocus", window)
details("a5os", "org.videolan.VLC")
wait("Technical Details")
wait("VLC")
run("xdotool", "key", "Escape")
run("a5os-software", "--details=org.a5os.Software.desktop")
wait("This launcher is managed outside Flatpak. Use its original installer to update or remove it.")
run("xdotool", "key", "Escape")
run("a5os-software", "--mode=updated")
wait("Recent Flatpak Changes")
wait("org.example.Recent")
capture("history")
run("xdotool", "key", "Escape")
launcher = GioUnix.DesktopAppInfo.new("org.a5os.Software.desktop")
assert Path(launcher.get_filename()).is_relative_to(home)
launcher.launch_uris(["appstream://org.kde.krita"], None)
wait("Technical Details")
wait("Krita")
run("xdotool", "key", "Escape")
launcher.launch_uris(["flatpak+https://dl.flathub.org/repo/appstream/org.mozilla.firefox.flatpakref"], None)
wait("Technical Details")
wait("Firefox")
run("xdotool", "key", "Escape")
ref = home / "application.flatpakref"
ref.write_text("[Flatpak Ref]\nUrl=https://dl.flathub.org/repo/\nName=org.example.Sample\nBranch=stable\n")
run("a5os-software", ref)
wait("Technical Details")
wait("Pictures & Photos")
run("xdotool", "key", "Escape")
repo = home / "source.flatpakrepo"
repo.write_text("[Flatpak Repo]\nUrl=https://repo.example.invalid/apps/\nGPGKey=YWJj\nAuthenticatorName=org.example.Unwanted\n")
run("a5os-software", repo)
wait("Add a Personal Repository?")
capture("review-source")
run("xdotool", "key", "Escape")
bundle = home / "a bundle.flatpak"
bundle.touch()
run("a5os-software", bundle)
wait("Install with Flatpak?")
run("xdotool", "key", "Return")
assert not (home / "terminal").exists()
assert not any(line.startswith(("install ", "remote-add ", "uninstall ", "run ")) for line in (home / "calls").read_text().splitlines())
run("a5os-software", bundle)
wait("Install with Flatpak?")
click("Install in Terminal")
assert (home / "terminal").read_text().splitlines() == ["--hold", "--", "flatpak", "install", "--user", "--bundle", str(bundle)]
ref.write_text("[Flatpak Ref]\nUrl=https://repo.example.invalid/apps/\nName=org.example.Sample\nBranch=beta\n")
run("a5os-software", ref)
click("Install in Terminal")
assert (home / "terminal").read_text().splitlines() == ["--hold", "--", "flatpak", "install", "--user", "--from", str(ref)]
run("a5os-software", repo)
click("Add Repository")
wait("Repository added for your account.")
assert (home / "source").read_text() == "source-repo.example.invalid-ba7816bf"
assert sum(line.startswith("remote-add ") for line in (home / "calls").read_text().splitlines()) == 1
run("xdotool", "key", "ctrl+w")
print("Shell and Lumen details, history, AppStream, Flatpak references, file consent and cancellation passed.")

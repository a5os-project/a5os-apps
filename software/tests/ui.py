"""Private X11, D-Bus and service state. Use AT-SPI to find visible controls."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import time
import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib

binary, output, scheme = sys.argv[1:]
home = Path.home()
active = home / "user/appstream/flathub" / os.uname().machine / "active"
icons = active / "icons/128x128"
icons.mkdir(parents=True)
items = [("org.kde.krita", "Editor", "Graphics"), ("org.videolan.VLC", "Player", "AudioVideo"),
         ("org.mozilla.firefox", "Settings", "Network"), ("org.example.Sample", "Preview", "Graphics")]
xml = ""
for index, color in zip(("one", "two"), ("#ff9566", "#308c88")):
    sp.run(["convert", "-size", "624x330", "xc:"+color, "data/org.a5os.Editor.svg",
            "-gravity", "center", "-composite", "PNG24:" + str(home / (index + ".png"))], check=True)
shortlist = home / "data/org.a5os.Software/shortlist.json"
desktop = home / "data/applications/org.a5os.Preview.desktop"
desktop.parent.mkdir(parents=True, exist_ok=True)
desktop.write_text(f"""[Desktop Entry]
Type=Application
Name=Preview
Exec=/usr/bin/touch {home}/preview-opened
""")
for app, art, category in items:
    sp.run(["convert", "-background", "none", f"data/org.a5os.{art}.svg", icons / f"{app}.png"], check=True)
    media = ""
    if app == "org.kde.krita":
        media = """<screenshots>
        <screenshot><image type="thumbnail" width="624">https://dl.flathub.org/media/test/one.png</image></screenshot>
        <screenshot><image type="thumbnail" width="624">https://dl.flathub.org/media/test/two.png</image></screenshot>
        </screenshots><custom><value key="flathub::verification::verified">true</value></custom>
        <releases><release timestamp="1722400000"><description><p>Improved the brush tool.</p></description></release></releases>"""
    xml += f"""<component>{media}<developer><name>Example Studio</name></developer>
       <description><p>Sample description for this application.</p></description>
       <bundle>app/{app}/{os.uname().machine}/stable</bundle><project_license>MIT</project_license>
       <categories><category>{category}</category></categories></component>"""
(active / "appstream.xml").write_text(f"<components>{xml}</components>")
Atspi.init()
root = Atspi.get_desktop(0)
log = (home / "app.log").open("w")

def tool(*args):
    return sp.check_output(["xdotool", *map(str, args)], text=True, timeout=90).strip()

def start(*args):
    global window, process
    process = sp.Popen([binary, *args], stdout=log, stderr=log)
    window = tool("search", "--sync", "--onlyvisible", "--name", "^Software$").splitlines()[0]
    tool("windowfocus", window)

def key(*keys):
    tool("key", *keys)
    time.sleep(.32)

def capture(name):
    time.sleep(.35)
    sp.run(["import", "-window", "root", "-trim", "+repage", f"{output}/{name}-{scheme}.png"], check=True)

def tree(node=root):
    try:
        if node is None:
            return
        name = node.get_name()
        if name:
            yield name, node
        for index in range(node.get_child_count()):
            yield from tree(node.get_child_at_index(index))
    except GLib.Error:
        return

def find(name, last=False, prefer_button=False):
    for _ in range(45):
        nodes = [node for label, node in tree() if label == name]
        if nodes:
            if prefer_button:
                # FlowBox children and their buttons can have identical names.
                buttons = [n for n in nodes if n.get_role() in (Atspi.Role.PUSH_BUTTON, Atspi.Role.TOGGLE_BUTTON)]
                nodes = buttons or nodes
            return nodes[-1 if last else 0]
        if process.poll() is not None:
            break
        time.sleep(.11)
    raise AssertionError((name, [label for label, _ in tree()]))

def click(name, last=False):
    time.sleep(.25)
    node = find(name, last, prefer_button=True)
    bounds = node.get_extents(Atspi.CoordType.WINDOW)
    if node.get_role() in (Atspi.Role.PUSH_BUTTON, Atspi.Role.TOGGLE_BUTTON) and node.get_n_actions() and node.do_action(0):
        time.sleep(.37)
        return
    # GTK's X11 accessibility coordinates exclude the window's shadow
    # and page insets. Aim inside the padded control on the test display.
    assert bounds.width > 0 and bounds.height > 0, (name, bounds.x, bounds.y)
    tool("mousemove", "--window", window, 34 + bounds.x + bounds.width // 2, 34 + bounds.y + bounds.height // 2, "click", "1")
    time.sleep(.35)

def changed(name, exists=True):
    for _ in range(40):
        if (home / name).exists() == exists:
            return
        time.sleep(.1)
    raise AssertionError((name, (home / "calls").read_text()))

def close():
    key("ctrl+w")
    assert process.wait(timeout=20) == 0

def labs():
    setting = home / "config/org.a5os.Software/labs"
    start("--mode=labs")
    find("Turn On Labs")
    capture("labs-welcome")
    assert not (home / "release-request").exists()
    assert not (home / "soar-calls").exists()
    click("Turn On Labs")
    find("Switchblade")
    assert setting.read_text() == "enabled\n"
    capture("labs")
    click("Blood")
    find("bloodfetch")
    capture("labs-blood")
    click("Switchblade")
    find("Software sources")
    changed("release-request")
    find("Latest v1.0 · 2026-12-29")
    capture("labs-project")
    key("Escape")
    click("Rust")
    find("Zed")
    capture("labs-rust")
    (home / "labs-remote").touch()
    key("ctrl+f")
    tool("type", "zed")
    find("A5OS Labs")
    key("Return")
    find("Signed Flatpak · Sandboxed")
    find("Flatpak · Sandboxed")
    capture("labs-sources")
    click("Details")
    find("Technical Details")
    find("All Users")
    time.sleep(.45)
    click("Install")
    find("Install Zed?")
    key("Escape")
    assert not any(line.startswith("install --system") for line in (home / "calls").read_text().splitlines())
    key("ctrl+5")
    key("ctrl+f")
    tool("type", "Yazi")
    find("A5OS Labs")
    key("Return")
    find("Checksum only · No sandbox")
    find("Install")
    capture("labs-soar")
    click("Install")
    find("Install Yazi?")
    key("Return")
    assert not (home / "soar-installed").exists()
    click("Install")
    (home / "soar-new").touch()
    click("Install", last=True)
    find("Couldn’t Complete the Change")
    assert not (home / "soar-installed").exists()
    key("Escape")
    (home / "soar-new").unlink()
    key("ctrl+r")
    find("Install")
    if scheme == "light":
        (home / "soar-slow").touch()
        click("Install")
        click("Install", last=True)
        find("Installing Yazi…")
        key("ctrl+5")
        click("Cancel")
        find("Change cancelled")
        assert not (home / "soar-installed").exists()
        (home / "soar-slow").unlink()
        key("ctrl+f")
        tool("type", "Yazi")
        find("A5OS Labs")
        key("Return")
    click("Install")
    click("Install", last=True)
    changed("soar-installed")
    find("Remove")
    key("ctrl+2")
    find("Portable apps and tools")
    click("Remove")
    click("Remove", last=True)
    changed("soar-installed", False)
    # The CLI exits before Software verifies removal. Closing while that
    # check is still running is intentionally blocked.
    for _ in range(90):
        if "Portable apps and tools" not in dict(tree()):
            break
        time.sleep(.1)
    else:
        raise AssertionError("The removed Soar package is still listed")
    close()
    start("--mode=labs")
    find("Switchblade")
    (home / "no-github").touch()
    key("ctrl+f")
    tool("type", "bloodfetch")
    find("A5OS Labs")
    key("Return")
    find("Couldn’t check the latest release. GitHub may be offline or limiting requests.")
    (home / "no-github").unlink()
    key("ctrl+r")
    find("Latest v1.0 · 2026-12-29")
    if os.uname().machine in ("x86_64", "aarch64"):
        find("Pinned checksum · No sandbox")
        click("Install")
        find("Install bloodfetch?")
        key("Escape")
        assert not (home / "download-request").exists()
        click("Install")
        click("Install", last=True)
        changed("download-request")
        find("Couldn’t Complete the Change")
        assert not (home / ".local/bin/bloodfetch").is_symlink()
        key("Escape")
    tool("windowsize", "--sync", window, "360", "480")
    capture("labs-compact-project")
    key("ctrl+5")
    find("Switchblade")
    capture("labs-compact")
    click("Turn Off Labs")
    find("Turn On Labs")
    assert setting.read_text() == "disabled\n"
    capture("labs-compact-welcome")
    close()
    start("--mode=labs")
    find("Turn On Labs")
    close()

def standard():
    (home / "missing").touch()
    start()
    find("Get Apps from Flathub")
    click("Add Flathub")
    find("Add Flathub?")
    key("Escape")
    assert "remote-add" not in (home / "calls").read_text()
    (home / "offline").touch()
    click("Add Flathub")
    click("Add Flathub", last=True)
    changed("missing", False)
    find("Can’t Load Flathub")
    capture("offline")
    key("ctrl+f")
    tool("type", "crop")
    find("On This Computer")
    click("Open")
    changed("preview-opened")
    key("Escape")
    (home / "offline").unlink()
    key("ctrl+r", "ctrl+r")
    find("Design a poster")
    capture("explore")
    assert not (home / "requested-one.png").exists()
    click("Design a poster")
    find("Paint the artwork")
    click("Save All to Shortlist")
    find("View Shortlist")
    assert json.loads(shortlist.read_text()) == ["org.kde.krita"]
    click("View Shortlist")
    find("License")
    capture("compare")
    key("ctrl+1")
    click("Graphics")
    find("2")
    key("ctrl+f")
    tool("type", "VLC")
    find("VLC")
    key("Escape")
    click("All Apps")
    key("ctrl+f")
    tool("type", "--delay", "10", "misspelled")
    find("No Apps Found")
    key("ctrl+a")
    tool("type", "--delay", "5", "krita")
    find("Search Results")
    key("Return")
    find("Technical Details")
    changed("requested-one.png")
    click("Next Screenshot")
    changed("requested-two.png")
    capture("detail")
    tool("mousemove", "--window", window, 470, 450)
    click("Requested Access")
    grants = "Connect to the network\nShare memory with other apps\nRead your Pictures folder"
    find(grants)
    tool("click", "--repeat", 10, "5")
    capture("permissions")
    tool("click", "--repeat", 12, "4")
    click("Install")
    find("Install Krita?")
    find(grants, last=True)
    capture("confirm")
    key("Escape")
    assert "install --" not in (home / "calls").read_text()
    (home / "slow").touch()
    click("Install")
    click("Install", last=True)
    find("Installing Krita…")
    click("Installed")
    find("All Users")
    key("ctrl+f")
    tool("type", "krita")
    find("Search Results")
    key("Return")
    find("Change in progress")
    capture("progress")
    click("Cancel")
    find("Install")
    (home / "slow").unlink()
    assert not (home / "installed").exists()
    (home / "deny").touch()
    click("Install")
    click("Install", last=True)
    find("Couldn’t Complete the Change")
    capture("denied")
    key("Escape")
    (home / "deny").unlink()
    key("ctrl+1")
    click("Design a poster")
    find("12 MB download")
    click("View Krita")
    click("Install")
    click("Install", last=True)
    changed("installed")
    find("Open")
    key("Escape")
    find("Paint the artwork")
    click("Open")
    changed("opened")
    key("Escape")
    key("ctrl+2")
    find("Just You")
    capture("installed")
    close()
    start("--mode=shortlist")
    find("License")
    click("Remove Krita from Shortlist")
    find("Your Shortlist")
    assert json.loads(shortlist.read_text()) == []
    key("ctrl+1")
    click("Design a poster")
    find("Open")
    click("View Krita")
    click("Remove")
    find("Remove Krita?")
    key("Return")
    assert (home / "installed").exists()
    click("Remove")
    click("Remove", last=True)
    changed("installed", False)
    find("Install")
    key("Escape")
    find("12 MB download")
    key("ctrl+3")
    find("All Users")
    capture("updates")
    click("Firefox")
    click("Update")
    find(grants)
    click("Update", last=True)
    changed("updated")
    find("Open")
    time.sleep(.5)
    key("Escape")
    find("Apps Are Up to Date")
    capture("current")
    if scheme == "light":
        (home / "batch").touch()
        (home / "updated").unlink()
        key("ctrl+r")
        find("Update All")
        (home / "check-failed").touch()
        key("ctrl+r")
        find("Update check unavailable")
        find("Firefox")
        (home / "check-failed").unlink()
        key("ctrl+r")
        click("Update All")
        find("Update 2 apps?")
        key("Return")
        assert not (home / "updated").exists()
        click("Update All")
        click("Update All", last=True)
        changed("updated")
        changed("second")
        find("Apps Are Up to Date")
    sp.run([binary, "--search=VLC"], check=True)
    find("Search Results")
    key("Return")
    find("Technical Details")
    tool("windowsize", "--sync", window, "360", "480")
    assert "WIDTH=360" in tool("getwindowgeometry", "--shell", window)
    capture("narrow-detail")
    key("Escape")
    key("ctrl+1")
    capture("narrow")
    # Xvfb keycode 75 is F9. The name resolves to Alt+F9 in some XKB maps.
    key("75")
    find("Graphics")
    capture("sidebar")
    key("75")
    close()
    if scheme == "light":
        os.environ["ADW_DEBUG_HIGH_CONTRAST"] = "1"
        start()
        find("Design a poster")
        capture("high-contrast")
        close()
        os.environ.pop("ADW_DEBUG_HIGH_CONTRAST")
try:
    if os.environ.get("LABS_ONLY") != "1":
        standard()
    labs()
except BaseException:
    capture("failed")
    print((home / "calls").read_text() if (home / "calls").exists() else "No calls")
    if process.poll() is None:
        process.terminate()
    raise

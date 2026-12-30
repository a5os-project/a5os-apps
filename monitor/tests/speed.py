"""Measure visible idle cost and shortcut/keystroke to rendered results on Xvfb."""
import ctypes as c
import os
from pathlib import Path
from statistics import median
import subprocess
from time import clock_gettime, monotonic, sleep

if (os.getenv("A5OS_LAUNCH_TEST") != "private"
        or os.environ["DBUS_SESSION_BUS_ADDRESS"] != os.environ["DBUS_SYSTEM_BUS_ADDRESS"]):
    raise SystemExit("Run through speed.sh")


def idle(pid, page="performance", seconds=20):
    # The process CPU clock includes worker threads without rounding to scheduler ticks.
    clock = c.c_int()
    if c.CDLL(None).clock_getcpuclockid(pid, c.byref(clock)):
        raise RuntimeError("Cannot read monitor CPU clock")
    start = monotonic()
    cpu = clock_gettime(clock.value)
    sleep(seconds)
    usage = (clock_gettime(clock.value) - cpu) * 100 / (monotonic() - start)
    rollup = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
    pss = next(int(line.split()[1]) for line in rollup if line.startswith("Pss:"))
    print(f"{page}_{seconds}s_cpu_pct={usage:.3f} pss_mib={pss / 1024:.2f}", flush=True)


def interaction(wid):
    # Load GTK 3 in the observer only after the PSS sample. Never save table pixels.
    import gi
    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk, GdkX11
    window = GdkX11.X11Window.foreign_new_for_display(Gdk.Display.get_default(), wid)
    width, height = window.get_width(), window.get_height()

    def pixels(y):
        return Gdk.pixbuf_get_from_window(window, width // 3, y, width // 3, 60).get_pixels()

    # xdotool's library avoids process creation and the default 12 ms key delay.
    xdo = c.CDLL("libxdo.so.3")
    xdo.xdo_new.restype = c.c_void_p
    xdo.xdo_send_keysequence_window.argtypes = [c.c_void_p, c.c_ulong, c.c_char_p, c.c_uint]
    xdo.xdo_free.argtypes = [c.c_void_p]
    handle = xdo.xdo_new(None)
    if not handle:
        raise RuntimeError("Cannot connect to the test display")

    def key(sequence):
        if xdo.xdo_send_keysequence_window(handle, 0, sequence.encode(), 0):
            raise RuntimeError(f"Failed to send {sequence}")

    key("ctrl+p")
    sleep(.4)
    # Work backwards from the settled rows to exclude the intermediate loading view.
    start = monotonic()
    key("ctrl+f")
    frames = []
    while monotonic() - start < 1.6:
        digest = hash(pixels(height // 3))
        frames.append((digest, monotonic() - start))
        sleep(.001)
    final = frames[-1][0]
    elapsed = next(t for frame, t in frames if frame == final)
    print(f"paused_ctrl_f_rows_ms={1000 * elapsed:.2f}")

    # This process is the fixture. Alternate between one result and none.
    for char in fixture:
        key(char)
    sleep(.4)
    if hash(pixels(height // 3)) == final:
        raise RuntimeError("Could not distinguish loaded rows from a filtered table")
    row_y = height // 5
    match = pixels(row_y)
    key("x")
    sleep(.4)
    empty = pixels(row_y)
    if match == empty:
        raise RuntimeError("Search did not change the first row")
    timings = {"BackSpace": [], "x": []}
    for _ in range(7):
        for sequence, expected in (("BackSpace", match), ("x", empty)):
            sleep(.12)
            if pixels(row_y) == expected:
                raise RuntimeError("Result did not alternate")
            start = monotonic()
            key(sequence)
            while pixels(row_y) != expected:
                if monotonic() - start > 2:
                    raise RuntimeError("Timed out waiting for filtered rows")
                sleep(.001)
            timings[sequence].append(round(1000 * (monotonic() - start), 2))
    for sequence, times in timings.items():
        print(f"search_{sequence}_ms={times} median_ms={median(times)}")
    if os.getenv("MONITOR_EXTENDED") == "1":
        key("Escape")
        key("ctrl+p")
        sleep(2)
        idle(app.pid, "processes", 10)
        key("ctrl+6")  # Details lists individual tasks, even for grouped applications.
        sleep(.45)
        key("ctrl+f")
        for char in fixture:
            key(char)
        sleep(.6)
        # Match the probe’s unique name. Open its read-only Threads tab.
        before = pixels(height // 3)
        subprocess.run(["xdotool", "mousemove", "--window", str(wid), "970", "166", "click", "1",
                        "mousemove", "1200", "800"], check=True)
        sleep(1)
        if pixels(height // 3) == before:
            raise RuntimeError("Thread inspector did not open")
        idle(app.pid, "threads", 10)
        key("Escape")
        sleep(.4)
    key("ctrl+w")
    xdo.xdo_free(handle)


fixture = f"a5speed{os.getpid()}"
Path("/proc/self/comm").write_text(fixture)
with subprocess.Popen(["usr/bin/a5os-monitor"]) as app:
    try:
        wid = subprocess.check_output(
            ["xdotool", "search", "--sync", "--onlyvisible", "--name", "^System Monitor$"],
            timeout=8, text=True).splitlines()[0]
        subprocess.run(["xdotool", "windowfocus", wid, "mousemove", "1200", "800"], check=True)
        sleep(2)
        idle(app.pid)
        interaction(int(wid))
        if app.wait(timeout=5):
            raise RuntimeError("Monitor failed to close cleanly")
    finally:
        if app.poll() is None:
            app.kill()

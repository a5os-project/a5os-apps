"""Exercise the release CLI in a private terminal with a disposable child."""
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import sys
import tempfile
import termios
import time

binary = str(Path(sys.argv[1]).absolute())


def session(home, pid, stop=False):
    master, slave = pty.openpty()
    original = termios.tcgetattr(slave)
    termios.tcsetwinsize(slave, (24, 80))
    env = dict(HOME=home, TERM="xterm-256color", LANG="C.UTF-8", PATH="/usr/bin:/bin")
    proc = subprocess.Popen([binary, "-u", "250", "--filter", str(pid)],
                            stdin=slave, stdout=slave, stderr=slave, env=env)

    def expect(pattern, keys=b""):
        if keys:
            os.write(master, keys)
        end = time.monotonic() + 4
        data = bytearray()
        while pattern.encode() not in data:
            if not select.select([master], [], [], max(0, end-time.monotonic()))[0]:
                raise AssertionError(f"Missing {pattern!r} in terminal output")
            data.extend(os.read(master, 65536))
        return data

    def resize(rows, cols):
        termios.tcsetwinsize(slave, (rows, cols))
        proc.send_signal(signal.SIGWINCH)

    try:
        assert b"\x1b[?1049h" in expect("sleep")
        maps = Path(f"/proc/{proc.pid}/maps").read_text()
        assert not any(lib in maps for lib in ("/libgtk-", "/libglib-", "/libgio-", "/libadwaita-"))
        if stop:
            proc.terminate()
        else:
            expect("RSS ↓", b"m")
            expect("PID ↑", b"i")
            expect("CPU ↓", b"c")
            expect("Sleeping", b"\r")
            expect("Processes", b"\x1b")
            expect("Paused", b"p")
            time.sleep(.15)
            def reads():
                return Path(f"/proc/{proc.pid}/io").read_text().split("syscr: ")[1].split()[0]
            before = reads()
            time.sleep(.65)
            assert before == reads(), "paused monitor kept sampling"
            expect("Live", b"p")
            expect("No matches", b"/no-such-a5top-process")
            expect("Processes  1 ", b"\x1b")
            resize(8, 33)
            expect("Resize")
            resize(12, 45)
            expect("sleep")
            resize(24, 100)
            expect("sleep")
            if os.getuid() != 0:
                expect(f"End PID {pid} ", b"e")
                expect("q quit", b"n")
                assert fixture.poll() is None
                expect(f"End PID {pid} ", b"e")
                expect("Quit requested", b"y")
                assert fixture.wait(timeout=2) == -signal.SIGTERM
            os.write(master, b"q")
        assert proc.wait(timeout=3) == 0
        assert termios.tcgetattr(slave) == original
        expect("\x1b[?1049l")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        os.close(slave)
        os.close(master)


with tempfile.TemporaryDirectory() as home, subprocess.Popen(["sleep", "60"]) as fixture:
    try:
        for args in ([], ["--once"]):
            snapshot = subprocess.check_output([binary, *args, "-f", str(fixture.pid)], timeout=4)
            assert b"\x1b" not in snapshot and b"Snapshot" in snapshot
            assert b"Processes  1 " in snapshot and b"sleep" in snapshot
        assert subprocess.run([binary, "-u", "0"], capture_output=True).returncode != 0
        session(home, fixture.pid, stop=True)
        session(home, fixture.pid)
    finally:
        if fixture.poll() is None:
            fixture.terminate()
print("a5top snapshot, process controls, threads, pause, resize and terminal restoration passed")

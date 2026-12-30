"""Measure one or more a5top builds in private Linux pseudoterminals."""
from contextlib import contextmanager, ExitStack
import os
from pathlib import Path
import pty
import select
from statistics import median
import subprocess
import sys
import tempfile
import termios
import time


@contextmanager
def launch(binary, args, home):
    master, slave = pty.openpty()
    termios.tcsetwinsize(slave, (24, 80))
    env = dict(HOME=home, LANG="C.UTF-8", TERM="xterm-256color", PATH="/usr/bin:/bin")
    proc = None
    try:
        start = time.monotonic_ns()
        proc = subprocess.Popen([binary, *args], stdin=slave, stdout=slave, stderr=slave, env=env)
        data = bytearray()
        deadline = time.monotonic() + 5
        # The footer is the last line of the first frame. Never log process names.
        while b"q quit" not in data:
            if not select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
                raise TimeoutError("No complete a5top frame")
            data.extend(os.read(master, 65536))
        yield (time.monotonic_ns() - start) / 1e6, Path(f"/proc/{proc.pid}"), master
        os.write(master, b"q")
        assert proc.wait(timeout=3) == 0
    finally:
        if proc and proc.poll() is None:
            proc.kill()
            proc.wait()
        os.close(slave)
        os.close(master)


def cpu_ns(proc):
    return sum(int(p.read_text().split()[0]) for p in proc.glob("task/*/schedstat"))


def measure(binaries, args, home):
    times = {b: [] for b in binaries}
    for i in range(25):
        for binary in binaries if i % 2 == 0 else reversed(binaries):
            with launch(binary, args, home) as (ms, _, _):
                times[binary].append(ms)
    with ExitStack() as stack:
        live = [stack.enter_context(launch(b, args, home)) for b in binaries]
        time.sleep(1.7)
        baseline = [cpu_ns(proc) for _, proc, _ in live]
        start = time.monotonic_ns()
        while time.monotonic_ns() - start < 10_000_000_000:
            for fd in select.select([fd for _, _, fd in live], [], [], .1)[0]:
                os.read(fd, 65536)
        for binary, (_, proc, _), previous in zip(binaries, live, baseline):
            pct = 100 * (cpu_ns(proc) - previous) / (time.monotonic_ns() - start)
            memory = [line.split() for line in (proc / "smaps_rollup").read_text().splitlines()]
            values = dict((line[0], line[1]) for line in memory if line[0] in ("Rss:", "Pss:"))
            first, *warm = times[binary]
            print(f"{binary}  first {first:.2f} ms  warm median {median(warm):.2f} ms  "
                  f"p95 {sorted(warm)[-2]:.2f} ms  CPU {pct:.3f}%  "
                  f"RSS {values['Rss:']} KiB  PSS {values['Pss:']} KiB")


if len(sys.argv) < 2:
    sys.exit("Usage: python3 -I top-speed.py BINARY [BINARY ...]")
with tempfile.TemporaryDirectory() as home:
    print("80×24 terminal, 1 s refresh, 24 warm launches, 10 s CPU window")
    for args in ([], ["-f", str(os.getpid())]):
        print("Exact PID" if args else "All processes")
        measure(sys.argv[1:], args, home)

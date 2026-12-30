//! Runs one decoder on one open file and nothing else. The file can come from
//! anywhere, and a flaw in a decoder must not reach the person's files.
//!
//! The root starts empty. There is no home, network, session bus, `/proc` or
//! place to write. The decoder sees the system's programs, one read-only file
//! and its own output. It starts no other program. If any part of this cannot
//! be set up, Bubblewrap does not start the decoder.
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Where the decoder finds its file.
pub const INPUT: &str = "/input";
const SECONDS: &str = "30";

const ISOLATION: &[&str] = &[
    "--unshare-user",
    "--disable-userns",
    "--unshare-pid",
    "--unshare-ipc",
    "--unshare-uts",
    "--unshare-cgroup",
    "--unshare-net",
    "--die-with-parent",
    "--new-session",
    "--cap-drop",
    "ALL",
    "--clearenv",
];
/// The parts of `/etc` and `/var` that fonts, the loader and ImageMagick read.
/// A computer can lack any of them.
const SYSTEM: &[&str] = &[
    "/etc/alternatives",
    "/etc/fonts",
    "/etc/ImageMagick-7",
    "/etc/ld.so.cache",
    "/var/cache/fontconfig",
];
/// Memory for one process, and there is only one. Threads count as processes.
const LIMITS: &[&str] = &[
    "prlimit",
    "--as=1610612736",
    "--nproc=16",
    "--nofile=64",
    "--fsize=0",
    "--",
];

/// The command for a decoder, ready for its own arguments. Without a file, the
/// decoder reads standard input.
pub fn command(name: &str, file: Option<File>) -> io::Result<Command> {
    limited(name, file, SECONDS)
}

fn limited(name: &str, file: Option<File>, seconds: &str) -> io::Result<Command> {
    let filter = filter()?;
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["-k", "2", seconds, "/usr/bin/bwrap"]);
    command.args(ISOLATION);
    for (name, value) in [
        ("PATH", "/usr/bin"),
        ("LC_ALL", "C"),
        ("OMP_THREAD_LIMIT", "2"),
    ] {
        command.args(["--setenv", name, value]);
    }
    command.args(["--ro-bind", "/usr", "/usr"]);
    for name in ["bin", "lib", "lib64"] {
        let link = Path::new("/").join(name);
        if let Ok(target) = std::fs::read_link(&link) {
            command.arg("--symlink").arg(target).arg(link);
        }
    }
    for path in SYSTEM {
        command.args(["--ro-bind-try", path, path]);
    }
    command.args(["--dev-bind", "/dev/null", "/dev/null"]);
    if let Some(file) = file {
        // The open file itself, whatever its path leads to by now.
        command.args(["--ro-bind-fd", "0", INPUT]).stdin(file);
    }
    command.args(["--remount-ro", "/", "--chdir", "/"]);
    command.args(["--seccomp", &filter.as_raw_fd().to_string(), "--"]);
    command.args(LIMITS).arg(name);
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: both are plain system calls, which may run between fork and exec.
    // The closure owns the filter, so the descriptor stays open until then.
    unsafe {
        command.pre_exec(move || {
            let kept = libc::fcntl(filter.as_raw_fd(), libc::F_SETFD, 0);
            // The host's crash handler would read a crashed decoder's memory, outside.
            // The kernel leaves it out only if this limit is exactly 1. With 0 it starts a
            // handler behind a pipe, such as systemd-coredump. An account whose highest
            // limit is 0 cannot have 1, and can still open its files.
            let limit = libc::rlimit {
                rlim_cur: 1,
                rlim_max: 1,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &limit);
            // Closing the window or cancelling a call ends the decoder too.
            let ends = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            if kept < 0 || ends < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(command)
}

/// Tells a damaged file from a computer where no sandbox can start.
pub fn works() -> bool {
    command("true", None)
        .and_then(|mut command| command.stdin(Stdio::null()).status())
        .is_ok_and(|status| status.success())
}

#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7;

/// These pass a filter by, or hide their flags from it. glibc then uses `clone`.
const MISSING: &[i64] = &[
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    libc::SYS_clone3,
];
const REFUSED: &[i64] = &[
    libc::SYS_socket,
    libc::SYS_socketpair,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_mount,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_userfaultfd,
    libc::SYS_pidfd_getfd,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_fork,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_vfork,
];

const LOAD: u16 = 0x20;
const EQUAL: u16 = 0x15;
const AT_LEAST: u16 = 0x35;
const HAS_BIT: u16 = 0x45;
const RETURN: u16 = 0x06;
const ALLOW: u32 = 0x7fff_0000;
const KILL: u32 = 0x8000_0000;
const ERRNO: u32 = 0x0005_0000;

/// Like the filter of a sandboxed workspace, without sockets and new processes.
fn program() -> Vec<(u16, u8, u8, u32)> {
    let mut code = vec![
        (LOAD, 0, 0, 4),
        (EQUAL, 1, 0, ARCH),
        (RETURN, 0, 0, KILL),
        (LOAD, 0, 0, 0),
        (AT_LEAST, 0, 1, 0x4000_0000),
        (RETURN, 0, 0, ERRNO | libc::ENOSYS as u32),
    ];
    for (calls, error) in [(MISSING, libc::ENOSYS), (REFUSED, libc::EPERM)] {
        for call in calls {
            code.push((EQUAL, 0, 1, *call as u32));
            code.push((RETURN, 0, 0, ERRNO | error as u32));
        }
    }
    // Nothing may change the core limit, not even to 0. Asking for it seems to work,
    // like in a sandboxed workspace. The second call also reads limits.
    code.extend([
        (EQUAL, 0, 4, libc::SYS_setrlimit as u32),
        (LOAD, 0, 0, 16),
        (EQUAL, 0, 1, libc::RLIMIT_CORE),
        (RETURN, 0, 0, ERRNO),
        (RETURN, 0, 0, ALLOW),
        (EQUAL, 0, 8, libc::SYS_prlimit64 as u32),
        (LOAD, 0, 0, 24),
        (EQUAL, 0, 5, libc::RLIMIT_CORE),
        (LOAD, 0, 0, 32),
        (EQUAL, 0, 2, 0),
        (LOAD, 0, 0, 36),
        (EQUAL, 1, 0, 0),
        (RETURN, 0, 0, ERRNO),
        (RETURN, 0, 0, ALLOW),
    ]);
    code.extend([
        (EQUAL, 1, 0, libc::SYS_clone as u32),
        (RETURN, 0, 0, ALLOW),
        // A thread shares the memory limit. A process would get its own.
        (LOAD, 0, 0, 16),
        (HAS_BIT, 0, 1, libc::CLONE_THREAD as u32),
        (RETURN, 0, 0, ALLOW),
        (RETURN, 0, 0, ERRNO | libc::EPERM as u32),
    ]);
    code
}

/// The program is far smaller than a pipe's buffer, so nothing has to read it yet.
fn filter() -> io::Result<OwnedFd> {
    let (reader, mut writer) = io::pipe()?;
    for (code, yes, no, value) in program() {
        let [a, b] = code.to_ne_bytes();
        let [c, d, e, f] = value.to_ne_bytes();
        writer.write_all(&[a, b, yes, no, c, d, e, f])?;
    }
    Ok(reader.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    /// Tries what a decoder under someone else's control would try.
    const PROBE: &str = r#"
import ctypes, mmap, os, resource, socket, sys, threading
home, port, bus = sys.argv[1], int(sys.argv[2]), sys.argv[3]
def tcp():
    socket.create_connection(("127.0.0.1", port), 2)
def unix():
    socket.socket(socket.AF_UNIX).connect(bus)
def core():
    # The crash handler runs for every limit except 1.
    for limit in ((0, 0), (0, 1), (2, 2)):
        try:
            resource.setrlimit(resource.RLIMIT_CORE, limit)
        except (OSError, ValueError):
            pass
    if resource.getrlimit(resource.RLIMIT_CORE) == (1, 1):
        raise OSError
def syscall(number, *args):
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.syscall(number, *args) < 0:
        raise OSError(ctypes.get_errno(), "refused")
tries = {
    "home": lambda: os.listdir(home), "root": lambda: os.listdir("/home"), "run": lambda: os.listdir("/run"),
    "proc": lambda: os.listdir("/proc"), "etc": lambda: open("/etc/passwd"), "network": tcp, "bus": unix,
    "fork": os.fork, "spawn": lambda: os.posix_spawn("/usr/bin/true", ["true"], {}), "namespace": lambda: syscall(272, 0x10000000),
    "tmp": lambda: open("/tmp/x", "w"), "root write": lambda: open("/x", "w"), "input": lambda: open("/input", "a"),
    "memory": lambda: mmap.mmap(-1, 2 << 30), "environment": lambda: os.environ["CANARY"], "core": core,
}
for name, attempt in tries.items():
    try:
        attempt()
    except (OSError, MemoryError, KeyError):
        continue
    print("REACHED", name)
thread = threading.Thread(target=print, args=["a thread runs"]); thread.start(); thread.join()
print("input:", open("/input").read())
print("others:", sorted(set(os.listdir("/")) - {"bin", "lib", "lib64", "usr", "etc", "var", "dev", "input"}), os.listdir("/dev"))
"#;

    fn scratch(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("a5os-decoder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_decoder_reaches_only_its_file() {
        let dir = scratch("reach");
        std::fs::write(dir.join("page"), "words").unwrap();
        std::fs::write(dir.join("secret"), "private").unwrap();
        let _bus = UnixListener::bind(dir.join("bus")).unwrap();
        let web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        web.set_nonblocking(true).unwrap();
        let port = web.local_addr().unwrap().port().to_string();
        // Outside, the same program reaches all of this. Otherwise it proves nothing.
        let run = |mut command: Command| {
            let output = command
                .args(["-I", "-c", PROBE])
                .args([dir.as_os_str(), port.as_ref(), dir.join("bus").as_os_str()])
                .env("CANARY", "1")
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let outside = run(Command::new("/usr/bin/python3"));
        for name in [
            "home",
            "proc",
            "etc",
            "network",
            "bus",
            "fork",
            "spawn",
            "memory",
            "environment",
            "core",
        ] {
            assert!(
                outside.contains(&format!("REACHED {name}\n")),
                "{name}: {outside}"
            );
        }
        while web.accept().is_ok() {}
        let file = File::open(dir.join("page")).unwrap();
        let inside = run(command("python3", Some(file)).unwrap());
        let expected = "a thread runs\ninput: words\nothers: [] ['null']\n";
        assert_eq!(inside, expected);
        assert!(web.accept().is_err(), "a connection left the sandbox");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Crashes programs for real, so only in the disposable machine of tests/agents-vm.
    #[test]
    fn a_crashed_decoder_reaches_no_crash_handler() {
        let pattern = std::fs::read_to_string("/proc/sys/kernel/core_pattern").unwrap();
        if !Path::new("/etc/a5os-agents-test").exists() || !pattern.contains("systemd-coredump") {
            eprintln!("Skipped. This needs the disposable machine.");
            return;
        }
        const CRASH: &str = "import ctypes, resource\n\
            for limit in ((0, 1), (0, 0)):\n\
            \x20try: resource.setrlimit(resource.RLIMIT_CORE, limit)\n\
            \x20except (OSError, ValueError): pass\n\
            ctypes.string_at(0)";
        let start = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let mut inside = command("python3", None).unwrap();
        let inside = inside.args(["-I", "-c", CRASH]).stdin(Stdio::null());
        // Bubblewrap reports the signal as 128 + 11.
        assert_eq!(inside.status().unwrap().code(), Some(139));
        let mut outside = Command::new("/usr/bin/python3")
            .args(["-I", "-c", CRASH])
            .spawn()
            .unwrap();
        outside.wait().unwrap();
        let noted = || {
            let output = Command::new("/usr/bin/journalctl")
                .args(["--quiet", "--output=cat", "--output-fields=COREDUMP_PID"])
                .arg(format!("--since=@{}", start.as_secs()))
                .arg("MESSAGE_ID=fc2e22bc6ee647b6b90729ab34a250b1")
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };
        let expected = format!("{}\n", outside.id());
        for _ in 0..200 {
            if !noted().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(noted(), expected, "only the program outside is recorded");
    }

    #[test]
    fn a_decoder_is_stopped_in_time_with_its_parent() {
        let began = Instant::now();
        let status = limited("sleep", None, "1")
            .and_then(|mut command| command.arg("60").stdin(Stdio::null()).status())
            .unwrap();
        assert!(!status.success() && began.elapsed() < Duration::from_secs(8));
        // The thread that started it is gone, as after a crash.
        let sleep = std::thread::spawn(|| {
            let mut sleep = command("sleep", None).unwrap();
            sleep.arg("60").stdin(Stdio::null()).spawn().unwrap()
        });
        let began = Instant::now();
        assert!(!sleep.join().unwrap().wait().unwrap().success());
        assert!(began.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn nothing_runs_without_the_sandbox() {
        assert!(works());
        // A sandbox may not hold another one, so Bubblewrap cannot start here.
        let mut nested = command("bwrap", None).unwrap();
        nested.args(["--ro-bind", "/", "/", "echo", "ran"]);
        let output = nested.stdin(Stdio::null()).output().unwrap();
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(
            !command("no-such-decoder", None)
                .unwrap()
                .status()
                .unwrap()
                .success()
        );
    }

    /// Interprets the program, so a wrong jump is caught without loading it.
    fn verdict(arch: u32, call: i64, first: u32) -> u32 {
        let code = program();
        let (mut at, mut value) = (0, 0);
        loop {
            let (op, yes, no, k) = code[at];
            at += 1;
            match op {
                LOAD => value = [call as u32, arch, 0, 0, first][k as usize / 4],
                EQUAL => at += usize::from(if value == k { yes } else { no }),
                AT_LEAST => at += usize::from(if value >= k { yes } else { no }),
                HAS_BIT => at += usize::from(if value & k != 0 { yes } else { no }),
                _ => return k,
            }
        }
    }

    #[test]
    fn the_filter_refuses_sockets_and_processes() {
        let deny = |e: i32| ERRNO | e as u32;
        assert_eq!(verdict(ARCH, libc::SYS_read, 0), ALLOW);
        assert_eq!(verdict(0x4000_0003, libc::SYS_read, 0), KILL);
        assert_eq!(
            verdict(ARCH, libc::SYS_read | 0x4000_0000, 0),
            deny(libc::ENOSYS)
        );
        for (calls, error) in [(MISSING, libc::ENOSYS), (REFUSED, libc::EPERM)] {
            for call in calls {
                assert_eq!(verdict(ARCH, *call, 0), deny(error), "{call}");
            }
        }
        let thread = libc::CLONE_THREAD as u32 | libc::CLONE_VM as u32;
        assert_eq!(verdict(ARCH, libc::SYS_clone, thread), ALLOW);
        assert_eq!(
            verdict(ARCH, libc::SYS_clone, libc::SIGCHLD as u32),
            deny(libc::EPERM)
        );
    }
}

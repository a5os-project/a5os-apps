mod application;
mod network;
pub use network::TrafficSource;
pub type Connect = fn() -> Option<Box<dyn TrafficSource>>;

use std::{
    borrow::Cow,
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::Path,
    time::Instant,
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct OwnerName {
    pub uid: u32,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub owner: OwnerName,
    pub pid: u32,
    pub start: u64,
}

impl Target {
    /// Revalidate the snapshot before offering controls. Signaling additionally
    /// pins the process and verifies all four credentials.
    pub fn is_current(&self) -> bool {
        read(&Path::new("/proc").join(self.pid.to_string()), 1).is_some_and(|p| p.target == *self)
    }

    pub fn allowed(&self) -> bool {
        // SAFETY: getuid takes no arguments and cannot fail.
        let uid = unsafe { libc::getuid() };
        uid != 0 && uid == self.owner.uid && self.pid > 1 && self.pid != std::process::id()
    }
}

pub struct Process {
    pub target: Target,
    pub parent: u32,
    cgroup: String,
    disk: Counters,
    ticks: u64,
    state: char,
    rss: u64,
}

fn stat(text: &str, uid: u32, page_size: u64) -> Option<Process> {
    // The comm field may itself contain spaces, newlines and parentheses.
    let (pid, rest) = text.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(')')?;
    let mut fields = rest.split_ascii_whitespace();
    let state = fields.next()?.chars().next()?;
    let parent = fields.next()?.parse().ok()?;
    let user: u64 = fields.nth(9)?.parse().ok()?; // field 14
    let system = fields.next()?.parse().ok()?;
    let start = fields.nth(6)?.parse().ok()?; // field 22
    let pages: u64 = fields.nth(1)?.parse().ok()?;
    Some(Process {
        target: Target {
            owner: OwnerName {
                uid,
                name: if name.contains(char::is_control) {
                    name.replace(char::is_control, " ")
                } else {
                    name.to_owned()
                },
            },
            pid: pid.parse().ok()?,
            start,
        },
        parent,
        cgroup: String::new(),
        disk: Counters::default(),
        ticks: user.checked_add(system)?,
        state,
        rss: pages.checked_mul(page_size)?,
    })
}

pub fn read(path: &Path, page_size: u64) -> Option<Process> {
    read_stat(&path.join("stat"), page_size, &mut [0; 4096])
}

fn read_stat(path: &Path, page_size: u64, buf: &mut [u8]) -> Option<Process> {
    let mut file = File::open(path).ok()?;
    let uid = file.metadata().ok()?.uid();
    // Linux emits one short record. Only fields through 24 are needed, and
    // stat rejects an incomplete prefix. Keep the UID tied to the same fd.
    let len = file.read(buf).ok()?;
    stat(&String::from_utf8_lossy(&buf[..len]), uid, page_size)
}

// procfs reports zero file sizes. Read the usual single record directly
// into the caller's scratch space, with a fallback for long cgroup paths.
fn record<'a>(
    path: &Path,
    buf: &'a mut [u8],
    complete: impl FnOnce(&[u8]) -> bool,
) -> Option<Cow<'a, str>> {
    let mut file = File::open(path).ok()?;
    let len = file.read(buf).ok()?;
    let data = &buf[..len];
    if len < buf.len() && data.ends_with(b"\n") && complete(data) {
        return std::str::from_utf8(data).ok().map(Cow::Borrowed);
    }
    let mut bytes = data.to_owned();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok().map(Cow::Owned)
}

#[derive(Default)]
pub struct Threads {
    previous: HashMap<(u32, u64), u64>,
    last: Option<std::time::Instant>,
}

impl Threads {
    pub fn sample(&mut self, process: &Target) -> io::Result<Vec<[String; 4]>> {
        self.read_tasks(&Path::new("/proc").join(process.pid.to_string()), process)
    }

    fn read_tasks(&mut self, root: &Path, process: &Target) -> io::Result<Vec<[String; 4]>> {
        let matches = || read(root, 1).is_some_and(|p| p.target == *process);
        if !matches() {
            return Err(io::ErrorKind::NotFound.into());
        }
        // SAFETY: sysconf only reads the clock tick frequency.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        let now = std::time::Instant::now();
        let elapsed = self
            .last
            .replace(now)
            .map(|then| now.duration_since(then).as_secs_f64() * hz as f64);
        let old = std::mem::take(&mut self.previous);
        let mut rows = Vec::new();
        for entry in fs::read_dir(root.join("task"))?.take(4096).flatten() {
            let Some(thread) = read(&entry.path(), 1) else {
                continue;
            };
            let key = (thread.target.pid, thread.target.start);
            self.previous.insert(key, thread.ticks);
            let cpu = old
                .get(&key)
                .zip(elapsed)
                .filter(|(_, ticks)| *ticks > 0.)
                .map(|(last, ticks)| {
                    (100. * thread.ticks.saturating_sub(*last) as f64 / ticks).min(100.)
                });
            let state = match thread.state {
                'R' => "Running",
                'S' => "Sleeping",
                'D' => "Waiting",
                'I' => "Idle",
                'Z' => "Zombie",
                'T' | 't' => "Stopped",
                'X' | 'x' => "Exited",
                'P' => "Parked",
                _ => "Other",
            };
            let value = cpu.map_or_else(|| "—".into(), |v| format!("{v:.1}%"));
            rows.push((
                cpu.unwrap_or_default(),
                key.0,
                [
                    thread.target.owner.name,
                    key.0.to_string(),
                    state.to_string(),
                    value,
                ],
            ));
        }
        // Reject the whole snapshot if the PID was reused during enumeration.
        if !matches() {
            return Err(io::ErrorKind::NotFound.into());
        }
        rows.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        Ok(rows.into_iter().map(|(_, _, row)| row).collect())
    }
}

fn owned(status: &str, uid: u32) -> bool {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .is_some_and(|ids| {
            let mut ids = ids.split_ascii_whitespace();
            (0..4).all(|_| ids.next().and_then(|s| s.parse().ok()) == Some(uid))
        })
}

pub fn end(target: &Target) -> io::Result<()> {
    signal(target, libc::SIGTERM)
}

/// Pin the task before re-reading its identity. Never fall back to kill(pid).
pub fn signal(target: &Target, signal: libc::c_int) -> io::Result<()> {
    if !target.allowed() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    // SAFETY: pidfd_open takes a PID and zero flags, returning a fresh fd or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, target.pid, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful syscall transfers ownership of this fd to us.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    let path = Path::new("/proc").join(target.pid.to_string());
    if !target.is_current() || !owned(&fs::read_to_string(path.join("status"))?, target.owner.uid) {
        return Err(io::Error::other(
            "The process exited or its identity changed.",
        ));
    }
    // SAFETY: fd stays open for this call. Null siginfo requests a normal signal.
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub struct Counters {
    pub received: Option<u64>,
    pub sent: Option<u64>,
}

impl Counters {
    fn disk(text: &str) -> Self {
        let mut disk = Self::default();
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("read_bytes:") {
                disk.received = value.trim().parse().ok();
            } else if let Some(value) = line.strip_prefix("write_bytes:") {
                disk.sent = value.trim().parse().ok();
            }
        }
        disk
    }

    fn rates(self, previous: Self, elapsed: f64) -> (Option<f64>, Option<f64>) {
        let rate = |now: Option<u64>, old: Option<u64>| {
            let bytes = now?.checked_sub(old?)?;
            (elapsed > 0.).then(|| bytes as f64 / elapsed)
        };
        (
            rate(self.received, previous.received),
            rate(self.sent, previous.sent),
        )
    }
}

#[derive(Default, Clone, Copy)]
pub struct Extras {
    pub disk: bool,
    pub network: bool,
    pub vram: bool,
}

#[derive(Default)]
pub struct Processes {
    pub extras: Extras,
    previous: HashMap<(u32, u64, u32), (u64, Counters)>,
    last: Option<Instant>,
    network: network::Network,
    pub(crate) connect: Option<Connect>,
    history: HashMap<OwnerName, (u64, u64)>,
}

#[derive(Clone)]
pub struct Row {
    pub owner: OwnerName,
    pub target: Option<Target>,
    pub cpu: f64,
    pub vram: Option<u64>,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    pub rx_bps: Option<f64>,
    pub tx_bps: Option<f64>,
    pub rss: u64,
    pub cpu_text: String,
    pub memory: String,
    pub id: String,
    pub user: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Processes,
    Users,
    Details,
    History,
}

impl Mode {
    pub fn title(self) -> &'static str {
        match self {
            Self::Processes => "Processes",
            Self::Users => "Process Owners",
            Self::Details => "Details",
            Self::History => "App History",
        }
    }
}

pub struct Group {
    pub summary: Row,
    pub children: Vec<Row>,
    pub search: String,
}

impl Group {
    pub fn attribute_vram(&mut self, allocations: &HashMap<u32, u64>) {
        let lookup = |row: &Row| {
            let target = row.target.as_ref()?;
            let bytes = *allocations.get(&target.pid)?;
            target.is_current().then_some(bytes)
        };
        self.summary.vram = if self.children.is_empty() {
            lookup(&self.summary)
        } else {
            self.children
                .iter_mut()
                .filter_map(|row| {
                    row.vram = lookup(row);
                    row.vram
                })
                .reduce(u64::saturating_add)
        };
    }
}

impl Row {
    fn new(
        owner: OwnerName,
        target: Option<Target>,
        cpu: f64,
        rss: u64,
        id: String,
        current_uid: u32,
    ) -> Self {
        let user = match owner.uid {
            0 => "System".into(),
            uid if uid == current_uid => "You".into(),
            uid => uid.to_string(),
        };
        Self {
            owner,
            target,
            cpu,
            rss,
            user,
            id,
            vram: None,
            read_bps: None,
            write_bps: None,
            rx_bps: None,
            tx_bps: None,
            cpu_text: if cpu == 0. {
                "0.0%".into()
            } else {
                format!("{cpu:.1}%")
            },
            memory: if rss == 0 {
                "0 B".into()
            } else {
                crate::metrics::bytes(rss as f64)
            },
        }
    }
}

fn page_size() -> io::Result<u64> {
    // SAFETY: sysconf reads a constant process setting.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page_size <= 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(page_size as u64)
}

fn scan(root: &Path, cgroups: bool, disk: bool) -> io::Result<impl Iterator<Item = Process>> {
    let page_size = page_size()?;
    // SAFETY: geteuid reads the current effective UID.
    let uid = unsafe { libc::geteuid() };
    let mut buf = [0; 4096];
    let mut path = root.to_path_buf();
    let processes = fs::read_dir(root)?.flatten().filter_map(move |entry| {
        let name = entry.file_name();
        let pid = name.to_str()?.parse::<u32>().ok()?;
        path.clear();
        path.push(root);
        path.push(name);
        path.push("stat");
        let mut process = read_stat(&path, page_size, &mut buf)?;
        if process.target.pid != pid {
            return None;
        }
        if cgroups {
            path.set_file_name("cgroup");
            if let Some(text) = record(&path, &mut buf, |data| data.starts_with(b"0::/")) {
                process.cgroup = application::cgroup(&text).to_owned();
            }
        }
        // /proc/PID/io is normally owner-readable only. Avoid a guaranteed
        // failed open for every kernel thread and other user's process.
        if disk && (uid == 0 || process.target.owner.uid == uid) {
            path.set_file_name("io");
            if let Some(text) = record(&path, &mut buf, |data| {
                data.split_inclusive(|&c| c == b'\n')
                    .next_back()
                    .is_some_and(|last| last.starts_with(b"cancelled_write_bytes:"))
            }) {
                process.disk = Counters::disk(&text);
            }
        }
        Some(process)
    });
    Ok(processes)
}

/// Compact terminal rows. Skip cgroups, app history, I/O accounting and
/// formatting for the hundreds of processes outside the viewport.
pub struct Task {
    pub target: Target,
    pub rss: u64,
    pub cpu: Option<f64>,
}

#[derive(Default)]
pub struct Tasks {
    previous: HashMap<(u32, u64, u32), u64>,
}

impl Tasks {
    pub fn sample(&mut self, total: Option<u64>, pid: Option<u32>) -> io::Result<Vec<Task>> {
        let root = Path::new("/proc");
        if let Some(pid) = pid {
            // Linux also accepts a non-leader thread ID as /proc/ID. Match
            // the normal process list by checking the thread group leader.
            let dir = root.join(pid.to_string());
            let task = read(&dir, page_size()?).filter(|p| {
                p.target.pid == pid
                    && fs::read_to_string(dir.join("status")).is_ok_and(|status| {
                        status
                            .lines()
                            .find_map(|line| line.strip_prefix("Tgid:"))
                            .and_then(|id| id.trim().parse().ok())
                            == Some(pid)
                    })
            });
            return Ok(self.collect(task.into_iter(), total, 1));
        }
        let processes = scan(root, false, false)?;
        Ok(self.collect(processes, total, self.previous.len()))
    }

    fn collect(
        &mut self,
        processes: impl Iterator<Item = Process>,
        total: Option<u64>,
        capacity: usize,
    ) -> Vec<Task> {
        let mut next = HashMap::with_capacity(capacity);
        let mut tasks = Vec::with_capacity(capacity);
        for Process {
            target, ticks, rss, ..
        } in processes
        {
            let key = (target.pid, target.start, target.owner.uid);
            let cpu = self
                .previous
                .get(&key)
                .zip(total)
                .filter(|(_, n)| *n > 0)
                .map(|(old, n)| 100. * ticks.saturating_sub(*old).min(n) as f64 / n as f64);
            next.insert(key, ticks);
            tasks.push(Task { target, rss, cpu });
        }
        self.previous = next;
        tasks
    }
}

impl Processes {
    pub fn suspend(&mut self) {
        self.previous.clear();
        self.last = None;
        self.network = network::Network::default();
    }

    pub fn sample(
        &mut self,
        root: &Path,
        total: Option<u64>,
        mode: Mode,
    ) -> io::Result<(Vec<Group>, usize)> {
        let processes = scan(root, true, self.extras.disk && mode != Mode::History)?;
        let (mut groups, count) = self.group(processes, total, mode);
        if self.extras.network
            && root == Path::new("/proc")
            && mode != Mode::History
            && let Some(connect) = self.connect
        {
            self.network.populate(&mut groups, mode, connect);
        }
        Ok((groups, count))
    }

    fn group(
        &mut self,
        processes: impl Iterator<Item = Process>,
        total: Option<u64>,
        mode: Mode,
    ) -> (Vec<Group>, usize) {
        let now = Instant::now();
        let seconds = self
            .last
            .replace(now)
            .map_or(0., |last| (now - last).as_secs_f64());
        let previous = std::mem::take(&mut self.previous);
        let mut snapshot = Vec::with_capacity(previous.len());
        snapshot.extend(processes);
        self.previous.reserve(snapshot.len());
        let apps = application::identify(&snapshot);
        if self.extras.network {
            self.network.index(&snapshot, mode);
        } else {
            self.network = network::Network::default();
        }
        // Aggregate history and process rows with one lookup per task.
        #[derive(Default)]
        struct Usage {
            ticks: u64,
            rss: u64,
            rows: Vec<Row>,
        }
        let mut users = HashMap::<u32, Vec<Row>>::new();
        let mut current =
            HashMap::<OwnerName, Usage>::with_capacity(self.history.len().min(snapshot.len()));
        let mut details = Vec::with_capacity(if mode == Mode::Details {
            snapshot.len()
        } else {
            0
        });
        // SAFETY: getuid takes no arguments.
        let current_uid = unsafe { libc::getuid() };
        for (
            Process {
                target,
                ticks,
                rss,
                disk,
                ..
            },
            app,
        ) in snapshot.into_iter().zip(apps)
        {
            let key = (target.pid, target.start, target.owner.uid);
            self.previous.insert(key, (ticks, disk));
            let old = previous.get(&key);
            let elapsed = old.map_or(0, |(old, _)| ticks.saturating_sub(*old));
            let cpu = total
                .filter(|&n| n > 0)
                .map_or(0., |n| 100. * elapsed.min(n) as f64 / n as f64);
            let entry = current.entry(app);
            let search = (mode == Mode::Details)
                .then(|| application::search(&target.owner.name, &entry.key().name));
            let usage = entry.or_default();
            usage.ticks = usage.ticks.saturating_add(elapsed);
            usage.rss = usage.rss.saturating_add(rss);
            if mode == Mode::History {
                continue;
            }
            let id = target.pid.to_string();
            let mut row = Row::new(
                target.owner.clone(),
                Some(target),
                cpu,
                rss,
                id,
                current_uid,
            );
            if let Some((_, last)) = old {
                (row.read_bps, row.write_bps) = disk.rates(*last, seconds);
            }
            if let Some(search) = search {
                details.push(Group {
                    search,
                    summary: row,
                    children: Vec::new(),
                });
            } else if mode == Mode::Users {
                users.entry(row.owner.uid).or_default().push(row);
            } else {
                // Most processes are singletons. A first push would reserve
                // four large Rows for every app until the snapshot finishes.
                if usage.rows.is_empty() {
                    usage.rows.reserve_exact(1);
                }
                usage.rows.push(row);
            }
        }
        let mut groups = Vec::new();
        if mode == Mode::Processes {
            groups.reserve(current.len());
        }
        // Keep only in-memory observations from active process views. Cap the
        // number of distinct owner/name pairs even on long-running desktops.
        for (owner, usage) in current {
            if let Some(record) = self.history.get_mut(&owner) {
                record.0 = record.0.saturating_add(usage.ticks);
                record.1 = record.1.max(usage.rss);
            } else if self.history.len() < 4096 {
                self.history.insert(owner.clone(), (usage.ticks, usage.rss));
            }
            if mode == Mode::Processes {
                groups.push(Group::summarize(owner, usage.rows, mode, current_uid));
            }
        }
        if mode == Mode::Details {
            return (details, self.previous.len());
        }
        if mode == Mode::History {
            // SAFETY: sysconf only reads the system's clock tick frequency.
            let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
            let history = self
                .history
                .iter()
                .map(|(owner, &(ticks, peak))| {
                    let seconds = ticks as f64 / hz;
                    let mut summary =
                        Row::new(owner.clone(), None, 0., peak, String::new(), current_uid);
                    summary.cpu = seconds;
                    summary.cpu_text = format!("{seconds:.2} s");
                    Group {
                        summary,
                        search: owner.name.to_lowercase(),
                        children: vec![],
                    }
                })
                .collect();
            return (history, self.history.len());
        }
        for (uid, rows) in users {
            let name = match rows[0].user.as_str() {
                "System" | "You" => rows[0].user.clone(),
                _ => format!("User {uid}"),
            };
            groups.push(Group::summarize(
                OwnerName { uid, name },
                rows,
                mode,
                current_uid,
            ));
        }
        (groups, self.previous.len())
    }
}

impl Group {
    fn summarize(owner: OwnerName, mut children: Vec<Row>, mode: Mode, current_uid: u32) -> Self {
        if children.len() == 1 && mode != Mode::Users {
            let mut summary = children.pop().unwrap();
            let search = application::search(&owner.name, &summary.owner.name);
            summary.owner = owner;
            // Do not retain capacity for several rows on every singleton.
            return Self {
                summary,
                search,
                children: Vec::new(),
            };
        }
        children.sort_unstable_by_key(|r| r.target.as_ref().unwrap().pid);
        let search = owner.name.to_lowercase();
        let mut summary = Row::new(
            owner,
            None,
            children.iter().map(|r| r.cpu).sum(),
            children.iter().map(|r| r.rss).sum(),
            format!("× {}", children.len()),
            current_uid,
        );
        // A missing measurement must not turn a partial sum into
        // a misleading idle or low-activity reading.
        summary.read_bps = children.iter().map(|r| r.read_bps).sum();
        summary.write_bps = children.iter().map(|r| r.write_bps).sum();
        Self {
            summary,
            children,
            search,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::process::ExitStatusExt, process::Command};

    #[test]
    fn pid_filter_only_returns_a_process_leader() {
        let mut tasks = Tasks::default();
        let pid = std::process::id();
        let rows = tasks.sample(None, Some(pid)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].target.pid, pid);
        assert!(rows[0].cpu.is_none());
        assert!(tasks.sample(Some(10), Some(pid)).unwrap()[0].cpu.is_some());
        // SAFETY: gettid only returns the calling thread ID.
        let tid = unsafe { libc::gettid() } as u32;
        if tid != pid {
            assert!(tasks.sample(None, Some(tid)).unwrap().is_empty());
        }
        assert!(tasks.sample(None, Some(0)).unwrap().is_empty());
    }

    fn task(pid: u32, start: u64, uid: u32, ticks: u64) -> Process {
        let data = format!("{pid} (a ) b) S 0 0 0 0 0 0 0 0 0 0 {ticks} 3 0 0 0 0 0 0 {start} 0 8");
        stat(&data, uid, 4096).unwrap()
    }

    fn named(pid: u32, parent: u32, uid: u32, name: &str, path: &str) -> Process {
        let mut p = task(pid, pid as u64, uid, 10);
        p.parent = parent;
        p.target.owner.name = name.to_owned();
        p.cgroup = path.to_owned();
        p
    }

    #[test]
    fn process_scan_handles_long_cgroups_and_updated_membership() {
        let root = std::env::temp_dir().join(gtk::glib::uuid_string_random());
        let child = root.join("42");
        fs::create_dir_all(&child).unwrap();
        fs::write(
            child.join("stat"),
            "42 (worker) S 1 0 0 0 0 0 0 0 0 0 10 3 0 0 0 0 0 0 2 0 8\n",
        )
        .unwrap();
        let mut sampler = Processes::default();
        for (cgroup, expected) in [
            (
                format!("0::/{}app-gnome-First-42.scope\n", "sub/".repeat(1200)),
                "First",
            ),
            (
                "1:name=systemd:/system.slice/old.service\n0::/system.slice/next.service\n".into(),
                "next",
            ),
            ("0::/".into(), "worker"),
        ] {
            fs::write(child.join("cgroup"), cgroup).unwrap();
            let (groups, count) = sampler.sample(&root, None, Mode::Processes).unwrap();
            assert_eq!(count, 1);
            assert_eq!(groups[0].summary.owner.name, expected);
            assert_eq!(
                groups[0].summary.target.as_ref().unwrap().owner.name,
                "worker"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scopes_survive_reparenting_without_mixing_users_or_apps() {
        let scope = r"user.slice/app.slice/app-gnome-my\x2deditor-25.scope";
        let tasks = || {
            [
                named(25, 1, 7, "Editor", scope),
                named(42, 1, 7, "Web Worker", &format!("{scope}/sandbox")),
                named(43, 25, 8, "Web Worker", scope),
                named(
                    44,
                    25,
                    7,
                    "Web Worker",
                    "app-flatpak-org.example.Player-99.scope",
                ),
            ]
            .into_iter()
        };
        let mut table = Processes::default();
        let (groups, count) = table.group(tasks(), None, Mode::Processes);
        assert_eq!((groups.len(), count), (3, 4));
        let group = groups.iter().find(|g| g.children.len() == 2).unwrap();
        assert_eq!(group.summary.owner.name, "my-editor");
        assert_eq!(group.children[1].owner.name, "Web Worker");
        assert_eq!(group.children[1].id, "42");
        assert!(group.summary.target.is_none());
        let player = groups.iter().find(|g| g.summary.id == "44").unwrap();
        assert_eq!(player.children.capacity(), 0);
        assert!(player.search.contains("web worker"));
        assert!(player.search.contains("org.example.player"));
        assert_eq!(
            player.summary.target.as_ref().unwrap().owner.name,
            "Web Worker"
        );

        let (details, _) = table.group(tasks(), None, Mode::Details);
        assert_eq!(details.len(), 4);
        assert!(details.iter().all(|g| g.children.is_empty()));
        assert_eq!(details[1].summary.owner.name, "Web Worker");
        assert!(details[1].search.contains("my-editor"));
        let (history, _) = table.group(tasks(), None, Mode::History);
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn parent_fallback_stops_at_launchers_users_and_recycled_parents() {
        let tasks = [
            named(15, 14, 5, "Renderer", ""),
            named(14, 13, 5, "Helper", ""),
            named(13, 10, 5, "Browser", ""),
            named(10, 1, 5, "bash", ""),
            named(16, 13, 6, "Other", ""),
            named(17, 13, 5, "Service", "session-1.scope"),
            named(11, 13, 5, "Older", ""),
        ];
        let apps = application::identify(&tasks);
        let names: Vec<_> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Browser", "Browser", "Browser", "bash", "Other", "Service", "Older"
            ]
        );
    }

    #[test]
    fn gpu_memory_requires_current_identity_and_ignores_unknown_members() {
        let pid = std::process::id();
        let current = read(Path::new("/proc/self"), 1).unwrap().target;
        let mut stale = current.clone();
        stale.start += 1;
        let uid = current.owner.uid;
        let row = |t: Target| Row::new(t.owner.clone(), Some(t), 0., 0, String::new(), uid);
        let mut group = Group {
            summary: Row::new(current.owner.clone(), None, 0., 0, String::new(), uid),
            children: vec![row(current), row(stale)],
            search: String::new(),
        };
        group.attribute_vram(&HashMap::from([(pid, 500)]));
        assert_eq!(group.children[0].vram, Some(500));
        assert_eq!(group.children[1].vram, None);
        assert_eq!(group.summary.vram, Some(500));
        group.attribute_vram(&HashMap::new());
        assert_eq!(group.summary.vram, None);
    }

    #[test]
    fn disk_counters_distinguish_missing_reset_and_idle_directions() {
        let first = Counters::disk("read_bytes: 4096\nwrite_bytes: 50\n");
        let next =
            Counters::disk("read_bytes: 8192\nwrite_bytes: 50\ncancelled_write_bytes: 100\n");
        assert_eq!(next.rates(first, 2.), (Some(2048.), Some(0.)));
        assert_eq!(next.rates(first, 0.), (None, None));
        assert_eq!(first.rates(next, 2.), (None, Some(0.)));
        let missing = Counters::disk("rchar: 500\nwrite_bytes: ?\n");
        assert_eq!(next.rates(missing, 1.), (None, None));
    }

    #[test]
    fn disk_totals_require_complete_consecutive_samples() {
        let tasks = |n, start| {
            [21, 22]
                .map(|pid| {
                    let mut p = task(pid, if pid == 21 { 1 } else { start }, 7, 0);
                    p.disk = Counters {
                        received: Some(n),
                        sent: Some(0),
                    };
                    p
                })
                .into_iter()
        };
        let mut table = Processes::default();
        let (first, _) = table.group(tasks(10, 2), None, Mode::Processes);
        assert_eq!(first[0].summary.read_bps, None);
        table.last = Some(Instant::now() - std::time::Duration::from_secs(2));
        let (next, _) = table.group(tasks(20, 2), None, Mode::Processes);
        let rate = next[0].children[0].read_bps.unwrap();
        assert!(rate > 0.);
        assert_eq!(next[0].summary.read_bps, Some(2. * rate));
        assert_eq!(next[0].summary.write_bps, Some(0.));
        let (changed, _) = table.group(tasks(30, 3), None, Mode::Processes);
        assert_eq!(changed[0].children[1].read_bps, None);
        assert_eq!(changed[0].summary.read_bps, None);
        table.suspend();
        let (details, _) = table.group(tasks(40, 3), None, Mode::Details);
        assert!(details.iter().all(|g| g.summary.read_bps.is_none()));
    }

    #[test]
    fn grouping_keeps_users_and_reused_pids_separate() {
        let mut table = Processes::default();
        table.group(
            [task(3, 10, 5, 6), task(4, 10, 5, 6)].into_iter(),
            None,
            Mode::Processes,
        );
        let (groups, count) = table.group(
            [task(3, 10, 5, 16), task(4, 11, 5, 30), task(5, 10, 6, 40)].into_iter(),
            Some(100),
            Mode::Processes,
        );
        assert_eq!((groups.len(), count), (2, 3));
        let g = groups.iter().find(|g| g.summary.owner.uid == 5).unwrap();
        assert_eq!(g.search, "a ) b");
        assert_eq!(g.summary.cpu, 10.);
        assert_eq!(g.summary.rss, 65536);
        assert!(g.summary.target.is_none());
        assert_eq!(g.children[1].cpu, 0.);
        assert!(stat("not a process", 0, 0).is_none());
    }

    #[test]
    fn views_preserve_identity_and_history_without_counting_hidden_time() {
        let mut table = Processes::default();
        let tasks = |ticks| [task(3, 10, 5, ticks), task(4, 11, 5, ticks)].into_iter();
        let (users, _) = table.group(tasks(10), None, Mode::Users);
        assert_eq!(users[0].children.len(), 2);
        let (details, _) = table.group(tasks(20), Some(100), Mode::Details);
        assert_eq!(details.len(), 2);
        assert!(details.iter().all(|g| g.summary.target.is_some()));
        table.suspend();
        let (history, _) = table.group(tasks(500), Some(100), Mode::History);
        assert_eq!(history.len(), 1);
        assert!(history[0].summary.target.is_none());
        assert_eq!(table.history[&history[0].summary.owner], (20, 65536));
    }

    #[test]
    fn rejects_other_users_and_ambiguous_credentials() {
        assert!(!task(123, 123, 0, 0).target.allowed());
        assert!(!owned("Uid:\t5 5 0 5", 5));
        assert!(!owned("Uid:\t5 5", 5));
        assert!(owned("Name: test\nUid:\t5 5 5 5\n", 5));
    }

    #[test]
    fn thread_details_verify_parent_identity_and_track_thread_start() {
        let root = std::env::temp_dir().join(gtk::glib::uuid_string_random());
        let child = root.join("task/45");
        fs::create_dir_all(&child).unwrap();
        let write = |dir: &Path, pid, start| {
            fs::write(
                dir.join("stat"),
                format!("{pid} (sample worker) S 0 0 0 0 0 0 0 0 0 0 10 3 0 0 0 0 0 0 {start} 0 8"),
            )
            .unwrap()
        };
        write(&root, 44, 1);
        write(&child, 45, 2);
        let target = read(&root, 1).unwrap().target;
        let mut sampler = Threads::default();
        let sample = sampler.read_tasks(&root, &target).unwrap();
        assert_eq!(sample[0], ["sample worker", "45", "Sleeping", "—"]);
        assert_eq!(sampler.read_tasks(&root, &target).unwrap()[0][3], "0.0%");
        write(&child, 45, 3);
        assert_eq!(sampler.read_tasks(&root, &target).unwrap()[0][3], "—");
        write(&root, 44, 4);
        assert!(sampler.read_tasks(&root, &target).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_matching_test_child_receives_term() {
        // SAFETY: getuid takes no arguments.
        if unsafe { libc::getuid() } == 0 {
            return;
        }
        let mut child = Command::new("/usr/bin/sleep").arg("5").spawn().unwrap();
        let path = Path::new("/proc").join(child.id().to_string());
        let target = read(&path, 1).unwrap().target;
        assert!(target.is_current());
        signal(&target, 0).unwrap();
        let mut stale = target.clone();
        stale.owner.uid += 1;
        assert!(!stale.is_current());
        stale = target.clone();
        stale.start += 1;
        assert!(!stale.is_current());
        assert!(end(&stale).is_err());
        assert!(child.try_wait().unwrap().is_none());
        end(&target).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert!(!target.is_current());
        assert!(end(&target).is_err());
    }
}

#[cfg(test)]
mod measurement;

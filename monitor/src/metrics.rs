mod cores;
pub use cores::core_kind;

use crate::{
    gpu::Gpu,
    process::{Extras, Group, Mode, Processes},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::Path,
    time::Instant,
};

pub fn bytes(mut n: f64) -> String {
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if n < 1024. || unit == "TiB" {
            return if unit == "B" || n >= 100. {
                format!("{n:.0} {unit}")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}

pub struct Reading {
    pub value: f64,
    pub text: String,
    pub detail: String,
    pub model: String,
    pub stats: Vec<(&'static str, String)>,
    pub series: Vec<(String, f64)>,
    pub hardware: Vec<(&'static str, String)>,
}

impl Reading {
    fn percent(value: f64, detail: String) -> Self {
        Self {
            value,
            text: format!("{value:.0}%"),
            detail,
            model: String::new(),
            stats: vec![],
            series: vec![],
            hardware: vec![],
        }
    }
}

pub struct Snapshot {
    pub readings: [Option<Reading>; 5],
    pub processes: Option<(Vec<Group>, usize)>,
}

#[derive(Default)]
pub struct Sampler {
    system: System,
    process_cpu: Option<(u64, u64)>,
    processes: Processes,
    stat: String,
}

/// Machine counters without desktop application grouping or a D-Bus connection.
#[derive(Default)]
pub struct System {
    cpu: Option<(u64, u64)>,
    process_count: ProcessCount,
    buffer: String,
    logical: HashMap<u32, (u64, u64)>,
    disk: Rates,
    network: Rates,
    gpu: Option<Gpu>,
    hardware: Option<CpuInfo>,
}

// procfs attributes have no useful size hint. Reuse one buffer instead of
// requesting metadata and growing a new allocation for each file.
fn read_text<'a>(path: &str, buffer: &'a mut String) -> Option<&'a str> {
    buffer.clear();
    fs::File::open(path).ok()?.read_to_string(buffer).ok()?;
    Some(buffer)
}

#[derive(Default)]
struct ProcessCount {
    verified: Option<(Instant, usize)>,
}

impl ProcessCount {
    fn read(&mut self, now: Instant) -> usize {
        let root = Path::new("/proc");
        let links = fs::metadata(root).ok().map(|m| m.nlink() as usize);
        self.read_with_links(root, now, links)
    }

    fn read_with_links(&mut self, root: &Path, now: Instant, links: Option<usize>) -> usize {
        // Linux proc_root_getattr adds nr_processes() to the link count of
        // the non-PID directories. Verify this against the visible PIDs
        // before relying on it, and periodically recheck for module changes.
        if let Some((then, base)) = self.verified
            && now.duration_since(then).as_secs() < 30
            && let Some(n) = links.and_then(|n| n.checked_sub(base))
        {
            return n;
        }
        self.verified = None;
        let Ok(entries) = fs::read_dir(root) else {
            return 0;
        };
        let mut count = 0;
        let mut base = 2; // . and ..
        for entry in entries.flatten() {
            if entry
                .file_name()
                .as_encoded_bytes()
                .iter()
                .all(u8::is_ascii_digit)
            {
                count += 1;
            } else if entry.file_type().is_ok_and(|t| t.is_dir()) {
                base += 1;
            }
        }
        // A PID namespace or restricted procfs may expose fewer processes.
        if links == Some(base + count) && count > 0 {
            self.verified = Some((now, base));
        }
        count
    }
}

fn cpu(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    cpu_times(line)
}

fn cpu_times(line: &str) -> Option<(u64, u64)> {
    // Guest time is already included in user/nice time.
    let mut fields = line.split_ascii_whitespace().take(8);
    let mut total = 0u64;
    let mut idle = 0;
    for index in 0..5 {
        let ticks = fields.next()?.parse::<u64>().ok()?;
        total = total.checked_add(ticks)?;
        if index >= 3 {
            idle += ticks;
        }
    }
    for field in fields {
        total = total.checked_add(field.parse().ok()?)?;
    }
    Some((total, idle))
}

fn delta((total, idle): (u64, u64), (last, rest): (u64, u64)) -> Option<(u64, u64)> {
    let n = total.checked_sub(last)?;
    (n > 0).then_some((n, idle.saturating_sub(rest).min(n)))
}

fn logical_usage(
    stat: &str,
    previous: &mut HashMap<u32, (u64, u64)>,
) -> (Vec<(String, f64)>, bool) {
    let mut result = Vec::with_capacity(previous.len());
    let mut next = HashMap::with_capacity(previous.len());
    let mut changed = false;
    for line in stat
        .lines()
        .skip(1)
        .take_while(|line| line.starts_with("cpu"))
    {
        let Some((id, times)) = line[3..].split_once(' ') else {
            continue;
        };
        let (Ok(id), Some(current)) = (id.parse::<u32>(), cpu_times(times)) else {
            continue;
        };
        next.insert(id, current);
        let Some(old) = previous.get(&id) else {
            changed = true;
            continue;
        };
        if let Some((total, idle)) = delta(current, *old) {
            result.push((
                format!("CPU {id}"),
                100. * (total - idle) as f64 / total as f64,
            ));
        }
    }
    changed |= next.len() != previous.len();
    *previous = next;
    (result, changed)
}

#[derive(Default)]
struct CpuInfo {
    model: String,
    cores: usize,
    sockets: usize,
    logical: usize,
    base: Option<String>,
    hybrid: Option<String>,
}

impl CpuInfo {
    fn parse(text: &str) -> Self {
        let mut info = Self::default();
        let mut sockets = HashSet::new();
        let mut cores = HashSet::new();
        for processor in text.split("\n\n") {
            let field = |key| {
                processor
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find_map(|(name, value)| (name.trim() == key).then(|| value.trim()))
            };
            if field("processor").is_none() {
                continue;
            }
            info.logical += 1;
            if info.model.is_empty() {
                info.model = field("model name")
                    .unwrap_or("Processor")
                    .replace("(R)", "")
                    .replace("(TM)", "");
            }
            if let Some(socket) = field("physical id") {
                sockets.insert(socket);
                if let Some(core) = field("core id") {
                    cores.insert((socket, core));
                }
            }
        }
        info.cores = cores.len();
        info.sockets = sockets.len();
        info
    }

    fn detect(ids: impl Iterator<Item = u32>) -> Self {
        cores::refresh();
        let mut performance = 0;
        let mut efficiency = 0;
        for id in ids {
            match core_kind(id) {
                Some("P") => performance += 1,
                Some("E") => efficiency += 1,
                _ => {}
            }
        }
        let mut info = Self::parse(&fs::read_to_string("/proc/cpuinfo").unwrap_or_default());
        info.base = frequency("base_frequency");
        if performance > 0 && efficiency > 0 {
            info.hybrid = Some(format!("{performance} / {efficiency}"));
        }
        info
    }

    fn usage(usage: f64) -> Reading {
        let speed = frequency("scaling_cur_freq").unwrap_or_else(|| "—".into());
        Reading::percent(usage, speed)
    }

    fn reading(&self, usage: f64, count: usize) -> Reading {
        let mut result = Self::usage(usage);
        let speed = result.detail.clone();
        result.model.clone_from(&self.model);
        result.stats.push(("Processes", count.to_string()));
        if let Ok(load) = fs::read_to_string("/proc/loadavg")
            && let Some((_, threads)) = load
                .split_whitespace()
                .nth(3)
                .and_then(|s| s.split_once('/'))
        {
            result.stats.push(("Threads", threads.into()));
        }
        if let Ok(files) = fs::read_to_string("/proc/sys/fs/file-nr")
            && let Some(n) = files.split_whitespace().next()
        {
            result.stats.push(("File handles", n.into()));
        }
        result.hardware.push(("CPU 0 speed", speed));
        if let Some(base) = &self.base {
            result.hardware.push(("Base speed", base.clone()));
        }
        for (label, n) in [
            ("Sockets", self.sockets),
            ("Cores", self.cores),
            ("Logical processors", self.logical),
        ] {
            if n > 0 {
                result.hardware.push((label, n.to_string()));
            }
        }
        if let Some(hybrid) = &self.hybrid {
            result.hardware.push(("P / E threads", hybrid.clone()));
        }
        result
    }
}

fn frequency(field: &str) -> Option<String> {
    let path = Path::new("/sys/devices/system/cpu/cpu0/cpufreq").join(field);
    let khz = fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()?;
    Some(format!("{:.2} GHz", khz as f64 / 1e6))
}

fn uptime(s: u64) -> String {
    let time = format!("{:02}h {:02}m {:02}s", s / 3600 % 24, s / 60 % 60, s % 60);
    if s >= 86400 {
        format!("{}d  {time}", s / 86400)
    } else {
        time
    }
}

fn memory(info: &str, details: bool) -> Option<Reading> {
    let kib = |key| -> Option<u64> {
        info.lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_ascii_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let total = kib("MemTotal:")?;
    let used = total.checked_sub(kib("MemAvailable:")?)?;
    if total == 0 {
        return None;
    }
    let amount = |kib: u64| bytes(kib as f64 * 1024.);
    let mut reading = Reading {
        value: used as f64 * 100. / total as f64,
        text: amount(used),
        detail: format!("{:.0}%", used as f64 * 100. / total as f64),
        model: amount(total),
        stats: vec![],
        series: vec![],
        hardware: vec![],
    };
    if !details {
        return Some(reading);
    }
    let mut stats = vec![
        ("In use", amount(used)),
        ("Available", amount(total - used)),
    ];
    for (title, key) in [
        ("Cached", "Cached:"),
        ("Buffers", "Buffers:"),
        ("Shared", "Shmem:"),
    ] {
        if let Some(n) = kib(key) {
            stats.push((title, amount(n)));
        }
    }
    let mut hardware = vec![];
    if let (Some(swap), Some(free)) = (kib("SwapTotal:"), kib("SwapFree:"))
        && let Some(in_use) = swap.checked_sub(free)
    {
        hardware.push(("Total", amount(swap)));
        hardware.push(("In use", amount(in_use)));
        hardware.push(("Available", amount(free)));
        if let Some(cached) = kib("SwapCached:") {
            hardware.push(("Cached", amount(cached)));
        }
    }
    // Zswap is the pool's physical footprint, Zswapped is its original size.
    // SwapCached counts resident pages with a swap copy, not compression.
    if let Some(pool) = kib("Zswap:") {
        hardware.push(("Zswap pool", amount(pool)));
        if let Some(original) = kib("Zswapped:").filter(|&n| n > 0) {
            hardware.push(("Before compression", amount(original)));
        }
    }
    reading.stats = stats;
    reading.hardware = hardware;
    Some(reading)
}

#[derive(Debug, PartialEq)]
struct Io {
    received: u64,
    sent: u64,
    busy_ms: Option<u64>,
}

type Counters = HashMap<String, Io>;

fn disks(root: &Path) -> Option<(Counters, Option<u64>)> {
    let mut counters = Counters::new();
    let mut zram = None;
    for entry in fs::read_dir(root).ok()?.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // Disk images and encrypted volumes repeat the traffic of a real disk.
        if name.starts_with("loop") || name.starts_with("dm-") {
            continue;
        }
        let path = entry.path();
        // zram's second mm_stat field is compressed data in bytes. A zram
        // device need not be used for swap, so report it separately.
        if name.starts_with("zram") {
            if let Ok(stat) = fs::read_to_string(path.join("mm_stat"))
                && let Some(size) = stat
                    .split_whitespace()
                    .nth(1)
                    .and_then(|n| n.parse::<u64>().ok())
            {
                *zram.get_or_insert(0u64) += size;
            }
            continue;
        }
        // Whole hardware devices only, avoiding partitions, loop and device mapper.
        if path.join("device").exists()
            && let Ok(stat) = fs::read_to_string(path.join("stat"))
            && let Some(io) = disk_io(&stat)
        {
            counters.insert(name, io);
        }
    }
    Some((counters, zram))
}

fn disk_io(stat: &str) -> Option<Io> {
    // The block layer reports 512-byte sectors even on drives with 4K sectors.
    let mut columns = stat.split_ascii_whitespace();
    let read: u64 = columns.nth(2)?.parse().ok()?;
    let write: u64 = columns.nth(3)?.parse().ok()?;
    Some(Io {
        received: read.checked_mul(512)?,
        sent: write.checked_mul(512)?,
        // Field 10 is unweighted time with I/O in progress.
        busy_ms: columns.nth(2).and_then(|n| n.parse().ok()),
    })
}

fn network(dev: &str) -> Counters {
    dev.lines()
        .filter_map(|line| {
            let (name, data) = line.rsplit_once(':')?;
            let name = name.trim();
            if name == "lo" {
                return None;
            }
            let mut fields = data.split_ascii_whitespace();
            let rx = fields.next()?.parse().ok()?;
            let tx = fields.nth(7)?.parse().ok()?;
            Some((
                name.into(),
                Io {
                    received: rx,
                    sent: tx,
                    busy_ms: None,
                },
            ))
        })
        .collect()
}

#[derive(Default)]
struct Rates(Option<(Instant, Counters)>);

impl Rates {
    fn read(
        &mut self,
        now: Instant,
        counters: Option<Counters>,
        labels: [&'static str; 2],
    ) -> Option<Reading> {
        let current = counters?;
        if current.is_empty() {
            self.0 = None;
            return None;
        }
        let [first, second] = labels;
        let (then, old) = self.0.replace((now, current))?;
        let elapsed = now.duration_since(then).as_secs_f64();
        if elapsed == 0. {
            return None;
        }
        let current = &self.0.as_ref()?.1;
        let mut devices: Vec<_> = current.keys().map(String::as_str).collect();
        devices.sort_unstable();
        let mut series = Vec::with_capacity(current.len());
        let mut a = 0.;
        let mut b = 0.;
        let mut busiest = None;
        for &name in &devices {
            let io = &current[name];
            if let Some(prev) = old.get(name) {
                let first_rate = io.received.saturating_sub(prev.received) as f64 / elapsed;
                let second_rate = io.sent.saturating_sub(prev.sent) as f64 / elapsed;
                if let (Some(ms), Some(before)) = (io.busy_ms, prev.busy_ms)
                    && let Some(active) = ms.checked_sub(before)
                {
                    busiest = Some(active.max(busiest.unwrap_or(0)));
                }
                a += first_rate;
                b += second_rate;
                series.push((name.to_owned(), first_rate + second_rate));
            }
        }
        let mut stats = vec![
            (first, format!("{}/s", bytes(a))),
            (second, format!("{}/s", bytes(b))),
        ];
        // Simultaneous I/O on different drives must not sum past 100%.
        if let Some(ms) = busiest {
            let percent = (ms as f64 / (elapsed * 10.)).min(100.);
            stats.push(("Active time (busiest)", format!("{percent:.1}%")));
        }
        Some(Reading {
            value: a + b,
            text: format!("{}/s", bytes(a + b)),
            detail: String::new(),
            model: devices.join("  ·  "),
            stats,
            series,
            hardware: vec![],
        })
    }
}

fn graphics(gpu: crate::gpu::Sample) -> Reading {
    let mut reading = Reading::percent(gpu.usage.into(), String::new());
    reading.model = gpu.model;
    reading
        .stats
        .push(("GPU utilization", reading.text.clone()));
    for (name, value) in [
        ("Memory activity", gpu.memory_activity),
        ("Video encode", gpu.encode),
        ("Video decode", gpu.decode),
    ] {
        if let Some(percent) = value.filter(|&n| n <= 100) {
            reading.stats.push((name, format!("{percent}%")));
            reading.series.push((name.into(), percent.into()));
        }
    }
    if let Some((used, total)) = gpu.vram
        && total > 0
        && used <= total
    {
        reading.hardware.push(("VRAM in use", bytes(used as f64)));
        reading.hardware.push(("Total VRAM", bytes(total as f64)));
    }
    if let Some(shared) = gpu.shared {
        reading
            .hardware
            .push(("Shared (GTT)", bytes(shared as f64)));
    }
    if let Some(celsius) = gpu.temperature {
        reading.detail = format!("{celsius:.0} °C");
        reading
            .hardware
            .push(("Temperature", reading.detail.clone()));
    }
    reading.hardware.push(("Source", gpu.source.into()));
    reading
}

impl Sampler {
    pub fn with_accounting(connect: crate::process::Connect) -> Self {
        let mut sampler = Self::default();
        sampler.processes.connect = Some(connect);
        sampler
    }

    pub fn gpu_pending(&self) -> bool {
        self.system.gpu.as_ref().is_some_and(Gpu::pending)
    }

    pub fn start_gpu(&mut self) -> Option<Reading> {
        let gpu = self.system.gpu.get_or_insert_with(Gpu::detect);
        gpu.activate();
        gpu.sample().map(graphics)
    }

    pub fn suspend(&mut self) {
        // Keep the accumulated history, but exclude time spent paused or hidden.
        self.processes.suspend();
        self.process_cpu = None;
    }

    pub fn sample(&mut self, mode: Option<Mode>, extras: Extras, graphs: bool) -> Snapshot {
        let now = Instant::now();
        let stat = read_text("/proc/stat", &mut self.stat).unwrap_or_default();
        let current = cpu(stat);
        // Table-only refreshes must not shorten the next chart interval.
        self.processes.extras = extras;
        let mut processes = if let Some(mode) = mode {
            let prev = std::mem::replace(&mut self.process_cpu, current);
            let ticks = current
                .zip(prev)
                .and_then(|(a, b)| delta(a, b))
                .map(|d| d.0);
            Some(
                self.processes
                    .sample(Path::new("/proc"), ticks, mode)
                    .unwrap_or_default(),
            )
        } else {
            self.processes.suspend();
            self.process_cpu = None;
            None
        };
        if extras.vram
            && mode != Some(Mode::History)
            && let Some((groups, _)) = &mut processes
        {
            let allocations = self
                .system
                .gpu
                .get_or_insert_with(Gpu::detect)
                .allocations();
            if !allocations.is_empty() {
                for group in groups {
                    group.attribute_vram(&allocations);
                }
            }
        }
        if !graphs {
            return Snapshot {
                readings: Default::default(),
                processes,
            };
        }
        let count = processes
            .as_ref()
            .filter(|_| mode != Some(Mode::History))
            .map(|(_, n)| *n);
        let (readings, _) = self.system.readings(now, stat, Output::Desktop { count });
        Snapshot {
            readings,
            processes,
        }
    }
}

enum Output {
    Desktop { count: Option<usize> },
    Terminal { gpu: bool },
}

impl System {
    /// Return the same CPU interval for the process table and the graphs.
    pub fn sample(&mut self, gpu: bool) -> ([Option<Reading>; 5], Option<u64>) {
        let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        if gpu && self.gpu.is_none() {
            let mut device = Gpu::detect();
            device.activate();
            self.gpu = Some(device);
        } else if !gpu {
            self.gpu = None;
        }
        self.readings(Instant::now(), &stat, Output::Terminal { gpu })
    }

    fn readings(
        &mut self,
        now: Instant,
        stat: &str,
        output: Output,
    ) -> ([Option<Reading>; 5], Option<u64>) {
        let details = matches!(output, Output::Desktop { .. });
        let current = cpu(stat);
        let prev = std::mem::replace(&mut self.cpu, current);
        let delta = current.zip(prev).and_then(|(a, b)| delta(a, b));
        let (logical, changed) = logical_usage(stat, &mut self.logical);
        if changed {
            self.hardware = None;
        }
        let cpu = delta.map(|(n, idle)| {
            let usage = (n - idle) as f64 * 100. / n as f64;
            let mut cpu = if let Output::Desktop { count } = output {
                let count = count.unwrap_or_else(|| self.process_count.read(now));
                self.hardware
                    .get_or_insert_with(|| CpuInfo::detect(self.logical.keys().copied()))
                    .reading(usage, count)
            } else {
                // a5top shows speed, uptime and utilization only. In particular,
                // a PID-only query must not enumerate /proc to count processes.
                CpuInfo::usage(usage)
            };
            if let Ok(time) = fs::read_to_string("/proc/uptime")
                && let Some(seconds) = time.split('.').next().and_then(|v| v.parse().ok())
            {
                cpu.stats.push(("Uptime", uptime(seconds)));
            }
            cpu.series = logical;
            cpu
        });
        let mut memory =
            read_text("/proc/meminfo", &mut self.buffer).and_then(|s| memory(s, details));
        let (counters, zram) = disks(Path::new("/sys/block")).unzip();
        if let (Some(memory), Some(size)) = (&mut memory, zram.flatten()) {
            memory.stats.push(("zram compressed", bytes(size as f64)));
        }
        let disk = self.disk.read(now, counters, ["Read", "Write"]);
        let network = self.network.read(
            now,
            read_text("/proc/net/dev", &mut self.buffer).map(network),
            ["Receive", "Send"],
        );
        let gpu = if !matches!(output, Output::Terminal { gpu: false }) {
            self.gpu
                .get_or_insert_with(Gpu::detect)
                .sample()
                .map(graphics)
        } else {
            None
        };
        ([cpu, memory, disk, network, gpu], delta.map(|d| d.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn memory(info: &str) -> Option<Reading> {
        super::memory(info, true)
    }

    #[test]
    fn terminal_omits_desktop_metadata() {
        let mut system = System::default();
        for _ in 0..2 {
            let (readings, _) = system.sample(false);
            assert!(readings[4].is_none());
            assert!(system.hardware.is_none() && system.gpu.is_none());
            assert!(system.process_count.verified.is_none());
            let ram = readings[1].as_ref().unwrap();
            assert!(ram.hardware.is_empty());
            assert!(
                ram.stats
                    .iter()
                    .all(|(label, _)| *label == "zram compressed")
            );
        }
    }

    #[test]
    fn process_count_checks_visible_pids_and_revalidates_directory_links() {
        let root = std::env::temp_dir().join(format!("a5os-monitor-count-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("sys")).unwrap();
        fs::create_dir(root.join("123")).unwrap();
        fs::write(root.join("stat"), "").unwrap();
        let now = Instant::now();
        let mut count = ProcessCount::default();
        assert_eq!(count.read_with_links(&root, now, Some(4)), 1);
        assert!(count.verified.is_some());
        // The extra link reflects a process appearing between scans.
        assert_eq!(count.read_with_links(&root, now, Some(5)), 2);
        // Once the cache expires a mismatch falls back to visible PIDs.
        assert_eq!(
            count.read_with_links(&root, now + Duration::from_secs(31), Some(5)),
            1
        );
        assert!(count.verified.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn skipping_graphs_preserves_baselines_and_leaves_gpu_unopened() {
        let mut sampler = Sampler {
            system: System {
                cpu: Some((100, 30)),
                ..Default::default()
            },
            ..Default::default()
        };
        let snapshot = sampler.sample(None, Extras::default(), false);
        assert!(snapshot.readings.iter().all(Option::is_none));
        assert_eq!(sampler.system.cpu, Some((100, 30)));
        assert!(sampler.system.logical.is_empty());
        assert!(sampler.system.gpu.is_none());
    }

    #[test]
    fn topology_counts_physical_cores_per_socket() {
        let info = CpuInfo::parse(
            "processor: 0\nphysical id: 0\ncore id: 2\n\nprocessor: 1\nphysical id: 0\ncore id: 2\n\nprocessor: 2\nphysical id: 1\ncore id: 2",
        );
        assert_eq!((info.logical, info.cores, info.sockets), (3, 2, 2));
        assert_eq!(uptime(93784), "1d  02h 03m 04s");
    }

    #[test]
    fn cpu_excludes_guest_and_memory_uses_available() {
        assert_eq!(cpu("cpu  1 2 3 4 5 6 7 8 9 10\ncpu0 ..."), Some((36, 9)));
        assert_eq!(cpu("cpu 1 2 3"), None);
        let ram = memory("MemTotal: 2048 kB\nMemFree: 1 kB\nMemAvailable: 512 kB").unwrap();
        assert_eq!((ram.value, ram.text.as_str()), (75., "1.5 MiB"));
        assert!(memory("MemTotal: 99 kB").is_none());
    }

    #[test]
    fn logical_counters_follow_cpu_numbers_across_hotplug() {
        let mut old = HashMap::new();
        logical_usage("cpu ...\ncpu2 1 1 1 1 0\ncpu5 2 0 0 0 0", &mut old);
        let (series, changed) = logical_usage("cpu ...\ncpu0 12 1 1 1 0\ncpu2 2 1 1 4 0", &mut old);
        assert!(changed);
        assert_eq!(series, vec![("CPU 2".into(), 25.)]);
        assert!(!old.contains_key(&5));
        let (_, changed) = logical_usage("cpu ...\ncpu0 12 1 1 2 0\ncpu2 2 1 1 5 0", &mut old);
        assert!(!changed);
    }

    #[test]
    fn disk_counters_use_sector_fields() {
        assert_eq!(
            disk_io("2 3 4 5 6 7 8 9 10 11 12"),
            Some(Io {
                received: 2048,
                sent: 4096,
                busy_ms: Some(11)
            })
        );
        assert_eq!(disk_io("1 2 3"), None);
    }

    #[test]
    fn rates_use_elapsed_time_and_ignore_new_or_reset_devices() {
        let mut rates = Rates::default();
        let now = Instant::now();
        let first = network("lo: 44 0 0 0 0 0 0 0 99\nen0: 100 0 0 0 0 0 0 0 8");
        assert_eq!(first.len(), 1);
        assert!(rates.read(now, Some(first), ["↓", "↑"]).is_none());
        let next = network("en0: 300 0 0 0 0 0 0 0 2\nen1: 9999 0 0 0 0 0 0 0 8");
        let value = rates
            .read(now + Duration::from_secs(2), Some(next), ["↓", "↑"])
            .unwrap();
        assert_eq!(value.value, 100.);
        assert_eq!(value.series, vec![("en0".into(), 100.)]);
    }

    #[test]
    fn compression_and_swap_cache_are_separate_and_optional() {
        let info = "MemTotal: 8192 kB\nMemAvailable: 3072 kB\nCached: 1024 kB\nShmem: 512 kB\n\
                    SwapTotal: 4096 kB\nSwapFree: 1024 kB\nSwapCached: 256 kB";
        let ram = memory(info).unwrap();
        assert_eq!(ram.text, "5.0 MiB");
        assert_eq!(ram.stats[1], ("Available", "3.0 MiB".into()));
        assert_eq!(ram.stats[2], ("Cached", "1.0 MiB".into()));
        assert_eq!(ram.stats[3], ("Shared", "512 KiB".into()));
        assert_eq!(ram.hardware[1], ("In use", "3.0 MiB".into()));
        assert_eq!(ram.hardware.last().unwrap(), &("Cached", "256 KiB".into()));
        let ram = memory(&format!("{info}\nZswap: 128 kB\nZswapped: 768 kB")).unwrap();
        assert_eq!(ram.hardware[4], ("Zswap pool", "128 KiB".into()));
        assert_eq!(ram.hardware[5], ("Before compression", "768 KiB".into()));
        assert!(memory("MemTotal: 1 kB\nMemAvailable: 2 kB").is_none());
    }

    #[test]
    fn zram_uses_compressed_data_bytes_and_stays_out_of_disk_rates() {
        let root = std::env::temp_dir().join(format!("a5os-monitor-block-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        assert_eq!(disks(&root).unwrap().1, None);
        for (name, data) in [("zram0", "8192 2500 4096"), ("zram1", "4096 1200 4096")] {
            let path = root.join(name);
            fs::create_dir(&path).unwrap();
            fs::write(path.join("mm_stat"), data).unwrap();
        }
        let (devices, compressed) = disks(&root).unwrap();
        assert!(devices.is_empty());
        assert_eq!(compressed, Some(3700));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn busy_time_uses_peak_drive_and_ignores_resets_and_hotplug() {
        let mut rates = Rates::default();
        let now = Instant::now();
        let mut sample = |seconds, ms: &[u64]| {
            let devices = ms
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    let io = disk_io(&format!("0 0 0 0 0 0 0 0 0 {value} 9999")).unwrap();
                    (format!("disk{i}"), io)
                })
                .collect();
            rates.read(
                now + Duration::from_secs(seconds),
                Some(devices),
                ["Read", "Write"],
            )
        };
        assert!(sample(0, &[100, 100]).is_none());
        let next = sample(2, &[600, 1600, 10000]).unwrap();
        assert_eq!(next.stats[2], ("Active time (busiest)", "75.0%".into()));
        assert_eq!(sample(3, &[5, 6]).unwrap().stats.len(), 2);
        assert_eq!(sample(4, &[1010]).unwrap().stats[2].1, "100.0%");
    }

    #[test]
    fn gpu_omits_unsupported_channels_and_invalid_memory() {
        let gpu = graphics(crate::gpu::Sample {
            usage: 20,
            memory_activity: Some(87),
            encode: Some(0),
            decode: Some(101),
            vram: Some((100, 99)),
            source: "NVIDIA",
            ..Default::default()
        });
        assert_eq!(gpu.value, 20.);
        assert_eq!(
            gpu.series,
            [("Memory activity".into(), 87.), ("Video encode".into(), 0.)]
        );
        assert_eq!(gpu.hardware, [("Source", "NVIDIA".into())]);
    }
}

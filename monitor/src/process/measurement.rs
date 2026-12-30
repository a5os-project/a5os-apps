use super::*;

#[test]
#[ignore = "Creates 600 synthetic proc directories for local timing"]
fn measure_fixture() {
    let root = std::env::temp_dir().join(gtk::glib::uuid_string_random());
    for idx in 0..600 {
        let pid = 100 + idx;
        let app = idx / 6;
        let ppid = if idx % 6 == 0 { 1 } else { pid - idx % 6 };
        let name = if idx % 6 == 0 {
            format!("Editor{app}")
        } else {
            "Worker".into()
        };
        let path = root.join(pid.to_string());
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("stat"),
            format!("{pid} ({name}) S {ppid} 0 0 0 0 0 0 0 0 0 20 3 0 0 0 0 0 0 {pid} 0 8"),
        )
        .unwrap();
        let leader = pid - idx % 6;
        let scope = format!("app-gnome-Editor{app}-{leader}.scope");
        fs::write(
            path.join("cgroup"),
            format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{scope}\n"),
        )
        .unwrap();
        fs::write(
            path.join("io"),
            "rchar: 10\nwchar: 20\nsyscr: 10\nsyscw: 32\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 0\n",
        )
        .unwrap();
    }
    let mut sampler = Processes {
        extras: Extras {
            disk: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut times = Vec::new();
    for _ in 0..31 {
        let start = std::time::Instant::now();
        let (groups, n) = sampler.sample(&root, Some(500), Mode::Processes).unwrap();
        let t = start.elapsed();
        assert_eq!(n, 600);
        assert_eq!(groups.len(), 100);
        assert!(groups.iter().all(|g| g.children.len() == 6));
        let expected = (!times.is_empty()).then_some(0.);
        assert!(
            groups
                .iter()
                .all(|g| g.summary.read_bps == expected && g.summary.write_bps == expected)
        );
        if times.is_empty() {
            println!(
                "600 synthetic tasks, 100 GNOME scopes, each with one distinct Editor and five same-name Worker helpers. Cached files. Groups={} largest={} first sample={t:?}",
                groups.len(),
                groups.iter().map(|g| g.children.len()).max().unwrap()
            );
        }
        times.push(t);
    }
    times.remove(0);
    times.sort();
    println!(
        "30 warm samples, median={:?} p95={:?}",
        times[15], times[28]
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "Reads live proc counters for local timing, prints only aggregate timings"]
fn measure_live() {
    for disk in [false, true] {
        let mut sampler = Processes::default();
        sampler.extras.disk = disk;
        let mut times = Vec::new();
        for _ in 0..31 {
            let start = Instant::now();
            let (_, count) = sampler
                .sample(Path::new("/proc"), Some(500), Mode::Processes)
                .unwrap();
            let time = start.elapsed();
            if times.is_empty() {
                println!("{count} live tasks, disk={disk} first sample={time:?}");
            }
            times.push(time);
        }
        times.remove(0);
        times.sort();
        println!(
            "30 warm samples, median={:?} p95={:?}",
            times[15], times[28]
        );
    }
}

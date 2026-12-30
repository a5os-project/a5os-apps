//! One local snapshot per explicit request. Run only on a worker.
use crate::process::{Mode, Processes};
use gtk::{gio, glib};
use std::{collections::HashMap, fs, path::Path};

pub(super) struct Consumer {
    pub name: String,
    pub user: String,
    pub count: usize,
    pub memory: String,
}

fn memory(root: &Path) -> Vec<Consumer> {
    let Ok((mut groups, _)) = Processes::default().sample(root, None, Mode::Processes) else {
        return Vec::new();
    };
    groups.retain(|group| group.summary.rss > 0);
    groups.sort_unstable_by_key(|group| std::cmp::Reverse(group.summary.rss));
    groups
        .into_iter()
        .take(3)
        .map(|group| Consumer {
            name: group.summary.owner.name,
            user: group.summary.user,
            count: group.children.len().max(1),
            memory: group.summary.memory,
        })
        .collect()
}

// The same core or package may be visible on multiple CPUs. Compare each
// counter with itself and never sum them or infer throttling from clock speed.
#[derive(Default)]
pub(super) struct Thermal(HashMap<(u32, &'static str), u64>);

impl Thermal {
    fn read(root: &Path) -> Self {
        let mut counters = HashMap::new();
        if let Ok(entries) = fs::read_dir(root) {
            for cpu in entries.flatten() {
                let name = cpu.file_name();
                let Some(id) = name
                    .to_str()
                    .and_then(|s| s.strip_prefix("cpu"))
                    .and_then(|s| s.parse::<u32>().ok())
                else {
                    continue;
                };
                for field in ["core_throttle_count", "package_throttle_count"] {
                    let path = cpu.path().join("thermal_throttle").join(field);
                    if let Ok(text) = fs::read_to_string(path)
                        && let Ok(count) = text.trim().parse()
                    {
                        counters.insert((id, field), count);
                    }
                }
            }
        }
        Self(counters)
    }

    pub fn report(&self, previous: &Self) -> &'static str {
        if self.0.is_empty() {
            "This system does not expose readable CPU throttling counters."
        } else if self
            .0
            .iter()
            .any(|(id, count)| previous.0.get(id).is_some_and(|old| count > old))
        {
            "The CPU slowed down to cool off since the last check. If this keeps happening, check airflow and cooling."
        } else if self.0.values().any(|&count| count > 0) {
            "The CPU has throttled since boot. Refresh to check for new events."
        } else {
            "No thermal throttling recorded by the available CPU counters."
        }
    }
}

type Inhibitor = (String, String, String, String, u32, u32);

pub(super) struct Sleep {
    pub who: String,
    pub effect: &'static str,
    pub reason: String,
}

fn plain(text: &str) -> String {
    text.chars()
        .take(160)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn inhibitors(rows: Vec<Inhibitor>) -> Vec<Sleep> {
    let mut list = Vec::new();
    for (what, who, why, mode, _, pid) in rows {
        let sleep = what.split(':').any(|s| s == "sleep");
        let idle = what.split(':').any(|s| s == "idle");
        let effect = match mode.as_str() {
            "block" if sleep => "Blocks sleep",
            "block-weak" if sleep => "Can block sleep",
            "block" | "block-weak" if idle => "Inhibits idle actions",
            "delay" if sleep => "Delays sleep",
            _ => continue,
        };
        list.push(Sleep {
            who: if who.trim().is_empty() {
                format!("PID {pid}")
            } else {
                plain(&who)
            },
            effect,
            reason: plain(&why),
        });
    }
    list.sort_by_key(|row| row.effect == "Delays sleep");
    list
}

fn sleep(cancel: &gio::Cancellable) -> Option<Vec<Sleep>> {
    let bus = gio::bus_get_sync(gio::BusType::System, Some(cancel)).ok()?;
    let reply = bus
        .call_sync(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "ListInhibitors",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            Some(cancel),
        )
        .ok()?;
    let (rows,) = reply.get::<(Vec<Inhibitor>,)>()?;
    Some(inhibitors(rows))
}

pub(super) struct Snapshot {
    pub consumers: Vec<Consumer>,
    pub thermal: Thermal,
    pub sleep: Option<Vec<Sleep>>,
    pub timestamp: String,
}

pub(super) fn collect(cancel: gio::Cancellable) -> Snapshot {
    Snapshot {
        timestamp: glib::DateTime::now_local()
            .and_then(|now| now.format("%X"))
            .map(|s| format!("Checked at {s}"))
            .unwrap_or_default(),
        consumers: memory(Path::new("/proc")),
        thermal: Thermal::read(Path::new("/sys/devices/system/cpu")),
        sleep: sleep(&cancel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_ranks_groups_and_ignores_exited_tasks() {
        let root = std::env::temp_dir().join(glib::uuid_string_random());
        assert!(memory(&root).is_empty());
        for (pid, name, pages) in [
            (1, "A", 4),
            (2, "B", 6),
            (3, "A", 4),
            (4, "C", 5),
            (5, "D", 1),
        ] {
            let path = root.join(pid.to_string());
            fs::create_dir_all(&path).unwrap();
            let stat = format!("{pid} ({name}) S 0 0 0 0 0 0 0 0 0 0 0 3 0 0 0 0 0 0 2 0 {pages}");
            fs::write(path.join("stat"), stat).unwrap();
        }
        fs::create_dir(root.join("6")).unwrap();
        let top = memory(&root);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(
            top.iter()
                .map(|app| (app.name.as_str(), app.count))
                .collect::<Vec<_>>(),
            [("A", 2), ("B", 1), ("C", 1)]
        );
    }

    #[test]
    fn thermal_requires_an_increase_on_the_same_counter() {
        let root = std::env::temp_dir().join(glib::uuid_string_random());
        let cpu = root.join("cpu0/thermal_throttle");
        fs::create_dir_all(&cpu).unwrap();
        let file = cpu.join("core_throttle_count");
        fs::write(&file, "bad").unwrap();
        let missing = Thermal::read(&root);
        assert!(missing.report(&missing).contains("does not expose"));
        fs::write(&file, "0\n").unwrap();
        let zero = Thermal::read(&root);
        assert!(zero.report(&missing).starts_with("No thermal"));
        fs::write(&file, "3\n").unwrap();
        let recent = Thermal::read(&root);
        fs::remove_dir_all(root).unwrap();
        assert!(recent.report(&missing).contains("since boot"));
        assert!(recent.report(&zero).contains("last check"));
        assert!(!recent.report(&recent).contains("last check"));
        assert!(!zero.report(&recent).contains("last check"));
    }

    #[test]
    fn sleep_distinguishes_delays_idle_and_unrelated_locks() {
        let row = |what: &str, mode: &str| {
            (
                what.into(),
                String::new(),
                "a\nb".into(),
                mode.into(),
                1000,
                77,
            )
        };
        let rows = inhibitors(vec![
            row("shutdown:sleep", "delay"),
            row("shutdown", "block"),
            row("handle-sleep-key", "block"),
            row("sleep", "block"),
            row("idle", "block"),
            row("sleep", "block-weak"),
        ]);
        assert_eq!(
            rows.iter().map(|row| row.effect).collect::<Vec<_>>(),
            [
                "Blocks sleep",
                "Inhibits idle actions",
                "Can block sleep",
                "Delays sleep"
            ]
        );
        assert_eq!(rows[0].who, "PID 77");
        assert_eq!(rows[0].reason, "a b");
    }
}

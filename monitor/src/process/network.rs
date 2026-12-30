//! systemd exposes IPAccounting for system units. A unit measurement belongs
//! only to a row covering that exact set of tasks. Never assign its traffic to
//! each helper, or use /proc/PID/net/dev (network namespace totals).
use super::{Counters, Group, Mode, Process, Row, application::system_unit};
use std::{
    collections::HashMap,
    fmt::Write,
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

pub trait TrafficSource: Send {
    fn closed(&self) -> bool;
    fn counters(&self, path: &str, interface: &str, deadline: Instant) -> Option<Counters>;
}

type Member = (u32, u64, u32); // PID, start, UID

#[derive(Default)]
pub(super) struct Network {
    units: HashMap<u32, (String, Vec<Member>)>,
    previous: HashMap<String, Observation>,
    bus: Option<Box<dyn TrafficSource>>,
}

struct Observation {
    at: Instant,
    reading: Option<(u64, Vec<Member>, Counters)>,
}

impl Network {
    pub(super) fn index(&mut self, processes: &[Process], mode: Mode) {
        self.units.clear();
        if mode == Mode::History {
            self.previous.clear();
            return;
        }
        let mut units = HashMap::<&str, Vec<Member>>::new();
        for p in processes {
            if let Some(unit) = system_unit(&p.cgroup) {
                units.entry(unit).or_default().push((
                    p.target.pid,
                    p.target.start,
                    p.target.owner.uid,
                ));
            }
        }
        // Keep a deterministic subset even if hundreds of transient units
        // appear between samples. Never truncate the membership of a unit.
        let mut units: Vec<_> = units.into_iter().collect();
        units.sort_unstable_by_key(|(name, _)| *name);
        units.truncate(512);
        self.previous.retain(|name, _| {
            units
                .binary_search_by_key(&name.as_str(), |(n, _)| *n)
                .is_ok()
        });
        for (name, mut members) in units {
            members.sort_unstable();
            self.units.insert(members[0].0, (name.to_owned(), members));
        }
    }

    pub(super) fn populate(&mut self, groups: &mut [Group], mode: Mode, connect: super::Connect) {
        if self.units.is_empty() {
            return;
        }
        let mut eligible = Vec::new();
        for group in groups {
            if mode == Mode::Users {
                for child in &mut group.children {
                    eligible.push((child, &[][..]));
                }
            } else {
                eligible.push((&mut group.summary, group.children.as_slice()));
            }
        }
        let mut tasks: Vec<_> = eligible
            .into_iter()
            .filter_map(|(row, children)| {
                let first = children.first().unwrap_or(row).target.as_ref()?.pid;
                let (name, members) = self.units.get(&first)?;
                if members.len() != children.len().max(1)
                    || !children.iter().zip(members).all(|(child, member)| {
                        child.target.as_ref().is_some_and(|t| t.pid == member.0)
                    })
                {
                    return None;
                }
                let old = self.previous.get(name);
                if old.is_some_and(|o| {
                    o.reading.is_none() && o.at.elapsed() < Duration::from_secs(60)
                }) {
                    return None;
                }
                Some((old.map(|o| o.at), name, members, row))
            })
            .collect();
        if tasks.is_empty() {
            return;
        }
        // A bounded number of read-only requests on the existing sampler
        // worker. Rotate by last probe and cache unavailable units for a minute.
        tasks.sort_unstable_by_key(|task| task.0);
        if self.bus.as_ref().is_none_or(|b| b.closed()) {
            self.bus = connect();
        }
        let Some(bus) = &self.bus else { return };
        let deadline = Instant::now() + Duration::from_millis(6);
        for (_, name, members, row) in tasks.into_iter().take(12) {
            if Instant::now() >= deadline {
                break;
            }
            let interface = if name.ends_with(".service") {
                "org.freedesktop.systemd1.Service"
            } else {
                "org.freedesktop.systemd1.Scope"
            };
            let reading = bus
                .counters(&unit_path(name), interface, deadline)
                .and_then(|bytes| {
                    let root = Path::new("/sys/fs/cgroup/system.slice").join(name);
                    let inode = exact_unit(&root, members)?;
                    Some((inode, members.clone(), bytes))
                });
            let observation = Observation {
                at: Instant::now(),
                reading,
            };
            if let Some(last) = self.previous.get(name) {
                observation.apply(last, row);
            }
            self.previous.insert(name.clone(), observation);
        }
    }
}

impl Observation {
    fn apply(&self, last: &Self, row: &mut Row) {
        if let (Some((inode, members, bytes)), Some((old_inode, old_members, old_bytes))) =
            (&self.reading, &last.reading)
            && inode == old_inode
            && members == old_members
        {
            (row.rx_bps, row.tx_bps) = bytes.rates(*old_bytes, (self.at - last.at).as_secs_f64());
        }
    }
}

fn exact_unit(root: &Path, members: &[Member]) -> Option<u64> {
    let inode = root.metadata().ok()?.ino();
    let stat = fs::read_to_string(root.join("cgroup.stat")).ok()?;
    if !stat.lines().any(|line| line == "nr_descendants 0") {
        return None;
    }
    let mut pids = fs::read_to_string(root.join("cgroup.procs"))
        .ok()?
        .lines()
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    pids.sort_unstable();
    if !pids.iter().copied().eq(members.iter().map(|m| m.0)) {
        return None;
    }
    Some(inode)
}

fn unit_path(unit: &str) -> String {
    let mut path = String::from("/org/freedesktop/systemd1/unit/");
    for (i, byte) in unit.bytes().enumerate() {
        if byte.is_ascii_alphabetic() || (i > 0 && byte.is_ascii_digit()) {
            path.push(byte as char);
        } else {
            write!(path, "_{byte:02x}").unwrap();
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::OwnerName;

    #[test]
    fn only_a_complete_leaf_unit_can_supply_a_rate() {
        assert_eq!(
            unit_path("example-app@1.service"),
            "/org/freedesktop/systemd1/unit/example_2dapp_401_2eservice"
        );
        let root = std::env::temp_dir().join(gtk::glib::uuid_string_random());
        fs::create_dir(&root).unwrap();
        fs::write(root.join("cgroup.stat"), "nr_descendants 0\n").unwrap();
        fs::write(root.join("cgroup.procs"), "14\n11\n").unwrap();
        let members = [(11, 5, 7), (14, 6, 7)];
        assert!(exact_unit(&root, &members).is_some());
        assert!(exact_unit(&root, &members[..1]).is_none());
        fs::write(root.join("cgroup.stat"), "nr_descendants 1\n").unwrap();
        assert!(exact_unit(&root, &members).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn network_deltas_require_stable_members_and_cgroup_identity() {
        let start = Instant::now();
        let observation = |seconds, inode, member| Observation {
            at: start + Duration::from_secs(seconds),
            reading: Some((
                inode,
                vec![member],
                Counters {
                    received: Some(50 + seconds * 100),
                    sent: Some(90 - seconds),
                },
            )),
        };
        let row = || {
            Row::new(
                OwnerName {
                    uid: 7,
                    name: "example".into(),
                },
                None,
                0.,
                0,
                String::new(),
                7,
            )
        };
        let last = observation(0, 3, (11, 5, 7));
        let mut stable = row();
        observation(2, 3, (11, 5, 7)).apply(&last, &mut stable);
        assert_eq!((stable.rx_bps, stable.tx_bps), (Some(100.), None));
        for next in [
            observation(2, 4, (11, 5, 7)),
            observation(2, 3, (11, 6, 7)),
            observation(2, 3, (11, 5, 8)),
        ] {
            let mut changed = row();
            next.apply(&last, &mut changed);
            assert_eq!((changed.rx_bps, changed.tx_bps), (None, None));
        }
    }
}

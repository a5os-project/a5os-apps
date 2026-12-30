//! Hybrid PMUs identify logical CPUs directly, unlike clocks or SMT counts.
use std::{
    fs,
    ops::RangeInclusive,
    sync::{OnceLock, RwLock},
};

type CpuList = Vec<RangeInclusive<u32>>;

fn parse_list(text: &str) -> Option<CpuList> {
    text.trim()
        .split(',')
        .map(|part| {
            let (start, end) = part.split_once('-').unwrap_or((part, part));
            let (start, end) = (start.parse().ok()?, end.parse().ok()?);
            (start <= end).then_some(start..=end)
        })
        .collect()
}

#[derive(Default)]
struct CoreKinds {
    performance: CpuList,
    efficiency: CpuList,
}

impl CoreKinds {
    fn detect() -> Self {
        let cpus = |pmu| {
            fs::read_to_string(format!("/sys/bus/event_source/devices/{pmu}/cpus"))
                .ok()
                .and_then(|s| parse_list(&s))
                .unwrap_or_default()
        };
        Self {
            performance: cpus("cpu_core"),
            efficiency: cpus("cpu_atom"),
        }
    }

    fn kind(&self, index: u32) -> Option<&'static str> {
        let includes = |list: &CpuList| list.iter().any(|range| range.contains(&index));
        match (includes(&self.performance), includes(&self.efficiency)) {
            (true, false) => Some("P"),
            (false, true) => Some("E"),
            _ => None,
        }
    }
}

static KINDS: OnceLock<RwLock<CoreKinds>> = OnceLock::new();

// Called on the sampler thread at startup and when /proc/stat changes CPU IDs.
pub(super) fn refresh() {
    if let Some(lock) = KINDS.get() {
        let kinds = CoreKinds::detect();
        if let Ok(mut cache) = lock.write() {
            *cache = kinds;
        }
    }
}

pub fn core_kind(index: u32) -> Option<&'static str> {
    KINDS
        .get_or_init(|| RwLock::new(CoreKinds::detect()))
        .read()
        .ok()?
        .kind(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_lists_handle_sparse_ids_and_ambiguous_or_missing_data() {
        let kinds = CoreKinds {
            performance: parse_list("0-3,6,9-10\n").unwrap(),
            efficiency: parse_list("4-5,10,12").unwrap(),
        };
        assert_eq!(kinds.kind(3), Some("P"));
        assert_eq!(kinds.kind(4), Some("E"));
        assert_eq!(kinds.kind(6), Some("P"));
        assert_eq!(kinds.kind(7), None);
        assert_eq!(kinds.kind(10), None);
        assert_eq!(CoreKinds::default().kind(0), None);
        for invalid in ["", "8-1", "3,4-?", "1-2,"] {
            assert!(parse_list(invalid).is_none());
        }
    }
}

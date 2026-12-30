//! Read-only per-thread CPU history and scheduling details.
use crate::{
    inspector::{
        self,
        chart::{Chart, History},
        list::{Kind, List},
    },
    process::Target,
};
use adw::prelude::*;
use gtk::glib;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::Path,
    rc::Rc,
};

pub fn show(window: &adw::ApplicationWindow, target: Target) {
    inspector::open(window, target, "Threads");
}

pub(crate) fn scheduling(root: &Path, id: u32) -> Option<String> {
    let dir = root.join("task").join(id.to_string());
    let stat = fs::read(dir.join("stat")).ok()?;
    let fields = String::from_utf8_lossy(&stat);
    let mut fields = fields.rsplit_once(')')?.1.split_ascii_whitespace();
    let priority = fields.nth(15)?.parse::<i64>().ok()?;
    let nice = fields.next()?.parse::<i64>().ok()?;
    let status = fs::read_to_string(dir.join("status")).ok()?;
    let cpus = status
        .lines()
        .find_map(|s| s.strip_prefix("Cpus_allowed_list:"))?
        .trim();
    Some(format!(
        "Priority {priority}  ·  Nice {nice}  ·  CPUs {cpus}"
    ))
}

#[derive(Default)]
struct Histories {
    by_id: HashMap<u32, (History, bool)>,
}

impl Histories {
    fn update(&mut self, rows: &[[String; 4]]) {
        // Mark surviving threads in place so their histories and the map
        // backing storage stay put between samples.
        for row in rows {
            let Ok(id) = row[1].parse() else { continue };
            // Threads::sample emits a dash on a new (TID, start time) pair.
            // Never transfer a previous occupant's history to a reused ID.
            let (history, seen) = self.by_id.entry(id).or_default();
            *seen = true;
            if let Some(cpu) = row[3].strip_suffix('%').and_then(|v| v.parse::<f64>().ok()) {
                history.push(cpu);
            } else {
                *history = History::default();
            }
        }
        self.by_id.retain(|_, (_, seen)| std::mem::take(seen));
    }
}

pub(crate) struct Threads {
    pub table: Rc<List>,
    chart: Chart,
    selected: Cell<Option<u32>>,
    histories: RefCell<Histories>,
}

impl Threads {
    pub fn new(dialog: &adw::Dialog, wake: &inspector::Wake) -> Rc<Self> {
        let table = List::new(Kind::Threads, dialog);
        let chart = Chart::new("Thread CPU", true, true);
        chart.view.set_vexpand(false);
        chart.title.set_max_width_chars(26);
        table.page.append(&chart.view);
        let view = Rc::new(Self {
            table,
            chart,
            selected: Cell::new(None),
            histories: RefCell::default(),
        });
        view.table.on_activate(glib::clone!(
            #[weak]
            view,
            #[strong]
            wake,
            move |id| {
                let id = id.parse().ok();
                if view.selected.replace(id) != id {
                    wake.notify();
                }
            }
        ));
        view
    }

    pub fn unavailable(&self) {
        self.table.unavailable();
        self.chart.view.set_visible(false);
    }

    pub fn selected(&self) -> Option<u32> {
        self.selected.get()
    }

    pub fn update(&self, rows: Vec<[String; 4]>, scheduling: Option<(u32, String)>) {
        self.histories.borrow_mut().update(&rows);
        let row = self
            .selected()
            .and_then(|id| {
                let id = id.to_string();
                rows.iter().find(|r| r[1] == id)
            })
            .or_else(|| rows.first());
        if let Some(row) = row
            && let Ok(id) = row[1].parse()
        {
            if row[3] != "—" {
                self.selected.set(Some(id));
            }
            self.chart.title.set_label(&format!("{} · {id}", row[0]));
            let detail = scheduling
                .filter(|(tid, _)| *tid == id)
                .map(|(_, text)| text);
            self.chart
                .detail
                .set_label(detail.as_deref().unwrap_or("—"));
            self.chart.detail.set_tooltip_text(detail.as_deref());
            self.chart
                .set_history(&self.histories.borrow().by_id[&id].0);
            self.chart.view.set_visible(true);
        } else {
            self.chart.view.set_visible(false);
        }
        let partial = rows.len() >= 4096;
        self.table.update(rows, partial);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_follows_the_tid_and_resets_on_reuse_or_exit() {
        let row = |id: &str, cpu: &str| ["worker".into(), id.into(), "Running".into(), cpu.into()];
        let mut data = Histories::default();
        data.update(&[row("11", "5.0%"), row("22", "2.0%")]);
        data.update(&[row("22", "7.0%"), row("11", "—")]);
        let mut expected = History::default();
        expected.push(2.);
        expected.push(7.);
        assert_eq!(data.by_id[&22].0, expected);
        assert_eq!(data.by_id[&11].0, History::default());
        data.update(&[]);
        assert!(data.by_id.is_empty());
    }
}

mod cells;

use crate::process::{self, Group, Mode, OwnerName, Row, Target};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    accessible::Property,
    gio, glib,
};
use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    collections::{HashMap, HashSet},
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Name,
    Owner,
    Pid,
    Cpu,
    Memory,
    Vram,
    Read,
    Write,
    Receive,
    Send,
    Actions,
}

use Column::*;
const COLUMNS: [(Column, &str, i32); 11] = [
    (Name, "Name", 146),
    (Owner, "Owner", 82),
    (Pid, "PID", 80),
    (Cpu, "CPU", 80),
    (Memory, "Memory", 110),
    (Vram, "GPU memory", 124),
    (Read, "Read", 116),
    (Write, "Write", 116),
    (Receive, "Receive", 116),
    (Send, "Send", 116),
    (Actions, "", 90),
];

const METRICS: usize = Actions as usize - Cpu as usize;

impl Column {
    fn value(self, row: &Row) -> Option<f64> {
        match self {
            Cpu => Some(row.cpu),
            Memory => Some(row.rss as f64),
            Vram => row.vram.map(|bytes| bytes as f64),
            Read => row.read_bps,
            Write => row.write_bps,
            Receive => row.rx_bps,
            Send => row.tx_bps,
            _ => None,
        }
    }

    fn compare(self, a: &Row, b: &Row, descending: bool) -> Ordering {
        let order = match self {
            Name => a
                .owner
                .name
                .chars()
                .flat_map(char::to_lowercase)
                .cmp(b.owner.name.chars().flat_map(char::to_lowercase)),
            Owner => a.user.cmp(&b.user),
            Pid => match (&a.target, &b.target) {
                (Some(a), Some(b)) => a.pid.cmp(&b.pid),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                _ => Ordering::Equal,
            },
            Cpu => a.cpu.total_cmp(&b.cpu).then(a.rss.cmp(&b.rss)),
            Memory => a.rss.cmp(&b.rss),
            _ => match (self.value(a), self.value(b)) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                (None, Some(_)) => return Ordering::Greater,
                (Some(_), None) => return Ordering::Less,
                _ => Ordering::Equal,
            },
        };
        (if descending { order.reverse() } else { order })
            .then_with(|| a.owner.name.cmp(&b.owner.name))
            .then_with(|| a.owner.uid.cmp(&b.owner.uid))
            .then_with(|| {
                a.target
                    .as_ref()
                    .map(|t| t.pid)
                    .cmp(&b.target.as_ref().map(|t| t.pid))
            })
    }
}

struct Entry {
    row: Rc<Row>,
    search: String,
    children: Vec<Entry>,
}

impl From<Group> for Entry {
    fn from(group: Group) -> Self {
        Self {
            row: Rc::new(group.summary),
            search: group.search,
            children: group
                .children
                .into_iter()
                .map(|row| Self {
                    search: row.owner.name.to_lowercase(),
                    row: Rc::new(row),
                    children: Vec::new(),
                })
                .collect(),
        }
    }
}

struct Item {
    row: Rc<Row>,
    expanded: bool,
    child: bool,
    group: bool,
}

impl Item {
    fn matches(&self, row: &Row) -> bool {
        self.row.target == row.target && (row.target.is_some() || self.row.owner == row.owner)
    }
}

// Reuse positions across samples so GTK can keep its scroll anchor. Only
// allocated cells register renderers, and filtering reuses the sampled rows.
type Render = Rc<dyn Fn(&Item)>;
struct Slot {
    data: Item,
    cells: Vec<(Column, Render)>,
}

impl Slot {
    fn update(&mut self, data: Item, changed_peaks: &[bool; METRICS]) {
        let old = std::mem::replace(&mut self.data, data);
        if self.cells.is_empty() {
            return;
        }
        let item = &self.data;
        let same_row = old.matches(&item.row) && old.row.owner == item.row.owner;
        for (key, render) in &self.cells {
            // Labels, icons and accessible action names rarely change in place.
            let changed = match key {
                Name => !same_row || old.child != item.child || old.expanded != item.expanded,
                Actions => !same_row,
                Owner => old.row.user != item.row.user,
                Pid => old.row.id != item.row.id,
                _ => {
                    let value = key.value(&item.row);
                    key.value(&old.row) != value
                        || (value.is_some_and(|v| v > 0.)
                            && changed_peaks[*key as usize - Cpu as usize])
                }
            };
            if changed {
                render(item);
            }
        }
    }
}

// GTK animates the text caret even when the user is only watching live
// readings. Keep keyboard search immediate without focusing an empty entry.
pub(crate) fn type_to_search(page: &gtk::Box, search: &gtk::SearchEntry) {
    page.set_focusable(true);
    search.set_key_capture_widget(Some(page));
    search.connect_search_started(|entry| {
        entry.grab_focus();
        entry.set_position(-1);
    });
}

pub struct Table {
    pub view: gtk::Box,
    pub search: gtk::SearchEntry,
    count: gtk::Label,
    total: Cell<usize>,
    pub pending: Cell<bool>,
    mode: Cell<Mode>,
    empty: gtk::Label,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    list: gtk::ColumnView,
    columns: Vec<gtk::ColumnViewColumn>,
    checks: Vec<gtk::CheckButton>,
    groups: RefCell<Vec<Entry>>,
    expanded: RefCell<HashSet<OwnerName>>,
    icons: RefCell<HashMap<String, gio::Icon>>,
    peaks: Cell<[f64; METRICS]>,
}

impl Table {
    pub fn new(window: &adw::ApplicationWindow) -> Rc<Self> {
        let view = gtk::Box::new(Vertical, 0);
        let toolbar = gtk::Box::new(Horizontal, 10);
        let count = gtk::Label::new(None);
        count.add_css_class("a5os-muted");
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search name or PID")
            .hexpand(true)
            .build();
        type_to_search(&view, &search);
        search.update_property(&[Property::Label("Search by process name or PID")]);
        toolbar.append(&search);
        toolbar.append(&count);
        toolbar.set_margin_bottom(12);
        view.append(&toolbar);

        let body = gtk::Box::new(Vertical, 0);
        body.set_css_classes(&["a5os-card", "processes"]);
        view.append(&body);
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::SingleSelection::builder()
            .autoselect(false)
            .can_unselect(true)
            .model(&store)
            .build();
        let list = gtk::ColumnView::new(Some(selection.clone()));
        list.set_reorderable(false);
        let popover = gtk::Popover::new();
        let menu = gtk::Box::new(Vertical, 4);
        menu.add_css_class("column-options");
        popover.set_child(Some(&menu));
        let button = gtk::MenuButton::builder()
            .icon_name("view-dual-symbolic")
            .tooltip_text("Choose Columns")
            .css_classes(["flat", "a5os-icon-button"])
            .popover(&popover)
            .build();
        button.update_property(&[Property::Label("Choose Columns")]);
        toolbar.append(&button);
        let columns = COLUMNS
            .map(|(key, title, width)| {
                let column = gtk::ColumnViewColumn::builder()
                    .title(title)
                    .fixed_width(width)
                    .expand(key == Name)
                    .resizable(key != Actions)
                    .build();
                if key != Actions {
                    column.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
                        let a = a
                            .downcast_ref::<glib::BoxedAnyObject>()
                            .unwrap()
                            .borrow::<Slot>();
                        let b = b
                            .downcast_ref::<glib::BoxedAnyObject>()
                            .unwrap()
                            .borrow::<Slot>();
                        key.compare(&a.data.row, &b.data.row, false).into()
                    })));
                }
                list.append_column(&column);
                column
            })
            .to_vec();
        let checks = COLUMNS
            .map(|(key, title, _)| {
                let check = gtk::CheckButton::with_label(title);
                check.set_active(!matches!(key, Vram | Read | Write | Receive | Send));
                if !matches!(key, Name | Actions) {
                    menu.append(&check);
                }
                check
            })
            .to_vec();
        let reset = gtk::Button::with_label("Reset Columns");
        menu.append(&gtk::Separator::new(Horizontal));
        menu.append(&reset);
        list.sort_by_column(Some(&columns[Cpu as usize]), gtk::SortType::Descending);
        let empty = gtk::Label::builder()
            .label("Reading processes…")
            .vexpand(true)
            .css_classes(["a5os-muted"])
            .build();
        let this = Rc::new(Self {
            view,
            search,
            count,
            total: Cell::new(0),
            pending: Cell::new(true),
            mode: Cell::new(Mode::Processes),
            empty,
            store,
            selection,
            list,
            columns,
            checks,
            groups: RefCell::default(),
            expanded: RefCell::default(),
            icons: RefCell::default(),
            peaks: Cell::default(),
        });
        for (key, _, _) in COLUMNS {
            this.columns[key as usize].set_factory(Some(&cells::factory(key, &this, window)));
            this.checks[key as usize].connect_toggled(glib::clone!(
                #[weak]
                this,
                move |_| this.configure()
            ));
        }
        this.configure();
        reset.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| {
                for (key, _, width) in COLUMNS {
                    this.columns[key as usize].set_fixed_width(width);
                    this.checks[key as usize]
                        .set_active(!matches!(key, Vram | Read | Write | Receive | Send));
                }
            }
        ));
        this.list.sorter().unwrap().connect_changed(glib::clone!(
            #[weak]
            this,
            move |_, _| this.sort()
        ));
        this.list.connect_activate(glib::clone!(
            #[weak]
            this,
            #[weak]
            window,
            move |_, index| {
                let Some(row) = this.row(index) else { return };
                if let Some(target) = &row.target {
                    crate::inspector::show(&window, target.clone());
                } else if this.mode.get() != Mode::History {
                    this.toggle(&row.owner);
                }
            }
        ));
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .min_content_height(156)
            .child(&this.list)
            .build();
        let content = gtk::Overlay::new();
        content.set_child(Some(&scroll));
        content.add_overlay(&this.empty);
        body.append(&content);
        this.search.connect_changed(glib::clone!(
            #[weak]
            this,
            move |_| {
                this.refresh();
                scroll.vadjustment().set_value(0.);
            }
        ));
        this.search.connect_stop_search(glib::clone!(
            #[weak]
            this,
            move |entry| {
                entry.set_text("");
                this.view.grab_focus();
            }
        ));
        // Avoid indexing desktop files during startup on the graphs page.
        let started = Cell::new(false);
        this.view.connect_map(glib::clone!(
            #[weak]
            this,
            move |_| {
                if !started.replace(true) {
                    cells::load_icons(&this);
                }
            }
        ));
        this
    }

    fn row(&self, index: u32) -> Option<Rc<Row>> {
        let obj = self
            .store
            .item(index)
            .and_downcast::<glib::BoxedAnyObject>()?;
        Some(obj.borrow::<Slot>().data.row.clone())
    }

    fn toggle(&self, owner: &OwnerName) {
        if !self.expanded.borrow_mut().remove(owner) {
            self.expanded.borrow_mut().insert(owner.clone());
        }
        self.refresh();
    }

    pub fn extras(&self) -> process::Extras {
        let shown = |key: Column| self.columns[key as usize].is_visible();
        process::Extras {
            vram: shown(Vram),
            disk: shown(Read) || shown(Write),
            network: shown(Receive) || shown(Send),
        }
    }

    fn configure(&self) {
        let history = self.mode.get() == Mode::History;
        for (key, title, _) in COLUMNS {
            let column = &self.columns[key as usize];
            let check = &self.checks[key as usize];
            let title = match (history, key) {
                (true, Cpu) => "Time",
                (true, Memory) => "Peak RSS",
                _ => title,
            };
            column.set_title(Some(title));
            check.set_label(Some(title));
            let available = !history || matches!(key, Name | Owner | Cpu | Memory);
            check.set_visible(available);
            column.set_visible(available && check.is_active());
        }
        if let Some(column) = self.sorter().primary_sort_column()
            && !column.is_visible()
        {
            self.list.sort_by_column(None, gtk::SortType::Ascending);
            self.list
                .sort_by_column(Some(&self.columns[Name as usize]), gtk::SortType::Ascending);
        }
    }

    fn sorter(&self) -> gtk::ColumnViewSorter {
        self.list.sorter().and_downcast().unwrap()
    }

    pub fn switch(&self, mode: Mode) {
        if self.mode.replace(mode) == mode {
            return;
        }
        self.pending.set(true);
        self.total.set(0);
        self.groups.borrow_mut().clear();
        self.expanded.borrow_mut().clear();
        self.search.set_text("");
        self.count.set_label("");
        self.search.set_placeholder_text(Some(match mode {
            Mode::History => "Search name",
            Mode::Users => "Search owner or process",
            _ => "Search name or PID",
        }));
        self.store.remove_all();
        self.empty.set_label("Reading processes…");
        self.empty.set_visible(true);
        self.configure();
    }

    pub fn load(&self, groups: Vec<Group>, count: usize) {
        self.pending.set(false);
        self.total.set(if self.mode.get() == Mode::Users {
            groups.len()
        } else {
            count
        });
        self.empty.set_label(if count == 0 {
            "Process information unavailable"
        } else {
            "No matching processes"
        });
        self.expanded.borrow_mut().retain(|owner| {
            groups
                .iter()
                .any(|g| !g.children.is_empty() && g.summary.owner == *owner)
        });
        self.groups
            .replace(groups.into_iter().map(Entry::from).collect());
        self.sort();
    }

    // Sort once per sample or header change. Typing and expanding only filter.
    fn sort(&self) {
        let sorter = self.sorter();
        let Some(primary) = sorter.primary_sort_column() else {
            self.refresh();
            return;
        };
        let key = COLUMNS[self.columns.iter().position(|col| *col == primary).unwrap()].0;
        let descending = sorter.primary_sort_order() == gtk::SortType::Descending;
        let compare = |a: &Entry, b: &Entry| key.compare(&a.row, &b.row, descending);
        let mut groups = self.groups.borrow_mut();
        groups.sort_unstable_by(compare);
        for group in groups.iter_mut() {
            group.children.sort_unstable_by(compare);
        }
        drop(groups);
        self.refresh();
    }

    fn refresh(&self) {
        let query = self.search.text().trim().to_lowercase();
        let groups = self.groups.borrow();
        let expanded = self.expanded.borrow();
        let mut items = Vec::with_capacity(groups.len());
        let mut hits = 0;
        for group in groups.iter() {
            let open = expanded.contains(&group.row.owner);
            let whole = query.is_empty()
                || group.search.contains(&query)
                || group.row.target.is_some() && group.row.id == query;
            if whole {
                hits += if self.mode.get() == Mode::Processes {
                    group.children.len().max(1)
                } else {
                    1
                };
                items.push(Item {
                    row: group.row.clone(),
                    expanded: open,
                    child: false,
                    group: !group.children.is_empty(),
                });
                if !open {
                    continue;
                }
            }
            for child in &group.children {
                if whole || child.row.id == query || child.search.contains(&query) {
                    if !whole {
                        hits += 1;
                    }
                    items.push(Item {
                        row: child.row.clone(),
                        expanded: false,
                        child: whole,
                        group: false,
                    });
                }
            }
        }
        let n = self.total.get();
        let kind = match (self.mode.get(), n) {
            (Mode::History, 1) => "app",
            (Mode::History, _) => "apps",
            (Mode::Users, 1) => "owner",
            (Mode::Users, _) => "owners",
            (_, 1) => "process",
            _ => "processes",
        };
        let count = if query.is_empty() {
            format!("{n} {kind}")
        } else {
            match hits {
                1 => "1 result".into(),
                n => format!("{n} results"),
            }
        };
        self.count.set_label(&count);
        self.empty.set_visible(items.is_empty());
        let mut peaks = [0f64; METRICS];
        for item in &items {
            for (peak, (key, _, _)) in peaks.iter_mut().zip(&COLUMNS[Cpu as usize..]) {
                *peak = peak.max(key.value(&item.row).unwrap_or_default());
            }
        }
        let previous = self.peaks.replace(peaks);
        let changed_peaks = std::array::from_fn(|i| peaks[i] != previous[i]);
        let selected = self.selection.selected();
        let next = self
            .row(selected)
            .and_then(|row| items.iter().position(|item| item.matches(&row)))
            .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32);
        let kept = self.store.n_items().min(items.len() as u32);
        let mut items = items.into_iter();
        for index in 0..kept {
            let obj = self
                .store
                .item(index)
                .and_downcast::<glib::BoxedAnyObject>()
                .unwrap();
            obj.borrow_mut::<Slot>()
                .update(items.next().unwrap(), &changed_peaks);
        }
        let added: Vec<_> = items
            .map(|data| {
                glib::BoxedAnyObject::new(Slot {
                    data,
                    cells: Vec::new(),
                })
            })
            .collect();
        if !added.is_empty() || kept != self.store.n_items() {
            self.store.splice(kept, self.store.n_items() - kept, &added);
        }
        if next != selected {
            self.selection.set_selected(next);
            if next != gtk::INVALID_LIST_POSITION
                && self
                    .list
                    .state_flags()
                    .contains(gtk::StateFlags::FOCUS_WITHIN)
            {
                self.list
                    .scroll_to(next, None, gtk::ListScrollFlags::FOCUS, None);
            }
        }
    }
}

fn confirm(window: &adw::ApplicationWindow, target: Target) {
    let dialog = adw::AlertDialog::new(
        Some(&format!("End “{}”?", target.owner.name)),
        Some(&format!(
            "Process {} will receive a request to quit. Unsaved work may be lost.",
            target.pid
        )),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("end", "End Process")]);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("end", adw::ResponseAppearance::Destructive);
    dialog.connect_response(
        Some("end"),
        glib::clone!(
            #[weak]
            window,
            move |_, _| {
                let target = target.clone();
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    window,
                    async move {
                        if let Err(e) = gio::spawn_blocking(move || process::end(&target))
                            .await
                            .unwrap()
                        {
                            a5os_ui::error_dialog("Couldn’t end process", &e.to_string())
                                .present(Some(&window));
                        }
                    }
                ));
            }
        ),
    );
    dialog.present(Some(window));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pid: u32) -> Row {
        let owner = OwnerName {
            uid: 42,
            name: "worker".into(),
        };
        Row {
            target: Some(Target {
                owner: owner.clone(),
                pid,
                start: 5,
            }),
            owner,
            user: "You".into(),
            id: pid.to_string(),
            cpu: 0.,
            rss: 0,
            cpu_text: "0.0%".into(),
            memory: "0 B".into(),
            vram: None,
            read_bps: None,
            write_bps: None,
            rx_bps: None,
            tx_bps: None,
        }
    }

    #[test]
    fn peak_changes_only_redraw_nonempty_bars() {
        let item = |cpu| {
            let mut row = sample(10);
            row.cpu = cpu;
            Item {
                row: Rc::new(row),
                expanded: false,
                child: false,
                group: false,
            }
        };
        let renders = Rc::new(Cell::new(0));
        let count = renders.clone();
        let mut slot = Slot {
            data: item(0.),
            cells: vec![(Cpu, Rc::new(move |_| count.set(count.get() + 1)))],
        };
        slot.update(item(0.), &[true; METRICS]);
        assert_eq!(renders.get(), 0);
        slot.update(item(1.), &[false; METRICS]);
        slot.update(item(1.), &[true; METRICS]);
        slot.update(item(0.), &[true; METRICS]);
        assert_eq!(renders.get(), 3);
    }

    #[test]
    fn unavailable_rates_follow_idle_and_active_in_either_direction() {
        let unknown = sample(10);
        let mut idle = sample(11);
        idle.rx_bps = Some(0.);
        let mut active = sample(12);
        active.rx_bps = Some(1024.);
        for down in [false, true] {
            let mut rows = [&unknown, &idle, &active];
            rows.sort_by(|a, b| Receive.compare(a, b, down));
            assert_eq!(rows[0].rx_bps, Some(if down { 1024. } else { 0. }));
            assert_eq!(rows[2].rx_bps, None);
        }
    }

    #[test]
    fn numeric_pid_sort_and_selection_follow_the_task_not_the_slot() {
        let item = Item {
            row: Rc::new(sample(9)),
            child: false,
            expanded: false,
            group: false,
        };
        assert_eq!(Pid.compare(&item.row, &sample(10), false), Ordering::Less);
        let mut next = sample(9);
        next.cpu = 10.;
        assert!(item.matches(&next));
        next.target.as_mut().unwrap().start += 1;
        assert!(!item.matches(&next));
    }
}

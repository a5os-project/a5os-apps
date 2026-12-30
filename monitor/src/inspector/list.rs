use super::label;
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib, pango,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

type Row = [String; 4];

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Threads,
    Files,
    Network,
}

fn line(kind: Kind) -> (gtk::Box, Vec<gtk::Label>) {
    let line = gtk::Box::new(Horizontal, 12);
    line.add_css_class("thread-row");
    let widths: &[i32] = match kind {
        Kind::Threads => &[0, 9, 12, 8],
        Kind::Files => &[6, 0],
        Kind::Network => &[7, 0, 0, 11],
    };
    let labels = widths
        .iter()
        .enumerate()
        .map(|(i, &width)| {
            let label = gtk::Label::builder()
                .width_chars(width)
                .hexpand(width == 0)
                .xalign(if kind == Kind::Threads && i > 0 {
                    1.
                } else {
                    0.
                })
                .ellipsize(pango::EllipsizeMode::Middle)
                .build();
            line.append(&label);
            label
        })
        .collect();
    (line, labels)
}

// GTK keeps the same model positions when CPU sorting or filtering changes
// their contents. Only bound positions need label updates. Activation always
// resolves through the current snapshot, including after a reorder.
#[derive(Default)]
struct Model {
    rows: Vec<Row>,
    filter: Option<Vec<usize>>,
    bound: HashMap<u32, Rc<Vec<gtk::Label>>>,
}

fn render(labels: &[gtk::Label], row: &Row, old: Option<&Row>) {
    for (i, label) in labels.iter().enumerate() {
        if old.is_none_or(|old| old[i] != row[i]) {
            label.set_label(&row[i]);
            label.set_tooltip_text(Some(&row[i]));
        }
    }
}

impl Model {
    fn index(filter: &Option<Vec<usize>>, position: u32) -> Option<usize> {
        match filter {
            Some(matching) => matching.get(position as usize).copied(),
            None => Some(position as usize),
        }
    }

    fn at(&self, position: u32) -> Option<&Row> {
        self.rows.get(Self::index(&self.filter, position)?)
    }

    fn refresh(&mut self, kind: Kind, text: &str, rows: Option<Vec<Row>>) -> u32 {
        let data = rows.as_deref().unwrap_or(&self.rows);
        // An unfiltered view needs neither a scan nor an index allocation.
        let filter = (!text.is_empty()).then(|| {
            (0..data.len())
                .filter(|&i| {
                    let row = &data[i];
                    match kind {
                        Kind::Threads => row[1] == text || row[0].to_lowercase().contains(text),
                        Kind::Files => row[0] == text || row[1].to_lowercase().contains(text),
                        Kind::Network => row.iter().any(|v| v.to_lowercase().contains(text)),
                    }
                })
                .collect()
        });
        for (&position, labels) in &self.bound {
            if let Some(row) = Self::index(&filter, position).and_then(|i| data.get(i)) {
                render(labels, row, self.at(position));
            }
        }
        if let Some(rows) = rows {
            self.rows = rows;
        }
        self.filter = filter;
        self.filter.as_ref().map_or(self.rows.len(), Vec::len) as u32
    }
}

pub(crate) struct List {
    pub page: gtk::Box,
    search: gtk::SearchEntry,
    store: gio::ListStore,
    model: Rc<RefCell<Model>>,
    scroll: gtk::ScrolledWindow,
    status: gtk::Label,
    kind: Kind,
    list: gtk::ListView,
    partial: Cell<Option<bool>>,
}

impl List {
    pub fn new(kind: Kind, dialog: &adw::Dialog) -> Rc<Self> {
        let page = gtk::Box::new(Vertical, 10);
        let (hint, names): (_, &[_]) = match kind {
            Kind::Threads => (
                "Search name or thread ID",
                &["Thread", "ID", "State", "CPU"],
            ),
            Kind::Files => (
                "Search path or file descriptor",
                &["FD", "Open files and directories"],
            ),
            Kind::Network => (
                "Search address, port or protocol",
                &["Type", "Local", "Remote", "State"],
            ),
        };
        let search = gtk::SearchEntry::builder()
            .placeholder_text(hint)
            .search_delay(0)
            .build();
        crate::table::type_to_search(&page, &search);
        page.append(&search);
        let card = gtk::Box::new(Vertical, 0);
        card.set_css_classes(&["a5os-card", "processes"]);
        let (header, labels) = line(kind);
        header.add_css_class("titles");
        for (label, name) in labels.iter().zip(names) {
            label.set_label(name);
        }
        card.append(&header);
        card.append(&gtk::Separator::new(Horizontal));
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let model = Rc::new(RefCell::new(Model::default()));
        factory.connect_setup(glib::clone!(
            #[strong]
            model,
            move |_, object| {
                let item = object.downcast_ref::<gtk::ListItem>().unwrap();
                let (row, columns) = line(kind);
                let columns = Rc::new(columns);
                item.set_child(Some(&row));
                let model = model.clone();
                item.connect_item_notify(move |item| {
                    if let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() {
                        let position = *obj.borrow::<u32>();
                        let mut data = model.borrow_mut();
                        if let Some(row) = data.at(position) {
                            render(&columns, row, None);
                            data.bound.insert(position, columns.clone());
                        }
                    }
                });
            }
        ));
        factory.connect_unbind(glib::clone!(
            #[strong]
            model,
            move |_, object| {
                let item = object.downcast_ref::<gtk::ListItem>().unwrap();
                if let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() {
                    model.borrow_mut().bound.remove(&*obj.borrow::<u32>());
                }
            }
        ));
        let list = gtk::ListView::new(
            Some(gtk::NoSelection::new(Some(store.clone()))),
            Some(factory),
        );
        list.set_single_click_activate(kind == Kind::Threads);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        card.append(&scroll);
        page.append(&card);
        let status = label("Reading…", "caption");
        page.append(&status);
        let table = Rc::new(Self {
            page,
            search,
            store,
            model,
            scroll,
            status,
            kind,
            list,
            partial: Cell::new(None),
        });
        table.search.connect_search_changed(glib::clone!(
            #[weak]
            table,
            move |search| {
                table.refresh(None);
                if table.kind == Kind::Threads
                    && !search.text().is_empty()
                    && table.store.n_items() == 1
                {
                    table.list.emit_by_name::<()>("activate", &[&0u32]);
                }
            }
        ));
        table.search.connect_stop_search(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            table,
            move |search| {
                if search.text().is_empty() {
                    dialog.close();
                } else {
                    search.set_text("");
                    table.focus();
                }
            }
        ));
        table
    }

    pub fn focus(&self) {
        self.page.grab_focus();
    }

    pub fn on_activate(&self, callback: impl Fn(&str) + 'static) {
        let model = self.model.clone();
        self.list.connect_activate(move |_, position| {
            if let Some(row) = model.borrow().at(position) {
                callback(&row[1]);
            }
        });
    }

    pub fn update(&self, rows: Vec<Row>, partial: bool) {
        let previous = self.partial.replace(Some(partial));
        if previous.is_none() {
            self.search.set_sensitive(true);
        }
        if previous != Some(partial) {
            self.status.set_tooltip_text(
                partial
                    .then_some("Some entries were inaccessible or exceeded the inspection limit"),
            );
        } else if self.kind != Kind::Threads && self.model.borrow().rows == rows {
            return;
        }
        self.refresh(Some(rows));
    }

    pub fn unavailable(&self) {
        self.partial.set(None);
        self.store.remove_all();
        self.model.replace(Model::default());
        self.search.set_sensitive(false);
        self.status.set_label("Access to this list is unavailable.");
    }

    fn refresh(&self, rows: Option<Vec<Row>>) {
        let text = self.search.text().trim().to_lowercase();
        let count = self.model.borrow_mut().refresh(self.kind, &text, rows);
        let previous = self.store.n_items();
        if previous != count {
            let offset = self.scroll.vadjustment().value();
            let kept = previous.min(count);
            let added: Vec<_> = (kept..count).map(glib::BoxedAnyObject::new).collect();
            self.store.splice(kept, previous - kept, &added);
            self.scroll.vadjustment().set_value(offset);
        }
        let (name, hint) = match self.kind {
            Kind::Threads => (
                "thread",
                "  ·  Select a thread for its history  ·  100% CPU equals one logical processor",
            ),
            Kind::Files => ("open path", ""),
            Kind::Network => ("connection", "  ·  Connected TCP and UDP sockets"),
        };
        let count = match count {
            0 if !text.is_empty() => format!("No matching {name}s"),
            0 => format!("No {name}s"),
            1 => format!("1 {name}"),
            n => format!("{n} {name}s"),
        };
        let suffix = if self.partial.get() == Some(true) {
            "  ·  Partial list"
        } else {
            hint
        };
        self.status.set_label(&format!("{count}{suffix}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activation_follows_filtered_and_reordered_rows() {
        let mut model = Model::default();
        let row =
            |id: &str, name: &str| [name.to_owned(), id.to_owned(), "Running".into(), "—".into()];
        let first = row("42", "Editor");
        let next = row("142", "Worker");
        assert_eq!(
            model.refresh(Kind::Threads, "", Some(vec![first.clone(), next.clone()])),
            2
        );
        assert_eq!(model.at(0), Some(&first));
        assert_eq!(model.refresh(Kind::Threads, "work", None), 1);
        assert_eq!(model.at(0), Some(&next));
        assert_eq!(model.refresh(Kind::Threads, "42", None), 1);
        assert_eq!(model.at(0), Some(&first));
        assert_eq!(
            model.refresh(Kind::Threads, "", Some(vec![next.clone(), first])),
            2
        );
        assert_eq!(model.at(0), Some(&next));
        assert_eq!(model.refresh(Kind::Threads, "missing", None), 0);
        assert_eq!(model.at(0), None);
    }
}

#[test]
#[ignore = "Requires an isolated display and private D-Bus session"]
fn live_thread_list() {
    adw::init().unwrap();
    let dialog = adw::Dialog::new();
    let table = List::new(Kind::Threads, &dialog);
    let window = gtk::Window::builder()
        .child(&table.page)
        .default_width(680)
        .default_height(420)
        .build();
    let activate = Rc::new(Cell::new(0));
    let selected = activate.clone();
    table.on_activate(move |tid| selected.set(tid.parse::<u32>().unwrap()));
    let tick = || {
        for _ in 0..15 {
            while glib::MainContext::default().iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(6));
        }
    };
    let rows = |cpu: &str| {
        (1000..1500)
            .map(|id: u32| {
                [
                    format!("Worker {id}"),
                    id.to_string(),
                    "Running".to_string(),
                    cpu.to_string(),
                ]
            })
            .collect()
    };
    table.update(rows("0.0%"), false);
    window.present();
    tick();
    let adj = table.scroll.vadjustment();
    adj.set_value(1150.);
    tick();
    let offset = adj.value();
    assert!(offset > 0.);
    let first = table.store.item(0).unwrap();
    table.update(rows("1.0%"), false);
    tick();
    assert_eq!(table.store.item(0).unwrap(), first);
    assert_eq!(adj.value(), offset);
    let model = table.model.borrow();
    assert!(!model.bound.is_empty());
    assert!(
        model
            .bound
            .values()
            .all(|labels| labels[3].label() == "1.0%")
    );
    drop(model);
    table.search.set_text("1275");
    tick();
    assert_eq!(activate.get(), 1275);
    assert_eq!(table.store.n_items(), 1);
    assert_eq!(table.model.borrow().bound[&0][0].label(), "Worker 1275");
    table.search.set_text("");
    tick();
    assert_eq!(table.store.n_items(), 500);
    window.close();
}

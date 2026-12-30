//! One list per radio. Keep the search and scan controls across bus updates.
use super::*;

pub(in crate::connections) struct Picker {
    device: Path,
    pub(in crate::connections) group: adw::PreferencesGroup,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    empty: gtk::Label,
    scan: gtk::Button,
    last_scan: Cell<i64>,
    timer: RefCell<Option<glib::SourceId>>,
    choices: RefCell<Vec<Rc<Choice>>>,
}

pub(in crate::connections) fn update(panel: &Rc<Panel>, radios: Vec<Radio>) {
    let Some(page) = panel.page.upgrade() else {
        return;
    };
    if let Some(reload) = panel.group.header_suffix() {
        reload.set_visible(radios.is_empty());
    }
    let mut pickers = panel.pickers.borrow_mut();
    if !pickers
        .iter()
        .map(|p| &p.device)
        .eq(radios.iter().map(|r| &r.device))
    {
        for picker in pickers.drain(..) {
            page.remove(&picker.group);
        }
        for radio in &radios {
            pickers.push(Picker::new(panel, &page, radio));
        }
    }
    for (picker, radio) in pickers.iter().zip(radios) {
        picker.group.set_sensitive(true);
        picker.group.set_title(&radio.title);
        if picker.last_scan.replace(radio.last_scan) != radio.last_scan {
            picker.finish_scan();
        }
        if *picker.choices.borrow() != radio.choices {
            picker.populate(panel, radio.choices);
        }
        picker.filter();
    }
}

impl Picker {
    fn new(panel: &Rc<Panel>, page: &adw::PreferencesPage, radio: &Radio) -> Rc<Self> {
        let group = group(page, "");
        let scan = a5os_ui::button("view-refresh-symbolic", "Scan for Wi-Fi networks");
        group.set_header_suffix(Some(&scan));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search networks")
            .build();
        content.append(&search);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let empty = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(24)
            .margin_bottom(24)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        content.append(&empty);
        content.append(&list);
        group.add(&content);
        let picker = Rc::new(Self {
            device: radio.device.clone(),
            group,
            search,
            list,
            empty,
            scan,
            last_scan: Cell::new(radio.last_scan),
            timer: RefCell::default(),
            choices: RefCell::default(),
        });
        let weak = Rc::downgrade(&picker);
        picker.search.connect_changed(move |_| {
            if let Some(picker) = weak.upgrade() {
                picker.filter();
            }
        });
        picker
            .search
            .connect_stop_search(|entry| entry.set_text(""));
        let owner = Rc::downgrade(panel);
        let weak = Rc::downgrade(&picker);
        picker.scan.connect_clicked(move |_| {
            if let (Some(panel), Some(picker)) = (owner.upgrade(), weak.upgrade()) {
                picker.request_scan(panel);
            }
        });
        picker
    }

    fn filter(&self) {
        let query = self.search.text().to_lowercase();
        let choices = self.choices.borrow();
        self.search
            .set_visible(choices.len() >= 8 || !query.is_empty() || self.search.has_focus());
        let mut any = false;
        for (i, choice) in choices.iter().enumerate() {
            if let Some(row) = self.list.row_at_index(i as i32) {
                let visible = query.is_empty() || choice.title.to_lowercase().contains(&query);
                row.set_visible(visible);
                any |= visible;
            }
        }
        self.list.set_visible(any);
        self.empty.set_visible(!any);
        self.empty.set_label(if !query.is_empty() {
            "No matching networks"
        } else if self.scan.is_sensitive() {
            "No networks found. Try scanning again."
        } else {
            "Scanning for networks…"
        });
    }

    fn populate(&self, panel: &Rc<Panel>, choices: Vec<Rc<Choice>>) {
        let focused = self
            .choices
            .borrow()
            .iter()
            .enumerate()
            .find_map(|(i, choice)| {
                self.list
                    .row_at_index(i as i32)?
                    .has_focus()
                    .then(|| choice.clone())
            });
        self.list.remove_all();
        for choice in &choices {
            let row = adw::ActionRow::builder()
                .title(&choice.title)
                .title_lines(1)
                .subtitle(choice.description)
                .use_markup(false)
                .activatable(true)
                .build();
            let signal = format!("Signal strength {}%", choice.strength);
            row.set_tooltip_text(Some(&format!("{} · {signal}", choice.title)));
            row.upcast_ref::<gtk::Widget>().update_property(&[
                gtk::accessible::Property::Description(&format!(
                    "Connect · {} · {signal}",
                    choice.description
                )),
            ]);
            row.add_prefix(&gtk::Image::from_icon_name(signal_icon(choice.strength)));
            if !matches!(choice.security, Security::Open | Security::EnhancedOpen) {
                let lock = gtk::Image::from_icon_name("network-wireless-encrypted-symbolic");
                lock.add_css_class("dim-label");
                row.add_suffix(&lock);
            }
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let action = Action::Join(choice.clone());
            let weak = Rc::downgrade(panel);
            row.connect_activated(move |_| {
                if let Some(panel) = weak.upgrade() {
                    panel.refresh(Some(action.clone()));
                }
            });
            self.list.append(&row);
            if focused
                .as_ref()
                .is_some_and(|old| old.ssid == choice.ssid && old.security == choice.security)
            {
                row.grab_focus();
            }
        }
        self.choices.replace(choices);
    }

    fn finish_scan(&self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        self.scan.set_icon_name("view-refresh-symbolic");
        self.scan.set_sensitive(true);
        self.filter();
    }

    fn request_scan(self: &Rc<Self>, panel: Rc<Panel>) {
        self.scan.set_sensitive(false);
        self.scan
            .set_child(Some(&gtk::Spinner::builder().spinning(true).build()));
        self.filter();
        let picker = self.clone();
        let last = self.last_scan.get();
        glib::spawn_future_local(async move {
            let result = panel
                .call(
                    &picker.device,
                    WIFI,
                    "RequestScan",
                    Some((Values::new(),).to_variant()),
                )
                .await;
            if result.is_err() {
                picker.finish_scan();
                if picker.group.is_mapped() {
                    error(
                        &picker.group,
                        "Couldn’t scan for networks",
                        "Check that Wi-Fi is on and try again in a few seconds.",
                    );
                }
            } else if picker.last_scan.get() == last {
                // RequestScan only queues the scan. LastScan normally changes
                // when it finishes. Bound the wait for older drivers.
                let weak = Rc::downgrade(&picker);
                let owner = Rc::downgrade(&panel);
                picker.timer.replace(Some(glib::timeout_add_local_once(
                    Duration::from_secs(12),
                    move || {
                        if let Some(picker) = weak.upgrade() {
                            picker.timer.take();
                            picker.finish_scan();
                            if picker.group.is_mapped()
                                && let Some(panel) = owner.upgrade()
                            {
                                panel.refresh(None);
                            }
                        }
                    },
                )));
            }
        });
    }
}

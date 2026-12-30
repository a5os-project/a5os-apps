//! A shortlist is just an ordered set of stable Flathub IDs. Resolve sizes,
//! availability and installation scope anew when displaying a comparison.
use crate::{
    Store,
    views::{icon, page, text},
};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Default)]
pub struct Saved {
    ids: RefCell<Vec<String>>,
    ready: Cell<bool>,
    error: RefCell<Option<String>>,
    buttons: RefCell<Vec<SaveButton>>,
}

struct SaveButton {
    button: glib::WeakRef<gtk::Button>,
    ids: Vec<String>,
    name: String,
}

fn path() -> PathBuf {
    glib::user_data_dir().join("org.a5os.Software/shortlist.json")
}

fn read(file: &Path) -> Result<Vec<String>, String> {
    match std::fs::read(file) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| "Couldn’t read the saved shortlist.".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn save(file: &Path, ids: Vec<String>) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    glib::file_set_contents_full(
        file,
        &serde_json::to_vec(&ids).unwrap(),
        glib::FileSetContentsFlags::CONSISTENT,
        0o600,
    )
    .map_err(|e| e.to_string())?;
    if read(file)? != ids {
        return Err("The shortlist changed while saving.".into());
    }
    Ok(ids)
}

impl SaveButton {
    fn render(&self, saved: &[String], ready: bool) -> bool {
        let Some(button) = self.button.upgrade() else {
            return false;
        };
        let selected = self.ids.iter().all(|id| saved.contains(id));
        button.set_sensitive(ready);
        if self.name.is_empty() {
            button.set_label(if selected {
                "View Shortlist"
            } else {
                "Save All to Shortlist"
            });
        } else {
            let tip = if selected {
                button.set_icon_name("starred-symbolic");
                button.add_css_class("accent");
                format!("Remove {} from Shortlist", self.name)
            } else {
                button.set_icon_name("non-starred-symbolic");
                button.remove_css_class("accent");
                format!("Save {} to Shortlist", self.name)
            };
            button.set_tooltip_text(Some(&tip));
            button.update_property(&[gtk::accessible::Property::Label(&tip)]);
        }
        true
    }
}

impl Saved {
    fn sync(&self) {
        let saved = self.ids.borrow();
        self.buttons
            .borrow_mut()
            .retain(|item| item.render(&saved, self.ready.get()));
    }
}

impl Store {
    pub fn read_saved(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(|| read(&path())).await.unwrap();
            if let Some(s) = weak.upgrade() {
                match result {
                    Ok(ids) => {
                        s.saved.error.take();
                        s.saved.ids.replace(ids);
                        s.saved.ready.set(true);
                        s.sidebar.count(3, s.saved.ids.borrow().len());
                    }
                    Err(e) => {
                        s.saved.error.replace(Some(e.clone()));
                        s.toast(&e);
                    }
                }
                s.saved.sync();
                s.compare();
            }
        });
    }

    pub fn star(self: &Rc<Self>, id: &str, name: &str) -> gtk::Button {
        self.save_button(vec![id.into()], name)
    }

    pub fn save_button(self: &Rc<Self>, ids: Vec<String>, name: &str) -> gtk::Button {
        let group = name.is_empty();
        let button = if group {
            a5os_ui::primary_button("Save All to Shortlist")
        } else {
            a5os_ui::button("non-starred-symbolic", "Save to Shortlist")
        };
        button.set_valign(gtk::Align::Center);
        let control = SaveButton {
            button: button.downgrade(),
            ids: ids.clone(),
            name: name.into(),
        };
        control.render(&self.saved.ids.borrow(), self.saved.ready.get());
        let mut buttons = self.saved.buttons.borrow_mut();
        if buttons.len().is_multiple_of(64) {
            buttons.retain(|b| b.button.upgrade().is_some());
        }
        buttons.push(control);
        drop(buttons);
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| {
                if !s.saved.ready.get() {
                    return;
                }
                let mut next = s.saved.ids.borrow().clone();
                if group && ids.iter().all(|id| next.contains(id)) {
                    s.navigate(3);
                    return;
                }
                if !group && next.contains(&ids[0]) {
                    next.retain(|id| *id != ids[0]);
                } else {
                    for id in &ids {
                        if !next.contains(id) {
                            next.push(id.clone());
                        }
                    }
                }
                s.write_saved(next);
            }
        ));
        button
    }

    fn write_saved(self: &Rc<Self>, next: Vec<String>) {
        self.saved.ready.set(false);
        self.saved.sync();
        let weak = Rc::downgrade(self);
        // Keep the main loop alive if the window closes immediately after saving.
        let hold = gio::Application::default().unwrap().hold();
        glib::spawn_future_local(async move {
            let _hold = hold;
            let result = gio::spawn_blocking(move || save(&path(), next))
                .await
                .unwrap();
            if let Some(s) = weak.upgrade() {
                match result {
                    Ok(ids) => {
                        s.sidebar.count(3, ids.len());
                        s.saved.error.take();
                        s.saved.ids.replace(ids);
                        s.saved.ready.set(true);
                        s.saved.sync();
                        s.compare();
                    }
                    Err(e) => {
                        s.toast(&format!("Couldn’t save the shortlist. {e}"));
                        s.read_saved();
                    }
                }
            }
        });
    }

    pub fn compare(self: &Rc<Self>) {
        if let Some(message) = self.saved.error.borrow().as_ref() {
            let state =
                a5os_ui::empty_state("dialog-warning-symbolic", "Can’t Read Shortlist", message);
            let retry = a5os_ui::primary_button("Try Again");
            retry.set_halign(gtk::Align::Center);
            retry.connect_clicked(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_| s.read_saved()
            ));
            state.append(&retry);
            self.present_page(3, &state);
            return;
        }
        let ids = self.saved.ids.borrow();
        if ids.is_empty() {
            let state = a5os_ui::empty_state(
                "non-starred-symbolic",
                "Your Shortlist",
                "Star apps as you browse to compare downloads, disk space and licenses here.",
            );
            state.append(
                &gtk::Button::builder()
                    .label("Discover Apps")
                    .halign(gtk::Align::Center)
                    .action_name("win.explore")
                    .build(),
            );
            self.present_page(3, &state);
            return;
        }
        let data = self.data.borrow();
        let Some(catalog) = data.catalog.value.as_ref() else {
            let state = match &data.catalog.error {
                Some(e) => crate::views::error("Can’t Load Flathub", e),
                None => crate::views::loading("Reading app details…"),
            };
            self.present_page(3, &state);
            return;
        };
        let content = page();
        content.append(&text("Shortlist", &["a5os-heading"]));
        let grid = crate::views::flow(3);
        grid.set_vexpand(false);
        for id in &*ids {
            let card = gtk::Box::new(Vertical, 12);
            card.add_css_class("a5os-card");
            let header = gtk::Box::new(Horizontal, 8);
            card.append(&header);
            if let Some(a) = catalog.by_id(id) {
                let app = data.resolve(a);
                header.append(&icon(a, 48));
                let label = text(&a.name, &["a5os-section"]);
                label.set_max_width_chars(16);
                label.set_hexpand(true);
                header.append(&label);
                header.append(&self.star(id, &a.name));
                let info = catalog.info(a);
                for (key, value) in [
                    ("Download", a.download_size.as_str()),
                    ("On disk", a.installed_size.as_str()),
                    ("License", info.map_or("", |m| m.license.as_str())),
                ] {
                    let row = gtk::Box::new(Horizontal, 12);
                    row.append(&text(key, &["a5os-muted"]));
                    let value = text(if value.is_empty() { "Unknown" } else { value }, &[]);
                    value.set_xalign(1.);
                    value.set_hexpand(true);
                    value.set_max_width_chars(14);
                    row.append(&value);
                    card.append(&row);
                }
                let open = gtk::Button::with_label(if data.installed(app).is_some() {
                    "View Installed App"
                } else {
                    "View Details"
                });
                open.set_valign(gtk::Align::End);
                open.set_vexpand(true);
                let app = app.clone();
                open.connect_clicked(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_| s.show(app.clone())
                ));
                card.append(&open);
            } else {
                let name = text(id, &["heading"]);
                name.set_max_width_chars(18);
                name.set_hexpand(true);
                header.append(&name);
                header.append(&self.star(id, id));
                card.append(&text("Unavailable in this catalog", &["a5os-muted"]));
            }
            grid.append(
                &gtk::FlowBoxChild::builder()
                    .focusable(false)
                    .child(&card)
                    .build(),
            );
        }
        content.append(&grid);
        content.append(&text("Sizes are for the app on Flathub. Shared runtimes and extensions can use additional space.", &["a5os-muted", "a5os-caption"]));
        self.present_page(3, &content);
    }
}

#[test]
fn saves_in_order_and_rejects_malformed_shortlists() {
    let dir = std::env::temp_dir().join(glib::uuid_string_random().as_str());
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("data/saved");
    assert_eq!(read(&file).unwrap().len(), 0);
    let list = vec!["org.example.Z".into(), "org.example.A".into()];
    save(&file, list.clone()).unwrap();
    assert_eq!(read(&file).unwrap(), list);
    std::fs::write(&file, b"broken").unwrap();
    assert!(read(&file).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

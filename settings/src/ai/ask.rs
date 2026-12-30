//! Who answers a question typed after `?` in Lumen. The choice decides which
//! company receives the question, so only the person ever makes it.
use super::client::Entry;
use crate::widgets::{settings, switch};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const ENABLED: &str = "ask-enabled";
const CLIENT: &str = "default-client";

pub struct Ask {
    pub group: adw::PreferencesGroup,
    choice: Option<Rc<Choice>>,
}

struct Choice {
    prefs: gio::Settings,
    row: adw::ComboRow,
    image: gtk::Image,
    /// Catalog IDs in the order of the list. The first is empty.
    ids: RefCell<Vec<String>>,
    /// The list is being rebuilt, so a new selection is not the person's.
    updating: Cell<bool>,
}

impl Ask {
    pub fn new() -> Self {
        let group = adw::PreferencesGroup::builder()
            .title("Lumen")
            .description(
                "When you ask, Lumen sends your question and approved context to your chosen provider.",
            )
            .build();
        let choice = settings(&group, "org.a5os.agents", &[ENABLED, CLIENT]).map(|prefs| {
            switch(
                &group,
                &prefs,
                ENABLED,
                "Ask in Lumen",
                "Start a search with ? to ask a question",
            )
            .add_prefix(
                &gtk::Image::builder()
                    .icon_name("system-search-symbolic")
                    .width_request(22)
                    .build(),
            );
            let row = adw::ComboRow::builder()
                .title("Answer With")
                .use_markup(false)
                .build();
            let image = gtk::Image::builder().pixel_size(22).build();
            row.add_prefix(&image);
            group.add(&row);
            let choice = Rc::new(Choice {
                prefs,
                row,
                image,
                ids: RefCell::default(),
                updating: Cell::new(false),
            });
            choice.row.connect_selected_notify(glib::clone!(
                #[weak]
                choice,
                move |row| {
                    if choice.updating.get() {
                        return;
                    }
                    let id = choice.ids.borrow().get(row.selected() as usize).cloned();
                    if let Some(id) = id
                        && choice.prefs.set_string(CLIENT, &id).is_err()
                    {
                        super::changed();
                        crate::widgets::error(
                            row,
                            "Could Not Save Client",
                            "Your previous choice is still in use.",
                        );
                    }
                }
            ));
            for key in [CLIENT, ENABLED] {
                choice
                    .prefs
                    .connect_changed(Some(key), |_, _| super::changed());
            }
            choice
        });
        Self { group, choice }
    }

    /// Offer clients that can answer now, and always the saved one, with what
    /// keeps it from answering.
    pub fn show(&self, entries: &[Rc<Entry>]) {
        let Some(choice) = &self.choice else {
            return;
        };
        let saved = choice.prefs.string(CLIENT);
        let (mut ids, mut names) = (vec![String::new()], vec!["None"]);
        for entry in entries {
            if entry.obstacle().is_none() || entry.client.id == saved.as_str() {
                ids.push(entry.client.id.clone());
                names.push(&entry.client.name);
            }
        }
        // An ID this catalog does not have counts as not chosen.
        let selected = ids.iter().position(|id| id == saved.as_str()).unwrap_or(0);
        let chosen = entries
            .iter()
            .find(|entry| entry.client.id == ids[selected]);
        let enabled = choice.prefs.boolean(ENABLED);
        choice
            .row
            .set_sensitive(enabled && choice.prefs.is_writable(CLIENT));
        if let Some(entry) = chosen {
            super::set_icon(&choice.image, &entry.client.id);
        } else {
            choice.image.set_icon_name(Some("avatar-default-symbolic"));
        }
        let hint = match chosen {
            _ if !enabled => "Ask is off".into(),
            Some(entry) if entry.checking() => "Checking sandbox sign-in…".into(),
            Some(entry) => entry
                .obstacle()
                .unwrap_or_else(|| format!("Questions go to {}", entry.client.provider)),
            None if ids.len() > 1 => "Choose a client to answer questions".into(),
            None if entries.iter().any(|entry| entry.checking()) => "Checking clients…".into(),
            None if entries
                .iter()
                .any(|entry| entry.client.can_ask() && entry.program().is_some()) =>
            {
                "Expand a client above to check its Sandbox Sign-In".into()
            }
            None if entries.iter().any(|entry| entry.client.can_ask()) => {
                "Install a client above and use its Sandbox Sign-In".into()
            }
            None => "No supported clients are available".into(),
        };
        choice.row.set_subtitle(&hint);
        choice.updating.set(true);
        if *choice.ids.borrow() != ids {
            choice.row.set_model(Some(&gtk::StringList::new(&names)));
            *choice.ids.borrow_mut() = ids;
        }
        choice.row.set_selected(selected as u32);
        choice.updating.set(false);
    }
}

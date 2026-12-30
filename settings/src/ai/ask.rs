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
    /// Catalog IDs in the order of the list. The first is empty.
    ids: RefCell<Vec<String>>,
    /// The list is being rebuilt, so a new selection is not the person's.
    updating: Cell<bool>,
}

impl Ask {
    pub fn new() -> Self {
        let group = adw::PreferencesGroup::builder()
            .title("Ask")
            .description(
                "Questions and the context you approve go to the provider you choose. Nothing is sent before you ask.",
            )
            .build();
        let choice = settings(&group, "org.a5os.agents", &[ENABLED, CLIENT]).map(|prefs| {
            switch(
                &group,
                &prefs,
                ENABLED,
                "Ask in Lumen",
                "Start a search with ? to ask a question",
            );
            let row = adw::ComboRow::builder()
                .title("Answer With")
                .use_markup(false)
                .build();
            prefs.bind(ENABLED, &row, "sensitive").get_only().build();
            group.add(&row);
            let choice = Rc::new(Choice {
                prefs,
                row,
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
                    if let Some(id) = choice.ids.borrow().get(row.selected() as usize) {
                        let _ = choice.prefs.set_string(CLIENT, id);
                    }
                }
            ));
            choice
                .prefs
                .connect_changed(Some(CLIENT), |_, _| super::changed());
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
        let (mut ids, mut names) = (vec![String::new()], vec!["Not chosen"]);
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
        choice.row.set_subtitle(&match chosen {
            Some(entry) => entry
                .obstacle()
                .unwrap_or_else(|| format!("Questions go to {}", entry.client.provider)),
            None if ids.len() == 1 => {
                "Install a client below and use its Sandbox Sign-In first".into()
            }
            None => String::new(),
        });
        choice.updating.set(true);
        if *choice.ids.borrow() != ids {
            choice.row.set_model(Some(&gtk::StringList::new(&names)));
            *choice.ids.borrow_mut() = ids;
        }
        choice.row.set_selected(selected as u32);
        choice.updating.set(false);
    }
}

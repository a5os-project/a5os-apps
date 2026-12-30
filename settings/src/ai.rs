//! AI clients: install them, sign in and choose what they may reach. Every
//! change goes through agent-tools or the client's own commands. Nothing here
//! opens a client's files or keeps its output.
mod ask;
mod broker;
mod client;
mod connection;
mod job;
#[cfg(test)]
mod tests;

use crate::widgets::info;
use a5os_clients::{Catalog, CatalogError, Host};
use adw::prelude::*;
use ask::Ask;
use broker::Broker;
use client::Entry;
use gtk::glib;
use std::{rc::Rc, sync::Arc};

// Settings replaces the page on every navigation. Keep the rows, so that an
// install goes on and shows its progress when the person comes back.
thread_local! {
    static PANEL: Panel = Panel::new(host());
}

#[cfg(not(test))]
fn host() -> Host {
    Host::current()
}

/// Tests replace the system programs, never the person's.
#[cfg(test)]
fn host() -> Host {
    let mut host = Host::current();
    host.usr = std::env::var_os("A5OS_TEST_USR").unwrap().into();
    host.timeout = std::time::Duration::from_secs(1);
    host
}

pub fn ai(page: &adw::PreferencesPage) {
    PANEL.with(|panel| {
        if let Some(old) = panel.page.upgrade() {
            for group in panel.groups() {
                old.remove(group);
            }
        }
        panel.page.set(Some(page));
        for group in panel.groups() {
            page.add(group);
        }
        panel.ask.show(&panel.entries);
        panel.broker.load();
        for entry in &panel.entries {
            entry.check();
        }
    });
}

/// A client was read again, or the saved choice changed.
fn changed() {
    PANEL.with(|panel| panel.ask.show(&panel.entries));
}

struct Panel {
    page: glib::WeakRef<adw::PreferencesPage>,
    ask: Ask,
    clients: adw::PreferencesGroup,
    broker: Rc<Broker>,
    entries: Vec<Rc<Entry>>,
}

impl Panel {
    fn groups(&self) -> [&adw::PreferencesGroup; 4] {
        [
            &self.ask.group,
            &self.clients,
            &self.broker.permissions,
            &self.broker.changes,
        ]
    }

    fn new(host: Host) -> Self {
        let clients = adw::PreferencesGroup::builder().title("Clients").build();
        let mut entries = Vec::new();
        let catalog = Catalog::load(&host).map(Arc::new);
        match &catalog {
            Ok(catalog) => {
                clients.set_description(Some(
                    "Clients come from their own publishers and are not part of A5OS.",
                ));
                for client in &catalog.clients {
                    let entry = Entry::new(&host, catalog, client);
                    entry.add_to(&clients);
                    entries.push(entry);
                }
            }
            Err(CatalogError::Newer) => {
                info(&clients, "Update A5OS to use this page", "");
            }
            Err(CatalogError::Unreadable) => {
                info(
                    &clients,
                    "The list of clients is unavailable",
                    "Reinstall a5os-desktop to restore it.",
                );
            }
        }
        Self {
            page: glib::WeakRef::new(),
            ask: Ask::new(),
            broker: Broker::new(&host, catalog.as_ref().ok()),
            clients,
            entries,
        }
    }
}

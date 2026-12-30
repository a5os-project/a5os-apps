//! AI clients: install them, sign in and choose what they may reach. Every
//! change goes through agent-tools or the client's own commands. Nothing here
//! opens a client's files or keeps its output.
mod ask;
mod broker;
mod client;
mod connection;
mod job;
mod terminal;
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
        panel.refresh();
    });
}

/// A client was read again, or the saved choice changed.
fn changed() {
    PANEL.with(Panel::update);
}

struct Panel {
    page: glib::WeakRef<adw::PreferencesPage>,
    ask: Ask,
    agy: Option<terminal::Agy>,
    refresh: gtk::Button,
    spinner: gtk::Spinner,
    clients: adw::PreferencesGroup,
    broker: Rc<Broker>,
    entries: Vec<Rc<Entry>>,
}

impl Panel {
    fn groups(&self) -> [&adw::PreferencesGroup; 4] {
        [
            &self.clients,
            &self.ask.group,
            &self.broker.permissions,
            &self.broker.changes,
        ]
    }

    fn refresh(&self) {
        if let Some(agy) = &self.agy {
            agy.refresh();
        }
        self.broker.load();
        for entry in &self.entries {
            entry.check();
        }
        self.update();
    }

    fn update(&self) {
        let pending = self.entries.iter().any(|entry| entry.checking());
        self.refresh.set_sensitive(!pending);
        self.spinner.set_spinning(pending);
        self.spinner.set_visible(pending);
        self.ask.show(&self.entries);
    }

    fn new(host: Host) -> Self {
        let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh clients and permissions");
        refresh.connect_clicked(|_| PANEL.with(Panel::refresh));
        let spinner = gtk::Spinner::new();
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        controls.append(&spinner);
        controls.append(&refresh);
        let clients = adw::PreferencesGroup::builder()
            .title("AI Clients")
            .header_suffix(&controls)
            .build();
        let mut agy = None;
        let mut entries = Vec::new();
        let catalog = Catalog::load(&host).map(Arc::new);
        match &catalog {
            Ok(catalog) => {
                for client in &catalog.clients {
                    let entry = Entry::new(&host, catalog, client);
                    entry.add_to(&clients);
                    entries.push(entry);
                }
                if !catalog
                    .clients
                    .iter()
                    .any(|c| matches!(c.id.as_str(), "agy" | "antigravity") || c.program == "agy")
                {
                    agy = Some(terminal::Agy::new(&host, &clients));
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
            agy,
            refresh,
            spinner,
            broker: Broker::new(&host, catalog.as_ref().ok()),
            clients,
            entries,
        }
    }
}

/// Artwork from A5OS/scalable/apps. Keep the same icons when another theme
/// is selected or the app is running outside an A5OS session.
fn icon(id: &str, size: i32) -> gtk::Image {
    let image = gtk::Image::builder()
        .pixel_size(size)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    set_icon(&image, id);
    image
}

fn set_icon(image: &gtk::Image, id: &str) {
    let source: &[u8] = match id {
        "claude" => include_bytes!("../data/ai/claude-desktop.svg"),
        "codex" => include_bytes!("../data/ai/chatgpt.svg"),
        "agy" | "antigravity" => include_bytes!("../data/ai/antigravity.svg"),
        _ => return image.set_icon_name(Some("utilities-terminal-symbolic")),
    };
    let svg = gtk::Svg::from_bytes(&glib::Bytes::from_static(source));
    image.set_paintable(Some(&svg));
}

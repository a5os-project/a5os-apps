//! Permissions and recent changes kept by the action broker. Settings can take
//! a permission away and undo a change, never add or repeat one.
//! The client names come from the clients, so nothing here proves identity.
use crate::widgets::{error, info};
use a5os_actions::scope_title;
use a5os_clients::{Catalog, Host};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const NAME: &str = "org.a5os.Actions";
const PATH: &str = "/org/a5os/Actions";
/// ID, client, scope and time.
type Grant = (String, String, String, i64);
/// ID, client, summary, time and why it cannot be undone, or nothing.
type Change = (String, String, String, i64, String);

async fn call(
    method: &str,
    arguments: Option<glib::Variant>,
) -> Result<glib::Variant, glib::Error> {
    gio::bus_get_future(gio::BusType::Session)
        .await?
        .call_future(
            Some(NAME),
            PATH,
            NAME,
            method,
            arguments.as_ref(),
            None,
            gio::DBusCallFlags::NONE,
            5000,
        )
        .await
}

/// Withdraw everything a client was allowed, by its catalog ID.
pub async fn revoke_all(id: &str) -> Result<(), glib::Error> {
    call("RevokeAll", Some((format!("label:{id}"),).to_variant()))
        .await
        .map(|_| ())
}

pub struct Broker {
    pub permissions: adw::PreferencesGroup,
    /// Hidden while there is nothing to show.
    pub changes: adw::PreferencesGroup,
    catalog: Option<Arc<Catalog>>,
    rows: RefCell<Vec<gtk::Widget>>,
    change_rows: RefCell<Vec<gtk::Widget>>,
    signals: RefCell<Vec<gio::SignalSubscription>>,
    installed: bool,
    loading: Cell<bool>,
    load_again: Cell<bool>,
}

impl Broker {
    pub fn new(host: &Host, catalog: Option<&Arc<Catalog>>) -> Rc<Self> {
        let installed = host.system("/usr/lib/a5os/actions").is_file();
        let permissions = adw::PreferencesGroup::builder()
            .title("Permissions")
            .description(
                "Clients report their own names. Revoking access takes effect immediately.",
            )
            .visible(installed)
            .build();
        let changes = adw::PreferencesGroup::builder()
            .title("Recent Changes")
            .description("Settings changed by clients or approved in Lumen, until you sign out.")
            .visible(false)
            .build();
        Rc::new(Self {
            permissions,
            changes,
            catalog: catalog.cloned(),
            rows: RefCell::default(),
            change_rows: RefCell::default(),
            signals: RefCell::default(),
            installed,
            loading: Cell::new(false),
            load_again: Cell::new(false),
        })
    }

    /// Starts the broker, which exits by itself when idle.
    pub fn load(self: &Rc<Self>) {
        if !self.installed {
            return;
        }
        if self.loading.replace(true) {
            return self.load_again.set(true);
        }
        let broker = self.clone();
        glib::spawn_future_local(async move {
            broker.listen().await;
            loop {
                broker.load_again.set(false);
                let grants = call("ListGrants", None)
                    .await
                    .ok()
                    .and_then(|reply| reply.get::<(Vec<Grant>,)>());
                broker.show(grants.map(|grants| grants.0));
                let changes = call("ListChanges", None)
                    .await
                    .map(|reply| reply.get::<(Vec<Change>,)>().map(|changes| changes.0));
                broker.show_changes(changes);
                if !broker.load_again.get() {
                    break;
                }
            }
            broker.loading.set(false);
        });
    }

    async fn listen(self: &Rc<Self>) {
        if !self.signals.borrow().is_empty() {
            return;
        }
        let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
            return;
        };
        for member in ["GrantsChanged", "ChangesChanged"] {
            let broker = Rc::downgrade(self);
            let signal = bus.subscribe_to_signal(
                Some(NAME),
                Some(NAME),
                Some(member),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |_| {
                    // A hidden page loads when it is opened again.
                    if let Some(broker) = broker.upgrade()
                        && broker.permissions.is_mapped()
                    {
                        broker.load();
                    }
                },
            );
            self.signals.borrow_mut().push(signal);
        }
    }

    /// An empty list must never stand for a broker that failed.
    fn show(self: &Rc<Self>, grants: Option<Vec<Grant>>) {
        for row in self.rows.take() {
            self.permissions.remove(&row);
        }
        let mut rows = Vec::new();
        match grants {
            None => rows.push(info(&self.permissions, "Permissions are unavailable", "")),
            Some(grants) if grants.is_empty() => rows.push(info(
                &self.permissions,
                "No saved permissions",
                "Clients ask before using desktop features",
            )),
            Some(grants) => {
                // An unknown scope gets a row too. Hiding it would hide access.
                for (id, client, scope, time) in grants {
                    let text = format!("{}  ·  Allowed\u{a0}{}", scope_title(&scope), date(time));
                    let row = info(&self.permissions, &self.name(&client), &text);
                    row.add_prefix(&self.icon(&client));
                    let revoke = gtk::Button::builder()
                        .label("Revoke")
                        .valign(gtk::Align::Center)
                        .build();
                    let label =
                        format!("Revoke {} for {}", scope_title(&scope), self.name(&client));
                    revoke.update_property(&[gtk::accessible::Property::Label(&label)]);
                    let broker = self.clone();
                    revoke.connect_clicked(move |button| {
                        button.set_sensitive(false);
                        broker.revoke(id.clone());
                    });
                    row.add_suffix(&revoke);
                    rows.push(row);
                }
            }
        }
        *self.rows.borrow_mut() = rows.into_iter().map(Cast::upcast).collect();
    }

    fn revoke(self: &Rc<Self>, id: String) {
        let broker = self.clone();
        glib::spawn_future_local(async move {
            if call("Revoke", Some((id,).to_variant())).await.is_err()
                && broker.permissions.is_mapped()
            {
                error(
                    &broker.permissions,
                    "Could Not Revoke",
                    "The permission may still apply. Try again.",
                );
            }
            broker.load();
        });
    }

    fn show_changes(self: &Rc<Self>, changes: Result<Option<Vec<Change>>, glib::Error>) {
        for row in self.change_rows.take() {
            self.changes.remove(&row);
        }
        let changes = match changes {
            Ok(Some(changes)) => changes,
            // A broker from before undo has nothing to list.
            Err(problem) if problem.matches(gio::DBusError::UnknownMethod) => Vec::new(),
            _ => {
                let row = info(&self.changes, "Recent changes are unavailable", "");
                self.change_rows.borrow_mut().push(row.upcast());
                return self.changes.set_visible(true);
            }
        };
        self.changes.set_visible(!changes.is_empty());
        for (id, client, summary, time, reason) in changes {
            let mut text = format!("{summary}  ·  {}", moment(time));
            if !reason.is_empty() {
                text = format!("{text}\n{reason}");
            }
            let row = info(&self.changes, &self.name(&client), &text);
            row.add_prefix(&self.icon(&client));
            let undo = gtk::Button::builder()
                .label("Undo")
                .valign(gtk::Align::Center)
                .sensitive(reason.is_empty())
                .build();
            undo.update_property(&[gtk::accessible::Property::Label(&format!("Undo {summary}"))]);
            let broker = self.clone();
            undo.connect_clicked(move |button| {
                button.set_sensitive(false);
                broker.undo(id.clone());
            });
            row.add_suffix(&undo);
            self.change_rows.borrow_mut().push(row.upcast());
        }
    }

    fn undo(self: &Rc<Self>, id: String) {
        let broker = self.clone();
        glib::spawn_future_local(async move {
            if call("Undo", Some((id,).to_variant())).await.is_err() && broker.changes.is_mapped() {
                error(
                    &broker.changes,
                    "Could Not Undo",
                    "The setting may have changed since. It was left as it is.",
                );
            }
            broker.load();
        });
    }

    fn icon(&self, client: &str) -> gtk::Image {
        if let Some(id) = client.strip_prefix("label:")
            && self
                .catalog
                .as_ref()
                .is_some_and(|catalog| catalog.client(id).is_some())
        {
            return super::icon(id, 28);
        }
        let icon = if client == "person" {
            "system-search-symbolic"
        } else if client.starts_with("workspace:") {
            "video-display-symbolic"
        } else {
            "utilities-terminal-symbolic"
        };
        gtk::Image::builder()
            .icon_name(icon)
            .width_request(28)
            .build()
    }

    fn name(&self, client: &str) -> String {
        if client == "person" {
            return "Approved in Lumen".into();
        }
        match client.split_once(':') {
            Some(("label", id)) => self
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.client(id))
                .map_or_else(|| format!("“{id}”"), |client| client.name.clone()),
            Some(("workspace", name)) => format!("Workspace “{name}”"),
            _ => client.into(),
        }
    }
}

/// A narrow window must not break the line inside a date.
fn date(time: i64) -> String {
    let now = glib::DateTime::now_local();
    glib::DateTime::from_unix_local(time)
        .and_then(|date| {
            let this_year = now.is_ok_and(|now| now.year() == date.year());
            date.format(if this_year { "%-e %b" } else { "%-e %b %Y" })
        })
        .map_or_else(
            |_| "at an unknown time".into(),
            |date| date.replace(' ', "\u{a0}"),
        )
}

/// The time for today, otherwise the date.
fn moment(time: i64) -> String {
    let today = glib::DateTime::now_local().map(|now| now.ymd());
    match (glib::DateTime::from_unix_local(time), today) {
        (Ok(date), Ok(today)) if date.ymd() == today => date
            .format("%H:%M")
            .map_or_else(|_| self::date(time), Into::into),
        _ => date(time),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_from_today_show_the_time() {
        let now = glib::DateTime::now_local().unwrap();
        assert_eq!(moment(now.to_unix()), now.format("%H:%M").unwrap());
        let old = now.add_days(-400).unwrap();
        assert_eq!(
            moment(old.to_unix()).replace('\u{a0}', " "),
            old.format("%-e %b %Y").unwrap()
        );
    }
}

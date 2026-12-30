//! The switches that connect a client to A5OS. A switch shows only what the
//! client reported, and never replaces an entry that Settings did not write.
use super::broker;
use super::client::{Entry, confirm, copy_button, facts, row};
use crate::widgets::error;
use a5os_clients::{Catalog, Client, Connection, Failure, Host, Link, Program};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

pub struct Kind {
    pub link: Link<'static>,
    title: &'static str,
    detail: &'static str,
    icon: &'static str,
    /// The connection stays hidden until this program is installed.
    needs: &'static str,
    /// Begins with the client's name.
    reach: &'static str,
    note: &'static str,
}

const DESKTOP: Link = Link::Server("a5os-actions");
const KINDS: &[Kind] = &[
    Kind {
        link: Link::Server("a5os-screen"),
        title: "Private Desktops",
        icon: "video-display-symbolic",
        detail: "Test apps on a separate screen",
        needs: "/usr/lib/a5os/agent-mcp",
        reach: "can open a temporary desktop of its own, start apps there, take screenshots, click and type. This connection does not show it your desktop.",
        note: "",
    },
    Kind {
        link: DESKTOP,
        title: "This Desktop",
        icon: "computer-symbolic",
        detail: "Find files and see open windows, with your permission",
        needs: "/usr/lib/a5os/agent-actions",
        reach: "can ask to search file names, see open windows, mark one as needing your attention and open Settings. You decide when it first asks for each of them. File names and window titles can reach the client’s AI service.",
        note: "Permission prompts guard against mistakes. A client outside a sandbox can already use your files and session directly.",
    },
    Kind {
        link: Link::Activity,
        title: "Activity",
        icon: "preferences-system-notifications-symbolic",
        detail: "Show running sessions in the top bar",
        needs: "/usr/lib/a5os/agent-state",
        reach: "tells A5OS when a session starts working, needs you, finishes or ends. The report leaves out your prompts and its answers.",
        note: "",
    },
];

pub type State = Result<Connection, Failure>;

/// Runs the client once per connection. Call it from a worker thread.
pub fn read(
    host: &Host,
    catalog: &Catalog,
    client: &Client,
    program: &Program,
) -> Vec<(&'static Kind, State)> {
    KINDS
        .iter()
        .filter(|kind| {
            host.system(kind.needs).is_file() && client.plan(catalog, kind.link).is_some()
        })
        .map(|kind| (kind, host.connection(catalog, client, program, kind.link)))
        .collect()
}

pub fn build(
    entry: &Rc<Entry>,
    program: &Program,
    kind: &'static Kind,
    state: State,
) -> gtk::Widget {
    let on = match state {
        Ok(Connection::On) => true,
        Ok(Connection::Off) => false,
        _ => return locked(entry, program, kind, state),
    };
    let review = (entry.client.hooks.as_ref())
        .and_then(|hooks| hooks.review.as_ref())
        .filter(|_| on && kind.link == Link::Activity);
    let detail = match review {
        Some(command) => format!("Approve in {} with {command}", entry.client.name),
        None => kind.detail.into(),
    };
    let row = adw::SwitchRow::builder()
        .use_markup(false)
        .title(kind.title)
        .subtitle(detail)
        .active(on)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(kind.icon));
    let entry = Rc::downgrade(entry);
    row.connect_active_notify(move |row| {
        // Going back to the real state is not a request.
        if row.is_active() != on
            && let Some(entry) = entry.upgrade()
        {
            offer(&entry, row, kind, !on);
        }
    });
    row.upcast()
}

fn locked(entry: &Entry, program: &Program, kind: &'static Kind, state: State) -> gtk::Widget {
    let text = match state {
        Err(Failure::NoResponse) => "Did not respond",
        Err(_) => "Could not read this connection",
        Ok(_) => "Changed outside Settings",
    };
    let row = row(kind.title, text);
    row.add_prefix(&gtk::Image::from_icon_name(kind.icon));
    if state == Ok(Connection::Changed)
        && let Some(plan) = entry.client.plan(&entry.catalog, kind.link)
    {
        let command = entry.host.shell_text(&program.path, &plan.remove);
        row.add_suffix(&copy_button(command, "Copy the command that removes it"));
    }
    let switch = gtk::Switch::builder()
        .valign(gtk::Align::Center)
        .sensitive(false)
        .build();
    row.add_suffix(&switch);
    row.upcast()
}

fn offer(entry: &Rc<Entry>, switch: &adw::SwitchRow, kind: &'static Kind, on: bool) {
    let (Some(program), Some(plan)) = (
        entry.program(),
        entry.client.plan(&entry.catalog, kind.link),
    ) else {
        return switch.set_active(!on);
    };
    let name = &entry.client.name;
    let title = kind.title;
    let (heading, body, action, steps) = if on {
        let note = if kind.note.is_empty() {
            String::new()
        } else {
            format!("\n\n{}", kind.note)
        };
        (
            format!("Connect {title}?"),
            format!("{name} {}{note}", kind.reach),
            "Connect",
            &plan.add,
        )
    } else {
        (
            format!("Disconnect {title}?"),
            if kind.link == DESKTOP {
                format!(
                    "New {name} sessions can no longer use it. This also revokes its permissions."
                )
            } else {
                format!("New {name} sessions can no longer use it.")
            },
            "Disconnect",
            &plan.remove,
        )
    };
    let folders = match std::env::var(&entry.client.state.env) {
        Ok(folder) if !folder.is_empty() => folder,
        _ => entry.client.state.paths.join(" and "),
    };
    let mut rows = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let command = entry
            .host
            .shell_text(&program.path, std::slice::from_ref(step));
        rows.push((if index == 0 { "Runs" } else { "Then" }, command));
    }
    rows.push(("Changes", folders));
    rows.push(("Applies to", "New sessions".into()));
    let details = facts(&rows);
    let (owner, row) = (entry.clone(), switch.clone());
    confirm(
        switch,
        &heading,
        &body,
        action,
        adw::ResponseAppearance::Suggested,
        Some(details.upcast_ref()),
        move |yes| {
            if yes {
                change(&owner, &program, kind, on);
            } else {
                row.set_active(!on);
            }
        },
    );
}

fn change(entry: &Rc<Entry>, program: &Program, kind: &'static Kind, on: bool) {
    entry.set_changing(true);
    let entry = entry.clone();
    let program = program.clone();
    glib::spawn_future_local(async move {
        let (host, catalog, client) = (
            entry.host.clone(),
            entry.catalog.clone(),
            entry.client.clone(),
        );
        let result =
            gio::spawn_blocking(move || host.connect(&catalog, &client, &program, kind.link, on))
                .await
                .unwrap_or(Err(Failure::Failed(-1)));
        // Grants are kept by label and would return with the next connection.
        let revoked = on
            || result.is_err()
            || kind.link != DESKTOP
            || broker::revoke_all(&entry.client.id).await.is_ok();
        entry.set_changing(false);
        if !revoked && let Some(row) = entry.visible_row() {
            error(
                &row,
                "Permissions Were Not Revoked",
                &format!(
                    "{} is disconnected, but its permissions are still saved. Revoke them under Permissions.",
                    entry.client.name
                ),
            );
        }
        if let Err(failure) = result
            && let Some(row) = entry.visible_row()
        {
            let name = &entry.client.name;
            let text = match failure {
                Failure::NoResponse => format!("{name} did not respond."),
                Failure::Conflict => {
                    "The entry was changed outside Settings, so it was left alone.".into()
                }
                _ => format!("{name} did not accept the change."),
            };
            error(&row, &format!("Could Not Change {}", kind.title), &text);
        }
        entry.check();
    });
}

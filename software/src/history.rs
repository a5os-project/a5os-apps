//! Show the same per-user and system records Flatpak reads from the journal.
use crate::{Store, flatpak, views};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

fn entries(output: &str) -> impl Iterator<Item = (&str, &str, &str, &str)> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let (time, change, id, scope) = (
                fields.next()?,
                fields.next()?,
                fields.next()?,
                fields.next()?,
            );
            let change = match change {
                "deploy install" => "Installed",
                "deploy update" | "update" => "Updated",
                "uninstall" => "Removed",
                "pull" => return None,
                other => other,
            };
            let scope = match scope {
                "user" => crate::Scope::User.label(),
                "system" => crate::Scope::System.label(),
                other => other,
            };
            (!id.is_empty() && !time.is_empty()).then_some((time, change, id, scope))
        })
        .take(100)
}

impl Store {
    pub fn history(self: &Rc<Self>) {
        self.navigate(2);
        let content = views::page();
        let loading = views::loading("Reading Flatpak history…");
        content.append(&loading);
        self.push_view("Update History", &content);
        let task = gio::Cancellable::new();
        content.connect_unmap(glib::clone!(
            #[strong]
            task,
            move |_| task.cancel()
        ));
        glib::spawn_future_local(async move {
            let result = flatpak::run(
                &task,
                &[
                    "history",
                    "--reverse",
                    "--since=90days",
                    "--columns=time,change,application,installation",
                ],
            )
            .await;
            if task.is_cancelled() {
                return;
            }
            content.remove(&loading);
            let output = match result {
                Ok(value) => value,
                Err(message) => {
                    let state = a5os_ui::empty_state(
                        "dialog-warning-symbolic",
                        "Can’t Read History",
                        "Flatpak could not read the journal.",
                    );
                    state.append(&views::text(&message, &[]));
                    state.append(
                        &gtk::Button::builder()
                            .label("Try Again")
                            .action_name("win.history")
                            .halign(gtk::Align::Center)
                            .build(),
                    );
                    content.append(&state);
                    return;
                }
            };
            let rows = views::list();
            for (time, change, id, scope) in entries(&output) {
                let row = adw::ActionRow::builder().use_markup(false).build();
                row.set_title(id);
                row.set_subtitle(&format!("{change} · {time} · {scope}"));
                rows.append(&row);
            }
            if rows.first_child().is_some() {
                let (group, _) = views::section("Recent Flatpak Changes");
                group.append(&views::text(
                    "Up to 100 app and runtime changes from the last 90 days.",
                    &["a5os-muted"],
                ));
                group.append(&rows);
                content.append(&group);
            } else {
                content.append(&a5os_ui::empty_state(
                    "document-open-recent-symbolic",
                    "No Recent Changes",
                    "No Flatpak changes are visible in the journal for the last 90 days.",
                ));
            }
        });
    }
}

#[test]
fn history_is_bounded_and_skips_incomplete_records() {
    let line = "2026-10-12 21:00:00\tupdate\torg.mozilla.firefox\tsystem\n";
    assert_eq!(entries(line).next().unwrap().2, "org.mozilla.firefox");
    assert_eq!(entries(&line.replace("update", "pull")).count(), 0);
    assert_eq!(
        entries(&line.replace("update", "deploy install"))
            .next()
            .unwrap()
            .1,
        "Installed"
    );
    assert_eq!(entries(&line.repeat(120)).count(), 100);
    assert_eq!(entries("missing fields\n").count(), 0);
}

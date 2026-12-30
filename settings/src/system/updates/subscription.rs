//! Only fixed operations on the installed helper can request authorization.
//! The helper checks the expected state again after the administrator prompt.
use super::{PANEL, Panel, Restart};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::Cell, path::Path, process::Command};

#[cfg(not(test))]
pub(super) fn helper(write: bool) -> Command {
    const TOOL: &str = "/usr/share/a5os/updates.py";
    if write {
        let mut command = Command::new("/usr/bin/pkexec");
        command.arg(TOOL);
        command
    } else {
        Command::new(TOOL)
    }
}

#[cfg(test)]
pub(super) fn helper(_: bool) -> Command {
    Command::new("fixture-updates")
}

/// What the helper's status reports. The first line names the subscription.
#[derive(Clone, Copy)]
struct Report {
    state: &'static str,
    /// The automatic update kept A5OS packages back.
    review: bool,
    /// Whether Debian's security updates install automatically, if known.
    security: Option<bool>,
    /// No check has succeeded for days.
    unchecked: bool,
}

const UNAVAILABLE: Report = Report {
    state: "unavailable",
    review: false,
    security: None,
    unchecked: false,
};

fn read() -> Report {
    let Ok(result) = helper(false).arg("status").output() else {
        return UNAVAILABLE;
    };
    let text = String::from_utf8_lossy(&result.stdout);
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let states = [
        "off",
        "offer",
        "stable",
        "testing",
        "stable-legacy",
        "testing-legacy",
        "stable-auto",
        "testing-auto",
        "custom",
    ];
    let Some(state) = states
        .into_iter()
        .find(|s| result.status.success() && first == *s)
    else {
        return UNAVAILABLE;
    };
    let mut report = Report {
        state,
        ..UNAVAILABLE
    };
    for line in lines {
        match line.split_once(' ') {
            Some(("kept-back", _)) => report.review = true,
            Some(("security", choice)) => report.security = Some(choice == "automatic"),
            Some(("unchecked", _)) => report.unchecked = true,
            _ => {}
        }
    }
    report
}

pub(super) struct Subscription {
    channel: adw::ComboRow,
    automatic: adw::SwitchRow,
    migrate: adw::ActionRow,
    message: adw::ActionRow,
    security: adw::SwitchRow,
    unchecked: adw::ActionRow,
    report: Cell<Report>,
    loaded: Cell<bool>,
    busy: Cell<bool>,
}

impl Subscription {
    pub fn new(group: &adw::PreferencesGroup) -> Self {
        // A warning comes before the choices.
        let unchecked = crate::widgets::info(
            group,
            "Updates Not Checked",
            "The daily check has failed for several days. Check your connection, then select Check for Updates.",
        );
        unchecked.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        unchecked.set_visible(false);
        let channel = adw::ComboRow::builder()
            .title("A5OS Channel")
            .model(&gtk::StringList::new(&["Off", "Stable", "Testing"]))
            .visible(false)
            .build();
        channel.connect_selected_notify(|row| {
            if row.is_sensitive() {
                let choice = ["off", "stable", "testing"][row.selected() as usize];
                PANEL.with(|panel| panel.subscription.confirm(choice));
            }
        });
        group.add(&channel);
        let migrate = adw::ActionRow::builder()
            .title("Refresh Subscription")
            .subtitle("Include all A5OS packages and keep your current channel.")
            .activatable(true)
            .visible(false)
            .build();
        migrate.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        migrate.connect_activated(|_| {
            PANEL.with(|panel| {
                let sub = &panel.subscription;
                sub.confirm(sub.report.get().state.split('-').next().unwrap());
            })
        });
        group.add(&migrate);
        let automatic = adw::SwitchRow::builder()
            .title("Install A5OS Updates Automatically")
            .subtitle("Install signed updates for everyone without restarting.")
            .visible(false)
            .build();
        automatic.connect_active_notify(|row| {
            if row.is_sensitive() {
                let choice = if row.is_active() {
                    "automatic"
                } else {
                    "manual"
                };
                PANEL.with(|panel| panel.subscription.confirm(choice));
            }
        });
        group.add(&automatic);
        let message = crate::widgets::info(group, "A5OS Channel", "Reading configuration…");
        let security = adw::SwitchRow::builder()
            .title("Install Debian Security Updates Automatically")
            .subtitle("Install Debian’s security fixes for everyone without restarting.")
            .visible(false)
            .build();
        security.connect_active_notify(|row| {
            if row.is_sensitive() {
                let choice = if row.is_active() {
                    "security-automatic"
                } else {
                    "security-manual"
                };
                PANEL.with(|panel| panel.subscription.confirm(choice));
            }
        });
        group.add(&security);
        Self {
            channel,
            automatic,
            migrate,
            message,
            security,
            unchecked,
            report: Cell::new(UNAVAILABLE),
            loaded: Cell::new(false),
            busy: Cell::new(false),
        }
    }

    fn show(&self, report: Report) {
        self.report.set(report);
        let state = report.state;
        self.security.set_visible(report.security.is_some());
        self.security.set_active(report.security == Some(true));
        self.unchecked.set_visible(report.unchecked);
        let legacy = state.ends_with("-legacy");
        let enabled = state.starts_with("stable") || state.starts_with("testing");
        let editable = enabled || matches!(state, "off" | "offer");
        self.channel.set_visible(editable);
        self.migrate.set_visible(legacy);
        self.automatic.set_visible(enabled && !legacy);
        self.message.set_visible(!editable);
        self.message.set_subtitle(if state == "custom" {
            "Managed by your administrator"
        } else {
            "Update preferences unavailable"
        });
        self.channel.set_subtitle(match state {
            "offer" | "off" => "Choose Stable for daily update checks.",
            "testing" | "testing-auto" => "Check daily for preview builds.",
            _ if legacy => "Refresh to enable daily checks.",
            _ => "Check daily for tested releases.",
        });
        self.channel.set_selected(if state.starts_with("testing") {
            2
        } else {
            u32::from(enabled)
        });
        self.automatic.set_active(state.ends_with("-auto"));
        self.automatic.set_subtitle(if report.review {
            "Some updates need your review. Select Check for Updates."
        } else {
            "Install signed updates for everyone without restarting."
        });
    }

    fn confirm(&self, choice: &'static str) {
        let report = self.report.get();
        let current = report.state;
        let (heading, body) = match choice {
            "security-automatic" => (
                "Install Debian security updates automatically?",
                "The daily check will install Debian’s security fixes for everyone. Other Debian updates wait for you. Your computer will not restart automatically.",
            ),
            "security-manual" => (
                "Stop automatic security updates?",
                "Security fixes will wait until someone installs them here. Until then, this computer stays exposed to known problems. Daily checks and notifications will continue.",
            ),
            "automatic" => (
                "Install A5OS updates automatically?",
                "The daily check will install signed updates from this channel for everyone. Some updates may still need manual review. Your computer will not restart automatically.",
            ),
            "manual" => (
                "Stop automatic installation?",
                "Daily checks and notifications will continue. You can install updates in Settings.",
            ),
            "off" => (
                "Turn off A5OS updates?",
                "This removes the A5OS source for everyone and stops daily A5OS checks. Debian updates and installed apps stay in place.",
            ),
            _ if current.ends_with("-legacy") && current.starts_with(choice) => (
                "Refresh the A5OS subscription?",
                "Verify the current archive and include all A5OS packages. Your channel will stay the same.",
            ),
            "testing" => (
                "Switch to Testing?",
                "Preview builds may be unstable. Returning to Stable will not downgrade installed packages. Automatic installation will be off.",
            ),
            _ => (
                "Subscribe to Stable?",
                "Check daily for tested releases. Newer packages stay installed until Stable catches up. Automatic installation will be off.",
            ),
        };
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        dialog.add_responses(&[("cancel", "Cancel"), ("apply", "Apply")]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        dialog.connect_response(None, move |_, response| {
            PANEL.with(|panel| {
                if response == "apply" && panel.preferences.is_mapped() {
                    panel.load_subscription(Some((current, choice)));
                } else {
                    panel.subscription.sync(report);
                }
            })
        });
        // The channel row is hidden for a custom subscription.
        let parent = if self.channel.is_mapped() {
            self.channel.upcast_ref::<gtk::Widget>()
        } else {
            self.security.upcast_ref()
        };
        dialog.present(Some(parent));
    }

    fn sync(&self, report: Report) {
        for row in [
            self.channel.upcast_ref::<gtk::Widget>(),
            self.automatic.upcast_ref(),
            self.security.upcast_ref(),
        ] {
            row.set_sensitive(false);
        }
        self.show(report);
        self.channel.set_sensitive(true);
        self.automatic.set_sensitive(true);
        self.security.set_sensitive(true);
    }
}

impl Panel {
    pub(super) fn load_subscription(&self, change: Option<(&'static str, &'static str)>) {
        if self.subscription.busy.replace(true) {
            return;
        }
        self.preferences.set_sensitive(false);
        self.actions.set_sensitive(false);
        if change.is_some() {
            self.subscription.channel.set_subtitle("Applying changes…");
        }
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let failure = change.and_then(|(expected, choice)| {
                    match helper(true).args(["set", expected, choice]).output() {
                        Ok(output) if output.status.success() => None,
                        Ok(output) if matches!(output.status.code(), Some(126 | 127)) => {
                            Some("Authorization was cancelled or denied.")
                        }
                        _ => Some("Check your connection and update settings, then try again."),
                    }
                });
                (
                    read(),
                    Path::new("/run/reboot-required").exists(),
                    failure,
                    super::notes::Notes::installed(),
                )
            })
            .await;
            PANEL.with(|panel| {
                let (report, reboot, failure, installed) = result.unwrap_or((
                    UNAVAILABLE,
                    false,
                    Some("Could not read update preferences."),
                    None,
                ));
                super::clear(&panel.installed);
                if let Some(notes) = installed {
                    let group = adw::PreferencesGroup::new();
                    let row = adw::ExpanderRow::builder()
                        .title("What’s New in This Version")
                        .subtitle(format!("Installed · A5OS Horizon · Build {}", notes.build))
                        .build();
                    for section in notes.rows() {
                        row.add_row(&section);
                    }
                    group.add(&row);
                    panel.installed.append(&group);
                }
                let sub = &panel.subscription;
                let old = sub.report.get().state;
                sub.sync(report);
                sub.busy.set(false);
                panel
                    .preferences
                    .set_sensitive(!panel.spinner.get_visible());
                panel.actions.set_sensitive(true);
                if reboot {
                    panel.restart_needed(Restart::System);
                }
                if sub.loaded.replace(true) && old != report.state && !panel.spinner.get_visible() {
                    panel.reset_review();
                }
                if let Some(message) = failure
                    && panel.preferences.is_mapped()
                {
                    crate::widgets::error(
                        &panel.preferences,
                        "Could Not Change A5OS Updates",
                        message,
                    );
                }
            });
        });
    }
}

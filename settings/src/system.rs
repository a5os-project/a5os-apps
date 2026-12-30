use crate::widgets::*;
use adw::prelude::*;
use gtk::{gio, glib};
use std::path::Path;

pub fn privacy(page: &adw::PreferencesPage) {
    let alerts = group(page, "Notifications");
    if let Some(prefs) = settings(
        &alerts,
        "org.gnome.desktop.notifications",
        &["show-banners", "show-in-lock-screen"],
    ) {
        switch(
            &alerts,
            &prefs,
            "show-banners",
            "Notification Banners",
            "Show a banner when a notification arrives",
        );
        switch(
            &alerts,
            &prefs,
            "show-in-lock-screen",
            "Lock Screen Notifications",
            "Show notifications when the screen is locked",
        );
    }
    for (title, schema, rows) in [
        (
            "History",
            "org.gnome.desktop.privacy",
            &[
                ("remember-recent-files", "Remember Recent Files"),
                ("remember-app-usage", "Remember Frequently Used Apps"),
                (
                    "remove-old-temp-files",
                    "Automatically Remove Old Temporary Files",
                ),
            ][..],
        ),
        (
            "Device Access",
            "org.gnome.desktop.privacy",
            &[
                ("disable-camera", "Block Camera Access"),
                ("disable-microphone", "Block Microphone Access"),
            ][..],
        ),
        (
            "Location",
            "org.gnome.system.location",
            &[("enabled", "Location Services")][..],
        ),
        (
            "Screen Lock",
            "org.gnome.desktop.screensaver",
            &[("lock-enabled", "Lock After Screen Blanks")][..],
        ),
    ] {
        let controls = group(page, title);
        let keys = rows.iter().map(|r| r.0).collect::<Vec<_>>();
        if let Some(prefs) = settings(&controls, schema, &keys) {
            for &(key, label) in rows {
                switch(&controls, &prefs, key, label, "");
            }
        }
    }
}

pub fn system(page: &adw::PreferencesPage) {
    let people = group(page, "Accounts");
    info(
        &people,
        "Current Account",
        &glib::user_name().to_string_lossy(),
    );
    launch(
        &people,
        "Change Password",
        "Use the secure system prompt in Terminal",
        "/usr/bin/ghostty",
        &["--gtk-single-instance=false", "-e", "/usr/bin/passwd"],
    );
    launch(
        &people,
        "Online Accounts",
        "Connect calendars, mail and cloud storage",
        "/usr/bin/gnome-online-accounts-gtk",
        &[],
    );
    let clock = group(page, "Clock");
    if let Some(prefs) = settings(
        &clock,
        "org.gnome.desktop.interface",
        &[
            "clock-show-weekday",
            "clock-show-date",
            "clock-show-seconds",
        ],
    ) {
        switch(&clock, &prefs, "clock-show-weekday", "Show Weekday", "");
        switch(&clock, &prefs, "clock-show-date", "Show Date", "");
        switch(&clock, &prefs, "clock-show-seconds", "Show Seconds", "");
    }
    let access = group(page, "Accessibility");
    if let Some(prefs) = settings(
        &access,
        "org.gnome.desktop.a11y.interface",
        &["high-contrast", "reduced-motion"],
    ) {
        switch(&access, &prefs, "high-contrast", "High Contrast", "");
        reduce_motion(&access, &prefs);
    }
    if let Some(prefs) = settings(
        &access,
        "org.gnome.desktop.a11y.applications",
        &["screen-keyboard-enabled", "screen-reader-enabled"],
    ) {
        switch(
            &access,
            &prefs,
            "screen-keyboard-enabled",
            "On-Screen Keyboard",
            "",
        );
        switch(
            &access,
            &prefs,
            "screen-reader-enabled",
            "Screen Reader",
            "",
        );
    }
}

// This key names a preference, which a switch cannot bind to directly.
fn reduce_motion(group: &adw::PreferencesGroup, prefs: &gio::Settings) {
    let row = adw::SwitchRow::builder().title("Reduce Motion").build();
    prefs
        .bind("reduced-motion", &row, "active")
        .mapping(|value, _| Some((value.str()? == "reduce").to_value()))
        .set_mapping(|value, _| {
            let on = value.get::<bool>().ok()?;
            Some(if on { "reduce" } else { "no-preference" }.to_variant())
        })
        .build();
    group.add(&row);
}

mod packagekit;
mod updates;
pub use updates::updates;

pub fn developer(page: &adw::PreferencesPage) {
    let tools = group(page, "Development Tools");
    tools.set_description(Some("Programs found in the system binary directory"));
    for (title, names) in [
        (
            "Compilers and Runtimes",
            &["rustc", "cargo", "clang", "go", "node", "python3"][..],
        ),
        (
            "Terminal and Utilities",
            &["ghostty", "git", "podman", "sculta"][..],
        ),
    ] {
        let installed = names
            .iter()
            .filter(|name| Path::new("/usr/bin").join(name).is_file())
            .copied()
            .collect::<Vec<_>>();
        info(
            &tools,
            title,
            &if installed.is_empty() {
                "None detected".to_string()
            } else {
                installed.join("  ·  ")
            },
        );
    }
    let agents = group(page, "Agent Workspaces");
    agents.set_description(Some(
        "Run these commands in a terminal. Workspaces share your file permissions.",
    ));
    for (title, command) in [
        ("Check workstation health", "agent-doctor"),
        ("Start a separate checkout", "agent-worktree NAME"),
        ("Limit a build’s resource use", "agent-job COMMAND"),
        ("List running workspaces", "agent-list"),
        (
            "Read the local guide",
            "less /usr/share/doc/a5os-desktop/agents.md",
        ),
    ] {
        let row = info(&agents, title, command);
        let copy = a5os_ui::button("edit-copy-symbolic", "Copy command");
        copy.set_valign(gtk::Align::Center);
        copy.add_css_class("flat");
        copy.connect_clicked(move |button| button.clipboard().set_text(command));
        row.add_suffix(&copy);
    }
}

mod about;
pub use about::about;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Runs with the other bindings, which need a private display.
    pub(crate) fn reduce_motion_binding() {
        let page = adw::PreferencesPage::new();
        system(&page);
        let row = crate::desktop::tests::find(&page, &|row: &adw::SwitchRow| {
            row.title() == "Reduce Motion"
        })
        .unwrap();
        let prefs = gio::Settings::new("org.gnome.desktop.a11y.interface");
        assert!(!row.is_active());
        row.set_active(true);
        assert_eq!(prefs.string("reduced-motion"), "reduce");
        prefs.set_string("reduced-motion", "no-preference").unwrap();
        assert!(!row.is_active());
        prefs.set_string("reduced-motion", "reduce").unwrap();
        assert!(row.is_active());
        row.set_active(false);
        assert_eq!(prefs.string("reduced-motion"), "no-preference");
    }
}

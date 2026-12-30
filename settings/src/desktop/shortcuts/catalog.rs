//! Group by what the user wants to do, independently of the schema that owns it.
use super::{Shortcut, ShortcutGroup};
use crate::widgets::settings;
use adw::prelude::*;
use gtk::{gio, glib};

fn numbered(prefs: &gio::Settings, prefix: &str, action: &str) -> Vec<Shortcut> {
    let schema = prefs.settings_schema().unwrap();
    (1..=10)
        .filter_map(|n| {
            let key = format!("{prefix}-{n}");
            schema
                .has_key(&key)
                .then(|| Shortcut::new(prefs, &key, &format!("{action} Workspace {n}")))
        })
        .collect()
}

pub(super) fn groups(page: &adw::PreferencesPage) -> [ShortcutGroup; 3] {
    let mut daily = ShortcutGroup::new(page, "Everyday Shortcuts");
    let mut tasks = ShortcutGroup::new(page, "Browse by Task");
    let mut spaces = ShortcutGroup::new(page, "Workspaces");
    let mut common = Vec::new();
    let mut apps = Vec::new();
    let mut preferences = Vec::new();
    let mut navigation = Vec::new();
    let mut send = Vec::new();
    let mut tiling = Vec::new();
    let mut focus = Vec::new();
    let mut media = Vec::new();
    let mut windows = Vec::new();
    let mut switch = Vec::new();
    let mut follow = Vec::new();

    for id in [
        "org.a5os.shortcuts",
        "org.a5os.controls",
        "org.a5os.power",
        "org.a5os.tiling",
        "org.a5os.osd",
        "org.a5os.overview",
    ] {
        let Some(schema) =
            gio::SettingsSchemaSource::default().and_then(|source| source.lookup(id, true))
        else {
            continue;
        };
        let prefs = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
        if id == "org.a5os.shortcuts" {
            send = numbered(&prefs, "a5os-send-to-workspace", "Send Window to");
        }
        let mut actions = Vec::new();
        for key in schema.list_keys() {
            if !super::super::bindings::is_binding(id, &key)
                || prefs.value(&key).type_() != glib::VariantTy::STRING_ARRAY
                || key.starts_with("a5os-send-to-workspace-")
            {
                continue;
            }
            let title = match key.as_str() {
                "a5os-open-power-menu" => "Power Menu".into(),
                "a5os-workspace-overview" => "Workspace Overview".into(),
                "a5os-switch-output" => "Switch Audio Output".into(),
                "a5os-brightness-up-precise" => "Raise Brightness by 1%".into(),
                "a5os-brightness-down-precise" => "Lower Brightness by 1%".into(),
                _ => schema
                    .key(&key)
                    .summary()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| key.trim_start_matches("a5os-").replace('-', " ")),
            };
            actions.push((title, key));
        }
        actions.sort();
        for (title, key) in actions {
            let item = Shortcut::new(&prefs, &key, &title);
            match key.as_str() {
                "a5os-open-lumen" => {
                    item.row.set_subtitle("Super also works with Lumen enabled");
                    common.push(item);
                }
                "a5os-open-power-menu" | "a5os-open-clipboard" => common.push(item),
                "a5os-shortcuts" | "a5os-sound" | "a5os-bluetooth" | "a5os-wifi"
                | "a5os-wallpaper" => preferences.push(item),
                name if name.ends_with("-workspace") || id == "org.a5os.overview" => {
                    navigation.push(item)
                }
                name if name.starts_with("a5os-focus-") || name.starts_with("a5os-swap-") => {
                    focus.push(item)
                }
                _ if id == "org.a5os.tiling" => tiling.push(item),
                _ if id == "org.a5os.osd" => media.push(item),
                _ => apps.push(item),
            }
        }
    }
    if let Some(prefs) = settings(
        &daily.group,
        "org.gnome.shell.keybindings",
        &["show-screenshot-ui"],
    ) {
        common.push(Shortcut::new(
            &prefs,
            "show-screenshot-ui",
            "Take a Screenshot (a5snap)",
        ));
    }
    if let Some(prefs) = settings(
        &daily.group,
        "org.gnome.settings-daemon.plugins.media-keys",
        &["screensaver"],
    ) {
        common.push(Shortcut::new(&prefs, "screensaver", "Lock Screen"));
    }
    daily.add(common);

    if let Some(prefs) = settings(
        &tasks.group,
        "org.a5os.terminal",
        &["a5os-open-terminal", "a5os-quick-terminal"],
    ) {
        apps.push(Shortcut::terminal(
            &prefs,
            "a5os-open-terminal",
            "Open Terminal",
            "<Super>Return",
        ));
        apps.push(Shortcut::terminal(
            &prefs,
            "a5os-quick-terminal",
            "Toggle Quick Terminal (Ghostty)",
            "F12",
        ));
    }
    if let Some(prefs) = settings(&tasks.group, "org.gnome.desktop.wm.keybindings", &[]) {
        let schema = prefs.settings_schema().unwrap();
        for (key, title) in [
            ("switch-applications", "Switch Applications"),
            ("switch-windows", "Switch Windows"),
            ("show-desktop", "Show Desktop"),
            ("close", "Close Window"),
            ("toggle-fullscreen", "Toggle Fullscreen"),
            ("toggle-maximized", "Toggle Maximized"),
            ("switch-input-source", "Switch Input Source"),
        ] {
            if schema.has_key(key) {
                let item = Shortcut::new(&prefs, key, title);
                if key == "switch-input-source" {
                    preferences.push(item);
                } else {
                    windows.push(item);
                }
            }
        }
        switch = numbered(&prefs, "switch-to-workspace", "Switch to");
        follow = numbered(&prefs, "move-to-workspace", "Move Window to");
    }
    tasks.expand(
        "Apps & Terminal",
        "Files, browser, editor and quick terminal",
        "view-app-grid-symbolic",
        apps,
    );
    tasks.expand(
        "Settings & Input",
        "Open settings and switch keyboard layouts",
        "preferences-system-symbolic",
        preferences,
    );
    tasks.expand(
        "Manage Windows",
        "Switch, maximize and close windows",
        "window-maximize-symbolic",
        windows,
    );
    tasks.expand(
        "Window Tiling",
        "Split, resize and arrange tiles",
        "view-dual-symbolic",
        tiling,
    );
    tasks.expand(
        "Focus & Swap Windows",
        "Select a neighbor or swap two tiles",
        "focus-windows-symbolic",
        focus,
    );
    tasks.expand(
        "Sound & Brightness",
        "Change output and fine-tune brightness",
        "audio-volume-high-symbolic",
        media,
    );

    spaces.expand(
        "Workspace Navigation",
        "Overview, next, previous and last workspace",
        "preferences-desktop-multitasking-symbolic",
        navigation,
    );
    spaces.expand(
        "Switch Workspaces",
        "Go directly to a numbered workspace",
        "view-grid-symbolic",
        switch,
    );
    spaces.expand(
        "Move Window and Follow",
        "Switch to the workspace with the window",
        "go-jump-symbolic",
        follow,
    );
    spaces.expand(
        "Send Window Without Following",
        "Stay on the current workspace",
        "go-next-symbolic",
        send,
    );
    [daily, tasks, spaces]
}

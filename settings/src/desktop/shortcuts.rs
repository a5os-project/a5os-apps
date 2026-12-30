//! Keep the real controls in place while filtering so settings bindings stay live.
use super::bindings;
use crate::widgets::{group, settings};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::Cell;

struct ShortcutGroup {
    group: adw::PreferencesGroup,
    lists: Vec<ShortcutList>,
}

struct ShortcutList {
    expander: Option<(adw::ExpanderRow, gtk::Label)>,
    expanded_before_search: Cell<Option<bool>>,
    rows: Vec<adw::ActionRow>,
}

// GTK may print modifiers in a different order from the shortcut guide.
fn matches_query(text: &str, query: &str) -> bool {
    query.split_whitespace().all(|word| {
        if !word.contains('+') || word.ends_with('+') {
            return text.contains(word);
        }
        let key_name = |key| if key == "return" { "enter" } else { key };
        let mut keys: Vec<_> = word.split('+').map(key_name).collect();
        keys.sort_unstable();
        text.split_whitespace()
            .filter(|label| label.contains('+'))
            .any(|label| {
                let mut shown: Vec<_> = label.split('+').map(key_name).collect();
                shown.sort_unstable();
                keys == shown
            })
    })
}

impl ShortcutGroup {
    fn new(page: &adw::PreferencesPage, title: &str) -> Self {
        Self {
            group: group(page, title),
            lists: Vec::new(),
        }
    }

    fn add(&mut self, row: adw::ActionRow) {
        self.group.add(&row);
        self.lists.push(ShortcutList {
            expander: None,
            expanded_before_search: Cell::new(None),
            rows: vec![row],
        });
    }

    fn expand(&mut self, title: &str, icon: &str, rows: Vec<adw::ActionRow>) {
        if rows.is_empty() {
            return;
        }
        let expander = adw::ExpanderRow::builder().title(title).build();
        let image = gtk::Image::from_icon_name(icon);
        image.add_css_class("shortcut-icon");
        expander.add_prefix(&image);
        let count = gtk::Label::builder()
            .label(rows.len().to_string())
            .css_classes(["a5os-caption", "a5os-muted"])
            .build();
        expander.add_suffix(&count);
        for row in &rows {
            expander.add_row(row);
        }
        self.group.add(&expander);
        self.lists.push(ShortcutList {
            expander: Some((expander, count)),
            expanded_before_search: Cell::new(None),
            rows,
        });
    }

    fn filter(&self, query: &str) -> bool {
        let mut found = false;
        for list in &self.lists {
            let category = list
                .expander
                .as_ref()
                .map(|(e, _)| e.title())
                .unwrap_or_default();
            let mut matches = 0;
            for row in &list.rows {
                let text = format!(
                    "{} {category} {} {}",
                    self.group.title(),
                    row.title(),
                    row.subtitle().unwrap_or_default()
                )
                .to_lowercase();
                let show = matches_query(&text, query);
                row.set_visible(show);
                matches += usize::from(show);
            }
            if let Some((expander, count)) = &list.expander {
                count.set_label(&matches.to_string());
                let expand = if query.is_empty() {
                    list.expanded_before_search
                        .take()
                        .unwrap_or(expander.is_expanded())
                } else {
                    if list.expanded_before_search.get().is_none() {
                        list.expanded_before_search
                            .set(Some(expander.is_expanded()));
                    }
                    matches > 0
                };
                if expand != expander.is_expanded() {
                    // Avoid animating a list whose contents are changing as we type.
                    expander.set_visible(false);
                    expander.set_expanded(expand);
                }
                expander.set_visible(matches > 0);
            }
            found |= matches > 0;
        }
        // Keep missing-schema notices available outside search.
        self.group.set_visible(found || query.is_empty());
        found
    }
}

fn shortcuts_label(value: &glib::Variant) -> Option<glib::Value> {
    let labels: Vec<_> = value
        .get::<Vec<String>>()?
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|accel| {
            bindings::parse(&accel)
                .map(|(key, mods)| gtk::accelerator_get_label(key, mods).to_string())
                .unwrap_or(accel)
        })
        .collect();
    Some(if labels.is_empty() {
        "Disabled".to_value()
    } else {
        labels.join("  ·  ").to_value()
    })
}

fn shortcut_row(prefs: &gio::Settings, key: &str, title: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .build();
    let edit = gtk::Image::from_icon_name("document-edit-symbolic");
    edit.add_css_class("dim-label");
    row.add_suffix(&edit);
    row.add_css_class("shortcut-row");
    let key_name = key.to_string();
    prefs.bind_writable(key, &row, "activatable", false);
    row.connect_activated(glib::clone!(
        #[strong]
        prefs,
        move |row| bindings::edit(row, &prefs, &key_name)
    ));
    prefs
        .bind(key, &row, "subtitle")
        .get_only()
        .mapping(|v, _| shortcuts_label(v))
        .build();
    row
}

fn shortcut_groups(page: &adw::PreferencesPage) -> ShortcutGroup {
    let mut section = ShortcutGroup::new(page, "A5OS Shortcuts");
    let Some(source) = gio::SettingsSchemaSource::default() else {
        return section;
    };
    for (id, name, icon) in [
        (
            "org.a5os.shortcuts",
            "Navigation and Apps",
            "view-app-grid-symbolic",
        ),
        ("org.a5os.tiling", "Window Tiling", "view-dual-symbolic"),
        (
            "org.a5os.osd",
            "System Overlays",
            "audio-volume-high-symbolic",
        ),
        (
            "org.a5os.overview",
            "Workspace Overview",
            "preferences-desktop-multitasking-symbolic",
        ),
        ("org.a5os.power", "Power Menu", "system-shutdown-symbolic"),
        (
            "org.a5os.controls",
            "Clipboard History",
            "edit-paste-symbolic",
        ),
    ] {
        let Some(schema) = source.lookup(id, true) else {
            continue;
        };
        let prefs = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
        let mut rows = Vec::new();
        for key in schema.list_keys() {
            if !bindings::is_binding(id, &key)
                || prefs.value(&key).type_() != glib::VariantTy::STRING_ARRAY
            {
                continue;
            }
            let title = schema
                .key(&key)
                .summary()
                .map(|s| s.to_string())
                .unwrap_or_else(|| key.trim_start_matches("a5os-").replace('-', " "));
            rows.push((title, key));
        }
        if let [(_, key)] = rows.as_slice() {
            section.add(shortcut_row(&prefs, key, name));
        } else {
            rows.sort();
            section.expand(
                name,
                icon,
                rows.into_iter()
                    .map(|(title, key)| shortcut_row(&prefs, &key, &title))
                    .collect(),
            );
        }
    }
    if let Some(prefs) = settings(
        &section.group,
        "org.gnome.settings-daemon.plugins.media-keys",
        &["screensaver"],
    ) {
        section.add(shortcut_row(&prefs, "screensaver", "Lock Screen"));
    }
    section
}

fn terminal_binding(
    group: &mut ShortcutGroup,
    prefs: &gio::Settings,
    key: &'static str,
    title: &str,
    accel: &'static str,
) {
    let row = adw::SwitchRow::builder()
        .title(title)
        .use_markup(false)
        .build();
    prefs
        .bind(key, &row, "active")
        .mapping(move |v, _| {
            Some(
                v.get::<Vec<String>>()?
                    .iter()
                    .any(|s| s == accel)
                    .to_value(),
            )
        })
        .set_mapping(glib::clone!(
            #[strong]
            prefs,
            move |v, _| {
                let mut keys = prefs.get::<Vec<String>>(key);
                keys.retain(|s| s != accel);
                if v.get::<bool>().ok()? {
                    keys.push(accel.to_owned());
                }
                Some(keys.to_variant())
            }
        ))
        .build();
    prefs
        .bind(key, &row, "subtitle")
        .get_only()
        .mapping(|v, _| shortcuts_label(v))
        .build();
    group.add(row.upcast());
}

pub fn shortcuts(page: &adw::PreferencesPage) {
    page.add_css_class("shortcut-page");
    let filter = gtk::SearchEntry::builder()
        .placeholder_text("Find an action or key combination")
        .build();
    let search = group(page, "");
    search.add(&filter);
    let controls = shortcut_groups(page);
    let mut terminal = ShortcutGroup::new(page, "Terminal");
    if let Some(prefs) = settings(
        &terminal.group,
        "org.a5os.terminal",
        &["a5os-open-terminal", "a5os-quick-terminal"],
    ) {
        terminal_binding(
            &mut terminal,
            &prefs,
            "a5os-open-terminal",
            "Open Terminal with Super+Enter",
            "<Super>Return",
        );
        terminal_binding(
            &mut terminal,
            &prefs,
            "a5os-quick-terminal",
            "Toggle Ghostty with F12",
            "F12",
        );
    }
    let mut desktop = ShortcutGroup::new(page, "Desktop");
    let lumen = adw::ActionRow::builder()
        .title("Open Lumen")
        .subtitle("Super, when the Lumen extension is enabled")
        .subtitle_selectable(true)
        .build();
    desktop.add(lumen);
    if let Some(prefs) = settings(
        &desktop.group,
        "org.gnome.shell.keybindings",
        &["show-screenshot-ui"],
    ) {
        desktop.add(shortcut_row(&prefs, "show-screenshot-ui", "a5snap"));
    }
    if let Some(prefs) = settings(
        &desktop.group,
        "org.gnome.desktop.wm.keybindings",
        &[
            "switch-to-workspace-1",
            "switch-to-workspace-2",
            "switch-to-workspace-3",
            "switch-to-workspace-4",
            "switch-to-workspace-5",
        ],
    ) {
        for (prefix, title, action) in [
            ("switch-to-workspace", "Switch Workspaces", "Switch to"),
            ("move-to-workspace", "Move Window and Follow", "Move to"),
        ] {
            let mut rows = Vec::new();
            for n in 1..=10 {
                rows.push(shortcut_row(
                    &prefs,
                    &format!("{prefix}-{n}"),
                    &format!("{action} Workspace {n}"),
                ));
            }
            desktop.expand(title, "preferences-desktop-multitasking-symbolic", rows);
        }
    }
    let mut windows = ShortcutGroup::new(page, "Window Management");
    if let Some(prefs) = settings(
        &windows.group,
        "org.gnome.desktop.wm.keybindings",
        &["switch-applications", "switch-windows", "show-desktop"],
    ) {
        for (key, title) in [
            ("switch-applications", "Switch Applications"),
            ("switch-windows", "Switch Windows"),
            ("show-desktop", "Show Desktop"),
            ("close", "Close Window"),
            ("toggle-fullscreen", "Toggle Fullscreen"),
            ("toggle-maximized", "Toggle Maximized"),
            ("switch-input-source", "Switch Input Source"),
        ] {
            windows.add(shortcut_row(&prefs, key, title));
        }
    }

    let empty = a5os_ui::empty_state(
        "system-search-symbolic",
        "No shortcuts found",
        "Try an action like “Lock” or a key like “F12”.",
    );
    empty.set_visible(false);
    search.add(&empty);
    let groups = std::rc::Rc::new([controls, terminal, desktop, windows]);
    filter.connect_activate(glib::clone!(
        #[strong]
        groups,
        move |entry| {
            if entry.text().trim().is_empty() {
                return;
            }
            if let Some(row) = groups
                .iter()
                .flat_map(|group| &group.lists)
                .flat_map(|list| &list.rows)
                .find(|row| row.get_visible() && row.is_activatable())
            {
                if row.is::<adw::SwitchRow>() {
                    row.grab_focus();
                } else {
                    ActionRowExt::activate(row);
                }
            }
        }
    ));
    filter.connect_changed(glib::clone!(
        #[weak]
        page,
        move |entry| {
            let query = entry.text().trim().to_lowercase();
            let mut found = false;
            for group in groups.iter() {
                found |= group.filter(&query);
            }
            empty.set_visible(!found && !query.is_empty());
            page.scroll_to_top();
        }
    ));
    filter.connect_stop_search(|entry| entry.set_text(""));
    page.connect_map(move |_| {
        filter.grab_focus();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_accepts_the_documented_modifier_order_and_whole_keys() {
        assert!(matches_query("lock screen ctrl+super+l", "super+ctrl+l"));
        assert!(matches_query("lock screen ctrl+super+l", "lock ctrl"));
        assert!(matches_query("shift+super+return", "super+shift+enter"));
        assert!(matches_query(
            "toggle maximized alt+super+f  ·  alt+f10",
            "alt+f10"
        ));
        assert!(!matches_query("lock screen ctrl+super+l", "super+l"));
        assert!(!matches_query("focus left super+left", "super+l"));
    }
}

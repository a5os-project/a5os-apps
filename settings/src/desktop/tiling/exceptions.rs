//! Automatic tiling exceptions also work for uninstalled apps and X11 window classes.
use crate::widgets::error;
use adw::prelude::*;
use gtk::{gio, glib};

const KEY: &str = "floating-apps";

fn normalized(id: &str) -> String {
    id.trim()
        .to_ascii_lowercase()
        .trim_end_matches(".desktop")
        .to_owned()
}

fn add(parent: &impl IsA<gtk::Widget>, prefs: &gio::Settings, id: &str) -> bool {
    let mut ids = prefs.get::<Vec<String>>(KEY);
    let name = normalized(id);
    if name.is_empty() || id.chars().any(char::is_control) {
        error(
            parent,
            "Enter an application ID or window class",
            "For example, org.a5os.Calculator",
        );
        return false;
    }
    if ids.iter().any(|old| normalized(old) == name) {
        return true;
    }
    ids.push(id.trim().to_owned());
    if let Err(e) = prefs.set_strv(KEY, ids) {
        error(parent, "Could not add exception", &e.to_string());
        return false;
    }
    true
}

fn installed(prefs: &gio::Settings) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title("Installed Apps")
        .expression(gtk::StringObject::this_expression("string"))
        .enable_search(true)
        .use_subtitle(true)
        .build();
    // Defer reading desktop files until the list is opened.
    row.connect_map(glib::clone!(
        #[strong]
        prefs,
        move |row| {
            if row.model().is_some() {
                return;
            }
            row.set_model(Some(&gtk::StringList::new(&["Loading apps…"])));
            let weak = row.downgrade();
            let prefs = prefs.clone();
            glib::spawn_future_local(async move {
                let apps = gio::spawn_blocking(|| {
                    let mut apps: Vec<_> = gio::AppInfo::all()
                        .into_iter()
                        .filter(|app| app.should_show())
                        .filter_map(|app| Some((app.display_name(), app.id()?)))
                        .collect();
                    apps.sort_by_cached_key(|(name, _)| name.to_lowercase());
                    apps
                })
                .await
                .unwrap_or_default();
                let Some(row) = weak.upgrade() else {
                    return;
                };
                if apps.is_empty() {
                    row.set_visible(false);
                    return;
                }
                let model = gtk::StringList::new(&["Add an exception…"]);
                for (name, _) in &apps {
                    model.append(name);
                }
                row.set_model(Some(&model));
                row.connect_selected_notify(move |row| {
                    if let Some((_, id)) = row
                        .selected()
                        .checked_sub(1)
                        .and_then(|i| apps.get(i as usize))
                    {
                        add(row, &prefs, id.trim_end_matches(".desktop"));
                        row.set_selected(0);
                    }
                });
            });
        }
    ));
    row
}

fn update(prefs: &gio::Settings, list: &gtk::ListBox, row: &adw::ExpanderRow) {
    list.remove_all();
    let ids = prefs.get::<Vec<String>>(KEY);
    row.set_subtitle(&match ids.len() {
        0 => "Exclude apps from automatic tiling".to_owned(),
        1 => "1 app excluded from automatic tiling".to_owned(),
        n => format!("{n} apps excluded from automatic tiling"),
    });
    list.set_visible(!ids.is_empty());
    for id in ids {
        let item = adw::ActionRow::builder()
            .title(&id)
            .use_markup(false)
            .build();
        let remove = gtk::Button::builder()
            .icon_name("list-remove-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text(format!("Remove {id}"))
            .css_classes(["flat"])
            .build();
        remove.connect_clicked(glib::clone!(
            #[strong]
            prefs,
            move |button| {
                let mut ids = prefs.get::<Vec<String>>(KEY);
                ids.retain(|other| other != &id);
                if let Err(e) = prefs.set_strv(KEY, ids) {
                    error(button, "Could not remove exception", &e.to_string());
                }
            }
        ));
        item.add_suffix(&remove);
        list.append(&item);
    }
}

pub(super) fn row(prefs: &gio::Settings) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder().title("Floating Apps").build();
    row.add_row(&installed(prefs));
    let entry = adw::EntryRow::builder()
        .title("App ID or Window Class")
        .max_length(255)
        .build();
    let plus = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add exception")
        .valign(gtk::Align::Center)
        .sensitive(false)
        .css_classes(["flat"])
        .build();
    entry.add_suffix(&plus);
    entry.connect_changed(glib::clone!(
        #[weak]
        plus,
        move |entry| plus.set_sensitive(!entry.text().trim().is_empty())
    ));
    entry.connect_entry_activated(glib::clone!(
        #[weak]
        plus,
        move |_| if plus.is_sensitive() {
            plus.emit_clicked();
        }
    ));
    plus.connect_clicked(glib::clone!(
        #[strong]
        prefs,
        #[weak]
        entry,
        move |_| {
            if add(&entry, &prefs, &entry.text()) {
                entry.set_text("");
                entry.grab_focus();
            }
        }
    ));
    row.add_row(&entry);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["nested"])
        .build();
    row.add_row(&list);
    prefs.bind_writable(KEY, &row, "sensitive", false);
    prefs.connect_changed(
        Some(KEY),
        glib::clone!(
            #[weak]
            row,
            #[weak]
            list,
            move |prefs, _| update(prefs, &list, &row)
        ),
    );
    update(prefs, &list, &row);
    row
}

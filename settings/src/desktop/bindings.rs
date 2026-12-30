//! Capture one accelerator without overwriting secondary shortcuts.
use super::shortcuts::keys;
use crate::widgets::error;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

// Mutter also accepts physical XKB keycodes for shortcuts such as tile
// resizing. Use the same keymap for the displayed label and conflict checks.
pub(super) fn parse(accel: &str) -> Option<(gdk::Key, gdk::ModifierType)> {
    gtk::accelerator_parse(accel).or_else(|| {
        let display = gdk::Display::default()?;
        let (_, codes, mods) = gtk::accelerator_parse_with_keycode(accel, Some(&display))?;
        let keys = display.map_keycode(*codes.first()?)?;
        Some((keys.first()?.1, mods))
    })
}

// The tiling schema also has an array of application IDs for floating exceptions.
pub(super) fn is_binding(id: &str, name: &str) -> bool {
    id != "org.a5os.tiling" || name.starts_with("a5os-")
}

fn conflict(prefs: &gio::Settings, key: &str, accel: &str) -> Option<String> {
    let candidate = parse(accel)?;
    let source = gio::SettingsSchemaSource::default()?;
    for id in [
        "org.gnome.desktop.wm.keybindings",
        "org.gnome.mutter.keybindings",
        "org.gnome.mutter.wayland.keybindings",
        "org.gnome.shell.keybindings",
        "org.gnome.settings-daemon.plugins.media-keys",
        "org.a5os.terminal",
        "org.a5os.shortcuts",
        "org.a5os.tiling",
        "org.a5os.overview",
        "org.a5os.power",
        "org.a5os.controls",
        "org.a5os.osd",
    ] {
        let Some(schema) = source.lookup(id, true) else {
            continue;
        };
        let other = gio::Settings::new(id);
        for name in schema.list_keys() {
            if !is_binding(id, &name) || (prefs.schema_id().as_deref() == Some(id) && name == key) {
                continue;
            }
            if other
                .value(&name)
                .get::<Vec<String>>()
                .is_some_and(|items| items.iter().any(|s| parse(s) == Some(candidate)))
            {
                return Some(if id.starts_with("org.a5os.") {
                    schema
                        .key(&name)
                        .summary()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| name.replace('-', " "))
                } else {
                    name.replace('-', " ")
                });
            }
        }
        if id.ends_with("media-keys")
            && schema.has_key("custom-keybindings")
            && let Some(custom) = source.lookup(&format!("{id}.custom-keybinding"), true)
        {
            for path in other.strv("custom-keybindings") {
                if !path.starts_with('/') || !path.ends_with('/') || path.contains("//") {
                    continue;
                }
                let binding =
                    gio::Settings::new_full(&custom, gio::SettingsBackend::NONE, Some(&path));
                if parse(&binding.string("binding")) == Some(candidate) {
                    return Some(binding.string("name").into());
                }
            }
        }
    }
    None
}

fn valid(key: gdk::Key, mods: gdk::ModifierType) -> bool {
    // GTK reserves Tab for focus traversal, but Mutter accepts e.g. Super+Tab.
    (gtk::accelerator_valid(key, mods) || key == gdk::Key::Tab)
        && (mods.intersects(
            gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::SUPER_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::META_MASK,
        ) || (gdk::Key::F1..=gdk::Key::F35).contains(&key)
            || key == gdk::Key::Print)
}

pub(super) fn edit(row: &adw::ActionRow, prefs: &gio::Settings, key: &str) {
    let hint = if prefs.strv(key).len() > 1 {
        "Press a new combination to replace the first shortcut. Disable removes all shortcuts."
    } else {
        "Press a key combination, then Enter to save or Esc to cancel."
    };
    let dialog = adw::AlertDialog::new(Some(&row.title()), Some(hint));
    dialog.set_prefer_wide_layout(true);
    let status = gtk::Label::builder()
        .label("Current shortcut")
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["a5os-caption"])
        .build();
    let preview = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .spacing(6)
        .build();
    keys::render(&preview, &prefs.get::<Vec<String>>(key));
    let target = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["a5os-card"])
        .focusable(true)
        .build();
    target.append(&status);
    target.append(&preview);
    dialog.set_extra_child(Some(&target));
    // Keep Enter away from Reset and Disable until explicitly tabbed to.
    dialog.set_focus(Some(&target));
    dialog.add_responses(&[
        ("reset", "Reset"),
        ("disable", "Disable"),
        ("cancel", "Cancel"),
        ("set", "Set"),
    ]);
    dialog.set_response_appearance("set", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("set", false);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("set"));
    dialog.set_response_appearance("disable", adw::ResponseAppearance::Destructive);
    dialog.set_response_enabled("disable", !prefs.strv(key).is_empty());
    let capture = gtk::EventControllerKey::new();
    capture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let value = Rc::new(RefCell::new(String::new()));
    let key = key.to_owned();
    capture.connect_key_pressed(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        prefs,
        #[strong]
        key,
        #[strong]
        value,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |controller, pressed, _, state| {
            if controller
                .current_event()
                .and_then(|event| event.downcast::<gdk::KeyEvent>().ok())
                .is_some_and(|event| event.is_modifier())
            {
                return glib::Propagation::Proceed;
            }
            let mods = state & gtk::accelerator_get_default_mod_mask();
            if (mods.is_empty() && matches!(pressed, gdk::Key::Escape | gdk::Key::Return))
                || (matches!(pressed, gdk::Key::Tab | gdk::Key::ISO_Left_Tab)
                    && (mods - gdk::ModifierType::SHIFT_MASK).is_empty())
            {
                return glib::Propagation::Proceed;
            }
            let pressed = if pressed == gdk::Key::ISO_Left_Tab {
                gdk::Key::Tab
            } else {
                pressed.to_lower()
            };
            target.grab_focus();
            dialog.set_response_enabled("set", false);
            status.remove_css_class("error");
            preview.set_visible(true);
            if valid(pressed, mods) {
                let accel = gtk::accelerator_name(pressed, mods);
                keys::render(&preview, &[accel.to_string()]);
                if let Some(other) = conflict(&prefs, &key, &accel) {
                    status.set_label(&format!("Already used by {other}"));
                    status.add_css_class("error");
                } else {
                    status.set_label("New shortcut");
                    value.replace(accel.into());
                    dialog.set_response_enabled("set", true);
                    if let Some(set) = dialog.default_widget() {
                        set.grab_focus();
                    }
                }
            } else {
                preview.set_visible(false);
                status.add_css_class("error");
                status.set_label("Include Ctrl, Alt or Super, or use a function key.");
            }
            glib::Propagation::Stop
        }
    ));
    dialog.add_controller(capture);
    dialog.connect_response(
        None,
        glib::clone!(
            #[weak]
            row,
            #[strong]
            prefs,
            move |_, response| {
                let mut keys = prefs.get::<Vec<String>>(&key);
                match response {
                    "reset" => {
                        if let Some(values) = prefs
                            .default_value(&key)
                            .and_then(|v| v.get::<Vec<String>>())
                            && let Some(other) =
                                values.iter().find_map(|s| conflict(&prefs, &key, s))
                        {
                            error(&row, "Default shortcut is in use", &other);
                            return;
                        }
                        prefs.reset(&key);
                        return;
                    }
                    "disable" => keys.clear(),
                    "set" => {
                        let accel = value.borrow();
                        if let Some(other) = conflict(&prefs, &key, &accel) {
                            error(&row, "Shortcut is in use", &other);
                            return;
                        }
                        if !keys.is_empty() {
                            keys.remove(0);
                        }
                        keys.retain(|s| parse(s) != parse(accel.as_str()));
                        keys.insert(0, accel.clone());
                    }
                    _ => return,
                }
                if let Err(e) = prefs.set(&key, keys) {
                    error(&row, "Could not save shortcut", &e.to_string());
                }
            }
        ),
    );
    dialog.present(Some(row));
}

//! Keep the guide, search terms and capture dialog in the same vocabulary.
use super::bindings;
use adw::prelude::*;
use gtk::gdk;

fn parts(accel: &str) -> Vec<String> {
    let Some((key, mods)) = bindings::parse(accel) else {
        return vec![accel.to_string()];
    };
    let mut keys = Vec::new();
    for (mask, name) in [
        (gdk::ModifierType::SUPER_MASK, "Super"),
        (gdk::ModifierType::CONTROL_MASK, "Ctrl"),
        (gdk::ModifierType::SHIFT_MASK, "Shift"),
        (gdk::ModifierType::ALT_MASK, "Alt"),
        (gdk::ModifierType::META_MASK, "Meta"),
        (gdk::ModifierType::HYPER_MASK, "Hyper"),
    ] {
        if mods.contains(mask) {
            keys.push(name.to_string());
        }
    }
    let label = match key {
        gdk::Key::Return => "Enter",
        gdk::Key::Print => "Print Screen",
        gdk::Key::space => "Space",
        gdk::Key::Escape => "Esc",
        gdk::Key::AudioMute => "Mute",
        gdk::Key::MonBrightnessDown => "Brightness Down",
        gdk::Key::MonBrightnessUp => "Brightness Up",
        _ => &gtk::accelerator_get_label(key, gdk::ModifierType::empty()),
    };
    keys.push(label.to_string());
    keys
}

pub(in crate::desktop) fn label(accel: &str) -> String {
    parts(accel).join("+")
}

pub(in crate::desktop) fn render(container: &gtk::Box, accelerators: &[String]) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    for accel in accelerators.iter().filter(|s| !s.is_empty()) {
        let chord = adw::WrapBox::builder()
            .child_spacing(4)
            .line_spacing(4)
            .align(1.)
            .build();
        for part in parts(accel) {
            let cap = gtk::Label::builder()
                .label(part)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(["shortcut-key"])
                .build();
            chord.append(&cap);
        }
        container.append(&chord);
    }
    if container.first_child().is_none() {
        let disabled = gtk::Label::new(Some("Disabled"));
        disabled.add_css_class("dim-label");
        container.append(&disabled);
    }
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace("wi-fi", "wifi")
        .replace("print screen", "printscreen")
        .replace("brightness up", "brightnessup")
        .replace("brightness down", "brightnessdown")
        .replace(" +", "+")
        .replace("+ ", "+")
        .replace('−', "-")
}

fn alias(key: &str) -> &str {
    match key {
        "return" => "enter",
        "control" => "ctrl",
        "win" | "cmd" | "command" => "super",
        "escape" => "esc",
        "←" => "left",
        "→" => "right",
        "↑" => "up",
        "↓" => "down",
        _ => key,
    }
}

fn chord(text: &str) -> Vec<&str> {
    let mut keys = text.split('+').map(alias).collect::<Vec<_>>();
    keys.sort_unstable();
    keys
}

pub(super) fn matches(text: &str, labels: &[String], query: &str) -> bool {
    let text = normalize(text);
    let labels = labels.iter().map(|s| normalize(s)).collect::<Vec<_>>();
    normalize(query).split_whitespace().all(|word| {
        if word.contains('+') && !word.ends_with('+') {
            let keys = chord(word);
            return labels.iter().any(|label| chord(label) == keys);
        }
        if word
            .strip_prefix('f')
            .is_some_and(|n| n.parse::<u8>().is_ok())
        {
            return labels
                .iter()
                .any(|label| label.split('+').any(|part| part == word));
        }
        text.contains(word)
            || labels.iter().any(|label| {
                label
                    .split('+')
                    .any(|part| alias(part).contains(alias(word.trim_end_matches('+'))))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_accepts_the_documented_modifier_order_and_whole_keys() {
        let lock = ["Ctrl+Super+L".into()];
        assert!(matches("Lock Screen", &lock, "super+ctrl+l"));
        assert!(matches("Lock Screen", &lock, "lock ctrl"));
        assert!(matches("Lock Screen", &lock, "Control + Win + L"));
        assert!(!matches("Lock Screen", &lock, "super+l"));
        assert!(!matches("Focus Left", &["Super+Left".into()], "super+l"));
        assert!(matches(
            "Launch",
            &["Shift+Super+Return".into()],
            "super+shift+enter"
        ));
        assert!(matches(
            "Toggle Maximized",
            &["Super+Alt+F".into(), "Alt+F10".into()],
            "alt+f10"
        ));
        assert!(matches("Focus Left", &["Super+←".into()], "super+left"));
        assert!(matches(
            "Screenshot",
            &["Print Screen".into()],
            "print screen"
        ));
        assert!(matches("Wi-Fi Settings", &[], "wifi"));
        assert!(!matches("Terminal", &["F12".into()], "F1"));
    }
}

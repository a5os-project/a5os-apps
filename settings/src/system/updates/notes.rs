//! Optional release metadata. PackageKit remains the authority for the transaction.
use super::{Package, subscription::helper};
use adw::prelude::*;
use gtk::gio;
use serde_json::Value;
use std::{io::Write, process::Stdio};

pub(super) struct Notes {
    pub build: String,
    sections: Vec<(&'static str, Vec<String>)>,
}

impl Notes {
    fn parse(value: &Value, expected: Option<&str>) -> Option<Self> {
        let version = value["version"].as_str()?;
        if expected.is_some_and(|v| v != version) {
            return None;
        }
        let (_, build) = version.split_once("+debian14.")?;
        if build.len() > 32
            || !build
                .split('.')
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let mut sections = Vec::new();
        for (key, heading) in [("highlights", "What’s New"), ("fixes", "Fixes")] {
            let lines = value[key].as_array()?;
            if lines.len() > 6 {
                return None;
            }
            let mut bullets = Vec::new();
            for entry in lines {
                let line = entry.as_str()?;
                if line.trim().is_empty()
                    || line.chars().count() > 180
                    || line.chars().any(char::is_control)
                {
                    return None;
                }
                bullets.push(line.to_owned());
            }
            if !bullets.is_empty() {
                sections.push((heading, bullets));
            }
        }
        (!sections.is_empty()).then(|| Self {
            build: build.into(),
            sections,
        })
    }

    pub fn installed() -> Option<Self> {
        #[cfg(not(test))]
        let path = "/usr/share/a5os/whats-new.json";
        #[cfg(test)]
        let path = gtk::glib::home_dir().join("whats-new.json");
        let data = std::fs::read(path).ok()?;
        Self::parse(&serde_json::from_slice(&data).ok()?, None)
    }

    pub fn rows(&self) -> impl Iterator<Item = adw::PreferencesRow> + '_ {
        self.sections.iter().map(|(heading, lines)| {
            let row = adw::PreferencesRow::builder().activatable(false).build();
            let content = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(6)
                .margin_start(16)
                .margin_end(16)
                .margin_top(12)
                .margin_bottom(12)
                .build();
            let title = gtk::Label::builder()
                .label(*heading)
                .xalign(0.)
                .css_classes(["heading"])
                .build();
            content.append(&title);
            for text in lines {
                let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let bullet = gtk::Label::builder()
                    .label("•")
                    .valign(gtk::Align::Start)
                    .css_classes(["accent"])
                    .build();
                item.append(&bullet);
                let line = gtk::Label::builder()
                    .label(text)
                    .xalign(0.)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .selectable(true)
                    .build();
                item.append(&line);
                content.append(&item);
            }
            row.set_child(Some(&content));
            row
        })
    }
}

#[derive(Default)]
pub(super) struct Review {
    pub notes: Option<Notes>,
    pub bytes: Option<u64>,
}

pub(super) async fn review(updates: &[Package]) -> Review {
    let Some(desktop) = updates
        .iter()
        .find(|p| p.name == "a5os-desktop" && !p.blocked())
    else {
        return Review::default();
    };
    let packages: Vec<_> = updates
        .iter()
        .filter(|p| !p.blocked())
        .map(|p| (&p.name, &p.version, &p.arch))
        .collect();
    let input = serde_json::to_vec(&packages).unwrap();
    let response = gio::spawn_blocking(move || {
        let mut child = helper(false)
            .arg("review")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let sent = child.stdin.take()?.write_all(&input);
        let output = child.wait_with_output().ok()?;
        sent.ok()?;
        output.status.success().then_some(())?;
        serde_json::from_slice::<Value>(&output.stdout).ok()
    })
    .await;
    let Ok(Some(value)) = response else {
        return Review::default();
    };
    Review {
        notes: Notes::parse(&value["notes"], Some(&desktop.version)),
        bytes: value["bytes"].as_u64().filter(|n| *n > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_display_valid_notes_for_the_selected_version() {
        let version = "0.19.0+debian14.3.5";
        let mut data = json!({"version": version, "highlights": ["One & two"], "fixes": []});
        assert_eq!(Notes::parse(&data, Some(version)).unwrap().build, "3.5");
        assert!(Notes::parse(&data, Some("0.19.0+debian14.3.6")).is_none());
        for bad in [
            json!([]),
            json!([""]),
            json!(["a\nb"]),
            json!(["x".repeat(181)]),
            json!([1]),
        ] {
            data["highlights"] = bad;
            assert!(Notes::parse(&data, None).is_none());
        }
    }
}

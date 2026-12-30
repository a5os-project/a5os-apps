//! Inspect only local files. A Flathub reference is a lookup hint, never a
//! new trust root. For other bundles, let Flatpak explain its transaction
//! interactively in the user's terminal. Never pass --assumeyes.
use crate::{Store, activation};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{io::Read, path::Path, rc::Rc};

#[derive(Debug, PartialEq)]
enum Input {
    App(String),
    Flathub,
    Bundle,
    Reference(String, String),
    Repository(String, String, String),
}

fn inspect(path: &Path) -> Result<Input, &'static str> {
    let invalid = "Choose a local Flatpak bundle, reference or repository file.";
    if !path.is_absolute() || !path.is_file() {
        return Err(invalid);
    }
    let ext = path.extension().and_then(|s| s.to_str());
    if ext == Some("flatpak") {
        return Ok(Input::Bundle);
    }
    let group = match ext {
        Some("flatpakref") => "Flatpak Ref",
        Some("flatpakrepo") => "Flatpak Repo",
        _ => return Err(invalid),
    };
    let mut bytes = String::new();
    std::fs::File::open(path)
        .map_err(|_| invalid)?
        .take(262145)
        .read_to_string(&mut bytes)
        .map_err(|_| invalid)?;
    if bytes.len() > 262144 || bytes.contains('\0') {
        return Err(invalid);
    }
    parse(group, &bytes)
}

fn parse(group: &str, bytes: &str) -> Result<Input, &'static str> {
    let file = glib::KeyFile::new();
    let invalid = "The Flatpak file is missing required information.";
    file.load_from_data(bytes, glib::KeyFileFlags::NONE)
        .map_err(|_| invalid)?;
    let url = file.string(group, "Url").map_err(|_| invalid)?;
    let host = url
        .strip_prefix("https://")
        .and_then(|url| url.split('/').next())
        .unwrap_or("");
    if host.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
        || url.len() > 512
        || url
            .bytes()
            .any(|c| !c.is_ascii_graphic() || b"?#@\\".contains(&c))
    {
        return Err("Only HTTPS Flatpak sources without embedded credentials are supported.");
    }
    let flathub = matches!(
        url.trim_end_matches('/'),
        "https://dl.flathub.org/repo" | "https://flathub.org/repo"
    );
    if group == "Flatpak Ref" {
        let id = file.string(group, "Name").map_err(|_| invalid)?;
        if activation::app_id(&id).is_none() || file.boolean(group, "IsRuntime").unwrap_or(false) {
            return Err("Choose an application reference.");
        }
        if flathub && file.string(group, "Branch").is_ok_and(|s| s == "stable") {
            return Ok(Input::App(id.to_string()));
        }
        return Ok(Input::Reference(id.to_string(), url.to_string()));
    }
    if flathub {
        return Ok(Input::Flathub);
    }
    let key = file
        .string(group, "GPGKey")
        .map_err(|_| "Only signed repositories can be added.")?;
    if key.is_empty()
        || key
            .bytes()
            .any(|c| !c.is_ascii_alphanumeric() && !b"+/=".contains(&c))
    {
        return Err("This repository has an invalid signing key.");
    }
    // Import only the URL and signing key reviewed here, never redirects,
    // a supplied authenticator, command, title or installer.
    let digest =
        glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &glib::base64_decode(&key))
            .ok_or(invalid)?;
    let name = format!("source-{}-{}", host.to_ascii_lowercase(), &digest[..8]);
    Ok(Input::Repository(name, url.to_string(), key.to_string()))
}

impl Store {
    pub fn open_file(self: &Rc<Self>, uri: &str) {
        if let Some(id) = activation::link_id(uri) {
            self.request_details(id);
            return;
        }
        let Some(path) = gio::File::for_uri(uri).path() else {
            self.toast("Open a Flathub link or download the Flatpak file first.");
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let input = gio::spawn_blocking({
                let path = path.clone();
                move || inspect(&path)
            })
            .await
            .unwrap_or(Err("Couldn’t read this file."));
            let Some(s) = weak.upgrade() else { return };
            let Some(window) = s.window.upgrade() else {
                return;
            };
            if window.visible_dialog().is_some() {
                return;
            }
            let input = match input {
                Ok(Input::App(id)) => return s.request_details(&id),
                Ok(Input::Flathub) => return s.confirm_source(),
                Err(message) => {
                    a5os_ui::error_dialog("Can’t Open Flatpak", message).present(Some(&window));
                    return;
                }
                Ok(input) => input,
            };
            let (title, body, button) = match &input {
                Input::Repository(name, url, _) => (
                    "Add a Personal Repository?",
                    format!(
                        "{url}\n\n{name}\n\nOnly add sources you trust. This source supplies its own signing key and can publish future updates. It won’t be used for other apps’ dependencies."
                    ),
                    "Add Repository",
                ),
                Input::Bundle | Input::Reference(_, _) => {
                    let source = if let Input::Reference(id, url) = &input {
                        format!("{id}\n{url}\n\n")
                    } else {
                        String::new()
                    };
                    (
                        "Install with Flatpak?",
                        format!(
                            "{source}{}\n\nThis file may install software or add sources for your account. Only continue if you trust the publisher. Flatpak will handle the installation in a terminal.",
                            path.display()
                        ),
                        "Install in Terminal",
                    )
                }
                _ => unreachable!(),
            };
            let dialog = adw::AlertDialog::new(Some(title), Some(&body));
            dialog.add_responses(&[("cancel", "Cancel"), ("review", button)]);
            dialog.set_close_response("cancel");
            dialog.set_default_response(Some("cancel"));
            dialog.connect_response(
                Some("review"),
                glib::clone!(
                    #[weak]
                    s,
                    move |_, _| {
                        if let Input::Repository(name, url, key) = &input {
                            s.add_repository(name.clone(), url.clone(), key.clone());
                            return;
                        }
                        let flag = if input == Input::Bundle {
                            "--bundle"
                        } else {
                            "--from"
                        };
                        let result = gio::Subprocess::newv(
                            &[
                                "xdg-terminal-exec".as_ref(),
                                "--hold".as_ref(),
                                "--".as_ref(),
                                "flatpak".as_ref(),
                                "install".as_ref(),
                                "--user".as_ref(),
                                flag.as_ref(),
                                path.as_os_str(),
                            ],
                            gio::SubprocessFlags::NONE,
                        );
                        if result.is_err() {
                            s.toast("Couldn’t open a terminal to review this Flatpak.");
                        }
                    }
                ),
            );
            dialog.present(Some(&window));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refs_do_not_supply_flathub_keys_or_local_sources() {
        assert_eq!(
            parse(
                "Flatpak Ref",
                "[Flatpak Ref]\nName=org.kde.krita\nBranch=stable\nUrl=https://dl.flathub.org/repo/\n"
            ),
            Ok(Input::App("org.kde.krita".into()))
        );
        for url in [
            "file:///tmp/x",
            "https://bad@host/test",
            "http://insecure.example",
        ] {
            assert!(
                parse(
                    "Flatpak Repo",
                    &format!("[Flatpak Repo]\nUrl={url}\nGPGKey=YWJj\n")
                )
                .is_err()
            );
        }
        assert!(
            parse(
                "Flatpak Repo",
                "[Flatpak Repo]\nUrl=https://example.org/repo"
            )
            .is_err()
        );
    }
}

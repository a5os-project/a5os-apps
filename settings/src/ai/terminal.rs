//! Interactive clients run in their own terminal. Only catalog clients get
//! installation, sign-in or integration controls.
use super::{client::row, icon};
use crate::widgets::error;
use a5os_clients::Host;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    ffi::OsStr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub async fn run(host: &Host, program: &Path, args: &[String]) -> Result<(), glib::Error> {
    let ghostty = host.system("/usr/bin/ghostty");
    let mut argv: Vec<&OsStr> = vec![
        ghostty.as_os_str(),
        "--gtk-single-instance=false".as_ref(),
        "-e".as_ref(),
        program.as_os_str(),
    ];
    argv.extend(args.iter().map(OsStr::new));
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
    launcher.set_cwd(&host.home);
    launcher.setenv("PATH", host.search_path(), true);
    launcher.spawn(&argv)?.wait_future().await
}

/// Antigravity CLI is distributed separately. Check for the executable without
/// invoking it or inferring anything about the account.
pub struct Agy {
    host: Host,
    row: adw::ActionRow,
    website: gtk::LinkButton,
    open: gtk::Button,
}

impl Agy {
    pub fn new(host: &Host, group: &adw::PreferencesGroup) -> Self {
        let row = row("Antigravity (AGY)", "");
        row.add_prefix(&icon("agy", 48));
        let website = gtk::LinkButton::with_label("https://antigravity.google/", "Website ↗");
        website.set_valign(gtk::Align::Center);
        website.set_tooltip_text(Some("Get Antigravity from Google"));
        row.add_suffix(&website);
        let open = gtk::Button::builder()
            .label("Open")
            .valign(gtk::Align::Center)
            .tooltip_text("Open AGY in Terminal")
            .build();
        open.update_property(&[gtk::accessible::Property::Label("Open AGY in Terminal")]);
        row.add_suffix(&open);
        group.add(&row);
        let host = host.clone();
        open.connect_clicked(glib::clone!(
            #[strong]
            host,
            #[weak]
            row,
            move |_| {
                let Some(path) = executable(&host) else {
                    return error(
                        &row,
                        "AGY is unavailable",
                        "Refresh the client list and try again.",
                    );
                };
                let host = host.clone();
                let row = row.clone();
                glib::spawn_future_local(async move {
                    if let Err(problem) = run(&host, &path, &[]).await
                        && row.is_mapped()
                    {
                        error(&row, "Could not open Ghostty", problem.message());
                    }
                });
            }
        ));
        Self {
            host,
            row,
            website,
            open,
        }
    }

    pub fn refresh(&self) {
        let installed = executable(&self.host).is_some();
        self.open.set_visible(installed);
        self.website.set_visible(!installed);
        self.row.set_subtitle(if installed {
            "Google · Terminal only"
        } else {
            "Google · Install separately"
        });
    }
}

fn executable(host: &Host) -> Option<PathBuf> {
    std::env::split_paths(&host.search_path())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("agy"))
        .find(|path| {
            path.metadata()
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        })
}

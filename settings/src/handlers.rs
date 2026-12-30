//! Keep MIME choices per user. Query handlers only when the page is opened.
use crate::widgets::{error, group};
use adw::prelude::*;
use gtk::gio;
use std::cell::Cell;

pub fn defaults(page: &adw::PreferencesPage) {
    for (heading, types) in [
        (
            "Documents",
            &[
                ("Text", "text/plain"),
                ("Markdown", "text/markdown"),
                ("PDF", "application/pdf"),
                ("JSON", "application/json"),
            ][..],
        ),
        (
            "Photos and Media",
            &[
                ("JPEG", "image/jpeg"),
                ("PNG", "image/png"),
                ("MP4", "video/mp4"),
                ("MKV", "video/x-matroska"),
                ("MP3", "audio/mpeg"),
                ("FLAC", "audio/flac"),
            ][..],
        ),
        (
            "Files and Links",
            &[
                ("Archives (ZIP)", "application/zip"),
                ("Email Links", "x-scheme-handler/mailto"),
                ("Email Messages", "message/rfc822"),
                ("Magnet Links", "x-scheme-handler/magnet"),
            ][..],
        ),
    ] {
        let group = group(page, heading);
        for &(name, mime) in types {
            let current = gio::AppInfo::default_for_type(mime, false);
            let mut apps = gio::AppInfo::all_for_type(mime);
            apps.retain(|app| app.should_show() && app.id().is_some());
            apps.sort_by_key(|app| app.display_name().to_lowercase());
            if let Some(ref app) = current
                && !apps.iter().any(|a| a.equal(app))
            {
                apps.insert(0, app.clone());
            }
            let model = gtk::StringList::new(&[]);
            for app in &apps {
                model.append(&app.display_name());
            }
            if apps.is_empty() {
                super::widgets::info(&group, name, "No compatible application installed");
                continue;
            }
            let index = current
                .and_then(|app| apps.iter().position(|a| a.equal(&app)))
                .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32);
            let row = adw::ComboRow::builder()
                .title(name)
                .model(&model)
                .selected(index)
                .build();
            let saved = Cell::new(index);
            row.connect_selected_notify(move |row| {
                let choice = row.selected();
                if choice == saved.get() {
                    return;
                }
                let Some(app) = apps.get(choice as usize) else {
                    return;
                };
                match app.set_as_default_for_type(mime) {
                    Ok(()) => saved.set(choice),
                    Err(err) => {
                        row.set_selected(saved.get());
                        error(row, "Could not change the default", &err.to_string());
                    }
                }
            });
            group.add(&row);
        }
    }
}

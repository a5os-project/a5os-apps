use adw::prelude::*;
use gtk::{gio, glib};
use std::ffi::OsStr;

pub fn group(page: &adw::PreferencesPage, title: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    page.add(&group);
    group
}

pub fn info(group: &adw::PreferencesGroup, title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .use_markup(false)
        .subtitle_selectable(true)
        .build();
    group.add(&row);
    row
}

pub fn settings(group: &adw::PreferencesGroup, id: &str, keys: &[&str]) -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()?.lookup(id, true);
    if let Some(schema) = schema.filter(|s| keys.iter().all(|key| s.has_key(key))) {
        return Some(gio::Settings::new_full(
            &schema,
            gio::SettingsBackend::NONE,
            None,
        ));
    }
    info(
        group,
        "These preferences are unavailable",
        &format!("Missing or outdated schema • {id}"),
    );
    None
}

pub fn switch(
    group: &adw::PreferencesGroup,
    prefs: &gio::Settings,
    key: &str,
    title: &str,
    detail: &str,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(title)
        .subtitle(detail)
        .build();
    prefs.bind(key, &row, "active").build();
    group.add(&row);
    row
}

pub fn error(parent: &impl IsA<gtk::Widget>, title: &str, detail: &str) {
    a5os_ui::error_dialog(title, detail).present(Some(parent));
}

// Only static commands from the panel definitions reach this launcher.
pub fn launch(
    group: &adw::PreferencesGroup,
    title: &'static str,
    detail: &str,
    program: &'static str,
    args: &'static [&'static str],
) {
    let installed = glib::find_program_in_path(program).is_some();
    let subtitle = if installed {
        detail.to_owned()
    } else {
        format!("{program} is unavailable")
    };
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable(installed)
        .sensitive(installed)
        .use_markup(false)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("window-new-symbolic"));
    row.connect_activated(move |row| {
        let argv = std::iter::once(OsStr::new(program))
            .chain(args.iter().map(OsStr::new))
            .collect::<Vec<_>>();
        let child = gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE);
        glib::spawn_future_local(glib::clone!(
            #[weak]
            row,
            async move {
                let result = match child {
                    Ok(child) => child.wait_check_future().await,
                    Err(err) => Err(err),
                };
                if let Err(err) = result {
                    error(&row, &format!("Could not open {title}"), &err.to_string());
                }
            }
        ));
    });
    group.add(&row);
}

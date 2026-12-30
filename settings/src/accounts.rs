use crate::{services::*, widgets::settings};
use adw::prelude::*;
use gtk::glib::{self, variant::ObjectPath};

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const ROOT: &str = "/org/freedesktop/Accounts";
const USER: &str = "org.freedesktop.Accounts.User";

async fn current(service: &Service) -> Result<ObjectPath> {
    let name = glib::user_name();
    let name = name
        .to_str()
        .ok_or_else(|| unavailable("Unsupported account name"))?;
    service
        .call(ROOT, ACCOUNTS, "FindUserByName", Some((name,).to_variant()))
        .await?
        .get::<(ObjectPath,)>()
        .map(|r| r.0)
        .ok_or_else(|| unavailable("Account not found"))
}

fn locales(output: &str) -> Vec<String> {
    let mut list = output
        .lines()
        .filter_map(|s| {
            let (base, encoding) = s.split_once('.')?;
            (encoding.replace('-', "").eq_ignore_ascii_case("utf8") && !base.is_empty())
                .then(|| format!("{base}.UTF-8"))
        })
        .collect::<Vec<_>>();
    list.sort();
    list.dedup();
    list
}

fn choices(
    group: &adw::PreferencesGroup,
    title: &str,
    list: &[String],
    current: &str,
) -> adw::ComboRow {
    let model = gtk::StringList::new(&[]);
    let formatted = current.replace(".utf8", ".UTF-8");
    let index = list.iter().position(|v| v == &formatted);
    for locale in list {
        model.append(locale);
    }
    if index.is_none() {
        model.append(if current.is_empty() {
            "System Default"
        } else {
            current
        });
    }
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&model)
        .use_subtitle(true)
        .enable_search(true)
        .selected(index.unwrap_or(list.len()) as u32)
        .sensitive(model.n_items() > 1)
        .build();
    group.add(&row);
    row
}

pub fn region(page: &adw::PreferencesPage) {
    panel(page, "Installed Locales", async |body, refresh| {
        let installed = locales(&command(&["locale", "-a"]).await?);
        if installed.is_empty() {
            return Err(unavailable("No UTF-8 locales installed"));
        }
        let formats = section(&body, "Regional Formats");
        formats.set_description(Some("Use an installed locale for dates, numbers and currency. Sign out and back in for changes to take effect."));
        if let Some(prefs) = settings(&formats, "org.gnome.system.locale", &["region"]) {
            let mut list = installed.clone();
            list.insert(0, "System Default".into());
            let current = prefs.string("region");
            let row = choices(
                &formats,
                "Formats",
                &list,
                if current.is_empty() {
                    "System Default"
                } else {
                    &current
                },
            );
            prefs.bind_writable("region", &row, "sensitive", false);
            row.connect_selected_notify(glib::clone!(
                #[strong]
                refresh,
                move |row| {
                    let index = row.selected() as usize;
                    if let Some(value) = list.get(index) {
                        let result =
                            prefs.set_string("region", if index == 0 { "" } else { value });
                        refresh.run(async move {
                            result.map_err(|_| unavailable("Could not save your regional format"))
                        });
                    }
                }
            ));
        }
        let languages = section(&body, "Display Language");
        languages.set_description(Some("Choose an installed locale for your next login. Translation coverage depends on installed language packs."));
        let bus = Service::new(ACCOUNTS).await?;
        let path = current(&bus).await?;
        let props = bus.properties(&path, USER).await?;
        let value = props
            .get("Language")
            .and_then(|v| v.str())
            .unwrap_or_default();
        let languages_list = installed
            .into_iter()
            .filter(|s| s != "C.UTF-8")
            .collect::<Vec<_>>();
        let row = choices(&languages, "Language", &languages_list, value);
        row.connect_selected_notify(move |row| {
            if let Some(locale) = languages_list.get(row.selected() as usize).cloned() {
                refresh.run(glib::clone!(
                    #[strong]
                    bus,
                    #[strong]
                    path,
                    async move {
                        bus.call(&path, USER, "SetLanguage", Some((locale,).to_variant()))
                            .await?;
                        Ok(())
                    }
                ));
            }
        });
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_installed_utf8_locales() {
        assert_eq!(
            super::locales("POSIX\nC\nC.utf8\nen_GB.UTF-8\nda_DK.utf8\nen_GB.utf8\n"),
            ["C.UTF-8", "da_DK.UTF-8", "en_GB.UTF-8"]
        );
    }
}

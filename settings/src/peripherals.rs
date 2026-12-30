use crate::{services::*, widgets::info};
use adw::prelude::*;
use gtk::glib::{self, variant::ObjectPath};

const COLOR: &str = "org.freedesktop.ColorManager";
const DEVICE: &str = "org.freedesktop.ColorManager.Device";
const PROFILE: &str = "org.freedesktop.ColorManager.Profile";

pub fn color(page: &adw::PreferencesPage) {
    panel(page, "Color Management", async |body, refresh| {
        let bus = Service::new(COLOR).await?;
        let devices = bus
            .list("/org/freedesktop/ColorManager", COLOR, "GetDevices")
            .await?;
        if devices.is_empty() {
            info(
                &section(&body, ""),
                "No color devices",
                "Connect a display, scanner or printer and refresh.",
            );
        }
        for path in devices {
            let props = bus.properties(&path, DEVICE).await?;
            let model = ["Model", "DeviceId"]
                .iter()
                .find_map(|k| {
                    props
                        .get(*k)
                        .and_then(|v| v.str())
                        .filter(|v| !v.is_empty())
                })
                .unwrap_or("Device");
            let group = section(&body, model);
            let Some(enabled) = props.get("Enabled").and_then(|v| v.get::<bool>()) else {
                info(
                    &group,
                    "Unsupported device",
                    "Color management is unavailable",
                );
                continue;
            };
            let row = adw::SwitchRow::builder()
                .title("Color Management")
                .active(enabled)
                .build();
            row.connect_active_notify(glib::clone!(
                #[strong]
                refresh,
                #[strong]
                bus,
                #[strong]
                path,
                move |row| {
                    let enabled = row.is_active();
                    refresh.run(glib::clone!(
                        #[strong]
                        bus,
                        #[strong]
                        path,
                        async move {
                            bus.call(&path, DEVICE, "SetEnabled", Some((enabled,).to_variant()))
                                .await?;
                            Ok(())
                        }
                    ));
                }
            ));
            group.add(&row);
            if !enabled {
                continue;
            }
            if props
                .get("ProfilingInhibitors")
                .and_then(|v| v.get::<Vec<String>>())
                .is_some_and(|v| !v.is_empty())
            {
                info(
                    &group,
                    "Calibration in progress",
                    "Refresh when calibration finishes",
                );
                row.set_sensitive(false);
                continue;
            }
            let profiles = props
                .get("Profiles")
                .and_then(|v| v.get::<Vec<ObjectPath>>())
                .unwrap_or_default();
            if profiles.is_empty() {
                info(
                    &group,
                    "No assigned ICC profiles",
                    "Profiles associated with this device appear here.",
                );
            }
            for (i, profile) in profiles.into_iter().enumerate() {
                let Ok(metadata) = bus.properties(&profile, PROFILE).await else {
                    info(&group, "Profile unavailable", "Refresh to try again");
                    continue;
                };
                let title = ["Title", "ProfileId"]
                    .iter()
                    .find_map(|k| {
                        metadata
                            .get(*k)
                            .and_then(|v| v.str())
                            .filter(|v| !v.is_empty())
                    })
                    .unwrap_or("ICC profile");
                let row = info(
                    &group,
                    title,
                    if i == 0 {
                        "Default profile"
                    } else {
                        "Assigned profile"
                    },
                );
                if i != 0 {
                    refresh.action(
                        &row,
                        "Set Default",
                        glib::clone!(
                            #[strong]
                            bus,
                            #[strong]
                            path,
                            move || glib::clone!(
                                #[strong]
                                bus,
                                #[strong]
                                path,
                                #[strong]
                                profile,
                                async move {
                                    bus.call(
                                        &path,
                                        DEVICE,
                                        "MakeProfileDefault",
                                        Some((profile,).to_variant()),
                                    )
                                    .await?;
                                    Ok(())
                                }
                            )
                        ),
                    );
                }
            }
        }
        Ok(())
    });
}

fn queues(output: &str) -> Vec<(&str, &str)> {
    output
        .lines()
        .filter_map(|line| {
            let (queue, detail) = line.strip_prefix("printer ")?.split_once(' ')?;
            if queue.is_empty()
                || queue.starts_with('-')
                || queue.contains(['/', '#'])
                || queue.chars().any(char::is_control)
            {
                return None;
            }
            Some((queue, detail.trim()))
        })
        .collect()
}

pub fn printers(page: &adw::PreferencesPage) {
    panel(page, "Printers", async |body, refresh| {
        let group = section(&body, "Print Queues");
        group.set_description(Some(
            "Set a default printer for this account and review your pending jobs.",
        ));
        let output = command(&["lpstat", "-p"]).await?;
        let default = command(&["lpstat", "-d"]).await.unwrap_or_default();
        let default = default.trim().strip_prefix("system default destination: ");
        let queues = queues(&output);
        if queues.is_empty() {
            info(
                &group,
                "No printers configured",
                "Refresh after connecting a configured CUPS printer.",
            );
        }
        for (queue, state) in queues {
            let row = info(&group, queue, state);
            row.add_prefix(&gtk::Image::from_icon_name("printer-symbolic"));
            if Some(queue) == default {
                row.add_suffix(&gtk::Label::new(Some("Default")));
            } else if glib::find_program_in_path("lpoptions").is_some() {
                let queue = queue.to_owned();
                refresh.action(&row, "Set Default", move || {
                    glib::clone!(
                        #[strong]
                        queue,
                        async move {
                            command(&["lpoptions", "-d", &queue]).await?;
                            Ok(())
                        }
                    )
                });
            }
        }
        let jobs = section(&body, "My Print Jobs");
        let account = glib::user_name();
        let account = account
            .to_str()
            .ok_or_else(|| unavailable("Unknown account"))?;
        let pending = command(&["lpstat", "-u", account]).await?;
        if pending.trim().is_empty() {
            info(&jobs, "No pending jobs", "");
        }
        for line in pending.lines() {
            let Some((id, details)) = line.split_once(' ') else {
                continue;
            };
            let row = info(&jobs, id, details.trim());
            if !id.starts_with('-')
                && id
                    .rsplit_once('-')
                    .is_some_and(|(_, n)| n.parse::<u32>().is_ok())
                && glib::find_program_in_path("cancel").is_some()
            {
                let button = gtk::Button::builder()
                    .label("Cancel")
                    .valign(gtk::Align::Center)
                    .build();
                row.add_suffix(&button);
                let id = id.to_string();
                button.connect_clicked(glib::clone!(
                    #[strong]
                    refresh,
                    move |button| {
                        let dialog =
                            adw::AlertDialog::new(Some("Cancel this print job?"), Some(&id));
                        dialog
                            .add_responses(&[("keep", "Keep Printing"), ("cancel", "Cancel Job")]);
                        dialog.set_response_appearance(
                            "cancel",
                            adw::ResponseAppearance::Destructive,
                        );
                        dialog.set_close_response("keep");
                        dialog.set_default_response(Some("keep"));
                        dialog.connect_response(
                            Some("cancel"),
                            glib::clone!(
                                #[strong]
                                refresh,
                                #[strong]
                                id,
                                move |_, _| {
                                    refresh.run(glib::clone!(
                                        #[strong]
                                        id,
                                        async move {
                                            command(&["cancel", &id]).await?;
                                            Ok(())
                                        }
                                    ));
                                }
                            ),
                        );
                        dialog.present(Some(button));
                    }
                ));
            }
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_queue_headers_only() {
        assert_eq!(
            super::queues(
                "printer Desk is idle.\n\tmedia low\nprinter -a error\nprinter Floor2 disabled\n"
            ),
            [("Desk", "is idle."), ("Floor2", "disabled")]
        );
    }
}

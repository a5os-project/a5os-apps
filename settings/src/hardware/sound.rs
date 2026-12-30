use crate::widgets::{error, group};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::Cell, ffi::OsStr, rc::Rc, time::Duration};

pub(super) fn controls(page: &adw::PreferencesPage) {
    let group = group(page, "Sound");
    let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh sound levels");
    group.set_header_suffix(Some(&refresh));
    for (title, node, icon, muted) in [
        (
            "Output",
            "@DEFAULT_AUDIO_SINK@",
            "audio-volume-high-symbolic",
            "audio-volume-muted-symbolic",
        ),
        (
            "Microphone",
            "@DEFAULT_AUDIO_SOURCE@",
            "microphone-sensitivity-high-symbolic",
            "microphone-sensitivity-muted-symbolic",
        ),
    ] {
        let row = adw::ActionRow::builder()
            .title(title)
            .sensitive(false)
            .build();
        let mute = a5os_ui::button(icon, "Mute");
        mute.set_valign(gtk::Align::Center);
        row.add_prefix(&mute);
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 100., 1.);
        volume.set_width_request(144);
        volume.set_valign(gtk::Align::Center);
        volume.update_property(&[gtk::accessible::Property::Label(&format!("{title} volume"))]);
        row.add_suffix(&volume);
        group.add(&row);

        let channel = Rc::new(Channel {
            node,
            icon,
            muted,
            row,
            mute,
            volume,
            active: Cell::new(false),
            syncing: Cell::new(false),
            level: Cell::new(None),
            toggle: Cell::new(false),
        });
        let weak = Rc::downgrade(&channel);
        channel.volume.connect_value_changed(move |scale| {
            if let Some(channel) = weak.upgrade()
                && !channel.syncing.get()
            {
                let value = scale.value().round() as u32;
                channel.row.set_subtitle(&format!("{value}%"));
                channel.level.set(Some(value));
                channel.update();
            }
        });
        let weak = Rc::downgrade(&channel);
        channel.mute.connect_clicked(move |button| {
            if let Some(channel) = weak.upgrade() {
                button.set_sensitive(false);
                channel.toggle.set(true);
                channel.update();
            }
        });
        channel.update();
        refresh.connect_clicked(move |_| channel.update());
    }
}

struct Channel {
    node: &'static str,
    icon: &'static str,
    muted: &'static str,
    row: adw::ActionRow,
    mute: gtk::Button,
    volume: gtk::Scale,
    active: Cell<bool>,
    syncing: Cell<bool>,
    level: Cell<Option<u32>>,
    toggle: Cell<bool>,
}

impl Channel {
    // At most one process per channel. Dragging sends only the latest level
    // per interval, and late reads never overwrite a newer input.
    fn update(self: &Rc<Self>) {
        if self.active.replace(true) {
            return;
        }
        let channel = self.clone();
        glib::spawn_future_local(async move {
            loop {
                if channel.level.get().is_some() {
                    glib::timeout_future(Duration::from_millis(80)).await;
                }
                if let Some(value) = channel.level.take()
                    && let Err(reason) =
                        wpctl(&["set-volume", channel.node, &format!("{value}%")]).await
                {
                    error(&channel.row, "Could not change volume", &reason);
                }
                if channel.toggle.take()
                    && let Err(reason) = wpctl(&["set-mute", channel.node, "toggle"]).await
                {
                    error(&channel.row, "Could not change mute", &reason);
                }
                let state = wpctl(&["get-volume", channel.node]).await;
                if channel.level.get().is_none() && !channel.toggle.get() {
                    channel.show(state);
                    channel.active.set(false);
                    break;
                }
            }
        });
    }

    fn show(&self, state: Result<String, String>) {
        self.mute.set_sensitive(true);
        let Some((percent, muted)) = state.as_deref().ok().and_then(parse_volume) else {
            self.row.set_sensitive(false);
            self.row.set_subtitle("No default device available");
            self.row.set_tooltip_text(state.err().as_deref());
            return;
        };
        self.row.set_sensitive(true);
        self.row.set_tooltip_text(None);
        self.syncing.set(true);
        self.volume.set_value(percent as f64);
        self.syncing.set(false);
        self.row.set_subtitle(&format!(
            "{percent}%{}",
            if muted { " · Muted" } else { "" }
        ));
        self.mute
            .set_icon_name(if muted { self.muted } else { self.icon });
        let action = if muted { "Unmute" } else { "Mute" };
        let label = format!("{action} {}", self.row.title().to_lowercase());
        self.mute.set_tooltip_text(Some(&label));
        self.mute
            .update_property(&[gtk::accessible::Property::Label(&label)]);
    }
}

fn parse_volume(output: &str) -> Option<(u32, bool)> {
    let mut fields = output.trim().strip_prefix("Volume:")?.split_whitespace();
    let value = fields.next()?.parse::<f64>().ok()?;
    let muted = match fields.next() {
        Some("[MUTED]") => true,
        None => false,
        _ => return None,
    };
    (value.is_finite() && value >= 0. && fields.next().is_none())
        .then_some(((value * 100.).round() as u32, muted))
}

async fn wpctl(args: &[&str]) -> Result<String, String> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    launcher.setenv("LC_ALL", "C", true);
    let argv: Vec<_> = std::iter::once("wpctl")
        .chain(args.iter().copied())
        .map(OsStr::new)
        .collect();
    let child = launcher.spawn(&argv).map_err(|e| e.to_string())?;
    let Ok(result) =
        glib::future_with_timeout(Duration::from_secs(3), child.communicate_utf8_future(None))
            .await
    else {
        child.force_exit();
        return Err("The sound service did not respond.".into());
    };
    let (stdout, stderr) = result.map_err(|e| e.to_string())?;
    if child.is_successful() {
        Ok(stdout.unwrap_or_default().to_string())
    } else {
        Err(stderr.map_or_else(
            || "No default audio device.".into(),
            |text| text.trim().to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_wireplumber_volume() {
        assert_eq!(parse_volume("Volume: 0.37\n"), Some((37, false)));
        assert_eq!(parse_volume("Volume: 1.15 [MUTED]\n"), Some((115, true)));
        for bad in [
            "Volume: -0.5",
            "Volume: NaN",
            "Volume: 1.00 ???",
            "no device",
        ] {
            assert_eq!(parse_volume(bad), None);
        }
    }
}

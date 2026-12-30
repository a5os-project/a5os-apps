//! Desktop media keys, lock-screen controls and now-playing metadata.
use crate::{Player, active};
use gtk::{
    gio,
    glib::{self, Variant, variant::ObjectPath},
    prelude::*,
};
use std::collections::BTreeMap;

const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const ENTRY: &str = include_str!("../data/org.a5os.Player.desktop");

fn track(p: &Player) -> ObjectPath {
    ObjectPath::try_from(format!("{PATH}/Track/{}", p.track.get())).unwrap()
}

fn property(p: &Player, key: &str) -> Variant {
    let ready = p.loaded.get();
    match key {
        "Identity" => "Player".to_variant(),
        "DesktopEntry" => "org.a5os.Player".to_variant(),
        "SupportedUriSchemes" => ["file"].to_variant(),
        "SupportedMimeTypes" => ENTRY
            .lines()
            .find_map(|line| line.strip_prefix("MimeType="))
            .unwrap()
            .split_terminator(';')
            .collect::<Vec<_>>()
            .to_variant(),
        "CanRaise" | "CanQuit" | "CanControl" => true.to_variant(),
        "PlaybackStatus" => {
            if !ready || p.eof.get() {
                "Stopped"
            } else if p.paused.get() {
                "Paused"
            } else {
                "Playing"
            }
        }
        .to_variant(),
        "Metadata" => {
            let mut fields = BTreeMap::new();
            if ready {
                fields.insert("mpris:trackid", track(p).to_variant());
                fields.insert("xesam:title", p.title.label().to_variant());
                fields.insert(
                    "mpris:length",
                    ((p.duration.get() * 1e6) as i64).to_variant(),
                );
            }
            fields.to_variant()
        }
        "Position" => ((p.position.get() * 1e6) as i64).to_variant(),
        "Volume" => (p.controls.volume.value() / 100.).to_variant(),
        "Rate" | "MinimumRate" | "MaximumRate" => 1.0_f64.to_variant(),
        "CanPlay" | "CanPause" => ready.to_variant(),
        "CanSeek" => (ready && p.duration.get() > 0.).to_variant(),
        "CanGoPrevious" => (ready && p.index.get() > 0).to_variant(),
        "CanGoNext" => (ready && p.index.get() + 1 < p.count.get()).to_variant(),
        _ => false.to_variant(),
    }
}

fn call(p: &Player, method: &str, args: Variant) {
    match method {
        "Raise" => p.window.present(),
        "Quit" => p.window.close(),
        "OpenUri" => {
            let file = gio::File::for_uri(&args.child_get::<String>(0));
            if file.is_native() {
                p.open(&[file]);
            }
        }
        _ if !p.loaded.get() => {}
        "PlayPause" => p.toggle(),
        "Pause" => p.command(&["set", "pause", "yes"]),
        "Play" => p.resume(),
        "Stop" => {
            p.command(&["stop"]);
            p.idle();
            changed(p);
        }
        "Seek" => p.seek(args.child_get::<i64>(0) as f64 / 1e6, "relative+exact"),
        "SetPosition" => {
            let position = args.child_get::<i64>(1) as f64 / 1e6;
            if track(p) == args.child_get::<ObjectPath>(0)
                && (0.0..=p.duration.get()).contains(&position)
            {
                p.seek(position, "absolute+exact");
            }
        }
        "Next" if p.index.get() + 1 < p.count.get() => p.command(&["playlist-next"]),
        "Previous" if p.index.get() > 0 => p.command(&["playlist-prev"]),
        _ => {}
    }
}

pub fn register(bus: &gio::DBusConnection) -> Result<(), glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(include_str!("../data/mpris.xml"))?;
    for iface in [ROOT, PLAYER] {
        bus.register_object(PATH, &node.lookup_interface(iface).unwrap())
            .property(|_, _, _, _, key| {
                let mut value = None;
                active(|p| value = Some(property(p, key)));
                value.unwrap_or_else(|| false.to_variant())
            })
            .set_property(|_, _, _, _, key, value| {
                let Some(v) = value.get::<f64>().filter(|v| v.is_finite()) else {
                    return false;
                };
                if key == "Rate" {
                    return v == 1.;
                }
                if key != "Volume" {
                    return false;
                }
                active(|p| p.command(&["set", "volume", &(v.clamp(0., 1.) * 100.).to_string()]));
                true
            })
            .method_call(|_, _, _, _, method, args, reply| {
                active(|p| call(p, method, args));
                reply.return_value(None);
            })
            .build()?;
    }
    // GApplication uses GIO's shared session connection. This API accepts
    // a missing connection on logout. The on-connection binding in gio
    // 0.22 requires a non-null connection even in the name-lost callback.
    gio::bus_own_name(
        gio::BusType::Session,
        "org.mpris.MediaPlayer2.a5osPlayer",
        gio::BusNameOwnerFlags::NONE,
        |_, _| {},
        |_, _| {},
        |_, _| {},
    );
    Ok(())
}

pub fn changed(p: &Player) {
    if let Some(bus) = &p.bus {
        let changes: BTreeMap<_, _> = [
            "PlaybackStatus",
            "Metadata",
            "Volume",
            "CanPlay",
            "CanPause",
            "CanSeek",
            "CanGoPrevious",
            "CanGoNext",
        ]
        .map(|key| (key, property(p, key)))
        .into();
        let data = (PLAYER, changes, Vec::<String>::new()).to_variant();
        let _ = bus.emit_signal(
            None,
            PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            Some(&data),
        );
    }
}

pub fn seeked(p: &Player) {
    if let Some(bus) = &p.bus {
        let data = (((p.position.get() * 1e6) as i64),).to_variant();
        let _ = bus.emit_signal(None, PATH, PLAYER, "Seeked", Some(&data));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_entry_and_media_key_interfaces() {
        let node = gio::DBusNodeInfo::for_xml(include_str!("../data/mpris.xml")).unwrap();
        assert!(node.lookup_interface(ROOT).is_some());
        assert!(node.lookup_interface(PLAYER).is_some());
        assert!(ENTRY.contains("Icon=org.a5os.Player\n"));
        assert!(ENTRY.contains("Exec=a5os-player %U\n"));
        let types = ENTRY
            .lines()
            .find_map(|line| line.strip_prefix("MimeType="))
            .unwrap();
        for mime in ["video/mp4", "audio/mpeg", "video/vnd.avi", "audio/vnd.wave"] {
            assert!(types.split_terminator(';').any(|entry| entry == mime));
        }
    }
}

//! A single UDisks ObjectManager snapshot. Never walk /dev or probe media.
use gio::prelude::*;
use gtk::{
    gio,
    glib::{self, Variant, variant::ObjectPath as Path},
};
use std::{collections::BTreeMap, ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};

pub const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const PART: &str = "org.freedesktop.UDisks2.Partition";
const TABLE: &str = "org.freedesktop.UDisks2.PartitionTable";
const FS: &str = "org.freedesktop.UDisks2.Filesystem";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";

type Props = BTreeMap<String, Variant>;
type Interfaces = BTreeMap<String, Props>;
type Objects = BTreeMap<Path, Interfaces>;

fn get<T: glib::variant::FromVariant + Default>(p: &Props, key: &str) -> T {
    p.get(key).and_then(Variant::get).unwrap_or_default()
}

fn link<'a>(p: &'a Props, key: &str) -> Option<&'a str> {
    p.get(key)?.str()
}

pub fn clean(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '�',
            c if c.is_control() => '�',
            _ => c,
        })
        .collect()
}

fn path(mut bytes: Vec<u8>) -> PathBuf {
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    OsString::from_vec(bytes).into()
}

fn device(p: &Props) -> String {
    clean(&path(get(p, "Device")).to_string_lossy())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub id: String,
    pub name: String,
    pub device: String,
    pub size: u64,
    pub kind: String,
    pub table: String,
    pub health: Option<(bool, String)>,
    pub removable: bool,
    pub volumes: Vec<Volume>,
    pub eject: Option<Request>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub name: String,
    pub device: String,
    pub offset: u64,
    pub size: u64,
    pub format: String,
    pub mounts: Vec<PathBuf>,
    pub action: Option<Request>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: &'static str,
    target: String,
    drive: String,
    detected: u64,
    media: u64,
    uuid: String,
    mounts: Vec<PathBuf>,
}

// Only offer actions for visible non-system volumes. Boot/system partitions
// on removable media can have an ordinary filesystem signature.
fn visible_data(p: &Props) -> bool {
    ["HintSystem", "HintIgnore"]
        .iter()
        .all(|key| p.get(*key).and_then(Variant::get::<bool>) == Some(false))
}

fn data_partition(p: &Props) -> bool {
    let kind = get::<String>(p, "Type").to_ascii_lowercase();
    !matches!(
        kind.as_str(),
        "0xef"
            | "0x27"
            | "0xee"
            | "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
            | "21686148-6449-6e6f-744e-656564454649"
            | "de94bba4-06d1-4d40-a16a-bfd50179d6ac"
            | "bc13c2ff-59e6-4262-a352-b275fd6f7172"
    )
}

fn user_mount(path: &std::path::Path) -> bool {
    ["/media", "/run/media", "/mnt"].iter().any(|base| {
        path.strip_prefix(base).is_ok_and(|suffix| {
            suffix.components().next().is_some()
                && suffix
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        })
    })
}

fn health(i: &Interfaces) -> Option<(bool, String)> {
    let (p, warning, kelvin) = if let Some(p) = i.get(NVME) {
        let warnings = p.get("SmartCriticalWarning")?.get::<Vec<String>>()?;
        (
            p,
            !warnings.is_empty(),
            f64::from(get::<u16>(p, "SmartTemperature")),
        )
    } else {
        let p = i.get(ATA)?;
        if !get::<bool>(p, "SmartEnabled") {
            return None;
        }
        let warning = p.get("SmartFailing")?.get::<bool>()?
            || get::<i32>(p, "SmartNumAttributesFailing") > 0
            || get::<i64>(p, "SmartNumBadSectors") > 0;
        (p, warning, get::<f64>(p, "SmartTemperature"))
    };
    if get::<u64>(p, "SmartUpdated") == 0 {
        return None;
    }
    let mut text = if warning {
        "SMART warning"
    } else {
        "No SMART warnings"
    }
    .to_owned();
    if kelvin > 0.0 {
        text.push_str(&format!("  ·  {:.0} °C", kelvin - 273.15));
    }
    Some((warning, text))
}

fn snapshot(objects: &Objects) -> Vec<Drive> {
    let mut result = vec![];
    for (id, i) in objects {
        let Some(block) = i.get(BLOCK) else { continue };
        if i.contains_key(PART) || get::<bool>(block, "HintIgnore") {
            continue;
        }
        let Some(drive_id) = block.get("Drive").and_then(Variant::get::<Path>) else {
            continue;
        };
        let Some(info) = objects.get(&drive_id) else {
            continue;
        };
        let Some(drive) = info.get(DRIVE) else {
            continue;
        };
        let size = get::<u64>(block, "Size");
        if size == 0 {
            continue;
        }
        let removable = get::<bool>(drive, "Removable") || get::<bool>(drive, "MediaRemovable");
        let bus = get::<String>(drive, "ConnectionBus");
        let kind = if info.contains_key(NVME) {
            "NVMe SSD".into()
        } else if !bus.is_empty() {
            clean(&bus.to_uppercase())
        } else if get::<i32>(drive, "RotationRate") == 0 {
            "SSD".into()
        } else {
            "Hard disk".into()
        };
        let dev = device(block);
        let mut name = clean(
            format!(
                "{} {}",
                get::<String>(drive, "Vendor"),
                get::<String>(drive, "Model")
            )
            .trim(),
        );
        if name.is_empty() {
            name = dev.clone();
        }
        let request = |method, target: &Path, p: &Props, mounts: &[PathBuf]| Request {
            mounts: mounts.to_vec(),
            method,
            target: target.to_string(),
            drive: drive_id.to_string(),
            detected: get(drive, "TimeDetected"),
            media: get(drive, "TimeMediaDetected"),
            uuid: get(p, "IdUUID"),
        };
        let external = removable && visible_data(block) && get::<u64>(drive, "TimeDetected") > 0;
        let mut can_eject = external && get::<bool>(drive, "Ejectable");
        let mut volumes = vec![];
        for (key, interfaces) in objects {
            let Some(p) = interfaces.get(BLOCK) else {
                continue;
            };
            let part = interfaces.get(PART);
            if key != id && part.and_then(|v| link(v, "Table")) != Some(id.as_str()) {
                if link(p, "Drive") == Some(drive_id.as_str()) {
                    can_eject = false;
                }
                continue;
            }
            if key == id && i.contains_key(TABLE) {
                can_eject &= !i.contains_key(FS);
                continue;
            }
            if part.is_some_and(|v| get::<bool>(v, "IsContainer")) {
                continue;
            }
            let fs = interfaces.get(FS);
            let points = fs.and_then(|f| f.get("MountPoints")?.get::<Vec<Vec<u8>>>());
            let known = points.is_some();
            let mounts: Vec<_> = points.unwrap_or_default().into_iter().map(path).collect();
            let valid = mounts
                .iter()
                .all(|m| m.is_absolute() && !m.as_os_str().as_encoded_bytes().contains(&0));
            let data = external
                && get::<String>(p, "IdUsage") == "filesystem"
                && known
                && valid
                && visible_data(p)
                && link(p, "Drive") == Some(drive_id.as_str())
                && part.is_none_or(data_partition);
            can_eject &= data && mounts.is_empty();
            let action = if data && mounts.is_empty() {
                Some(request("Mount", key, p, &mounts))
            } else if data && mounts.len() == 1 && user_mount(&mounts[0]) {
                Some(request("Unmount", key, p, &mounts))
            } else {
                None
            };
            let mounts = if valid { mounts } else { Vec::new() };
            let mut name = clean(&get::<String>(p, "IdLabel"));
            if name.is_empty() {
                name = match part {
                    Some(part) => format!("Partition {}", get::<u32>(part, "Number")),
                    None => "Whole disk".into(),
                };
            }
            let mut format = clean(&get::<String>(p, "IdType"));
            if format.is_empty() {
                format = "Unknown format".into();
            }
            if get::<bool>(p, "ReadOnly") {
                format.push_str(" · Read-only");
            }
            if fs.is_some() && known && valid && mounts.is_empty() {
                format.push_str(" · Not mounted");
            }
            volumes.push(Volume {
                name,
                device: device(p),
                format,
                size: get(p, "Size"),
                offset: part.map_or(0, |p| get(p, "Offset")),
                mounts,
                action,
            });
        }
        volumes.sort_by_key(|v| v.offset);
        result.push(Drive {
            id: id.to_string(),
            name,
            device: dev,
            size,
            kind,
            removable,
            health: health(info),
            table: i
                .get(TABLE)
                .map(|p| get::<String>(p, "Type").to_uppercase())
                .unwrap_or_default(),
            eject: (can_eject && !volumes.is_empty())
                .then(|| request("Eject", &drive_id, block, &[])),
            volumes,
        });
    }
    result.sort_by_key(|d| d.removable);
    result
}

fn bus_error(mut error: glib::Error) -> String {
    gio::DBusError::strip_remote_error(&mut error);
    error.to_string()
}

pub fn load(bus: &gio::DBusConnection) -> Result<Vec<Drive>, String> {
    let reply = bus
        .call_sync(
            Some(SERVICE),
            ROOT,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .map_err(bus_error)?;
    let (objects,) = reply
        .get::<(Objects,)>()
        .ok_or("Unexpected reply from UDisks")?;
    Ok(snapshot(&objects))
}

impl Request {
    fn available(&self, devices: &[Drive]) -> bool {
        devices.iter().any(|d| {
            d.eject.as_ref() == Some(self)
                || d.volumes.iter().any(|v| v.action.as_ref() == Some(self))
        })
    }

    pub fn run(&self, bus: &gio::DBusConnection) -> Result<(), String> {
        if !self.available(&load(bus)?) {
            return Err("The device has changed. Check its current state and try again.".into());
        }
        let interface = if self.method == "Eject" { DRIVE } else { FS };
        bus.call_sync(
            Some(SERVICE),
            &self.target,
            interface,
            self.method,
            Some(&(Props::new(),).to_variant()),
            None,
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            120000,
            gio::Cancellable::NONE,
        )
        .map_err(bus_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

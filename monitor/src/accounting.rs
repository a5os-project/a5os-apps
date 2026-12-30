//! Only the graphical monitor reads systemd IPAccounting over D-Bus.
use a5os_monitor::process::{Counters, TrafficSource};
use gtk::{gio, glib, prelude::*};
use std::time::Instant;

struct SystemBus(gio::DBusConnection);

pub fn connect() -> Option<Box<dyn TrafficSource>> {
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()?;
    Some(Box::new(SystemBus(bus)))
}

impl TrafficSource for SystemBus {
    fn closed(&self) -> bool {
        self.0.is_closed()
    }
    fn counters(&self, path: &str, interface: &str, deadline: Instant) -> Option<Counters> {
        let bus = &self.0;
        let get = |property: &str| {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let reply = bus
                .call_sync(
                    Some("org.freedesktop.systemd1"),
                    path,
                    "org.freedesktop.DBus.Properties",
                    "Get",
                    Some(&(interface, property).to_variant()),
                    Some(glib::VariantTy::new("(v)").ok()?),
                    gio::DBusCallFlags::NO_AUTO_START,
                    remaining.as_millis().max(1) as i32,
                    gio::Cancellable::NONE,
                )
                .ok()?;
            reply.child_value(0).as_variant()
        };
        if !get("IPAccounting")?.get::<bool>()? {
            return None;
        }
        let bytes = |property| get(property)?.get::<u64>().filter(|v| *v != u64::MAX);
        Some(Counters {
            received: bytes("IPIngressBytes"),
            sent: bytes("IPEgressBytes"),
        })
    }
}

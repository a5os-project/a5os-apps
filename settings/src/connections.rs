//! Use NetworkManager and BlueZ over the system bus. Saved credentials
//! remain with NetworkManager and the desktop secret agent.
use crate::widgets::{error, group, info};
use adw::prelude::*;
use glib::{Variant, variant::ObjectPath as Path};
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

mod bluetooth;
pub mod profiles;
mod wifi;

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIFI: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const BT_DEVICE: &str = "org.bluez.Device1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

type Values = HashMap<String, Variant>;
type Interfaces = HashMap<String, Values>;
type Objects = HashMap<Path, Interfaces>;

fn get<T: glib::variant::FromVariant + Default>(values: &Values, key: &str) -> T {
    values.get(key).and_then(Variant::get).unwrap_or_default()
}

fn display_name(name: &str) -> String {
    // Network names may contain arbitrary bytes, including NUL. Keep controls
    // and directional overrides out of GTK labels and accessible names.
    name.chars()
        .map(|c| match c {
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '�',
            c if c.is_control() => '�',
            c => c,
        })
        .collect()
}

fn path(s: &str) -> Path {
    Path::try_from(s).expect("static D-Bus path")
}

#[derive(Clone, PartialEq)]
enum Action {
    Power(Path, bool),
    Ethernet(Path),
    Disconnect(Path),
    Join(Rc<wifi::Choice>),
    Bluetooth(Rc<bluetooth::Device>),
    Discover(Path, bool),
}

#[derive(PartialEq)]
struct Row {
    icon: &'static str,
    title: String,
    detail: String,
    label: &'static str,
    action: Option<Action>,
}

fn network(objects: &Objects) -> (Vec<Row>, Vec<wifi::Radio>) {
    let Some(settings) = objects.get(&path(ROOT)).and_then(|i| i.get(NM)) else {
        return Default::default();
    };
    let mut rows = vec![];
    let mut devices: Vec<_> = objects
        .iter()
        .filter(|(_, i)| i.contains_key(DEVICE))
        .collect();
    devices.sort_by_key(|(id, _)| *id);
    for (device, interfaces) in &devices {
        let Some(wired) = interfaces.get(WIRED) else {
            continue;
        };
        let properties = &interfaces[DEVICE];
        if !get::<bool>(properties, "Managed") {
            continue;
        }
        let state = get::<u32>(properties, "State");
        let speed = get::<u32>(wired, "Speed");
        let (detail, label, action) = match state {
            100 => (
                if speed > 0 {
                    format!("Connected · {speed} Mb/s")
                } else {
                    "Connected".into()
                },
                "Disconnect",
                Some(Action::Disconnect((*device).clone())),
            ),
            40..100 => (
                "Connecting…".into(),
                "Cancel",
                Some(Action::Disconnect((*device).clone())),
            ),
            30 | 120 if get::<bool>(wired, "Carrier") => (
                "Disconnected".into(),
                "Connect",
                Some(Action::Ethernet((*device).clone())),
            ),
            _ => ("Cable unplugged".into(), "", None),
        };
        rows.push(Row {
            icon: "network-wired-symbolic",
            title: format!("Ethernet · {}", get::<String>(properties, "Interface")),
            detail,
            label,
            action,
        });
    }
    let wireless = devices
        .into_iter()
        .filter(|(_, i)| i.contains_key(WIFI) && get::<bool>(&i[DEVICE], "Managed"))
        .collect::<Vec<_>>();
    if wireless.is_empty() {
        return (rows, vec![]);
    }
    let hardware = get::<bool>(settings, "WirelessHardwareEnabled");
    let enabled = get::<bool>(settings, "WirelessEnabled") && hardware;
    let (icon, detail) = if !hardware {
        (
            "network-wireless-hardware-disabled-symbolic",
            "Disabled by hardware",
        )
    } else if !enabled {
        (
            "network-wireless-disabled-symbolic",
            "Turn on to see nearby networks",
        )
    } else {
        ("network-wireless-symbolic", "")
    };
    rows.push(Row {
        icon,
        title: "Wi-Fi".into(),
        detail: detail.into(),
        label: "",
        action: hardware.then(|| Action::Power(path(ROOT), enabled)),
    });
    let mut radios = vec![];
    if enabled {
        let multiple = wireless.len() > 1;
        for (device, interfaces) in wireless {
            let (current, radio) = wifi::networks(objects, device, interfaces, multiple);
            rows.extend(current);
            radios.push(radio);
        }
    }
    (rows, radios)
}

struct Panel {
    service: &'static str,
    bus: gio::DBusConnection,
    group: adw::PreferencesGroup,
    shown: RefCell<Vec<(Row, adw::ActionRow)>>,
    page: glib::WeakRef<adw::PreferencesPage>,
    pickers: RefCell<Vec<Rc<wifi::Picker>>>,
    changing: Cell<bool>,
    scanning: RefCell<Option<Path>>,
    details: RefCell<Option<Rc<bluetooth::Details>>>,
    scan_timer: RefCell<Option<glib::SourceId>>,
    generation: Cell<u64>,
    queued: Cell<bool>,
    subscription: RefCell<Option<gio::SignalSubscription>>,
}

impl Panel {
    async fn call(
        &self,
        object: &str,
        interface: &str,
        method: &str,
        args: Option<Variant>,
    ) -> Result<Variant, glib::Error> {
        self.bus
            .call_future(
                Some(self.service),
                object,
                interface,
                method,
                args.as_ref(),
                None,
                gio::DBusCallFlags::NONE,
                15000,
            )
            .await
    }

    fn stop_scan(&self) {
        if let Some(timer) = self.scan_timer.take() {
            timer.remove();
        }
        if let Some(path) = self.scanning.take() {
            let stop = self.bus.call_future(
                Some(BLUEZ),
                &path,
                ADAPTER,
                "StopDiscovery",
                None,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                5000,
            );
            glib::spawn_future_local(async move {
                let _ = stop.await;
            });
        }
    }

    async fn apply(self: &Rc<Self>, action: Action) -> Result<(), glib::Error> {
        match action {
            Action::Discover(adapter, stop) => {
                if stop {
                    self.stop_scan();
                } else {
                    self.call(&adapter, ADAPTER, "StartDiscovery", None).await?;
                    self.scanning.replace(Some(adapter));
                    if !self.group.is_mapped() {
                        self.stop_scan();
                        return Ok(());
                    }
                    let weak = Rc::downgrade(self);
                    self.scan_timer.replace(Some(glib::timeout_add_local_once(
                        Duration::from_secs(30),
                        move || {
                            if let Some(panel) = weak.upgrade() {
                                panel.scan_timer.take();
                                panel.stop_scan();
                                panel.refresh(None);
                            }
                        },
                    )));
                }
            }
            Action::Power(object, on) => {
                if on && self.service == BLUEZ {
                    self.stop_scan();
                }
                let (interface, key) = if self.service == NM {
                    (NM, "WirelessEnabled")
                } else {
                    (ADAPTER, "Powered")
                };
                self.call(
                    &object,
                    PROPERTIES,
                    "Set",
                    Some((interface, key, (!on).to_variant()).to_variant()),
                )
                .await?;
            }
            Action::Bluetooth(device) => {
                let details = self.details.borrow().clone();
                if let Some(details) = details {
                    details.change(self, &device).await;
                }
            }
            Action::Disconnect(device) => {
                self.call(&device, DEVICE, "Disconnect", None).await?;
            }
            Action::Ethernet(device) => {
                self.call(
                    ROOT,
                    NM,
                    "ActivateConnection",
                    Some((path("/"), device, path("/")).to_variant()),
                )
                .await?;
            }
            Action::Join(choice) => wifi::connect(self, &choice).await,
        }
        Ok(())
    }

    fn refresh(self: &Rc<Self>, action: Option<Action>) {
        if self.changing.get() {
            return;
        }
        // A click can supersede an in-flight status read. A stale snapshot
        // must never roll back the new state or drop a user action.
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let changing = action.is_some();
        if changing {
            self.changing.set(true);
            self.group.set_sensitive(false);
            for picker in self.pickers.borrow().iter() {
                picker.group.set_sensitive(false);
            }
        }
        let panel = self.clone();
        glib::spawn_future_local(async move {
            if let Some(action) = action
                && panel.apply(action).await.is_err()
                && panel.group.is_mapped()
            {
                error(
                    &panel.group,
                    "Connection change failed",
                    if panel.service == BLUEZ {
                        "Check that Bluetooth is on and the adapter is available."
                    } else {
                        "Check that the device is available and you have permission to change this connection."
                    },
                );
            }
            let root = if panel.service == NM {
                "/org/freedesktop"
            } else {
                "/"
            };
            let objects = panel
                .call(root, MANAGER, "GetManagedObjects", None)
                .await
                .ok()
                .and_then(|v| v.get::<(Objects,)>().map(|(o,)| o));
            if panel.generation.get() != generation {
                return;
            }
            if let Some(details) = panel.details.borrow().as_ref() {
                details.update(objects.as_ref());
            }
            let (mut rows, radios) = objects
                .as_ref()
                .map(|o| {
                    if panel.service == NM {
                        network(o)
                    } else {
                        (bluetooth::rows(o, panel.scanning.borrow().as_ref()), vec![])
                    }
                })
                .unwrap_or_default();
            if rows.is_empty() {
                let message = match (panel.service, objects.is_some()) {
                    (NM, false) => "NetworkManager is unavailable",
                    (NM, true) => "No managed network adapters",
                    (_, false) => "Bluetooth service is unavailable",
                    (_, true) => "No Bluetooth adapter found",
                };
                rows.push(Row {
                    icon: "dialog-information-symbolic",
                    title: message.into(),
                    detail: String::new(),
                    label: "",
                    action: None,
                });
            }
            if panel.service == NM {
                wifi::update(&panel, radios);
            }
            panel.render(rows, changing);
            panel.group.set_sensitive(true);
            panel.changing.set(false);
        });
    }

    fn render(self: &Rc<Self>, rows: Vec<Row>, force: bool) {
        let mut shown = self.shown.borrow_mut();
        if !force && shown.iter().map(|(r, _)| r).eq(rows.iter()) {
            return;
        }
        for (_, widget) in shown.drain(..) {
            self.group.remove(&widget);
        }
        for row in rows {
            let widget = adw::ActionRow::builder()
                .title(&row.title)
                .subtitle(&row.detail)
                .use_markup(false)
                .title_lines(1)
                .build();
            if matches!(row.action, Some(Action::Discover(_, true))) {
                widget.add_prefix(&gtk::Spinner::builder().spinning(true).build());
            } else {
                let icon = gtk::Image::from_icon_name(row.icon);
                if matches!(row.action, Some(Action::Disconnect(_))) {
                    icon.add_css_class("accent");
                    widget.set_tooltip_text(Some(&row.title));
                }
                widget.add_prefix(&icon);
            }
            if let Some(action) = row.action.clone() {
                let weak = Rc::downgrade(self);
                if let Action::Bluetooth(device) = action {
                    widget.set_activatable(true);
                    widget.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    widget.connect_activated(move |_| {
                        if let Some(panel) = weak.upgrade() {
                            bluetooth::present(&panel, &device);
                        }
                    });
                } else if let Action::Power(_, on) = &action {
                    let switch = gtk::Switch::builder()
                        .active(*on)
                        .valign(gtk::Align::Center)
                        .build();
                    switch.connect_state_set(move |_, _| {
                        if let Some(panel) = weak.upgrade() {
                            panel.refresh(Some(action.clone()));
                        }
                        glib::Propagation::Stop
                    });
                    widget.add_suffix(&switch);
                    widget.set_activatable_widget(Some(&switch));
                } else {
                    let button = gtk::Button::builder()
                        .label(row.label)
                        .valign(gtk::Align::Center)
                        .build();
                    button.update_property(&[gtk::accessible::Property::Label(&format!(
                        "{} {}",
                        row.label, row.title
                    ))]);
                    button.connect_clicked(move |_| {
                        if let Some(panel) = weak.upgrade() {
                            panel.refresh(Some(action.clone()));
                        }
                    });
                    widget.add_suffix(&button);
                    if !matches!(row.action, Some(Action::Disconnect(_))) {
                        widget.set_activatable_widget(Some(&button));
                    }
                }
            }
            self.group.add(&widget);
            shown.push((row, widget));
        }
    }

    fn watch(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let subscription = self.bus.subscribe_to_signal(
            Some(self.service),
            None,
            None,
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                match signal.signal_name {
                    "PropertiesChanged" => {
                        // Ignore unrelated traffic such as usage counters.
                        let interface = signal.parameters.child_get::<String>(0);
                        if !matches!(
                            interface.as_str(),
                            NM | DEVICE
                                | WIRED
                                | WIFI
                                | AP
                                | ADAPTER
                                | BT_DEVICE
                                | bluetooth::BATTERY
                        ) {
                            return;
                        }
                    }
                    "InterfacesAdded" | "InterfacesRemoved" => {}
                    _ => return,
                }
                let Some(panel) = weak.upgrade() else {
                    return;
                };
                if panel.queued.replace(true) {
                    return;
                }
                let weak = Rc::downgrade(&panel);
                glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    if let Some(panel) = weak.upgrade() {
                        panel.queued.set(false);
                        if panel.group.is_mapped() {
                            panel.refresh(None);
                        }
                    }
                });
            },
        );
        self.subscription.replace(Some(subscription));
        self.refresh(None);
    }
}

pub fn connections(page: &adw::PreferencesPage) {
    device_panel(page, NM, "Network");
}

pub fn bluetooth_devices(page: &adw::PreferencesPage) {
    device_panel(page, BLUEZ, "Bluetooth");
}

fn device_panel(page: &adw::PreferencesPage, service: &'static str, title: &str) {
    let group = group(page, title);
    let page = page.downgrade();
    glib::spawn_future_local(async move {
        let Ok(bus) = gio::bus_get_future(gio::BusType::System).await else {
            info(
                &group,
                "System services unavailable",
                "Could not contact the system bus",
            );
            return;
        };
        let Some(page) = page.upgrade() else { return };
        let panel = Rc::new(Panel {
            service,
            bus: bus.clone(),
            group: group.clone(),
            shown: RefCell::default(),
            page: page.downgrade(),
            pickers: RefCell::default(),
            changing: Cell::new(false),
            scanning: RefCell::default(),
            details: RefCell::default(),
            scan_timer: RefCell::default(),
            generation: Cell::new(0),
            queued: Cell::new(false),
            subscription: RefCell::default(),
        });
        let reload = a5os_ui::button("view-refresh-symbolic", "Refresh");
        let weak = Rc::downgrade(&panel);
        reload.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.refresh(None);
            }
        });
        group.set_header_suffix(Some(&reload));
        if group.is_mapped() {
            panel.watch();
        }
        let weak = Rc::downgrade(&panel);
        page.connect_unmap(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.subscription.take();
                if service == BLUEZ {
                    // A split-view breakpoint briefly unmaps and reparents
                    // the page. Only release discovery when actually leaving.
                    glib::timeout_add_local_once(Duration::from_millis(150), move || {
                        if !panel.group.is_mapped() {
                            if let Some(details) = panel.details.take() {
                                details.close();
                            }
                            panel.stop_scan();
                        }
                    });
                }
            }
        });
        page.connect_map(move |_| panel.watch());
    });
}

#[cfg(test)]
mod tests;

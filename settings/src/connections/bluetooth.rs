//! BlueZ owns pairing and device state. Only explicit pairing requests
//! register a temporary, application-specific agent.
#[path = "bluetooth_agent.rs"]
mod agent;
use super::*;

pub(super) const BATTERY: &str = "org.bluez.Battery1";

#[derive(PartialEq)]
pub(super) struct Device {
    path: Path,
    adapter: Path,
    name: String,
    address: String,
    icon: &'static str,
    kind: &'static str,
    paired: bool,
    connected: bool,
    blocked: bool,
    battery: Option<u8>,
}

impl Device {
    fn read(path: &Path, interfaces: &Interfaces) -> Option<Self> {
        let props = interfaces.get(BT_DEVICE)?;
        let address = display_name(&get::<String>(props, "Address"));
        let fallback = address.replace(':', "-");
        let name = ["Alias", "Name"]
            .iter()
            .map(|key| display_name(&get::<String>(props, key)))
            .find(|name| !name.trim().is_empty() && name != &fallback && name != &address)
            .unwrap_or_else(|| "Unnamed Device".into());
        let (icon, kind) = match get::<String>(props, "Icon").as_str() {
            "input-mouse" => ("input-mouse-symbolic", "Mouse"),
            "input-keyboard" => ("input-keyboard-symbolic", "Keyboard"),
            "input-gaming" => ("input-gaming-symbolic", "Game controller"),
            "audio-headset" => ("audio-headset-symbolic", "Headset"),
            "audio-headphones" => ("audio-headphones-symbolic", "Headphones"),
            "audio-card" | "audio-speakers" => ("audio-speakers-symbolic", "Audio device"),
            "phone" => ("phone-symbolic", "Phone"),
            "computer" => ("computer-symbolic", "Computer"),
            _ => ("bluetooth-symbolic", "Bluetooth device"),
        };
        Some(Self {
            path: path.clone(),
            adapter: props.get("Adapter")?.get()?,
            name,
            address,
            icon,
            kind,
            paired: get(props, "Paired"),
            connected: get(props, "Connected"),
            blocked: get(props, "Blocked"),
            battery: interfaces
                .get(BATTERY)
                .and_then(|b| b.get("Percentage"))
                .and_then(Variant::get::<u8>)
                .filter(|level| *level <= 100),
        })
    }

    fn status(&self) -> &'static str {
        match (self.blocked, self.paired, self.connected) {
            (true, ..) => "Blocked",
            (_, false, _) => "Nearby",
            (_, _, true) => "Connected",
            _ => "Paired",
        }
    }

    fn method(&self) -> &'static str {
        if !self.paired {
            "Pair"
        } else if self.connected {
            "Disconnect"
        } else {
            "Connect"
        }
    }

    fn row(self) -> Row {
        let mut detail = if !self.paired && !self.address.is_empty() {
            format!("{} · {}", self.status(), self.address)
        } else {
            format!("{} · {}", self.status(), self.kind)
        };
        if let Some(level) = self.battery {
            detail.push_str(&format!(" · {level}% battery"));
        }
        Row {
            icon: self.icon,
            title: self.name.clone(),
            detail,
            label: "",
            action: Some(Action::Bluetooth(Rc::new(self))),
        }
    }
}

pub(super) fn rows(objects: &Objects, scanning: Option<&Path>) -> Vec<Row> {
    let mut adapters: Vec<_> = objects
        .iter()
        .filter_map(|(id, i)| Some((id, i.get(ADAPTER)?)))
        .collect();
    adapters.sort_by_key(|(id, _)| *id);
    let mut rows = vec![];
    for &(id, adapter) in &adapters {
        let enabled = get::<bool>(adapter, "Powered");
        let alias = display_name(&get::<String>(adapter, "Alias"));
        rows.push(Row {
            icon: "bluetooth-active-symbolic",
            title: if adapters.len() > 1 && !alias.is_empty() {
                alias
            } else {
                "Bluetooth".into()
            },
            detail: if enabled { "On" } else { "Off" }.into(),
            label: "",
            action: Some(Action::Power(id.clone(), enabled)),
        });
        if !enabled {
            continue;
        }
        let discovering = scanning == Some(id);
        let mut devices: Vec<_> = objects
            .iter()
            .filter_map(|(path, i)| Device::read(path, i))
            .filter(|device| device.adapter == *id && (device.paired || discovering))
            .collect();
        devices.sort_by(|a, b| {
            a.paired
                .cmp(&b.paired)
                .then(b.connected.cmp(&a.connected))
                .then(a.name.cmp(&b.name))
                .then(a.path.cmp(&b.path))
        });
        rows.push(Row {
            icon: "system-search-symbolic",
            title: if discovering {
                "Looking for devices…"
            } else {
                "Pair a New Device"
            }
            .into(),
            detail: if discovering && devices.iter().any(|d| !d.paired) {
                "Select a nearby device to pair"
            } else {
                "Put your device in pairing mode"
            }
            .into(),
            label: if discovering { "Stop" } else { "Search" },
            action: (scanning.is_none() || discovering)
                .then(|| Action::Discover(id.clone(), discovering)),
        });
        rows.extend(devices.into_iter().map(Device::row));
    }
    rows
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    Running,
    Canceling,
    Failed(&'static str),
}

pub(super) struct Details {
    dialog: adw::Dialog,
    device: RefCell<Rc<Device>>,
    state: Cell<State>,
    name: gtk::Label,
    status: gtk::Label,
    icon: gtk::Image,
    address: gtk::Label,
    message: gtk::Label,
    spinner: gtk::Spinner,
    action: gtk::Button,
    agent: agent::Agent,
}

impl Details {
    pub(super) fn close(&self) {
        self.cancel();
        self.dialog.force_close();
    }

    fn feedback(&self, message: &str) {
        if self.message.text() != message {
            self.message.set_label(message);
            self.message
                .announce(message, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    // Always re-read the exact object, even when discovery ends and the row
    // disappears. Never resolve a selection through a name or list position.
    pub(super) fn update(&self, objects: Option<&Objects>) {
        let current = self.device.borrow().clone();
        let device = objects.and_then(|objects| {
            let adapter = objects.get(&current.adapter)?.get(ADAPTER)?;
            let device = Device::read(&current.path, objects.get(&current.path)?)?;
            (get::<bool>(adapter, "Powered") && device.adapter == current.adapter).then_some(device)
        });
        self.dialog.set_content_height(394);
        self.spinner.stop();
        self.spinner.set_visible(false);
        let Some(device) = device else {
            self.status.set_label("Unavailable");
            self.feedback("Close this window and search again with the device in pairing mode.");
            self.action.set_sensitive(false);
            self.state.set(State::Ready);
            return;
        };
        if current.method() != device.method() {
            self.state.set(State::Ready);
        }
        self.device.replace(Rc::new(device));
        self.show_device();
    }

    fn show_device(&self) {
        let device = self.device.borrow();
        self.name.set_label(&device.name);
        self.icon.set_icon_name(Some(device.icon));
        self.address.set_label(&device.address);
        self.address.set_visible(!device.address.is_empty());
        let mut status = format!("{} · {}", device.kind, device.status());
        if let Some(level) = device.battery {
            status.push_str(&format!(" · {level}% battery"));
        }
        self.status.set_label(&status);
        self.action.add_css_class("suggested-action");
        self.action.add_css_class("a5os-primary");
        self.action.set_sensitive(!device.blocked);
        self.action.set_label(device.method());
        if device.blocked {
            self.feedback("This device is blocked. Unblock it before connecting.");
        } else if let State::Failed(reason) = self.state.get() {
            self.feedback(reason);
            self.action.set_label("Try Again");
        } else {
            self.feedback(match device.method() {
                "Pair" => "Put the device in pairing mode. Only confirm a code if it matches on both devices.",
                "Connect" => "This device is paired. Make sure it’s on and within range.",
                _ => "Disconnecting keeps this device paired for next time.",
            });
        }
    }

    pub(super) async fn change(self: &Rc<Self>, panel: &Panel, device: &Device) {
        let method = device.method();
        self.state.set(State::Running);
        self.spinner.set_visible(true);
        self.spinner.start();
        self.action.set_sensitive(method == "Pair");
        self.action.set_label(if method == "Pair" {
            "Cancel Pairing"
        } else {
            method
        });
        self.feedback(match method {
            "Pair" => "Pairing… Keep your device nearby and check it for a code.",
            "Connect" => "Connecting…",
            _ => "Disconnecting…",
        });
        let result = if method == "Pair" {
            agent::pair(self, &device.path).await
        } else {
            panel.call(&device.path, BT_DEVICE, method, None).await
        };
        self.action.set_sensitive(false);
        self.state.set(match result {
            Ok(_) => {
                if method == "Pair" {
                    panel.stop_scan();
                }
                State::Ready
            }
            Err(_) if self.state.get() == State::Canceling => State::Failed(CANCELED),
            Err(err) => State::Failed(failure(method, &err)),
        });
    }

    fn cancel(&self) {
        if self.state.get() != State::Running || self.device.borrow().paired {
            return;
        }
        self.state.set(State::Canceling);
        self.action.set_sensitive(false);
        self.feedback("Canceling pairing…");
        self.agent.cancel(&self.device.borrow().path);
    }
}

const CANCELED: &str = "Pairing canceled. Put the device in pairing mode to try again.";

fn failure(method: &str, err: &glib::Error) -> &'static str {
    match gio::DBusError::remote_error(err).as_deref() {
        Some("org.bluez.Error.AuthenticationCanceled" | "org.bluez.Error.Canceled") => CANCELED,
        Some("org.bluez.Error.AuthenticationRejected") => {
            "Pairing declined. Only confirm if the codes on both devices match."
        }
        Some("org.bluez.Error.AuthenticationTimeout") => {
            "Pairing timed out. Restart pairing mode and check your device."
        }
        Some("org.bluez.Error.NotReady") => {
            "Check that Bluetooth is on and the adapter is available."
        }
        Some("org.bluez.Error.InProgress") => {
            "Another request is in progress. Wait for it to finish and try again."
        }
        _ if method == "Pair" => "Could not pair. Check pairing mode and the code on your device.",
        _ if method == "Connect" => "Could not connect. Check that the device is on and in range.",
        _ => "Could not disconnect. Check the device and try again.",
    }
}

pub(super) fn present(panel: &Rc<Panel>, device: &Rc<Device>) {
    if panel.details.borrow().is_some() || panel.changing.get() {
        return;
    }
    let dialog = adw::Dialog::builder()
        .title("Bluetooth Device")
        .content_width(400)
        .content_height(394)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_start(24)
        .margin_end(24)
        .margin_top(12)
        .margin_bottom(24)
        .valign(gtk::Align::Center)
        .build();
    let icon = gtk::Image::builder()
        .pixel_size(48)
        .css_classes(["accent"])
        .build();
    let name = gtk::Label::builder()
        .css_classes(["a5os-heading"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let status = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    let address = gtk::Label::builder()
        .css_classes(["monospace", "dim-label"])
        .selectable(true)
        .build();
    body.append(&icon);
    body.append(&name);
    body.append(&status);
    body.append(&address);
    let feedback = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    feedback.set_margin_top(12);
    let spinner = gtk::Spinner::builder().visible(false).build();
    let message = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .hexpand(true)
        .css_classes(["a5os-muted"])
        .build();
    feedback.append(&spinner);
    feedback.append(&message);
    body.append(&feedback);
    let agent = agent::Agent::new();
    body.append(&agent.controls);
    let action = a5os_ui::primary_button(device.method());
    action.set_margin_top(12);
    body.append(&action);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&body)
        .build();
    view.set_content(Some(&scroll));
    dialog.set_child(Some(&view));
    let details = Rc::new(Details {
        dialog: dialog.clone(),
        device: RefCell::new(device.clone()),
        state: Cell::new(State::Ready),
        name,
        status,
        icon,
        address,
        spinner,
        message,
        action,
        agent,
    });
    details.show_device();
    dialog.set_focus(Some(&details.action));
    details.action.connect_clicked(glib::clone!(
        #[weak]
        panel,
        #[weak]
        details,
        move |_| match details.state.get() {
            State::Running => details.cancel(),
            State::Canceling => (),
            _ => panel.refresh(Some(Action::Bluetooth(details.device.borrow().clone()))),
        }
    ));
    dialog.connect_closed(glib::clone!(
        #[weak]
        panel,
        move |dialog| {
            let selected = panel.details.borrow_mut().take_if(|d| d.dialog == *dialog);
            if let Some(details) = selected {
                details.cancel();
            }
        }
    ));
    panel.details.replace(Some(details));
    dialog.present(Some(&panel.group));
}

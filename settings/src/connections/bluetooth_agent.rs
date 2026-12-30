//! A one-attempt BlueZ agent. The same private connection registers the
//! agent, calls Pair and cancels it. Never request the default agent role.
use super::*;
use gio::{DBusConnection, DBusMethodInvocation as Reply};

const AGENT: &str = "/org/a5os/Settings/Pairing";
const MANAGER: &str = "org.bluez.AgentManager1";
const XML: &str = r#"<node><interface name="org.bluez.Agent1">
  <method name="Release"/>
  <method name="Cancel"/>
  <method name="RequestConfirmation"><arg type="o"/><arg type="u"/></method>
  <method name="RequestPasskey"><arg type="o"/><arg type="u" direction="out"/></method>
  <method name="RequestPinCode"><arg type="o"/><arg type="s" direction="out"/></method>
  <method name="DisplayPasskey"><arg type="o"/><arg type="u"/><arg type="q"/></method>
  <method name="DisplayPinCode"><arg type="o"/><arg type="s"/></method>
  <method name="RequestAuthorization"><arg type="o"/></method>
  <method name="AuthorizeService"><arg type="o"/><arg type="s"/></method>
</interface></node>"#;

pub(super) struct Agent {
    pub(super) controls: gtk::Box,
    peer: RefCell<Option<(DBusConnection, String)>>,
    pending: RefCell<Option<Reply>>,
}

impl Agent {
    pub(super) fn new() -> Self {
        let controls = gtk::Box::new(gtk::Orientation::Vertical, 10);
        controls.set_visible(false);
        Self {
            controls,
            peer: RefCell::default(),
            pending: RefCell::default(),
        }
    }

    fn clear(&self) {
        if let Some(reply) = self.pending.take() {
            reply.return_dbus_error("org.bluez.Error.Canceled", "Pairing canceled");
        }
        self.controls.set_visible(false);
        while let Some(child) = self.controls.first_child() {
            if let Some(input) = child.downcast_ref::<gtk::Entry>() {
                input.set_text("");
            }
            self.controls.remove(&child);
        }
    }

    pub(super) fn cancel(&self, device: &Path) {
        if let Some((bus, owner)) = self.peer.borrow().as_ref() {
            bus.call(
                Some(owner),
                device,
                BT_DEVICE,
                "CancelPairing",
                None,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                5000,
                gio::Cancellable::NONE,
                glib::clone!(
                    #[strong]
                    bus,
                    move |result| {
                        // A disconnect also ends the private caller's pairing request.
                        if result.is_err() {
                            bus.close(gio::Cancellable::NONE, |_| {});
                        }
                    }
                ),
            );
        }
        self.clear();
    }
}

async fn call(
    bus: &DBusConnection,
    destination: &str,
    object: &str,
    interface: &str,
    method: &str,
    args: Option<Variant>,
) -> Result<Variant, glib::Error> {
    bus.call_future(
        Some(destination),
        object,
        interface,
        method,
        args.as_ref(),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        if method == "Pair" { 120_000 } else { 5000 },
    )
    .await
}

pub(super) async fn pair(details: &Rc<Details>, device: &Path) -> Result<Variant, glib::Error> {
    let address = gio::dbus_address_get_for_bus_sync(gio::BusType::System, gio::Cancellable::NONE)?;
    let bus = DBusConnection::for_address_future(
        &address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
    )
    .await?;
    let result = run(&bus, details, device).await;
    let _ = bus.close_future().await;
    result
}

async fn run(
    bus: &DBusConnection,
    details: &Rc<Details>,
    device: &Path,
) -> Result<Variant, glib::Error> {
    let owner = call(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        Some((BLUEZ,).to_variant()),
    )
    .await?
    .child_get::<String>(0);
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let registration = bus
        .register_object(AGENT, &node.lookup_interface("org.bluez.Agent1").unwrap())
        .method_call(glib::clone!(
            #[strong]
            details,
            #[strong]
            owner,
            move |_, sender, _, _, method, args, reply| {
                if sender != Some(owner.as_str()) {
                    reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.AccessDenied",
                        "Only BlueZ may request pairing",
                    );
                } else {
                    request(&details, method, args, reply);
                }
            }
        ))
        .build()?;
    let registered = call(
        bus,
        &owner,
        "/org/bluez",
        MANAGER,
        "RegisterAgent",
        Some((path(AGENT), "KeyboardDisplay").to_variant()),
    )
    .await;
    let result = match registered {
        Ok(_) => {
            let result = if details.state.get() == State::Running && details.dialog.is_mapped() {
                details
                    .agent
                    .peer
                    .replace(Some((bus.clone(), owner.clone())));
                call(bus, &owner, device, BT_DEVICE, "Pair", None).await
            } else {
                Err(glib::Error::new(
                    gio::IOErrorEnum::Cancelled,
                    "Pairing canceled",
                ))
            };
            details.agent.peer.take();
            details.agent.clear();
            let _ = call(
                bus,
                &owner,
                "/org/bluez",
                MANAGER,
                "UnregisterAgent",
                Some((path(AGENT),).to_variant()),
            )
            .await;
            result
        }
        Err(err) => Err(err),
    };
    let _ = bus.unregister_object(registration);
    result
}

fn reject(reply: Reply) {
    reply.return_dbus_error("org.bluez.Error.Rejected", "Unexpected pairing request");
}

fn request(details: &Rc<Details>, method: &str, args: Variant, reply: Reply) {
    let agent = &details.agent;
    if matches!(method, "Cancel" | "Release") {
        agent.clear();
        if method == "Release" {
            agent.peer.take();
        }
        if details.state.get() == State::Running {
            details.spinner.set_visible(true);
            details.feedback("Waiting for the pairing result…");
        }
        reply.return_value(None);
        return;
    }
    // Even the first agent on a system without a desktop agent can receive
    // unrelated requests. Reject incoming pairing and service authorizations.
    if agent.peer.borrow().is_none()
        || details.state.get() != State::Running
        || !details.dialog.is_mapped()
        || args.child_get::<Path>(0) != details.device.borrow().path
        || agent.pending.borrow().is_some()
    {
        return reject(reply);
    }
    let mut entry = None;
    let mut code = None;
    let message = match method {
        "RequestConfirmation" | "DisplayPasskey" => {
            let value = args.child_get::<u32>(1);
            if value > 999_999 {
                return reject(reply);
            }
            code = Some(format!("{value:06}"));
            if method == "RequestConfirmation" {
                "Does this code match your device?"
            } else {
                "Type this code on your device, then press Enter."
            }
        }
        "DisplayPinCode" => {
            let value = args.child_get::<String>(1);
            if !valid(&value, false) {
                return reject(reply);
            }
            code = Some(value);
            "Type this PIN on your device, then press Enter."
        }
        "RequestPasskey" | "RequestPinCode" => {
            let numeric = method == "RequestPasskey";
            entry = Some(
                gtk::Entry::builder()
                    .buffer(&gtk::PasswordEntryBuffer::new())
                    .visibility(false)
                    .enable_undo(false)
                    .input_purpose(if numeric {
                        gtk::InputPurpose::Pin
                    } else {
                        gtk::InputPurpose::Password
                    })
                    .placeholder_text(if numeric { "Passkey" } else { "PIN" })
                    .build(),
            );
            if numeric {
                "Enter the passkey shown on your device."
            } else {
                "Enter the PIN supplied with your device."
            }
        }
        _ => return reject(reply),
    };
    agent.clear();
    details.dialog.set_content_height(460);
    details.spinner.set_visible(false);
    details.feedback(message);
    details.action.remove_css_class("suggested-action");
    details.action.remove_css_class("a5os-primary");
    agent.controls.set_visible(true);
    if let Some(code) = code {
        let label = gtk::Label::builder()
            .label(&code)
            .css_classes(["monospace", "heading"])
            .build();
        let style = gtk::pango::AttrList::new();
        style.insert(gtk::pango::AttrFloat::new_scale(1.65));
        style.insert(gtk::pango::AttrInt::new_letter_spacing(
            3 * gtk::pango::SCALE,
        ));
        label.set_attributes(Some(&style));
        agent.controls.append(&label);
    }
    if method.starts_with("Display") {
        reply.return_value(None);
        return;
    }
    agent.pending.replace(Some(reply));
    let numeric = method == "RequestPasskey";
    let accept = a5os_ui::primary_button(if entry.is_some() {
        "Submit"
    } else {
        "Codes Match"
    });
    if let Some(input) = &entry {
        input.update_property(&[gtk::accessible::Property::Label(if numeric {
            "Passkey"
        } else {
            "PIN"
        })]);
        agent.controls.append(input);
        input.grab_focus();
        accept.set_sensitive(false);
        input.connect_activate(glib::clone!(
            #[weak]
            accept,
            move |_| {
                if accept.is_sensitive() {
                    accept.emit_clicked();
                }
            }
        ));
        input.connect_changed(glib::clone!(
            #[weak]
            accept,
            move |input| {
                accept.set_sensitive(valid(&input.text(), numeric));
            }
        ));
    }
    agent.controls.append(&accept);
    accept.connect_clicked(glib::clone!(
        #[weak]
        details,
        move |_| {
            let response = if let Some(input) = &entry {
                let text = input.text();
                if !valid(&text, numeric) {
                    return;
                }
                Some(if numeric {
                    (text.parse::<u32>().expect("one to six digits"),).to_variant()
                } else {
                    (text.as_str(),).to_variant()
                })
            } else {
                None
            };
            if let Some(reply) = details.agent.pending.take() {
                reply.return_value(response.as_ref());
            }
            details.agent.clear();
            details.spinner.set_visible(true);
            details.feedback("Finishing pairing…");
        }
    ));
}

fn valid(value: &str, numeric: bool) -> bool {
    if numeric {
        (1..=6).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
    } else {
        (1..=16).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric())
    }
}

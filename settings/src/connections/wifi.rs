//! Wi-Fi selection and activation. Only NetworkManager handles saved secrets.
use super::*;

const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const WIRELESS: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";

// NM80211ApSecurityFlags, shared by WpaFlags and RsnFlags.
const PSK: u32 = 0x100;
const EAP: u32 = 0x200;
const SAE: u32 = 0x400;
const OWE: u32 = 0x800;
const OWE_TRANSITION: u32 = 0x1000;
const SUITE_B: u32 = 0x2000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Security {
    Open,
    EnhancedOpen,
    Personal,
    Sae,
    Enterprise,
    Legacy,
}

impl Security {
    fn from_ap(ap: &Values) -> Self {
        let flags = get::<u32>(ap, "WpaFlags") | get::<u32>(ap, "RsnFlags");
        if flags & (EAP | SUITE_B) != 0 {
            Self::Enterprise
        } else if flags & PSK != 0 {
            // WPA2/WPA3 transition mode also accepts a WPA-PSK profile.
            Self::Personal
        } else if flags & SAE != 0 {
            Self::Sae
        } else if flags & (OWE | OWE_TRANSITION) != 0 {
            Self::EnhancedOpen
        } else if flags != 0 || get::<u32>(ap, "Flags") & 1 != 0 {
            Self::Legacy
        } else {
            Self::Open
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open network",
            Self::EnhancedOpen => "Enhanced Open",
            Self::Personal => "WPA Personal",
            Self::Sae => "WPA3 Personal",
            Self::Enterprise => "Enterprise",
            Self::Legacy => "Legacy security",
        }
    }

    fn accepts(self, settings: &Interfaces, ap: &Values) -> bool {
        let Some(wifi) = settings.get(WIRELESS) else {
            return false;
        };
        if get::<Vec<u8>>(wifi, "ssid") != get::<Vec<u8>>(ap, "Ssid")
            || !matches!(get::<String>(wifi, "mode").as_str(), "" | "infrastructure")
        {
            return false;
        }
        let Some(security) = settings.get(SECURITY) else {
            return self == Self::Open;
        };
        match get::<String>(security, "key-mgmt").as_str() {
            "wpa-psk" => self == Self::Personal,
            "sae" => {
                self == Self::Sae
                    || (self == Self::Personal && get::<u32>(ap, "RsnFlags") & SAE != 0)
            }
            "owe" => self == Self::EnhancedOpen,
            "wpa-eap" | "wpa-eap-suite-b-192" => self == Self::Enterprise,
            "none" | "ieee8021x" => self == Self::Legacy,
            _ => false,
        }
    }

    fn description(self, ap: &Values) -> &'static str {
        let rsn = get::<u32>(ap, "RsnFlags");
        match self {
            Self::Personal if rsn & SAE != 0 => "WPA2/WPA3 Personal",
            Self::Personal if rsn & PSK != 0 => "WPA2 Personal",
            Self::Enterprise if rsn & SUITE_B != 0 => "WPA3 Enterprise",
            Self::Enterprise if rsn & EAP != 0 => "WPA2 Enterprise",
            _ => self.label(),
        }
    }
}

fn signal_icon(strength: u8) -> &'static str {
    match strength {
        80.. => "network-wireless-signal-excellent-symbolic",
        55.. => "network-wireless-signal-good-symbolic",
        30.. => "network-wireless-signal-ok-symbolic",
        1.. => "network-wireless-signal-weak-symbolic",
        _ => "network-wireless-signal-none-symbolic",
    }
}

pub(super) struct Radio {
    device: Path,
    title: String,
    last_scan: i64,
    pub(super) choices: Vec<Rc<Choice>>,
}

#[derive(PartialEq)]
pub(super) struct Choice {
    title: String,
    description: &'static str,
    strength: u8,
    device: Path,
    pub(super) ap: Path,
    ssid: Vec<u8>,
    profiles: Rc<Vec<Path>>,
    pub(super) security: Security,
}

pub(super) fn networks(
    objects: &Objects,
    device: &Path,
    interfaces: &Interfaces,
    multiple: bool,
) -> (Option<Row>, Radio) {
    let radio = &interfaces[WIFI];
    let properties = &interfaces[DEVICE];
    let state = get::<u32>(properties, "State");
    let adapter = if multiple {
        format!(
            " · {}",
            display_name(&get::<String>(properties, "Interface"))
        )
    } else {
        String::new()
    };
    let profiles = Rc::new(get::<Vec<Path>>(properties, "AvailableConnections"));
    // The active AP can disappear from scan results while roaming. Never
    // substitute the strongest AP with the same SSID for the connected one.
    let current = radio
        .get("ActiveAccessPoint")
        .and_then(Variant::get::<Path>)
        .filter(|ap| ap.as_str() != "/")
        .or_else(|| {
            let active = properties.get("ActiveConnection")?.get::<Path>()?;
            objects
                .get(&active)?
                .get(ACTIVE)?
                .get("SpecificObject")?
                .get()
        });
    let mut seen = std::collections::HashSet::new();
    let connected = (40..=110).contains(&state).then(|| {
        let (status, label) = match state {
            100 => ("Connected", "Disconnect"),
            110 => ("Disconnecting…", ""),
            _ => ("Connecting…", "Cancel"),
        };
        let mut row = Row {
            title: "Wi-Fi network".into(),
            detail: format!("{status}{adapter}"),
            icon: "network-wireless-symbolic",
            label,
            action: (state != 110).then(|| Action::Disconnect(device.clone())),
        };
        if let Some(ap) = current
            .as_ref()
            .and_then(|id| objects.get(id))
            .and_then(|i| i.get(AP))
        {
            let ssid = get::<Vec<u8>>(ap, "Ssid");
            if ssid.iter().any(|b| *b != 0) {
                row.title = display_name(&String::from_utf8_lossy(&ssid));
                seen.insert((ssid, Security::from_ap(ap)));
            }
            if let Some(strength) = ap.get("Strength").and_then(Variant::get::<u8>) {
                row.icon = signal_icon(strength);
                row.detail.push_str(&format!(" · {strength}%"));
            }
            if Security::from_ap(ap) == Security::Open {
                row.detail.push_str(" · Open");
            }
        }
        row
    });

    let mut networks = get::<Vec<Path>>(radio, "AccessPoints")
        .into_iter()
        .filter_map(|ap| {
            let item = objects.get(&ap)?.get(AP)?;
            let ssid = get::<Vec<u8>>(item, "Ssid");
            if ssid.iter().all(|b| *b == 0) {
                return None;
            }
            Some((std::cmp::Reverse(get::<u8>(item, "Strength")), ssid, ap))
        })
        .collect::<Vec<_>>();
    networks.sort();
    let mut choices = Vec::new();
    for (std::cmp::Reverse(strength), ssid, ap) in networks {
        let item = &objects[&ap][AP];
        let security = Security::from_ap(item);
        if !seen.insert((ssid.clone(), security)) {
            continue;
        }
        choices.push(Rc::new(Choice {
            title: display_name(&String::from_utf8_lossy(&ssid)),
            description: security.description(item),
            strength,
            device: device.clone(),
            ap,
            ssid,
            profiles: profiles.clone(),
            security,
        }));
    }
    (
        connected,
        Radio {
            device: device.clone(),
            title: format!("Available Networks{adapter}"),
            last_scan: get(radio, "LastScan"),
            choices,
        },
    )
}

#[path = "wifi_picker.rs"]
mod picker;
pub(super) use picker::{Picker, update};

fn valid_password(security: Security, value: &str) -> bool {
    match security {
        Security::Sae => !value.is_empty(),
        Security::Personal => {
            (8..=63).contains(&value.len())
                || (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        }
        _ => false,
    }
}

fn choice(name: &str, detail: &str, action: &str) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(name), Some(detail));
    dialog.add_responses(&[("cancel", "Cancel"), ("join", action)]);
    dialog.set_response_appearance("join", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("join"));
    dialog.set_close_response("cancel");
    dialog
}

async fn password(
    panel: &Panel,
    name: &str,
    security: Security,
    failure: Option<&str>,
) -> Option<Values> {
    let dialog = choice(
        name,
        failure.unwrap_or("Enter the Wi-Fi password to connect."),
        if failure.is_some() {
            "Try Again"
        } else {
            "Connect"
        },
    );
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let entry = gtk::PasswordEntry::builder()
        .placeholder_text("Password")
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label("Wi-Fi password")]);
    let hint = gtk::Label::builder()
        .wrap(true)
        .css_classes(["caption", "dim-label"])
        .build();
    hint.set_label(security.label());
    content.append(&entry);
    content.append(&hint);
    dialog.set_extra_child(Some(&content));
    dialog.set_focus(Some(&entry));
    dialog.set_response_enabled("join", false);
    let weak = dialog.downgrade();
    entry.connect_changed(move |entry| {
        let Some(dialog) = weak.upgrade() else { return };
        let text = entry.text();
        let valid = valid_password(security, &text);
        dialog.set_response_enabled("join", valid);
        hint.set_label(if text.is_empty() || valid {
            security.label()
        } else if text.len() < 8 {
            "Password too short · 8 bytes minimum"
        } else {
            "Use up to 63 bytes or a 64-digit hexadecimal key"
        });
    });
    let answer = dialog.choose_future(Some(&panel.group)).await;
    // Keep the secret out of Actions, the rendered model, logs and process arguments.
    let settings = (answer == "join").then(|| {
        Values::from([
            (
                "key-mgmt".into(),
                if security == Security::Sae {
                    "sae"
                } else {
                    "wpa-psk"
                }
                .to_variant(),
            ),
            ("psk".into(), entry.text().as_str().to_variant()),
        ])
    });
    entry.set_text("");
    settings
}

#[derive(PartialEq)]
enum Activation {
    Connected,
    Canceled,
    TimedOut,
    Failed(&'static str),
}

const UNAVAILABLE: &str =
    "This network is no longer available. Scan for nearby networks and try again.";
const FAILED: &str = "Could not connect. Check the signal and try again.";
const DENIED: &str = "You don’t have permission to change this connection.";
const TIMEOUT: &str = "The connection timed out. Check the signal and try again.";

fn message(error: glib::Error) -> &'static str {
    match gio::DBusError::remote_error(&error).as_deref() {
        Some(name) if name.ends_with(".PermissionDenied") || name.ends_with(".AccessDenied") => {
            DENIED
        }
        Some(name) if name.ends_with(".UnknownObject") || name.ends_with(".UnknownDevice") => {
            UNAVAILABLE
        }
        _ => FAILED,
    }
}

// The activation method returns before authentication and IP configuration.
// Subscribe before reading State so neither fast success nor a late failure is lost.
async fn wait_for_activation(
    panel: &Panel,
    active: &Path,
    cancel: &gio::Cancellable,
) -> Activation {
    if cancel.is_cancelled() {
        return Activation::Canceled;
    }
    let outcome = Rc::new(Cell::new(None));
    let finished = outcome.clone();
    let wake = cancel.clone();
    let _subscription = panel.bus.subscribe_to_signal(
        Some(NM),
        Some(ACTIVE),
        Some("StateChanged"),
        Some(active),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some((state, reason)) = signal.parameters.get::<(u32, u32)>()
                && state >= 2
                && !wake.is_cancelled()
            {
                finished.set(Some((state, reason)));
                wake.cancel();
            }
        },
    );
    let initial = panel
        .call(
            active,
            PROPERTIES,
            "Get",
            Some((ACTIVE, "State").to_variant()),
        )
        .await
        .ok()
        .and_then(|v| v.get::<(Variant,)>()?.0.get::<u32>());
    if !cancel.is_cancelled() {
        match initial {
            Some(1) => {
                if glib::future_with_timeout(Duration::from_secs(90), cancel.future())
                    .await
                    .is_err()
                {
                    return Activation::TimedOut;
                }
            }
            Some(state) => outcome.set(Some((state, 0))),
            None => return Activation::Failed(FAILED),
        }
    }
    match outcome.get() {
        Some((2, _)) => Activation::Connected,
        Some((_, 5)) => Activation::Failed(
            "The network didn’t assign an IP address. Check the router and try again.",
        ),
        Some((_, 6)) => Activation::Failed(TIMEOUT),
        Some((_, 9 | 10)) => {
            Activation::Failed("Authentication failed. Check the password and try again.")
        }
        Some(_) => Activation::Failed(FAILED),
        None => Activation::Canceled,
    }
}

async fn activate(
    panel: &Panel,
    name: &str,
    saved: bool,
    args: Variant,
) -> Result<(), &'static str> {
    let dialog = adw::AlertDialog::new(Some("Connecting…"), Some(name));
    dialog.add_response("cancel", "Cancel");
    dialog.set_close_response("cancel");
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .height_request(28)
        .build();
    dialog.set_extra_child(Some(&spinner));
    let cancel = gio::Cancellable::new();
    let token = cancel.clone();
    dialog.connect_response(None, move |_, _| token.cancel());
    dialog.present(Some(&panel.group));

    let method = if saved {
        "ActivateConnection"
    } else {
        "AddAndActivateConnection2"
    };
    let result = panel
        .call(ROOT, NM, method, Some(args))
        .await
        .map_err(message);
    let paths = result.and_then(|reply| {
        if saved {
            reply.get::<(Path,)>().map(|(active,)| (None, active))
        } else {
            reply
                .get::<(Path, Path, Values)>()
                .map(|(new, active, _)| (Some(new), active))
        }
        .ok_or(FAILED)
    });
    let (new, active) = match paths {
        Ok(paths) => paths,
        Err(e) => {
            if !cancel.is_cancelled() {
                dialog.force_close();
                return Err(e);
            }
            return Ok(());
        }
    };
    let status = wait_for_activation(panel, &active, &cancel).await;
    if matches!(status, Activation::Canceled | Activation::TimedOut) {
        // Never disconnect another network that took over this device.
        let stopped = panel
            .call(
                ROOT,
                NM,
                "DeactivateConnection",
                Some((&active,).to_variant()),
            )
            .await;
        if stopped.is_err() && panel.group.is_mapped() {
            if status == Activation::TimedOut {
                dialog.force_close();
            }
            error(
                &panel.group,
                "Couldn’t confirm cancellation",
                "Check the network list and disconnect if needed.",
            );
            return Ok(());
        }
    }
    if status != Activation::Canceled {
        dialog.force_close();
    }
    match status {
        Activation::Connected => (),
        Activation::TimedOut => return Err(TIMEOUT),
        Activation::Failed(e) => return Err(e),
        Activation::Canceled => return Ok(()),
    }
    // A volatile profile disappears on failed authentication or disconnect.
    // Save only the new profile, never edit an existing connection or its secrets.
    if let Some(new) = new
        && panel.call(&new, PROFILE, "Save", None).await.is_err()
        && panel.group.is_mapped()
    {
        error(
            &panel.group,
            "Connected for this session",
            "The network couldn’t be saved. You may need to sign in again next time.",
        );
    }
    Ok(())
}

pub(super) async fn connect(panel: &Panel, selected: &Choice) {
    let Choice {
        title: name,
        device,
        ap,
        ssid,
        profiles,
        ..
    } = selected;
    // Recheck the selected access point before choosing a password flow.
    let properties = panel
        .call(ap, PROPERTIES, "GetAll", Some((AP,).to_variant()))
        .await
        .ok()
        .and_then(|v| v.get::<(Values,)>().map(|(ap,)| ap))
        .unwrap_or_default();
    let security = Security::from_ap(&properties);
    if !panel.group.is_mapped() {
        return;
    }
    if get::<Vec<u8>>(&properties, "Ssid") != *ssid || selected.security != security {
        error(&panel.group, name, UNAVAILABLE);
        return;
    }
    let mut saved = None;
    let mut unreadable = false;
    for profile in profiles.iter() {
        if !panel.group.is_mapped() {
            return;
        }
        // GetSettings omits secrets. Match raw SSID bytes and key management.
        let Some((settings,)) = panel
            .call(profile, PROFILE, "GetSettings", None)
            .await
            .ok()
            .and_then(|v| v.get::<(Interfaces,)>())
        else {
            unreadable = true;
            continue;
        };
        if security.accepts(&settings, &properties) {
            saved = Some(profile);
            break;
        }
    }
    // A profile may contain administrator-defined authentication or routing.
    // Avoid creating a duplicate if we couldn't check all available profiles.
    if saved.is_none() && unreadable && panel.group.is_mapped() {
        error(
            &panel.group,
            name,
            "Couldn’t check saved networks. Refresh the list and try again.",
        );
        return;
    }
    let mut failure = None;
    while panel.group.is_mapped() {
        let prompt = saved.is_none() && matches!(security, Security::Personal | Security::Sae);
        if !prompt
            && let Some(detail) = failure
            && choice(name, detail, "Try Again")
                .choose_future(Some(&panel.group))
                .await
                != "join"
        {
            return;
        }
        let args = if let Some(profile) = saved {
            (profile, device, ap).to_variant()
        } else {
            let mut settings = Interfaces::new();
            if prompt {
                let Some(credentials) = password(panel, name, security, failure).await else {
                    return;
                };
                settings.insert(SECURITY.into(), credentials);
            } else if security == Security::Open
                && failure.is_none()
                && choice(
                    name,
                    "This network is open. People nearby may be able to see unencrypted traffic.",
                    "Connect",
                )
                .choose_future(Some(&panel.group))
                .await
                    != "join"
            {
                return;
            }
            let permissions = vec![format!("user:{}:", glib::user_name().to_string_lossy())];
            settings.insert(
                "connection".into(),
                Values::from([("permissions".into(), permissions.to_variant())]),
            );
            settings.insert(
                WIRELESS.into(),
                Values::from([("ssid".into(), ssid.to_variant())]),
            );
            let options = Values::from([("persist".into(), "volatile".to_variant())]);
            (settings, device, ap, options).to_variant()
        };
        if !panel.group.is_mapped() {
            return;
        }
        match activate(panel, name, saved.is_some(), args).await {
            Ok(()) => return,
            Err(e @ (DENIED | UNAVAILABLE)) => {
                if panel.group.is_mapped() {
                    error(&panel.group, name, e);
                }
                return;
            }
            Err(FAILED) if security == Security::Enterprise => {
                failure = Some(
                    "Check your organization’s Wi-Fi settings. You may need a configured enterprise profile.",
                );
            }
            Err(e) => failure = Some(e),
        }
    }
}

#[cfg(test)]
#[path = "wifi_tests.rs"]
mod tests;

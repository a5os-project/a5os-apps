use super::{Interfaces, NM, Path, ROOT, display_name, get, path};
use crate::{services::*, widgets::info};
use adw::prelude::*;
use gtk::{gio, glib};

mod tailscale;

const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";

pub fn profiles(page: &adw::PreferencesPage) {
    panel(page, "Tailscale", tailscale::load);
    panel(page, "Saved Connections", load);
}

async fn load(body: gtk::Box, refresh: Refresh) -> Result {
    let service = Service::new(NM).await?;
    let profiles = service
        .list(&format!("{ROOT}/Settings"), SETTINGS, "ListConnections")
        .await?;
    let vpn = section(&body, "VPN");
    let advanced = section(&body, "Network Preferences");
    // Avoid re-laying out the list after each asynchronous reply. The panel
    // stays insensitive and shows its loading indicator until the last reply.
    advanced.set_visible(false);
    advanced.set_description(Some(
        "Changes take effect on the next connection. Credentials stay with NetworkManager.",
    ));
    let mut active = std::collections::HashMap::new();
    for object in get::<Vec<Path>>(&service.properties(ROOT, NM).await?, "ActiveConnections") {
        if let Ok(properties) = service.properties(&object, ACTIVE).await
            && let Some(connection) = properties.get("Connection").and_then(|v| v.get::<Path>())
        {
            active.insert(connection, (object, get::<u32>(&properties, "State")));
        }
    }
    let can_edit = glib::find_program_in_path("nmcli").is_some();
    let mut vpn_count = 0;
    let mut count = 0;
    let mut failed = 0;
    for object in profiles {
        if body.parent().is_none() {
            return Ok(());
        }
        // Never call GetSecrets or send a whole settings dictionary back.
        let Some((settings,)) = service
            .call(&object, PROFILE, "GetSettings", None)
            .await
            .ok()
            .and_then(|v| v.get::<(Interfaces,)>())
        else {
            failed += 1;
            continue;
        };
        let Some(connection) = settings.get("connection") else {
            continue;
        };
        let kind = get::<String>(connection, "type");
        let title = display_name(&get::<String>(connection, "id"));
        let tunnel = matches!(&*kind, "vpn" | "wireguard");
        if tunnel {
            vpn_count += 1;
            let current = active.get(&object).cloned();
            let status = match current.as_ref().map(|(_, s)| s) {
                Some(1) => "Connecting…",
                Some(2) => "Connected",
                Some(3) => "Disconnecting…",
                _ => "Disconnected",
            };
            let row = info(
                &vpn,
                &title,
                &format!(
                    "{} · {status}",
                    if kind == "vpn" { "VPN" } else { "WireGuard" }
                ),
            );
            row.add_prefix(&gtk::Image::from_icon_name("network-vpn-symbolic"));
            // ActivateConnection returns before authentication completes.
            // Observe the active connection until the panel is replaced.
            if let Some((id, _)) = &current {
                let subscription = service.connection().subscribe_to_signal(
                    Some(NM),
                    Some(ACTIVE),
                    Some("StateChanged"),
                    Some(id),
                    None,
                    gio::DBusSignalFlags::NONE,
                    glib::clone!(
                        #[strong]
                        refresh,
                        move |_| refresh.reload()
                    ),
                );
                row.connect_destroy(move |_| {
                    let _keep_alive = &subscription;
                });
            }
            let bus = service.clone();
            let profile = object.clone();
            refresh.action(
                &row,
                if current.is_some() {
                    "Disconnect"
                } else {
                    "Connect"
                },
                move || {
                    let bus = bus.clone();
                    let (method, args) = if let Some((ref object, _)) = current {
                        ("DeactivateConnection", (object,).to_variant())
                    } else {
                        (
                            "ActivateConnection",
                            (&profile, path("/"), path("/")).to_variant(),
                        )
                    };
                    async move {
                        bus.call(ROOT, NM, method, Some(args)).await?;
                        Ok(())
                    }
                },
            );
        }
        let label = match &*kind {
            "802-11-wireless" => "Wi-Fi",
            "802-3-ethernet" => "Ethernet",
            "vpn" => "VPN",
            "wireguard" => "WireGuard",
            _ => continue,
        };
        count += 1;
        let expander = adw::ExpanderRow::builder()
            .title(&title)
            .subtitle(label)
            .use_markup(false)
            .build();
        advanced.add(&expander);
        if connection.get("read-only").and_then(|v| v.get::<bool>()) == Some(true) || !can_edit {
            expander.set_subtitle("Read-only profile");
            expander.set_enable_expansion(false);
            continue;
        }
        // Keep only editable values, not the entire NetworkManager response.
        let automatic = connection
            .get("autoconnect")
            .and_then(|v| v.get())
            .unwrap_or(true);
        let metered = get::<u32>(connection, "metered");
        let routes = ["ipv4", "ipv6"].map(|ip| ip_settings(&settings, ip));
        if tunnel && routes.iter().all(Option::is_none) {
            continue;
        }
        let refresh = refresh.clone();
        let pending = std::cell::Cell::new(Some(routes));
        expander.connect_expanded_notify(move |expander| {
            // Build once so collapsing a profile preserves unapplied DNS edits.
            if !expander.is_expanded() {
                return;
            }
            let Some(routes) = pending.take() else {
                return;
            };
            if !tunnel {
                toggle(
                    expander,
                    &refresh,
                    &object,
                    "Connect Automatically",
                    "connection.autoconnect",
                    automatic,
                );
                let row = adw::ComboRow::builder()
                    .title("Metered Connection")
                    .model(&gtk::StringList::new(&["Automatic", "Yes", "No"]))
                    .selected(metered.min(2))
                    .build();
                let id = object.clone();
                let reload = refresh.clone();
                row.connect_selected_notify(move |row| {
                    let value = ["unknown", "yes", "no"][row.selected() as usize];
                    reload.run(modify(id.clone(), "connection.metered", value));
                });
                expander.add_row(&row);
            }
            for route in routes.into_iter().flatten() {
                let ip = route.ip;
                let (key, title) = if ip == "ipv4" {
                    ("ipv4.never-default", "Never Use as Default IPv4 Route")
                } else {
                    ("ipv6.never-default", "Never Use as Default IPv6 Route")
                };
                toggle(expander, &refresh, &object, title, key, route.never_default);
                if let Some(servers) = route.dns {
                    let entry = adw::EntryRow::builder()
                        .title(if ip == "ipv4" {
                            "Additional IPv4 DNS Servers"
                        } else {
                            "Additional IPv6 DNS Servers"
                        })
                        .text(servers)
                        .show_apply_button(true)
                        .build();
                    let reload = refresh.clone();
                    let id = object.clone();
                    entry.connect_apply(move |entry| {
                        let servers = dns_list(ip, &entry.text());
                        let profile = id.clone();
                        reload.run(async move {
                            let key = if ip == "ipv4" { "ipv4.dns" } else { "ipv6.dns" };
                            modify(profile, key, &servers?).await
                        });
                    });
                    expander.add_row(&entry);
                }
            }
        });
    }
    advanced.set_visible(true);
    if vpn_count == 0 {
        info(
            &vpn,
            "No saved VPNs",
            "NetworkManager VPN and WireGuard profiles appear here.",
        );
    }
    if count == 0 {
        info(
            &advanced,
            "No editable profiles",
            "Connect to a network to save a profile.",
        );
    }
    if failed > 0 {
        info(
            &advanced,
            "Some profiles are unavailable",
            "Refresh to try again.",
        );
    }
    Ok(())
}

struct IpSettings {
    ip: &'static str,
    never_default: bool,
    dns: Option<String>,
}

fn ip_settings(settings: &Interfaces, ip: &'static str) -> Option<IpSettings> {
    let props = settings.get(ip)?;
    if matches!(&*get::<String>(props, "method"), "disabled" | "ignore") {
        return None;
    }
    // Do not replace legacy or DNS-over-TLS settings with a lossy edit.
    let dns = match props.get("dns-data") {
        Some(value) => value.get::<Vec<String>>().map(|servers| servers.join(", ")),
        None if props.contains_key("dns") => None,
        None => Some(String::new()),
    };
    Some(IpSettings {
        ip,
        never_default: get(props, "never-default"),
        dns: dns.filter(|servers| dns_list(ip, servers).is_ok()),
    })
}

fn toggle(
    parent: &adw::ExpanderRow,
    refresh: &Refresh,
    id: &Path,
    title: &str,
    key: &'static str,
    on: bool,
) {
    let row = adw::SwitchRow::builder().title(title).active(on).build();
    let reload = refresh.clone();
    let id = id.clone();
    row.connect_active_notify(move |row| {
        reload.run(modify(
            id.clone(),
            key,
            if row.is_active() { "yes" } else { "no" },
        ))
    });
    parent.add_row(&row);
}

async fn modify(id: Path, key: &str, value: &str) -> Result {
    // nmcli edits only the chosen property, preserving agent-owned secrets.
    command(&["nmcli", "connection", "modify", "path", &id, key, value]).await?;
    Ok(())
}

fn dns_list(ip: &str, text: &str) -> Result<String> {
    let mut list = Vec::new();
    if !text.trim().is_empty() {
        for value in text.split(',') {
            let Ok(addr) = value.trim().parse::<std::net::IpAddr>() else {
                return Err(unavailable("Enter IP addresses separated by commas."));
            };
            if addr.is_ipv4() != (ip == "ipv4") {
                return Err(unavailable("Use the matching IPv4 or IPv6 field."));
            }
            list.push(addr.to_string());
        }
    }
    Ok(list.join(","))
}

#[cfg(test)]
mod tests {
    #[test]
    fn deferred_routes_preserve_dns_editability() {
        use super::{Interfaces, ip_settings};
        use gtk::glib::variant::ToVariant;

        let mut settings = Interfaces::new();
        let props = settings.entry("ipv6".into()).or_default();
        props.insert("method".into(), "disabled".to_variant());
        assert!(ip_settings(&settings, "ipv6").is_none());

        let props = settings.entry("ipv4".into()).or_default();
        props.insert("method".into(), "auto".to_variant());
        props.insert("never-default".into(), true.to_variant());
        let route = ip_settings(&settings, "ipv4").unwrap();
        assert!(route.never_default);
        assert_eq!(route.dns.as_deref(), Some(""));

        for (key, value, expected) in [
            ("dns", vec![1u32].to_variant(), None),
            ("dns-data", vec!["192.0.2.1#resolver"].to_variant(), None),
            (
                "dns-data",
                vec!["192.0.2.1"].to_variant(),
                Some("192.0.2.1"),
            ),
        ] {
            settings.get_mut("ipv4").unwrap().insert(key.into(), value);
            assert_eq!(
                ip_settings(&settings, "ipv4").unwrap().dns.as_deref(),
                expected
            );
        }
    }

    #[test]
    fn dns_inputs_are_family_specific() {
        use super::dns_list;
        assert_eq!(
            dns_list("ipv4", "192.0.2.1, 192.0.2.2").unwrap(),
            "192.0.2.1,192.0.2.2"
        );
        assert!(dns_list("ipv6", "2001:db8::1").is_ok());
        assert!(dns_list("ipv6", "192.0.2.1").is_err());
        assert!(dns_list("ipv4", "192.0.2.1#resolver").is_err());
        assert!(dns_list("ipv4", "192.0.2.1,").is_err());
        assert_eq!(dns_list("ipv4", "").unwrap(), "");
    }
}

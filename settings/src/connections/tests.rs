//! Small synthetic GetManagedObjects snapshots, without a real system bus.
use super::*;

fn props<const N: usize>(entries: [(&str, Variant); N]) -> Values {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn wireless() -> Objects {
    let mut objects = Objects::new();
    objects.entry(path(ROOT)).or_default().insert(
        NM.into(),
        props([
            ("WirelessEnabled", true.to_variant()),
            ("WirelessHardwareEnabled", true.to_variant()),
        ]),
    );
    let radio = objects.entry(path("/radio")).or_default();
    radio.insert(
        DEVICE.into(),
        props([
            ("Managed", true.to_variant()),
            ("State", 100u32.to_variant()),
        ]),
    );
    radio.insert(
        WIFI.into(),
        props([
            ("ActiveAccessPoint", path("/weak").to_variant()),
            (
                "AccessPoints",
                vec![
                    path("/weak"),
                    path("/strong"),
                    path("/public"),
                    path("/hidden"),
                ]
                .to_variant(),
            ),
        ]),
    );
    for (id, ssid, strength, secure) in [
        ("/weak", "Lounge", 30u8, 1u32),
        ("/strong", "Lounge", 90, 1),
        ("/public", "Lounge", 88, 0),
        ("/hidden", "", 60, 0),
    ] {
        objects.entry(path(id)).or_default().insert(
            AP.into(),
            props([
                ("Ssid", ssid.as_bytes().to_variant()),
                ("Strength", strength.to_variant()),
                ("Flags", secure.to_variant()),
            ]),
        );
    }
    objects
}

#[test]
fn active_radio_wins_and_an_open_network_is_not_a_saved_secured_one() {
    let (rows, radios) = network(&wireless());
    assert_eq!(rows.len(), 2);
    assert_eq!(radios[0].choices.len(), 1);
    assert_eq!(rows[1].detail, "Connected · 30%");
    assert!(matches!(rows[1].action, Some(Action::Disconnect(_))));
    let public = &radios[0].choices[0];
    assert_eq!(public.security, wifi::Security::Open);
    assert_eq!(public.ap.as_str(), "/public");
}

#[test]
fn hardware_block_does_not_offer_a_power_switch_or_scan() {
    let mut objects = wireless();
    objects
        .get_mut(&path(ROOT))
        .unwrap()
        .get_mut(NM)
        .unwrap()
        .insert("WirelessHardwareEnabled".into(), false.to_variant());
    let (rows, radios) = network(&objects);
    assert!(radios.is_empty());
    assert_eq!(rows.len(), 1);
    assert!(rows[0].action.is_none());
}

#[test]
fn raw_network_bytes_remain_distinct_from_safe_display_names() {
    assert_eq!(display_name("abc\0\n\u{202e}"), "abc���");
    let objects = wireless();
    let (decoded,) = (objects.clone(),).to_variant().get::<(Objects,)>().unwrap();
    assert_eq!(decoded, objects);
}

#[test]
fn bluetooth_only_shows_paired_devices_of_the_enabled_adapter() {
    let mut objects = Objects::new();
    objects
        .entry(path("/blue"))
        .or_default()
        .insert(ADAPTER.into(), props([("Powered", true.to_variant())]));
    for (id, adapter, paired) in [
        ("/mouse", "/blue", true),
        ("/other", "/red", true),
        ("/unknown", "/blue", false),
    ] {
        objects.entry(path(id)).or_default().insert(
            BT_DEVICE.into(),
            props([
                ("Adapter", path(adapter).to_variant()),
                ("Alias", id.to_variant()),
                ("Paired", paired.to_variant()),
                ("Connected", true.to_variant()),
            ]),
        );
    }
    let rows = bluetooth::rows(&objects, None);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].title, "/mouse");
    assert_eq!(rows[2].detail, "Connected · Bluetooth device");
    let rows = bluetooth::rows(&objects, Some(&path("/blue")));
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1].label, "Stop");
    assert_eq!(rows[2].title, "/unknown");
    assert!(matches!(rows[2].action, Some(Action::Bluetooth(_))));
    assert_eq!(rows[3].title, "/mouse");

    objects
        .get_mut(&path("/blue"))
        .unwrap()
        .get_mut(ADAPTER)
        .unwrap()
        .insert("Powered".into(), false.to_variant());
    assert_eq!(bluetooth::rows(&objects, Some(&path("/blue"))).len(), 1);
}

#[test]
fn bluetooth_keeps_duplicate_names_distinct_and_checks_battery_levels() {
    let mut objects = Objects::new();
    let adapter = path("/blue");
    objects
        .entry(adapter.clone())
        .or_default()
        .insert(ADAPTER.into(), props([("Powered", true.to_variant())]));
    for (id, address, level) in [
        ("/b", "02:00:00:00:00:02", 101u8),
        ("/a", "02:00:00:00:00:01", 0u8),
    ] {
        let interfaces = objects.entry(path(id)).or_default();
        interfaces.insert(
            BT_DEVICE.into(),
            props([
                ("Adapter", adapter.to_variant()),
                ("Alias", "Mouse\n".to_variant()),
                ("Address", address.to_variant()),
                ("Icon", "input-mouse".to_variant()),
            ]),
        );
        interfaces.insert(
            bluetooth::BATTERY.into(),
            props([("Percentage", level.to_variant())]),
        );
    }
    let rows = bluetooth::rows(&objects, Some(&adapter));
    assert_eq!(rows[2].title, "Mouse�");
    assert_eq!(rows[2].icon, "input-mouse-symbolic");
    assert_eq!(rows[2].detail, "Nearby · 02:00:00:00:00:01 · 0% battery");
    assert_eq!(rows[3].detail, "Nearby · 02:00:00:00:00:02");
    assert!(rows[2].action != rows[3].action);
}

#[test]
fn active_ap_survives_partial_scans_and_is_not_offered_for_join() {
    let mut objects = wireless();
    objects
        .get_mut(&path("/radio"))
        .unwrap()
        .get_mut(WIFI)
        .unwrap()
        .insert("AccessPoints".into(), vec![path("/strong")].to_variant());
    let (rows, radios) = network(&objects);
    assert_eq!(rows[1].title, "Lounge");
    assert_eq!(rows[1].icon, "network-wireless-signal-ok-symbolic");
    assert!(radios[0].choices.is_empty());
}

#[test]
fn device_state_controls_status_and_actions_even_without_an_active_ap() {
    let mut objects = wireless();
    let radio = objects.get_mut(&path("/radio")).unwrap();
    radio
        .get_mut(WIFI)
        .unwrap()
        .insert("ActiveAccessPoint".into(), path("/").to_variant());
    for (state, status, button) in [
        (60u32, "Connecting…", "Cancel"),
        (100, "Connected", "Disconnect"),
        (110, "Disconnecting…", ""),
    ] {
        objects
            .get_mut(&path("/radio"))
            .unwrap()
            .get_mut(DEVICE)
            .unwrap()
            .insert("State".into(), state.to_variant());
        let (rows, _) = network(&objects);
        assert_eq!(rows[1].detail, status);
        assert_eq!(rows[1].label, button);
        assert_eq!(rows[1].action.is_some(), state != 110);
    }
}

#[test]
fn inactive_radio_uses_strongest_ap_per_security_and_filters_hidden_ssids() {
    let mut objects = wireless();
    objects
        .get_mut(&path("/radio"))
        .unwrap()
        .get_mut(DEVICE)
        .unwrap()
        .insert("State".into(), 30u32.to_variant());
    let (rows, radios) = network(&objects);
    assert_eq!(rows.len(), 1);
    let choices = &radios[0].choices;
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0].ap.as_str(), "/strong");
    assert_eq!(choices[1].ap.as_str(), "/public");
}

#[test]
fn wifi_off_keeps_only_the_power_control() {
    let mut objects = wireless();
    objects
        .get_mut(&path(ROOT))
        .unwrap()
        .get_mut(NM)
        .unwrap()
        .insert("WirelessEnabled".into(), false.to_variant());
    let (rows, radios) = network(&objects);
    assert!(radios.is_empty());
    assert_eq!(rows.len(), 1);
    assert!(matches!(rows[0].action, Some(Action::Power(_, false))));
}

#[test]
fn active_connection_can_supply_the_ap_while_the_radio_is_connecting() {
    let mut objects = wireless();
    let radio = objects.get_mut(&path("/radio")).unwrap();
    let device = radio.get_mut(DEVICE).unwrap();
    device.insert("State".into(), 50u32.to_variant());
    device.insert("ActiveConnection".into(), path("/connecting").to_variant());
    radio.get_mut(WIFI).unwrap().remove("ActiveAccessPoint");
    objects.entry(path("/connecting")).or_default().insert(
        "org.freedesktop.NetworkManager.Connection.Active".into(),
        props([("SpecificObject", path("/strong").to_variant())]),
    );
    let (rows, radios) = network(&objects);
    assert_eq!(rows[1].title, "Lounge");
    assert_eq!(rows[1].detail, "Connecting… · 90%");
    assert_eq!(rows[1].label, "Cancel");
    assert_eq!(radios[0].choices.len(), 1);
}

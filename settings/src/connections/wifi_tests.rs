use super::*;

#[test]
fn passwords_are_validated_in_bytes_for_the_selected_mode() {
    for (input, valid) in [
        ("1234567", false),
        ("12345678", true),
        ("øøøø", true),
        (&"z".repeat(63), true),
        (&"f".repeat(64), true),
        (&"z".repeat(64), false),
        (&"f".repeat(65), false),
    ] {
        assert_eq!(valid_password(Security::Personal, input), valid);
    }
    assert!(valid_password(Security::Sae, "short"));
    assert!(!valid_password(Security::Sae, ""));
    assert!(!valid_password(Security::Open, "12345678"));
}

#[test]
fn profiles_match_raw_bytes_and_key_management() {
    let ap = |flags: u32| {
        Values::from([
            ("RsnFlags".into(), flags.to_variant()),
            ("Ssid".into(), [0xffu8].to_variant()),
        ])
    };
    let mut profile = Interfaces::from([(
        WIRELESS.into(),
        Values::from([("ssid".into(), [0xffu8].to_variant())]),
    )]);
    assert!(Security::Open.accepts(&profile, &ap(0)));
    profile.insert(
        SECURITY.into(),
        Values::from([("key-mgmt".into(), "sae".to_variant())]),
    );
    for flags in [PSK, EAP, SUITE_B, OWE, OWE_TRANSITION, 0] {
        assert!(!Security::from_ap(&ap(flags)).accepts(&profile, &ap(flags)));
    }
    for flags in [SAE, PSK | SAE] {
        assert!(Security::from_ap(&ap(flags)).accepts(&profile, &ap(flags)));
    }
    profile
        .get_mut(WIRELESS)
        .unwrap()
        .insert("ssid".into(), [0xfeu8].to_variant());
    assert!(!Security::Sae.accepts(&profile, &ap(SAE)));
}

#[test]
#[ignore = "requires tests/wifi.sh and its private NetworkManager fixture"]
fn wifi_dialogs() {
    use crate::desktop::tests::find;
    use std::time::Instant;

    let Ok(log) = std::env::var("A5OS_WIFI_LOG") else {
        return;
    };
    assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(
        std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(),
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()
    );
    let events = || std::fs::read_to_string(&log).unwrap();
    assert_eq!(events(), "ready\n");
    crate::styles();
    let window = adw::Window::builder()
        .default_width(360)
        .default_height(640)
        .build();
    let page = adw::PreferencesPage::new();
    a5os_ui::style_window(&window);
    page.add_css_class("settings-page");
    connections(&page);
    window.set_content(Some(&page));
    window.present();

    fn wait<T>(label: &str, get: impl Fn() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(value) = get() {
                return value;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "Timed out waiting for {label}"
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let join = |name: &str| {
        let row = wait(name, || {
            find(&page, &|r: &adw::ActionRow| {
                r.title() == name && r.is_sensitive()
            })
        });
        row.emit_activate();
    };
    let dialog = |name: &str| {
        wait(name, || {
            window
                .visible_dialog()?
                .downcast::<adw::AlertDialog>()
                .ok()
                .filter(|d| d.heading().as_deref() == Some(name))
        })
    };
    let click = |dialog: &adw::AlertDialog, label: &str| {
        wait(label, || {
            find(dialog, &|b: &gtk::Button| {
                b.is_sensitive() && b.label().as_deref() == Some(label)
            })
        })
        .emit_clicked();
    };
    let password = |d: &adw::AlertDialog| find(d, &|_: &gtk::PasswordEntry| true).unwrap();

    join("Studio");
    let prompt = dialog("Studio");
    let entry = password(&prompt);
    assert!(entry.shows_peek_icon());
    entry.set_text("short");
    assert!(!prompt.is_response_enabled("join"));
    click(&prompt, "Cancel");
    wait("cleared entry", || entry.text().is_empty().then_some(()));
    assert_eq!(events(), "ready\n");

    join("Studio");
    let prompt = dialog("Studio");
    password(&prompt).set_text("fixture1");
    click(&prompt, "Connect");
    let retry = wait("retry", || {
        window
            .visible_dialog()?
            .downcast::<adw::AlertDialog>()
            .ok()
            .filter(|d| d.body().contains("Authentication failed"))
    });
    assert!(password(&retry).text().is_empty());
    assert!(!events().contains("persisted"));
    password(&retry).set_text("fixture2");
    click(&retry, "Try Again");
    let current = wait("connected", || {
        find(&page, &|row: &adw::ActionRow| {
            row.title() == "Studio" && row.subtitle().is_some_and(|s| s.contains("Connected"))
        })
    });
    assert_eq!(events(), "ready\n/studio\n/studio\npersisted\n");

    assert!(!current.is_activatable());
    let scan = find(&page, &|b: &gtk::Button| {
        b.tooltip_text().as_deref() == Some("Scan for Wi-Fi networks")
    })
    .unwrap();
    scan.emit_clicked();
    assert!(!scan.is_sensitive());
    let search = wait("scan results", || {
        find(&page, &|s: &gtk::SearchEntry| {
            s.is_visible() && scan.is_sensitive()
        })
    });
    let row = |name: &str| find(&page, &|r: &adw::ActionRow| r.title() == name).unwrap();
    let secured = |r: &adw::ActionRow| {
        find(r, &|i: &gtk::Image| {
            i.icon_name().as_deref() == Some("network-wireless-encrypted-symbolic")
        })
        .is_some()
    };
    assert!(secured(&row("Campus")));
    assert!(row("Campus").tooltip_text().unwrap().contains("69%"));
    assert!(!secured(&row("Guest")));
    assert_eq!(
        row("The west wing conference room").subtitle().as_deref(),
        Some("WPA2/WPA3 Personal")
    );
    search.set_text("tea");
    assert!(row("Coffee & Tea <Free>").is_visible());
    assert!(!row("Guest").is_visible());
    assert!(current.is_visible());
    search.set_text("missing");
    assert!(
        find(&page, &|l: &gtk::Label| l.text() == "No matching networks"
            && l.is_visible())
        .is_some()
    );
    search.set_text("");
    assert!(row("Guest").is_visible());

    join("Guest");
    let open = dialog("Guest");
    assert!(open.body().contains("open"));
    click(&open, "Connect");
    wait("open activation", || {
        events().contains("/guest").then_some(())
    });
    click(&dialog("Connecting…"), "Cancel");
    wait("canceled", || events().contains("canceled").then_some(()));

    join("Campus");
    wait("saved enterprise", || {
        events().contains("saved").then_some(())
    });
    join("Loft");
    let sae = dialog("Loft");
    password(&sae).set_text("short");
    click(&sae, "Connect");
    let denied = wait("permission error", || {
        window
            .visible_dialog()?
            .downcast::<adw::AlertDialog>()
            .ok()
            .filter(|d| d.body() == DENIED)
    });
    click(&denied, "Close");
    let disconnect = wait("disconnect button", || {
        find(&page, &|b: &gtk::Button| {
            b.is_sensitive() && b.label().as_deref() == Some("Disconnect")
        })
    });
    disconnect.emit_clicked();
    wait("disconnected", || {
        find(&page, &|r: &adw::ActionRow| {
            r.title() == "Campus" && r.is_activatable()
        })
    });
    assert!(events().contains("disconnected"));
    window.close();
}

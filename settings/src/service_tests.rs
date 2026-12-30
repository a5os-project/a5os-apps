use crate::desktop::tests::find;
use adw::prelude::*;
use gtk::{gio, glib};
// Run on the same thread as the other GTK tests. No host service is used.
pub fn service_controls(log: &str) {
    use std::time::{Duration, Instant};
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    assert_eq!(std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(), address);
    let logged = |message: &str| {
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .any(|l| l == message)
    };
    assert!(logged("ready"));
    let window = adw::Window::builder()
        .default_width(680)
        .default_height(720)
        .build();
    let open = |route: &str| {
        let page = crate::section_view(crate::activation::section(route), route);
        window.set_content(Some(&page));
        window.present();
    };
    fn wait<T>(label: &str, mut get: impl FnMut() -> Option<T>) -> T {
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
    let click = |label: &str| {
        wait(label, || {
            find(&window, &|button: &gtk::Button| {
                button.is_sensitive() && button.label().as_deref() == Some(label)
            })
        })
        .emit_clicked();
    };
    let check = |action: &str| wait(action, || logged(action).then_some(()));
    let select = |title: &str, index: u32| {
        wait(title, || {
            find(&window, &|row: &adw::ComboRow| {
                row.is_sensitive() && row.title() == title
            })
        })
        .set_selected(index);
    };
    open("shortcuts");
    let prefs = gio::Settings::new("org.gnome.desktop.wm.keybindings");
    let action = "switch-to-workspace-1";
    let workspace = wait("shortcut", || {
        find(&window, &|row: &adw::ActionRow| {
            row.title() == "Switch to Workspace 1"
        })
    });
    let respond = |label: &str| {
        let dialog = wait("shortcut dialog", || window.visible_dialog());
        wait(label, || {
            find(&dialog, &|button: &gtk::Button| {
                button.label().as_deref() == Some(label)
            })
        })
        .emit_clicked();
        wait("closed shortcut dialog", || {
            window.visible_dialog().is_none().then_some(())
        });
    };
    ActionRowExt::activate(&workspace);
    respond("Disable");
    assert!(prefs.strv(action).is_empty());
    ActionRowExt::activate(&workspace);
    respond("Reset");
    assert_eq!(prefs.value(action), prefs.default_value(action).unwrap());
    open("display");
    select("Arrangement", 2);
    select("Display Scale", 3);
    click("Apply");
    check("ApplyMonitorsConfig 0,0,2.0 0,900,1.0");
    check("MonitorsChanged");
    wait("restored display state", || {
        find(&window, &|row: &adw::ComboRow| {
            row.title() == "Display Scale" && row.selected() == 2
        })
    });
    let device_action = |label: &str| {
        wait(label, || {
            find(&window.visible_dialog()?, &|button: &gtk::Button| {
                button.is_sensitive() && button.label().as_deref() == Some(label)
            })
        })
        .emit_clicked();
    };
    let select_headphones = || {
        open("bluetooth");
        click("Search");
        check("StartDiscovery");
        let headphones = wait("nearby headphones", || {
            find(&window, &|row: &adw::ActionRow| {
                row.title() == "Studio Headphones"
            })
        });
        ActionRowExt::activate(&headphones);
        wait("device details", || window.visible_dialog())
    };
    select_headphones();
    assert!(!logged("Pair 1"));
    device_action("Pair");
    check("Pair 1");
    check("RegisterAgent 1");
    wait("confirmation code", || {
        find(&window, &|label: &gtk::Label| label.text() == "023456")
    });
    // Changing sections must release both the pending request and discovery.
    open("vpn");
    check("CancelPairing 1");
    check("Prompt canceled 1");
    check("UnregisterAgent 1");
    check("StopDiscovery 1");
    wait("dismissed device details", || {
        window.visible_dialog().is_none().then_some(())
    });
    let device = select_headphones();
    let feedback = |message: &str| {
        wait(message, || {
            find(&device, &|label: &gtk::Label| {
                label.text().contains(message)
            })
        })
    };
    feedback("02:00:00:9A:74:EF");
    device_action("Pair");
    check("Pair 2");
    check("Passkey displayed");
    feedback("000345");
    device_action("Cancel Pairing");
    check("CancelPairing 2");
    check("UnregisterAgent 2");
    feedback("Pairing canceled");
    device_action("Try Again");
    check("Pair 3");
    check("Unrelated sender rejected");
    check("Unrelated device rejected");
    check("UnregisterAgent 3");
    feedback("Pairing declined");
    device_action("Try Again");
    check("Pair 4");
    feedback("023456");
    assert!(!logged("Confirmed 4"));
    device_action("Codes Match");
    check("Confirmed 4");
    for (name, invalid, valid) in [("Passkey", "1234567", "001234"), ("PIN", "a b", "aB07")] {
        let input = wait(name, || {
            find(&device, &|entry: &gtk::Entry| {
                entry.placeholder_text().as_deref() == Some(name)
            })
        });
        input.set_text(invalid);
        assert!(
            find(&device, &|button: &gtk::Button| {
                button.label().as_deref() == Some("Submit") && !button.is_sensitive()
            })
            .is_some()
        );
        input.set_text(valid);
        if name == "Passkey" {
            input.emit_activate();
        } else {
            device_action("Submit");
        }
        assert!(input.text().is_empty());
    }
    check("UnregisterAgent 4");
    check("StopDiscovery 4");
    feedback("Headphones · Paired");
    device_action("Connect");
    check("Connect headphones");
    feedback("Headphones · Connected");
    device_action("Disconnect");
    check("Disconnect headphones");
    feedback("Headphones · Paired");
    device.close();
    wait("closed device details", || {
        device.root().is_none().then_some(())
    });
    open("vpn");
    let network_action = |title: &str, label: &str| {
        wait(title, || {
            let row = find(&window, &|row: &adw::ActionRow| row.title() == title)?;
            find(&row, &|button: &gtk::Button| {
                button.is_sensitive() && button.label().as_deref() == Some(label)
            })
        })
        .emit_clicked();
    };
    network_action("Disconnected", "Connect");
    wait("Tailscale address", || {
        find(&window, &|row: &adw::ActionRow| {
            row.subtitle().as_deref() == Some("Studio · 100.70.0.2")
        })
    });
    network_action("Connected", "Disconnect");
    wait("Tailscale disconnected", || {
        find(&window, &|row: &adw::ActionRow| {
            row.title() == "Disconnected"
        })
    });
    network_action("Office", "Connect");
    check("ActivateConnection /profile");
    network_action("Office", "Disconnect");
    check("DeactivateConnection /active");
    let expand_profile = |name: &str| {
        let profile = wait(name, || {
            find(&window, &|row: &adw::ExpanderRow| {
                row.is_sensitive() && row.title() == name
            })
        });
        assert!(find(&profile, &|_: &adw::EntryRow| true).is_none());
        profile.set_expanded(true);
        profile
    };
    expand_profile("Studio Wi-Fi");
    select("Metered Connection", 1);
    check("nmcli connection modify path /wifi connection.metered yes");
    let vpn = expand_profile("Office");
    let ipv4 = |entry: &adw::EntryRow| entry.title() == "Additional IPv4 DNS Servers";
    let dns = find(&vpn, &ipv4).unwrap();
    assert!(dns.is_sensitive());
    dns.set_text("192.0.2.1, 192.0.2.2");
    vpn.set_expanded(false);
    vpn.set_expanded(true);
    assert_eq!(dns.text(), "192.0.2.1, 192.0.2.2");
    assert_eq!(find(&vpn, &ipv4).as_ref(), Some(&dns));
    assert!(find(&vpn, &|entry| ipv4(entry) && entry != &dns).is_none());
    dns.emit_by_name::<()>("apply", &[]);
    check("nmcli connection modify path /profile ipv4.dns 192.0.2.1,192.0.2.2");
    open("region");
    select("Formats", 2);
    assert_eq!(
        gio::Settings::new("org.gnome.system.locale").string("region"),
        "da_DK.UTF-8"
    );
    select("Language", 0);
    check("SetLanguage da_DK.UTF-8");
    open("color");
    click("Set Default");
    check("MakeProfileDefault /p3");
    let toggle = wait("color management", || {
        find(&window, &|row: &adw::SwitchRow| {
            row.is_sensitive() && row.title() == "Color Management"
        })
    });
    toggle.set_active(false);
    check("SetEnabled False");
    let prompt = wait("permission failure", || window.visible_dialog());
    prompt.force_close();
    wait("reloaded color state", || {
        find(&window, &|row: &adw::SwitchRow| {
            row.is_sensitive() && row.is_active() && row.title() == "Color Management"
        })
    });
    open("printers");
    click("Set Default");
    check("lpoptions -d Office");
    click("Cancel");
    let prompt = wait("cancel print job prompt", || window.visible_dialog());
    wait("confirm cancellation", || {
        find(&prompt, &|button: &gtk::Button| {
            button.label().as_deref() == Some("Cancel Job")
        })
    })
    .emit_clicked();
    check("cancel Office-13");
    open("updates");
    let status = |text: &str| {
        wait(text, || {
            find(&window, &|label: &gtk::Label| {
                label.text() == text && label.is_visible()
            })
        })
    };
    status("Software Updates");
    let channel = |index| {
        wait("A5OS channel", || {
            find(&window, &|row: &adw::ComboRow| {
                row.title() == "A5OS Channel"
                    && row.is_sensitive()
                    && row.is_visible()
                    && row.selected() == index
            })
        })
    };
    let automatic = |enabled| {
        wait("automatic installation", || {
            find(&window, &|row: &adw::SwitchRow| {
                row.title() == "Install A5OS Updates Automatically"
                    && row.is_sensitive()
                    && row.is_visible()
                    && row.is_active() == enabled
            })
        })
    };
    channel(2);
    let security = |enabled| {
        wait("security updates", || {
            find(&window, &|row: &adw::SwitchRow| {
                row.title() == "Install Debian Security Updates Automatically"
                    && row.is_sensitive()
                    && row.is_visible()
                    && row.is_active() == enabled
            })
        })
    };
    let unchecked = || {
        find(&window, &|row: &adw::ActionRow| {
            row.title() == "Updates Not Checked" && row.is_visible()
        })
    };
    assert!(unchecked().is_none());
    security(true).set_active(false);
    respond("Cancel");
    security(true);
    assert!(!logged("set testing-legacy security-manual"));
    std::fs::write(std::path::Path::new(log).with_file_name("unchecked"), "").unwrap();
    security(true).set_active(false);
    respond("Apply");
    check("set testing-legacy security-manual");
    security(false);
    // A check that has failed for days is visible without opening anything.
    wait("overdue check", unchecked);
    std::fs::remove_file(std::path::Path::new(log).with_file_name("unchecked")).unwrap();
    security(false).set_active(true);
    respond("Apply");
    check("set testing-legacy security-automatic");
    security(true);
    assert!(unchecked().is_none());
    let migration = find(&window, &|row: &adw::ActionRow| {
        row.title() == "Refresh Subscription" && row.is_visible()
    })
    .unwrap();
    ActionRowExt::activate(&migration);
    respond("Apply");
    check("set testing-legacy testing");
    automatic(false).set_active(true);
    respond("Cancel");
    automatic(false);
    assert!(!logged("set testing automatic"));
    automatic(false).set_active(true);
    respond("Apply");
    check("set testing automatic");
    let review = "Some updates need your review. Select Check for Updates.";
    assert_eq!(automatic(true).subtitle().as_deref(), Some(review));
    channel(2).set_selected(1);
    respond("Apply");
    check("set testing-auto stable");
    channel(1);
    assert_ne!(automatic(false).subtitle().as_deref(), Some(review));
    std::fs::write(std::path::Path::new(log).with_file_name("deny"), "").unwrap();
    channel(1).set_selected(0);
    respond("Apply");
    let denial = wait("authorization denied", || window.visible_dialog());
    denial.force_close();
    wait("closed error", || {
        window.visible_dialog().is_none().then_some(())
    });
    channel(1).set_selected(0);
    respond("Apply");
    channel(0).set_selected(2);
    respond("Cancel");
    channel(0).set_selected(1);
    respond("Apply");
    check("set off stable");
    channel(1);
    assert!(!logged("RefreshCache"));
    click("Check for Updates");
    check("RefreshCache");
    status("A5OS Horizon · Build 3.5");
    let details = find(&window, &|row: &adw::ExpanderRow| {
        row.title() == "Package Details"
    })
    .unwrap();
    assert!(!details.is_expanded());
    assert!(
        find(&window, &|label: &gtk::Label| label
            .text()
            .contains("estimated download")
            && label.text().contains("1 security update")
            && label.text().contains("1 held back"))
        .is_some()
    );
    status("What’s New");
    status("Fixes");
    let installed = wait("installed notes", || {
        find(&window, &|row: &adw::ExpanderRow| {
            row.title() == "What’s New in This Version"
        })
    });
    assert_eq!(installed.subtitle(), "Installed · A5OS Horizon · Build 3.1");
    installed.set_expanded(true);
    assert!(
        find(&installed, &|label: &gtk::Label| label.text()
            == "Installed feature")
        .is_some()
    );
    installed.set_expanded(false);
    details.set_expanded(true);
    let security = find(&window, &|row: &adw::ExpanderRow| {
        row.title() == "libssl3t64"
    })
    .unwrap();
    assert_eq!(
        security.subtitle(),
        "Security update  ·  3.6.1-2 → 3.6.1-2+deb14u1"
    );
    let files = find(&window, &|row: &adw::ExpanderRow| {
        row.title() == "a5os-harbor"
    })
    .unwrap();
    files.set_expanded(true);
    assert!(
        find(&files, &|row: &adw::ActionRow| row.title()
            == "Files & archive manager")
        .is_some()
    );
    click("Install Updates");
    respond("Cancel");
    assert!(!logged("UpdatePackages"));
    let install = || {
        click("Install Updates");
        respond("Install");
    };
    install();
    check("UpdatePackages");
    open("about");
    open("updates");
    status("Downloading packages and metadata…");
    wait("live transaction", || {
        find(&window, &|bar: &gtk::ProgressBar| {
            bar.is_visible() && bar.fraction() == 0.42
        })
    });
    click("Cancel");
    check("Cancel transaction");
    status("Update Cancelled");
    std::fs::write(glib::home_dir().join("no-notes"), "").unwrap();
    click("Check for Updates");
    status("3 Updates Available");
    assert!(
        find(&window, &|row: &adw::ExpanderRow| row.title()
            == "Package Details"
            && row.is_expanded())
        .is_some()
    );
    install();
    status("Authorization was denied. Check again to retry.");
    click("Check for Updates");
    install();
    status("Updates Installed");
    status("Restart Required");
    click("Check for Updates");
    status("You’re Up to Date");
    window.close();
}

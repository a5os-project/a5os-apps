//! GNOME Shell uses both the control-center command and the launch-panel
//! application action. Keep one window and route both to the same section.
use super::SECTIONS;
use adw::prelude::*;
use gtk::{gio, glib};

pub fn route<'a>(panel: &'a str, detail: Option<&'a str>) -> &'a str {
    match (panel, detail) {
        ("system", Some(name @ ("about" | "region"))) => name,
        ("network", Some("vpn")) => "vpn",
        ("display", Some("color")) => "color",
        ("hardware", Some("printers")) => "printers",
        ("wallpaper", _) => "appearance",
        _ => panel,
    }
}

pub fn section(route: &str) -> usize {
    SECTIONS
        .iter()
        .position(|s| s.panel.route(route).is_some())
        .unwrap_or_default()
}

pub fn compatibility(app: &adw::Application) {
    let alias = gio::Application::new(
        Some("org.gnome.Settings"),
        gio::ApplicationFlags::IS_SERVICE,
    );
    alias.connect_activate(glib::clone!(
        #[weak]
        app,
        move |_| app.activate()
    ));
    let launch =
        gio::SimpleAction::new("launch-panel", Some(glib::VariantTy::new("(sav)").unwrap()));
    launch.connect_activate(glib::clone!(
        #[weak]
        app,
        move |_, arg| {
            if let Some((panel, args)) = arg.and_then(|a| a.get::<(String, Vec<glib::Variant>)>()) {
                let detail = args.first().and_then(|v| v.str());
                super::activate(&app, route(&panel, detail));
            }
        }
    ));
    alias.add_action(&launch);
    if let Err(err) = alias.register(gio::Cancellable::NONE) {
        eprintln!("Shell panel activation unavailable: {err}");
    }
    app.set_default();
    app.connect_shutdown(move |_| {
        let _keep_registered = &alias;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_routes() {
        for (panel, detail, name) in [
            ("background", None, "Appearance"),
            ("wallpaper", None, "Appearance"),
            ("updates", None, "Updates"),
            ("system", Some("about"), "About"),
            ("vpn", None, "VPN & Networks"),
            ("network", Some("vpn"), "VPN & Networks"),
            ("display", None, "Displays"),
            ("color", None, "Displays"),
            ("printers", None, "Hardware"),
            ("region", None, "Language & Region"),
            ("tailscale", None, "VPN & Networks"),
            ("bluetooth", None, "Bluetooth"),
            ("wifi", None, "Connections"),
            ("sound", None, "Hardware"),
            ("applications", None, "Default Apps"),
            // Super+K uses the first, GNOME's own menus the second.
            ("shortcuts", None, "Shortcuts"),
            ("keyboard", None, "Keyboard"),
            ("input-sources", None, "Keyboard"),
        ] {
            assert_eq!(SECTIONS[section(route(panel, detail))].panel.name, name);
        }
    }
}

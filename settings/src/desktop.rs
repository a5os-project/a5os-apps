use crate::widgets::*;
use adw::prelude::*;
use gtk::{gio, glib};
mod accent;
mod bindings;
mod dock;
mod shell;
mod shortcuts;
mod tiling;
pub(crate) mod wallpaper;
pub use dock::dock;
pub use shortcuts::shortcuts;

const DAY: &str = "/usr/share/backgrounds/a5os/horizon-day.jpg";
const DUSK: &str = "/usr/share/backgrounds/a5os/horizon-dusk.jpg";

fn choice(prefs: &gio::Settings, key: &'static str, value: &'static str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    prefs
        .bind(key, &button, "active")
        .get_only()
        .mapping(move |v, _| Some((v.str()? == value).to_value()))
        .build();
    prefs.bind_writable(key, &button, "sensitive", false);
    button.connect_clicked(glib::clone!(
        #[strong]
        prefs,
        move |button| {
            if let Err(e) = prefs.set_string(key, value) {
                error(button, "Could not change appearance", &e.to_string());
            }
            button.set_active(prefs.string(key) == value);
        }
    ));
    button
}

fn mode(
    prefs: &gio::Settings,
    title: &str,
    value: &'static str,
    path: &'static str,
) -> gtk::ToggleButton {
    let button = choice(prefs, "color-scheme", value);
    button.add_css_class("style-preview");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 9);
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .height_request(128)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["landscape"])
        .build();
    wallpaper::style_preview(&picture, path);
    // Both styles can use the same picture. Show the window colors independently.
    let preview = gtk::Overlay::new();
    preview.set_child(Some(&picture));
    let window = gtk::Box::builder()
        .css_classes(["sample-window", value])
        .halign(gtk::Align::Start)
        .valign(gtk::Align::End)
        .can_target(false)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let sidebar = gtk::Box::default();
    sidebar.add_css_class("sample-sidebar");
    let selection = gtk::Box::default();
    selection.add_css_class("sample-selection");
    selection.set_valign(gtk::Align::Start);
    sidebar.append(&selection);
    window.append(&sidebar);
    let document = gtk::Box::default();
    document.add_css_class("sample-document");
    document.set_valign(gtk::Align::Start);
    window.append(&document);
    preview.add_overlay(&window);
    content.append(&preview);
    content.append(&gtk::Label::new(Some(title)));
    button.set_child(Some(&content));
    button
}

pub fn appearance(page: &adw::PreferencesPage) {
    let style = group(page, "Style");
    let Some(prefs) = settings(
        &style,
        "org.gnome.desktop.interface",
        &["color-scheme", "accent-color", "enable-animations"],
    ) else {
        return;
    };
    let modes = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    modes.set_homogeneous(true);
    modes.append(&mode(&prefs, "Light", "prefer-light", DAY));
    modes.append(&mode(&prefs, "Dark", "prefer-dark", DUSK));
    style.add(&modes);
    let system = choice(&prefs, "color-scheme", "default");
    system.set_label("System");
    system.set_tooltip_text(Some("Use the system style preference"));
    system.add_css_class("flat");
    style.set_header_suffix(Some(&system));

    accent::controls(&group(page, "Accent Color"), &prefs);
    let desktop = group(page, "Desktop");
    switch(
        &desktop,
        &prefs,
        "enable-animations",
        "Animations",
        "Animate windows and workspace transitions",
    );
    shell::controls(page);
}

pub fn workspaces(page: &adw::PreferencesPage) {
    let layout = group(page, "Workspace Layout");
    let Some(prefs) = settings(
        &layout,
        "org.gnome.mutter",
        &["dynamic-workspaces", "workspaces-only-on-primary"],
    ) else {
        return;
    };
    let dynamic = switch(
        &layout,
        &prefs,
        "dynamic-workspaces",
        "Dynamic Workspaces",
        "Add a new workspace when the last one is in use",
    );
    let wm = settings(
        &layout,
        "org.gnome.desktop.wm.preferences",
        &["num-workspaces"],
    );
    if let Some(wm) = &wm {
        let count = adw::SpinRow::with_range(1., 36., 1.);
        count.set_title("Number of Workspaces");
        wm.bind("num-workspaces", &count, "value").build();
        dynamic
            .bind_property("active", &count, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        layout.add(&count);
    }
    switch(
        &layout,
        &prefs,
        "workspaces-only-on-primary",
        "Primary Display Only",
        "Keep other displays unchanged when switching workspaces",
    );
    tiling::controls(page, &prefs, wm.as_ref());
    let options = group(page, "Window Management");
    if let Some(window) = settings(&options, "org.gnome.mutter", &["center-new-windows"]) {
        switch(
            &options,
            &window,
            "center-new-windows",
            "Center New Windows",
            "Open new windows in the middle of the screen",
        );
    }
    for (schema, title) in [
        ("org.gnome.shell.app-switcher", "App Switcher"),
        (
            "org.gnome.shell.window-switcher",
            "Fallback Window Switcher",
        ),
    ] {
        if let Some(prefs) = settings(&options, schema, &["current-workspace-only"]) {
            switch(
                &options,
                &prefs,
                "current-workspace-only",
                title,
                if schema == "org.gnome.shell.window-switcher" {
                    "Limit the switcher to this workspace when A5OS Window Switcher is off"
                } else {
                    "Only show items on the current workspace"
                },
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn find<T: IsA<gtk::Widget>>(
        root: &impl IsA<gtk::Widget>,
        matches: &impl Fn(&T) -> bool,
    ) -> Option<T> {
        let mut next = root.first_child();
        while let Some(widget) = next {
            if let Some(item) = widget.downcast_ref::<T>()
                && matches(item)
            {
                return Some(item.clone());
            }
            if let Some(found) = find(&widget, matches) {
                return Some(found);
            }
            next = widget.next_sibling();
        }
        None
    }

    #[test]
    #[ignore = "requires tests/session.sh and a private GTK display"]
    fn desktop_bindings() {
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
        a5os_appearance::init();
        let interface = gio::Settings::new("org.gnome.desktop.interface");
        let panel = adw::PreferencesPage::new();
        appearance(&panel);
        let style = |scheme: &str| {
            find(&panel, &|button: &gtk::ToggleButton| {
                find(button, &|sample: &gtk::Box| {
                    sample.has_css_class("sample-window") && sample.has_css_class(scheme)
                })
                .is_some()
            })
            .unwrap()
        };
        let light = style("prefer-light");
        let dark = style("prefer-dark");
        interface.set_string("color-scheme", "prefer-dark").unwrap();
        assert!(dark.is_active() && !light.is_active());
        light.emit_clicked();
        assert_eq!(interface.string("color-scheme"), "prefer-light");
        light.emit_clicked();
        assert!(light.is_active() && !dark.is_active());

        let accent = interface.settings_schema().unwrap().key("accent-color");
        let mut swatches = Vec::new();
        for (color, _, _) in a5os_ui::ACCENTS {
            let button = find(&panel, &|button: &gtk::ToggleButton| {
                button.has_css_class("swatch") && button.has_css_class(color)
            });
            assert_eq!(button.is_some(), accent.range_check(&color.to_variant()));
            if let Some(button) = button {
                swatches.push((color, button));
            }
        }
        for (color, button) in &swatches {
            button.emit_clicked();
            assert_eq!(interface.string("accent-color"), *color);
            for (name, other) in &swatches {
                assert_eq!(other.is_active(), name == color);
            }
        }
        let custom = a5os_appearance::settings().unwrap();
        let picker = find(&panel, &|button: &gtk::ToggleButton| {
            button.has_css_class("custom")
        })
        .unwrap();
        let window = adw::Window::builder().content(&panel).build();
        let edit = || {
            picker.emit_clicked();
            let dialog = window.visible_dialog().unwrap();
            let entry = find(&dialog, &|_: &gtk::Text| true).unwrap();
            (dialog, entry)
        };
        let (dialog, entry) = edit();
        let apply = find(&dialog, &|button: &gtk::Button| {
            button.label().as_deref() == Some("Apply")
        })
        .unwrap();
        entry.set_text("#abcd");
        assert!(!apply.is_sensitive());
        entry.set_text("#f00");
        let hue = find(&dialog, &|_: &gtk::Scale| true).unwrap();
        hue.set_value(120.);
        assert_eq!(entry.text(), "#00FF00");
        entry.set_text("#00A58F");
        let expected = a5os_appearance::parse("#00A58F");
        assert!(apply.is_sensitive());
        apply.emit_clicked();
        assert!(picker.is_active());
        assert_eq!(a5os_appearance::active(&interface, &custom), expected);
        assert!(swatches.iter().all(|(_, button)| !button.is_active()));
        let (dialog, entry) = edit();
        entry.set_text("fff");
        dialog.force_close();
        assert_eq!(a5os_appearance::active(&interface, &custom), expected);
        // Choosing the same GNOME fallback must still turn off the custom fill.
        let fallback = interface.string("accent-color");
        let preset = &swatches
            .iter()
            .find(|(name, _)| *name == fallback)
            .unwrap()
            .1;
        preset.emit_clicked();
        assert!(preset.is_active() && !picker.is_active());
        assert!(a5os_appearance::active(&interface, &custom).is_none());
        custom.reset(a5os_appearance::KEY);
        window.set_content(gtk::Widget::NONE);
        window.destroy();
        interface.reset("accent-color");

        let shell_settings = gio::Settings::new("org.gnome.shell");
        let disabled = "disabled-extensions";
        shell_settings
            .set_strv(disabled, ["example@local", "panel@a5os"])
            .unwrap();
        let bar = find(&panel, &|row: &adw::SwitchRow| row.title() == "Top Bar").unwrap();
        let hide = find(&panel, &|row: &adw::SwitchRow| {
            row.title() == "Auto-hide Top Bar"
        })
        .unwrap();
        assert!(!hide.is_sensitive() && !hide.is_active());
        let menu = find(&panel, &|row: &adw::SwitchRow| {
            row.title() == "Control Center"
        })
        .unwrap();
        assert!(!bar.is_active() && menu.is_active());
        menu.set_active(false);
        bar.set_active(true);
        assert!(hide.is_sensitive());
        hide.set_active(true);
        assert!(gio::Settings::new("org.a5os.panel").boolean("auto-hide"));
        assert_eq!(
            shell_settings.get::<Vec<String>>(disabled),
            ["example@local", "controls@a5os"]
        );
        menu.set_active(true);
        for &(uuid, title, _) in shell::COMPONENTS {
            let row = find(&panel, &|row: &adw::SwitchRow| row.title() == title).unwrap();
            row.set_active(false);
            assert_eq!(
                shell_settings.get::<Vec<String>>(disabled),
                ["example@local", uuid]
            );
            assert_eq!(hide.is_sensitive(), uuid != "panel@a5os");
            shell_settings
                .set_strv(disabled, ["example@local"])
                .unwrap();
            assert!(row.is_active() && hide.is_sensitive() && hide.is_active());
        }
        gio::Settings::new("org.a5os.panel").reset("auto-hide");
        assert!(!hide.is_active());
        shell_settings.reset(disabled);
        assert!(bar.is_active() && menu.is_active());
        assert!(shell_settings.user_value("enabled-extensions").is_none());

        wallpaper::test_picker();
        crate::system::tests::reduce_motion_binding();
        if let Ok(log) = std::env::var("A5OS_SETTINGS_LOG") {
            crate::service_tests::service_controls(&log);
        }
        let page = adw::PreferencesPage::new();
        let fallback = group(&page, "Missing schema");
        assert!(settings(&fallback, "org.a5os.MissingForTest", &["missing"]).is_none());
        dock::test_bindings();
        let wm = gio::Settings::new("org.gnome.mutter");
        wm.set_boolean("dynamic-workspaces", false).unwrap();
        workspaces(&page);
        let count = find(&page, &|row: &adw::SpinRow| {
            row.title() == "Number of Workspaces"
        })
        .unwrap();
        count.set_value(7.);
        assert_eq!(
            gio::Settings::new("org.gnome.desktop.wm.preferences").int("num-workspaces"),
            7
        );
        wm.set_boolean("dynamic-workspaces", true).unwrap();
        assert!(!count.is_visible());

        let terminal = gio::Settings::new("org.a5os.terminal");
        let key = "a5os-quick-terminal";
        terminal.set_strv(key, ["<Super>F11", "F12"]).unwrap();
        shortcuts(&page);
        let gaps = find(&page, &|row: &adw::SwitchRow| row.title() == "Window Gaps").unwrap();
        let size = find(&page, &|row: &adw::SpinRow| {
            row.title() == "Gap Size in Pixels"
        })
        .unwrap();
        let tiles = gio::Settings::new("org.a5os.tiling");
        size.set_value(21.);
        assert_eq!(tiles.int("gap-size"), 21);
        gaps.set_active(false);
        assert!(!tiles.boolean("gaps-enabled") && !size.is_sensitive());
        tiles.set_boolean("gaps-enabled", true).unwrap();
        assert!(size.is_sensitive() && size.value() == 21.);
        let group = find(&page, &|row: &adw::ExpanderRow| {
            row.title() == "Window Tiling"
        })
        .unwrap();
        group.set_expanded(true);
        tiling::tests::check_controls(&page, &tiles, &page);
        let width = find(&group, &|row: &adw::ActionRow| {
            row.title() == "Decrease Width"
        })
        .unwrap();
        let has_cap = |row: &adw::ActionRow, key: &str| {
            find(row, &|label: &gtk::Label| {
                label.has_css_class("shortcut-key") && label.label() == key
            })
            .is_some()
        };
        assert!(has_cap(&width, "Super") && !has_cap(&width, "0x14"));
        tiles.set_strv("a5os-narrower", ["<Super>F8"]).unwrap();
        assert!(has_cap(&width, "F8"));
        let search = find(&page, &|entry: &gtk::SearchEntry| {
            entry.placeholder_text().as_deref() == Some("Find an action or key combination")
        })
        .unwrap();
        group.set_expanded(false);
        search.set_text(" tiling  F8 ");
        assert!(group.is_expanded() && width.get_visible());
        tiles.set_strv("a5os-narrower", ["<Super>F7"]).unwrap();
        assert!(!width.get_visible() && !has_cap(&width, "F8"));
        assert!(has_cap(&width, "F7"));
        search.set_text("unknown shortcut");
        assert!(!group.get_visible() && !width.get_visible());
        search.set_text("");
        assert!(!group.is_expanded() && group.get_visible());
        group.set_expanded(true);
        search.set_text("Lock Screen");
        assert!(!group.get_visible());
        search.set_text("");
        assert!(group.is_expanded() && width.get_visible());
        let chromium = find(&page, &|row: &adw::ActionRow| {
            row.title() == "Open Chromium"
        })
        .unwrap();
        search.set_text("Shift + Super + Enter");
        assert!(chromium.get_visible() && has_cap(&chromium, "Enter") && has_cap(&chromium, "B"));
        let actions = gio::Settings::new("org.a5os.shortcuts");
        actions
            .set_strv("a5os-browser", Vec::<&str>::new())
            .unwrap();
        assert!(!chromium.get_visible());
        search.set_text("disabled chromium");
        assert!(chromium.get_visible() && !has_cap(&chromium, "Enter"));
        actions.reset("a5os-browser");
        assert!(!chromium.get_visible());

        let quick = find(&page, &|row: &adw::ActionRow| {
            row.title().contains("Ghostty")
        })
        .unwrap();
        search.set_text("terminal");
        assert!(quick.get_visible() && !chromium.get_visible());
        search.set_text("browser");
        assert!(!quick.get_visible() && chromium.get_visible());
        search.set_text("F12");
        assert!(quick.get_visible() && has_cap(&quick, "F12"));
        search.set_text("super+f11");
        assert!(quick.get_visible());
        let quick = find(&quick, &|_: &gtk::Switch| true).unwrap();
        quick.set_active(false);
        assert_eq!(terminal.get::<Vec<String>>(key), ["<Super>F11"]);
        quick.set_active(true);
        assert_eq!(terminal.get::<Vec<String>>(key), ["<Super>F11", "F12"]);
    }
}

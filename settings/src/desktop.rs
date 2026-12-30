use crate::widgets::*;
use adw::prelude::*;
use gtk::{gio, glib};
mod bindings;
mod shell;
mod shortcuts;
pub(crate) mod wallpaper;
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
    content.append(&picture);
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

    let colors = group(page, "Accent Color");
    let swatches = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(2)
        .css_classes(["swatches"])
        .build();
    // Wrap into two equal rows when ten swatches no longer fit.
    for five in a5os_ui::ACCENTS.chunks(5) {
        let strip = gtk::Box::builder().homogeneous(true).spacing(6).build();
        for &(color, _, _) in five {
            let button = choice(&prefs, "accent-color", color);
            button.add_css_class("swatch");
            button.add_css_class(color);
            button.set_halign(gtk::Align::Center);
            button.set_icon_name("object-select-symbolic");
            let mut label = color.to_owned();
            label[..1].make_ascii_uppercase();
            button.set_tooltip_text(Some(&label));
            button.update_property(&[gtk::accessible::Property::Label(&label)]);
            strip.append(&button);
        }
        swatches.append(&strip);
    }
    colors.add(&swatches);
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

const DOCK_SCHEMA: &str = "org.a5os.dock";
const EDGES: [&str; 4] = ["LEFT", "RIGHT", "TOP", "BOTTOM"];

pub fn dock(page: &adw::PreferencesPage) {
    let layout = group(page, "A5OS Dock");
    layout.set_description(Some(
        "Drag apps from Lumen to pin them. Scroll over an app to switch windows or drop files on it to open them.",
    ));
    let Some(prefs) = settings(
        &layout,
        DOCK_SCHEMA,
        &[
            "dock-position",
            "dash-max-icon-size",
            "background-opacity",
            "show-icons-notifications-counter",
            "dock-fixed",
            "autohide",
            "intellihide",
        ],
    ) else {
        return;
    };
    let edge = adw::ComboRow::builder()
        .title("Position on Screen")
        .model(&gtk::StringList::new(&["Left", "Right", "Top", "Bottom"]))
        .build();
    prefs
        .bind("dock-position", &edge, "selected")
        .mapping(|v, _| Some((EDGES.iter().position(|&s| Some(s) == v.str())? as u32).to_value()))
        .set_mapping(|v, _| Some(EDGES.get(v.get::<u32>().ok()? as usize)?.to_variant()))
        .build();
    layout.add(&edge);
    let size = adw::SpinRow::with_range(16., 44., 1.);
    size.set_title("Maximum Icon Size (px)");
    prefs.bind("dash-max-icon-size", &size, "value").build();
    layout.add(&size);
    let opacity = adw::SpinRow::with_range(0., 100., 1.);
    opacity.set_title("Background Opacity (%)");
    prefs
        .bind("background-opacity", &opacity, "value")
        .mapping(|v, _| Some((v.get::<f64>()? * 100.).round().to_value()))
        .set_mapping(|v, _| Some((v.get::<f64>().ok()? / 100.).to_variant()))
        .build();
    layout.add(&opacity);
    switch(
        &layout,
        &prefs,
        "show-icons-notifications-counter",
        "Notification Badges",
        "Show counts on app icons unless Do Not Disturb is on",
    );

    let behavior = group(page, "Visibility");
    let visibility = adw::ComboRow::builder()
        .title("Hide Dock")
        .model(&gtk::StringList::new(&["Never", "Smart", "Always"]))
        .build();
    let sync = |prefs: &gio::Settings, row: &adw::ComboRow| {
        let mode = hiding(prefs);
        row.set_selected(mode);
        row.set_subtitle(match mode {
            0 => "Keep the dock visible",
            1 if !prefs.boolean("autohide") => "Move overlapping windows to reveal the dock",
            1 => "Hide when windows overlap. Point at the screen edge to reveal.",
            _ => "Point at the screen edge to reveal the dock",
        });
    };
    sync(&prefs, &visibility);
    visibility.set_sensitive(
        ["dock-fixed", "autohide", "intellihide"]
            .iter()
            .all(|key| prefs.is_writable(key)),
    );
    prefs.connect_changed(
        None,
        glib::clone!(
            #[weak]
            visibility,
            move |prefs, _| sync(prefs, &visibility)
        ),
    );
    visibility.connect_selected_notify(move |row| {
        let mode = row.selected();
        if mode == hiding(&prefs) {
            return;
        }
        // Use a separate delayed writer so the live bindings above remain immediate.
        let writer = gio::Settings::new(DOCK_SCHEMA);
        writer.delay();
        let result = writer.set_boolean("dock-fixed", mode == 0).and_then(|_| {
            if mode != 0 {
                writer.set_boolean("autohide", true)?;
                writer.set_boolean("intellihide", mode == 1)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            writer.revert();
            sync(&prefs, row);
            error(row, "Could not change visibility", &e.to_string());
        } else {
            writer.apply();
        }
    });
    behavior.add(&visibility);
}

fn hiding(prefs: &gio::Settings) -> u32 {
    if prefs.boolean("dock-fixed") {
        0
    } else if prefs.boolean("intellihide") {
        1
    } else if prefs.boolean("autohide") {
        2
    } else {
        0
    }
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
    if let Some(wm) = settings(
        &layout,
        "org.gnome.desktop.wm.preferences",
        &["num-workspaces"],
    ) {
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
    if let Some(schema) = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup("org.a5os.tiling", true))
    {
        let tiling = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
        let tiles = group(page, "Window Tiling");
        let enabled = switch(
            &tiles,
            &tiling,
            "gaps-enabled",
            "Window Gaps",
            "Leave space between tiled windows",
        );
        let gap = adw::SpinRow::with_range(0., 48., 1.);
        gap.set_title("Gap Size in Pixels");
        tiling.bind("gap-size", &gap, "value").build();
        enabled
            .bind_property("active", &gap, "sensitive")
            .sync_create()
            .build();
        tiles.add(&gap);
    }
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
        a5os_ui::init();
        let interface = gio::Settings::new("org.gnome.desktop.interface");
        let light = choice(&interface, "color-scheme", "prefer-light");
        interface.set_string("color-scheme", "prefer-dark").unwrap();
        assert!(!light.is_active());
        light.emit_clicked();
        assert_eq!(interface.string("color-scheme"), "prefer-light");
        light.emit_clicked();
        assert!(light.is_active());

        let shell_settings = gio::Settings::new("org.gnome.shell");
        let disabled = "disabled-extensions";
        shell_settings
            .set_strv(disabled, ["example@local", "panel@a5os"])
            .unwrap();
        let panel = adw::PreferencesPage::new();
        shell::controls(&panel);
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
        let prefs = gio::Settings::new(DOCK_SCHEMA);
        prefs.set_string("dock-position", "TOP").unwrap();
        prefs.set_int("dash-max-icon-size", 56).unwrap();
        prefs.set_double("background-opacity", 0.815).unwrap();
        dock(&page);
        let edge = find(&page, &|row: &adw::ComboRow| {
            row.title() == "Position on Screen"
        })
        .unwrap();
        assert_eq!(edge.selected(), 2);
        let badges = find(&page, &|row: &adw::SwitchRow| {
            row.title() == "Notification Badges"
        })
        .unwrap();
        let key = "show-icons-notifications-counter";
        prefs.set_boolean(key, false).unwrap();
        assert!(!badges.is_active());
        badges.set_active(true);
        assert!(prefs.boolean(key));
        // Displaying effective values must not clamp or round an existing preference on disk.
        assert_eq!(prefs.int("dash-max-icon-size"), 56);
        assert_eq!(prefs.double("background-opacity"), 0.815);
        for (i, position) in EDGES.iter().enumerate() {
            edge.set_selected(i as u32);
            assert_eq!(prefs.string("dock-position"), *position);
        }
        prefs.set_string("dock-position", "RIGHT").unwrap();
        assert_eq!(edge.selected(), 1);
        let visibility = find(&page, &|row: &adw::ComboRow| row.title() == "Hide Dock").unwrap();
        for index in [0, 2, 1] {
            visibility.set_selected(index);
            assert_eq!(hiding(&prefs), index);
        }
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
        let width = find(&group, &|row: &adw::ActionRow| {
            row.title() == "Decrease Width"
        })
        .unwrap();
        assert!(!width.subtitle().unwrap().contains("0x14"));
        tiles.set_strv("a5os-narrower", ["<Super>F8"]).unwrap();
        assert!(width.subtitle().unwrap().contains("F8"));
        let search = find(&page, &|entry: &gtk::SearchEntry| {
            entry.placeholder_text().as_deref() == Some("Find an action or key combination")
        })
        .unwrap();
        group.set_expanded(false);
        search.set_text(" tiling  F8 ");
        assert!(group.is_expanded() && width.get_visible());
        search.set_text("unknown shortcut");
        assert!(!group.get_visible() && !width.get_visible());
        search.set_text("");
        assert!(!group.is_expanded() && group.get_visible());
        group.set_expanded(true);
        search.set_text("Lock Screen");
        assert!(!group.get_visible());
        search.set_text("");
        assert!(group.is_expanded() && width.get_visible());
        let quick = find(&page, &|row: &adw::SwitchRow| row.title().contains("F12")).unwrap();
        quick.set_active(false);
        assert_eq!(terminal.get::<Vec<String>>(key), ["<Super>F11"]);
        quick.set_active(true);
        assert_eq!(terminal.get::<Vec<String>>(key), ["<Super>F11", "F12"]);
    }
}

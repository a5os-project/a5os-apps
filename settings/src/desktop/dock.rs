use crate::widgets::{error, group, settings, switch};
use adw::prelude::*;
use gtk::{gio, glib};

const DOCK_SCHEMA: &str = "org.a5os.dock";
const EDGES: [&str; 4] = ["LEFT", "RIGHT", "TOP", "BOTTOM"];
const BASE: &[&str] = &[
    "dock-position",
    "dash-max-icon-size",
    "background-opacity",
    "show-icons-notifications-counter",
    "dock-fixed",
    "autohide",
    "intellihide",
];
const EXTRA: &[&str] = &[
    "hide-delay",
    "animation-time",
    "show-icons-emblems",
    "application-counter-overrides-notifications",
    "dance-urgent-applications",
];

pub fn dock(page: &adw::PreferencesPage) {
    let layout = group(page, "Layout");
    let Some(prefs) = settings(&layout, DOCK_SCHEMA, BASE) else {
        return;
    };
    let schema = prefs.settings_schema().unwrap();
    layout.set_header_suffix(Some(&reset_button()));
    layout.add(&preview(&prefs));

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
    size.set_subtitle("Icons shrink when space is limited");
    layout.add(&size);
    let opacity = adw::SpinRow::with_range(0., 100., 1.);
    opacity.set_title("Background Opacity (%)");
    scaled_value(&prefs, "background-opacity", &opacity, 100.);
    layout.add(&opacity);

    visibility(page, &prefs, &schema);
    indicators(page, &prefs, &schema);

    let tips = group(page, "Using the Dock");
    tips.set_description(Some(
        "Drag apps from Lumen to pin them. Scroll over an app to switch windows or drop files on it to open them.",
    ));
}

fn visibility(page: &adw::PreferencesPage, prefs: &gio::Settings, schema: &gio::SettingsSchema) {
    let behavior = group(page, "Visibility");
    let visibility = visibility_row(prefs);
    behavior.add(&visibility);
    let reveal = switch(
        &behavior,
        prefs,
        "autohide",
        "Reveal at Screen Edge",
        "When off, move overlapping windows to reveal the dock",
    );
    visibility
        .bind_property("selected", &reveal, "visible")
        .transform_to(|_, mode: u32| Some(mode == 1))
        .sync_create()
        .build();

    // Shell limits the delay to two seconds and the slide to one second.
    for (key, title, max) in [
        ("hide-delay", "Hide Delay (ms)", 2000.),
        ("animation-time", "Slide Duration (ms)", 1000.),
    ] {
        if schema.has_key(key) {
            let time = adw::SpinRow::with_range(0., max, 50.);
            time.set_title(title);
            if key == "animation-time" {
                time.set_subtitle("Set to 0 for no animation");
            }
            scaled_value(prefs, key, &time, 1000.);
            visibility
                .bind_property("selected", &time, "visible")
                .transform_to(|_, mode: u32| Some(mode != 0))
                .sync_create()
                .build();
            behavior.add(&time);
        }
    }
}

fn indicators(page: &adw::PreferencesPage, prefs: &gio::Settings, schema: &gio::SettingsSchema) {
    let indicators = group(page, "App Indicators");
    indicators.set_description(Some(
        "Do Not Disturb hides badges and stops icons from pulsing.",
    ));
    let emblems = "show-icons-emblems";
    let has_emblems = schema.has_key(emblems);
    let counts = "show-icons-notifications-counter";
    let prefer = "application-counter-overrides-notifications";
    if has_emblems {
        switch(
            &indicators,
            prefs,
            emblems,
            "Progress and Badges",
            "Allow apps to show progress bars and counts",
        );
    }
    let badges = switch(
        &indicators,
        prefs,
        counts,
        "Notification Badges",
        "Show counts from apps and notifications",
    );
    if has_emblems {
        prefs
            .bind(emblems, &badges, "visible")
            .get_only()
            .no_sensitivity()
            .build();
    }
    if schema.has_key(prefer) {
        let row = switch(
            &indicators,
            prefs,
            prefer,
            "Prefer App Counts",
            "When an app reports a count, skip adding its notifications",
        );
        let sync = move |prefs: &gio::Settings, row: &adw::SwitchRow| {
            row.set_visible(prefs.boolean(counts) && (!has_emblems || prefs.boolean(emblems)));
        };
        sync(prefs, &row);
        prefs.connect_changed(
            None,
            glib::clone!(
                #[weak]
                row,
                move |prefs, _| sync(prefs, &row)
            ),
        );
    }
    if schema.has_key("dance-urgent-applications") {
        switch(
            &indicators,
            prefs,
            "dance-urgent-applications",
            "Pulse App Icons",
            "Animate icons when apps need your attention",
        );
    }
}

fn reset_button() -> gtk::Button {
    let reset = gtk::Button::builder()
        .label("Reset Dock…")
        .css_classes(["flat"])
        .build();
    reset.connect_clicked(|button| {
        let dialog = adw::AlertDialog::new(
            Some("Reset Dock Settings?"),
            Some("Restore the default layout, visibility and app indicators. Pinned apps will stay in place."),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("reset", "Reset")]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
        dialog.connect_response(Some("reset"), |_, _| reset_dock());
        dialog.present(Some(button));
    });
    reset
}

fn reset_dock() {
    // Limit the reset to controls on this page, including on older installations.
    let writer = gio::Settings::new(DOCK_SCHEMA);
    let schema = writer.settings_schema().unwrap();
    writer.delay();
    for &key in BASE.iter().chain(EXTRA) {
        if schema.has_key(key) && writer.is_writable(key) {
            writer.reset(key);
        }
    }
    writer.apply();
}

fn scaled_value(prefs: &gio::Settings, key: &str, row: &adw::SpinRow, scale: f64) {
    prefs
        .bind(key, row, "value")
        .mapping(move |v, _| Some((v.get::<f64>()? * scale).round().to_value()))
        .set_mapping(move |v, _| Some((v.get::<f64>().ok()? / scale).to_variant()))
        .build();
}

fn visibility_row(prefs: &gio::Settings) -> adw::ComboRow {
    let visibility = adw::ComboRow::builder()
        .title("Hide Dock")
        .model(&gtk::StringList::new(&["Never", "Smart", "Always"]))
        .build();
    let sync = |prefs: &gio::Settings, row: &adw::ComboRow| {
        let mode = hiding(prefs);
        row.set_selected(mode);
        row.set_subtitle(match mode {
            0 => "Keep the dock visible",
            1 => "Hide on window overlap",
            _ => "Point at the edge to reveal",
        });
    };
    sync(prefs, &visibility);
    let writable = |prefs: &gio::Settings, row: &adw::ComboRow| {
        row.set_sensitive(
            ["dock-fixed", "autohide", "intellihide"]
                .iter()
                .all(|key| prefs.is_writable(key)),
        );
    };
    writable(prefs, &visibility);
    prefs.connect_writable_changed(
        None,
        glib::clone!(
            #[weak]
            visibility,
            move |prefs, _| writable(prefs, &visibility)
        ),
    );
    prefs.connect_changed(
        None,
        glib::clone!(
            #[weak]
            visibility,
            move |prefs, _| sync(prefs, &visibility)
        ),
    );
    let prefs = prefs.clone();
    visibility.connect_selected_notify(move |row| {
        let mode = row.selected();
        if mode == hiding(&prefs) {
            return;
        }
        // Use a separate delayed writer so the live bindings above remain immediate.
        let writer = gio::Settings::new(DOCK_SCHEMA);
        writer.delay();
        let result = writer.set_boolean("dock-fixed", mode == 0).and_then(|_| {
            // Only Always requires edge reveal. Keep Smart’s setting through Never.
            if mode == 2 {
                writer.set_boolean("autohide", true)?;
            }
            if mode != 0 {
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
    visibility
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

// A sample rail stays visible even when the real dock is hidden.
fn preview(prefs: &gio::Settings) -> gtk::Overlay {
    use gtk::Align::{Center, End, Start};
    use gtk::Orientation::{Horizontal, Vertical};

    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .build();
    let dark = adw::StyleManager::default().is_dark();
    super::wallpaper::style_preview(&picture, if dark { super::DUSK } else { super::DAY });
    let screen = gtk::Overlay::builder()
        .margin_top(12)
        .height_request(144)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["landscape"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    screen.set_direction(gtk::TextDirection::Ltr);
    screen.add_overlay(&picture);

    let glass = gtk::Frame::builder().css_classes(["osd"]).build();
    prefs
        .bind("background-opacity", &glass, "opacity")
        .get_only()
        .mapping(|v, _| Some(v.get::<f64>()?.clamp(0., 1.).to_value()))
        .build();
    let rail = gtk::Overlay::builder()
        .child(&glass)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    let icons = gtk::Box::builder()
        .spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    for id in [
        "org.a5os.Editor",
        "org.a5os.Calculator",
        "org.a5os.Player",
        "org.a5os.Settings",
    ] {
        let image = gtk::Image::from_icon_name(id);
        prefs
            .bind("dash-max-icon-size", &image, "pixel-size")
            .get_only()
            .mapping(|v, _| Some((v.get::<i32>()?.clamp(16, 44) / 2).to_value()))
            .build();
        icons.append(&image);
    }
    rail.add_overlay(&icons);
    rail.set_measure_overlay(&icons, true);
    screen.add_overlay(&rail);
    let place = |prefs: &gio::Settings, rail: &gtk::Overlay, icons: &gtk::Box| {
        let (x, y, orientation) = match prefs.string("dock-position").as_str() {
            "LEFT" => (Start, Center, Vertical),
            "RIGHT" => (End, Center, Vertical),
            "TOP" => (Center, Start, Horizontal),
            _ => (Center, End, Horizontal),
        };
        icons.set_orientation(orientation);
        rail.set_halign(x);
        rail.set_valign(y);
    };
    place(prefs, &rail, &icons);
    prefs.connect_changed(
        Some("dock-position"),
        glib::clone!(
            #[weak]
            rail,
            #[weak]
            icons,
            move |prefs, _| place(prefs, &rail, &icons)
        ),
    );
    screen
}

#[cfg(test)]
pub(super) fn test_bindings() {
    use super::tests::find;
    let page = adw::PreferencesPage::new();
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
    let toggle = |title: &str| find(&page, &|row: &adw::SwitchRow| row.title() == title).unwrap();
    let spin = |title: &str| find(&page, &|row: &adw::SpinRow| row.title() == title).unwrap();
    let icon = find(&page, &|image: &gtk::Image| {
        image.icon_name().as_deref() == Some("org.a5os.Editor")
    })
    .unwrap();
    assert_eq!(icon.pixel_size(), 22);
    spin("Maximum Icon Size (px)").set_value(32.);
    assert_eq!(prefs.int("dash-max-icon-size"), 32);
    assert_eq!(icon.pixel_size(), 16);
    spin("Background Opacity (%)").set_value(65.);
    assert_eq!(prefs.double("background-opacity"), 0.65);

    let reveal = toggle("Reveal at Screen Edge");
    let delay = spin("Hide Delay (ms)");
    let slide = spin("Slide Duration (ms)");
    assert!(reveal.get_visible() && reveal.is_active());
    reveal.set_active(false);
    assert!(!prefs.boolean("autohide"));
    assert_eq!(visibility.selected(), 1);
    delay.set_value(750.);
    slide.set_value(0.);
    assert_eq!(prefs.double("hide-delay"), 0.75);
    assert_eq!(prefs.double("animation-time"), 0.);
    prefs.set_boolean("dock-fixed", true).unwrap();
    assert_eq!(visibility.selected(), 0);
    assert!(!reveal.get_visible() && !delay.get_visible() && !slide.get_visible());
    visibility.set_selected(1);
    assert!(reveal.get_visible() && !reveal.is_active());
    visibility.set_selected(2);
    assert!(prefs.boolean("autohide") && !reveal.get_visible() && delay.get_visible());
    assert_eq!(delay.value(), 750.);
    prefs.set_double("animation-time", 1.5).unwrap();
    assert_eq!(slide.value(), 1000.);
    assert_eq!(prefs.double("animation-time"), 1.5);
    prefs.set_double("hide-delay", 0.6504).unwrap();
    assert_eq!(delay.value(), 650.);
    assert_eq!(prefs.double("hide-delay"), 0.6504);

    let emblems = toggle("Progress and Badges");
    let prefer = toggle("Prefer App Counts");
    let pulse = toggle("Pulse App Icons");
    prefer.set_active(false);
    assert!(!prefs.boolean("application-counter-overrides-notifications"));
    emblems.set_active(false);
    assert!(!prefs.boolean("show-icons-emblems"));
    assert!(!badges.get_visible() && !prefer.get_visible() && pulse.get_visible());
    assert!(prefs.boolean(key));
    prefs.set_boolean("show-icons-emblems", true).unwrap();
    assert!(badges.get_visible() && prefer.get_visible() && !prefer.is_active());
    badges.set_active(false);
    assert!(!prefer.get_visible());
    pulse.set_active(false);
    assert!(!prefs.boolean("dance-urgent-applications"));

    reset_dock();
    for &key in BASE.iter().chain(EXTRA) {
        assert!(prefs.user_value(key).is_none());
    }
    assert_eq!(visibility.selected(), 1);
    assert!(reveal.is_active() && pulse.is_active() && badges.is_active());
    assert_eq!(delay.value(), 200.);
}

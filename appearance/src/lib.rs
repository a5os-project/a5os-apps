//! Apply a custom accent over Horizon's palette in the desktop applications.
//! GNOME still owns the named color used by Shell and third-party apps.
use adw::prelude::*;
use gtk::{gdk, gio, glib};

pub mod motion;

pub const KEY: &str = "custom-accent";

pub fn settings() -> Option<gio::Settings> {
    const ID: &str = "org.a5os.appearance";
    let schema = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(ID, true))
        .or_else(|| {
            if !cfg!(debug_assertions) {
                return None;
            }
            gio::SettingsSchemaSource::from_directory(env!("OUT_DIR"), None, false)
                .ok()?
                .lookup(ID, false)
        })?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

pub fn parse(input: &str) -> Option<gdk::RGBA> {
    let digits = input.strip_prefix('#').unwrap_or(input);
    if !matches!(digits.len(), 3 | 6) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    gdk::RGBA::parse(format!("#{digits}")).ok()
}

pub fn hex(rgb: gdk::RGBA) -> String {
    let [r, g, b] = [rgb.red(), rgb.green(), rgb.blue()].map(|v| (v * 255.).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn active(prefs: &gio::Settings, custom: &gio::Settings) -> Option<gdk::RGBA> {
    let (fallback, value) = custom.get::<(String, String)>(KEY);
    (prefs.string("accent-color") == fallback).then(|| parse(&value))?
}

fn luminance(rgb: gdk::RGBA) -> f32 {
    let [r, g, b] = [rgb.red(), rgb.green(), rgb.blue()].map(|c| {
        if c < 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn ink(rgb: gdk::RGBA) -> &'static str {
    if luminance(rgb) > 0.179 {
        "#000000"
    } else {
        "#ffffff"
    }
}

// Keep the exact fill and adjust just the text and focus colors for contrast.
pub fn readable(rgb: gdk::RGBA, dark: bool) -> gdk::RGBA {
    let toward = if dark { 1. } else { 0. };
    for step in 0..=32 {
        let mix = |v| v + (toward - v) * step as f32 / 32.;
        let shade = gdk::RGBA::new(mix(rgb.red()), mix(rgb.green()), mix(rgb.blue()), 1.);
        let l = luminance(shade);
        if (dark && l >= 0.27) || (!dark && l <= 0.15) {
            return shade;
        }
    }
    unreachable!()
}

pub fn stylesheet(color: gdk::RGBA, style: &adw::StyleManager) -> String {
    let fill = hex(color);
    let text = hex(readable(color, style.is_dark()));
    let ink = ink(color);
    if style.is_high_contrast() {
        // Only the swatch itself should override the accessibility theme.
        return format!("window.a5os {{ --custom-swatch: {fill}; --custom-ink: {ink}; }}");
    }
    format!(
        "window.a5os {{
        --accent-bg-color: {fill}; --accent-fg-color: {ink}; --accent-color: {text};
        --a5os-tint: {fill}; --a5os-focus: {text}; --a5os-sunset: {text};
    }}
    window.a5os button.a5os-primary,
    window.a5os dialog.alert .response-area button.suggested-action {{
        --accent-fg-color: {ink};
    }}"
    )
}

pub fn init() {
    a5os_ui::init();
    thread_local! {
        static ACCENT: () = install();
    }
    ACCENT.with(|_| ());
}

/// The same F9 action opens a collapsed sidebar and focuses the current row
/// on a wide layout. The selected item stays put across size changes.
pub fn sidebar_button(
    window: &adw::ApplicationWindow,
    split: &adw::OverlaySplitView,
    list: &gtk::ListBox,
    tip: &str,
) -> gtk::Button {
    let button = a5os_ui::button("sidebar-show-symbolic", tip);
    button.set_action_name(Some("win.sidebar"));
    split
        .bind_property("collapsed", &button, "visible")
        .sync_create()
        .build();
    let action = gio::SimpleAction::new("sidebar", None);
    action.connect_activate(glib::clone!(
        #[weak]
        split,
        #[weak]
        list,
        move |_, _| {
            if split.is_collapsed() {
                split.set_show_sidebar(!split.shows_sidebar());
            }
            if split.shows_sidebar()
                && let Some(row) = list.selected_row()
            {
                row.grab_focus();
            }
        }
    ));
    window.add_action(&action);
    window
        .application()
        .unwrap()
        .set_accels_for_action("win.sidebar", &["F9"]);
    split.connect_collapsed_notify(glib::clone!(
        #[weak]
        list,
        move |split| {
            if !split.is_collapsed()
                && let Some(row) = list.selected_row()
            {
                row.grab_focus();
            }
        }
    ));
    button
}

fn install() {
    let Some(custom) = settings() else { return };
    let prefs = gio::Settings::new("org.gnome.desktop.interface");
    let display = gdk::Display::default().unwrap();
    let style = adw::StyleManager::for_display(&display);
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let sync = move |prefs: &gio::Settings, custom: &gio::Settings, style: &adw::StyleManager| {
        let css = active(prefs, custom)
            .map(|color| stylesheet(color, style))
            .unwrap_or_default();
        provider.load_from_string(&css);
    };
    sync(&prefs, &custom, &style);
    prefs.connect_changed(
        Some("accent-color"),
        glib::clone!(
            #[weak]
            style,
            #[weak]
            custom,
            #[strong]
            sync,
            move |prefs, _| sync(prefs, &custom, &style)
        ),
    );
    custom.connect_changed(
        Some(KEY),
        glib::clone!(
            #[weak]
            style,
            #[weak]
            prefs,
            #[strong]
            sync,
            move |custom, _| sync(&prefs, custom, &style)
        ),
    );
    let update = move |style: &adw::StyleManager| sync(&prefs, &custom, style);
    style.connect_dark_notify(update.clone());
    style.connect_high_contrast_notify(update);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_opaque_hex_colors_are_accepted() {
        assert_eq!(hex(parse("0af").unwrap()), "#00AAFF");
        assert_eq!(hex(parse("#f052ca").unwrap()), "#F052CA");
        for bad in ["", "#", "#00ffaa88", "red", "01234;", "１２"] {
            assert!(parse(bad).is_none());
        }
    }

    #[test]
    fn contrast_for_bright_dark_and_middle_colors() {
        for value in ["000", "fff", "ff0", "0099ff", "777", "00ff60", "321234"] {
            let color = parse(value).unwrap();
            let l = luminance(color);
            let contrast = if ink(color) == "#ffffff" {
                1.05 / (l + 0.05)
            } else {
                (l + 0.05) / 0.05
            };
            assert!(contrast >= 4.5);
            assert!(luminance(readable(color, true)) >= 0.27);
            assert!(luminance(readable(color, false)) <= 0.15);
        }
    }
}

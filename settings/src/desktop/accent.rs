mod editor;
use crate::widgets::error;
use a5os_appearance::{KEY, active, hex, parse};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::rc::Rc;

struct Palette {
    desktop: gio::Settings,
    custom: Option<gio::Settings>,
    presets: Vec<(&'static str, gtk::ToggleButton)>,
    picker: gtk::ToggleButton,
}

pub(super) fn controls(group: &adw::PreferencesGroup, prefs: &gio::Settings) {
    let swatches = adw::WrapBox::builder()
        .align(0.5)
        .child_spacing(20)
        .line_spacing(12)
        .margin_top(5)
        .margin_bottom(5)
        .build();
    let button = |label: &str| {
        let button = gtk::ToggleButton::new();
        button.add_css_class("swatch");
        button.set_icon_name("object-select-symbolic");
        button.set_tooltip_text(Some(label));
        button.update_property(&[gtk::accessible::Property::Label(label)]);
        prefs.bind_writable("accent-color", &button, "sensitive", false);
        swatches.append(&button);
        button
    };
    // Palettes vary across GNOME versions. Never offer an unsupported enum value.
    let key = prefs.settings_schema().unwrap().key("accent-color");
    let mut presets = Vec::new();
    for (name, _, _) in a5os_ui::ACCENTS {
        if key.range_check(&name.to_variant()) {
            let mut label = name.to_owned();
            label[..1].make_ascii_uppercase();
            let preset = button(&label);
            preset.add_css_class(name);
            presets.push((name, preset));
        }
    }
    let picker = button("Custom Color");
    picker.add_css_class("custom");
    let custom = a5os_appearance::settings();
    picker.set_visible(custom.is_some());
    let palette = Rc::new(Palette {
        desktop: prefs.clone(),
        custom,
        presets,
        picker,
    });
    for &(name, ref button) in &palette.presets {
        button.connect_clicked(glib::clone!(
            #[weak]
            palette,
            move |button| {
                if let Err(e) = palette.select(name, None) {
                    error(button, "Could not change accent", &e.to_string());
                }
                palette.sync();
            }
        ));
    }
    palette.picker.connect_clicked(glib::clone!(
        #[weak]
        palette,
        move |_| {
            palette.sync();
            palette.edit();
        }
    ));
    prefs.connect_changed(
        Some("accent-color"),
        glib::clone!(
            #[weak]
            palette,
            move |_, _| palette.sync()
        ),
    );
    if let Some(custom) = &palette.custom {
        custom.connect_changed(
            Some(KEY),
            glib::clone!(
                #[weak]
                palette,
                move |_, _| palette.sync()
            ),
        );
    }
    palette.sync();
    swatches.connect_destroy(move |_| {
        let _keep_alive = &palette;
    });
    group.add(&swatches);
}

impl Palette {
    fn sync(&self) {
        let selected = self.desktop.string("accent-color");
        let custom = self
            .custom
            .as_ref()
            .and_then(|prefs| active(&self.desktop, prefs));
        for (name, button) in &self.presets {
            button.set_active(custom.is_none() && *name == selected);
        }
        self.picker.set_active(custom.is_some());
        if let Some(color) = custom {
            self.picker.set_icon_name("object-select-symbolic");
            self.picker
                .set_tooltip_text(Some(&format!("Edit Custom Color ({})", hex(color))));
        } else {
            self.picker.set_icon_name("color-select-symbolic");
            self.picker.set_tooltip_text(Some("Custom Color"));
        }
    }

    fn select(&self, name: &str, color: Option<gdk::RGBA>) -> Result<(), glib::BoolError> {
        let previous = self.desktop.string("accent-color");
        self.desktop.set_string("accent-color", name)?;
        if let Some(custom) = &self.custom {
            let (fallback, last) = custom.get::<(String, String)>(KEY);
            let value = match color {
                Some(rgb) => (name, hex(rgb)),
                None if !fallback.is_empty() => ("", last),
                None => return Ok(()),
            };
            if let Err(e) = custom.set(KEY, value) {
                let _ = self.desktop.set_string("accent-color", &previous);
                return Err(e);
            }
        }
        Ok(())
    }

    fn edit(self: &Rc<Self>) {
        let Some(custom) = &self.custom else { return };
        let (_, last) = custom.get::<(String, String)>(KEY);
        let initial =
            parse(&last).unwrap_or_else(|| adw::StyleManager::default().accent_color_rgba());
        let palette = Rc::downgrade(self);
        editor::present(&self.picker, initial, move |rgb| {
            if let Some(palette) = palette.upgrade()
                && let Some(name) = palette.nearest(rgb)
                && let Err(e) = palette.select(name, Some(rgb))
            {
                error(&palette.picker, "Could not change accent", &e.to_string());
            }
        });
    }

    fn nearest(&self, color: gdk::RGBA) -> Option<&'static str> {
        let hsv = |c: gdk::RGBA| gtk::rgb_to_hsv(c.red(), c.green(), c.blue());
        let (hue, saturation, _) = hsv(color);
        self.presets
            .iter()
            .map(|(name, _)| *name)
            .min_by_key(|name| {
                if *name == "slate" {
                    return if saturation < 0.18 { 0 } else { 1000 };
                }
                // Compare hue on the color wheel independently of brightness.
                let (_, day, _) = a5os_ui::ACCENTS
                    .iter()
                    .find(|(key, _, _)| key == name)
                    .unwrap();
                let delta = (hue - hsv(parse(day).unwrap()).0).abs();
                (delta.min(1. - delta) * 1000.) as u32 + 1
            })
    }
}

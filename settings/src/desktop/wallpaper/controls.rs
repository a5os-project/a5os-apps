//! Colors, speed and mark size of the live wallpaper, below the cards.
use super::live::{Colors, custom, hex};
use super::picker::{Motion, Picker};
use gtk::{cairo, gio, glib, prelude::*};
use std::rc::Rc;

const COLORS: &str = "colors";
const PALETTE: &str = "palette";

fn gradient(cr: &cairo::Context, width: i32, height: i32, colors: &Colors) {
    let fade = cairo::LinearGradient::new(0., 0., width.into(), height.into());
    for (at, c) in [0.1, 0.55, 0.95].into_iter().zip(colors) {
        fade.add_color_stop_rgb(at, c.red().into(), c.green().into(), c.blue().into());
    }
    if cr.set_source(&fade).is_ok() {
        let _ = cr.paint();
    }
}

fn swatch(
    picker: &Rc<Picker>,
    name: &str,
    colors: impl Fn(&Motion, &Picker) -> Option<Colors> + 'static,
) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(26)
        .content_height(26)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["swatch"])
        .name(name)
        .build();
    area.set_draw_func(glib::clone!(
        #[weak]
        picker,
        move |_, cr, width, height| {
            if let Some(colors) = picker.motion.as_ref().and_then(|m| colors(m, &picker)) {
                gradient(cr, width, height, &colors);
            }
        }
    ));
    area
}

// Remember the visible colors first, so a custom set starts from them.
fn start_custom(picker: &Picker, prefs: &gio::Settings) {
    if prefs.user_value(COLORS).is_none()
        && let Some(look) = picker.look()
    {
        let _ = prefs.set_strv(COLORS, look.colors.each_ref().map(hex).as_slice());
    }
}

fn change_color(picker: &Rc<Picker>, prefs: &gio::Settings, index: usize) {
    let Some(window) = picker.window() else {
        return;
    };
    let Some(mut colors) = custom(prefs).or_else(|| picker.look().map(|look| look.colors)) else {
        return;
    };
    // The picker closes when it loses focus, except to its own dialogs.
    if picker.choosing.replace(true) {
        return;
    }
    let dialog = gtk::ColorDialog::builder()
        .title("Wallpaper Color")
        .with_alpha(false)
        .build();
    let prefs = prefs.clone();
    glib::spawn_future_local(glib::clone!(
        #[weak]
        picker,
        async move {
            if let Ok(color) = dialog
                .choose_rgba_future(Some(&window), Some(&colors[index]))
                .await
            {
                colors[index] = color;
                let _ = prefs.set_strv(COLORS, colors.each_ref().map(hex).as_slice());
            }
            window.present();
            picker.choosing.set(false);
        }
    ));
}

fn slider(
    label: &impl IsA<gtk::Widget>,
    prefs: &gio::Settings,
    key: &str,
    range: (f64, f64),
    name: &str,
) -> gtk::Box {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, range.0, range.1, 0.01);
    scale.set_width_request(118);
    scale.set_draw_value(false);
    scale.set_focus_on_click(false);
    scale.update_property(&[gtk::accessible::Property::Label(name)]);
    prefs.bind(key, &scale.adjustment(), "value").build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    row.append(label);
    row.append(&scale);
    row
}

/// The options and the swatch that follows the selected background.
pub(super) fn bar(picker: &Rc<Picker>, motion: &Motion) -> (gtk::Widget, gtk::DrawingArea) {
    let prefs = &motion.prefs;
    let bar = adw::WrapBox::builder()
        .child_spacing(18)
        .line_spacing(8)
        .align(0.5)
        .justify(adw::JustifyMode::None)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::End)
        .margin_bottom(36)
        .margin_start(16)
        .margin_end(16)
        .css_classes(["live-bar"])
        .build();

    let sets = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    sets.set_valign(gtk::Align::Center);
    let own = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let mut buttons: Vec<(String, gtk::ToggleButton)> = Vec::new();
    let mut add = |id: &str, title: &str, area: gtk::DrawingArea| {
        let button = gtk::ToggleButton::builder()
            .child(&area)
            .tooltip_text(title)
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular", "set"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(title)]);
        if let Some((_, first)) = buttons.first() {
            button.set_group(Some(first));
        }
        button.connect_toggled(glib::clone!(
            #[weak]
            picker,
            #[strong]
            prefs,
            #[to_owned]
            id,
            move |button| {
                if button.is_active() && prefs.string(PALETTE) != id {
                    if id == "custom" {
                        start_custom(&picker, &prefs);
                    }
                    let _ = prefs.set_string(PALETTE, &id);
                }
            }
        ));
        sets.append(&button);
        buttons.push((id.to_owned(), button));
    };
    let original = swatch(picker, "scene", |motion, picker| {
        let index = picker.selected().and_then(|i| picker.animated(i))?;
        Some(motion.catalog.own_colors(index))
    });
    add("scene", "Original colors", original.clone());
    for (name, colors) in &motion.catalog.palettes {
        let colors = *colors;
        let title = super::live::title(name);
        add(name, &title, swatch(picker, name, move |_, _| Some(colors)));
    }
    let editable = gtk::DrawingArea::builder()
        .content_width(26)
        .content_height(26)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["swatch", "own"])
        .build();
    add("custom", "Your own colors", editable);

    for (index, title) in ["Deep color", "Main color", "Bright color"]
        .into_iter()
        .enumerate()
    {
        let area = swatch(picker, title, move |motion, _| {
            custom(&motion.prefs).map(|colors| [colors[index]; 3])
        });
        let button = gtk::Button::builder()
            .child(&area)
            .tooltip_text(title)
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular", "set"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(title)]);
        button.connect_clicked(glib::clone!(
            #[weak]
            picker,
            #[strong]
            prefs,
            move |_| change_color(&picker, &prefs, index)
        ));
        own.append(&button);
    }

    let colors = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    colors.append(&sets);
    colors.append(&own);
    bar.append(&colors);
    bar.append(&slider(
        &gtk::Label::new(Some("Speed")),
        prefs,
        "speed",
        (0., 3.),
        "Speed",
    ));
    let mark = gtk::CheckButton::builder()
        .label("Logo")
        .tooltip_text("Show the A5 logo")
        .focus_on_click(false)
        .build();
    prefs.bind("show-mark", &mark, "active").build();
    let size = slider(&mark, prefs, "mark-size", (0.04, 0.5), "Logo size");
    if let Some(scale) = size.last_child() {
        mark.bind_property("active", &scale, "sensitive")
            .sync_create()
            .build();
    }
    bar.append(&size);

    let sync = glib::clone!(
        #[weak]
        own,
        move |prefs: &gio::Settings| {
            let chosen = prefs.string(PALETTE);
            for (id, button) in &buttons {
                button.set_active(*id == chosen);
            }
            own.set_visible(chosen == "custom");
            let mut child = own.first_child();
            while let Some(button) = child {
                if let Some(area) = button.first_child() {
                    area.queue_draw();
                }
                child = button.next_sibling();
            }
        }
    );
    sync(prefs);
    bar.connect_map(glib::clone!(
        #[strong]
        prefs,
        #[strong]
        sync,
        move |_| sync(&prefs)
    ));
    prefs.connect_changed(
        None,
        glib::clone!(
            #[weak]
            picker,
            move |prefs, _| {
                sync(prefs);
                picker.play();
            }
        ),
    );
    (bar.upcast(), original)
}

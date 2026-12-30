//! One draft shared by the color field, hue control and hex input.
//! Only Apply writes to the desktop.
use a5os_appearance::{hex, parse};
use adw::prelude::*;
use gtk::{cairo, gdk, glib};
use std::{cell::Cell, f64::consts::TAU, rc::Rc};

#[derive(Clone, Copy)]
struct Hsv {
    h: f32,
    s: f32,
    v: f32,
}

impl Hsv {
    fn from_color(rgb: gdk::RGBA, previous_hue: f32) -> Self {
        let (h, s, v) = gtk::rgb_to_hsv(rgb.red(), rgb.green(), rgb.blue());
        Self {
            h: if s == 0. { previous_hue } else { h },
            s,
            v,
        }
    }

    fn color(self) -> gdk::RGBA {
        let (r, g, b) = gtk::hsv_to_rgb(self.h, self.s, self.v);
        gdk::RGBA::new(r, g, b, 1.)
    }
}

struct Editor {
    field: gtk::DrawingArea,
    hue: gtk::Scale,
    input: gtk::Box,
    text: gtk::Text,
    sample: gtk::DrawingArea,
    apply: gtk::Button,
    preview: gtk::CssProvider,
    color: Cell<Hsv>,
    syncing: Cell<bool>,
}

pub(super) fn present(
    parent: &gtk::ToggleButton,
    initial: gdk::RGBA,
    save: impl Fn(gdk::RGBA) + 'static,
) {
    let field = gtk::DrawingArea::builder()
        .content_height(172)
        .css_classes(["accent-field"])
        .overflow(gtk::Overflow::Hidden)
        .focusable(true)
        .build();
    field.set_cursor_from_name(Some("crosshair"));
    field.update_property(&[
        gtk::accessible::Property::Label("Saturation and brightness"),
        gtk::accessible::Property::Description(
            "Use the arrow keys to adjust. Hold Shift for larger steps.",
        ),
    ]);
    let hue = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 360., 1.);
    hue.add_css_class("hue");
    hue.set_has_origin(false);
    hue.set_draw_value(false);
    hue.set_round_digits(-1);
    hue.update_property(&[gtk::accessible::Property::Label("Hue")]);

    let input = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    input.add_css_class("accent-input");
    let sample = gtk::DrawingArea::builder().content_width(22).build();
    let text = gtk::Text::builder()
        .hexpand(true)
        .width_chars(8)
        .max_width_chars(9)
        .activates_default(true)
        .css_classes(["monospace"])
        .build();
    text.update_property(&[gtk::accessible::Property::Label("Hex color")]);
    let focus = gtk::GestureClick::new();
    focus.connect_released(glib::clone!(
        #[weak]
        text,
        move |_, _, _, _| {
            text.grab_focus();
            text.select_region(0, -1);
        }
    ));
    sample.add_controller(focus);
    input.append(&sample);
    input.append(&text);
    let apply = gtk::Button::builder()
        .label("Apply")
        .css_classes(["suggested-action", "accent-apply"])
        .tooltip_text("Use this accent in A5OS apps and the closest desktop preset elsewhere")
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&input);
    row.append(&apply);
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_start(20)
        .margin_end(20)
        .margin_bottom(20)
        .build();
    body.append(&field);
    body.append(&hue);
    body.append(&row);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&body));
    let dialog = adw::Dialog::builder()
        .title("Custom Accent")
        .content_width(348)
        .child(&view)
        .default_widget(&apply)
        .focus_widget(&field)
        .build();
    // This provider is local to Settings. Other apps only see committed changes.
    let preview = gtk::CssProvider::new();
    let display = parent.display();
    gtk::style_context_add_provider_for_display(
        &display,
        &preview,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    let editor = Rc::new(Editor {
        preview,
        field,
        hue,
        input,
        text,
        sample,
        apply,
        color: Cell::new(Hsv::from_color(initial, 0.)),
        syncing: Cell::new(false),
    });
    editor.connect();
    editor.update(editor.color.get(), false);
    editor.apply.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        editor,
        move |_| {
            if let Some(rgb) = parse(editor.text.text().trim()) {
                dialog.close();
                save(rgb);
            }
        }
    ));
    let style = adw::StyleManager::for_display(&display);
    let id = style.connect_notify_local(
        None,
        glib::clone!(
            #[weak]
            editor,
            move |_, _| editor.preview()
        ),
    );
    let handler = Cell::new(Some(id));
    dialog.connect_closed(move |_| {
        gtk::style_context_remove_provider_for_display(&display, &editor.preview);
        if let Some(id) = handler.take() {
            style.disconnect(id);
        }
    });
    dialog.present(Some(parent));
}

impl Editor {
    fn preview(&self) {
        let style = adw::StyleManager::for_display(&self.field.display());
        self.preview.load_from_string(&a5os_appearance::stylesheet(
            self.color.get().color(),
            &style,
        ));
    }

    fn update(&self, color: Hsv, typing: bool) {
        if self.syncing.replace(true) {
            return;
        }
        self.color.set(color);
        self.hue.set_value(f64::from(color.h) * 360.);
        let value = hex(color.color());
        if !typing {
            self.text.set_text(&value);
        }
        self.preview();
        self.input.remove_css_class("error");
        self.input.set_tooltip_text(None);
        self.apply.set_sensitive(true);
        self.field
            .update_property(&[gtk::accessible::Property::Description(&format!(
                "{value}, saturation {:.0}%, brightness {:.0}%. Use the arrow keys to adjust.",
                color.s * 100.,
                color.v * 100.
            ))]);
        self.field.queue_draw();
        self.sample.queue_draw();
        self.syncing.set(false);
    }

    fn point(&self, x: f64, y: f64) {
        let fraction =
            |p: f64, size: i32| ((p - INSET) / (size as f64 - INSET * 2.)).clamp(0., 1.) as f32;
        self.update(
            Hsv {
                s: fraction(x, self.field.width()),
                v: 1. - fraction(y, self.field.height()),
                ..self.color.get()
            },
            false,
        );
    }

    fn connect(self: &Rc<Self>) {
        let editor = self;
        self.text.connect_changed(glib::clone!(
            #[weak]
            editor,
            move |text| {
                if editor.syncing.get() {
                    return;
                }
                if let Some(rgb) = parse(text.text().trim()) {
                    editor.update(Hsv::from_color(rgb, editor.color.get().h), true);
                } else {
                    editor.input.add_css_class("error");
                    editor
                        .input
                        .set_tooltip_text(Some("Use three or six hex digits, like #20BFA9"));
                    editor.apply.set_sensitive(false);
                }
            }
        ));
        self.hue.connect_value_changed(glib::clone!(
            #[weak]
            editor,
            move |scale| {
                editor.update(
                    Hsv {
                        h: (scale.value() / 360.) as f32,
                        ..editor.color.get()
                    },
                    false,
                );
            }
        ));
        self.sample.set_draw_func(glib::clone!(
            #[weak]
            editor,
            move |_, cr, w, h| {
                cr.arc(w as f64 / 2., h as f64 / 2., 10., 0., TAU);
                let rgb = editor.color.get().color();
                cr.set_source_rgb(rgb.red().into(), rgb.green().into(), rgb.blue().into());
                let _ = cr.fill_preserve();
                cr.set_line_width(1.);
                cr.set_source_rgba(0., 0., 0., 0.16);
                let _ = cr.stroke();
            }
        ));
        self.field.set_draw_func(glib::clone!(
            #[weak]
            editor,
            move |_, cr, w, h| {
                draw(cr, w.into(), h.into(), editor.color.get());
            }
        ));
        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(
            #[weak]
            editor,
            move |_, x, y| {
                editor.field.grab_focus();
                editor.point(x, y);
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak]
            editor,
            move |gesture, dx, dy| {
                if let Some((x, y)) = gesture.start_point() {
                    editor.point(x + dx, y + dy);
                }
            }
        ));
        self.field.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            editor,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                let step = if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                    0.1
                } else {
                    0.01
                };
                let mut color = editor.color.get();
                match key {
                    gdk::Key::Left => color.s -= step,
                    gdk::Key::Right => color.s += step,
                    gdk::Key::Up => color.v += step,
                    gdk::Key::Down => color.v -= step,
                    _ => return glib::Propagation::Proceed,
                }
                color.s = color.s.clamp(0., 1.);
                color.v = color.v.clamp(0., 1.);
                editor.update(color, false);
                glib::Propagation::Stop
            }
        ));
        self.field.add_controller(keys);
    }
}

// Leave the cursor fully visible even at pure white, black and full saturation.
const INSET: f64 = 10.;

fn draw(cr: &cairo::Context, w: f64, h: f64, color: Hsv) {
    let (r, g, b) = gtk::hsv_to_rgb(color.h, 1., 1.);
    let saturation = cairo::LinearGradient::new(INSET, 0., w - INSET, 0.);
    saturation.add_color_stop_rgb(0., 1., 1., 1.);
    saturation.add_color_stop_rgb(1., r.into(), g.into(), b.into());
    let _ = cr.set_source(&saturation);
    let _ = cr.paint();
    let shade = cairo::LinearGradient::new(0., INSET, 0., h - INSET);
    shade.add_color_stop_rgba(0., 0., 0., 0., 0.);
    shade.add_color_stop_rgba(1., 0., 0., 0., 1.);
    let _ = cr.set_source(&shade);
    let _ = cr.paint();
    let x = INSET + f64::from(color.s) * (w - 2. * INSET);
    let y = INSET + f64::from(1. - color.v) * (h - 2. * INSET);
    cr.arc(x, y, 7.5, 0., TAU);
    cr.set_line_width(5.);
    cr.set_source_rgba(0., 0., 0., 0.28);
    let _ = cr.stroke_preserve();
    cr.set_line_width(3.);
    cr.set_source_rgb(1., 1., 1.);
    let _ = cr.stroke();
}

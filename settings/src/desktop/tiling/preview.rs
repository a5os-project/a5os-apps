//! A miniature four-window workspace. Scrolling shows only the visible page.
use adw::prelude::*;
use gtk::{gio, glib};
use std::f64::consts::FRAC_PI_2;

type Cell = [f64; 4];

fn cells(layout: &str) -> &'static [Cell] {
    const THIRD: f64 = 1. / 3.;
    match layout {
        "columns" => &[
            [0., 0., 0.25, 1.],
            [0.25, 0., 0.5, 1.],
            [0.5, 0., 0.75, 1.],
            [0.75, 0., 1., 1.],
        ],
        "master" => &[
            [0., 0., 0.6, 1.],
            [0.6, 0., 1., THIRD],
            [0.6, THIRD, 1., 2. * THIRD],
            [0.6, 2. * THIRD, 1., 1.],
        ],
        "centered" => &[
            [0.25, 0., 0.75, 1.],
            [0., 0., 0.25, 0.5],
            [0., 0.5, 0.25, 1.],
            [0.75, 0., 1., 1.],
        ],
        "three-column" => &[
            [0., 0., THIRD, 0.5],
            [0., 0.5, THIRD, 1.],
            [THIRD, 0., 2. * THIRD, 1.],
            [2. * THIRD, 0., 1., 1.],
        ],
        "monocle" => &[[0., 0., 1., 1.]],
        "scrolling" => &[
            [0., 0., THIRD, 1.],
            [THIRD, 0., 2. * THIRD, 1.],
            [2. * THIRD, 0., 1., 1.],
        ],
        _ => &[
            [0., 0., 0.5, 0.5],
            [0., 0.5, 0.5, 1.],
            [0.5, 0., 1., 0.5],
            [0.5, 0.5, 1., 1.],
        ],
    }
}

pub(super) fn drawing(prefs: &gio::Settings) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(120)
        .content_height(72)
        .margin_top(12)
        .margin_bottom(12)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    prefs.connect_changed(
        None,
        glib::clone!(
            #[weak]
            area,
            move |_, _| area.queue_draw()
        ),
    );
    area.set_draw_func(glib::clone!(
        #[strong]
        prefs,
        move |area, cr, w, h| {
            let style = adw::StyleManager::default();
            let contrast = style.is_high_contrast();
            let fg = area.color();
            let accent = if contrast {
                fg
            } else {
                style.accent_color_rgba()
            };
            let cells = cells(&prefs.string("layout"));
            let gap = if prefs.boolean("gaps-enabled")
                && !(cells.len() == 1 && prefs.boolean("smart-gaps"))
            {
                f64::from(prefs.int("gap-size")) / 4.
            } else {
                0.
            };
            let border = f64::from(prefs.int("border-width"));
            let (w, h) = (f64::from(w) - gap, f64::from(h) - gap);
            for (i, &[l, t, r, b]) in cells.iter().enumerate() {
                let active = i == 0 && border > 0.;
                let stroke = if active { border } else { 1. };
                let (x, y) = (l * w + gap + stroke / 2., t * h + gap + stroke / 2.);
                let (right, bottom) = (r * w - stroke / 2., b * h - stroke / 2.);
                let radius = 4_f64.min((bottom - y) / 2.).min((right - x) / 2.);
                if radius <= 0. {
                    continue;
                }
                cr.new_sub_path();
                for (cx, cy, start) in [
                    (right - radius, y + radius, -1.),
                    (right - radius, bottom - radius, 0.),
                    (x + radius, bottom - radius, 1.),
                    (x + radius, y + radius, 2.),
                ] {
                    cr.arc(cx, cy, radius, start * FRAC_PI_2, (start + 1.) * FRAC_PI_2);
                }
                cr.close_path();
                let color = if active { accent } else { fg };
                let tint = |alpha| {
                    cr.set_source_rgba(
                        color.red().into(),
                        color.green().into(),
                        color.blue().into(),
                        alpha,
                    )
                };
                tint(if active { 0.24 } else { 0.08 });
                let _ = cr.fill_preserve();
                tint(if active || contrast { 1. } else { 0.40 });
                cr.set_line_width(stroke);
                let _ = cr.stroke();
                if bottom - y >= 12. {
                    cr.set_line_width(1.);
                    cr.move_to(x, y + 5.);
                    cr.line_to(right, y + 5.);
                    let _ = cr.stroke();
                }
            }
        }
    ));
    area
}

use super::{
    State,
    geometry::{self, Rect},
    layout::Layout,
};
use adw::prelude::*;
use gtk::{cairo, gdk, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Copy)]
struct View {
    zoom: f64,
    left: f64,
    top: f64,
}

impl View {
    fn fit(rects: &[Rect], width: i32, height: i32) -> Self {
        let w = rects.iter().map(|r| r.right()).max().unwrap() as f64;
        let h = rects.iter().map(|r| r.bottom()).max().unwrap() as f64;
        let zoom = (((width - 48) as f64 / w).min((height - 44) as f64 / h)).max(0.001);
        Self {
            zoom,
            left: (width as f64 - w * zoom) / 2.,
            top: (height as f64 - h * zoom) / 2.,
        }
    }

    fn hit(&self, rects: &[Rect], x: f64, y: f64) -> Option<usize> {
        let x = (x - self.left) / self.zoom;
        let y = (y - self.top) / self.zoom;
        rects.iter().position(|r| {
            (r.x as f64..r.right() as f64).contains(&x)
                && (r.y as f64..r.bottom() as f64).contains(&y)
        })
    }
}

fn color(cr: &cairo::Context, tint: gdk::RGBA, alpha: f64) {
    cr.set_source_rgba(
        tint.red().into(),
        tint.green().into(),
        tint.blue().into(),
        alpha,
    );
}

fn text(cr: &cairo::Context, label: &str, x: f64, y: f64, width: f64, size: f64) {
    cr.set_font_size(size);
    if let Ok(bounds) = cr.text_extents(label)
        && bounds.width() < width
    {
        cr.move_to(
            x - bounds.width() / 2. - bounds.x_bearing(),
            y - bounds.height() / 2. - bounds.y_bearing(),
        );
        let _ = cr.show_text(label);
    }
}

fn draw(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    state: &State,
    layout: &Layout,
    selected: usize,
) {
    let (width, height) = (area.width(), area.height());
    let rects = layout.rects(state);
    let view = View::fit(&rects, width, height);
    let accent = area.color();
    let fg = area.parent().unwrap().color();
    color(cr, fg, 0.13);
    for x in (8..width).step_by(16) {
        for y in (8..height).step_by(16) {
            cr.rectangle(x as f64, y as f64, 1.5, 1.5);
        }
    }
    let _ = cr.fill();
    for (i, r) in rects.iter().enumerate() {
        let (x, y) = (
            view.left + r.x as f64 * view.zoom + 3.,
            view.top + r.y as f64 * view.zoom + 3.,
        );
        let (w, h) = (r.w as f64 * view.zoom - 6., r.h as f64 * view.zoom - 6.);
        if w <= 0. || h <= 0. {
            continue;
        }
        let radius = 10_f64.min(w / 4.).min(h / 4.);
        let q = std::f64::consts::FRAC_PI_2;
        cr.new_sub_path();
        for (cx, cy, start) in [
            (x + w - radius, y + radius, -q),
            (x + w - radius, y + h - radius, 0.),
            (x + radius, y + h - radius, q),
            (x + radius, y + radius, 2. * q),
        ] {
            cr.arc(cx, cy, radius, start, start + q);
        }
        cr.close_path();
        let active = i == selected;
        let tint = if active { accent } else { fg };
        color(cr, tint, if active { 0.18 } else { 0.07 });
        let _ = cr.fill_preserve();
        color(cr, tint, if active { 1. } else { 0.48 });
        cr.set_line_width(if active && area.has_focus() {
            3.
        } else if active {
            2.
        } else {
            1.5
        });
        let _ = cr.stroke();
        let cx = x + w / 2.;
        let cy = y + h / 2.;
        if i == layout.primary && w >= 36. && h >= 38. {
            color(cr, accent, 1.);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_line_width(3.);
            cr.move_to(cx - (w * 0.16).min(24.), y + 7.);
            cr.line_to(cx + (w * 0.16).min(24.), y + 7.);
            let _ = cr.stroke();
        }
        color(cr, fg, 1.);
        let details = h >= 72. && w >= 76.;
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        text(
            cr,
            &(i + 1).to_string(),
            cx,
            cy - if details { 9. } else { 0. },
            w,
            26_f64.min(h * 0.5).min(w),
        );
        if details {
            let outputs = &layout.screens[i].outputs;
            let name = if outputs.len() > 1 {
                "Mirrored"
            } else {
                &state.1[outputs[0].monitor].0.0
            };
            color(cr, fg, 0.78);
            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
            text(cr, name, cx, cy + 16., w - 6., 12.);
        }
    }
}

struct Drag {
    origin: Layout,
    zoom: f64,
    preview: Option<Layout>,
}

fn moved(state: &State, origin: &Layout, index: usize, dx: i32, dy: i32, snap: i32) -> Layout {
    let mut rects = origin.rects(state);
    let r = rects[index];
    geometry::place(&mut rects, index, r.x + dx, r.y + dy, snap);
    let mut result = origin.clone();
    result.position(&rects);
    result
}

fn describe(area: &gtk::DrawingArea, state: &State, layout: &Layout, index: usize) {
    let screen = &layout.screens[index];
    let label = format!(
        "Display {} of {}, {}, x {}, y {}",
        index + 1,
        layout.screens.len(),
        screen.title(state),
        screen.x,
        screen.y
    );
    area.update_property(&[gtk::accessible::Property::Label(&label)]);
}

pub(super) fn install(
    area: &gtk::DrawingArea,
    state: Rc<State>,
    draft: Rc<RefCell<Layout>>,
    changed: Rc<dyn Fn()>,
) {
    let selected = Rc::new(Cell::new(draft.borrow().primary));
    let drag = Rc::new(RefCell::new(None::<Drag>));
    area.set_draw_func(glib::clone!(
        #[strong]
        state,
        #[strong]
        draft,
        #[strong]
        selected,
        #[strong]
        drag,
        move |area, cr, _, _| {
            let layout = draft.borrow();
            let gesture = drag.borrow();
            let preview = gesture
                .as_ref()
                .and_then(|d| d.preview.as_ref())
                .unwrap_or(&layout);
            draw(area, cr, &state, preview, selected.get());
        }
    ));
    if draft.borrow().screens.len() < 2 {
        return;
    }
    area.set_focusable(true);
    describe(area, &state, &draft.borrow(), selected.get());
    area.connect_has_focus_notify(|area| area.queue_draw());
    let hit = Rc::new(glib::clone!(
        #[weak]
        area,
        #[strong]
        draft,
        #[strong]
        state,
        #[upgrade_or]
        None,
        move |x, y| {
            let rects = draft.borrow().rects(&state);
            let view = View::fit(&rects, area.width(), area.height());
            view.hit(&rects, x, y).map(|i| (i, view.zoom))
        }
    ));
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(glib::clone!(
        #[weak]
        area,
        #[strong]
        hit,
        #[strong]
        drag,
        move |_, x, y| {
            if drag.borrow().is_none() {
                area.set_cursor_from_name(hit(x, y).map(|_| "grab"));
            }
        }
    ));
    area.add_controller(motion);
    let gesture = gtk::GestureDrag::new();
    gesture.connect_drag_begin(glib::clone!(
        #[weak]
        area,
        #[strong]
        drag,
        #[strong]
        draft,
        #[strong]
        state,
        #[strong]
        selected,
        move |gesture, x, y| {
            let Some((i, zoom)) = hit(x, y) else {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            selected.set(i);
            area.grab_focus();
            area.set_cursor_from_name(Some("grabbing"));
            describe(&area, &state, &draft.borrow(), i);
            *drag.borrow_mut() = Some(Drag {
                origin: draft.borrow().clone(),
                zoom,
                preview: None,
            });
            area.queue_draw();
        }
    ));
    gesture.connect_drag_update(glib::clone!(
        #[weak]
        area,
        #[strong]
        drag,
        #[strong]
        state,
        #[strong]
        selected,
        move |_, dx, dy| {
            if let Some(d) = drag.borrow_mut().as_mut() {
                // Use the initial coordinate system, even when the preview refits.
                d.preview = (dx.hypot(dy) >= 4.).then(|| {
                    moved(
                        &state,
                        &d.origin,
                        selected.get(),
                        (dx / d.zoom).round() as i32,
                        (dy / d.zoom).round() as i32,
                        (7. / d.zoom).round() as i32,
                    )
                });
                area.queue_draw();
            }
        }
    ));
    let cancel = Rc::new(glib::clone!(
        #[weak]
        area,
        #[strong]
        drag,
        move || {
            drag.borrow_mut().take();
            area.set_cursor_from_name(None);
            area.queue_draw();
        }
    ));
    gesture.connect_cancel(glib::clone!(
        #[strong]
        cancel,
        move |_, _| cancel()
    ));
    gesture.connect_drag_end(glib::clone!(
        #[weak]
        area,
        #[strong]
        drag,
        #[strong]
        draft,
        #[strong]
        state,
        #[strong]
        selected,
        #[strong]
        changed,
        move |_, _, _| {
            area.set_cursor_from_name(None);
            let gesture = drag.borrow_mut().take();
            if let Some(layout) = gesture.and_then(|d| d.preview)
                && layout != *draft.borrow()
            {
                *draft.borrow_mut() = layout;
                describe(&area, &state, &draft.borrow(), selected.get());
                changed();
            }
            area.queue_draw();
        }
    ));
    area.add_controller(gesture);

    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        area,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, modifiers| {
            use gdk::Key;
            let i = selected.get();
            let layout = draft.borrow().clone();
            if key == Key::Escape && drag.borrow().is_some() {
                cancel();
            } else if drag.borrow().is_some() {
                return glib::Propagation::Proceed;
            } else if key == Key::space {
                selected.set((i + 1) % layout.screens.len());
            } else {
                let (dx, dy) = match key {
                    Key::Left => (-1, 0),
                    Key::Right => (1, 0),
                    Key::Up => (0, -1),
                    Key::Down => (0, 1),
                    _ => return glib::Propagation::Proceed,
                };
                let rects = layout.rects(&state);
                let r = rects[i];
                let (x, y) = if modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                    (dx * 10, dy * 10)
                } else {
                    // Line up with the outer edge, even when moving from a
                    // stack to a row. A corner alone cannot carry the pointer.
                    let edge = rects
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j != i)
                        .map(|(_, r)| r)
                        .max_by_key(|r| match (dx, dy) {
                            (-1, _) => -r.x,
                            (1, _) => r.right(),
                            (_, -1) => -r.y,
                            _ => r.bottom(),
                        })
                        .unwrap();
                    let x = match dx {
                        -1 => edge.x - r.w,
                        1 => edge.right(),
                        _ => edge.x,
                    };
                    let y = match dy {
                        -1 => edge.y - r.h,
                        1 => edge.bottom(),
                        _ => edge.y,
                    };
                    (x - r.x, y - r.y)
                };
                let next = moved(&state, &layout, i, x, y, 0);
                if next != layout {
                    *draft.borrow_mut() = next;
                    changed();
                }
            }
            describe(&area, &state, &draft.borrow(), selected.get());
            area.queue_draw();
            glib::Propagation::Stop
        }
    ));
    area.add_controller(keys);
}

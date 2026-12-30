//! Draw only the visible strip. The frames lean, the photos stay upright.
use super::picker::Picker;
use gtk::graphene::{Point, Rect};
use gtk::{gdk, glib, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const TILT: f32 = 11.;
const DURATION_US: f32 = 185_000.;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Carousel {
        pub(super) picker: RefCell<Weak<Picker>>,
        pub(super) offset: Cell<f32>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Carousel {
        const NAME: &'static str = "A5WallpaperCarousel";
        type Type = super::Carousel;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Carousel {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }
    impl WidgetImpl for Carousel {
        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let (w, h) = preview_size(width, height);
            let mut child = self.obj().first_child();
            while let Some(view) = child {
                if view.is_visible() {
                    view.allocate(w, h, -1, None);
                }
                child = view.next_sibling();
            }
        }

        fn unmap(&self) {
            self.obj().slide(0);
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(picker) = self.picker.borrow().upgrade() {
                self.obj().draw(snapshot, &picker);
            }
        }
    }
}

glib::wrapper! {
    pub struct Carousel(ObjectSubclass<imp::Carousel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn preview_size(width: i32, height: i32) -> (i32, i32) {
    let h = height.clamp(1, 180);
    ((width * h / height.max(1)).max(1), h)
}

struct Card {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    distance: f32,
}

impl Card {
    fn new(width: f32, height: f32, distance: f32) -> Self {
        let aspect = (width / height).clamp(1.55, 2.25);
        let full = (width * 0.29).min(height * 0.31 * aspect);
        let t = distance.abs();
        let near = t.min(1.);
        let far = (t - 1.).max(0.);
        let scale = 1. - 0.18 * near - 0.14 * far.min(1.);
        // Center-to-center spacing includes half of each neighboring card.
        let shift = full * (0.97 * near + 0.81 * far);
        Self {
            x: width * 0.5 + shift.copysign(distance),
            y: height * 0.50,
            width: full * scale,
            height: full * scale / aspect,
            distance: t,
        }
    }

    fn radius(&self) -> f32 {
        (self.height * 0.085).clamp(12., 32.).min(self.height / 2.)
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        // Undo the frame tilt before checking the rounded corners.
        let dy = y - self.y;
        let dx = x - self.x + dy * TILT.to_radians().tan();
        let r = self.radius();
        let x = (dx.abs() - self.width / 2. + r).max(0.);
        let y = (dy.abs() - self.height / 2. + r).max(0.);
        x * x + y * y <= r * r
    }

    fn draw(
        &self,
        s: &gtk::Snapshot,
        image: Option<&gdk::Texture>,
        moving: Option<&gdk::Paintable>,
        side: Option<(&Carousel, &super::live::Live)>,
        accent: gdk::RGBA,
    ) {
        let (w, h) = (self.width, self.height);
        let bounds = Rect::new(-w / 2., -h / 2., w, h);
        let edge = (h * 0.014).clamp(2.5, 5.);
        let outline = gsk::RoundedRect::from_rect(bounds, self.radius());
        let active = (1. - self.distance).max(0.);
        s.save();
        s.translate(&Point::new(self.x, self.y));
        s.transform(Some(&gsk::Transform::new().skew(-TILT, 0.)));
        // A blurred shadow on a skewed frame forces a full blur per card
        // on every slide frame with Cairo. Draw a translucent edge instead.
        let mut shadow = outline;
        shadow.offset(0., 4.);
        shadow.shrink(-2., -2., -2., -2.);
        s.append_border(
            &shadow,
            &[6.; 4],
            &[gdk::RGBA::new(0.02, 0.02, 0.04, 0.18); 4],
        );
        s.push_rounded_clip(&outline);
        s.append_color(&gdk::RGBA::new(0.09, 0.09, 0.12, 1.), &bounds);
        if let Some(image) = image {
            s.save();
            s.transform(Some(&gsk::Transform::new().skew(TILT, 0.)));
            let span = w + h * TILT.to_radians().tan();
            // A moving card has the shape of the display. Crop it like a picture.
            let ratio = moving
                .map(|moving| moving.intrinsic_aspect_ratio() as f32)
                .or_else(|| side.map(|(_, view)| view.width() as f32 / view.height().max(1) as f32))
                .filter(|ratio| *ratio > 0.)
                .unwrap_or(image.width() as f32 / image.height() as f32);
            let iw = span.max(h * ratio);
            let ih = iw / ratio;
            if let Some(moving) = moving {
                s.translate(&Point::new(-iw / 2., -ih / 2.));
                moving.snapshot(s, iw.into(), ih.into());
            } else {
                s.append_scaled_texture(
                    image,
                    gsk::ScalingFilter::Linear,
                    &Rect::new(-iw / 2., -ih / 2., iw, ih),
                );
            }
            if let Some((flow, view)) = side {
                s.translate(&Point::new(-iw / 2., -ih / 2.));
                s.scale(
                    iw / view.width().max(1) as f32,
                    ih / view.height().max(1) as f32,
                );
                flow.snapshot_child(view, s);
            }
            s.restore();
        }
        let shade = (0.29 * self.distance).min(0.62);
        if shade > 0. {
            s.append_color(&gdk::RGBA::new(0.025, 0.025, 0.055, shade), &bounds);
        }
        s.pop();
        let mut color = accent;
        color.set_alpha(active);
        s.append_border(&outline, &[edge; 4], &[color; 4]);
        if active == 0. {
            s.append_border(&outline, &[1.; 4], &[gdk::RGBA::new(1., 1., 1., 0.17); 4]);
        }
        s.restore();
    }
}

fn relative(i: usize, selected: usize, count: usize, offset: f32) -> f32 {
    let n = count as f32;
    let d = i as f32 - selected as f32 - offset;
    if count <= 2 {
        d
    } else {
        (d + n * 0.5).rem_euclid(n) - n * 0.5
    }
}

impl Carousel {
    pub(super) fn attach(&self, picker: &Rc<Picker>) {
        self.imp().picker.replace(Rc::downgrade(picker));
        self.set_accessible_role(gtk::AccessibleRole::Img);
        self.add_css_class("coverflow");
        self.set_overflow(gtk::Overflow::Hidden);
    }

    pub(super) fn slide(&self, delta: i32) {
        let imp = self.imp();
        if let Some(tick) = imp.tick.take() {
            tick.remove();
        }
        let start = imp.offset.replace(0.) - delta as f32;
        self.queue_draw();
        if delta == 0 || !self.is_mapped() || !self.settings().is_gtk_enable_animations() {
            return;
        }
        let Some(clock) = self.frame_clock() else {
            return;
        };
        let time = clock.frame_time();
        imp.offset.set(start);
        imp.tick
            .replace(Some(self.add_tick_callback(move |widget, clock| {
                let progress = if widget.settings().is_gtk_enable_animations() {
                    ((clock.frame_time() - time) as f32 / DURATION_US).clamp(0., 1.)
                } else {
                    1.
                };
                widget.imp().offset.set(start * (1. - progress).powi(3));
                widget.queue_draw();
                if progress >= 1. {
                    widget.imp().tick.take();
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            })));
    }

    fn cards(&self, picker: &Picker) -> Vec<(usize, Card)> {
        let visible = picker.visible.borrow();
        let Some(index) = picker.selected() else {
            return Vec::new();
        };
        let Some(selected) = visible.iter().position(|&i| i == index) else {
            return Vec::new();
        };
        visible
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let d = relative(i, selected, visible.len(), self.imp().offset.get());
                (id, Card::new(self.width() as f32, self.height() as f32, d))
            })
            .collect()
    }

    /// Reuse the strip's wrapping rules, including for short search results.
    /// Use the destination so all incoming cards are ready during the slide.
    pub(super) fn neighbors(&self, picker: &Picker) -> Vec<usize> {
        let visible = picker.visible.borrow();
        let Some(pos) = visible
            .iter()
            .position(|&item| Some(item) == picker.selected())
        else {
            return Vec::new();
        };
        visible
            .iter()
            .enumerate()
            .filter_map(|(i, &id)| {
                (i != pos && relative(i, pos, visible.len(), 0.).abs() <= 2.).then_some(id)
            })
            .collect()
    }

    pub(super) fn hit(&self, picker: &Picker, x: f64, y: f64) -> Option<usize> {
        self.cards(picker)
            .into_iter()
            .find(|(_, card)| card.contains(x as f32, y as f32))
            .map(|(i, _)| i)
    }

    fn draw(&self, s: &gtk::Snapshot, picker: &Picker) {
        let items = picker.items.borrow();
        for (i, card) in self.cards(picker) {
            if card.x + card.width < 0. || card.x - card.width > self.width() as f32 {
                continue;
            }
            if items[i].loaded.get() {
                // The card in the center moves together with the backdrop.
                let moving = picker.moving(i);
                card.draw(
                    s,
                    items[i].texture.borrow().as_ref(),
                    moving.as_ref(),
                    picker.side(i).map(|view| (self, view)),
                    self.color(),
                );
            }
        }
    }

    pub(super) fn caption(
        width: i32,
        height: i32,
        label: &gtk::Label,
        selected: bool,
    ) -> gdk::Rectangle {
        let center = Card::new(width as f32, height as f32, 0.);
        let (_, size) = label.preferred_size();
        let w = size.width().min(width / 2);
        let y = if selected {
            (center.y + center.height / 2.).round() as i32 + 22
        } else {
            (height - size.height()) / 2
        };
        gdk::Rectangle::new((width - w) / 2, y, w, size.height())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_wrap_and_hit_testing_tracks_the_tilt() {
        assert_eq!(relative(5, 0, 6, 0.), -1.);
        assert_eq!(relative(0, 5, 6, 0.), 1.);
        for (w, h) in [(3440., 1440.), (3840., 2160.), (1280., 720.)] {
            let center = Card::new(w, h, 0.);
            let right = Card::new(w, h, 1.);
            assert!(center.contains(w / 2., h / 2.));
            assert!(center.width > right.width);
            assert!(center.x + center.width * 0.5 < right.x - right.width * 0.5);
            assert!(!center.contains(right.x, right.y));
            let dy = 1. - center.height / 2.;
            let corner = center.x + center.width / 2. - dy * TILT.to_radians().tan();
            assert!(!center.contains(corner - 1., center.y + dy));
            assert!(center.contains(corner - center.radius(), center.y + dy));
        }
    }
}

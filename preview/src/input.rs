use crate::{Edit, Tool, Viewer};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::{cell::Cell, rc::Rc};

impl Viewer {
    pub fn open_file(self: &Rc<Self>, file: &gio::File) {
        if self.state.borrow().busy {
            return;
        }
        if self.state.borrow().image.is_none() {
            self.load(file, 1, None);
        } else if let Some(app) = self
            .window
            .upgrade()
            .and_then(|w| w.application())
            .and_downcast::<adw::Application>()
        {
            Self::open(&app, Some(file));
        }
    }

    pub fn input(self: &Rc<Self>, window: &adw::ApplicationWindow) {
        let viewer = self.clone();
        window.connect_close_request(move |_| {
            if viewer.state.borrow().dirty {
                viewer.confirm_discard(None);
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let drop = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            if let (Ok(file), Some(viewer)) = (value.get::<gio::File>(), weak.upgrade()) {
                viewer.open_file(&file);
                true
            } else {
                false
            }
        });
        window.add_controller(drop);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            weak.upgrade()
                .is_some_and(|viewer| viewer.canvas_key(key, mods))
                .into()
        });
        self.canvas.add_controller(keys);

        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, _, dy| {
            if let Some(viewer) = weak.upgrade() {
                let anchor = controller
                    .current_event()
                    .and_then(|event| event.position())
                    .and_then(|(x, y)| {
                        viewer.window.upgrade()?.compute_point(
                            &viewer.canvas,
                            &gtk::graphene::Point::new(x as f32, y as f32),
                        )
                    })
                    .map(|point| (point.x() as f64, point.y() as f64));
                viewer.zoom_by(if dy < 0. { 1.25 } else { 0.8 }, anchor);
            }
            glib::Propagation::Stop
        });
        self.canvas.add_controller(scroll);
        let gesture = gtk::GestureDrag::new();
        let start = Rc::new(Cell::new(None));
        let origin = start.clone();
        let weak = Rc::downgrade(self);
        gesture.connect_drag_begin(move |_, _, _| {
            if let Some(viewer) = weak.upgrade() {
                viewer.canvas.grab_focus();
                let mut state = viewer.state.borrow_mut();
                origin.set(None);
                if state.image.is_some() && !state.busy {
                    state.selection = None;
                    origin.set(Some((state.tool, viewer.layout(&state).pan())));
                    viewer.canvas.queue_draw();
                }
            }
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_update(move |gesture, dx, dy| {
            let Some(viewer) = weak.upgrade() else { return };
            let mut state = viewer.state.borrow_mut();
            let Some((tool, (px, py))) = start.get() else {
                return;
            };
            if state.tool != tool || state.busy {
                return;
            }
            if state.tool == Tool::Pan {
                state.view.pan = (px + dx, py + dy);
            } else if let Some((x, y)) = gesture.start_point() {
                state.selection = viewer.layout(&state).selection((x, y), (x + dx, y + dy));
            }
            viewer.canvas.queue_draw();
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_end(move |_, _, _| {
            let Some(viewer) = weak.upgrade() else { return };
            viewer.apply_selection();
        });
        self.canvas.add_controller(gesture);
    }

    fn canvas_key(self: &Rc<Self>, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        use gdk::{Key, ModifierType as Mod};
        let mods = mods & gtk::accelerator_get_default_mod_mask();
        if !(Mod::SHIFT_MASK | Mod::CONTROL_MASK).contains(mods) {
            return false;
        }
        let mut state = self.state.borrow_mut();
        if state.busy || state.image.is_none() {
            return false;
        }
        let (dx, dy) = match key {
            Key::Left => (-1, 0),
            Key::Right => (1, 0),
            Key::Up => (0, -1),
            Key::Down => (0, 1),
            Key::Return | Key::KP_Enter if mods.is_empty() && state.selection.is_some() => {
                drop(state);
                self.apply_selection();
                return true;
            }
            _ => return false,
        };
        let layout = self.layout(&state);
        if state.tool == Tool::Pan {
            // Plain Left and Right remain PDF page shortcuts.
            if mods != Mod::CONTROL_MASK || !layout.can_pan() {
                return false;
            }
            let (x, y) = layout.pan();
            state.view.pan = (x - f64::from(dx * 48), y - f64::from(dy * 48));
        } else {
            let step = if mods.contains(Mod::CONTROL_MASK) {
                10
            } else {
                1
            };
            let (r, pan) = layout.adjust_area(
                state.selection,
                dx * step,
                dy * step,
                mods.contains(Mod::SHIFT_MASK),
            );
            state.selection = Some(r);
            state.view.pan = pan;
            let size = format!("{} × {} px", r.width, r.height);
            let info = format!("{size} at {}, {}", r.x, r.y);
            self.title.set_subtitle(if self.canvas.width() < 520 {
                &size
            } else {
                &info
            });
            self.canvas
                .announce(&info, gtk::AccessibleAnnouncementPriority::Low);
        }
        self.canvas.queue_draw();
        true
    }

    fn apply_selection(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        if state.busy {
            return;
        }
        let Some(r) = state.selection.take() else {
            return;
        };
        let tool = std::mem::take(&mut state.tool);
        drop(state);
        match tool {
            Tool::Copy => self.copy_area(r),
            Tool::Crop => self.edit(Edit::Crop(r)),
            Tool::Mark => self.edit(Edit::Mark(r)),
            Tool::Pan => {}
        }
    }
}

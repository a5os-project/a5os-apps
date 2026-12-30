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
        let start = Rc::new(Cell::new((0., 0.)));
        let origin = start.clone();
        let weak = Rc::downgrade(self);
        gesture.connect_drag_begin(move |_, _, _| {
            if let Some(viewer) = weak.upgrade() {
                let state = viewer.state.borrow();
                if state.image.is_some() {
                    origin.set(viewer.layout(&state).pan());
                }
            }
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_update(move |gesture, dx, dy| {
            let Some(viewer) = weak.upgrade() else { return };
            let mut state = viewer.state.borrow_mut();
            if state.image.is_none() || (state.busy && state.tool != Tool::Pan) {
                return;
            }
            if state.tool == Tool::Pan {
                state.view.pan = (start.get().0 + dx, start.get().1 + dy);
            } else if let Some((x, y)) = gesture.start_point() {
                state.selection = viewer.layout(&state).selection((x, y), (x + dx, y + dy));
            }
            viewer.canvas.queue_draw();
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_end(move |_, _, _| {
            let Some(viewer) = weak.upgrade() else { return };
            let mut state = viewer.state.borrow_mut();
            if state.busy {
                return;
            }
            if let Some(r) = state.selection.take() {
                let tool = std::mem::take(&mut state.tool);
                std::mem::drop(state);
                match tool {
                    Tool::Copy => viewer.copy_area(r),
                    Tool::Crop => viewer.edit(Edit::Crop(r)),
                    Tool::Mark => viewer.edit(Edit::Mark(r)),
                    Tool::Pan => {}
                }
            }
        });
        self.canvas.add_controller(gesture);
    }
}

//! Optional views. The small window uses the main sampler, including its pause state.
mod evidence;
mod insights;
mod mini;
mod pin;

use crate::metrics::Reading;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

const POINTS: usize = 30;
type Values = [Option<f64>; 4];

#[derive(Default)]
struct State {
    history: RefCell<VecDeque<Values>>,
    paused: Cell<bool>,
    listeners: RefCell<Vec<Box<dyn Fn()>>>,
    mini: RefCell<Option<mini::Mini>>,
}

impl State {
    fn notify_visible(&self) {
        for callback in self.listeners.borrow().iter() {
            callback();
        }
    }
}

#[derive(Clone)]
pub struct Companion(Rc<State>);

impl Companion {
    pub fn new(window: &adw::ApplicationWindow, header: &adw::HeaderBar) -> Self {
        let state = Rc::new(State::default());
        let menu = gio::Menu::new();
        let app = window.application().unwrap();
        for (name, label, key) in [
            ("mini", "_Mini Monitor", "<Ctrl>m"),
            ("insights", "Resource _Insights", "<Ctrl>i"),
        ] {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(glib::clone!(
                #[weak]
                window,
                #[strong]
                state,
                move |_, _| {
                    if window.visible_dialog().is_none() {
                        match name {
                            "mini" => mini::show(&window, &state),
                            _ => insights::show(&window),
                        }
                    }
                }
            ));
            window.add_action(&action);
            let action = format!("win.{name}");
            app.set_accels_for_action(&action, &[key]);
            menu.append(Some(label), Some(&action));
        }
        let button = a5os_ui::menu_button("open-menu-symbolic", "Monitor Tools (F10)");
        button.set_primary(true);
        button.set_menu_model(Some(&menu));
        header.pack_end(&button);
        window.connect_unrealize(glib::clone!(
            #[weak]
            state,
            move |_| {
                if let Some(mini) = state.mini.take() {
                    mini.window.destroy();
                    state.notify_visible();
                }
            }
        ));
        Self(state)
    }

    pub fn mini_visible(&self) -> bool {
        self.0
            .mini
            .borrow()
            .as_ref()
            .is_some_and(|mini| !mini.window.is_suspended())
    }

    pub fn connect_mini_visible(&self, f: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Box::new(f));
    }

    pub fn bind_pause(&self, pause: &gtk::ToggleButton) {
        let state = &self.0;
        state.paused.set(pause.is_active());
        pause.connect_toggled(glib::clone!(
            #[weak]
            state,
            move |button| {
                state.paused.set(button.is_active());
                if let Some(mini) = state.mini.borrow().as_ref() {
                    mini.set_paused(button.is_active());
                }
            }
        ));
    }

    pub fn update(&self, readings: &[Option<Reading>; 5]) {
        let mut history = self.0.history.borrow_mut();
        if history.len() == POINTS {
            history.pop_front();
        }
        history.push_back([0, 1, 4, 3].map(|i| readings[i].as_ref().map(|r| r.value)));
        if let Some(mini) = self.0.mini.borrow().as_ref() {
            mini.update(history.back().unwrap());
        }
    }
}

mod controls;
mod mpris;
mod mpv;

use adw::prelude::AdwDialogExt;
use controls::Controls;
use gtk::{Orientation::Vertical, gdk, gio, glib, prelude::*};
use mpv::{Engine, Update};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

thread_local! {
    static ACTIVE: RefCell<Option<Rc<Player>>> = const { RefCell::new(None) };
}

fn active(f: impl FnOnce(&Player)) {
    if let Some(player) = ACTIVE.with_borrow(Clone::clone) {
        f(&player);
    }
}

fn action(icon: &str, tip: &str, name: &str) -> gtk::Button {
    let button = a5os_ui::button(icon, tip);
    button.set_action_name(Some(name));
    button
}

fn cancel(timer: &RefCell<Option<glib::SourceId>>) {
    if let Some(id) = timer.take() {
        id.remove();
    }
}

fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

struct Player {
    engine: Engine,
    bus: Option<gio::DBusConnection>,
    track: Cell<u64>,
    duration: Cell<f64>,
    position: Cell<f64>,
    index: Cell<i64>,
    count: Cell<i64>,
    window: gtk::ApplicationWindow,
    video: gtk::GLArea,
    title: gtk::Label,
    status: gtk::ScrolledWindow,
    loading: gtk::Spinner,
    controls: Controls,
    feedback: gtk::Revealer,
    feedback_label: gtk::Label,
    hide_feedback: RefCell<Option<glib::SourceId>>,
    pending_seek: RefCell<Option<glib::SourceId>>,
    pending_click: RefCell<Option<glib::SourceId>>,
    muted: Cell<bool>,
    fullscreen: gtk::Button,
    compact: gtk::Button,
    previous_size: Cell<Option<(i32, i32)>>,
    loaded: Cell<bool>,
    has_video: Cell<bool>,
    paused: Cell<bool>,
    eof: Cell<bool>,
}

impl Player {
    fn new(app: &gtk::Application, engine: Engine) -> Self {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Player")
            .default_width(900)
            .default_height(650)
            .build();
        a5os_ui::style_window(&window);
        window.set_icon_name(Some("org.a5os.Player"));
        for (name, handler) in [
            ("open", (|p: &Player| p.choose(false)) as fn(&Player)),
            ("play", Self::toggle),
            ("mute", Self::toggle_mute),
            ("back", |p| p.jump(-10.)),
            ("forward", |p| p.jump(10.)),
            ("fullscreen", Self::toggle_fullscreen),
            ("compact", Self::toggle_compact),
        ] {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| active(handler));
            window.add_action(&action);
        }
        app.set_accels_for_action("win.open", &["<Ctrl>o"]);
        app.set_accels_for_action("window.close", &["<Ctrl>q", "<Ctrl>w"]);
        let header = a5os_ui::header("Player");
        let title = gtk::Label::new(Some("Player"));
        title.add_css_class("heading");
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        header.set_title_widget(Some(&title));
        header.pack_start(&action(
            "document-open-symbolic",
            "Open media (Ctrl+O)",
            "win.open",
        ));
        let loading = gtk::Spinner::builder().visible(false).build();
        loading.update_property(&[gtk::accessible::Property::Label("Opening media")]);
        header.pack_start(&loading);
        let fullscreen = action(
            "view-fullscreen-symbolic",
            "Enter Fullscreen (F)",
            "win.fullscreen",
        );
        header.pack_end(&fullscreen);
        let compact = action(
            "view-restore-symbolic",
            "Enter Compact View (P)",
            "win.compact",
        );
        header.pack_end(&compact);
        window.set_titlebar(Some(&header));

        let layout = gtk::Box::new(Vertical, 0);
        let overlay = gtk::Overlay::builder().vexpand(true).build();
        let video = gtk::GLArea::builder()
            // GTK can negotiate an EGL/GLES context on Wayland even when desktop GL is unavailable.
            .allowed_apis(gdk::GLAPI::GL | gdk::GLAPI::GLES)
            .auto_render(false)
            .build();
        video.connect_realize(|area| {
            area.make_current();
            active(|p| {
                let result = match area.error() {
                    Some(error) => Err(error.to_string()),
                    None => p.engine.attach(),
                };
                if let Err(message) = result {
                    p.error(&message);
                }
            });
        });
        video.connect_unrealize(|area| {
            area.make_current();
            active(|p| p.engine.detach());
        });
        video.connect_render(|_, _| {
            active(|p| {
                if let Err(message) = p.engine.draw() {
                    p.error(&message);
                }
            });
            glib::Propagation::Stop
        });
        let click = gtk::GestureClick::new();
        // Wait for GTK's double-click interval so fullscreen never pauses playback.
        click.connect_pressed(|_, _, _, _| {
            active(|p| {
                cancel(&p.pending_click);
                GtkWindowExt::set_focus(&p.window, gtk::Widget::NONE);
            });
        });
        click.connect_released(|_, count, _, _| {
            active(|p| match count {
                1 if p.loaded.get() => {
                    let delay = p.window.settings().gtk_double_click_time() as u64;
                    p.pending_click.replace(Some(glib::timeout_add_local_once(
                        Duration::from_millis(delay),
                        || {
                            active(|p| {
                                p.pending_click.take();
                                p.toggle();
                            });
                        },
                    )));
                }
                2 => p.toggle_fullscreen(),
                _ => {}
            });
        });
        video.add_controller(click);
        overlay.set_child(Some(&video));
        let status = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        status.add_css_class("player-status");
        overlay.add_overlay(&status);
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(|_, value, _, _| {
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            active(|p| p.open(&files.files()));
            true
        });
        overlay.add_controller(drop);
        layout.append(&overlay);

        let feedback_label = gtk::Label::builder()
            .css_classes(["osd", "numeric", "player-feedback"])
            .build();
        let feedback = gtk::Revealer::builder()
            .child(&feedback_label)
            .transition_type(gtk::RevealerTransitionType::Crossfade)
            .transition_duration(110)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(16)
            .can_target(false)
            .build();
        overlay.add_overlay(&feedback);
        let controls = Controls::new(&overlay);
        controls
            .bar
            .connect_reveal_child_notify(|_| active(Self::sync_position));
        layout.append(&controls.bar);
        window.set_child(Some(&layout));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(|_, key, _, mods| {
            let mut result = glib::Propagation::Proceed;
            active(|p| result = p.handle_key(key, mods));
            result
        });
        window.add_controller(keys);
        window.connect_fullscreened_notify(|w| {
            active(|p| {
                p.controls.set_visible(
                    p.loaded.get() && p.previous_size.get().is_none() && !w.is_fullscreen(),
                );
                let tip = if w.is_fullscreen() {
                    "Exit Fullscreen (F)"
                } else {
                    "Enter Fullscreen (F)"
                };
                p.fullscreen.set_tooltip_text(Some(tip));
                p.fullscreen
                    .update_property(&[gtk::accessible::Property::Label(tip)]);
                p.fullscreen.set_icon_name(if w.is_fullscreen() {
                    "view-restore-symbolic"
                } else {
                    "view-fullscreen-symbolic"
                });
            })
        });
        let player = Self {
            engine,
            bus: app.dbus_connection(),
            track: Cell::new(0),
            duration: Cell::new(0.),
            position: Cell::new(0.),
            index: Cell::new(0),
            count: Cell::new(0),
            window,
            title,
            video,
            status,
            loading,
            controls,
            feedback,
            feedback_label,
            hide_feedback: RefCell::new(None),
            pending_seek: RefCell::new(None),
            pending_click: RefCell::new(None),
            muted: Cell::new(false),
            fullscreen,
            compact,
            previous_size: Cell::new(None),
            loaded: Cell::new(false),
            has_video: Cell::new(false),
            paused: Cell::new(true),
            eof: Cell::new(false),
        };
        player.idle();
        player
    }

    fn handle_key(&self, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        use gdk::Key;
        use glib::Propagation::{Proceed, Stop};

        let mods = mods & gtk::accelerator_get_default_mod_mask();
        // Enter activates focused buttons. Keep Space for playback even when
        // a dismissed popover has returned focus to its menu button.
        if let Some(focus) = GtkWindowExt::focus(&self.window) {
            if focus.ancestor(gtk::Popover::static_type()).is_some() {
                return Proceed;
            }
            if focus.has_visible_focus()
                && focus.is::<gtk::Scale>()
                && matches!(
                    key,
                    Key::Left | Key::Right | Key::Up | Key::Down | Key::Home
                )
            {
                return Proceed;
            }
        }
        let run = |action| {
            let _ = WidgetExt::activate_action(&self.window, action, None);
        };
        let ctrl = mods == gdk::ModifierType::CONTROL_MASK;
        match key {
            Key::slash if ctrl && self.controls.bar.reveals_child() => {
                self.controls.shortcuts.popup()
            }
            _ if !mods.is_empty() => return Proceed,
            Key::p => run("win.compact"),
            Key::f => run("win.fullscreen"),
            Key::Escape if self.window.is_fullscreen() => self.window.unfullscreen(),
            Key::Escape if self.previous_size.get().is_some() => self.toggle_compact(),
            Key::space => run("win.play"),
            _ if !self.loaded.get() => return Proceed,
            Key::Left => run("win.back"),
            Key::Right => run("win.forward"),
            Key::Up => self.set_volume(self.controls.volume.value() + 5.),
            Key::Down => self.set_volume(self.controls.volume.value() - 5.),
            Key::m => run("win.mute"),
            Key::s => self.command(&["cycle", "sub-visibility"]),
            Key::Home => self.seek_to(0.),
            _ if let Some(digit) = key.to_unicode().and_then(|c| c.to_digit(10)) => {
                self.seek_to(self.duration.get() * digit as f64 / 10.)
            }
            _ => return Proceed,
        }
        Stop
    }

    fn show(&self, icon: &str, title: &str, message: &str, open: bool) {
        let view = a5os_ui::empty_state(icon, title, message);
        self.status.set_child(Some(&view));
        if open {
            let button = a5os_ui::primary_button("Open Media…");
            button.set_halign(gtk::Align::Center);
            button.set_action_name(Some("win.open"));
            view.append(&button);
        }
        self.status.set_visible(true);
    }

    fn reset_playback(&self) {
        self.loaded.set(false);
        self.clear_pending();
        self.position.set(0.);
        self.duration.set(0.);
        self.controls.set_position(0.);
        self.controls.set_duration(0.);
    }

    fn clear_pending(&self) {
        self.loading.stop();
        self.loading.set_visible(false);
        cancel(&self.pending_click);
        cancel(&self.pending_seek);
        cancel(&self.hide_feedback);
        self.feedback.set_reveal_child(false);
    }

    fn idle(&self) {
        self.reset_playback();
        if self.previous_size.get().is_some() {
            self.toggle_compact();
        }
        self.window.unfullscreen();
        self.compact.set_sensitive(false);
        self.title.set_label("Player");
        self.controls.set_visible(false);
        self.show(
            "video-x-generic-symbolic",
            "Player",
            "Open a video or audio file to begin.",
            true,
        );
    }

    fn error(&self, message: &str) {
        if self.previous_size.get().is_some() {
            self.toggle_compact();
        }
        self.reset_playback();
        self.title.set_label("Player");
        self.compact.set_sensitive(false);
        self.controls.set_visible(false);
        self.window.unfullscreen();
        self.show(
            "dialog-warning-symbolic",
            "Unable to play media",
            message,
            true,
        );
    }

    fn toggle_compact(&self) {
        if let Some((w, h)) = self.previous_size.take() {
            self.window.set_default_size(w, h);
            self.controls.set_visible(self.loaded.get());
        } else if self.loaded.get() && !self.window.is_fullscreen() {
            self.previous_size
                .set(Some((self.window.width(), self.window.height())));
            self.controls.set_visible(false);
            self.window.unmaximize();
            self.window.set_default_size(420, 285);
        }
        let tip = if self.previous_size.get().is_some() {
            "Restore Player (P)"
        } else {
            "Enter Compact View (P)"
        };
        self.compact.set_tooltip_text(Some(tip));
        self.compact
            .update_property(&[gtk::accessible::Property::Label(tip)]);
    }

    fn toggle_fullscreen(&self) {
        if self.window.is_fullscreen() {
            self.window.unfullscreen()
        } else {
            self.window.fullscreen()
        }
    }

    fn command(&self, args: &[&str]) {
        if let Err(message) = self.engine.command(args) {
            self.error(&message);
        }
    }

    fn choose(&self, subtitles: bool) {
        let dialog = gtk::FileDialog::builder()
            .title(if subtitles {
                "Open subtitles"
            } else {
                "Open media"
            })
            .build();
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let Ok(file) = result {
                active(|p| {
                    if subtitles {
                        if let Some(path) = file.path() {
                            p.command(&["sub-add", &path.to_string_lossy(), "select"]);
                            p.command(&["set", "sub-visibility", "yes"]);
                        }
                    } else {
                        p.open(&[file]);
                    }
                });
            }
        });
    }

    fn open(&self, files: &[gio::File]) {
        if files.is_empty() {
            return;
        }
        self.reset_playback();
        self.loading.set_visible(true);
        self.loading.start();
        self.status.set_visible(false);
        self.controls.set_visible(false);
        for (i, file) in files.iter().enumerate() {
            let Some(path) = file.path() else {
                self.error("Choose a local file.");
                return;
            };
            self.command(&[
                "loadfile",
                &path.to_string_lossy(),
                if i == 0 { "replace" } else { "append-play" },
            ]);
        }
        self.command(&["set", "pause", "no"]);
    }

    fn resume(&self) {
        if self.eof.get() {
            self.seek(0., "absolute");
        }
        self.command(&["set", "pause", "no"]);
    }

    fn toggle(&self) {
        if !self.loaded.get() {
            self.choose(false);
        } else if self.paused.get() || self.eof.get() {
            self.resume();
            if !self.controls.bar.reveals_child() {
                self.flash("Playing");
            }
        } else {
            self.command(&["set", "pause", "yes"]);
            if !self.controls.bar.reveals_child() {
                self.flash("Paused");
            }
        }
    }

    fn flash(&self, text: &str) {
        cancel(&self.hide_feedback);
        self.controls.hide_preview();
        self.feedback_label.set_label(text);
        self.feedback.set_reveal_child(true);
        self.hide_feedback
            .replace(Some(glib::timeout_add_local_once(
                Duration::from_millis(950),
                || {
                    active(|p| {
                        p.hide_feedback.take();
                        p.feedback.set_reveal_child(false);
                    });
                },
            )));
    }

    fn toggle_mute(&self) {
        if self.loaded.get() {
            self.command(&["cycle", "mute"]);
            self.flash(if self.muted.get() { "Unmuted" } else { "Muted" });
        }
    }

    fn set_volume(&self, value: f64) {
        if self.loaded.get() {
            let value = value.clamp(0., 100.);
            if self.muted.get() && value > 0. {
                self.command(&["set", "mute", "no"]);
            }
            self.command(&["set", "volume", &value.to_string()]);
            self.flash(&format!("Volume  {value:.0}%"));
        }
    }

    // Follow the pointer immediately. Coalesce motion events before asking mpv
    // to decode an exact frame, and keep clock updates from fighting the thumb.
    fn scrub(&self, value: f64) {
        cancel(&self.pending_seek);
        let target = value.clamp(0., self.duration.get());
        self.controls.scrub_to(target);
        self.pending_seek.replace(Some(glib::timeout_add_local_once(
            Duration::from_millis(70),
            move || {
                active(|p| {
                    p.pending_seek.take();
                    p.seek(target, "absolute+exact");
                });
            },
        )));
    }

    fn seek(&self, seconds: f64, mode: &str) {
        cancel(&self.pending_seek);
        self.command(&["seek", &seconds.to_string(), mode]);
    }

    fn seek_to(&self, value: f64) {
        if self.duration.get() > 0. {
            self.seek(value, "absolute+exact");
            self.flash(&clock(value));
        }
    }

    fn jump(&self, seconds: f64) {
        self.seek(seconds, "relative+exact");
        let target = (self.position.get() + seconds).clamp(0., self.duration.get());
        self.flash(&format!("{seconds:+.0} s   {}", clock(target)));
    }

    // Keep MPRIS current even when the timeline is hidden. Catch up on reveal
    // so leaving fullscreen or compact view while paused shows the last seek.
    fn sync_position(&self) {
        if self.controls.bar.reveals_child() && self.pending_seek.borrow().is_none() {
            self.controls.set_position(self.position.get());
        }
    }

    fn drain(&self) {
        let mut changed = false;
        let mut seeked = false;
        while let Some(update) = self.engine.next() {
            changed |= !matches!(update, Update::Time(_) | Update::Restarted);
            match update {
                Update::Restarted => seeked = true,
                Update::Index(value) => self.index.set(value),
                Update::Count(value) => self.count.set(value),
                Update::Loaded => {
                    self.clear_pending();
                    self.loaded.set(true);
                    self.track.set(self.track.get() + 1);
                    self.compact.set_sensitive(true);
                    self.controls.set_visible(
                        self.previous_size.get().is_none() && !self.window.is_fullscreen(),
                    );
                    self.media_view();
                }
                Update::Error(message) => self.error(&message),
                Update::CommandError(message) => {
                    if self.loaded.get() {
                        a5os_ui::error_dialog("Could not complete the action", &message)
                            .present(Some(&self.window));
                    } else {
                        self.error(&message);
                    }
                }
                Update::Video(value) => {
                    self.has_video.set(value);
                    self.media_view();
                }
                Update::Title(text) => {
                    self.title.set_label(&text);
                    self.media_view();
                }
                Update::Paused(value) => {
                    self.paused.set(value);
                    self.play_icon();
                }
                Update::Eof(value) => {
                    self.eof.set(value);
                    self.play_icon();
                }
                Update::Muted(value) => {
                    self.muted.set(value);
                    self.controls.update_sound(value);
                }
                Update::Volume(value) => {
                    self.controls.volume.set_value(value);
                    self.controls.update_sound(self.muted.get());
                }
                Update::Time(value) => {
                    self.position.set(value);
                    self.sync_position();
                }
                Update::Duration(value) => {
                    self.duration.set(value);
                    self.controls.set_duration(value);
                    self.sync_position();
                }
            }
        }
        if changed {
            mpris::changed(self);
        }
        if seeked {
            mpris::seeked(self);
        }
    }

    fn media_view(&self) {
        if self.loaded.get() {
            if self.has_video.get() {
                self.status.set_visible(false);
            } else {
                self.show(
                    "audio-x-generic-symbolic",
                    "Now playing",
                    &self.title.label(),
                    false,
                );
            }
        }
    }

    fn play_icon(&self) {
        let (icon, label) = if self.eof.get() {
            ("view-refresh-symbolic", "Replay (Space)")
        } else if self.paused.get() {
            ("media-playback-start-symbolic", "Play (Space)")
        } else {
            ("media-playback-pause-symbolic", "Pause (Space)")
        };
        let play = &self.controls.play;
        play.set_icon_name(icon);
        play.set_tooltip_text(Some(label));
        play.update_property(&[gtk::accessible::Property::Label(label)]);
    }
}

fn show(app: &gtk::Application, files: &[gio::File]) {
    if ACTIVE.with_borrow(Option::is_none) {
        let engine = match Engine::new() {
            Ok(engine) => engine,
            Err(error) => {
                let window = gtk::ApplicationWindow::builder()
                    .application(app)
                    .title("Player")
                    .build();
                a5os_ui::style_window(&window);
                window.set_child(Some(&a5os_ui::empty_state(
                    "dialog-error-symbolic",
                    "Player couldn't start",
                    &error,
                )));
                window.present();
                return;
            }
        };
        let player = Rc::new(Player::new(app, engine));
        if let Some(bus) = &player.bus
            && let Err(error) = mpris::register(bus)
        {
            eprintln!("Media keys unavailable: {error}");
        }
        ACTIVE.set(Some(player));
    }
    active(|p| {
        p.window.present();
        if !files.is_empty() {
            p.open(files);
        }
    });
}

fn main() -> glib::ExitCode {
    // libmpv requires LC_NUMERIC=C even in locales that use decimal commas.
    gtk::disable_setlocale();
    let app = gtk::Application::builder()
        .application_id("org.a5os.Player")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(|_| {
        a5os_appearance::init();
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(|app| show(app, &[]));
    app.connect_open(|app, files, _| show(app, files));
    app.connect_shutdown(|_| ACTIVE.set(None));
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn elapsed_time_uses_hours_only_when_needed() {
        assert_eq!(clock(-1.), "0:00");
        assert_eq!(clock(59.99), "0:59");
        assert_eq!(clock(60.), "1:00");
        assert_eq!(clock(3599.8), "59:59");
        assert_eq!(clock(3661.), "1:01:01");
    }
}

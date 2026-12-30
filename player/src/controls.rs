//! Playback controls and pointer feedback. The decoder owns the actual position.
use super::{Player, action, active, clock};
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    glib,
    prelude::*,
};

pub struct Controls {
    pub bar: gtk::Revealer,
    seek: gtk::Scale,
    elapsed: gtk::Label,
    total: gtk::Label,
    pub play: gtk::Button,
    mute: gtk::Button,
    pub volume: gtk::Scale,
    pub shortcuts: gtk::MenuButton,
    preview: gtk::Label,
}

impl Controls {
    pub fn new(overlay: &gtk::Overlay) -> Self {
        let bar = gtk::Box::new(Vertical, 0);
        bar.add_css_class("player-controls");

        let timeline = gtk::Box::new(Horizontal, 4);
        let elapsed = gtk::Label::new(Some("0:00"));
        let total = gtk::Label::new(Some("0:00"));
        elapsed.add_css_class("numeric");
        total.add_css_class("numeric");
        total.add_css_class("a5os-muted");
        let seek = gtk::Scale::with_range(Horizontal, 0., 1., 1.);
        seek.set_hexpand(true);
        seek.set_sensitive(false);
        seek.update_property(&[gtk::accessible::Property::Label("Playback position")]);
        seek.connect_change_value(|_, _, value| {
            active(|p| p.scrub(value));
            glib::Propagation::Stop
        });
        let preview = seek_preview(overlay, &seek);
        timeline.append(&elapsed);
        timeline.append(&seek);
        timeline.append(&total);
        bar.append(&timeline);

        let row = gtk::CenterBox::new();
        let audio = gtk::Box::new(Horizontal, 0);
        let mute = action("audio-volume-high-symbolic", "Mute (M)", "win.mute");
        let volume = gtk::Scale::with_range(Horizontal, 0., 100., 1.);
        volume.set_width_request(78);
        volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
        volume.connect_change_value(|_, _, value| {
            active(|p| p.set_volume(value));
            glib::Propagation::Proceed
        });
        audio.append(&mute);
        audio.append(&volume);
        row.set_start_widget(Some(&audio));

        let transport = gtk::Box::new(Horizontal, 6);
        let play = action("media-playback-start-symbolic", "Play (Space)", "win.play");
        play.set_css_classes(&[
            "circular",
            "suggested-action",
            "a5os-primary",
            "player-toggle",
        ]);
        transport.append(&action(
            "media-seek-backward-symbolic",
            "Seek Back 10 Seconds (←)",
            "win.back",
        ));
        transport.append(&play);
        transport.append(&action(
            "media-seek-forward-symbolic",
            "Seek Forward 10 Seconds (→)",
            "win.forward",
        ));
        row.set_center_widget(Some(&transport));

        let options = gtk::Box::new(Horizontal, 2);
        let shortcuts = shortcuts_menu();
        options.append(&subtitles_menu());
        options.append(&shortcuts);
        row.set_end_widget(Some(&options));
        bar.append(&row);
        Self {
            bar: a5os_appearance::motion::revealer(&bar, gtk::RevealerTransitionType::SlideUp),
            seek,
            elapsed,
            total,
            play,
            mute,
            volume,
            shortcuts,
            preview,
        }
    }

    pub fn update_sound(&self, muted: bool) {
        let volume = self.volume.value();
        let icon = if muted || volume == 0. {
            "audio-volume-muted-symbolic"
        } else if volume < 34. {
            "audio-volume-low-symbolic"
        } else if volume < 67. {
            "audio-volume-medium-symbolic"
        } else {
            "audio-volume-high-symbolic"
        };
        let label = if muted { "Unmute (M)" } else { "Mute (M)" };
        self.mute.set_icon_name(icon);
        self.mute.set_tooltip_text(Some(label));
        self.mute
            .update_property(&[gtk::accessible::Property::Label(label)]);
    }

    pub fn set_visible(&self, visible: bool) {
        self.bar.set_reveal_child(visible);
        if !visible {
            self.hide_preview();
        }
    }

    pub fn hide_preview(&self) {
        self.preview.set_visible(false);
    }

    pub fn set_duration(&self, duration: f64) {
        self.total.set_label(&clock(duration));
        self.seek.set_sensitive(duration > 0.);
        self.seek.set_range(0., duration.max(0.1));
        self.elapsed
            .set_width_chars(self.total.label().len() as i32);
    }

    pub fn scrub_to(&self, target: f64) {
        self.set_position(target);
        if self.preview.is_visible() {
            self.preview.set_label(&clock(target));
        }
    }

    pub fn set_position(&self, position: f64) {
        if self.seek.value() as u64 != position as u64 {
            self.elapsed.set_label(&clock(position));
        }
        self.seek.set_value(position);
    }
}

fn seek_preview(overlay: &gtk::Overlay, seek: &gtk::Scale) -> gtk::Label {
    let preview = gtk::Label::builder()
        .halign(Align::Start)
        .valign(Align::End)
        .margin_bottom(8)
        .css_classes(["osd", "numeric", "player-feedback"])
        .can_target(false)
        .visible(false)
        .build();
    overlay.add_overlay(&preview);
    let motion = gtk::EventControllerMotion::new();
    let parent = overlay.downgrade();
    motion.connect_motion(move |motion, x, _| {
        let Some(overlay) = parent.upgrade() else {
            return;
        };
        let Some(scale) = motion.widget().and_downcast::<gtk::Scale>() else {
            return;
        };
        let rect = scale.range_rect();
        let (start, end) = scale.slider_range();
        let Some(point) = scale.compute_point(&overlay, &gtk::graphene::Point::new(x as f32, 0.))
        else {
            return;
        };
        let rtl = scale.direction() == gtk::TextDirection::Rtl;
        let fraction = ((x - rect.x() as f64) / rect.width().max(1) as f64).clamp(0., 1.);
        let from_start = if rtl { 1. - fraction } else { fraction };
        active(|p| {
            p.feedback.set_reveal_child(false);
            let label = &p.controls.preview;
            // The pointer can grab the thumb off-center. Keep its time
            // accurate when the drag ends without another motion event.
            let position = if (start..=end).contains(&(x as i32))
                || motion
                    .current_event_state()
                    .contains(gtk::gdk::ModifierType::BUTTON1_MASK)
            {
                scale.value()
            } else {
                from_start * p.duration.get()
            };
            label.set_label(&clock(position));
            label.set_visible(true);
            let width = label.measure(Horizontal, -1).1 - label.margin_start();
            let x = if rtl {
                overlay.width() - point.x() as i32
            } else {
                point.x() as i32
            };
            label.set_margin_start((x - width / 2).clamp(0, (overlay.width() - width).max(0)));
        });
    });
    motion.connect_leave(|_| active(|p| p.controls.preview.set_visible(false)));
    seek.add_controller(motion);
    preview
}

fn shortcuts_menu() -> gtk::MenuButton {
    let button = a5os_ui::menu_button(
        "input-keyboard-symbolic",
        "Show Keyboard Shortcuts (Ctrl+/)",
    );
    let list = gtk::Box::new(Vertical, 6);
    list.set_margin_start(8);
    list.set_margin_end(8);
    list.set_margin_top(6);
    list.set_margin_bottom(6);
    let heading = gtk::Label::new(Some("Keyboard Shortcuts"));
    heading.add_css_class("heading");
    list.append(&heading);
    for (name, keys) in [
        ("Play or pause", "space"),
        ("Seek 10 seconds", "Left Right"),
        ("Go to start", "Home"),
        ("Jump to 0–90%", "0...9"),
        ("Volume", "Down Up"),
        ("Mute", "m"),
        ("Subtitles", "s"),
        ("Compact view", "p"),
        ("Fullscreen", "f"),
        ("Leave view", "Escape"),
        ("Open media", "<Control>o"),
        ("Quit", "<Control>q"),
    ] {
        let row = gtk::Box::new(Horizontal, 20);
        let label = gtk::Label::builder()
            .label(name)
            .halign(Align::Start)
            .hexpand(true)
            .build();
        row.append(&label);
        row.append(&adw::ShortcutLabel::new(keys));
        list.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&list)
        .build();
    let popover = gtk::Popover::new();
    popover.add_css_class("a5os-popover");
    popover.set_child(Some(&scroll));
    button.set_popover(Some(&popover));
    button
}

fn subtitles_menu() -> gtk::MenuButton {
    let subs = a5os_ui::menu_button(
        "media-view-subtitles-symbolic",
        "Choose Subtitles (S to toggle)",
    );
    let popover = gtk::Popover::new();
    popover.add_css_class("a5os-popover");
    popover.add_css_class("a5os-actions");
    let options = gtk::Box::new(Vertical, 0);
    for (text, handler) in [
        (
            "Show or hide subtitles",
            (|p: &Player| p.command(&["cycle", "sub-visibility"])) as fn(&Player),
        ),
        ("Next subtitle track", |p| p.command(&["cycle", "sub"])),
        ("Open subtitles…", |p| p.choose(true)),
    ] {
        let item = gtk::Button::with_label(text);
        item.add_css_class("flat");
        let weak = popover.downgrade();
        item.connect_clicked(move |_| {
            if let Some(menu) = weak.upgrade() {
                menu.popdown();
            }
            active(handler);
        });
        options.append(&item);
    }
    popover.set_child(Some(&options));
    subs.set_popover(Some(&popover));
    subs
}

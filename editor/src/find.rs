use gtk::{
    Orientation::{Horizontal, Vertical},
    gdk::{Key, ModifierType},
    gio, glib,
    prelude::*,
};

use super::{Editor, button};

pub struct Find {
    pub panel: gtk::Revealer,
    query: gtk::Entry,
    replacement: gtk::Entry,
    replace_row: gtk::Revealer,
    feedback: gtk::Label,
    pending: std::cell::Cell<Option<glib::SourceId>>,
    reveal: std::cell::Cell<Option<glib::SourceId>>,
}

impl Find {
    pub fn new() -> Self {
        let panel = gtk::Box::new(Vertical, 0);
        panel.add_css_class("a5os-toolbar");
        let row = gtk::Box::new(Horizontal, 6);
        let query = gtk::Entry::builder()
            .placeholder_text("Find text")
            .tooltip_text("Find exact text")
            .width_chars(3)
            .hexpand(true)
            .build();
        query.update_property(&[gtk::accessible::Property::Label("Find text")]);
        let feedback = gtk::Label::builder()
            .css_classes(["a5os-caption"])
            .margin_top(6)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        row.append(&query);
        feedback.set_xalign(0.);
        feedback.set_visible(false);
        row.append(&button(
            "go-up-symbolic",
            "Previous Match (Shift+F3)",
            "win.previous",
        ));
        row.append(&button("go-down-symbolic", "Next Match (F3)", "win.next"));
        row.append(&button(
            "edit-find-replace-symbolic",
            "Toggle Replace",
            "win.toggle-replace",
        ));
        row.append(&button(
            "window-close-symbolic",
            "Close Find (Escape)",
            "win.hide-find",
        ));
        let replace_row = gtk::Box::new(Horizontal, 6);
        replace_row.set_margin_top(6);
        let replacement = gtk::Entry::builder()
            .placeholder_text("With")
            .tooltip_text("Replace with")
            .width_chars(3)
            .hexpand(true)
            .build();
        replacement.update_property(&[gtk::accessible::Property::Label("Replace with")]);
        replace_row.append(&replacement);
        for (label, action) in [
            ("Replace", "win.replace-one"),
            ("Replace All", "win.replace-all"),
        ] {
            let b = gtk::Button::with_label(label);
            b.set_action_name(Some(action));
            replace_row.append(&b);
        }
        let replace_row =
            a5os_appearance::motion::revealer(&replace_row, gtk::RevealerTransitionType::SlideDown);
        panel.append(&row);
        panel.append(&replace_row);
        panel.append(&feedback);
        Self {
            panel: a5os_appearance::motion::revealer(
                &panel,
                gtk::RevealerTransitionType::SlideDown,
            ),
            query,
            replacement,
            replace_row,
            feedback,
            pending: Default::default(),
            reveal: Default::default(),
        }
    }

    fn cancel_search(&self) {
        if let Some(id) = self.reveal.take() {
            id.remove();
        }
        if let Some(id) = self.pending.take() {
            id.remove();
        }
    }

    fn message(&self, message: &str) {
        self.feedback.set_label(message);
        self.feedback.set_visible(!message.is_empty());
        if !message.is_empty() && self.panel.reveals_child() {
            self.feedback
                .announce(message, gtk::AccessibleAnnouncementPriority::Low);
        }
    }
}

impl Editor {
    pub fn setup_find(self: &std::rc::Rc<Self>) {
        self.action("find", &["<Control>f"], |e| e.show_find(false));
        self.action("replace", &["<Control>h"], |e| e.show_find(true));
        self.action("toggle-replace", &[], |e| {
            let show = !e.find.replace_row.reveals_child();
            e.find.replace_row.set_reveal_child(show);
            if show {
                e.find.replacement.grab_focus();
            } else {
                e.find.query.grab_focus_without_selecting();
            }
        });
        self.action("hide-find", &["Escape"], |e| {
            e.find.cancel_search();
            e.find.message("");
            e.find.panel.set_reveal_child(false);
            e.view.grab_focus();
        });
        self.action("next", &["F3", "<Control>g"], |e| e.search(false, false));
        self.action("previous", &["<Shift>F3", "<Control><Shift>g"], |e| {
            e.search(true, false)
        });
        self.action("replace-one", &[], |e| e.replace(false));
        self.action("replace-all", &[], |e| e.replace(true));
        let e = self;
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            e,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                let modifiers = state & gtk::accelerator_get_default_mod_mask();
                if matches!(key, Key::Return | Key::KP_Enter)
                    && modifiers == ModifierType::SHIFT_MASK
                {
                    e.search(true, false);
                    return glib::Propagation::Stop;
                }
                if key == Key::Tab && modifiers.is_empty() && e.find.replace_row.reveals_child() {
                    e.find.replacement.grab_focus();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        self.find.query.add_controller(keys);
        let back = gtk::EventControllerKey::new();
        back.set_propagation_phase(gtk::PropagationPhase::Capture);
        back.connect_key_pressed(glib::clone!(
            #[weak]
            e,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                if matches!(key, Key::Tab | Key::ISO_Left_Tab)
                    && state & gtk::accelerator_get_default_mod_mask() == ModifierType::SHIFT_MASK
                {
                    e.find.query.grab_focus_without_selecting();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        self.find.replacement.add_controller(back);
        self.find.query.connect_changed(glib::clone!(
            #[weak]
            e,
            move |_| {
                // Let the entry finish releasing the primary selection before
                // selecting a match. Coalesce typing for larger documents.
                e.find.cancel_search();
                let delay = if e.buffer.char_count() > 128 * 1024 {
                    140
                } else {
                    0
                };
                e.find.pending.set(Some(glib::timeout_add_local_once(
                    std::time::Duration::from_millis(delay),
                    glib::clone!(
                        #[weak]
                        e,
                        move || {
                            e.find.pending.take();
                            e.search(false, true);
                        }
                    ),
                )));
            }
        ));
        self.find.query.connect_activate(glib::clone!(
            #[weak]
            e,
            move |_| e.search(false, false)
        ));
        self.find.replacement.connect_activate(glib::clone!(
            #[weak]
            e,
            move |_| e.replace(false)
        ));
    }

    fn show_find(&self, replace: bool) {
        self.find.replace_row.set_reveal_child(replace);
        self.find.panel.set_reveal_child(true);
        if let Some((a, b)) = self.buffer.selection_bounds()
            && a.line() == b.line()
            && b.offset() - a.offset() < 1024
        {
            self.find.query.set_text(&self.buffer.text(&a, &b, true));
            self.find.cancel_search();
        }
        self.find.query.grab_focus();
        self.find.query.select_region(0, -1);
    }

    fn reveal_match(self: &std::rc::Rc<Self>, start: &gtk::TextIter) {
        // While GTK lays out a new file, thousands of unmeasured lines can
        // share a single y coordinate. An animated scroll to it lands short.
        let y = self.view.iter_location(start).y();
        if start.line() <= self.view.line_at_y(y.saturating_sub(1)).0.line() + 1 {
            self.view
                .scroll_to_mark(&self.buffer.selection_bound(), 0.1, false, 0., 0.);
            return;
        }
        // Run once below GTK's layout priority, without polling or blocking input.
        let offset = start.offset();
        let cursor = self.buffer.cursor_position();
        let revision = self.revision.get();
        let e = self;
        self.find.reveal.set(Some(glib::idle_add_local_full(
            glib::Priority::LOW,
            glib::clone!(
                #[weak]
                e,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    e.find.reveal.take();
                    let b = &e.buffer;
                    if e.revision.get() == revision
                        && b.cursor_position() == cursor
                        && b.iter_at_mark(&b.selection_bound()).offset() == offset
                    {
                        e.view
                            .scroll_to_mark(&b.selection_bound(), 0.1, false, 0., 0.);
                    }
                    glib::ControlFlow::Break
                }
            ),
        )));
    }

    fn search(self: &std::rc::Rc<Self>, reverse: bool, include_current: bool) {
        self.find.cancel_search();
        if !self.find.panel.reveals_child() {
            self.show_find(false);
            return;
        }
        let text = self.find.query.text();
        self.find.message("");
        let b = &self.buffer;
        if text.is_empty() {
            return;
        }
        let cursor = b.cursor_position();
        let anchor = b.iter_at_mark(&b.selection_bound()).offset();
        let origin = if reverse || include_current {
            cursor.min(anchor)
        } else {
            cursor.max(anchor)
        };
        let width = text.chars().count() as i32;
        let mut ranges = search_ranges(b.char_count(), origin, width, reverse);
        let revision = self.revision.get();
        let mut step = move |e: &std::rc::Rc<Self>| {
            let b = &e.buffer;
            let started = std::time::Instant::now();
            for range in &mut ranges {
                while range.start < range.end {
                    if let Some(offset) = search_window(b, range, &text, width, reverse) {
                        let start = b.iter_at_offset(offset);
                        b.select_range(&b.iter_at_offset(offset + width), &start);
                        e.reveal_match(&start);
                        return glib::ControlFlow::Break;
                    }
                    if started.elapsed() >= std::time::Duration::from_millis(3) {
                        return glib::ControlFlow::Continue;
                    }
                }
            }
            b.place_cursor(&b.iter_at_offset(cursor));
            e.find.message("No matches");
            glib::ControlFlow::Break
        };
        // Finish nearby matches immediately. Yield to input during long scans,
        // keeping only offsets across callbacks, never invalidated GTK iterators.
        if step(self).is_continue() {
            let e = self;
            self.find.pending.set(Some(glib::timeout_add_local(
                std::time::Duration::from_millis(1),
                glib::clone!(
                    #[weak]
                    e,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        let b = &e.buffer;
                        if e.revision.get() != revision
                            || b.cursor_position() != cursor
                            || b.iter_at_mark(&b.selection_bound()).offset() != anchor
                            || step(&e).is_break()
                        {
                            e.find.pending.take();
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    }
                ),
            )));
        }
    }

    fn replace(self: &std::rc::Rc<Self>, all: bool) {
        let query = self.find.query.text();
        let to = self.find.replacement.text();
        if self.busy.get() || query.is_empty() || query == to {
            return;
        }
        self.find.cancel_search();
        let b = &self.buffer;
        if all {
            let (start, end) = b.bounds();
            let text = b.text(&start, &end, true);
            let revision = self.revision.get();
            let e = self;
            self.busy.set(true);
            glib::spawn_future_local(glib::clone!(
                #[strong]
                e,
                async move {
                    let result = gio::spawn_blocking(move || replace_all(&text, &query, &to)).await;
                    e.busy.set(false);
                    if revision != e.revision.get() {
                        e.find.message("Document changed. Try again.");
                        return;
                    }
                    match result {
                        Ok(Ok((count, result))) => {
                            if let Some(text) = result {
                                e.replace_document(&text);
                            }
                            e.find.message(&format!("{count} replaced"));
                        }
                        Ok(Err(message)) => e.find.message(message),
                        Err(_) => e.find.message("Could not replace text"),
                    }
                }
            ));
            return;
        }
        if let Some((start, end)) = b.selection_bounds()
            && b.text(&start, &end, true) == query
        {
            self.replace_range(start, end, &to);
        }
        self.search(false, false);
    }
}

// Split candidate start positions, not the text itself. Include the tail of
// the last possible match in each read, even across a chunk or wrap boundary.
fn search_ranges(len: i32, origin: i32, width: i32, reverse: bool) -> [std::ops::Range<i32>; 2] {
    let count = (len - width + 1).max(0);
    let pivot = if reverse { origin - width + 1 } else { origin }.clamp(0, count);
    if reverse {
        [0..pivot, pivot..count]
    } else {
        [pivot..count, 0..pivot]
    }
}

fn search_window(
    b: &gtk::TextBuffer,
    range: &mut std::ops::Range<i32>,
    query: &str,
    width: i32,
    reverse: bool,
) -> Option<i32> {
    // Split at lines: repeatedly indexing into a long UTF-8 line is quadratic.
    const LINES: i32 = 2048;
    let (a, z) = if reverse {
        let end = b.iter_at_offset(range.end + width - 1);
        let line = b.iter_at_offset(range.end).line();
        let boundary = b.iter_at_line((line - LINES).max(0)).unwrap();
        range.end = boundary.offset().max(range.start);
        (b.iter_at_offset(range.end), end)
    } else {
        let start = b.iter_at_offset(range.start);
        let boundary = b
            .iter_at_line(start.line() + LINES)
            .map_or(range.end, |i| i.offset());
        range.start = boundary.min(range.end);
        (start, b.iter_at_offset(range.start + width - 1))
    };
    let text = b.slice(&a, &z, true);
    let byte = if reverse {
        text.rfind(query)
    } else {
        text.find(query)
    }?;
    Some(a.offset() + text[..byte].chars().count() as i32)
}

fn replace_all(text: &str, query: &str, to: &str) -> Result<(usize, Option<String>), &'static str> {
    let count = text.matches(query).count();
    if count
        .saturating_mul(to.len())
        .saturating_add(text.len() - count * query.len())
        > 32 * 1024 * 1024
    {
        return Err("Result too large");
    }
    Ok((count, (count > 0).then(|| text.replace(query, to))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a private GTK display and A5OS_EDITOR_FIXTURE=1"]
    fn distant_match_survives_initial_layout() {
        assert_eq!(std::env::var("A5OS_EDITOR_FIXTURE").as_deref(), Ok("1"));
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let e = Editor::new(&app, None);
        let context = glib::MainContext::default();
        let wait = |ready: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !ready() {
                assert!(
                    start.elapsed().as_secs() < 10,
                    "Match stayed outside the viewport"
                );
                context.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        wait(&|| e.view.height() > 0);
        let b = &e.buffer;
        b.set_text(&("row\n".repeat(60_000) + "needle"));
        b.place_cursor(&b.start_iter());
        e.show_find(false);
        e.find.query.set_text("needle");
        e.search(false, true);
        wait(&|| {
            let Some((start, _)) = b.selection_bounds() else {
                return false;
            };
            let y = e.view.iter_location(&start).y();
            let rect = e.view.visible_rect();
            start.line() == 60_000
                && e.view.line_at_y(y - 1).0.line() == 59_999
                && y >= rect.y()
                && y < rect.y() + rect.height()
        });
        e.window.destroy();
    }

    #[test]
    fn wrap_checks_each_possible_start_once_including_overlaps() {
        // A three-character query has four possible starts in six characters.
        // In reverse, only the first match can end at or before cursor 3.
        assert_eq!(search_ranges(6, 3, 3, false), [3..4, 0..3]);
        assert_eq!(search_ranges(6, 3, 3, true), [0..1, 1..4]);
        assert_eq!(search_ranges(6, 0, 3, false), [0..4, 0..0]);
        assert_eq!(search_ranges(6, 6, 3, true), [0..4, 4..4]);
        assert_eq!(search_ranges(2, 1, 3, true), [0..0, 0..0]);
    }

    #[test]
    fn replace_all_is_literal_and_bounded() {
        assert_eq!(replace_all("ααβ", "α", "αβ"), Ok((2, Some("αβαββ".into()))));
        assert_eq!(replace_all("abc", "z", ""), Ok((0, None)));
        assert!(replace_all(&"a".repeat(8193), "a", &"b".repeat(4096)).is_err());
    }
}

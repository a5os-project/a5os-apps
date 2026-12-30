//! Keep the document count off the cursor movement path. Only read a
//! bounded range after typing or extending a selection has settled.
use super::Editor;
use gtk::{glib, prelude::*};
use std::rc::Rc;

fn count(text: &str) -> usize {
    text.split_whitespace()
        .filter(|part| part.contains(char::is_alphanumeric))
        .count()
}

impl Editor {
    pub fn setup_words(self: &Rc<Self>) {
        let e = self;
        self.buffer.connect_changed(glib::clone!(
            #[weak]
            e,
            move |_| e.schedule_count()
        ));
        self.buffer.connect_has_selection_notify(glib::clone!(
            #[weak]
            e,
            move |_| e.schedule_count()
        ));
        self.buffer.connect_cursor_position_notify(glib::clone!(
            #[weak]
            e,
            move |b| {
                if b.has_selection() {
                    e.schedule_count();
                }
            }
        ));
        self.schedule_count();
    }

    fn schedule_count(self: &Rc<Self>) {
        if let Some(id) = self.count_pending.take() {
            id.remove();
        }
        let e = self;
        self.count_pending.set(Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(180),
            glib::clone!(
                #[weak]
                e,
                move || {
                    e.count_pending.take();
                    let selected = e.buffer.selection_bounds();
                    let (start, end) = selected.unwrap_or_else(|| e.buffer.bounds());
                    if end.offset() - start.offset() > 128 * 1024 {
                        e.count.set_label("");
                        return;
                    }
                    let n = count(&e.buffer.text(&start, &end, true));
                    let unit = if n == 1 { "word" } else { "words" };
                    let suffix = if selected.is_some() { " selected" } else { "" };
                    e.count.set_label(&format!("{n} {unit}{suffix}"));
                }
            ),
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_words_without_markdown_bullets_or_punctuation() {
        assert_eq!(count(""), 0);
        assert_eq!(count("# Café\n\n- We're co-writing…\n- 42 — 東京"), 5);
    }
}

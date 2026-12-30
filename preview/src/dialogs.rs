use crate::{Edit, Viewer, document};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

impl Viewer {
    pub fn choose_file(self: &Rc<Self>, export: bool) {
        let window = self.window.upgrade().unwrap();
        let dialog = gtk::FileDialog::new();
        let filter = gtk::FileFilter::new();
        if export {
            let state = self.state.borrow();
            let stem = state.path.file_stem().unwrap_or_default().to_string_lossy();
            let suffix = if state.pages.is_some() {
                format!("Page {}", state.page)
            } else {
                "Copy".into()
            };
            dialog.set_title("Export PNG Copy");
            dialog.set_initial_name(Some(&format!("{stem} – {suffix}.png")));
            if let Some(parent) = state.path.parent() {
                dialog.set_initial_folder(Some(&gio::File::for_path(parent)));
            }
            filter.set_name(Some("PNG Image"));
            filter.add_mime_type("image/png");
        } else {
            dialog.set_title("Open Image or PDF");
            filter.set_name(Some("Images and PDFs"));
            let desktop = include_str!("../data/org.a5os.Preview.desktop");
            let types = desktop
                .lines()
                .find_map(|line| line.strip_prefix("MimeType="))
                .unwrap();
            for mime in types.split_terminator(';') {
                filter.add_mime_type(mime);
            }
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            let result = if export {
                dialog.save_future(Some(&window)).await
            } else {
                dialog.open_future(Some(&window)).await
            };
            match result {
                Ok(file) if export => {
                    let Some(path) = file.path() else {
                        return viewer.error("Choose a local destination.");
                    };
                    let image = viewer.state.borrow().image.clone().unwrap();
                    let hold = window.application().unwrap().hold();
                    viewer.work(
                        move || image.export(&path),
                        move |viewer, ()| {
                            drop(hold);
                            viewer.state.borrow_mut().dirty = false;
                            viewer
                                .overlay
                                .add_toast(adw::Toast::new("PNG copy exported"));
                        },
                    );
                }
                Ok(file) => viewer.open_file(&file),
                Err(error)
                    if error.matches(gtk::DialogError::Dismissed)
                        || error.matches(gtk::DialogError::Cancelled) => {}
                Err(error) => viewer.error(error.message()),
            }
        });
    }

    pub fn resize(self: &Rc<Self>) {
        let window = self.window.upgrade().unwrap();
        let image = self.state.borrow().image.clone().unwrap();
        let ratio = image.height as f64 / image.width as f64;
        let width = gtk::SpinButton::with_range(
            1.,
            (document::MAX_SIDE as f64 / ratio.max(1.)).floor(),
            1.,
        );
        width.set_value(image.width as f64);
        width.set_numeric(true);
        width.set_activates_default(true);
        let dialog = adw::AlertDialog::new(
            Some("Resize Image"),
            Some("Set the width in pixels. The height adjusts to preserve proportions."),
        );
        dialog.set_extra_child(Some(&width));
        dialog.set_focus(Some(&width));
        dialog.set_close_response("cancel");
        dialog.add_responses(&[("cancel", "Cancel"), ("resize", "Resize")]);
        dialog.set_response_appearance("resize", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("resize"));
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&window)).await == "resize" {
                width.update();
                viewer.edit(Edit::Resize(width.value_as_int()));
            }
        });
    }

    pub fn show_text(&self, text: String) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let dialog = adw::AlertDialog::new(Some("Recognized Text"), None);
        let view = gtk::TextView::builder()
            .editable(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(12)
            .bottom_margin(12)
            .left_margin(12)
            .right_margin(12)
            .build();
        view.buffer().set_text(&text);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .min_content_height(200)
            .build();
        dialog.set_extra_child(Some(&scroller));
        dialog.add_responses(&[("close", "Close"), ("copy", "Copy Text")]);
        dialog.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&window)).await == "copy" {
                window.clipboard().set_text(&text);
            }
        });
    }

    pub fn jump(self: &Rc<Self>) {
        let window = self.window.upgrade().unwrap();
        let state = self.state.borrow();
        let count = state.pages.unwrap();
        let page = gtk::Entry::builder()
            .text(state.page.to_string())
            .input_purpose(gtk::InputPurpose::Digits)
            .activates_default(true)
            .build();
        page.update_property(&[gtk::accessible::Property::Label("Page number")]);
        let dialog = adw::AlertDialog::new(
            Some("Go to Page"),
            Some(&format!("Enter a page number from 1 to {count}.")),
        );
        dialog.set_extra_child(Some(&page));
        dialog.set_focus(Some(&page));
        dialog.set_close_response("cancel");
        dialog.add_responses(&[("cancel", "Cancel"), ("go", "Go")]);
        dialog.set_response_appearance("go", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("go"));
        let weak = dialog.downgrade();
        page.connect_changed(move |entry| {
            if let Some(dialog) = weak.upgrade() {
                dialog.set_response_enabled("go", page_number(&entry.text(), count).is_some());
            }
        });
        page.select_region(0, -1);
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&window)).await == "go"
                && let Some(number) = page_number(&page.text(), count)
            {
                viewer.go_to_page(number);
            }
        });
    }

    pub fn confirm_discard(self: &Rc<Self>, next: Option<u32>) {
        let window = self.window.upgrade().unwrap();
        let dialog = a5os_ui::confirm_discard(
            "Discard Changes?",
            "Export a PNG copy to keep your edits. The original file is unchanged.",
        );
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&window)).await == "discard" {
                if let Some(page) = next {
                    // Only a successful load may clear the current page's edits.
                    viewer.load_page(page);
                } else {
                    viewer.state.borrow_mut().dirty = false;
                    window.close();
                }
            }
        });
    }
}

fn page_number(input: &str, count: u32) -> Option<u32> {
    input
        .trim()
        .parse()
        .ok()
        .filter(|n| (1..=count).contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_accepts_only_existing_pages() {
        assert_eq!(page_number(" 1 ", 12), Some(1));
        assert_eq!(page_number("12", 12), Some(12));
        for input in ["", "0", "13", "-1", "3.5", "4294967296"] {
            assert_eq!(page_number(input, 12), None);
        }
    }
}

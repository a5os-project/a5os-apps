//! Choose one layout or input method from several hundred. The list view
//! creates rows only for what is on screen.
use super::{
    catalog::{Catalog, Entry, Kind},
    sources::Source,
};
use crate::widgets::error;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::Cell, ffi::OsStr, rc::Rc};

const VIEWER: &str = "tecla";

/// GNOME's layout viewer comes with Shell. It only takes XKB layouts.
pub fn viewable(source: &Source) -> bool {
    source.0 == "xkb" && glib::find_program_in_path(VIEWER).is_some()
}

pub fn view(parent: &impl IsA<gtk::Widget>, source: &Source) {
    let args = [OsStr::new(VIEWER), OsStr::new(&source.1)];
    if let Err(err) = gio::Subprocess::newv(&args, gio::SubprocessFlags::NONE) {
        error(parent, "Could not show the layout", &err.to_string());
    }
}

/// Settings leaves software installation to the person.
pub fn explain_missing(parent: &impl IsA<gtk::Widget>, name: &str, package: &str) {
    let dialog = adw::AlertDialog::new(
        Some(&format!("{name} is not installed")),
        Some(
            "Run this command in Terminal, then sign out and back in. After that you can add it here.",
        ),
    );
    let command = format!("sudo apt install {package}");
    let label = gtk::Label::builder()
        .label(&command)
        .css_classes(["monospace"])
        .selectable(true)
        .wrap(true)
        .build();
    dialog.set_extra_child(Some(&label));
    dialog.add_responses(&[("close", "Close"), ("copy", "Copy Command")]);
    dialog.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("copy"));
    dialog.set_close_response("close");
    dialog.connect_response(Some("copy"), move |_, _| {
        if let Some(display) = gtk::gdk::Display::default() {
            display.clipboard().set_text(&command);
        }
    });
    dialog.present(Some(parent));
}

struct Row {
    title: gtk::Label,
    detail: gtk::Label,
    /// "Added", or "Enter" for the match that Enter takes.
    hint: gtk::Label,
    view: gtk::Button,
}

impl Row {
    fn new() -> (gtk::Box, Self) {
        let title = gtk::Label::builder().xalign(0.).wrap(true).build();
        let detail = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .css_classes(["a5os-caption", "a5os-muted"])
            .build();
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        text.append(&title);
        text.append(&detail);
        let hint = gtk::Label::builder()
            .css_classes(["a5os-caption", "a5os-muted"])
            .build();
        let view = a5os_ui::button("input-keyboard-symbolic", "Show Layout");
        view.set_valign(gtk::Align::Center);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        content.append(&text);
        content.append(&hint);
        content.append(&view);
        let row = Self {
            title,
            detail,
            hint,
            view,
        };
        (content, row)
    }

    fn of(item: &gtk::ListItem) -> Option<Self> {
        let content = item.child()?;
        let text = content.first_child()?;
        let hint = text.next_sibling()?;
        Some(Self {
            title: text.first_child()?.downcast().ok()?,
            detail: text.last_child()?.downcast().ok()?,
            view: hint.next_sibling()?.downcast().ok()?,
            hint: hint.downcast().ok()?,
        })
    }

    /// Returns the text for a screen reader.
    fn show(&self, entry: &Entry, hint: &str, viewer: bool) -> String {
        let mut detail = entry.detail.clone();
        if entry.suggested {
            let gap = if detail.is_empty() { "" } else { " · " };
            detail = format!("Suggested{gap}{detail}");
        }
        self.title.set_label(&entry.name);
        self.detail.set_label(&detail);
        self.detail.set_visible(!detail.is_empty());
        self.hint.set_label(hint);
        self.hint.set_visible(!hint.is_empty());
        self.view.set_visible(viewer && entry.kind == Kind::Layout);
        [&*entry.name, &detail, hint]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn index(object: Option<glib::Object>) -> Option<usize> {
    let object = object?.downcast::<glib::BoxedAnyObject>().ok()?;
    let index = *object.borrow::<usize>();
    Some(index)
}

pub fn present(
    parent: &impl IsA<gtk::Widget>,
    catalog: Rc<Catalog>,
    used: Vec<Source>,
    add: impl Fn(Source) + 'static,
) {
    let dialog = adw::Dialog::builder()
        .title("Add Layout")
        .content_width(500)
        .content_height(560)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Language, country or layout")
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search.update_property(&[gtk::accessible::Property::Label(
        "Search layouts and input methods",
    )]);
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let searching = Rc::new(Cell::new(false));
    let fill = {
        let (store, catalog, searching) = (store.clone(), catalog.clone(), searching.clone());
        move |query: &str| {
            searching.set(!query.trim().is_empty());
            let hits: Vec<_> = catalog
                .search(query)
                .into_iter()
                .map(glib::BoxedAnyObject::new)
                .collect();
            store.splice(0, store.n_items(), &hits);
        }
    };
    fill("");

    let viewer = glib::find_program_in_path(VIEWER).is_some();
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(glib::clone!(
        #[strong]
        catalog,
        move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let (content, row) = Row::new();
            row.view.connect_clicked(glib::clone!(
                #[weak]
                item,
                #[strong]
                catalog,
                move |button| {
                    if let Some(index) = index(item.item()) {
                        view(button, &catalog.entry(index).source);
                    }
                }
            ));
            item.set_child(Some(&content));
        }
    ));
    factory.connect_bind(glib::clone!(
        #[strong]
        catalog,
        #[strong]
        used,
        #[strong]
        searching,
        move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let (Some(row), Some(index)) = (Row::of(item), index(item.item())) {
                let entry = catalog.entry(index);
                let added = used.contains(&entry.source);
                let hint = match (added, searching.get() && item.position() == 0) {
                    (true, _) => "Added",
                    (false, true) => "Enter",
                    _ => "",
                };
                item.set_accessible_label(&row.show(entry, hint, viewer));
                item.set_activatable(!added);
            }
        }
    ));
    // Hovering would move a selection, and Enter must not depend on the pointer.
    let selection = gtk::NoSelection::new(Some(store.clone()));
    let list = gtk::ListView::builder()
        .model(&selection)
        .factory(&factory)
        .single_click_activate(true)
        .tab_behavior(gtk::ListTabBehavior::Item)
        .css_classes(["rich-list"])
        .build();
    list.update_property(&[gtk::accessible::Property::Label(
        "Layouts and input methods",
    )]);
    let results = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let empty = a5os_ui::empty_state(
        "system-search-symbolic",
        "No layouts found",
        "Try a language such as “Danish” or a country.",
    );
    let stack = gtk::Stack::new();
    stack.add_named(&results, Some("results"));
    stack.add_named(&empty, Some("empty"));

    // Add only after the dialog has given the focus back to the page.
    let chosen = Rc::new(Cell::new(None));
    let activate = Rc::new(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        store,
        #[strong]
        catalog,
        #[strong]
        chosen,
        move |position: u32| {
            let Some(index) = index(store.item(position)) else {
                return;
            };
            let entry = catalog.entry(index);
            if used.contains(&entry.source) {
                dialog.error_bell();
            } else if let Kind::Missing(package) = entry.kind {
                explain_missing(&dialog, &entry.name, package);
            } else {
                chosen.set(Some(entry.source.clone()));
                dialog.close();
            }
        }
    ));
    list.connect_activate(glib::clone!(
        #[strong]
        activate,
        move |_, position| activate(position)
    ));
    search.connect_activate(glib::clone!(
        #[strong]
        searching,
        move |_| {
            if searching.get() {
                activate(0);
            }
        }
    ));
    dialog.connect_closed(move |_| {
        if let Some(source) = chosen.take() {
            add(source);
        }
    });
    search.connect_changed(glib::clone!(
        #[weak]
        stack,
        #[weak]
        list,
        #[weak]
        store,
        move |entry| {
            fill(&entry.text());
            let found = store.n_items() > 0;
            stack.set_visible_child_name(if found { "results" } else { "empty" });
            if found {
                list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
            }
        }
    ));
    // Escape clears a search first and closes the dialog second.
    search.connect_stop_search(glib::clone!(
        #[weak]
        dialog,
        move |entry| {
            if entry.text().is_empty() {
                dialog.close();
            } else {
                entry.set_text("");
            }
        }
    ));
    let down = gtk::EventControllerKey::new();
    down.connect_key_pressed(glib::clone!(
        #[weak]
        list,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            if key == gtk::gdk::Key::Down && list.model().is_some_and(|m| m.n_items() > 0) {
                list.scroll_to(0, gtk::ListScrollFlags::FOCUS, None);
                list.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    ));
    search.add_controller(down);
    search.set_key_capture_widget(Some(&list));

    let content = adw::ToolbarView::new();
    content.add_top_bar(&adw::HeaderBar::new());
    content.add_top_bar(&search);
    content.set_content(Some(&stack));
    dialog.set_child(Some(&content));
    dialog.set_focus(Some(&search));
    dialog.present(Some(parent));
}

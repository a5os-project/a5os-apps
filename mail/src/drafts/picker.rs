use super::{Entry, Key, list, root};
use crate::{compose, reader, worker};
use a5os_appearance::motion;
use adw::prelude::*;
use gtk::glib;

pub fn show(window: &adw::ApplicationWindow) {
    if window.visible_dialog().is_some() {
        return;
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    let stack = motion::page_stack();
    stack.add_child(&gtk::Spinner::builder().spinning(true).build());
    view.set_content(Some(&stack));
    let dialog = adw::Dialog::builder()
        .title("Local Drafts")
        .content_width(460)
        .content_height(420)
        .child(&view)
        .build();
    dialog.present(Some(window));
    let window = window.downgrade();
    glib::spawn_future_local(async move {
        let drafts = worker(|| list(&root())).await;
        let Some(window) = window
            .upgrade()
            .filter(|w| w.visible_dialog().as_ref() == Some(&dialog))
        else {
            return;
        };
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        match drafts {
            Ok(entries) if !entries.is_empty() => {
                let rows = gtk::ListBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .css_classes(["boxed-list"])
                    .margin_top(12)
                    .margin_bottom(18)
                    .margin_start(16)
                    .margin_end(16)
                    .valign(gtk::Align::Start)
                    .build();
                for entry in entries {
                    rows.append(&row(entry, &dialog, &window));
                }
                scroll.set_child(Some(&rows));
                motion::replace_page(&stack, &scroll, true);
                if let Some(first) = rows.row_at_index(0) {
                    first.grab_focus();
                }
                return;
            }
            Ok(_) => scroll.set_child(Some(&a5os_ui::empty_state(
                "document-edit-symbolic",
                "No local drafts",
                "Mail saves messages on this device as you write.",
            ))),
            Err(msg) => scroll.set_child(Some(&a5os_ui::empty_state(
                "dialog-warning-symbolic",
                "Can’t open drafts",
                msg,
            ))),
        }
        motion::replace_page(&stack, &scroll, true);
    });
}

fn row(entry: Entry, dialog: &adw::Dialog, window: &adw::ApplicationWindow) -> adw::ActionRow {
    let subject = entry.subject.trim();
    let recipient = entry.recipient.trim();
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(if subject.is_empty() {
            "(No subject)"
        } else {
            subject
        })
        .subtitle(if recipient.is_empty() {
            "No recipient"
        } else {
            recipient
        })
        .title_lines(1)
        .subtitle_lines(1)
        .activatable(true)
        .build();
    if entry.files != 0 {
        let icon = gtk::Image::from_icon_name("mail-attachment-symbolic");
        icon.set_tooltip_text(Some(&format!("Attached files: {}", entry.files)));
        row.add_suffix(&icon);
    }
    let timestamp = entry
        .modified
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|t| t.as_secs() as i64);
    let date = gtk::Label::builder()
        .label(reader::date(timestamp, true))
        .css_classes(["caption", "a5os-muted"])
        .build();
    row.add_suffix(&date);
    row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        window,
        move |_| resume(&window, &dialog, entry.key.clone())
    ));
    row
}

fn resume(window: &adw::ApplicationWindow, dialog: &adw::Dialog, key: Key) {
    let Some(app) = window.application().and_downcast::<adw::Application>() else {
        return;
    };
    if let Some(open) = app
        .windows()
        .iter()
        .find(|w| w.widget_name() == key.window_name())
    {
        dialog.close();
        open.present();
        return;
    }
    let dialog = dialog.clone();
    let window = window.downgrade();
    dialog.set_sensitive(false);
    glib::spawn_future_local(async move {
        let result = worker(move || Ok((key.read()?, key))).await;
        let Some(window) = window
            .upgrade()
            .filter(|w| w.visible_dialog().as_ref() == Some(&dialog))
        else {
            return;
        };
        dialog.close();
        match result {
            Ok((snapshot, key)) => compose::resume(&app, key, snapshot),
            Err(msg) => a5os_ui::error_dialog("Can’t open draft", msg).present(Some(&window)),
        }
    });
}

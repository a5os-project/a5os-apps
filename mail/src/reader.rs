use crate::{
    action, button, compose,
    message::{self, Draft, FilePart, Letter},
    worker,
};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::rc::Rc;

pub fn date(timestamp: Option<i64>, short: bool) -> String {
    let Some(time) = timestamp.and_then(|ts| glib::DateTime::from_unix_local(ts).ok()) else {
        return String::new();
    };
    let today = glib::DateTime::now_local().ok();
    let format = if !short {
        "%e %b %Y, %H:%M"
    } else if today.as_ref().is_some_and(|t| t.ymd() == time.ymd()) {
        "%H:%M"
    } else if today.is_some_and(|t| t.year() == time.year()) {
        "%e %b"
    } else {
        "%b %Y"
    };
    time.format(format)
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .selectable(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes([class])
        .build()
}

fn save(button: &gtk::Button, file: FilePart) {
    let Some(parent) = button.root().and_downcast::<adw::ApplicationWindow>() else {
        return;
    };
    let dialog = gtk::FileDialog::builder()
        .title("Save Attachment")
        .initial_name(&file.name)
        .build();
    glib::spawn_future_local(async move {
        let target = match dialog.save_future(Some(&parent)).await {
            Ok(file) => file,
            Err(e)
                if e.matches(gtk::DialogError::Dismissed)
                    || e.matches(gtk::DialogError::Cancelled) =>
            {
                return;
            }
            Err(_) => {
                return a5os_ui::error_dialog(
                    "Couldn’t open the file chooser",
                    "Try again from the attachment.",
                )
                .present(Some(&parent));
            }
        };
        // The native save chooser confirms existing destinations. Replace the
        // selected entry atomically, without following a symlink.
        let flags = gio::FileCreateFlags::PRIVATE | gio::FileCreateFlags::REPLACE_DESTINATION;
        if target
            .replace_contents_future(file.bytes, None, false, flags)
            .await
            .is_err()
        {
            a5os_ui::error_dialog(
                "Couldn’t save the attachment",
                "Check available space or choose a different folder.",
            )
            .present(Some(&parent));
        } else {
            crate::feedback(&parent, "Attachment saved");
        }
    });
}

pub fn page(letter: &Letter) -> gtk::ScrolledWindow {
    let header = &letter.header;
    let body = gtk::Box::new(Vertical, 16);
    body.add_css_class("a5os-page");
    let subject = label(header.title(), "a5os-heading");
    subject.set_accessible_role(gtk::AccessibleRole::Heading);
    body.append(&subject);
    let sender = gtk::Box::new(Horizontal, 12);
    let avatar = adw::Avatar::new(40, Some(&header.from), true);
    avatar.set_valign(gtk::Align::Start);
    avatar.add_css_class("mail-avatar");
    sender.append(&avatar);
    let details = gtk::Box::new(Vertical, 2);
    details.set_hexpand(true);
    let byline = gtk::Box::new(Horizontal, 12);
    let name = label(&header.from, "heading");
    name.set_hexpand(true);
    byline.append(&name);
    let when = date(header.date, false);
    if !when.is_empty() {
        let time = label(&when, "a5os-muted");
        time.add_css_class("caption");
        time.set_width_chars(12);
        time.set_xalign(1.);
        time.set_justify(gtk::Justification::Right);
        byline.append(&time);
    }
    details.append(&byline);
    if header.from != header.address && !header.address.is_empty() {
        details.append(&label(&header.address, "a5os-muted"));
    }
    let count = header.to.len() + header.cc.len();
    if count > 1 || !header.cc.is_empty() {
        let more = gtk::Expander::builder()
            .label(if count == 1 {
                "1 recipient".into()
            } else {
                format!("{count} recipients")
            })
            .build();
        let recipients = gtk::Box::new(Vertical, 4);
        for (name, addresses) in [("To", &header.to), ("Cc", &header.cc)] {
            if !addresses.is_empty() {
                recipients.append(&label(
                    &format!("{name}  {}", addresses.join(", ")),
                    "a5os-muted",
                ));
            }
        }
        more.set_child(Some(&recipients));
        details.append(&more);
    } else if let Some(to) = header.to.first() {
        details.append(&label(&format!("To {to}"), "a5os-muted"));
    }
    if !header.reply.is_empty() && header.reply.as_slice() != std::slice::from_ref(&header.address)
    {
        details.append(&label(
            &format!("Replies go to {}", header.reply.join(", ")),
            "heading",
        ));
    }
    sender.append(&details);
    body.append(&sender);
    body.append(&gtk::Separator::new(Horizontal));
    if !letter.files.is_empty() {
        let files = gtk::Box::new(Vertical, 4);
        files.add_css_class("a5os-card");
        files.add_css_class("mail-files");
        for file in &letter.files {
            let line = gtk::Box::new(Horizontal, 8);
            line.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
            let name = gtk::Label::builder()
                .label(&file.name)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .hexpand(true)
                .xalign(0.)
                .tooltip_text(&file.name)
                .build();
            line.append(&name);
            line.append(&gtk::Label::new(Some(&glib::format_size(
                file.bytes.len() as u64
            ))));
            let download =
                a5os_ui::button("document-save-symbolic", &format!("Save {}", file.name));
            let file = file.clone();
            download.connect_clicked(move |b| save(b, file.clone()));
            line.append(&download);
            files.append(&line);
        }
        body.append(&files);
    }
    if let Some(markup) = crate::links::markup(&letter.text) {
        let links = label("", "mail-linked-body");
        links.set_markup(&markup);
        links.connect_activate_link(|label, uri| {
            if let Some(window) = label.root().and_downcast::<adw::ApplicationWindow>() {
                if uri.starts_with("mailto:") {
                    if let Some(app) = window.application() {
                        app.open(&[gio::File::for_uri(uri)], "");
                    }
                } else {
                    let launcher = gtk::UriLauncher::new(uri);
                    glib::spawn_future_local(async move {
                        if let Err(e) = launcher.launch_future(Some(&window)).await
                            && !e.matches(gtk::DialogError::Dismissed)
                            && !e.matches(gtk::DialogError::Cancelled)
                        {
                            crate::feedback(
                                &window,
                                "Couldn’t open this link. Check your default browser.",
                            );
                        }
                    });
                }
            }
            glib::Propagation::Stop
        });
        body.append(&links);
    } else if letter.text.len() <= crate::links::LABEL_LIMIT {
        // A wrapping label reports its new height when the split pane
        // shrinks. Keep larger messages in the incremental text view.
        body.append(&label(&letter.text, "mail-linked-body"));
    } else {
        let text = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .pixels_below_lines(4)
            .css_classes(["mail-body"])
            .build();
        text.buffer().set_text(&letter.text);
        text.update_property(&[gtk::accessible::Property::Label("Message text")]);
        text.buffer().place_cursor(&text.buffer().start_iter());
        body.append(&text);
    }
    let clamp = adw::Clamp::builder()
        .maximum_size(820)
        .tightening_threshold(650)
        .child(&body)
        .build();
    gtk::ScrolledWindow::builder()
        .child(&clamp)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}

pub fn open(app: &adw::Application, file: &gio::File) {
    let window = crate::window(app, "Message", 740, 670);
    let view = adw::ToolbarView::new();
    view.add_css_class("mail-reader");
    let bar = adw::HeaderBar::new();
    bar.set_show_title(false);
    let reply = button("reply", "mail-reply-sender-symbolic", "Reply (Ctrl+R)");
    reply.set_visible(false);
    bar.pack_end(&reply);
    let forward = button("forward", "mail-forward-symbolic", "Forward (Ctrl+Shift+F)");
    forward.set_visible(false);
    bar.pack_end(&forward);
    view.add_top_bar(&bar);
    let stack = a5os_appearance::motion::page_stack();
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    stack.add_child(&spinner);
    view.set_content(Some(&stack));
    crate::set_content(&window, &view);
    window.present();
    let path = file.path();
    let weak = window.downgrade();
    glib::spawn_future_local(async move {
        let loaded = worker(move || {
            let path = path.ok_or("Choose a local message or a mounted file.")?;
            message::parse(&message::read_file(&path)?.bytes)
        })
        .await;
        let Some(window) = weak.upgrade() else { return };
        match loaded {
            Ok(letter) => {
                let letter = Rc::new(letter);
                window.set_title(Some(letter.header.title()));
                a5os_appearance::motion::replace_page(&stack, &page(&letter), true);
                let app = window
                    .application()
                    .and_downcast::<adw::Application>()
                    .unwrap();
                action(
                    &window,
                    "reply",
                    &["<Ctrl>r"],
                    glib::clone!(
                        #[strong]
                        app,
                        #[strong]
                        letter,
                        move || compose::open(&app, None, Draft::reply(&letter, "", false))
                    ),
                );
                action(&window, "forward", &["<Ctrl><Shift>f"], move || {
                    compose::open(&app, None, Draft::forward(&letter))
                });
                forward.set_visible(true);
                reply.set_visible(true);
            }
            Err(msg) => a5os_appearance::motion::replace_page(
                &stack,
                &a5os_ui::empty_state("dialog-warning-symbolic", "Can’t open message", msg),
                true,
            ),
        }
    });
}

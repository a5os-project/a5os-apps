mod autosave;

use crate::{
    account::{self, Account},
    action, button,
    drafts::{Key, Sender, Snapshot, Writer},
    message::{self, Draft, FilePart},
    transfer, worker,
};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

thread_local! {
    // Keep only the address of the last successful send for this session.
    static LAST_SENDER: RefCell<Option<String>> = const { RefCell::new(None) };
}

struct Composer {
    window: glib::WeakRef<adw::ApplicationWindow>,
    from: gtk::DropDown,
    setup: gtk::Button,
    accounts: RefCell<Vec<Account>>,
    preferred: RefCell<Option<Sender>>,
    original_recipients: Vec<String>,
    to: gtk::Entry,
    cc: gtk::Entry,
    bcc: gtk::Entry,
    subject: gtk::Entry,
    text: gtk::TextBuffer,
    reply_id: Option<String>,
    references: Vec<String>,
    files: RefCell<Vec<FilePart>>,
    attachments: gtk::Box,
    busy: Cell<bool>,
    edited: Cell<bool>,
    title: adw::WindowTitle,
    writer: Writer,
    timer: RefCell<Option<glib::SourceId>>,
    generation: Cell<u64>,
    spinner: gtk::Spinner,
    content: gtk::Box,
    send: gtk::Button,
}

fn field(parent: &gtk::Box, name: &str, value: &str) -> gtk::Entry {
    let entry = gtk::Entry::builder()
        .text(value)
        .has_frame(false)
        .hexpand(true)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(name)]);
    let row = gtk::Box::new(Horizontal, 8);
    let label = gtk::Label::builder()
        .label(name)
        .width_chars(7)
        .xalign(0.)
        .css_classes(["a5os-muted"])
        .build();
    row.append(&label);
    row.append(&entry);
    parent.append(&row);
    parent.append(&gtk::Separator::new(Horizontal));
    entry
}

pub fn open(app: &adw::Application, account: Option<Account>, draft: Draft) {
    let sender = account.as_ref().map(Account::identity);
    open_editor(app, Key::new(), Snapshot { sender, draft }, false);
}

pub fn resume(app: &adw::Application, key: Key, snapshot: Snapshot) {
    open_editor(app, key, snapshot, true);
}

fn open_editor(app: &adw::Application, key: Key, snapshot: Snapshot, resumed: bool) {
    let Snapshot {
        sender: preferred,
        draft,
    } = snapshot;
    let window = crate::window(app, "New Message", 700, 590);
    window.set_widget_name(&key.window_name());
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("New Message", if resumed { autosave::SAVED } else { "" });
    window
        .bind_property("title", &title, "title")
        .sync_create()
        .build();
    header.set_title_widget(Some(&title));
    // At phone widths the actions and window controls leave too little
    // space for a readable title. Keep draft status below the editor.
    let status = gtk::Label::builder()
        .css_classes(["caption", "a5os-muted"])
        .margin_top(5)
        .margin_bottom(5)
        .build();
    title
        .bind_property("subtitle", &status, "label")
        .sync_create()
        .build();
    let footer = a5os_appearance::motion::revealer(&status, gtk::RevealerTransitionType::SlideUp);
    footer.set_reveal_child(resumed);
    footer.set_visible(false);
    title.connect_subtitle_notify(glib::clone!(
        #[weak]
        footer,
        move |title| footer.set_reveal_child(!title.subtitle().is_empty())
    ));
    view.add_bottom_bar(&footer);
    // A window-wide breakpoint can unmap the focused text view when it
    // changes. Move only the status, leaving the insertion point alone.
    window.connect_realize(glib::clone!(
        #[weak]
        title,
        #[weak]
        footer,
        move |window| {
            if let Some(surface) = window.surface() {
                surface.connect_layout(glib::clone!(
                    #[weak]
                    title,
                    #[weak]
                    footer,
                    move |_, width, _| {
                        let narrow = adw::LengthUnit::Sp
                            .from_px(width.into(), Some(&title.settings()))
                            <= 470.;
                        title.set_visible(!narrow);
                        footer.set_visible(narrow);
                    }
                ));
            }
        }
    ));
    let menu = a5os_ui::menu_button("view-more-symbolic", "Message Options (F10)");
    let options = gio::Menu::new();
    options.append(Some("Save Draft"), Some("win.save"));
    options.append(Some("Discard Draft…"), Some("win.discard"));
    let accounts = gio::Menu::new();
    accounts.append(Some("Refresh Accounts"), Some("win.refresh"));
    accounts.append(Some("Online Accounts…"), Some("win.accounts"));
    options.append_section(None, &accounts);
    menu.set_menu_model(Some(&options));
    header.pack_end(&menu);
    action(&window, "menu", &["F10"], move || menu.popup());
    let send = a5os_ui::primary_button("Send");
    send.set_action_name(Some("win.send"));
    send.set_tooltip_text(Some("Send Message (Ctrl+Enter)"));
    send.set_sensitive(false);
    header.pack_start(&send);
    let spinner = gtk::Spinner::new();
    spinner
        .bind_property("spinning", &spinner, "visible")
        .sync_create()
        .build();
    header.pack_start(&spinner);
    header.pack_end(&button(
        "attach",
        "mail-attachment-symbolic",
        "Attach Files (Ctrl+Shift+A)",
    ));
    view.add_top_bar(&header);

    let content = gtk::Box::new(Vertical, 4);
    content.add_css_class("mail-compose");
    let sender = gtk::Box::new(Horizontal, 8);
    sender.append(
        &gtk::Label::builder()
            .label("From")
            .width_chars(7)
            .xalign(0.)
            .css_classes(["a5os-muted"])
            .build(),
    );
    let from = crate::chooser("Send from");
    from.set_model(Some(&gtk::StringList::new(&["Checking accounts…"])));
    from.set_hexpand(true);
    sender.append(&from);
    let setup = gtk::Button::builder()
        .label("Add Account…")
        .action_name("win.accounts")
        .tooltip_text("Add a sending account with secure SMTP in Online Accounts")
        .halign(gtk::Align::Start)
        .hexpand(true)
        .visible(false)
        .build();
    sender.append(&setup);
    content.append(&sender);
    content.append(&gtk::Separator::new(Horizontal));
    let to = field(&content, "To", &draft.to);
    to.set_placeholder_text(Some("Recipient addresses"));
    let expand = gtk::Button::builder()
        .css_classes(["flat"])
        .label("Cc / Bcc")
        .action_name("win.copies")
        .tooltip_text("Show Cc and Bcc (Ctrl+Shift+B)")
        .build();
    to.parent()
        .and_downcast::<gtk::Box>()
        .unwrap()
        .append(&expand);
    let copies = gtk::Box::new(Vertical, 4);
    let cc = field(&copies, "Cc", &draft.cc);
    let bcc = field(&copies, "Bcc", &draft.bcc);
    let copies = a5os_appearance::motion::revealer(&copies, gtk::RevealerTransitionType::SlideDown);
    content.append(&copies);
    copies
        .bind_property("reveal-child", &expand, "visible")
        .invert_boolean()
        .sync_create()
        .build();
    copies.set_reveal_child(!draft.cc.is_empty() || !draft.bcc.is_empty());
    let focus_cc = cc.clone();
    action(&window, "copies", &["<Ctrl><Shift>b"], move || {
        copies.set_reveal_child(true);
        focus_cc.grab_focus();
    });
    let subject = field(&content, "Subject", &draft.subject);
    let attachments = gtk::Box::new(Vertical, 2);
    content.append(&attachments);
    let body = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .vexpand(true)
        .pixels_below_lines(4)
        .top_margin(12)
        .height_request(96)
        .css_classes(["mail-body"])
        .build();
    body.update_property(&[gtk::accessible::Property::Label("Message body")]);
    let text = body.buffer();
    text.set_text(&draft.text);
    text.place_cursor(&text.start_iter());
    content.append(&body);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    view.set_content(Some(&scroll));
    crate::set_content(&window, &view);
    let editor = Rc::new(Composer {
        window: window.downgrade(),
        from,
        setup,
        accounts: RefCell::default(),
        preferred: RefCell::new(preferred),
        writer: Writer::new(key),
        title,
        timer: RefCell::default(),
        generation: Cell::default(),
        original_recipients: draft.original_recipients,
        to,
        cc,
        bcc,
        subject,
        text,
        reply_id: draft.reply_id,
        references: draft.references,
        files: RefCell::new(draft.files),
        attachments,
        busy: Cell::default(),
        edited: Cell::default(),
        spinner,
        content,
        send,
    });
    editor.show_files();
    for entry in [&editor.to, &editor.cc, &editor.bcc, &editor.subject] {
        entry.connect_changed(glib::clone!(
            #[weak]
            editor,
            move |_| {
                editor.changed();
                editor.update_send();
            }
        ));
    }
    editor.text.connect_changed(glib::clone!(
        #[weak]
        editor,
        move |_| editor.changed()
    ));
    action(
        &window,
        "send",
        &["<Ctrl>Return", "<Ctrl>KP_Enter"],
        glib::clone!(
            #[strong]
            editor,
            move || editor.submit()
        ),
    );
    action(
        &window,
        "attach",
        &["<Ctrl><Shift>a"],
        glib::clone!(
            #[weak]
            editor,
            move || editor.attach()
        ),
    );
    action(
        &window,
        "refresh",
        &["F5"],
        glib::clone!(
            #[weak]
            editor,
            move || editor.refresh()
        ),
    );
    action(
        &window,
        "accounts",
        &[],
        glib::clone!(
            #[weak]
            window,
            move || crate::accounts_setup(&window)
        ),
    );
    editor.from.connect_selected_notify(glib::clone!(
        #[weak]
        editor,
        move |from| {
            if from.is_sensitive() {
                editor
                    .preferred
                    .replace(editor.sender().as_ref().map(Account::identity));
                editor.changed();
                editor.update_send();
            }
        }
    ));
    editor.setup_drafts(&window);
    window.present();
    if draft.to.is_empty() {
        editor.to.grab_focus();
    } else {
        body.grab_focus();
    }
    editor.refresh();
}

impl Composer {
    fn update_send(&self) {
        let addressed = [&self.to, &self.cc, &self.bcc]
            .iter()
            .any(|e| !e.text().trim().is_empty());
        let enabled =
            !self.busy.get() && !self.spinner.is_spinning() && self.sender().is_some() && addressed;
        if let Some(action) = self
            .window
            .upgrade()
            .and_then(|w| w.lookup_action("send"))
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(enabled);
        }
        self.send.set_sensitive(enabled);
    }

    fn sender(&self) -> Option<Account> {
        self.accounts
            .borrow()
            .get(self.from.selected() as usize)
            .cloned()
    }
    fn refresh(self: &Rc<Self>) {
        if self.busy.get() || self.spinner.is_spinning() {
            return;
        }
        self.spinner.start();
        self.update_send();
        self.from.set_sensitive(false);
        let editor = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let accounts = worker(account::accounts).await;
            let Some(editor) = editor.upgrade() else {
                return;
            };
            editor.spinner.stop();
            let list = accounts
                .unwrap_or_else(|msg| {
                    if let Some(window) = editor.window.upgrade() {
                        crate::feedback(&window, msg);
                    }
                    Vec::new()
                })
                .into_iter()
                .filter(|a| a.smtp.is_some())
                .collect::<Vec<_>>();
            let index = match editor.preferred.borrow().as_ref() {
                Some(account) => list
                    .iter()
                    .position(|a| &a.identity() == account)
                    .map_or(gtk::INVALID_LIST_POSITION, |pos| pos as u32),
                None if list.len() <= 1 => 0,
                None => {
                    let matching = |address: &String| {
                        list.iter()
                            .position(|a| a.email.eq_ignore_ascii_case(address))
                    };
                    editor
                        .original_recipients
                        .iter()
                        .find_map(matching)
                        .or_else(|| {
                            LAST_SENDER.with_borrow(|recent| recent.as_ref().and_then(matching))
                        })
                        .map_or(gtk::INVALID_LIST_POSITION, |pos| pos as u32)
                }
            };
            editor.setup.set_visible(list.is_empty());
            editor.from.set_visible(!list.is_empty());
            if list.is_empty() {
                editor.from.set_model(None::<&gtk::StringList>);
            } else {
                let mut addresses = list.iter().map(|a| a.email.as_str()).collect::<Vec<_>>();
                // GtkDropDown automatically selects the first item when given
                // INVALID_LIST_POSITION. Keep the prompt outside the account
                // indices so sender() remains None until a real choice is made.
                let choose = index == gtk::INVALID_LIST_POSITION;
                let index = if choose {
                    addresses.push("Choose a sender…");
                    list.len() as u32
                } else {
                    index
                };
                editor
                    .from
                    .set_model(Some(&gtk::StringList::new(&addresses)));
                editor.from.set_selected(index);
                if choose
                    && editor.preferred.borrow().is_some()
                    && let Some(window) = editor.window.upgrade()
                {
                    crate::feedback(
                        &window,
                        "The original sender is unavailable. Choose another account or refresh.",
                    );
                }
            }
            let available = !list.is_empty();
            editor.accounts.replace(list);
            if let Some(selected) = editor.sender() {
                editor.preferred.replace(Some(selected.identity()));
            }
            editor.from.set_sensitive(available);
            editor.update_send();
        });
    }

    fn attach(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.busy.get() || self.spinner.is_spinning() {
            return;
        }
        if self.files.borrow().len() >= message::MAX_FILES {
            a5os_ui::error_dialog(
                "Too many attachments",
                "Remove an attachment before adding another file.",
            )
            .present(Some(&window));
            return;
        }
        let editor = self.clone();
        glib::spawn_future_local(async move {
            let picked = gtk::FileDialog::builder()
                .title("Attach Files")
                .build()
                .open_multiple_future(Some(&window))
                .await;
            let paths = match picked {
                Ok(files) => files
                    .iter::<gio::File>()
                    .map(|f| f.ok()?.path())
                    .collect::<Option<Vec<_>>>(),
                Err(e)
                    if e.matches(gtk::DialogError::Dismissed)
                        || e.matches(gtk::DialogError::Cancelled) =>
                {
                    return;
                }
                _ => None,
            };
            let capacity = message::MAX_FILES - editor.files.borrow().len();
            let mut remaining = message::LIMIT
                - editor
                    .files
                    .borrow()
                    .iter()
                    .map(|f| f.bytes.len())
                    .sum::<usize>();
            editor.busy.set(true);
            editor.spinner.start();
            editor.update_send();
            let loaded = worker(move || {
                let paths = paths.ok_or("Choose local files or mounted files.")?;
                if paths.len() > capacity {
                    return Err("Use at most 100 attachments per message.");
                }
                let mut files = Vec::new();
                for path in paths {
                    let file = message::read_file(&path)?;
                    remaining = remaining
                        .checked_sub(file.bytes.len())
                        .ok_or("Choose files totaling at most 25 MiB.")?;
                    files.push(file);
                }
                Ok(files)
            })
            .await;
            editor.busy.set(false);
            editor.spinner.stop();
            editor.update_send();
            match loaded {
                Ok(files) => {
                    editor.files.borrow_mut().extend(files);
                    editor.changed();
                    editor.show_files();
                }
                Err(msg) => {
                    a5os_ui::error_dialog("Couldn’t attach files", msg).present(Some(&window))
                }
            }
        });
    }

    fn show_files(self: &Rc<Self>) {
        while let Some(row) = self.attachments.first_child() {
            self.attachments.remove(&row);
        }
        for (index, file) in self.files.borrow().iter().enumerate() {
            let row = gtk::Box::new(Horizontal, 8);
            row.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
            let name = gtk::Label::builder()
                .label(&file.name)
                .tooltip_text(&file.name)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .xalign(0.)
                .hexpand(true)
                .build();
            row.append(&name);
            row.append(&gtk::Label::new(Some(&glib::format_size(
                file.bytes.len() as u64
            ))));
            let remove = a5os_ui::button("window-close-symbolic", &format!("Remove {}", file.name));
            remove.connect_clicked(glib::clone!(
                #[weak(rename_to=editor)]
                self,
                move |_| {
                    editor.files.borrow_mut().remove(index);
                    editor.changed();
                    editor.show_files();
                }
            ));
            row.append(&remove);
            self.attachments.append(&row);
        }
    }

    fn preparing(&self, active: bool) {
        self.busy.set(active);
        self.content.set_sensitive(!active);
        self.spinner.set_spinning(active);
        self.update_send();
        if let Some(action) = self
            .window
            .upgrade()
            .and_then(|w| w.lookup_action("attach"))
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(!active);
        }
    }

    fn submit(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.busy.get() || self.spinner.is_spinning() || window.visible_dialog().is_some() {
            return;
        }
        let Some(account) = self.sender() else {
            a5os_ui::error_dialog(
                "Choose a sender",
                if self.accounts.borrow().is_empty() {
                    "Add an account with secure SMTP in Online Accounts and press F5."
                } else {
                    "Choose an email address in the From menu."
                },
            )
            .present(Some(&window));
            return;
        };
        let draft = self.snapshot().draft;
        let title = if draft.subject.trim().is_empty() {
            "Send without a subject?"
        } else {
            "Send this message?"
        };
        let focus = gtk::prelude::GtkWindowExt::focus(&window);
        self.preparing(true);
        let editor = self.clone();
        glib::spawn_future_local(async move {
            let restore = || {
                editor.preparing(false);
                if let Some(focus) = &focus {
                    focus.grab_focus();
                }
            };
            let sender = account.clone();
            let checked = worker(move || {
                let address = sender
                    .email
                    .parse()
                    .map_err(|_| "Check your sender address in Online Accounts.")?;
                let name = (!sender.name.is_empty()).then_some(sender.name);
                draft.prepare(lettre::message::Mailbox::new(name, address))
            })
            .await;
            let prepared = match checked {
                Ok(ready) => ready,
                Err(msg) => {
                    restore();
                    a5os_ui::error_dialog("Check this message", msg).present(Some(&window));
                    return;
                }
            };
            editor.spinner.stop();
            let dialog = adw::AlertDialog::new(Some(title), Some(&prepared.details));
            dialog.add_responses(&[("cancel", "Cancel"), ("send", "Send")]);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");
            dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
            if dialog.choose_future(Some(&window)).await != "send" {
                restore();
                return;
            }
            editor.spinner.start();
            window.set_title(Some("Sending…"));
            let sender_address = account.email.clone();
            let sent = worker(move || transfer::send(&account, prepared.message)).await;
            if let Err(msg) = sent {
                window.set_title(Some("New Message"));
                restore();
                editor.changed();
                a5os_ui::error_dialog("Couldn’t send message", msg).present(Some(&window));
            } else {
                LAST_SENDER.set(Some(sender_address));
                editor.sent(&window).await;
                let next = window.application().and_then(|app| {
                    app.windows()
                        .into_iter()
                        .filter_map(|w| w.downcast::<adw::ApplicationWindow>().ok())
                        .find(|other| other != &window && other.lookup_action("reply").is_some())
                });
                if let Some(parent) = next {
                    window.destroy();
                    crate::feedback(&parent, "Message sent");
                } else {
                    window.set_title(Some("Message sent"));
                    editor.spinner.stop();
                    editor.edited.set(false);
                    window.set_content(Some(&a5os_ui::empty_state(
                        "mail-send-symbolic",
                        "Message sent",
                        "",
                    )));
                    glib::timeout_future(std::time::Duration::from_secs(1)).await;
                    window.destroy();
                }
            }
        });
    }
}

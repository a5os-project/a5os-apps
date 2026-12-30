mod filing;
mod sync;

use crate::{
    account::{self, Account},
    action, button, compose,
    connection::Request,
    message::{Draft, Letter},
    reader,
    transfer::{Folder, Item, MoveJob, PAGE, Page},
    worker,
};
use a5os_appearance::motion;
use adw::prelude::*;
use filing::Destination;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use imap::types::Flag;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Mailbox {
    folder: Folder,
    page: Page,
    opened: Option<(Item, Letter)>,
}
enum Write {
    New,
    Reply,
    ReplyAll,
    Forward,
}

struct Inbox {
    window: glib::WeakRef<adw::ApplicationWindow>,
    stack: gtk::Stack,
    split: adw::NavigationSplitView,
    spinner: gtk::Spinner,
    accounts: gtk::DropDown,
    address: gtk::Label,
    addresses: RefCell<Vec<Account>>,
    folders: gtk::DropDown,
    search: gtk::SearchEntry,
    submit: gtk::Button,
    failed: RefCell<Option<(Folder, u32)>>,
    list: gtk::ListBox,
    range: gtk::Label,
    reader: gtk::Stack,
    tools: gtk::Box,
    seen: gtk::ToggleButton,
    star: gtk::ToggleButton,
    banner: adw::Banner,
    request: RefCell<Option<Request>>,
    pending: Cell<Option<usize>>,
    syncing: RefCell<Option<Request>>,
    sync_timer: RefCell<Option<glib::SourceId>>,
    last_sync: Cell<std::time::Instant>,
    undo: RefCell<Option<(MoveJob, adw::Toast)>>,
    current: RefCell<Option<Mailbox>>,
}

fn pane(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(child)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}

pub fn open(app: &adw::Application) -> adw::ApplicationWindow {
    let window = crate::window(app, "Mail", 1050, 710);
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let start = adw::HeaderBar::new();
    start.pack_start(&button(
        "compose",
        "mail-message-new-symbolic",
        "New Message (Ctrl+N)",
    ));
    start.pack_start(&button(
        "refresh",
        "view-refresh-symbolic",
        "Refresh Mail (F5)",
    ));
    view.add_top_bar(&start);
    let sidebar_view = adw::ToolbarView::new();
    sidebar_view.add_css_class("a5os-sidebar");
    sidebar_view.add_top_bar(&header);
    header.pack_start(&button(
        "compose",
        "mail-message-new-symbolic",
        "New Message (Ctrl+N)",
    ));
    let refresh = button("refresh", "view-refresh-symbolic", "Refresh Mail (F5)");

    let menu = a5os_ui::menu_button("open-menu-symbolic", "Open Menu (F10)");
    let model = gio::Menu::new();
    model.append(Some("New Message"), Some("win.compose"));
    model.append(Some("Local Drafts…"), Some("win.drafts"));
    model.append(Some("Open Message…"), Some("win.open"));
    model.append(Some("Search Folder"), Some("win.search"));
    model.append(Some("Refresh Mail"), Some("win.refresh"));
    model.append(Some("Online Accounts…"), Some("win.accounts"));
    menu.set_menu_model(Some(&model));
    header.pack_end(&menu);
    let spinner = gtk::Spinner::new();
    let setup_menu = a5os_ui::menu_button("open-menu-symbolic", "Open Menu (F10)");
    setup_menu.set_menu_model(Some(&model));
    start.pack_end(&setup_menu);
    let banner = adw::Banner::new("");
    banner.set_button_label(Some("Retry"));
    banner.set_action_name(Some("win.retry"));
    view.add_top_bar(&banner);

    let sidebar = gtk::Box::new(Vertical, 0);
    sidebar_view.set_content(Some(&sidebar));
    let top = gtk::Box::new(Vertical, 4);
    top.add_css_class("mail-sidebar-tools");
    let accounts = crate::chooser("Email account");
    let address = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .xalign(0.)
        .css_classes(["a5os-muted", "mail-account"])
        .build();
    let folders = crate::chooser("Mail folder");
    folders.add_css_class("mail-folder");
    header.set_title_widget(Some(&folders));
    let account_line = gtk::Box::new(Horizontal, 4);
    address.set_hexpand(true);
    accounts.set_hexpand(true);
    account_line.append(&address);
    account_line.append(&accounts);
    account_line.append(&spinner);
    spinner
        .bind_property("spinning", &spinner, "visible")
        .sync_create()
        .build();
    account_line.append(&refresh);
    let cancel = button("cancel", "process-stop-symbolic", "Stop Loading (Esc)");
    account_line.append(&cancel);
    top.append(&account_line);
    let search_line = gtk::Box::new(Horizontal, 4);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search folder")
        .tooltip_text("Find sender or subject in this folder (Ctrl+F, then Enter)")
        .hexpand(true)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search folder")]);
    let submit = button("find", "go-next-symbolic", "Search Folder (Enter)");
    submit.set_visible(false);
    search_line.append(&search);
    search_line.append(&submit);
    top.append(&search_line);
    sidebar.append(&top);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["navigation-sidebar", "mail-list"])
        .build();
    sidebar.append(&pane(&list));
    let footer = gtk::Box::new(Horizontal, 4);
    footer.add_css_class("mail-footer");
    let range = gtk::Label::builder()
        .hexpand(true)
        .css_classes(["a5os-muted", "caption"])
        .build();
    footer.append(&button(
        "newer",
        "go-previous-symbolic",
        "Newer Messages (Ctrl+Page Up)",
    ));
    footer.append(&range);
    footer.append(&button(
        "older",
        "go-next-symbolic",
        "Older Messages (Ctrl+Page Down)",
    ));
    sidebar.append(&footer);

    let content = adw::ToolbarView::new();
    content.add_css_class("mail-reader");
    let bar = adw::HeaderBar::new();
    bar.set_title_widget(Some(&gtk::Box::new(Horizontal, 0)));
    content.add_top_bar(&bar);
    let tools = gtk::Box::new(Horizontal, 4);
    tools.set_visible(false);
    bar.pack_start(&tools);
    let reply = button("reply", "mail-reply-sender-symbolic", "Reply (Ctrl+R)");
    tools.append(&reply);
    let more = gtk::Box::new(Horizontal, 4);
    more.append(&button(
        "reply-all",
        "mail-reply-all-symbolic",
        "Reply All (Ctrl+Shift+R)",
    ));
    more.append(&button(
        "forward",
        "mail-forward-symbolic",
        "Forward (Ctrl+Shift+F)",
    ));
    tools.append(&more);
    let overflow = a5os_ui::menu_button("view-more-symbolic", "More Message Actions");
    let actions = gio::Menu::new();
    actions.append(Some("Reply All"), Some("win.reply-all"));
    actions.append(Some("Forward"), Some("win.forward"));
    actions.append(Some("Mark Read or Unread"), Some("win.seen"));
    actions.append(Some("Star or Unstar"), Some("win.star"));
    actions.append(Some("Archive"), Some("win.archive"));
    actions.append(Some("Move to Folder…"), Some("win.move"));
    actions.append(Some("Move to Trash"), Some("win.trash"));
    actions.append(Some("New Message"), Some("win.compose"));
    actions.append(Some("Local Drafts…"), Some("win.drafts"));
    overflow.set_menu_model(Some(&actions));
    tools.append(&overflow);
    let seen = gtk::ToggleButton::builder()
        .action_name("win.seen")
        .css_classes(["flat"])
        .build();
    let star = gtk::ToggleButton::builder()
        .action_name("win.star")
        .css_classes(["flat"])
        .build();
    more.append(&seen);
    more.append(&star);
    more.append(
        &gtk::Separator::builder()
            .orientation(Vertical)
            .margin_top(7)
            .margin_bottom(7)
            .build(),
    );
    more.append(&button(
        "archive",
        "package-x-generic-symbolic",
        "Archive (Ctrl+E)",
    ));
    more.append(&button(
        "move",
        "folder-symbolic",
        "Move to Folder (Ctrl+Shift+M)",
    ));
    more.append(&button(
        "trash",
        "user-trash-symbolic",
        "Move to Trash (Delete)",
    ));
    let reader = motion::page_stack();
    reader.set_vexpand(true);
    content.set_content(Some(&reader));

    let split = adw::NavigationSplitView::builder()
        .min_sidebar_width(280.)
        .max_sidebar_width(390.)
        .sidebar_width_fraction(0.33)
        .sidebar(&adw::NavigationPage::new(&sidebar_view, "Messages"))
        .content(&adw::NavigationPage::new(&content, "Message"))
        .build();
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 720sp").unwrap());
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(narrow);
    split
        .bind_property("collapsed", &more, "visible")
        .invert_boolean()
        .sync_create()
        .build();
    split
        .bind_property("collapsed", &overflow, "visible")
        .sync_create()
        .build();
    let stack = motion::crossfade();
    stack.add_named(
        &pane(&a5os_ui::empty_state(
            "mail-unread-symbolic",
            "Opening Mail…",
            "",
        )),
        Some("loading"),
    );
    stack.add_named(&split, Some("mail"));
    stack.connect_visible_child_name_notify(glib::clone!(
        #[weak]
        start,
        move |s| start.set_visible(s.visible_child_name().as_deref() != Some("mail"))
    ));
    view.set_content(Some(&stack));
    crate::set_content(&window, &view);
    let inbox = Rc::new(Inbox {
        window: window.downgrade(),
        stack,
        split,
        spinner,
        accounts,
        address,
        addresses: RefCell::default(),
        folders,
        search,
        submit,
        failed: RefCell::default(),
        list,
        range,
        reader,
        tools,
        seen,
        star,
        current: RefCell::default(),
        banner,
        request: RefCell::default(),
        pending: Cell::default(),
        syncing: RefCell::default(),
        sync_timer: RefCell::default(),
        last_sync: Cell::new(std::time::Instant::now()),
        undo: RefCell::default(),
    });
    action(&window, "menu", &["F10"], move || {
        if menu.is_mapped() {
            menu.popup();
        } else if overflow.is_mapped() {
            overflow.popup();
        } else if setup_menu.is_mapped() {
            setup_menu.popup();
        }
    });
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
    action(
        &window,
        "open",
        &["<Ctrl>o"],
        glib::clone!(
            #[weak]
            window,
            move || open_file(&window)
        ),
    );
    let bind = |name: &str, keys: &[&str], run: fn(&Rc<Inbox>)| {
        let inbox = inbox.clone();
        action(&window, name, keys, move || run(&inbox));
    };
    bind("refresh", &["F5"], Inbox::refresh);
    bind("cancel", &["<Ctrl>period"], |i| i.cancel());
    let cancel_action = window.lookup_action("cancel").unwrap();
    cancel_action
        .bind_property("enabled", &cancel, "visible")
        .sync_create()
        .build();
    cancel_action
        .bind_property("enabled", &refresh, "visible")
        .invert_boolean()
        .sync_create()
        .build();
    let initial_cancel = button("cancel", "process-stop-symbolic", "Stop Loading (Esc)");
    start.pack_start(&initial_cancel);
    cancel_action
        .bind_property("enabled", &initial_cancel, "visible")
        .sync_create()
        .build();
    bind("compose", &["<Ctrl>n"], |i| i.write(Write::New));
    bind("drafts", &["<Ctrl><Shift>d"], |i| {
        if let Some(window) = i.window.upgrade() {
            crate::drafts::show(&window);
        }
    });
    bind("reply", &["<Ctrl>r"], |i| i.write(Write::Reply));
    bind("reply-all", &["<Ctrl><Shift>r"], |i| {
        i.write(Write::ReplyAll)
    });
    bind("forward", &["<Ctrl><Shift>f"], |i| i.write(Write::Forward));
    bind("star", &["<Ctrl>d"], |i| i.toggle(Flag::Flagged));
    bind("seen", &["<Ctrl>m"], |i| i.toggle(Flag::Seen));
    bind("archive", &["<Ctrl>e"], |i| i.file(Destination::Archive));
    bind("trash", &["Delete"], |i| i.file(Destination::Trash));
    bind("move", &["<Ctrl><Shift>m"], |i| i.file(Destination::Choose));
    bind("undo", &["<Ctrl>z"], Inbox::undo_move);
    bind("newer", &["<Ctrl>Page_Up"], |i| i.turn(false));
    bind("older", &["<Ctrl>Page_Down"], |i| i.turn(true));
    bind("retry", &[], |i| {
        if let Some((folder, offset)) = i.failed.take() {
            i.load(folder, offset);
        } else {
            i.refresh();
        }
    });
    bind("find", &[], Inbox::find);
    bind("search", &["<Ctrl>f"], |i| {
        i.split.set_show_content(false);
        i.search.grab_focus();
        i.search.select_region(0, -1);
    });
    bind("back", &["<Alt>Left", "Escape"], |i| {
        if i.request.borrow().is_some() {
            return i.cancel();
        }
        if i.split.shows_content() && i.split.is_collapsed() {
            i.split.set_show_content(false);
        } else {
            i.search.set_text("");
        }
        i.focus_message();
    });
    inbox.accounts.connect_selected_notify(glib::clone!(
        #[weak]
        inbox,
        move |_| inbox.choose(true)
    ));
    inbox.folders.connect_selected_notify(glib::clone!(
        #[weak]
        inbox,
        move |_| inbox.choose(false)
    ));
    inbox.list.connect_row_activated(glib::clone!(
        #[weak]
        inbox,
        move |_, row| inbox.read(row.index() as usize, None)
    ));
    inbox.search.connect_changed(glib::clone!(
        #[weak]
        inbox,
        move |_| inbox.search_changed()
    ));
    inbox.search.connect_activate(glib::clone!(
        #[weak]
        inbox,
        move |_| inbox.find()
    ));
    inbox.watch_mail(&window);
    window.present();
    inbox.refresh();
    window
}

fn open_file(window: &adw::ApplicationWindow) {
    let window = window.clone();
    glib::spawn_future_local(async move {
        let dialog = gtk::FileDialog::builder().title("Open Message").build();
        match dialog.open_future(Some(&window)).await {
            Ok(file) => {
                if let Some(app) = window.application().and_downcast::<adw::Application>() {
                    reader::open(&app, &file)
                }
            }
            Err(e)
                if e.matches(gtk::DialogError::Dismissed)
                    || e.matches(gtk::DialogError::Cancelled) => {}
            Err(_) => a5os_ui::error_dialog(
                "Couldn’t open the file chooser",
                "Try opening the message from Files.",
            )
            .present(Some(&window)),
        }
    });
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.stop_sync();
        if let Some(timer) = self.sync_timer.take() {
            timer.remove();
        }
        if let Some(request) = self.request.take() {
            request.cancel();
        }
    }
}

impl Inbox {
    fn enable(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .window
            .upgrade()
            .and_then(|w| w.lookup_action(name))
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(enabled);
        }
    }

    fn begin(&self, index: Option<usize>) -> Request {
        let request = Request::default();
        if let Some(old) = self.request.replace(Some(request.clone())) {
            old.cancel();
        }
        self.mark_pending(index);
        self.busy(true);
        request
    }

    fn mark_pending(&self, index: Option<usize>) {
        if let Some(old) = self.pending.replace(index)
            && let Some(row) = self.list.row_at_index(old as i32)
        {
            row.remove_css_class("loading");
        }
        if let Some(i) = index
            && let Some(row) = self.list.row_at_index(i as i32)
        {
            row.add_css_class("loading");
        }
    }

    fn cancel(&self) {
        let Some(request) = self.request.take() else {
            return;
        };
        request.cancel();
        if self.stack.visible_child_name().as_deref() == Some("loading") {
            self.landing(Some("Loading stopped. Refresh Mail to try again."));
            return;
        }
        self.restore_choices();
        self.busy(false);
        self.focus_message();
    }

    fn restore_choices(&self) {
        if let Some(m) = self.current.borrow().as_ref() {
            self.search.set_text(&m.folder.query);
            self.submit.set_visible(false);
            if let Some(index) = self
                .addresses
                .borrow()
                .iter()
                .position(|a| *a == m.folder.account)
            {
                self.accounts.set_selected(index as u32);
            }
            if let Some(index) = m.page.folders.iter().position(|s| *s == m.folder.name) {
                self.folders.set_selected(index as u32);
            }
        }
    }

    fn busy(&self, busy: bool) {
        if busy {
            self.stop_sync();
        } else {
            self.request.take();
            self.mark_pending(None);
        }
        self.spinner.set_spinning(busy);
        let mailbox = self.current.borrow();
        self.accounts
            .set_sensitive(!busy && self.addresses.borrow().len() > 1);
        self.folders.set_sensitive(!busy && mailbox.is_some());
        // Keep list focus while loading. A second activation supersedes a read.
        self.enable("cancel", self.request.borrow().is_some());
        self.enable("refresh", !busy);
        self.enable("retry", !busy);
        self.enable("search", !busy && mailbox.is_some());
        self.enable("find", !busy && mailbox.is_some());
        self.search.set_sensitive(mailbox.is_some());
        self.search.set_editable(!busy);
        self.enable(
            "newer",
            !busy && mailbox.as_ref().is_some_and(|m| m.page.offset > 0),
        );
        self.enable(
            "older",
            !busy
                && mailbox
                    .as_ref()
                    .is_some_and(|m| m.page.offset.saturating_add(PAGE) < m.page.count),
        );
        let target = mailbox
            .as_ref()
            .is_some_and(|m| m.opened.is_some() || !m.page.items.is_empty());
        for name in ["reply", "reply-all", "forward", "seen", "star"] {
            self.enable(name, !busy && target);
        }
        self.enable("move", !busy && target);
        self.enable(
            "archive",
            !busy
                && target
                && mailbox
                    .as_ref()
                    .is_some_and(|m| m.page.special.archive.as_ref() != Some(&m.folder.name)),
        );
        self.enable(
            "trash",
            !busy
                && target
                && mailbox
                    .as_ref()
                    .is_some_and(|m| m.page.special.trash.as_ref() != Some(&m.folder.name)),
        );
        self.enable("undo", !busy && self.undo.borrow().is_some());
    }

    fn retry(&self, msg: &str) {
        self.banner.set_title(msg);
        self.banner.set_revealed(true);
        self.busy(false);
    }

    fn landing(&self, detail: Option<&str>) {
        self.clear_undo();
        self.current.replace(None);
        self.addresses.borrow_mut().clear();
        self.clear_reader(false);
        self.list.remove_all();
        let state = a5os_ui::empty_state(
            "mail-unread-symbolic",
            if detail.is_some() {
                "Can’t open Mail"
            } else {
                "Add an email account"
            },
            detail.unwrap_or(
                "Connect your email in Online Accounts, then refresh Mail to see your inbox.",
            ),
        );
        let primary = a5os_ui::primary_button("Open Online Accounts");
        primary.set_action_name(Some("win.accounts"));
        primary.set_halign(gtk::Align::Center);
        primary.set_margin_top(12);
        state.append(&primary);
        let open = gtk::Button::builder()
            .label("Open a Message…")
            .action_name("win.open")
            .halign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        state.append(&open);
        if let Some(old) = self.stack.child_by_name("start") {
            self.stack.remove(&old);
        }
        self.stack.add_named(&pane(&state), Some("start"));
        self.stack.set_visible_child_name("start");
        self.busy(false);
    }

    fn refresh(self: &Rc<Self>) {
        if self.spinner.is_spinning() {
            return;
        }
        let request = self.begin(None);
        self.banner.set_revealed(false);
        self.failed.take();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let accounts = worker(account::accounts).await;
            let Some(inbox) = weak.upgrade() else { return };
            if request.cancelled() {
                return;
            }
            let list = match accounts {
                Ok(list) if list.is_empty() => return inbox.landing(None),
                Ok(list) => list,
                Err(msg) if inbox.current.borrow().is_some() => return inbox.retry(msg),
                Err(msg) => return inbox.landing(Some(msg)),
            };
            let (folder, offset) = inbox
                .current
                .borrow()
                .as_ref()
                .filter(|m| list.contains(&m.folder.account))
                .map(|m| (m.folder.clone(), m.page.offset))
                .unwrap_or_else(|| (Folder::new(list[0].clone(), "INBOX".into()), 0));
            let names = list.iter().map(|a| a.email.as_str()).collect::<Vec<_>>();
            inbox
                .accounts
                .set_model(Some(&gtk::StringList::new(&names)));
            inbox.accounts.set_visible(list.len() > 1);
            inbox.address.set_label(&list[0].email);
            inbox.address.set_tooltip_text(Some(&list[0].email));
            inbox.address.set_visible(list.len() == 1);
            inbox.addresses.replace(list);
            inbox.load(folder, offset);
        });
    }

    fn choose(self: &Rc<Self>, account_changed: bool) {
        if self.spinner.is_spinning() {
            return;
        }
        let Some(account) = self
            .addresses
            .borrow()
            .get(self.accounts.selected() as usize)
            .cloned()
        else {
            return;
        };
        let name = if account_changed {
            "INBOX".into()
        } else {
            let Some(name) = self
                .current
                .borrow()
                .as_ref()
                .and_then(|m| m.page.folders.get(self.folders.selected() as usize))
                .cloned()
            else {
                return;
            };
            name
        };
        self.load(Folder::new(account, name), 0);
    }

    fn turn(self: &Rc<Self>, older: bool) {
        if let Some(m) = self.current.borrow().as_ref() {
            let offset = if older {
                m.page.offset.saturating_add(PAGE)
            } else {
                m.page.offset.saturating_sub(PAGE)
            };
            self.load(m.folder.clone(), offset);
        }
    }

    fn load(self: &Rc<Self>, folder: Folder, offset: u32) {
        self.last_sync.set(std::time::Instant::now());
        let open = self
            .current
            .borrow()
            .as_ref()
            .filter(|m| {
                m.folder.account == folder.account
                    && m.folder.name == folder.name
                    && m.folder.query == folder.query
                    && m.page.offset == offset
            })
            .and_then(|m| m.opened.as_ref().map(|(item, _)| item.clone()));
        let request = self.begin(None);
        self.banner.set_revealed(false);
        self.failed.take();
        let fallback = folder.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let check = request.clone();
            let result =
                worker(move || Ok((folder.page(offset, open.as_ref(), &check)?, folder))).await;
            if request.cancelled() {
                return;
            }
            let Some(inbox) = weak.upgrade() else { return };
            match result {
                Ok((page, folder)) => {
                    inbox.banner.set_revealed(false);
                    inbox.populate(folder, page);
                }
                Err(msg) => {
                    if inbox
                        .current
                        .borrow()
                        .as_ref()
                        .is_some_and(|m| !inbox.addresses.borrow().contains(&m.folder.account))
                    {
                        inbox.current.replace(None);
                    }
                    if inbox.current.borrow().is_none() {
                        // Keep other accounts reachable if the first server is offline.
                        inbox.stack.set_visible_child_name("mail");
                        inbox.list.remove_all();
                        inbox.list.set_placeholder(Some(&a5os_ui::empty_state(
                            "dialog-warning-symbolic",
                            "Can’t load messages",
                            msg,
                        )));
                        inbox.folders.set_model(None::<&gtk::StringList>);
                        inbox.range.set_label("");
                        inbox.clear_reader(false);
                    } else {
                        inbox.failed.replace(Some((fallback, offset)));
                        inbox.banner.set_title(msg);
                        inbox.banner.set_revealed(true);
                    }
                }
            }
            inbox.restore_choices();
            inbox.busy(false);
            if !inbox.split.is_collapsed() || !inbox.split.shows_content() {
                inbox.focus_message();
            }
        });
    }

    fn populate(&self, folder: Folder, page: Page) {
        let mut old = self.current.take();
        if old
            .as_ref()
            .is_some_and(|m| m.folder.account != folder.account)
        {
            self.clear_undo();
        }
        let refresh = old.as_ref().is_some_and(|m| {
            m.folder.account == folder.account
                && m.folder.name == folder.name
                && m.page.validity == page.validity
                && m.page.offset == page.offset
        });
        let opened = old.as_mut().filter(|_| refresh).and_then(|m| {
            let (item, letter) = m.opened.take()?;
            let latest = page
                .items
                .iter()
                .chain(&page.off_page)
                .find(|i| i.uid == item.uid)?;
            Some((latest.clone(), letter))
        });
        if old.as_ref().is_none_or(|m| m.page.folders != page.folders) {
            let names = page
                .folders
                .iter()
                .map(|s| crate::transfer::folder_title(s))
                .collect::<Vec<_>>();
            let names = names.iter().map(String::as_str).collect::<Vec<_>>();
            self.folders.set_model(Some(&gtk::StringList::new(&names)));
            if let Some(index) = page.folders.iter().position(|name| *name == folder.name) {
                self.folders.set_selected(index as u32);
            }
        }
        let total = page.count;
        self.range.set_label(&match total {
            0 => "No messages".into(),
            1 => "1 message".into(),
            _ => format!(
                "{}–{} of {total}",
                page.offset + 1,
                total.min(page.offset.saturating_add(PAGE))
            ),
        });
        self.reconcile(
            old.as_ref().filter(|_| refresh).map(|m| &m.page),
            &page,
            opened.as_ref().map(|(item, _)| item.uid),
        );
        if page.items.is_empty() {
            let state = if folder.query.is_empty() {
                a5os_ui::empty_state("mail-read-symbolic", "No messages in this folder", "")
            } else {
                a5os_ui::empty_state(
                    "system-search-symbolic",
                    "No matches",
                    "Try another name or subject.",
                )
            };
            self.list.set_placeholder(Some(&state));
        }
        if let Some((item, _)) = &opened {
            self.update_tools(item);
        } else {
            self.clear_reader(!page.items.is_empty());
        }
        self.current.replace(Some(Mailbox {
            folder,
            page,
            opened,
        }));
        self.stack.set_visible_child_name("mail");
    }

    fn search_changed(self: &Rc<Self>) {
        if self.spinner.is_spinning() {
            return;
        }
        let query = self.search.text();
        let changed = self
            .current
            .borrow()
            .as_ref()
            .is_some_and(|m| m.folder.query != query.trim());
        self.submit.set_visible(changed && !query.trim().is_empty());
        if changed && query.is_empty() {
            // Replacing a selection first deletes it. Wait until the entry
            // has processed the insertion before treating it as Clear.
            glib::idle_add_local_once(glib::clone!(
                #[weak(rename_to=inbox)]
                self,
                move || {
                    if inbox.search.text().is_empty() {
                        inbox.find();
                    }
                }
            ));
        }
    }

    fn find(self: &Rc<Self>) {
        if self.spinner.is_spinning() {
            return;
        }
        let current = self.current.borrow();
        let Some(m) = current.as_ref() else { return };
        let query = self.search.text().trim().to_owned();
        if query == m.folder.query {
            self.focus_message();
            return;
        }
        let mut folder = m.folder.clone();
        folder.query = query;
        self.load(folder, 0);
    }

    fn focus_message(&self) {
        let current = self.current.borrow();
        let Some(m) = current.as_ref() else { return };
        let index = match &m.opened {
            Some((item, _)) => m.page.items.iter().position(|row| row.uid == item.uid),
            None => Some(0),
        };
        // A refresh may push the open message onto the next page. Keep
        // shortcuts on that message until a different row is focused.
        if index.is_none()
            && !self.split.is_collapsed()
            && let Some(reader) = self.reader.visible_child()
        {
            reader.grab_focus();
            return;
        }
        let index = index.unwrap_or(0) as i32;
        if let Some(row) = self.list.row_at_index(index).filter(|r| r.is_visible()) {
            row.grab_focus();
        } else {
            self.list.child_focus(gtk::DirectionType::TabForward);
        }
    }

    fn clear_reader(&self, has_messages: bool) {
        self.tools.set_visible(false);
        self.split.set_show_content(false);
        let state = if has_messages {
            a5os_ui::empty_state("mail-read-symbolic", "Select a message", "")
        } else {
            let state = gtk::Box::builder()
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build();
            let compose = a5os_ui::primary_button("New Message");
            compose.set_action_name(Some("win.compose"));
            compose.set_tooltip_text(Some("Write a New Message (Ctrl+N)"));
            state.append(&compose);
            state
        };
        motion::replace_page(&self.reader, &pane(&state), false);
    }

    fn alert(&self, msg: &str) {
        if let Some(window) = self.window.upgrade() {
            a5os_ui::error_dialog("Mail couldn’t finish", msg).present(Some(&window));
        }
    }

    fn focused(&self) -> Option<usize> {
        if self.split.is_collapsed() && self.split.shows_content() {
            return None;
        }
        self.list
            .focus_child()
            .and_downcast::<gtk::ListBoxRow>()
            .filter(|row| row.has_focus() && row.is_visible())
            .and_then(|row| row.index().try_into().ok())
    }

    fn read(self: &Rc<Self>, index: usize, then: Option<Write>) {
        if self.spinner.is_spinning() && self.pending.get().is_none() {
            return;
        }
        let current = self.current.borrow();
        let Some(m) = current.as_ref() else { return };
        let Some(item) = m.page.items.get(index).cloned() else {
            return;
        };
        if m.opened.as_ref().is_some_and(|(i, _)| i.uid == item.uid) {
            self.cancel();
            self.split.set_show_content(true);
            return;
        }
        let folder = m.folder.clone();
        let validity = m.page.validity;
        let request = self.begin(Some(index));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let check = request.clone();
            let result = worker(move || folder.read(validity, &item, &check)).await;
            if request.cancelled() {
                return;
            }
            let Some(inbox) = weak.upgrade() else { return };
            inbox.busy(false);
            match result {
                Ok(letter) => {
                    let mut current = inbox.current.borrow_mut();
                    let Some(m) = current.as_mut() else { return };
                    if let Some((old, _)) = m.opened.take()
                        && let Some(pos) = m.page.items.iter().position(|i| i.uid == old.uid)
                    {
                        select_row(&inbox.list.row_at_index(pos as i32).unwrap(), false);
                    }
                    select_row(&inbox.list.row_at_index(index as i32).unwrap(), true);
                    let page = reader::page(&letter);
                    motion::replace_page(&inbox.reader, &page, true);
                    let item = m.page.items[index].clone();
                    inbox.update_tools(&item);
                    m.opened = Some((item, letter));
                    drop(current);
                    inbox.split.set_show_content(true);
                    if inbox.split.is_collapsed() {
                        page.grab_focus();
                    } else {
                        inbox.focus_message();
                    }
                    if let Some(mode) = then {
                        inbox.write(mode);
                    }
                }
                Err(msg) => inbox.alert(msg),
            }
        });
    }

    fn update_tools(&self, item: &Item) {
        self.tools.set_visible(true);
        self.star.set_active(item.starred);
        self.seen.set_active(item.read);
        for (button, icon, label) in [
            if item.read {
                (&self.seen, "mail-read-symbolic", "Mark as Unread (Ctrl+M)")
            } else {
                (&self.seen, "mail-unread-symbolic", "Mark as Read (Ctrl+M)")
            },
            if item.starred {
                (&self.star, "starred-symbolic", "Remove Star (Ctrl+D)")
            } else {
                (&self.star, "non-starred-symbolic", "Star Message (Ctrl+D)")
            },
        ] {
            button.set_icon_name(icon);
            button.set_tooltip_text(Some(label));
            button.update_property(&[gtk::accessible::Property::Label(label)]);
        }
    }

    fn toggle(self: &Rc<Self>, flag: Flag<'static>) {
        let current = self.current.borrow();
        let Some(m) = current.as_ref() else { return };
        let Some(item) = self
            .focused()
            .and_then(|i| m.page.items.get(i))
            .or_else(|| m.opened.as_ref().map(|(item, _)| item))
        else {
            return;
        };
        let uid = item.uid;
        let folder = m.folder.clone();
        let validity = m.page.validity;
        let seen = flag == Flag::Seen;
        let enable = if seen { !item.read } else { !item.starred };
        self.busy(true);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = worker(move || folder.flag(validity, uid, flag, enable)).await;
            let Some(inbox) = weak.upgrade() else { return };
            {
                let mut current = inbox.current.borrow_mut();
                let Some(m) = current.as_mut() else { return };
                let update = |item: &mut Item| {
                    if seen {
                        item.read = enable;
                    } else {
                        item.starred = enable;
                    }
                };
                if result.is_ok()
                    && let Some((index, item)) = m
                        .page
                        .items
                        .iter_mut()
                        .enumerate()
                        .find(|(_, i)| i.uid == uid)
                {
                    update(item);
                    let active = m.opened.as_ref().is_some_and(|(i, _)| i.uid == uid);
                    update_row(
                        &inbox.list.row_at_index(index as i32).unwrap(),
                        item,
                        active,
                    );
                }
                if let Some((opened, _)) = &mut m.opened {
                    if opened.uid == uid && result.is_ok() {
                        update(opened);
                    }
                    inbox.update_tools(opened);
                }
            }
            inbox.busy(false);
            if let Err(msg) = result {
                inbox.alert(msg);
            }
        });
    }

    fn write(self: &Rc<Self>, mode: Write) {
        let Some(app) = self
            .window
            .upgrade()
            .and_then(|w| w.application())
            .and_downcast::<adw::Application>()
        else {
            return;
        };
        let current = self.current.borrow();
        let account = current.as_ref().map(|m| m.folder.account.clone());
        let draft = match mode {
            Write::New => Draft::default(),
            _ => {
                let Some(m) = current.as_ref() else { return };
                if let Some(index) = self.focused()
                    && m.opened
                        .as_ref()
                        .is_none_or(|(i, _)| i.uid != m.page.items[index].uid)
                {
                    return self.read(index, Some(mode));
                }
                let Some((_, letter)) = &m.opened else { return };
                if matches!(mode, Write::Forward) {
                    Draft::forward(letter)
                } else {
                    Draft::reply(
                        letter,
                        &m.folder.account.email,
                        matches!(mode, Write::ReplyAll),
                    )
                }
            }
        };
        compose::open(&app, account, draft);
    }
}

fn update_row(row: &gtk::ListBoxRow, item: &Item, active: bool) {
    let row_content = gtk::Box::new(Horizontal, 6);
    let dot = gtk::Image::from_icon_name("media-record-symbolic");
    dot.set_pixel_size(8);
    dot.set_opacity(if item.read { 0. } else { 1. });
    dot.add_css_class("accent");
    row_content.append(&dot);
    let body = gtk::Box::new(Vertical, 3);
    row_content.append(&body);
    let line = gtk::Box::new(Horizontal, 8);
    let header = &item.header;
    let label = |s: &str| {
        gtk::Label::builder()
            .label(s)
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build()
    };
    let from = label(&header.from);
    if !item.read {
        from.add_css_class("heading");
    }
    line.append(&from);
    if item.starred {
        let star = gtk::Image::from_icon_name("starred-symbolic");
        star.set_pixel_size(13);
        star.add_css_class("a5os-muted");
        line.append(&star);
    }
    let date = reader::date(header.date, true);
    line.append(
        &gtk::Label::builder()
            .label(&date)
            .css_classes(["a5os-muted", "caption"])
            .build(),
    );
    body.append(&line);
    let subject = label(header.title());
    subject.add_css_class("a5os-muted");
    body.append(&subject);
    let status = if item.read { "Read" } else { "Unread" };
    let star = if item.starred { ", starred" } else { "" };
    row.update_property(&[gtk::accessible::Property::Label(&format!(
        "{status}{star}, {}, {}, {date}",
        header.from,
        header.title()
    ))]);
    row.set_child(Some(&row_content));
    select_row(row, active);
}

fn select_row(row: &gtk::ListBoxRow, active: bool) {
    row.update_state(&[gtk::accessible::State::Selected(Some(active))]);
    if active {
        row.add_css_class("current");
    } else {
        row.remove_css_class("current");
    }
}

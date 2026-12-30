mod storage;
mod view;

use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use storage::{Drive, Request};

struct Window {
    split: adw::OverlaySplitView,
    list: gtk::ListBox,
    page: gtk::ScrolledWindow,
    overlay: adw::ToastOverlay,
    spinner: gtk::Spinner,
    title: adw::WindowTitle,
    disks: RefCell<Vec<Drive>>,
    queries: RefCell<Rc<[view::Usage]>>,
    usage: RefCell<Option<glib::JoinHandle<()>>>,
    bus: RefCell<Option<gio::DBusConnection>>,
    watchers: RefCell<Vec<gio::SignalSubscription>>,
    scheduled: Cell<bool>,
    busy: Cell<bool>,
    dirty: Cell<bool>,
}

impl Window {
    fn schedule(self: &Rc<Self>) {
        if self.scheduled.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(180), move || {
            if let Some(this) = weak.upgrade() {
                this.scheduled.set(false);
                this.reload(None, true);
            }
        });
    }

    async fn connect(self: &Rc<Self>) -> Result<gio::DBusConnection, String> {
        if let Some(bus) = self.bus.borrow().clone() {
            return Ok(bus);
        }
        let bus = gio::bus_get_future(gio::BusType::System)
            .await
            .map_err(|e| e.to_string())?;
        let weak = Rc::downgrade(self);
        let devices = bus.subscribe_to_signal(
            Some(storage::SERVICE),
            None,
            None,
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |s| {
                // Job progress does not affect the drive model. ObjectManager
                // signals carry the changed object's path in the first argument.
                const JOBS: &str = "/org/freedesktop/UDisks2/jobs/";
                let job = match s.signal_name {
                    "PropertiesChanged" => s.object_path.starts_with(JOBS),
                    "InterfacesAdded" | "InterfacesRemoved" => s
                        .parameters
                        .try_child_value(0)
                        .is_some_and(|path| path.str().is_some_and(|p| p.starts_with(JOBS))),
                    _ => return,
                };
                if !job && let Some(this) = weak.upgrade() {
                    this.schedule();
                }
            },
        );
        let weak = Rc::downgrade(self);
        let owner = bus.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            None,
            Some(storage::SERVICE),
            gio::DBusSignalFlags::NONE,
            move |_| {
                if let Some(this) = weak.upgrade() {
                    this.schedule();
                }
            },
        );
        self.watchers.replace(vec![devices, owner]);
        self.bus.replace(Some(bus.clone()));
        Ok(bus)
    }

    fn reload(self: &Rc<Self>, action: Option<Request>, automatic: bool) {
        if self.busy.replace(true) {
            if action.is_some() {
                self.message("Refreshing disks. Try again in a moment.");
            }
            self.dirty.set(true);
            return;
        }
        self.spinner.start();
        if action.is_some() {
            self.page.set_sensitive(false);
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = match this.connect().await {
                Err(e) => Err(e),
                Ok(bus) => {
                    if let Some(action) = action {
                        let connection = bus.clone();
                        let method = action.method;
                        let outcome = gio::spawn_blocking(move || action.run(&connection))
                            .await
                            .unwrap();
                        match outcome {
                            Err(e) => this.message(&format!("{method} failed. {e}")),
                            Ok(()) if method == "Eject" => this.message("Media ejected"),
                            Ok(()) => (),
                        }
                    }
                    gio::spawn_blocking(move || storage::load(&bus))
                        .await
                        .unwrap()
                }
            };
            this.spinner.stop();
            this.page.set_sensitive(true);
            this.busy.set(false);
            this.render(result, automatic);
            if this.dirty.replace(false) {
                this.schedule();
            }
        });
    }

    fn message(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        toast.set_timeout(3);
        self.overlay.add_toast(toast);
    }

    fn render(self: &Rc<Self>, result: Result<Vec<Drive>, String>, automatic: bool) {
        let previous = self.disks.take();
        let selected = self.list.selected_row().map(|row| row.index() as usize);
        // Keep the sidebar for volume and health changes. Only rebuild the
        // page if the selected device (including action requests) changed.
        let result = match result {
            Ok(disks)
                if let Some(index) = selected
                    && index < disks.len()
                    && disks
                        .iter()
                        .map(view::sidebar_key)
                        .eq(previous.iter().map(view::sidebar_key)) =>
            {
                if previous[index] != disks[index] {
                    self.show(&disks[index]);
                } else if !automatic {
                    self.refresh_usage();
                }
                self.disks.replace(disks);
                return;
            }
            other => other,
        };
        let selected = selected.and_then(|i| previous.get(i)).map(|d| &d.id);
        let mut index = 0;
        let focused = self.list.focus_child().is_some();
        self.cancel_usage();
        self.queries.take();
        self.list.remove_all();
        self.title.set_title("Disks");
        self.title.set_subtitle("");
        match result {
            Err(error) => {
                let state =
                    a5os_ui::empty_state("dialog-warning-symbolic", "Can’t read disks", &error);
                let retry = a5os_ui::primary_button("Try Again");
                retry.set_halign(gtk::Align::Center);
                retry.set_action_name(Some("win.refresh"));
                state.append(&retry);
                self.page.set_child(Some(&state));
            }
            Ok(disks) if disks.is_empty() => self.page.set_child(Some(&a5os_ui::empty_state(
                "drive-harddisk-symbolic",
                "No disks found",
                "Connect a drive with media to see it here.",
            ))),
            Ok(disks) => {
                for (n, d) in disks.iter().enumerate() {
                    if Some(&d.id) == selected {
                        index = n as i32;
                    }
                    self.list.append(&view::sidebar_item(d));
                }
                self.disks.replace(disks);
                if let Some(row) = self.list.row_at_index(index) {
                    self.list.select_row(Some(&row));
                    if focused {
                        row.grab_focus();
                    }
                }
            }
        }
    }
}

fn activate(app: &adw::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }
    a5os_ui::init();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Disks")
        .default_width(940)
        .default_height(665)
        .width_request(320)
        .height_request(360)
        .build();
    a5os_ui::style_window(&window);
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::gdk::Display::default().unwrap(),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let split = adw::OverlaySplitView::builder()
        .min_sidebar_width(220.)
        .max_sidebar_width(274.)
        .sidebar_width_fraction(0.26)
        .build();
    split.connect_collapsed_notify(glib::clone!(
        #[weak]
        window,
        move |s| {
            if s.is_collapsed() {
                window.add_css_class("compact");
            } else {
                window.remove_css_class("compact");
            }
        }
    ));
    let list = gtk::ListBox::builder()
        .css_classes(["navigation-sidebar"])
        .build();
    // When the compact switcher disappears, keep focus on the same drive.
    // Letting GTK pick the last focusable sidebar row changes the selected disk.
    split.connect_collapsed_notify(glib::clone!(
        #[weak]
        list,
        move |split| {
            if !split.is_collapsed()
                && let Some(row) = list.selected_row()
            {
                row.grab_focus();
            }
        }
    ));
    let sidebar = adw::ToolbarView::new();
    sidebar.add_css_class("a5os-sidebar");
    let sidebar_header = adw::HeaderBar::new();
    sidebar_header.set_title_widget(Some(&adw::WindowTitle::new("Disks", "")));
    sidebar.add_top_bar(&sidebar_header);
    sidebar.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build(),
    ));
    split.set_sidebar(Some(&sidebar));
    let page = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&a5os_ui::empty_state(
            "drive-harddisk-symbolic",
            "Reading disks…",
            "",
        ))
        .build();
    window.set_content(Some(&split));
    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&page));
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("Disks", "");
    header.set_title_widget(Some(&title));
    let toggle = a5os_ui::button("sidebar-show-symbolic", "Show Drives");
    toggle.set_visible(false);
    toggle.connect_clicked(glib::clone!(
        #[weak]
        split,
        move |_| split.set_show_sidebar(!split.shows_sidebar())
    ));
    header.pack_start(&toggle);
    let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh (Ctrl+R)");
    refresh.set_action_name(Some("win.refresh"));
    header.pack_end(&refresh);
    let spinner = gtk::Spinner::new();
    header.pack_end(&spinner);
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&overlay));
    split.set_content(Some(&toolbar));
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 720sp").unwrap());
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    narrow.add_setter(&toggle, "visible", Some(&true.to_value()));
    window.add_breakpoint(narrow);
    let this = Rc::new(Window {
        split,
        list,
        page,
        overlay,
        spinner,
        title,
        disks: Default::default(),
        queries: Default::default(),
        usage: Default::default(),
        bus: Default::default(),
        watchers: Default::default(),
        scheduled: Cell::new(false),
        busy: Cell::new(false),
        dirty: Cell::new(false),
    });
    this.list.connect_row_selected(glib::clone!(
        #[weak]
        this,
        move |_, row| {
            if let Some(row) = row
                && let Some(disk) = this.disks.borrow().get(row.index() as usize)
            {
                this.show(disk);
            }
        }
    ));
    this.list.connect_row_activated(glib::clone!(
        #[weak]
        this,
        move |_, _| {
            if this.split.is_collapsed() {
                this.split.set_show_sidebar(false);
            }
        }
    ));
    let action = gio::SimpleAction::new("refresh", None);
    action.connect_activate(glib::clone!(
        #[strong]
        this,
        move |_, _| this.reload(None, false)
    ));
    window.add_action(&action);
    let close = gio::SimpleAction::new("close", None);
    close.connect_activate(glib::clone!(
        #[weak]
        window,
        move |_, _| window.close()
    ));
    window.add_action(&close);
    app.set_accels_for_action("win.refresh", &["<Ctrl>r", "F5"]);
    app.set_accels_for_action("win.close", &["<Ctrl>w", "<Ctrl>q"]);
    window.present();
    this.reload(None, false);
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("org.a5os.Disks")
        .build();
    app.connect_activate(activate);
    #[cfg(test)]
    return app.run_with_args(&["a5os-disks"]);
    #[cfg(not(test))]
    app.run()
}

#[test]
#[ignore = "Run on the private bus via tests/ui.sh"]
fn fixture_window() {
    assert_eq!(
        std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(),
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()
    );
    assert_eq!(std::env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    assert_eq!(main(), glib::ExitCode::SUCCESS);
}

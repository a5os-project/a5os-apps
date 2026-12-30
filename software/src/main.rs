mod activation;
mod activity;
mod appstream;
mod details;
mod files;
mod flatpak;
mod history;
mod labs;
mod labview;
mod model;
mod portable;
mod previews;
mod projects;
mod shortlist;
mod sidebar;
mod soar;
mod sources;
mod views;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use model::{App, Catalog, Scope};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const TABS: [(&str, &str, &str); 5] = [
    ("explore", "Discover", "find-location-symbolic"),
    ("installed", "Installed", "object-select-symbolic"),
    ("updates", "Updates", "software-update-available-symbolic"),
    ("shortlist", "Shortlist", "starred-symbolic"),
    ("labs", "Labs", "applications-science-symbolic"),
];

fn main() -> glib::ExitCode {
    glib::set_application_name("Software");
    let app = adw::Application::builder()
        .application_id("org.a5os.Software")
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    for (name, description) in [
        (
            "mode",
            "Show overview, installed, updates, updated, shortlist or labs",
        ),
        ("search", "Search apps and tools"),
        ("details", "Show an application by ID"),
    ] {
        app.add_main_option(
            name,
            glib::Char::from(0),
            glib::OptionFlags::NONE,
            glib::OptionArg::String,
            description,
            Some("TEXT"),
        );
    }
    app.connect_startup(|app| {
        a5os_appearance::init();
        activation::register(app);
        let style = gtk::CssProvider::new();
        style.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        // GTK 4.20+ manages media queries separately for each provider.
        let contrast = move |manager: &adw::StyleManager| {
            let nick = if manager.is_high_contrast() {
                "more"
            } else {
                "no-preference"
            };
            if let Some(value) = style
                .find_property("prefers-contrast")
                .and_then(|property| glib::EnumClass::with_type(property.value_type()))
                .and_then(|values| values.to_value_by_nick(nick))
            {
                style.set_property_from_value("prefers-contrast", &value);
            }
        };
        let manager = adw::StyleManager::default();
        contrast(&manager);
        manager.connect_high_contrast_notify(contrast);
        for (name, key) in [
            ("win.refresh", "<Ctrl>r"),
            ("win.search", "<Ctrl>f"),
            ("win.explore", "<Ctrl>1"),
            ("win.installed", "<Ctrl>2"),
            ("win.updates", "<Ctrl>3"),
            ("win.shortlist", "<Ctrl>4"),
            ("win.labs", "<Ctrl>5"),
        ] {
            app.set_accels_for_action(name, &[key]);
        }
        app.set_accels_for_action("window.close", &["<Ctrl>w", "<Ctrl>q"]);
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            Store::open(app);
        }
    });
    app.connect_command_line(|app, line| {
        let options = line.options_dict();
        app.activate();
        let Some(window) = app.active_window().and_downcast::<adw::ApplicationWindow>() else {
            return glib::ExitCode::FAILURE;
        };
        if window.visible_dialog().is_some() {
            return glib::ExitCode::FAILURE;
        }
        if let Some(id) = options.lookup::<String>("details").ok().flatten() {
            let _ = gtk::prelude::WidgetExt::activate_action(
                &window,
                "win.details",
                Some(&id.to_variant()),
            );
        } else if let Some(query) = options.lookup::<String>("search").ok().flatten() {
            let _ = gtk::prelude::WidgetExt::activate_action(
                &window,
                "win.query",
                Some(&query.to_variant()),
            );
        } else if let Some(mode) = options.lookup::<String>("mode").ok().flatten() {
            let name = match mode.as_str() {
                "overview" | "explore" => "win.explore",
                "installed" => "win.installed",
                "updates" => "win.updates",
                "updated" | "history" => "win.history",
                "shortlist" => "win.shortlist",
                "labs" => "win.labs",
                _ => return glib::ExitCode::FAILURE,
            };
            let _ = gtk::prelude::WidgetExt::activate_action(&window, name, None);
        } else if let Some(arg) = line.arguments().get(1) {
            let uri = line.create_file_for_arg(arg).uri();
            let _ = gtk::prelude::WidgetExt::activate_action(
                &window,
                "win.open-file",
                Some(&uri.to_variant()),
            );
        }
        glib::ExitCode::SUCCESS
    });
    app.run()
}

#[derive(Default)]
struct Resource<T> {
    value: Option<T>,
    error: Option<String>,
    task: Option<gio::Cancellable>,
}

impl<T> Resource<T> {
    fn start(&mut self) -> gio::Cancellable {
        self.cancel();
        let task = gio::Cancellable::new();
        self.task = Some(task.clone());
        self.error = None;
        task
    }

    fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }

    fn finish(&mut self, result: Result<T, String>) {
        self.task = None;
        match result {
            Ok(value) => {
                self.value = Some(value);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }
}

#[derive(Default)]
struct Data {
    catalog: Resource<Catalog>,
    installed: Resource<Vec<App>>,
    updates: Resource<Vec<App>>,
}

impl Data {
    fn installed(&self, app: &App) -> Option<&App> {
        self.occupant(app).filter(|a| a.origin == app.origin)
    }

    fn occupant(&self, app: &App) -> Option<&App> {
        self.installed
            .value
            .as_ref()?
            .iter()
            .find(|a| a.same_installation(app))
    }

    fn update(&self, app: &App) -> Option<&App> {
        self.updates
            .value
            .as_ref()?
            .iter()
            .find(|a| a.same_installation(app) && a.origin == app.origin && a.commit != app.commit)
    }

    // Prefer a personal installation, then the system copy. Both are always
    // listed separately under Installed, even with the same version and ID.
    fn resolve<'a>(&'a self, app: &'a App) -> &'a App {
        if app.origin != "flathub" {
            return self.installed(app).unwrap_or(app);
        }
        self.installed
            .value
            .iter()
            .flatten()
            .find(|a| a.same_ref(app) && a.origin == app.origin)
            .unwrap_or(app)
    }
}

struct Store {
    window: glib::WeakRef<adw::ApplicationWindow>,
    overlay: adw::ToastOverlay,
    nav: adw::NavigationView,
    views: adw::ViewStack,
    pages: [gtk::ScrolledWindow; TABS.len()],
    labs: labview::State,
    search: gtk::SearchEntry,
    sidebar: sidebar::Sidebar,
    saved: shortlist::Saved,
    spinner: gtk::Spinner,
    section: Cell<usize>,
    limit: Cell<usize>,
    data: RefCell<Data>,
    detail: RefCell<Option<details::Detail>>,
    request: RefCell<Option<String>>,
    activity: activity::Activity,
    monitors: RefCell<Vec<gio::FileMonitor>>,
}

impl Store {
    fn open(app: &adw::Application) {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Software")
            .default_width(1090)
            .default_height(770)
            .width_request(320)
            .height_request(360)
            .build();
        a5os_ui::style_window(&window);
        window.add_css_class("software");
        let views = adw::ViewStack::new();
        // Keep the workspace's libadwaita 1.6 minimum. Newer ViewStacks
        // support native crossfades and follow gtk-enable-animations.
        if views.find_property("enable-transitions").is_some() {
            views.set_property("enable-transitions", true);
            views.set_property("transition-duration", 110u32);
        }
        let pages = TABS.map(|(key, title, icon)| {
            let page = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build();
            views.add_titled_with_icon(&page, Some(key), title, icon);
            page
        });
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.add_css_class("a5os-header");
        let nav = adw::NavigationView::new();
        let sidebar = sidebar::Sidebar::new(&window, &nav, &header);
        let spinner = gtk::Spinner::new();
        header.pack_end(&spinner);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search apps or tasks")
            .tooltip_text("Search apps and tools (Ctrl+F)")
            .hexpand(true)
            .search_delay(130)
            .build();
        search.update_property(&[gtk::accessible::Property::Label("Search apps or tasks")]);
        sidebar
            .split
            .bind_property("collapsed", &search, "placeholder-text")
            .transform_to(|_, narrow: bool| {
                Some(if narrow {
                    "Search"
                } else {
                    "Search apps or tasks"
                })
            })
            .sync_create()
            .build();
        search.set_max_width_chars(42);
        search.set_width_chars(4);
        let clamp = adw::Clamp::builder()
            .maximum_size(430)
            .tightening_threshold(360)
            .child(&search)
            .build();
        header.set_title_widget(Some(&clamp));
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&views));
        let home = adw::NavigationPage::new(&toolbar, "Software");
        home.set_tag(Some("root"));
        nav.add(&home);
        let overlay = adw::ToastOverlay::new();
        let activity = activity::Activity::new();
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar.split.set_vexpand(true);
        layout.append(&sidebar.split);
        layout.append(&activity.bar);
        overlay.set_child(Some(&layout));
        window.set_content(Some(&overlay));
        let store = Rc::new(Self {
            window: window.downgrade(),
            overlay,
            nav,
            views,
            pages,
            search,
            sidebar,
            saved: shortlist::Saved::default(),
            labs: labview::State::default(),
            spinner,
            section: Cell::new(0),
            limit: Cell::new(30),
            data: RefCell::default(),
            detail: RefCell::default(),
            request: RefCell::default(),
            activity,
            monitors: RefCell::default(),
        });
        store.connect(&window);
        store.monitor();
        store.read_saved();
        store.read_labs();
        window.present();
        store.load_installed();
        // The command-line handler selects its destination after activation.
        // Opening Installed or Updates need not download a catalog.
        glib::idle_add_local_once(glib::clone!(
            #[weak]
            store,
            move || store.ensure_catalog()
        ));
    }

    fn connect(self: &Rc<Self>, window: &adw::ApplicationWindow) {
        self.connect_sidebar();
        self.connect_activity();
        window.connect_visible_dialog_notify(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |window| {
                if window.visible_dialog().is_none() {
                    s.restore_focus();
                }
            }
        ));
        // Native Escape handling runs first. This also covers focus outside
        // NavigationView, e.g. the activity bar or a result's Open button.
        let escape = gtk::EventControllerKey::new();
        escape.set_propagation_phase(gtk::PropagationPhase::Bubble);
        escape.connect_key_pressed(glib::clone!(
            #[weak(rename_to=s)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key != gdk::Key::Escape
                    || s.window
                        .upgrade()
                        .is_some_and(|w| w.visible_dialog().is_some())
                {
                    return glib::Propagation::Proceed;
                }
                if s.sidebar.split.is_collapsed() && s.sidebar.split.shows_sidebar() {
                    s.sidebar.dismiss();
                } else if s.nav.visible_page().and_then(|p| p.tag()).as_deref() != Some("root") {
                    s.nav.pop();
                } else if !s.search.text().is_empty() {
                    s.search.set_text("");
                } else {
                    return glib::Propagation::Proceed;
                }
                glib::Propagation::Stop
            }
        ));
        window.add_controller(escape);
        for name in [
            "explore",
            "shortlist",
            "labs",
            "installed",
            "updates",
            "search",
            "refresh",
            "query",
            "history",
            "details",
            "open-file",
        ] {
            let action = gio::SimpleAction::new(
                name,
                matches!(name, "query" | "details" | "open-file")
                    .then_some(glib::VariantTy::STRING),
            );
            let store = self.clone();
            action.connect_activate(move |_, arg| {
                if name == "history" {
                    store.history();
                    return;
                }
                if let Some(text) = arg.and_then(|v| v.str()) {
                    if name == "details" {
                        store.request_details(text);
                        return;
                    } else if name == "open-file" {
                        store.open_file(text);
                        return;
                    }
                }
                if name == "refresh" {
                    store.refresh();
                    return;
                }
                if matches!(name, "search" | "query") {
                    store.request.take();
                    store.nav.pop_to_tag("root");
                    store.sidebar.dismiss();
                    if let Some(text) = arg.and_then(|v| v.str()) {
                        store.search.set_text(text);
                    }
                    store.search.grab_focus();
                    store.search.select_region(0, -1);
                } else if let Some(index) = TABS.iter().position(|tab| tab.0 == name) {
                    store.navigate(index);
                }
            });
            window.add_action(&action);
        }
        let store = Rc::downgrade(self);
        self.search.connect_stop_search(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |entry| {
                entry.set_text("");
                if !s.sidebar.split.is_collapsed()
                    && let Some(row) = s.sidebar.list.selected_row()
                {
                    row.grab_focus();
                }
            }
        ));
        self.search.connect_search_changed(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |entry| {
                if entry.text().trim().is_empty() {
                    let page = TABS.get(s.section.get()).unwrap_or(&TABS[0]).0;
                    s.views.set_visible_child_name(page);
                    if page != "explore" {
                        s.spinning();
                        return;
                    }
                } else {
                    s.views.set_visible_child_name("explore");
                    s.ensure_catalog();
                }
                s.reset_search();
            }
        ));
        self.search.connect_activate(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| {
                let query = s.search.text();
                if s.labs.enabled.get()
                    && let Some(p) = sources::PROJECTS.iter().find(|p| p.matches(&query))
                    && (p.name.eq_ignore_ascii_case(query.trim())
                        || p.flatpak.eq_ignore_ascii_case(query.trim())
                        || s.section.get() == 4
                        || s.data
                            .borrow()
                            .catalog
                            .value
                            .as_ref()
                            .is_none_or(|c| s.matches(c).is_empty()))
                {
                    s.open_project(p);
                    return;
                }
                let data = s.data.borrow();
                if !s.search.text().trim().is_empty()
                    && let Some(catalog) = &data.catalog.value
                    && let Some(app) = s.matches(catalog).first()
                {
                    s.show(data.resolve(app).clone());
                }
            }
        ));
        self.nav.connect_popped(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_, page| {
                if page.tag().as_deref() == Some("project-sources") {
                    s.close_project();
                }
                if page.tag().as_deref() == Some("details") {
                    s.detail.borrow_mut().take();
                    // Shell or Lumen can request the next app before this
                    // page finishes sliding out. Release its tag immediately.
                    page.set_tag(None);
                }
                if !s.search.text().is_empty()
                    && s.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("root")
                {
                    s.search.grab_focus();
                }
            }
        ));
        window.connect_close_request(move |_| {
            if let Some(s) = store.upgrade() {
                if s.activity.busy() {
                    s.toast("Cancel the current change before closing Software.");
                    return glib::Propagation::Stop;
                }
                let mut data = s.data.borrow_mut();
                data.catalog.cancel();
                data.installed.cancel();
                data.updates.cancel();
                s.detail.borrow_mut().take();
                s.close_project();
                s.stop_tool_check();
                for monitor in s.monitors.borrow_mut().drain(..) {
                    monitor.cancel();
                }
            }
            glib::Propagation::Proceed
        });
    }

    fn monitor(self: &Rc<Self>) {
        for scope in [Scope::User, Scope::System] {
            let path = appstream::root(scope).join(".changed");
            if let Ok(monitor) = gio::File::for_path(path)
                .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            {
                monitor.connect_changed(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_, _, _, _| {
                        if !s.activity.busy() {
                            s.load_installed();
                        }
                    }
                ));
                self.monitors.borrow_mut().push(monitor);
            }
        }
    }

    fn toast(&self, message: &str) {
        self.overlay.add_toast(
            adw::Toast::builder()
                .title(message)
                .use_markup(false)
                .timeout(2)
                .build(),
        );
    }

    fn refresh(self: &Rc<Self>) {
        if self.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("project-sources") {
            self.reload_project();
            return;
        }
        if self.views.visible_child_name().as_deref() == Some("labs") {
            self.read_labs();
            return;
        }
        if self.views.visible_child_name().as_deref() == Some("installed") {
            self.read_tools();
        }
        self.load_installed();
        match self.views.visible_child_name().as_deref() {
            Some("updates") => self.load_updates(),
            Some("explore" | "shortlist") => self.load_catalog(true),
            _ => (),
        }
    }

    fn spinning(&self) {
        let data = self.data.borrow();
        let busy = data.installed.task.is_some()
            || match self.views.visible_child_name().as_deref() {
                Some("updates") => data.updates.task.is_some(),
                Some("explore" | "shortlist") => data.catalog.task.is_some(),
                _ => false,
            };
        self.spinner.set_spinning(busy);
        self.spinner.set_visible(busy);
    }

    fn confirm_source(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let dialog = adw::AlertDialog::new(
            Some("Add Flathub?"),
            Some(
                "Add the official Flathub repository at https://dl.flathub.org/repo/ for your account and download its app catalog.",
            ),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("add", "Add Flathub")]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.connect_response(
            Some("add"),
            glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_, _| {
                    let task = s.data.borrow_mut().catalog.start();
                    s.explore();
                    let weak = Rc::downgrade(&s);
                    glib::spawn_future_local(async move {
                        let result = flatpak::add_flathub(&task).await;
                        if let Some(s) = weak.upgrade()
                            && !task.is_cancelled()
                        {
                            if let Err(message) = result
                                && let Some(window) = s.window.upgrade()
                            {
                                a5os_ui::error_dialog("Couldn’t Add Flathub", &message)
                                    .present(Some(&window));
                            }
                            s.load_catalog(false);
                        }
                    });
                }
            ),
        );
        dialog.present(Some(&window));
    }

    fn ensure_catalog(self: &Rc<Self>) {
        if !matches!(
            self.views.visible_child_name().as_deref(),
            Some("explore" | "shortlist")
        ) && self.detail.borrow().is_none()
        {
            return;
        }
        let data = self.data.borrow();
        if data.catalog.task.is_some()
            || data.catalog.value.is_some()
            || data.catalog.error.is_some()
        {
            return;
        }
        drop(data);
        self.load_catalog(false);
    }

    fn load_catalog(self: &Rc<Self>, refresh: bool) {
        let task = self.data.borrow_mut().catalog.start();
        self.spinning();
        if self
            .data
            .borrow()
            .catalog
            .value
            .as_ref()
            .is_none_or(|c| c.apps.is_empty())
        {
            self.explore();
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = flatpak::catalog(&task, refresh).await;
            if let Some(s) = weak.upgrade()
                && !task.is_cancelled()
            {
                s.data.borrow_mut().catalog.finish(result);
                s.spinning();
                s.catalog_changed();
                s.render_detail();
                s.resolve_request();
            }
        });
    }

    fn load_installed(self: &Rc<Self>) {
        self.load_local(false);
    }
    fn load_updates(self: &Rc<Self>) {
        self.load_local(true);
    }

    fn load_local(self: &Rc<Self>, updates: bool) {
        let (task, first_load) = {
            let mut data = self.data.borrow_mut();
            let resource = if updates {
                &mut data.updates
            } else {
                &mut data.installed
            };
            (resource.start(), resource.value.is_none())
        };
        self.spinning();
        if first_load {
            self.library(updates);
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = flatpak::local(&task, updates).await;
            if let Some(s) = weak.upgrade()
                && !task.is_cancelled()
            {
                if updates {
                    s.data.borrow_mut().updates.finish(result);
                } else {
                    let changed = s.data.borrow().installed.value.as_ref() != result.as_ref().ok();
                    s.data.borrow_mut().installed.finish(result);
                    if changed {
                        s.explore();
                        s.compare();
                        let check = {
                            let data = s.data.borrow();
                            data.installed
                                .value
                                .as_ref()
                                .is_some_and(|apps| !apps.is_empty())
                                && data.updates.task.is_none()
                        };
                        if check {
                            s.load_updates();
                        }
                    }
                }
                s.spinning();
                s.library(false);
                s.library(true);
                s.render_detail();
                s.resolve_request();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_cancels_the_previous_request_and_keeps_good_data_on_error() {
        let mut resource = Resource::<Vec<App>>::default();
        resource.finish(Ok(vec![App::default()]));
        let first = resource.start();
        let second = resource.start();
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        resource.finish(Err("Offline".into()));
        assert_eq!(resource.value.unwrap().len(), 1);
        assert_eq!(resource.error.as_deref(), Some("Offline"));
    }

    #[test]
    fn labs_never_substitutes_a_different_origin_or_personal_remote() {
        let system = App {
            id: "dev.zed.Zed".into(),
            scope: Scope::System,
            origin: "a5os-labs".into(),
            ..App::default()
        };
        let personal = App {
            scope: Scope::User,
            ..system.clone()
        };
        let flathub = App {
            origin: "flathub".into(),
            ..system.clone()
        };
        let mut data = Data::default();
        data.installed.finish(Ok(vec![personal, flathub.clone()]));
        assert_eq!(data.resolve(&system), &system);
        assert!(data.installed(&system).is_none());
        assert_eq!(data.occupant(&system), Some(&flathub));
    }

    #[test]
    fn updates_match_scope_origin_branch_and_architecture() {
        let local = App {
            id: "org.example.Paint".into(),
            origin: "flathub".into(),
            arch: "x86_64".into(),
            branch: "stable".into(),
            commit: "a".into(),
            ..App::default()
        };
        let system = App {
            scope: Scope::System,
            ..local.clone()
        };
        let update = App {
            commit: "b".into(),
            ..system.clone()
        };
        let mut data = Data::default();
        data.installed
            .finish(Ok(vec![local.clone(), system.clone()]));
        data.updates.finish(Ok(vec![update.clone()]));
        assert_eq!(data.resolve(&system), &local);
        assert_eq!(data.update(&system), Some(&update));
        for other in [
            local,
            update,
            App {
                origin: "testing".into(),
                ..system.clone()
            },
            App {
                branch: "beta".into(),
                ..system.clone()
            },
            App {
                arch: "aarch64".into(),
                ..system.clone()
            },
        ] {
            assert!(data.update(&other).is_none());
        }
    }
}

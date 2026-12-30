use crate::{
    Data, Store, TABS, appstream,
    model::{App, Catalog},
    sidebar::CATEGORIES,
};
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    gio, glib, pango,
};
use std::rc::Rc;

pub fn text(value: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(value)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .xalign(0.)
        .css_classes(classes)
        .build()
}

pub fn icon(app: &App, size: i32) -> gtk::Image {
    if app.origin == "a5os-labs"
        && app.scope == crate::Scope::System
        && let Some(project) = crate::sources::PROJECTS
            .iter()
            .find(|p| p.labs_id() == app.id)
    {
        return crate::labs::artwork(project, size);
    }
    let image = gtk::Image::builder()
        .pixel_size(size)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    if app.origin == "flathub" {
        let other = if app.scope == crate::Scope::System {
            crate::Scope::User
        } else {
            crate::Scope::System
        };
        for scope in [app.scope, other] {
            let path = appstream::active(scope).join("icons");
            for folder in ["128x128", "64x64"] {
                let file = path.join(folder).join(format!("{}.png", app.id));
                if file.is_file() {
                    image.set_from_file(Some(file));
                    return image;
                }
            }
        }
    }
    let theme = gtk::IconTheme::for_display(&image.display());
    image.set_icon_name(Some(if theme.has_icon(&app.id) {
        &app.id
    } else {
        "package-x-generic-symbolic"
    }));
    image
}

pub fn page() -> gtk::Box {
    gtk::Box::builder()
        .orientation(Vertical)
        .spacing(22)
        .css_classes(["a5os-page"])
        .build()
}

pub fn list() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build()
}

pub fn section(title: &str) -> (gtk::Box, gtk::Box) {
    let group = gtk::Box::new(Vertical, 10);
    let top = gtk::Box::new(Horizontal, 8);
    let heading = text(title, &["a5os-section"]);
    heading.set_hexpand(true);
    heading.set_accessible_role(gtk::AccessibleRole::Heading);
    top.append(&heading);
    group.append(&top);
    (group, top)
}

pub fn flow(columns: u32) -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .homogeneous(true)
        .selection_mode(gtk::SelectionMode::None)
        .row_spacing(10)
        .column_spacing(10)
        .min_children_per_line(1)
        .max_children_per_line(columns)
        .css_classes(["tiles"])
        .build()
}

pub fn loading(message: &str) -> gtk::Box {
    let content = gtk::Box::builder()
        .orientation(Vertical)
        .spacing(10)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(true)
        .build();
    content.append(
        &gtk::Spinner::builder()
            .spinning(true)
            .width_request(28)
            .height_request(28)
            .build(),
    );
    content.append(&text(message, &["a5os-muted"]));
    content
}

pub fn error(title: &str, message: &str) -> gtk::Box {
    let state = a5os_ui::empty_state("dialog-warning-symbolic", title, message);
    let button = a5os_ui::primary_button("Try Again");
    button.set_halign(Align::Center);
    button.set_action_name(Some("win.refresh"));
    state.append(&button);
    state
}

fn warning(message: &str) -> adw::Banner {
    let banner = adw::Banner::builder()
        .use_markup(false)
        .button_label("Retry")
        .revealed(true)
        .build();
    banner.set_title(message);
    banner.connect_button_clicked(|b| {
        let _ = b.activate_action("win.refresh", None);
    });
    banner
}

impl Store {
    pub fn present_page(&self, index: usize, content: &gtk::Box) {
        let clamp = adw::Clamp::builder()
            .maximum_size(980)
            .tightening_threshold(920)
            .child(content)
            .build();
        self.pages[index].set_child(Some(&clamp));
    }

    pub fn reset_search(self: &Rc<Self>) {
        self.limit.set(30);
        self.pages[0].vadjustment().set_value(0.);
        self.explore();
    }

    pub fn catalog_changed(self: &Rc<Self>) {
        if let Some(catalog) = &self.data.borrow().catalog.value {
            let total = catalog.apps.len();
            self.sidebar.source.set_label(&if total > 0 {
                format!("Flathub  ·  {total} apps")
            } else {
                "Flatpak".into()
            });
            for (index, (key, _, _)) in CATEGORIES.iter().enumerate() {
                let row = self
                    .sidebar
                    .list
                    .row_at_index((TABS.len() + 1 + index) as i32)
                    .unwrap();
                row.set_visible(
                    catalog
                        .metadata
                        .values()
                        .any(|m| m.categories.iter().any(|k| k == key)),
                );
            }
        }
        self.explore();
        self.compare();
        self.library(false);
    }

    fn category(&self) -> Option<usize> {
        self.section.get().checked_sub(TABS.len() + 1)
    }

    pub fn matches<'a>(&self, catalog: &'a Catalog) -> Vec<&'a App> {
        let query = self.search.text();
        let mut results = catalog.search(
            &query,
            self.category()
                .filter(|_| query.trim().is_empty())
                .map(|n| CATEGORIES[n].0),
        );
        if self.labs.enabled.get() && !query.trim().is_empty() {
            // Each matching Labs listing already offers its Flathub build.
            let ids: Vec<_> = crate::sources::PROJECTS
                .iter()
                .filter(|p| !p.flatpak.is_empty() && p.matches(&query))
                .map(|p| p.flatpak)
                .collect();
            results.retain(|app| !ids.contains(&app.id.as_str()));
        }
        results
    }

    pub fn explore(self: &Rc<Self>) {
        let data = self.data.borrow();
        let query = self.search.text();
        let content = page();
        let mut projects = false;
        if !query.trim().is_empty() {
            self.on_device(&content, &query, &data);
            projects = self.project_results(&content, &query);
        }
        let Some(catalog) = &data.catalog.value else {
            let state = match &data.catalog.error {
                Some(e) => error("Can’t Load Flathub", e),
                None => loading("Loading Flathub…"),
            };
            if content.first_child().is_none() {
                self.present_page(0, &state);
            } else {
                content.append(&state);
                self.present_page(0, &content);
            }
            return;
        };
        if catalog.apps.is_empty() {
            let state = if data.catalog.task.is_some() {
                loading("Loading Flathub…")
            } else if let Some(message) = &data.catalog.error {
                error("Can’t Load Flathub", message)
            } else {
                let state = a5os_ui::empty_state(
                    "system-software-install-symbolic",
                    "Get Apps from Flathub",
                    "Add Flathub for your account to browse and install Flatpak apps.",
                );
                let add = a5os_ui::primary_button("Add Flathub");
                add.set_halign(Align::Center);
                add.connect_clicked(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_| s.confirm_source()
                ));
                state.append(&add);
                state
            };
            if content.first_child().is_none() {
                self.present_page(0, &state);
            } else {
                content.append(&state);
                self.present_page(0, &content);
            }
            return;
        }
        if let Some(message) = data.catalog.error.as_ref().or(catalog.warning.as_ref()) {
            content.append(&warning(message));
        }
        let home = query.trim().is_empty() && self.section.get() == 0;
        if home {
            self.featured(&content, catalog);
            self.present_page(0, &content);
            return;
        }
        let results = self.matches(catalog);
        if projects && results.is_empty() {
            self.present_page(0, &content);
            return;
        }
        let title = if projects {
            "More on Flathub"
        } else if !query.trim().is_empty() {
            "Search Results"
        } else if let Some(index) = self.category() {
            CATEGORIES[index].1
        } else {
            "All Apps"
        };
        let (group, top) = section(title);
        if let Some(link) = self.task_link(&query, catalog) {
            group.append(&link);
        }
        top.append(&text(
            &results.len().to_string(),
            &["a5os-muted", "numeric"],
        ));
        if results.is_empty() && content.first_child().is_some() && !query.trim().is_empty() {
            group.append(&text("No matching apps on Flathub.", &["a5os-muted"]));
        } else if results.is_empty() {
            group.append(&a5os_ui::empty_state(
                "system-search-symbolic",
                "No Apps Found",
                "Try a different name or a shorter search.",
            ));
        } else {
            let rows = list();
            for app in results.iter().take(self.limit.get()) {
                rows.append(&self.catalog_row(&data, app));
            }
            group.append(&rows);
            if results.len() > self.limit.get() {
                let more = gtk::Button::builder()
                    .label("Show More")
                    .halign(Align::Center)
                    .build();
                more.connect_clicked(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    #[weak]
                    rows,
                    move |button| {
                        let data = s.data.borrow();
                        let Some(catalog) = &data.catalog.value else {
                            return;
                        };
                        let results = s.matches(catalog);
                        let prev = s.limit.get();
                        for app in results.iter().skip(prev).take(30) {
                            rows.append(&s.catalog_row(&data, app));
                        }
                        s.limit.set(prev + 30);
                        if let Some(row) = rows.row_at_index(prev as i32) {
                            row.grab_focus();
                        }
                        button.set_visible(s.limit.get() < results.len());
                    }
                ));
                group.append(&more);
            }
        }
        content.append(&group);
        self.present_page(0, &content);
    }

    fn on_device(self: &Rc<Self>, content: &gtk::Box, query: &str, data: &Data) {
        let query = query.trim().to_lowercase();
        let rows = list();
        for (name, description, aliases) in [
            (
                "Preview",
                "View, crop and mark up images or PDFs",
                "photo picture scan screenshot rotate ocr pdf png jpeg",
            ),
            (
                "Editor",
                "Write notes, Markdown and source code",
                "text plain txt edit file code rust",
            ),
            (
                "Player",
                "Watch videos and listen to music",
                "play video audio movie mp4 mp3",
            ),
            (
                "Calculator",
                "Calculate expressions and percentages",
                "math fractions",
            ),
        ] {
            let terms = format!("{name} {description} {aliases}").to_lowercase();
            if !query.split_whitespace().all(|word| terms.contains(word)) {
                continue;
            }
            let id = format!("org.a5os.{name}");
            let Some(desktop) = gio_unix::DesktopAppInfo::new(&format!("{id}.desktop")) else {
                continue;
            };
            let row = adw::ActionRow::builder()
                .title(name)
                .subtitle(description)
                .activatable(true)
                .build();
            row.add_prefix(&gtk::Image::builder().icon_name(&id).pixel_size(40).build());
            let open = gtk::Button::builder()
                .label("Open")
                .valign(Align::Center)
                .build();
            open.connect_clicked(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_| {
                    if let Err(e) = desktop.launch(&[], gio::AppLaunchContext::NONE) {
                        s.toast(e.message());
                    }
                }
            ));
            row.set_activatable_widget(Some(&open));
            row.add_suffix(&open);
            rows.append(&row);
        }
        for app in data.installed.value.iter().flatten() {
            let terms = format!("{} {} {}", app.name, app.description, app.id).to_lowercase();
            if !query.split_whitespace().all(|word| terms.contains(word)) {
                continue;
            }
            let row = self.row(
                app,
                &format!("{} · {}", app.source(), app.scope.label()),
                true,
            );
            let open = gtk::Button::builder()
                .label("Open")
                .valign(Align::Center)
                .build();
            let app = app.clone();
            open.connect_clicked(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_| s.launch(&app)
            ));
            row.add_suffix(&open);
            rows.append(&row);
        }
        if rows.first_child().is_some() {
            let (group, _) = section("On This Computer");
            group.append(&rows);
            content.append(&group);
        }
    }

    fn catalog_row(self: &Rc<Self>, data: &Data, app: &App) -> adw::ActionRow {
        let chosen = data.resolve(app);
        let subtitle = if app.description.is_empty() {
            &app.id
        } else {
            &app.description
        };
        let row = self.row(chosen, subtitle, data.installed(chosen).is_some());
        row.add_suffix(&self.star(&app.id, &app.name));
        row
    }

    fn add_status(row: &adw::ActionRow) {
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.set_tooltip_text(Some("Installed"));
        check.update_property(&[gtk::accessible::Property::Label("Installed")]);
        row.add_suffix(&check);
    }

    fn row(self: &Rc<Self>, app: &App, subtitle: &str, installed: bool) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title_lines(1)
            .subtitle_lines(2)
            .activatable(true)
            .build();
        row.set_title(&app.name);
        row.set_subtitle(subtitle);
        row.add_prefix(&icon(app, 42));
        if installed {
            Self::add_status(&row);
        }
        let app = app.clone();
        row.connect_activated(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.show(app.clone())
        ));
        row
    }

    pub fn library(self: &Rc<Self>, updates: bool) {
        let index = if updates { 2 } else { 1 };
        let data = self.data.borrow();
        let resource = if updates {
            &data.updates
        } else {
            &data.installed
        };
        let tools = if updates { 0 } else { self.tool_count() };
        let error_message = resource.error.as_ref().or(data.installed.error.as_ref());
        if let Some(message) = error_message
            && (resource.value.as_ref().is_none_or(Vec::is_empty) || data.installed.value.is_none())
        {
            let failure = error(
                if updates {
                    "Can’t Check for Updates"
                } else {
                    "Can’t Read Installed Apps"
                },
                message,
            );
            if tools > 0
                && let Some(group) = self.tool_list()
            {
                let content = page();
                content.append(&group);
                content.append(&failure);
                self.present_page(index, &content);
            } else {
                self.present_page(index, &failure);
            }
            return;
        }
        if data.installed.value.is_none() || resource.value.is_none() {
            self.present_page(
                index,
                &loading(if updates {
                    "Checking for updates…"
                } else {
                    "Reading installed apps…"
                }),
            );
            return;
        }
        let installed = data.installed.value.as_ref().unwrap();
        let apps: Vec<_> = installed
            .iter()
            .filter(|app| !updates || data.update(app).is_some())
            .collect();
        self.sidebar.count(index, apps.len() + tools);
        if apps.is_empty() && tools == 0 {
            let (icon, title, message, button, action) = if updates {
                (
                    "object-select-symbolic",
                    "Apps Are Up to Date",
                    "No Flatpak app updates are available.",
                    "Check Again",
                    "win.refresh",
                )
            } else {
                (
                    "system-software-install-symbolic",
                    "No Installed Apps",
                    "Flatpak apps you install will appear here.",
                    "Explore Apps",
                    "win.explore",
                )
            };
            let state = a5os_ui::empty_state(icon, title, message);
            state.append(
                &gtk::Button::builder()
                    .label(button)
                    .halign(Align::Center)
                    .action_name(action)
                    .build(),
            );
            self.present_page(index, &state);
            return;
        }
        let content = page();
        let heading = gtk::Box::new(Horizontal, 8);
        let title = text(TABS[index].1, &["a5os-heading"]);
        title.set_hexpand(true);
        heading.append(&title);
        if updates && apps.len() > 1 && error_message.is_none() {
            let all = a5os_ui::primary_button("Update All");
            let targets: Vec<_> = apps
                .iter()
                .filter_map(|&old| data.update(old).map(|new| (old.clone(), new.clone())))
                .collect();
            all.connect_clicked(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_| s.confirm_updates(&targets)
            ));
            heading.append(&all);
        }
        content.append(&heading);
        if let Some(message) = error_message {
            content.append(&warning(message));
        }
        for scope in [crate::Scope::User, crate::Scope::System] {
            let rows = list();
            for app in apps.iter().filter(|a| a.scope == scope) {
                let subtitle = if let Some(new) = data.update(app) {
                    let (old, new) = if app.version == new.version {
                        (app.commit.as_str(), new.commit.as_str())
                    } else {
                        (app.release(), new.release())
                    };
                    format!("{} · {old} → {new}", app.source())
                } else {
                    format!(
                        "{} · {} · {}",
                        app.source(),
                        app.release(),
                        app.installed_size
                    )
                };
                let row = self.row(app, &subtitle, false);
                let quick = gtk::Button::builder()
                    .label(if updates { "Update" } else { "Open" })
                    .valign(Align::Center)
                    .sensitive(!self.activity.contains(app) && error_message.is_none())
                    .build();
                let target = if updates {
                    data.update(app).unwrap()
                } else {
                    app
                }
                .clone();
                quick.connect_clicked(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_| {
                        if updates {
                            s.confirm(crate::model::Change::Update, &target);
                        } else {
                            s.launch(&target);
                        }
                    }
                ));
                row.add_suffix(&quick);
                rows.append(&row);
            }
            if rows.first_child().is_some() {
                let (group, _) = section(scope.label());
                group.append(&rows);
                content.append(&group);
            }
        }
        if tools > 0
            && let Some(group) = self.tool_list()
        {
            content.append(&group);
        }
        self.present_page(index, &content);
    }
}

//! Navigation, consent and source selection. Browsing the Labs list is local.
//! One cancellable per project prevents late results from changing a new page.
use crate::{
    Store,
    model::Change,
    portable, soar,
    sources::{Build, PROJECTS, Package, Project, Source, Transaction},
    views::{list, page, section, text},
};
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Tool = (&'static Project, Package);
struct ProjectPage {
    project: &'static Project,
    scroll: gtk::ScrolledWindow,
    task: gio::Cancellable,
}

#[derive(Default)]
pub struct State {
    pub enabled: Cell<bool>,
    pub filter: Cell<usize>,
    changing: Cell<bool>,
    page: RefCell<Option<ProjectPage>>,
    tools: RefCell<Vec<Tool>>,
    checking: RefCell<Option<gio::Cancellable>>,
}

fn preference(set: Option<bool>) -> Result<bool, String> {
    let path = glib::user_config_dir().join("org.a5os.Software/labs");
    if let Some(value) = set {
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        glib::file_set_contents_full(
            &path,
            if value { b"enabled\n" } else { b"disabled\n" },
            glib::FileSetContentsFlags::CONSISTENT,
            0o600,
        )
        .map_err(|e| e.to_string())?;
    }
    let actual = match std::fs::read(path) {
        Ok(s) => s == b"enabled\n",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.to_string()),
    };
    if set.is_some_and(|v| v != actual) {
        return Err("The Labs preference changed while saving.".into());
    }
    Ok(actual)
}

impl Store {
    pub fn read_labs(self: &Rc<Self>) {
        self.labs_preference(None);
    }
    pub fn set_labs(self: &Rc<Self>, enabled: bool) {
        self.labs_preference(Some(enabled));
    }

    fn labs_preference(self: &Rc<Self>, value: Option<bool>) {
        if self.labs.changing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let hold = gio::Application::default().unwrap().hold();
        glib::spawn_future_local(async move {
            let _hold = hold;
            let result = gio::spawn_blocking(move || preference(value))
                .await
                .unwrap();
            let Some(s) = weak.upgrade() else {
                return;
            };
            s.labs.changing.set(false);
            match result {
                Ok(enabled) => {
                    s.labs.enabled.set(enabled);
                    if !enabled {
                        s.labs.filter.set(0);
                        s.stop_tool_check();
                    }
                }
                Err(e) => s.toast(&format!("Couldn’t read or save Labs settings. {e}")),
            }
            if s.section.get() == 4 {
                s.labs();
            }
            s.read_tools();
            if !s.search.text().is_empty() {
                s.explore();
            }
        });
    }

    pub fn project_results(self: &Rc<Self>, content: &gtk::Box, query: &str) -> bool {
        if !self.labs.enabled.get() {
            return false;
        }
        let rows = list();
        for p in PROJECTS.iter().filter(|p| p.matches(query)) {
            let row = adw::ActionRow::builder()
                .title(p.name)
                .subtitle(format!("{} · {} · {}", p.language, p.kind, p.summary))
                .use_markup(false)
                .subtitle_lines(2)
                .activatable(true)
                .build();
            row.add_prefix(&crate::labs::artwork(p, 40));
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            row.connect_activated(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_| s.open_project(p)
            ));
            rows.append(&row);
        }
        if rows.first_child().is_none() {
            return false;
        }
        let (group, _) = section("A5OS Labs");
        group.append(&rows);
        content.append(&group);
        true
    }

    pub fn stop_tool_check(&self) {
        if let Some(task) = self.labs.checking.take() {
            task.cancel();
        }
    }

    pub fn read_tools(self: &Rc<Self>) {
        let task = gio::Cancellable::new();
        if let Some(stale) = self.labs.checking.replace(Some(task.clone())) {
            stale.cancel();
        }
        let weak = Rc::downgrade(self);
        let enabled = self.labs.enabled.get();
        glib::spawn_future_local(async move {
            let mut found: Vec<_> = gio::spawn_blocking(|| {
                PROJECTS
                    .iter()
                    .filter(|p| portable::pin(p).is_some())
                    .filter_map(|p| {
                        portable::installed(p)
                            .ok()
                            .flatten()
                            .map(|old| (p, Package::Github(Some(old))))
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap();
            if enabled
                && !task.is_cancelled()
                && glib::find_program_in_path("soar").is_some()
                && let Ok(local) = soar::installed(&task).await
            {
                for p in PROJECTS.iter().filter(|p| !p.soar.is_empty()) {
                    if let Ok(Some(version)) = soar::current(&local, p) {
                        found.push((
                            p,
                            Package::Soar(soar::Package {
                                installed: Some(version),
                                available: None,
                                signed: false,
                            }),
                        ));
                    }
                }
            }
            if let Some(s) = weak.upgrade()
                && !task.is_cancelled()
            {
                s.labs.checking.take();
                s.labs.tools.replace(found);
                s.library(false);
            }
        });
    }

    pub fn tool_list(self: &Rc<Self>) -> Option<gtk::Box> {
        let tools = self.labs.tools.borrow();
        if tools.is_empty() {
            return None;
        }
        let (group, _) = section("Portable apps and tools");
        let rows = list();
        for (p, package) in tools.iter().cloned() {
            let info = match &package {
                Package::Github(Some(old)) => format!("GitHub Releases · {}", old.tag),
                Package::Soar(pkg) => {
                    format!("Soar · {}", pkg.installed.as_deref().unwrap_or_default())
                }
                _ => continue,
            };
            let row = adw::ActionRow::builder()
                .title(p.name)
                .subtitle(info)
                .activatable(self.labs.enabled.get())
                .build();
            row.add_prefix(&crate::labs::artwork(p, 40));
            if self.labs.enabled.get() {
                row.connect_activated(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_| s.open_project(p)
                ));
            }
            row.add_suffix(&self.tool_button(p, package, Change::Remove));
            rows.append(&row);
        }
        group.append(&rows);
        Some(group)
    }

    pub fn tool_count(&self) -> usize {
        self.labs.tools.borrow().len()
    }

    pub fn close_project(&self) {
        if let Some(page) = self.labs.page.take() {
            page.task.cancel();
        }
    }

    pub fn open_project(self: &Rc<Self>, p: &'static Project) {
        if !self.labs.enabled.get() || self.labs.page.borrow().is_some() {
            return;
        }
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.add_css_class("a5os-header");
        let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh Sources (Ctrl+R)");
        refresh.set_action_name(Some("win.refresh"));
        header.pack_end(&refresh);
        toolbar.add_top_bar(&header);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        toolbar.set_content(Some(&scroll));
        let page = adw::NavigationPage::new(&toolbar, "A5OS Labs");
        page.set_tag(Some("project-sources"));
        self.labs.page.replace(Some(ProjectPage {
            project: p,
            scroll,
            task: gio::Cancellable::new(),
        }));
        self.load_project(false);
        self.nav.push(&page);
    }

    pub fn reload_project(self: &Rc<Self>) {
        self.load_project(true);
    }

    fn load_project(self: &Rc<Self>, refresh: bool) {
        if !self.labs.enabled.get() {
            return;
        }
        let mut current = self.labs.page.borrow_mut();
        let Some(active) = current.as_mut() else {
            return;
        };
        active.task.cancel();
        active.task = gio::Cancellable::new();
        let p = active.project;
        let body = page();
        let heading = gtk::Box::new(Horizontal, 16);
        heading.append(&crate::labs::artwork(p, 64));
        let labels = gtk::Box::new(Vertical, 4);
        labels.set_hexpand(true);
        labels.append(&text(p.name, &["a5os-heading"]));
        labels.append(&text(
            &format!("{} · {} · {}", p.language, p.kind, p.topic),
            &["a5os-muted"],
        ));
        heading.append(&labels);
        body.append(&heading);
        body.append(&text(p.summary, &[]));
        let (group, top) = section("Software sources");
        top.append(&text(
            std::env::consts::ARCH,
            &["a5os-muted", "a5os-caption"],
        ));
        let rows = list();
        group.append(&rows);
        body.append(&group);
        for source in [Source::A5os, Source::Flathub, Source::Github, Source::Soar] {
            if (source == Source::Github && p.repo.is_empty())
                || (source == Source::Flathub && p.flatpak.is_empty())
                || (source == Source::Soar && p.soar.is_empty())
            {
                continue;
            }
            let row = gtk::ListBoxRow::builder()
                .visible(source != Source::A5os)
                .activatable(false)
                .focusable(false)
                .build();
            let (pending, labels) = source_row(source);
            if matches!(source, Source::Github | Source::Soar) && self.activity.has_tool(p.slug) {
                labels.append(&text("Change in progress", &["a5os-muted"]));
                row.set_child(Some(&pending));
                rows.append(&row);
                continue;
            }
            // Reuse a loaded catalog on first opening. Ctrl+R still resolves
            // the source again and install always checks the remote afresh.
            if source == Source::Flathub && !refresh {
                let data = self.data.borrow();
                if data.catalog.error.is_none()
                    && let Some(catalog) = data.catalog.value.as_ref()
                    && catalog.warning.is_none()
                    && let Some(app) = catalog.by_id(p.flatpak)
                    && app.arch == std::env::consts::ARCH
                {
                    row.set_child(Some(&self.source_content(
                        p,
                        source,
                        Ok(Build::Flatpak(app.clone())),
                        Ok(None),
                    )));
                    rows.append(&row);
                    continue;
                }
            }
            labels.append(&text("Checking availability…", &["a5os-muted"]));
            pending.append(&gtk::Spinner::builder().spinning(true).build());
            row.set_child(Some(&pending));
            rows.append(&row);
            let task = active.task.clone();
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                let result = source.check(p, &task).await;
                if task.is_cancelled() || matches!(result, Ok(Build::Unconfigured)) {
                    return;
                }
                let local = if source == Source::Github && portable::pin(p).is_some() {
                    gio::spawn_blocking(move || portable::installed(p))
                        .await
                        .unwrap()
                } else {
                    Ok(None)
                };
                if !task.is_cancelled()
                    && let Some(s) = weak.upgrade()
                {
                    let child = s.source_content(p, source, result, local);
                    row.set_child(Some(&child));
                    row.set_visible(true);
                }
            });
        }

        if !p.repo.is_empty() {
            let (links, _) = section("Project");
            let list = list();
            for (name, path) in [("Source code", ""), ("Release history", "/releases")] {
                let url = format!("https://github.com/{}{path}", p.repo);
                let row = adw::ActionRow::builder()
                    .title(name)
                    .subtitle(p.repo)
                    .activatable(true)
                    .build();
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                row.connect_activated(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_| {
                        if let Some(window) = s.window.upgrade() {
                            let weak = Rc::downgrade(&s);
                            gtk::UriLauncher::new(&url).launch(
                                Some(&window),
                                gio::Cancellable::NONE,
                                move |result| {
                                    if let Err(e) = result
                                        && let Some(s) = weak.upgrade()
                                    {
                                        s.toast(e.message());
                                    }
                                },
                            );
                        }
                    }
                ));
                list.append(&row);
            }
            links.append(&list);
            body.append(&links);
        }
        active.scroll.set_child(Some(
            &adw::Clamp::builder().maximum_size(760).child(&body).build(),
        ));
    }

    fn source_content(
        self: &Rc<Self>,
        p: &'static Project,
        source: Source,
        result: Result<Build, String>,
        local: Result<Option<portable::Installed>, String>,
    ) -> gtk::Box {
        let (row, labels) = source_row(source);
        let note = |message: &str| labels.append(&text(message, &["a5os-muted"]));
        let actions = gtk::Box::builder()
            .orientation(Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .build();
        let busy = self.activity.has_tool(p.slug);
        match result {
            Ok(Build::Unconfigured) => unreachable!("Unconfigured sources are hidden"),
            Ok(Build::Flatpak(app)) => {
                let data = self.data.borrow();
                let chosen = data.resolve(&app);
                if let Some(other) = data.occupant(chosen).filter(|a| a.origin != app.origin) {
                    note(&format!(
                        "Already installed from {} in this location. Manage that copy in Installed.",
                        other.source()
                    ));
                    return row;
                }
                let installed = data.installed(chosen).is_some();
                note(&format!(
                    "{} · {} · {}",
                    chosen.release(),
                    chosen.scope.label(),
                    if installed {
                        "Installed"
                    } else {
                        &app.download_size
                    }
                ));
                note(if source == Source::A5os {
                    "Signed Flatpak · Sandboxed"
                } else {
                    "Flatpak · Sandboxed"
                });
                let button = gtk::Button::with_label("Details");
                button.set_tooltip_text(Some(&format!("Review {} on {}", p.name, source.title())));
                let target = chosen.clone();
                let available = target.same_installation(&app);
                button.connect_clicked(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_| s.show_app(target.clone(), available)
                ));
                actions.append(&button);
            }
            Ok(Build::Github(release)) => {
                if portable::pin(p).is_none_or(|pin| pin.tag != release.tag_name) {
                    note(&format!(
                        "Latest {} · {}",
                        release.tag_name,
                        &release.published_at[..10]
                    ));
                } else {
                    note(&format!("Released {}", &release.published_at[..10]));
                }
            }
            Ok(Build::Soar(package)) => {
                if let Some(build) = &package.available {
                    let size = build
                        .size
                        .map(|s| format!(" · {}", glib::format_size(s)))
                        .unwrap_or_default();
                    note(&format!(
                        "{} · {}{size} · Just You",
                        build.version,
                        build.pkg_type.as_deref().unwrap_or("Portable")
                    ));
                    note(if package.signed {
                        "Signed repository · No sandbox"
                    } else {
                        "Checksum only · No sandbox"
                    });
                }
                if let Some(installed) = &package.installed {
                    note(&format!("Installed {installed} · Just You"));
                }
                if busy {
                    note("Change in progress");
                } else {
                    self.tool_actions(&actions, p, Package::Soar(package));
                }
            }
            Err(message) => note(&message),
        }
        if source == Source::Github {
            if let Some(pin) = portable::pin(p) {
                note(&format!(
                    "Installable {} · {} · {} · Just You",
                    pin.tag,
                    if pin.asset.ends_with(".AppImage") {
                        "AppImage"
                    } else {
                        "Linux binary"
                    },
                    glib::format_size(pin.size as u64)
                ));
                note("Pinned checksum · No sandbox");
                match local {
                    Ok(old) => {
                        if let Some(installed) = &old {
                            note(&format!("Installed {} · Just You", installed.tag));
                        }
                        if busy {
                            note("Change in progress");
                        } else {
                            self.tool_actions(&actions, p, Package::Github(old));
                        }
                    }
                    Err(e) => note(&e),
                }
            } else {
                note("See release history for upstream downloads.");
            }
        }
        if actions.first_child().is_some() {
            self.sidebar
                .split
                .bind_property("collapsed", &row, "orientation")
                .transform_to(|_, narrow: bool| Some(if narrow { Vertical } else { Horizontal }))
                .sync_create()
                .build();
            actions.set_halign(Align::End);
            row.append(&actions);
        }
        row
    }

    fn tool_actions(self: &Rc<Self>, row: &gtk::Box, p: &'static Project, pkg: Package) {
        let (installed, update) = match &pkg {
            Package::Github(old) => (
                old.is_some(),
                old.as_ref()
                    .is_some_and(|o| portable::pin(p).is_some_and(|pin| o.digest != pin.digest)),
            ),
            Package::Soar(soar) => (
                soar.installed.is_some(),
                soar.installed
                    .as_ref()
                    .zip(soar.available.as_ref())
                    .is_some_and(|(old, new)| old != &new.version),
            ),
        };
        if installed {
            row.append(&self.tool_button(p, pkg.clone(), Change::Remove));
        }
        if update || !installed {
            row.append(&self.tool_button(
                p,
                pkg,
                if installed {
                    Change::Update
                } else {
                    Change::Install
                },
            ));
        }
    }

    fn tool_button(
        self: &Rc<Self>,
        p: &'static Project,
        pkg: Package,
        change: Change,
    ) -> gtk::Button {
        let button = gtk::Button::builder()
            .label(change.verb())
            .valign(Align::Center)
            .sensitive(!self.activity.has_tool(p.slug))
            .build();
        let source = if matches!(pkg, Package::Github(_)) {
            Source::Github
        } else {
            Source::Soar
        };
        let label = format!(
            "{} {} {} {}",
            change.verb(),
            p.name,
            if change == Change::Remove {
                "from"
            } else {
                "using"
            },
            source.title()
        );
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
        button.set_tooltip_text(Some(&label));
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.confirm_tool(p, &pkg, source, change)
        ));
        button
    }

    fn confirm_tool(
        self: &Rc<Self>,
        p: &'static Project,
        package: &Package,
        source: Source,
        change: Change,
    ) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let version = |old: Option<&str>, new: Option<&str>| match change {
            Change::Install => new.unwrap().to_owned(),
            Change::Remove => old.unwrap().to_owned(),
            Change::Update => format!("{} → {}", old.unwrap(), new.unwrap()),
        };
        let description = match package {
            Package::Github(old) => {
                let tag = version(
                    old.as_ref().map(|o| o.tag.as_str()),
                    portable::pin(p).map(|p| p.tag),
                );
                let path = portable::path(p);
                let short = path
                    .strip_prefix(glib::home_dir())
                    .map(|relative| std::path::Path::new("~").join(relative))
                    .unwrap_or(path);
                format!("{} · {tag}\n{}", p.repo, short.display())
            }
            Package::Soar(pkg) => {
                let tag = version(
                    pkg.installed.as_deref(),
                    pkg.available.as_ref().map(|a| a.version.as_str()),
                );
                format!("soarpkgs · {} · {tag}", p.soar)
            }
        };
        let effect = if change == Change::Remove {
            "Remove this copy for your account. Your app data will be kept."
        } else if source == Source::Github {
            "Software checks the pinned SHA-256 digest. This build runs without a sandbox and can read and change your files."
        } else {
            "Soar will manage this package for your account. It runs without a sandbox and can read and change your files."
        };
        let heading = format!("{} {}?", change.verb(), p.name);
        let body = format!("{} · Just You\n{description}\n\n{effect}", source.title());
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        dialog.add_responses(&[("cancel", "Cancel"), ("apply", change.verb())]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance(
            "apply",
            if change == Change::Remove {
                adw::ResponseAppearance::Destructive
            } else {
                adw::ResponseAppearance::Suggested
            },
        );
        let package = package.clone();
        dialog.connect_response(
            Some("apply"),
            glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_, _| {
                    if s.labs.enabled.get() || change == Change::Remove {
                        s.apply_tool(Transaction {
                            project: p,
                            package: package.clone(),
                            change,
                        });
                    }
                }
            ),
        );
        dialog.present(Some(&window));
    }
}

fn source_row(source: Source) -> (gtk::Box, gtk::Box) {
    let row = gtk::Box::builder()
        .orientation(Horizontal)
        .spacing(12)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    let labels = gtk::Box::builder()
        .orientation(Vertical)
        .hexpand(true)
        .spacing(3)
        .build();
    labels.append(&text(source.title(), &["heading"]));
    row.append(&labels);
    (row, labels)
}

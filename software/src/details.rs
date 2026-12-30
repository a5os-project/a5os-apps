use crate::{
    Store, flatpak,
    model::{App, Change},
    views::{icon, list, page, text},
};
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::rc::Rc;

pub struct Detail {
    from_source: bool,
    app: App,
    gallery: Option<Rc<crate::previews::Gallery>>,
    access_open: bool,
    scroll: gtk::ScrolledWindow,
    focus: glib::WeakRef<gtk::Widget>,
    permissions: gio::Cancellable,
}

impl Drop for Detail {
    fn drop(&mut self) {
        self.permissions.cancel();
    }
}

fn fact(rows: &gtk::ListBox, key: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    let body = gtk::Box::builder()
        .orientation(Horizontal)
        .spacing(16)
        .margin_top(11)
        .margin_bottom(11)
        .margin_start(14)
        .margin_end(14)
        .build();
    body.append(&text(key, &["a5os-muted"]));
    let label = text(value, &[]);
    label.set_hexpand(true);
    label.set_xalign(1.);
    label.set_selectable(true);
    body.append(&label);
    rows.append(
        &gtk::ListBoxRow::builder()
            .activatable(false)
            .child(&body)
            .build(),
    );
}

impl Store {
    pub fn show(self: &Rc<Self>, app: App) {
        self.show_app(app, false);
    }

    pub fn show_app(self: &Rc<Self>, app: App, from_source: bool) {
        if self.detail.borrow().is_some() {
            return;
        }
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.add_css_class("a5os-header");
        toolbar.add_top_bar(&header);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        toolbar.set_content(Some(&scroll));
        let page = adw::NavigationPage::new(&toolbar, "App Details");
        page.set_tag(Some("details"));
        self.detail.replace(Some(Detail {
            from_source,
            app,
            gallery: None,
            access_open: false,
            scroll,
            focus: glib::WeakRef::new(),
            permissions: gio::Cancellable::new(),
        }));
        self.render_detail();
        self.nav.push(&page);
        // A direct Installed or Updates launch does not fetch a catalog.
        // Load additional details only once a Flathub app is opened.
        if self
            .detail
            .borrow()
            .as_ref()
            .is_some_and(|d| d.app.origin == "flathub")
        {
            self.ensure_catalog();
        }
    }

    pub fn render_detail(self: &Rc<Self>) {
        let mut detail = self.detail.borrow_mut();
        let Some(detail) = detail.as_mut() else {
            return;
        };
        detail.permissions.cancel();
        detail.permissions = gio::Cancellable::new();
        let data = self.data.borrow();
        let catalog = data.catalog.value.as_ref();
        let installed = data.installed(&detail.app);
        let available = catalog
            .and_then(|catalog| {
                catalog.apps.iter().find(|app| {
                    app.same_installation(&detail.app) && app.origin == detail.app.origin
                })
            })
            .or_else(|| detail.from_source.then_some(&detail.app));
        let app = installed.or(available).unwrap_or(&detail.app);
        let info = catalog.and_then(|c| c.info(app));
        let update = installed.and_then(|a| data.update(a));
        let body = page();
        let hero = crate::views::flow(2);
        let identity = gtk::Box::builder()
            .orientation(Horizontal)
            .spacing(16)
            .hexpand(true)
            .build();
        identity.append(&icon(app, 76));
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(3)
            .valign(Align::Center)
            .build();
        let title = text(&app.name, &["a5os-heading"]);
        title.set_max_width_chars(24);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        labels.append(&title);
        if let Some(meta) = info {
            if !meta.developer.is_empty() {
                let developer = text(&meta.developer, &["a5os-muted"]);
                developer.set_max_width_chars(28);
                labels.append(&developer);
            }
            if meta.verified {
                let verified = text("✓  Verified by Flathub", &["a5os-caption", "accent"]);
                verified.set_tooltip_text(Some("Flathub verified the publisher’s identity. This does not review the app’s permissions."));
                labels.append(&verified);
            }
        }
        identity.append(&labels);
        hero.append(
            &gtk::FlowBoxChild::builder()
                .focusable(false)
                .child(&identity)
                .build(),
        );
        hero.set_homogeneous(false);
        let actions = gtk::Box::builder()
            .orientation(Horizontal)
            .spacing(8)
            .valign(Align::Center)
            .halign(Align::End)
            .build();
        if catalog
            .and_then(|c| c.by_id(&app.id))
            .is_some_and(|a| a.same_ref(app) && a.origin == app.origin)
        {
            actions.append(&self.star(&app.id, &app.name));
        }
        let busy = self.activity.contains(app);
        if busy {
            actions.append(&text("Change in progress", &["a5os-muted"]));
        } else if data.installed.error.is_some() {
            let retry = gtk::Button::with_label("Retry Installed Apps");
            retry.connect_clicked(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_| s.load_installed()
            ));
            actions.append(&retry);
        } else if data.installed.value.is_none() {
            actions.append(&text("Checking installation…", &["a5os-muted"]));
        } else if let Some(local) = installed {
            let open = if update.is_some() {
                gtk::Button::with_label("Open")
            } else {
                a5os_ui::primary_button("Open")
            };
            let local = local.clone();
            open.connect_clicked(glib::clone!(
                #[weak(rename_to=s)]
                self,
                #[strong]
                local,
                move |_| s.launch(&local)
            ));
            if let Some(new) = update {
                self.change_button(&actions, Change::Update, new);
            }
            actions.append(&open);
            if update.is_none() {
                self.change_button(&actions, Change::Remove, &local);
            }
        } else if let Some(other) = data.occupant(&detail.app) {
            actions.append(&text(
                &format!(
                    "Already installed from {}. Manage that copy in Installed.",
                    other.source()
                ),
                &["a5os-muted"],
            ));
        } else if let Some(remote) = available {
            self.change_button(&actions, Change::Install, remote);
        } else {
            actions.append(&text("Not installed", &["a5os-muted"]));
        }
        hero.append(
            &gtk::FlowBoxChild::builder()
                .focusable(false)
                .child(&actions)
                .build(),
        );
        body.append(&hero);
        let metrics = crate::views::flow(6);
        metrics.set_homogeneous(false);
        let metric = |key: &str, value: &str| {
            if !value.is_empty() {
                let column = gtk::Box::new(Vertical, 3);
                column.append(&text(key, &["a5os-muted", "a5os-caption"]));
                let label = text(value, &["heading"]);
                label.set_max_width_chars(16);
                column.append(&label);
                metrics.append(
                    &gtk::FlowBoxChild::builder()
                        .focusable(false)
                        .child(&column)
                        .build(),
                );
            }
        };
        metric(app.source(), app.scope.label());
        if let Some(remote) = update.or(available.filter(|_| installed.is_none())) {
            metric("Download", &remote.download_size);
        }
        metric("On disk", &app.installed_size);
        metric("Version", app.release());
        if let Some(new) = update {
            metric("Update", new.release());
        }
        if let Some(date) = info
            .and_then(|m| m.release)
            .and_then(|t| glib::DateTime::from_unix_utc(t).ok())
            .and_then(|t| t.format("%e %b %Y").ok())
        {
            metric("Latest release", date.trim());
        }
        body.append(&metrics);
        let access = list();
        if let Some(target) = update.or(installed).or(available) {
            let row = permissions(
                &access,
                target,
                installed.is_some() && update.is_none(),
                detail.permissions.clone(),
            );
            row.set_expanded(detail.access_open);
            row.connect_expanded_notify(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |row| {
                    if let Some(detail) = s.detail.borrow_mut().as_mut() {
                        detail.access_open = row.is_expanded();
                    }
                }
            ));
            body.append(&access);
        }
        if let Some(info) = info
            && !info.screenshots.is_empty()
        {
            let gallery = detail
                .gallery
                .get_or_insert_with(|| crate::previews::Gallery::new(&info.screenshots, &app.name));
            if let Some(parent) = gallery.widget.parent().and_downcast::<gtk::Box>() {
                parent.remove(&gallery.widget);
            }
            body.append(&gallery.widget);
        }
        let summary = gtk::Box::new(Vertical, 8);
        if !app.description.is_empty() {
            summary.append(&text(&app.description, &["a5os-section"]));
        }
        if let Some(info) = info
            && info.description != app.description
            && !info.description.is_empty()
        {
            summary.append(&text(info.description.trim(), &[]));
        }
        if summary.first_child().is_some() {
            body.append(&summary);
        }
        let details = list();
        if let Some(info) = info
            && !info.notes.is_empty()
        {
            let notes = adw::ExpanderRow::builder().title("What’s New").build();
            notes.add_row(&text(info.notes.trim(), &["a5os-page"]));
            details.append(&notes);
        }
        let technical = adw::ExpanderRow::builder()
            .title("Technical Details")
            .build();
        let facts = list();
        if let Some(info) = info {
            fact(&facts, "License", &info.license);
        }
        fact(&facts, "Application ID", &app.id);
        fact(&facts, "Branch", &format!("{} · {}", app.branch, app.arch));
        technical.add_row(&facts);
        details.append(&technical);
        body.append(&details);
        if update.is_some() && !busy && data.installed.error.is_none() {
            let secondary = gtk::Box::builder().halign(Align::Center).build();
            self.change_button(&secondary, Change::Remove, app);
            body.append(&secondary);
        }
        let restore_focus = self.window.upgrade().is_some_and(|window| {
            gtk::prelude::GtkWindowExt::focus(&window).is_none_or(|focus| {
                focus.is_ancestor(&detail.scroll) || focus.is_ancestor(&self.activity.bar)
            })
        });
        detail
            .focus
            .set(actions.first_child().filter(|w| w.is_focusable()).as_ref());
        detail.scroll.set_child(Some(
            &adw::Clamp::builder().maximum_size(780).child(&body).build(),
        ));
        if restore_focus && detail.scroll.is_mapped() {
            self.restore_focus();
        }
    }

    pub fn restore_focus(self: &Rc<Self>) {
        glib::idle_add_local_once(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move || {
                if let Some(window) = s.window.upgrade()
                    && window.visible_dialog().is_none()
                    && let Some(detail) = s.detail.borrow().as_ref()
                {
                    if let Some(button) = detail.focus.upgrade() {
                        button.grab_focus();
                    } else {
                        detail.scroll.grab_focus();
                    }
                }
            }
        ));
    }

    fn change_button(self: &Rc<Self>, actions: &gtk::Box, change: Change, app: &App) {
        let button = if change == Change::Remove {
            let button = gtk::Button::with_label("Remove");
            button.add_css_class("error");
            button
        } else {
            a5os_ui::primary_button(change.verb())
        };
        let target = app.clone();
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.confirm(change, &target)
        ));
        actions.append(&button);
    }

    pub fn confirm(self: &Rc<Self>, change: Change, target: &App) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let heading = format!("{} {}?", change.verb(), target.name);
        let effect = if change == Change::Remove {
            "The app will be removed. Its saved data will be kept."
        } else {
            "Flatpak may also download required runtimes and extensions."
        };
        let body = format!(
            "{} · {}\n{} · {} · {}\n\n{effect}",
            target.source(),
            target.scope.label(),
            target.id,
            target.branch,
            target.arch,
        );
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        if change != Change::Remove {
            let review = gtk::Box::new(Vertical, 6);
            review.append(&text("Requested Access", &["heading"]));
            let label = text("Reading permissions…", &[]);
            label.set_margin_end(8);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .overlay_scrolling(false)
                .propagate_natural_height(true)
                .max_content_height(128)
                .child(&label)
                .build();
            review.append(&scroll);
            dialog.set_extra_child(Some(&review));
            let task = gio::Cancellable::new();
            show_access(&label, target, false, &task);
            dialog.connect_response(None, move |_, _| task.cancel());
        }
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
        let local = self.data.borrow().installed(target).cloned();
        let target = target.clone();
        dialog.connect_response(
            Some("apply"),
            glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_, _| s.apply(change, target.clone(), local.clone())
            ),
        );
        dialog.present(Some(&window));
    }

    pub fn launch(&self, app: &App) {
        let window = self.window.clone();
        let result = flatpak::launch(app);
        glib::spawn_future_local(async move {
            if let Ok(child) = result
                && child.wait_check_future().await.is_ok()
            {
                return;
            }
            if let Some(window) = window.upgrade() {
                a5os_ui::error_dialog(
                    "Couldn’t Run the App",
                    "Check that the Flatpak and its runtime are installed.",
                )
                .present(Some(&window));
            }
        });
    }
}

fn permissions(
    rows: &gtk::ListBox,
    app: &App,
    local: bool,
    task: gio::Cancellable,
) -> adw::ExpanderRow {
    let expander = adw::ExpanderRow::builder()
        .use_markup(false)
        .title("Requested Access")
        .build();
    let label = text("Reading permissions…", &["a5os-muted"]);
    label.add_css_class("a5os-page");
    expander.add_row(&label);
    let app = app.clone();
    let started = std::cell::Cell::new(false);
    expander.connect_expanded_notify(move |row| {
        if !row.is_expanded() || started.replace(true) {
            return;
        }
        show_access(&label, &app, local, &task);
    });
    rows.append(&expander);
    expander
}

fn show_access(label: &gtk::Label, app: &App, local: bool, task: &gio::Cancellable) {
    let command = if local { "info" } else { "remote-info" };
    let mut args = vec![
        command.to_owned(),
        app.scope.flag().into(),
        "--show-metadata".into(),
    ];
    if !local {
        if app.origin.is_empty() || app.origin.starts_with('-') {
            label.set_label("No remote information is available.");
            return;
        }
        args.push(app.origin.clone());
    }
    args.push(app.reference());
    let task = task.clone();
    let label = label.clone();
    glib::spawn_future_local(async move {
        let value = flatpak::run(&task, &args)
            .await
            .map(|raw| access(&raw))
            .unwrap_or_else(|e| format!("Couldn’t read permissions. {e}"));
        if !task.is_cancelled() {
            label.set_label(&value);
        }
    });
}

fn access(metadata: &str) -> String {
    let mut section = "";
    let mut lines = Vec::new();
    for line in metadata.lines() {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim_end_matches(';');
        if section == "[Context]" && key == "filesystems" {
            for permission in value.split(';').filter(|p| !p.is_empty()) {
                let (path, mode) = permission.split_once(':').unwrap_or((permission, "rw"));
                let place = match path {
                    "home" => "your home folder",
                    "host" => "files across this computer",
                    "xdg-pictures" => "your Pictures folder",
                    "xdg-download" => "your Downloads folder",
                    "xdg-documents" => "your Documents folder",
                    _ => {
                        lines.push(format!("Files · {permission}"));
                        continue;
                    }
                };
                let access = if mode == "ro" {
                    "Read"
                } else {
                    "Read and write"
                };
                lines.push(format!("{access} {place}"));
            }
            continue;
        }
        if section == "[Context]" && matches!(key, "shared" | "sockets" | "devices") {
            for permission in value.split(';').filter(|p| !p.is_empty()) {
                let description = match (key, permission) {
                    ("shared", "network") => "Connect to the network",
                    ("shared", "ipc") => "Share memory with other apps",
                    ("sockets", "pulseaudio") => "Play and record audio",
                    ("sockets", "wayland") => "Display windows using Wayland",
                    ("sockets", "x11") => "Access the X11 display and other X11 windows",
                    ("sockets", "fallback-x11") => "Access X11 when Wayland is unavailable",
                    ("sockets", "cups") => "Connect to the printing service",
                    ("sockets", "ssh-auth") => "Use your SSH agent",
                    ("sockets", "session-bus") => "Access all session bus services",
                    ("sockets", "system-bus") => "Access the system bus",
                    ("devices", "dri") => "Use graphics hardware",
                    ("devices", "all") => "Access devices including cameras and USB devices",
                    _ => {
                        lines.push(format!("{key} · {permission}"));
                        continue;
                    }
                };
                lines.push(description.into());
            }
            continue;
        }
        let name = match (section, key) {
            ("[Context]", "features") => "Features",
            ("[Session Bus Policy]" | "[System Bus Policy]", key) => key,
            _ => continue,
        };
        lines.push(format!("{name} · {}", value.replace(';', ", ")));
    }
    if lines.is_empty() {
        "No static access details were reported.".into()
    } else {
        lines.join("\n")
    }
}

#[test]
fn permissions_do_not_display_environment_or_commands() {
    let meta = "[Application]\ncommand=example\n[Context]\nshared=network;ipc;\nfilesystems=home:ro;\n[Environment]\nTOKEN=example\n[Session Bus Policy]\norg.example.App=talk";
    assert_eq!(
        access(meta),
        "Connect to the network\nShare memory with other apps\nRead your home folder\norg.example.App · talk"
    );
}

#[test]
fn access_explains_common_grants_and_keeps_unfamiliar_ones() {
    let meta = "[Context]\nsockets=pulseaudio;wayland;\ndevices=all;other;\nfilesystems=xdg-download;xdg-pictures:ro;";
    assert_eq!(
        access(meta),
        "Play and record audio\nDisplay windows using Wayland\nAccess devices including cameras and USB devices\ndevices · other\nRead and write your Downloads folder\nRead your Pictures folder"
    );
}

use super::packagekit::{self, Failure, Package, Progress, Restart};
mod subscription;
use crate::widgets::info;
use adw::prelude::*;
use gtk::glib;
use std::{cell::Cell, rc::Rc};
use subscription::Subscription;

// Settings replaces the page on every navigation. Keep the same controls and
// transaction when returning from another section, including during install.
thread_local! {
    static PANEL: Rc<Panel> = Panel::new();
}

pub fn updates(page: &adw::PreferencesPage) {
    PANEL.with(|panel| {
        if let Some(old) = panel.page.upgrade() {
            old.remove(&panel.root);
        }
        panel.page.set(Some(page));
        page.add(&panel.root);
        panel.load_subscription(None);
    });
}

struct Panel {
    page: glib::WeakRef<adw::PreferencesPage>,
    root: adw::PreferencesGroup,
    icon: gtk::Image,
    spinner: adw::Spinner,
    title: gtk::Label,
    detail: gtk::Label,
    progress: gtk::ProgressBar,
    actions: gtk::Box,
    preferences: adw::PreferencesGroup,
    subscription: Subscription,
    restart: adw::ActionRow,
    required: Cell<Restart>,
    list: gtk::Box,
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build()
}

fn label(class: &str) -> gtk::Label {
    gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes([class])
        .build()
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

impl Panel {
    fn new() -> Rc<Self> {
        let root = adw::PreferencesGroup::new();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
        root.add(&body);
        let hero = gtk::Box::new(gtk::Orientation::Vertical, 8);
        hero.set_margin_top(12);
        let icon = gtk::Image::builder()
            .pixel_size(48)
            .css_classes(["accent"])
            .build();
        hero.append(&icon);
        let spinner = adw::Spinner::builder()
            .css_classes(["accent"])
            .height_request(48)
            .width_request(48)
            .halign(gtk::Align::Center)
            .build();
        hero.append(&spinner);
        let title = label("title-1");
        hero.append(&title);
        let detail = label("dim-label");
        hero.append(&detail);
        let progress = gtk::ProgressBar::builder().show_text(true).build();
        hero.append(&progress);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_halign(gtk::Align::Center);
        actions.set_margin_top(8);
        hero.append(&actions);
        body.append(&hero);
        let preferences = adw::PreferencesGroup::new();
        let restart = info(&preferences, "Restart Required", "");
        restart.add_prefix(&gtk::Image::from_icon_name("system-reboot-symbolic"));
        restart.set_visible(false);
        let subscription = Subscription::new(&preferences);
        body.append(&preferences);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.append(&list);

        let panel = Rc::new(Self {
            root,
            page: glib::WeakRef::new(),
            icon,
            spinner,
            title,
            detail,
            progress,
            actions,
            preferences,
            subscription,
            restart,
            required: Cell::new(Restart::None),
            list,
        });
        panel.reset_review();
        panel
    }

    fn reset_review(&self) {
        clear(&self.list);
        self.ready(
            "software-update-available-symbolic",
            "Software Updates",
            "Check your configured APT sources for system and app updates.",
        );
    }

    fn restart_needed(&self, requirement: Restart) {
        if requirement <= self.required.get() {
            return;
        }
        self.required.set(requirement);
        self.restart.set_title(match requirement {
            Restart::System => "Restart Required",
            Restart::Session => "Sign Out Required",
            Restart::Applications => "Reopen Updated Apps",
            Restart::None => return,
        });
        self.restart
            .set_subtitle("Save your work first to finish applying updates.");
        self.restart.set_visible(true);
    }

    fn ready(&self, icon: &str, title: &str, detail: &str) {
        clear(&self.actions);
        self.spinner.set_visible(false);
        self.progress.set_visible(false);
        self.icon.set_icon_name(Some(icon));
        self.icon.set_visible(true);
        self.title.set_label(title);
        self.detail.set_label(detail);
        let check = button("Check for Updates");
        check.connect_clicked(|_| PANEL.with(|panel| panel.start(None)));
        self.actions.append(&check);
    }

    fn stage(&self, title: &str) {
        clear(&self.actions);
        self.title.set_label(title);
        self.progress.set_visible(false);
        self.detail.set_label("Waiting for PackageKit…");
    }

    fn report(&self, event: Progress) {
        match event {
            Progress::Stage(title) => self.stage(title),
            Progress::Status(text) => self.detail.set_label(text),
            Progress::Restart(required) => self.restart_needed(required),
            Progress::Percentage(percent) => {
                self.progress.set_visible(percent <= 100);
                if percent <= 100 {
                    self.progress.set_fraction(f64::from(percent) / 100.);
                }
            }
            Progress::Cancel(handle) => {
                clear(&self.actions);
                if let Some(handle) = handle {
                    let cancel = gtk::Button::with_label("Cancel");
                    cancel.add_css_class("pill");
                    cancel.connect_clicked(move |button| {
                        button.set_sensitive(false);
                        let handle = handle.clone();
                        glib::spawn_future_local(glib::clone!(
                            #[weak]
                            button,
                            async move {
                                if !handle.request().await && button.parent().is_some() {
                                    button.set_sensitive(true);
                                    PANEL.with(|panel| {
                                        panel.detail.set_label(
                                            "Could not cancel. Waiting for PackageKit to finish.",
                                        )
                                    });
                                }
                            }
                        ));
                    });
                    self.actions.append(&cancel);
                }
            }
        }
    }

    fn start(self: &Rc<Self>, ids: Option<Vec<String>>) {
        if self.spinner.get_visible() {
            return;
        }
        clear(&self.list);
        self.preferences.set_sensitive(false);
        self.spinner.set_visible(true);
        self.icon.set_visible(false);
        self.stage(if ids.is_some() {
            "Installing updates…"
        } else {
            "Refreshing package sources…"
        });
        let panel = self.clone();
        glib::spawn_future_local(async move {
            let report = Rc::new(|event| PANEL.with(|panel| panel.report(event)));
            let result = match ids {
                Some(ids) => packagekit::install(ids, report).await.map(|_| None),
                None => packagekit::check(report).await.map(Some),
            };
            panel.load_subscription(None);
            match result {
                Ok(Some(updates)) => panel.review(updates),
                Ok(None) => panel.ready(
                    "object-select-symbolic",
                    "Updates Installed",
                    "Check again to see if more updates are available.",
                ),
                Err(Failure::Cancelled) => panel.ready(
                    "software-update-available-symbolic",
                    "Update Cancelled",
                    "Check again to see which updates remain.",
                ),
                Err(Failure::Failed(message)) => {
                    panel.ready("dialog-warning-symbolic", "Update Failed", message)
                }
            }
        });
    }

    fn review(&self, updates: Vec<Package>) {
        if updates.is_empty() {
            self.ready(
                "object-select-symbolic",
                "You’re Up to Date",
                "No package updates are available.",
            );
            return;
        }
        let ids = updates
            .iter()
            .filter(|p| !p.blocked())
            .map(|p| p.id.clone())
            .collect::<Vec<_>>();
        let count = ids.len();
        if count == 0 {
            self.ready(
                "software-update-available-symbolic",
                "Updates Held Back",
                "PackageKit cannot install these packages yet.",
            );
        } else {
            let title = if count == 1 {
                "1 Update Available".into()
            } else {
                format!("{count} Updates Available")
            };
            let detail = if count < updates.len() {
                "Held-back packages will be skipped."
            } else {
                "Review the packages below before installing."
            };
            self.ready("software-update-available-symbolic", &title, detail);
            clear(&self.actions);
            let install = button("Install Updates");
            install.connect_clicked(move |parent| {
                let dialog = adw::AlertDialog::new(
                    Some(&format!("Install {count} {}?", if count == 1 { "update" } else { "updates" })),
                    Some("The listed updates and required dependencies will be installed for everyone. Save your work before continuing. The system may ask you to authenticate."),
                );
                dialog.add_responses(&[("cancel", "Cancel"), ("install", "Install")]);
                dialog.set_close_response("cancel");
                dialog.set_default_response(Some("cancel"));
                dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
                let ids = ids.clone();
                dialog.connect_response(Some("install"), glib::clone!(#[weak] parent, move |_,_| {
                    if parent.is_mapped() {
                        PANEL.with(|panel| panel.start(Some(ids.clone())));
                    }
                }));
                dialog.present(Some(parent));
            });
            self.actions.append(&install);
            let refresh = a5os_ui::button("view-refresh-symbolic", "Check for Updates");
            refresh.add_css_class("circular");
            refresh.connect_clicked(|_| PANEL.with(|panel| panel.start(None)));
            self.actions.append(&refresh);
        }
        let packages = adw::PreferencesGroup::builder().title("Packages").build();
        self.list.append(&packages);
        let more = gtk::Button::with_label("Show More");
        self.list.append(&more);
        let remaining = std::cell::RefCell::new(updates.into_iter());
        more.connect_clicked(move |button| {
            let mut remaining = remaining.borrow_mut();
            for package in remaining.by_ref().take(25) {
                packages.add(&package_row(package));
            }
            button.set_visible(remaining.len() > 0);
        });
        more.emit_clicked();
    }
}

fn package_row(package: Package) -> adw::ExpanderRow {
    let kind = if package.blocked() {
        "Held back"
    } else if package.security() {
        "Security update"
    } else {
        "Update"
    };
    let version = match &package.installed {
        Some(old) => format!("{old} → {}", package.version),
        None => package.version.clone(),
    };
    let row = adw::ExpanderRow::new();
    row.set_use_markup(false);
    row.set_title(&package.name);
    row.set_subtitle(&format!("{kind}  ·  {version}"));
    let icon = if package.security() {
        "security-high-symbolic"
    } else {
        "package-x-generic-symbolic"
    };
    row.add_prefix(&gtk::Image::from_icon_name(icon));
    let details = adw::ActionRow::new();
    details.set_use_markup(false);
    details.set_subtitle_selectable(true);
    details.set_title(if package.summary.is_empty() {
        "Package details"
    } else {
        &package.summary
    });
    details.set_subtitle(&format!("Architecture  ·  {}", package.arch));
    row.add_row(&details);
    row
}

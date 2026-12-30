//! Each queued change has already been confirmed. Serialize writes and
//! verify each against a fresh list before starting the next one.
use crate::{
    Store, flatpak,
    model::{App, Change},
    sources::Transaction,
    views::text,
};
use adw::prelude::*;
use gtk::{Orientation::Horizontal, gio, glib};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[derive(Clone)]
struct FlatpakJob {
    change: Change,
    app: App,
    local: Option<App>,
}

#[derive(Clone)]
enum Job {
    Flatpak(Box<FlatpakJob>),
    Tool(Box<Transaction>),
    Repository {
        name: String,
        url: String,
        key: String,
    },
}

impl Job {
    fn title(&self) -> (&str, Change) {
        match self {
            Self::Flatpak(job) => (&job.app.name, job.change),
            Self::Tool(job) => (job.project.name, job.change),
            Self::Repository { name, .. } => (name, Change::Install),
        }
    }
}

pub struct Activity {
    pub bar: gtk::Revealer,
    status: gtk::Label,
    cancel: gtk::Button,
    pending: gtk::Button,
    jobs: RefCell<VecDeque<Job>>,
    current: RefCell<Option<gio::Cancellable>>,
}

impl Activity {
    pub fn new() -> Self {
        let row = gtk::Box::new(Horizontal, 10);
        row.add_css_class("a5os-toolbar");
        row.append(&gtk::Spinner::builder().spinning(true).build());
        let status = text("", &["heading"]);
        status.set_hexpand(true);
        row.append(&status);
        let pending = gtk::Button::new();
        pending.set_tooltip_text(Some("Cancel Queued Changes"));
        row.append(&pending);
        let cancel = gtk::Button::with_label("Cancel");
        row.append(&cancel);
        let bar = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .child(&row)
            .build();
        Self {
            bar,
            status,
            cancel,
            pending,
            jobs: RefCell::default(),
            current: RefCell::default(),
        }
    }

    pub fn busy(&self) -> bool {
        !self.jobs.borrow().is_empty()
    }

    pub fn contains(&self, app: &App) -> bool {
        self.jobs
            .borrow()
            .iter()
            .any(|job| matches!(job, Job::Flatpak(j) if j.app.same_installation(app)))
    }

    pub fn has_tool(&self, slug: &str) -> bool {
        self.jobs
            .borrow()
            .iter()
            .any(|job| matches!(job, Job::Tool(j) if j.project.slug == slug))
    }

    fn count(&self) {
        let n = self.jobs.borrow().len().saturating_sub(1);
        self.pending.set_visible(n > 0);
        self.pending.set_label(&format!("Cancel {n} queued"));
    }
}

impl Store {
    pub fn connect_activity(self: &Rc<Self>) {
        self.activity.cancel.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |button| {
                if let Some(task) = s.activity.current.borrow().as_ref() {
                    button.set_sensitive(false);
                    s.activity.status.set_label("Stopping…");
                    task.cancel();
                }
            }
        ));
        self.activity.pending.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| {
                s.activity.jobs.borrow_mut().truncate(1);
                s.activity.count();
                s.render_detail();
                s.reload_project();
            }
        ));
    }

    pub fn confirm_updates(self: &Rc<Self>, targets: &[(App, App)]) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let targets: Vec<_> = targets
            .iter()
            .filter(|(old, _)| !self.activity.contains(old))
            .cloned()
            .collect();
        if targets.is_empty() {
            self.toast("These updates are already queued.");
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some(&format!("Update {} apps?", targets.len())),
            Some(
                "Review each destination. Flatpak may also download required runtimes and extensions.",
            ),
        );
        let rows = crate::views::list();
        for (old, new) in &targets {
            let row = adw::ActionRow::builder().use_markup(false).build();
            row.set_title(&old.name);
            row.set_subtitle(&format!(
                "{} · {} · {} → {}",
                old.source(),
                old.scope.label(),
                old.release(),
                new.release()
            ));
            rows.append(&row);
        }
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(180)
            .child(&rows)
            .build();
        dialog.set_extra_child(Some(&scroll));
        dialog.add_responses(&[("cancel", "Cancel"), ("apply", "Update All")]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        dialog.connect_response(
            Some("apply"),
            glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_, _| {
                    for (old, new) in &targets {
                        s.apply(Change::Update, new.clone(), Some(old.clone()));
                    }
                }
            ),
        );
        dialog.present(Some(&window));
    }

    pub fn apply(self: &Rc<Self>, change: Change, app: App, local: Option<App>) {
        if self.activity.contains(&app) {
            return;
        }
        self.enqueue(Job::Flatpak(Box::new(FlatpakJob { change, app, local })));
    }

    pub fn apply_tool(self: &Rc<Self>, job: Transaction) {
        if self.activity.has_tool(job.project.slug) {
            return;
        }
        self.enqueue(Job::Tool(Box::new(job)));
        self.reload_project();
    }

    pub fn add_repository(self: &Rc<Self>, name: String, url: String, key: String) {
        if self
            .activity
            .jobs
            .borrow()
            .iter()
            .any(|job| matches!(job, Job::Repository {name: queued, ..} if *queued == name))
        {
            self.toast("This repository is already queued.");
            return;
        }
        self.enqueue(Job::Repository { name, url, key });
    }

    fn enqueue(self: &Rc<Self>, job: Job) {
        self.activity.jobs.borrow_mut().push_back(job);
        self.activity.count();
        self.render_detail();
        if self.activity.current.borrow().is_none() {
            self.run_next();
        }
    }

    fn run_next(self: &Rc<Self>) {
        let Some(job) = self.activity.jobs.borrow().front().cloned() else {
            self.activity.bar.set_reveal_child(false);
            return;
        };
        let task = gio::Cancellable::new();
        self.activity.current.replace(Some(task.clone()));
        self.activity.cancel.set_sensitive(true);
        let (name, change) = job.title();
        self.activity
            .status
            .set_label(&format!("{} {name}…", change.progress()));
        self.activity.bar.set_reveal_child(true);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (name, change) = job.title();
            let result = match &job {
                Job::Tool(job) => job.run(&task).await,
                Job::Repository { name, url, key } => {
                    flatpak::add_repository(&task, name, url, key).await
                }
                Job::Flatpak(job) => {
                    let result =
                        flatpak::change(&task, job.change, &job.app, job.local.as_ref()).await;
                    if let Some(s) = weak.upgrade() {
                        s.activity.cancel.set_sensitive(false);
                        s.activity
                            .status
                            .set_label(&format!("Checking {}…", job.app.name));
                    }
                    // Flatpak may have committed even if interrupted or denied later.
                    let installed = flatpak::local(&gio::Cancellable::new(), false).await;
                    let Some(s) = weak.upgrade() else {
                        return;
                    };
                    let verified = installed.as_ref().is_ok_and(|apps| {
                        job.change.verified(&job.app, apps)
                            || (job.change == Change::Update
                                && result.is_ok()
                                && job.local.as_ref().is_some_and(|old| {
                                    apps.iter().any(|a| {
                                        a.same_installation(old)
                                            && a.origin == old.origin
                                            && a.commit != old.commit
                                    })
                                }))
                    });
                    {
                        let mut data = s.data.borrow_mut();
                        data.installed.cancel();
                        data.installed.finish(installed);
                    }
                    if verified {
                        Ok(())
                    } else {
                        Err(result.err().unwrap_or_else(||
                "Couldn’t verify the change. Refresh Software and check the installed version.".into()))
                    }
                }
            };
            let Some(s) = weak.upgrade() else {
                return;
            };
            s.activity.jobs.borrow_mut().pop_front();
            s.activity.current.take();
            s.activity.count();
            if matches!(job, Job::Tool(_)) {
                s.read_tools();
            }
            s.reload_project();
            s.spinning();
            s.render_detail();
            s.explore();
            s.compare();
            s.library(false);
            s.library(true);
            if matches!(job, Job::Flatpak(_))
                && (s.views.visible_child_name().as_deref() == Some("updates")
                    || change == Change::Update)
            {
                s.load_updates();
            }
            if result.is_ok() && matches!(job, Job::Repository { .. }) {
                s.toast("Repository added for your account.");
            } else if result.is_ok() {
                s.toast(&format!(
                    "{} {}",
                    name,
                    match change {
                        Change::Install => "installed",
                        Change::Remove => "removed",
                        Change::Update => "updated",
                    }
                ));
            } else if task.is_cancelled() {
                s.toast("Change cancelled");
            } else if let Err(message) = result
                && let Some(window) = s.window.upgrade()
            {
                a5os_ui::error_dialog(
                    "Couldn’t Complete the Change",
                    &format!("{name}\n{message}"),
                )
                .present(Some(&window));
            }
            s.run_next();
        });
    }
}

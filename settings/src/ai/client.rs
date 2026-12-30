//! One client in the list. The rows are rebuilt from what was last found, so
//! no control can show a state that was not read.
use super::connection::{self, Kind};
use super::job::{self, Job, Problem, Step, problem};
use super::{icon, terminal};
use crate::widgets::error;
use a5os_clients::{Catalog, Client, Failure, Host, Origin, Program, SANDBOX, Version};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

const TOOLS: &str = "~/.local/share/a5os/agent-tools";
const NO_SANDBOX: &str = "Answers in Lumen need the A5OS sandbox, which is not installed. Install the newest updates, or reinstall a5os-apps";

struct Found {
    program: Program,
    version: Result<Version, Failure>,
    signed_in: Result<bool, Failure>,
    /// Empty until the person has signed in.
    connections: Vec<(&'static Kind, connection::State)>,
}

/// `None` while the sandbox is not installed. It can keep a sign-in for a
/// client that is not on this computer any more.
type SandboxSignIn = Option<Result<bool, Failure>>;

/// Runs the client several times. Call this from a worker thread.
fn inspect(host: &Host, catalog: &Catalog, client: &Client) -> Option<Found> {
    let program = host.find(client)?;
    let version = host.version(client, &program);
    // A client that does not start has nothing more to say.
    let signed_in = version.and_then(|_| host.signed_in(client, &program));
    let connections = if signed_in == Ok(true) {
        connection::read(host, catalog, client, &program)
    } else {
        Vec::new()
    };
    Some(Found {
        connections,
        version,
        signed_in,
        program,
    })
}

enum Latest {
    Unknown,
    Checking,
    Version(Version),
    Failed,
}

pub struct Entry {
    pub host: Host,
    pub catalog: Arc<Catalog>,
    pub client: Client,
    /// Shown until the client is installed.
    absent: adw::ActionRow,
    absent_buttons: gtk::Box,
    /// Shown while the sandbox keeps a sign-in for a client that is gone.
    leftover: adw::ActionRow,
    /// Shown for an installed client.
    present: adw::ExpanderRow,
    present_buttons: gtk::Box,
    children: RefCell<Vec<gtk::Widget>>,
    /// The row that shows a running job, so a new stage changes only text.
    progress: RefCell<Option<adw::ActionRow>>,
    found: RefCell<Option<Found>>,
    sandbox: Cell<SandboxSignIn>,
    latest: RefCell<Latest>,
    job: RefCell<Job>,
    checking: Cell<bool>,
    /// A removal or sign-out is in progress. Read back once it finishes.
    removing: Cell<bool>,
    check_again: Cell<bool>,
    /// The sign-in terminal is open.
    signing_in: Cell<bool>,
    /// A connection is being changed.
    changing: Cell<bool>,
    cancelled: Cell<bool>,
}

fn buttons() -> gtk::Box {
    gtk::Box::builder()
        .spacing(6)
        .valign(gtk::Align::Center)
        .build()
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// Cancel is the default and has the focus. `extra` goes below the text.
pub fn confirm(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    action: &str,
    appearance: adw::ResponseAppearance,
    extra: Option<&gtk::Widget>,
    answer: impl Fn(bool) + 'static,
) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_responses(&[("cancel", "Cancel"), ("apply", action)]);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("apply", appearance);
    dialog.set_extra_child(extra);
    dialog.connect_response(None, move |_, response| answer(response == "apply"));
    dialog.present(Some(parent));
}

pub fn copy_button(text: String, tooltip: &str) -> gtk::Button {
    let copy = a5os_ui::button("edit-copy-symbolic", tooltip);
    copy.set_valign(gtk::Align::Center);
    copy.connect_clicked(move |button| button.clipboard().set_text(&text));
    copy
}

pub fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .use_markup(false)
        .title(title)
        .subtitle(subtitle)
        .build()
}

impl Entry {
    pub fn new(host: &Host, catalog: &Arc<Catalog>, client: &Client) -> Rc<Self> {
        let (absent, present) = (row(&client.name, "Checking…"), adw::ExpanderRow::new());
        absent.add_prefix(&icon(&client.id, 48));
        present.add_prefix(&icon(&client.id, 48));
        present.set_use_markup(false);
        present.set_title(&client.name);
        present.set_visible(false);
        let (absent_buttons, present_buttons) = (buttons(), buttons());
        absent.add_suffix(&absent_buttons);
        present.add_suffix(&present_buttons);
        let leftover = row(
            &format!("Sandbox Sign-In of {}", client.name),
            "Still on this computer, although the client is not installed",
        );
        leftover.add_prefix(&gtk::Image::from_icon_name("changes-prevent-symbolic"));
        leftover.set_visible(false);
        let entry = Rc::new(Self {
            host: host.clone(),
            catalog: catalog.clone(),
            client: client.clone(),
            absent,
            absent_buttons,
            leftover,
            present,
            present_buttons,
            children: RefCell::default(),
            progress: RefCell::default(),
            found: RefCell::default(),
            sandbox: Cell::default(),
            latest: RefCell::new(Latest::Unknown),
            job: RefCell::new(Job::Idle),
            checking: Cell::new(false),
            removing: Cell::new(false),
            check_again: Cell::new(false),
            signing_in: Cell::new(false),
            changing: Cell::new(false),
            cancelled: Cell::new(false),
        });
        entry.leftover.add_suffix(&entry.sandbox_removal());
        entry
    }

    fn sandbox_removal(self: &Rc<Self>) -> gtk::Button {
        let remove = self.button("Remove…", |entry, _| entry.offer_sandbox_removal());
        let name = format!("Remove the sandbox sign-in of {}", self.client.name);
        remove.update_property(&[gtk::accessible::Property::Label(&name)]);
        remove
    }

    pub fn add_to(&self, group: &adw::PreferencesGroup) {
        group.add(&self.absent);
        group.add(&self.leftover);
        group.add(&self.present);
    }

    /// Screen readers need to know which client a repeated button is for.
    fn button(
        self: &Rc<Self>,
        label: &str,
        clicked: impl Fn(&Rc<Self>, &gtk::Button) + 'static,
    ) -> gtk::Button {
        let button = gtk::Button::builder()
            .label(label)
            .valign(gtk::Align::Center)
            .build();
        let name = format!("{label} {}", self.client.name);
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        let entry = Rc::downgrade(self);
        button.connect_clicked(move |button| {
            if let Some(entry) = entry.upgrade() {
                clicked(&entry, button);
            }
        });
        button
    }

    pub fn checking(&self) -> bool {
        self.checking.get()
    }

    /// Read everything again. Requests during a check run once more after it.
    pub fn check(self: &Rc<Self>) {
        if self.removing.get() {
            return;
        }
        if self.checking.replace(true) {
            self.check_again.set(true);
            return;
        }
        // The last reading may no longer be valid. Keep Cancel available
        // during an install, including when returning from another page.
        let running = matches!(*self.job.borrow(), Job::Running { .. });
        self.set_interactive(running);
        super::changed();
        let entry = self.clone();
        glib::spawn_future_local(async move {
            loop {
                entry.check_again.set(false);
                let (host, catalog, client) = (
                    entry.host.clone(),
                    entry.catalog.clone(),
                    entry.client.clone(),
                );
                let read = move || {
                    (
                        inspect(&host, &catalog, &client),
                        host.sandbox_sign_in(&client),
                    )
                };
                let (found, sandbox) = gio::spawn_blocking(read).await.unwrap_or_default();
                *entry.found.borrow_mut() = found;
                entry.sandbox.set(sandbox);
                if !entry.check_again.get() {
                    break;
                }
            }
            entry.checking.set(false);
            entry.set_interactive(true);
            entry.render();
            super::changed();
            entry.check_version();
        });
    }

    /// Once per Settings process, and only for copies A5OS can update.
    fn check_version(self: &Rc<Self>) {
        let managed = (self.found.borrow().as_ref())
            .is_some_and(|found| found.program.origin == Origin::Managed);
        if !managed || !matches!(*self.latest.borrow(), Latest::Unknown) {
            return;
        }
        *self.latest.borrow_mut() = Latest::Checking;
        let entry = self.clone();
        glib::spawn_future_local(async move {
            let latest = entry.resolve().await;
            *entry.latest.borrow_mut() = latest.map_or(Latest::Failed, Latest::Version);
            entry.render();
        });
    }

    async fn resolve(&self) -> Result<Version, Problem> {
        let (host, id) = (self.host.clone(), self.client.id.clone());
        let (code, output) = gio::spawn_blocking(move || job::tool(&host, &["resolve", &id]))
            .await
            .unwrap_or((-1, String::new()));
        match output.parse() {
            Ok(version) if code == 0 => Ok(version),
            _ => Err(problem(&self.client, Step::Resolve, code, None)),
        }
    }

    pub fn set_changing(self: &Rc<Self>, changing: bool) {
        self.changing.set(changing);
        self.render();
    }

    fn set_job(self: &Rc<Self>, job: Job) {
        *self.job.borrow_mut() = job;
        self.render();
    }

    /// Always asks the registry first, so the dialog names an exact version.
    fn offer_install(self: &Rc<Self>) {
        self.set_job(Job::Resolving);
        let entry = self.clone();
        glib::spawn_future_local(async move {
            let version = match entry.resolve().await {
                Ok(version) => version,
                Err(problem) => return entry.set_job(Job::Failed(problem)),
            };
            entry.set_job(Job::Idle);
            // The person may have gone to another section meanwhile.
            let Some(parent) = entry.visible_row() else {
                return;
            };
            let updating = entry.found.borrow().is_some();
            let Client {
                name,
                provider,
                source,
                ..
            } = &entry.client;
            let heading = if updating {
                format!("Update {name} to {version}?")
            } else {
                format!("Install {name}?")
            };
            let body = format!(
                "{provider} publishes this client. It is not part of A5OS and runs with your file access.\n\nThe download takes several hundred megabytes. A5OS checks npm’s signature before anything runs."
            );
            let facts = facts(&[
                ("Package", source.npm.clone()),
                ("Version", version.to_string()),
                ("Folder", TOOLS.into()),
            ]);
            let action = if updating { "Update" } else { "Install" };
            let confirmed = entry.clone();
            confirm(
                &parent,
                &heading,
                &body,
                action,
                adw::ResponseAppearance::Suggested,
                Some(facts.upcast_ref()),
                move |yes| {
                    if yes {
                        confirmed.install(version);
                    }
                },
            );
        });
    }

    pub fn visible_row(&self) -> Option<gtk::Widget> {
        [
            self.absent.upcast_ref(),
            self.present.upcast_ref::<gtk::Widget>(),
        ]
        .into_iter()
        .find(|row| row.is_mapped())
        .cloned()
    }

    fn install(self: &Rc<Self>, version: Version) {
        let failed = |stage, code| {
            Job::Failed(problem(
                &self.client,
                Step::Install(stage),
                code,
                Some(version),
            ))
        };
        let process = match job::start(&self.host, &self.client, version) {
            Ok(process) => process,
            Err(_) => return self.set_job(failed("Starting", 127)),
        };
        self.cancelled.set(false);
        self.set_job(Job::Running {
            version,
            stage: "Downloading",
            process: process.clone(),
        });
        let entry = self.clone();
        glib::spawn_future_local(async move {
            let code = job::follow(&process, |stage| entry.show_stage(stage)).await;
            let job = match (&*entry.job.borrow(), code) {
                (_, 0) => Job::Idle,
                _ if entry.cancelled.get() => Job::Idle,
                (Job::Running { stage, .. }, code) => Job::Failed(problem(
                    &entry.client,
                    Step::Install(stage),
                    code,
                    Some(version),
                )),
                _ => Job::Idle,
            };
            *entry.job.borrow_mut() = job;
            entry.check();
        });
    }

    fn show_stage(&self, new: &'static str) {
        if let Job::Running { stage, .. } = &mut *self.job.borrow_mut() {
            *stage = new;
        }
        if let Some(row) = &*self.progress.borrow() {
            row.set_subtitle(new);
        }
        if self.found.borrow().is_some() {
            self.present.set_subtitle(new);
        }
    }

    fn sign_in(self: &Rc<Self>) {
        if let Some(program) = self.program() {
            self.sign_in_with(program.path, self.client.auth.login.clone());
        }
    }

    fn sign_in_with(self: &Rc<Self>, program: PathBuf, args: Vec<String>) {
        self.signing_in.set(true);
        self.render();
        let entry = self.clone();
        glib::spawn_future_local(async move {
            let result = terminal::run(&entry.host, &program, &args).await;
            entry.signing_in.set(false);
            if let Err(problem) = result
                && let Some(row) = entry.visible_row()
            {
                error(&row, "Could not open Ghostty", problem.message());
            }
            entry.check();
        });
    }

    fn open(self: &Rc<Self>) {
        let Some(program) = self.program() else {
            return;
        };
        let entry = self.clone();
        glib::spawn_future_local(async move {
            if let Err(problem) = terminal::run(&entry.host, &program.path, &[]).await
                && let Some(row) = entry.visible_row()
            {
                error(&row, "Could not open Ghostty", problem.message());
            }
            // The client may have signed in or out in this terminal.
            entry.check();
        });
    }

    fn offer_sign_out(self: &Rc<Self>) {
        let name = &self.client.name;
        let mut body =
            "Sessions that are open now may stop working. You can sign in again at any time."
                .to_owned();
        if self.sandbox.get() == Some(Ok(true)) {
            body +=
                "\n\nThe sandbox sign-in is separate and stays. Remove it under Sandbox Sign-In.";
        }
        let entry = self.clone();
        confirm(
            &self.present,
            &format!("Sign out of {name}?"),
            &body,
            "Sign Out",
            adw::ResponseAppearance::Default,
            None,
            move |yes| {
                if yes {
                    entry.sign_out();
                }
            },
        );
    }

    fn sign_out(self: &Rc<Self>) {
        let Some(program) = self.program() else {
            return;
        };
        self.begin_removal("Signing out…");
        let (host, client, entry) = (self.host.clone(), self.client.clone(), self.clone());
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || host.sign_out(&client, &program)).await;
            entry.removing.set(false);
            if !matches!(result, Ok(Ok(())))
                && let Some(row) = entry.visible_row()
            {
                let name = &entry.client.name;
                error(
                    &row,
                    &format!("Could not sign out of {name}"),
                    &format!("Open {name} in a terminal and sign out there."),
                );
            }
            entry.check();
        });
    }

    fn offer_remove(self: &Rc<Self>) {
        let name = &self.client.name;
        let mut body = format!(
            "This deletes the program from {TOOLS}. Its settings, sign-in and connections stay in {}.",
            self.client.state.paths.join(" and ")
        );
        let sign_in = match self.sandbox.get() {
            Some(Ok(true)) => {
                let text = "Also remove its sandbox sign-in from this computer";
                let label = gtk::Label::builder().label(text).xalign(0.).wrap(true);
                let check = gtk::CheckButton::builder().active(true);
                Some(check.child(&label.build()).build())
            }
            Some(Err(_)) => {
                body += "\n\nIts sandbox sign-in could not be checked and stays if there is one.";
                None
            }
            Some(Ok(false)) | None => None,
        };
        let extra = sign_in.as_ref().map(|check| {
            let extra = gtk::Box::new(gtk::Orientation::Vertical, 12);
            extra.append(check);
            let kept = gtk::Label::builder()
                .label(self.kept_copies())
                .xalign(0.)
                .wrap(true);
            extra.append(&kept.build());
            extra.append(&self.revoking());
            extra
        });
        let entry = self.clone();
        confirm(
            &self.present,
            &format!("Remove {name}?"),
            &body,
            "Remove",
            adw::ResponseAppearance::Destructive,
            extra.as_ref().map(Cast::upcast_ref),
            move |yes| {
                if yes {
                    entry.remove(sign_in.as_ref().is_some_and(|check| check.is_active()));
                }
            },
        );
    }

    /// What removing the sandbox sign-in does not do.
    fn kept_copies(&self) -> String {
        format!(
            "Workspaces that are running keep their copy until they stop. This does not end the sign-in at {0}. A copied token keeps working until you revoke it there.",
            self.client.provider
        )
    }

    /// How to end the sign-in at the provider.
    fn revoking(&self) -> gtk::Box {
        let provider = &self.client.provider;
        let sandbox = self.client.sandbox.as_ref();
        let Some(revoke) = sandbox.and_then(|sandbox| sandbox.revoke.as_ref()) else {
            return facts(&[(
                "To revoke it",
                format!("Look for signed-in devices or apps in your account at {provider}."),
            )]);
        };
        let extra = facts(&[("To revoke it", revoke.how.clone())]);
        let label = format!("Open Instructions from {provider}");
        let link = gtk::LinkButton::with_label(&revoke.page, &label);
        link.set_halign(gtk::Align::Start);
        extra.append(&link);
        extra
    }

    fn offer_sandbox_removal(self: &Rc<Self>) {
        let Some(parent) = self.visible_row() else {
            return;
        };
        let name = &self.client.name;
        let entry = self.clone();
        confirm(
            &parent,
            &format!("Remove the sandbox sign-in of {name}?"),
            &format!(
                "This deletes it from this computer. Answers in Lumen and new sandboxed workspaces need another one.\n\n{}",
                self.kept_copies()
            ),
            "Remove",
            adw::ResponseAppearance::Destructive,
            Some(self.revoking().upcast_ref()),
            move |yes| {
                if yes {
                    entry.remove_sandbox_sign_in();
                }
            },
        );
    }

    fn set_interactive(&self, enabled: bool) {
        self.absent.set_sensitive(enabled);
        self.leftover.set_sensitive(enabled && !self.checking.get());
        self.present.set_sensitive(enabled);
    }

    fn begin_removal(&self, status: &str) {
        self.removing.set(true);
        self.set_interactive(false);
        self.present.set_subtitle(status);
    }

    fn remove_sandbox_sign_in(self: &Rc<Self>) {
        self.begin_removal("Removing…");
        let (host, client, entry) = (self.host.clone(), self.client.clone(), self.clone());
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || host.sandbox_sign_out(&client)).await;
            entry.removing.set(false);
            if !matches!(result, Ok(Ok(()))) {
                entry.sign_in_stays("");
            }
            entry.check();
        });
    }

    fn sign_in_stays(&self, before: &str) {
        if let Some(row) = self.visible_row() {
            error(
                &row,
                "Could Not Remove the Sandbox Sign-In",
                &format!(
                    "{before}The sandbox sign-in of {} may still be on this computer. Unlock the login keyring and try again.",
                    self.client.name
                ),
            );
        }
    }

    /// The sign-in goes only after the client did, so that a client that is
    /// still running loses nothing.
    fn remove(self: &Rc<Self>, sign_in: bool) {
        self.begin_removal("Removing…");
        let (host, client, entry) = (self.host.clone(), self.client.clone(), self.clone());
        glib::spawn_future_local(async move {
            let work = move || {
                let code = job::tool(&host, &["remove", &client.id]).0;
                let kept = code == 0 && sign_in && host.sandbox_sign_out(&client).is_err();
                (code, kept)
            };
            let (code, kept) = gio::spawn_blocking(work).await.unwrap_or((-1, false));
            entry.removing.set(false);
            if code == 0 {
                *entry.latest.borrow_mut() = Latest::Unknown;
            } else if let Some(row) = entry.visible_row() {
                let problem = problem(&entry.client, Step::Remove, code, None);
                error(
                    &row,
                    &format!("Could Not Remove {}", entry.client.name),
                    &problem.sentence,
                );
            }
            if kept {
                entry.sign_in_stays(&format!("{} was removed. ", entry.client.name));
            }
            entry.check();
        });
    }

    /// Why Lumen cannot ask this client now, or `None` if it can. Lumen runs a
    /// client only in the sandbox, which has a sign-in of its own. The person's
    /// makes no difference.
    pub fn obstacle(&self) -> Option<String> {
        let name = &self.client.name;
        if !self.client.can_ask() {
            return Some(format!("{name} cannot answer in Lumen"));
        }
        let found = self.found.borrow();
        let Some(found) = &*found else {
            return Some(format!("{name} is not installed"));
        };
        match (self.sandbox.get(), found.version) {
            (None, _) => Some("The A5OS sandbox is missing".into()),
            (Some(Ok(false)), _) => Some(format!("{name} needs its Sandbox Sign-In first")),
            (Some(Err(_)), _) => Some(format!(
                "The sandbox sign-in of {name} could not be checked"
            )),
            (Some(Ok(true)), Err(_)) => Some(format!("{name} does not start")),
            (Some(Ok(true)), Ok(version)) if version < self.client.minimum => {
                Some(format!("Update {name} to use it in Lumen"))
            }
            (Some(Ok(true)), Ok(_)) => None,
        }
    }

    pub fn program(&self) -> Option<Program> {
        Some(self.found.borrow().as_ref()?.program.clone())
    }

    /// The text beside the name, from the most to the least urgent.
    fn status(&self, found: &Found) -> String {
        match &*self.job.borrow() {
            Job::Running { stage, .. } => return (*stage).into(),
            // The row below says why.
            Job::Failed(_) => return "Update failed".into(),
            Job::Resolving => return "Checking the newest version…".into(),
            Job::Idle => {}
        }
        if self.changing.get() {
            return "Changing the connection…".into();
        }
        if self.signing_in.get() {
            return "Finish signing in through Ghostty".into();
        }
        let version = match (found.version, found.signed_in) {
            (Err(Failure::NoResponse), _) | (_, Err(Failure::NoResponse)) => {
                return "Did not respond".into();
            }
            (Err(_), _) => return "Does not start".into(),
            (_, Err(_)) => return "Could not read the sign-in state".into(),
            (Ok(_), Ok(false)) => return "Sign in for terminal use".into(),
            (Ok(version), Ok(true)) => version,
        };
        let state = if version >= self.client.minimum {
            "Signed in"
        } else if self.client.can_ask() {
            "Update needed for Lumen answers"
        } else {
            "Update needed"
        };
        let manager = match found.program.origin {
            Origin::Vendor => " · Updates itself",
            Origin::Apt => " · Updated by APT",
            Origin::Managed | Origin::Other => "",
        };
        format!("{state} · {version}{manager}")
    }

    fn render(self: &Rc<Self>) {
        self.progress.take();
        clear(&self.absent_buttons);
        clear(&self.present_buttons);
        for child in self.children.take() {
            self.present.remove(&child);
        }
        let found = self.found.borrow();
        self.absent.set_visible(found.is_none());
        let left = found.is_none() && self.sandbox.get() == Some(Ok(true));
        self.leftover.set_visible(left);
        self.leftover.set_sensitive(
            !self.removing.get()
                && !self.checking.get()
                && matches!(*self.job.borrow(), Job::Idle | Job::Failed(_)),
        );
        self.present.set_visible(found.is_some());
        match &*found {
            Some(found) => self.render_present(found),
            None => self.render_absent(),
        }
    }

    fn render_absent(self: &Rc<Self>) {
        let add = |button: &gtk::Button| self.absent_buttons.append(button);
        match &*self.job.borrow() {
            Job::Idle => {
                self.absent
                    .set_subtitle(&format!("{} · Not installed", self.client.provider));
                add(&self.button("Install…", |entry, _| entry.offer_install()));
            }
            Job::Resolving => {
                self.absent.set_subtitle("Checking the newest version…");
                self.absent_buttons
                    .append(&gtk::Spinner::builder().spinning(true).build());
            }
            Job::Running { stage, process, .. } => {
                self.absent.set_subtitle(stage);
                self.absent_buttons
                    .append(&gtk::Spinner::builder().spinning(true).build());
                add(&self.cancel(process));
                *self.progress.borrow_mut() = Some(self.absent.clone());
            }
            Job::Failed(problem) => {
                self.absent.set_subtitle(&problem.sentence);
                add(&copy_button(problem.details.clone(), "Copy Details"));
                add(&self.button("Try Again", |entry, _| entry.offer_install()));
            }
        }
    }

    fn cancel(self: &Rc<Self>, process: &gio::Subprocess) -> gtk::Button {
        let process = process.clone();
        self.button("Cancel", move |entry, button| {
            button.set_sensitive(false);
            entry.cancelled.set(true);
            process.send_signal(libc::SIGTERM);
        })
    }

    fn render_present(self: &Rc<Self>, found: &Found) {
        self.present.set_subtitle(&self.status(found));
        let working = self.changing.get()
            || matches!(*self.job.borrow(), Job::Running { .. } | Job::Resolving);
        if working || self.signing_in.get() {
            self.present_buttons
                .append(&gtk::Spinner::builder().spinning(true).build());
        } else if found.signed_in == Ok(false) {
            let sign_in = self.button("Sign In", |entry, _| entry.sign_in());
            sign_in.set_tooltip_text(Some(
                "Sign in for terminal sessions and desktop connections",
            ));
            self.present_buttons.append(&sign_in);
        }
        if self.client.sandbox.is_some() {
            let state = self.sandbox.get();
            let text = match state {
                None => NO_SANDBOX,
                Some(Ok(true)) => "Signed in for Lumen and sandboxed workspaces",
                Some(Ok(false)) => "Sign in separately for Lumen and sandboxed workspaces",
                Some(Err(Failure::NoResponse)) => "Did not respond",
                Some(Err(_)) => "Could not read the sign-in state",
            };
            let row = row("Sandbox Sign-In", text);
            row.add_prefix(&gtk::Image::from_icon_name("changes-prevent-symbolic"));
            if state == Some(Ok(true)) {
                row.add_suffix(&self.sandbox_removal());
            }
            if state == Some(Ok(false)) {
                let sign_in = self.button("Sign In", |entry, _| {
                    let args = ["login", &entry.client.id].map(Into::into);
                    entry.sign_in_with(entry.host.system(SANDBOX), args.into());
                });
                let name = format!("Sign in to {} for the sandbox", self.client.name);
                sign_in.update_property(&[gtk::accessible::Property::Label(&name)]);
                row.add_suffix(&sign_in);
            }
            row.set_sensitive(!working && !self.signing_in.get());
            self.add_child(&row);
        }
        for (kind, state) in &found.connections {
            let row = connection::build(self, &found.program, kind, *state);
            row.set_sensitive(!working && !self.signing_in.get());
            self.add_child(&row);
        }
        if let Some(update) = self.update_row(found) {
            update.add_prefix(&gtk::Image::from_icon_name(
                "software-update-available-symbolic",
            ));
            update.set_sensitive(!self.changing.get() && !self.signing_in.get());
            self.add_child(&update);
        }
        // The buttons wrap below each other in a narrow window.
        let actions = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(12)
            .build();
        if found.version.is_ok() {
            actions.append(&self.button("Open in Terminal", |entry, _| entry.open()));
        }
        if found.signed_in == Ok(true) {
            actions.append(&self.button("Sign Out…", |entry, _| entry.offer_sign_out()));
        }
        if found.program.origin == Origin::Managed {
            let remove = self.button("Remove…", |entry, _| entry.offer_remove());
            remove.add_css_class("error");
            actions.append(&remove);
        }
        actions.set_sensitive(!working && !self.signing_in.get());
        if actions.first_child().is_some() {
            let row = gtk::ListBoxRow::builder()
                .activatable(false)
                .focusable(false)
                .child(&actions)
                .build();
            self.add_child(&row);
        }
    }

    fn add_child(&self, child: &impl IsA<gtk::Widget>) {
        self.present.add_row(child);
        self.children.borrow_mut().push(child.clone().upcast());
    }

    fn update_row(self: &Rc<Self>, found: &Found) -> Option<adw::ActionRow> {
        let name = &self.client.name;
        match &*self.job.borrow() {
            Job::Running {
                version,
                stage,
                process,
            } => {
                let row = row(&format!("Updating to {version}"), stage);
                row.add_suffix(&self.cancel(process));
                *self.progress.borrow_mut() = Some(row.clone());
                return Some(row);
            }
            Job::Failed(problem) => {
                let row = row("Update failed", &problem.sentence);
                row.add_suffix(&copy_button(problem.details.clone(), "Copy Details"));
                row.add_suffix(&self.button("Try Again", |entry, _| entry.offer_install()));
                return Some(row);
            }
            Job::Resolving => return None,
            Job::Idle => {}
        }
        // A copy that does not start is repaired the same way.
        let outdated = found.version.map_or(true, |v| v < self.client.minimum);
        match (found.program.origin, &*self.latest.borrow()) {
            (Origin::Managed, Latest::Version(latest)) if found.version != Ok(*latest) => {
                // The channel can move back. Offer that only as a repair.
                if found.version.is_ok_and(|current| current > *latest) {
                    return None;
                }
                let row = row(&format!("Update to {latest}"), "");
                row.add_suffix(&self.button("Update…", |entry, _| entry.offer_install()));
                Some(row)
            }
            (Origin::Managed, Latest::Failed) => {
                let row = row("Updates", "The newest version could not be checked");
                row.add_suffix(&self.button("Check Again", |entry, _| {
                    *entry.latest.borrow_mut() = Latest::Unknown;
                    entry.check();
                }));
                Some(row)
            }
            (Origin::Vendor, _) if outdated => {
                let vendor = self.client.vendor.as_ref()?;
                let command = self
                    .host
                    .shell_text(&found.program.path, std::slice::from_ref(&vendor.update));
                let row = row(&format!("Update {name} in a terminal"), &command);
                row.add_suffix(&copy_button(command, "Copy Command"));
                Some(row)
            }
            (Origin::Apt, _) if outdated => {
                Some(row(&format!("Update {name}"), "Open Updates in Settings"))
            }
            (Origin::Other, _) if outdated => Some(row(
                &format!("Update {name}"),
                "Update it the way you installed it",
            )),
            _ => None,
        }
    }
}

/// Captions and values below a dialog's text. Values wrap anywhere, since
/// paths and commands can be longer than a line.
pub fn facts(rows: &[(&str, String)]) -> gtk::Box {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for (title, value) in rows {
        let line = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let label = |text: &str| {
            gtk::Label::builder()
                .label(text)
                .xalign(0.)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build()
        };
        let caption = label(title);
        caption.add_css_class("caption");
        caption.add_css_class("dim-label");
        line.append(&caption);
        line.append(&label(value));
        list.append(&line);
    }
    list
}

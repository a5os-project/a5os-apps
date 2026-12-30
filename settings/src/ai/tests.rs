use crate::desktop::tests::find;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

fn spin(time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn wait<T>(label: &str, get: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = get() {
            return value;
        }
        if start.elapsed() > Duration::from_secs(8) {
            capture("timeout");
            panic!("Timed out waiting for {label}");
        }
        spin(Duration::from_millis(5));
    }
}

/// Keep a picture of the whole private display.
fn capture(name: &str) {
    if let Some(folder) = std::env::var_os("A5OS_CAPTURES") {
        spin(Duration::from_millis(150));
        let file = PathBuf::from(folder).join(format!("{name}.png"));
        let status = Command::new("import")
            .args(["-window", "root"])
            .arg(file)
            .status();
        assert!(status.unwrap().success());
    }
}

/// The end of a page that is longer than the window.
fn capture_end(ui: &Ui, name: &str) {
    let page = find(&ui.window, &|page: &adw::PreferencesPage| page.is_mapped()).unwrap();
    let scroll = find(&page, &|_: &gtk::ScrolledWindow| true).unwrap();
    let position = scroll.vadjustment();
    spin(Duration::from_millis(100));
    position.set_value(position.upper());
    capture(name);
    position.set_value(0.);
}

/// The same state in every style and at both widths.
fn capture_styles(ui: &Ui, name: &str) {
    if std::env::var_os("A5OS_CAPTURES").is_none() {
        return;
    }
    let style = gio::Settings::new("org.gnome.desktop.interface");
    let access = gio::Settings::new("org.gnome.desktop.a11y.interface");
    for (width, size) in [(980, "normal"), (360, "narrow")] {
        ui.window.set_default_size(width, 740);
        wait("window layout", || {
            let split = find(&ui.window, &|_: &adw::NavigationSplitView| true)?;
            let page = find(&ui.window, &|page: &adw::PreferencesPage| page.is_mapped());
            (split.is_collapsed() == (width < 720) && page.is_some()).then_some(())
        });
        for (look, scheme, contrast) in [
            ("light", "prefer-light", false),
            ("contrast", "prefer-light", true),
            ("dark", "prefer-dark", false),
        ] {
            style.set_string("color-scheme", scheme).unwrap();
            access.set_boolean("high-contrast", contrast).unwrap();
            capture(&format!("{name}-{size}-{look}"));
            capture_end(ui, &format!("{name}-end-{size}-{look}"));
        }
    }
    ui.window.set_default_size(980, 740);
    spin(Duration::from_millis(300));
}

struct Ui {
    window: gtk::Window,
    home: PathBuf,
}

impl Ui {
    fn new() -> Self {
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert!(home.join("npm/tags").exists(), "run through tests/ai.sh");
        crate::styles();
        gio::Settings::new("org.gnome.desktop.interface")
            .set_boolean("enable-animations", false)
            .unwrap();
        let app = adw::Application::builder()
            .application_id("org.a5os.Settings.Test")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        crate::activate(&app, "ai");
        let window = app.active_window().unwrap();
        // The application must outlive the window.
        std::mem::forget(app);
        Self { window, home }
    }

    fn open(&self, route: &str) {
        self.window
            .activate_action("win.section", Some(&route.to_variant()))
            .unwrap();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home.join(name)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn delete(&self, name: &str) {
        fs::remove_file(self.path(name)).unwrap();
    }

    fn log(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// The visible row with this title, once its text matches.
    fn row(&self, title: &str, subtitle: &str) -> adw::PreferencesRow {
        wait(&format!("{title}: {subtitle}"), || {
            find(&self.window, &|row: &adw::PreferencesRow| {
                let text = row
                    .downcast_ref::<adw::ActionRow>()
                    .and_then(|row| row.subtitle())
                    .or_else(|| {
                        row.downcast_ref::<adw::ExpanderRow>()
                            .map(|row| row.subtitle())
                    });
                row.is_mapped() && row.title() == title && text.as_deref() == Some(subtitle)
            })
        })
    }

    fn expand(&self, title: &str) {
        let row = wait(title, || {
            find(&self.window, &|row: &adw::ExpanderRow| {
                row.is_mapped() && row.title() == title
            })
        });
        row.set_expanded(true);
        spin(Duration::from_millis(300));
    }

    fn has(&self, title: &str) -> bool {
        find(&self.window, &|row: &adw::PreferencesRow| {
            row.is_mapped() && row.title() == title
        })
        .is_some()
    }

    /// A button that acts on the client itself, below its other rows.
    fn click_client(&self, label: &str) {
        let button = wait(label, || {
            let actions = find(&self.window, &|actions: &adw::WrapBox| actions.is_mapped())?;
            button(&actions, label)
        });
        button.emit_clicked();
    }

    fn install_claude(&self) {
        let row = self.row("Claude Code", "Anthropic · Not installed");
        wait("Install Claude Code", || button(&row, "Install…")).emit_clicked();
    }

    fn click(&self, label: &str) {
        wait(label, || button(&self.window, label)).emit_clicked();
    }

    fn dialog(&self, heading: &str) -> adw::AlertDialog {
        let dialog = wait(heading, || {
            adw::prelude::GtkWindowExt::focus(&self.window)?;
            let dialog = visible_dialog(&self.window)?
                .downcast::<adw::AlertDialog>()
                .ok()?;
            (dialog.heading().as_deref() == Some(heading)).then_some(dialog)
        });
        // Every confirmation starts on Cancel, and Enter means Cancel wherever
        // the focus goes later.
        if dialog.has_response("cancel") {
            assert_eq!(dialog.default_response().as_deref(), Some("cancel"));
            wait("focus on Cancel", || {
                let focus = gtk::prelude::GtkWindowExt::focus(&self.window)?;
                let button = focus.downcast::<gtk::Button>().ok()?;
                (button.label().as_deref() == Some("Cancel")).then_some(())
            });
        }
        dialog
    }

    fn answer(&self, heading: &str, label: &str) {
        let dialog = self.dialog(heading);
        wait(label, || button(&dialog, label)).emit_clicked();
        wait("closed dialog", || {
            visible_dialog(&self.window).is_none().then_some(())
        });
    }

    /// Close a dialog that was open while the window changed its layout, which
    /// can move the focus.
    fn cancel_resized(&self) {
        let dialog = visible_dialog(&self.window).unwrap();
        wait("Cancel", || button(&dialog, "Cancel")).emit_clicked();
        wait("closed dialog", || {
            visible_dialog(&self.window).is_none().then_some(())
        });
    }

    fn no_staging(&self) {
        let clients = self.path(".local/share/a5os/agent-tools/clients");
        let output = Command::new("find")
            .arg(clients)
            .args(["-name", "staging.*"])
            .output()
            .unwrap();
        assert!(output.stdout.is_empty());
    }

    fn slow_helper(&self) -> String {
        wait("npm helper", || {
            let pid = self.log("npm/helper");
            pid.ends_with('\n').then(|| pid.trim().to_owned())
        })
    }
}

fn visible_dialog(window: &gtk::Window) -> Option<adw::Dialog> {
    adw::prelude::AdwApplicationWindowExt::visible_dialog(
        window.downcast_ref::<adw::ApplicationWindow>()?,
    )
}

fn button(root: &impl IsA<gtk::Widget>, label: &str) -> Option<gtk::Button> {
    find(root, &|button: &gtk::Button| {
        button.is_mapped()
            && button.is_sensitive()
            && (button.label().as_deref() == Some(label)
                || button.tooltip_text().as_deref() == Some(label))
    })
}

fn gone(pid: &str) {
    wait("stopped npm helper", || {
        (!PathBuf::from(format!("/proc/{pid}")).exists()).then_some(())
    });
}

#[test]
#[ignore = "requires tests/ai.sh and its private session"]
fn ai_page() {
    let ui = Ui::new();
    let ready = "Signed in · 2.1.352";
    client_list(&ui);
    installs(&ui);
    signs_in(&ui, ready);
    sandbox(&ui, ready);
    removes_sandbox_sign_in(&ui, ready);
    answers(&ui);
    connects(&ui, "Private Desktops", "Test apps on a separate screen");
    keeps_personal_entries(&ui);
    changes(&ui);
    permissions(&ui);
    connects(&ui, "Activity", "Show running sessions in the top bar");
    undoes_half_a_connection(&ui);
    updates(&ui, ready);
    codex_install(&ui);
    foreign_copies(&ui);
    stops_with_settings(&ui);
    ui.window.close();
}

fn has_icon(row: &impl IsA<gtk::Widget>) -> bool {
    find(row, &|image: &gtk::Image| {
        image.is_mapped()
            && image
                .paintable()
                .is_some_and(|paintable| paintable.is::<gtk::Svg>())
    })
    .is_some()
}

fn client_list(ui: &Ui) {
    for (name, status) in [
        ("Claude Code", "Anthropic · Not installed"),
        ("Codex", "OpenAI · Not installed"),
        ("Antigravity (AGY)", "Google · Install separately"),
    ] {
        assert!(has_icon(&ui.row(name, status)), "missing icon for {name}");
    }
    let ask = ui.row(
        "Answer With",
        "Install a client above and use its Sandbox Sign-In",
    );
    assert!(!ask.is_activatable());
    let agy = ui.row("Antigravity (AGY)", "Google · Install separately");
    let site = find(&agy, &|link: &gtk::LinkButton| link.is_mapped()).unwrap();
    assert_eq!(site.uri(), "https://antigravity.google/");
    assert!(button(&agy, "Install…").is_none());
    capture_styles(ui, "clients");
    gio::Settings::new("org.gnome.desktop.interface")
        .set_string("color-scheme", "prefer-light")
        .unwrap();

    // AGY has no catalog entry. Discovery must never run the program,
    // offer managed actions or make it a Lumen provider.
    let refresh = || ui.click("Refresh clients and permissions");
    fs::copy(
        std::env::var_os("A5OS_FAKE_CLIENT").unwrap(),
        ui.path("bin/agy"),
    )
    .unwrap();
    refresh();
    let agy = ui.row("Antigravity (AGY)", "Google · Terminal only");
    assert!(!site.is_mapped());
    assert!(button(&agy, "Sign In").is_none());
    assert_eq!(choices(ui), ["None"]);
    assert!(!ui.log(".fake/log").contains("agy"));
    button(&agy, "Open").unwrap().emit_clicked();
    wait("fake AGY in Ghostty", || {
        let log = ui.log(".fake/log");
        (log.contains("/bin/agy\n") && log.contains("\nagy ")).then_some(())
    });
    ui.delete("bin/agy");
    refresh();
    ui.row("Antigravity (AGY)", "Google · Install separately");
    assert!(site.is_mapped());
}

fn installs(ui: &Ui) {
    ui.row("Claude Code", "Anthropic · Not installed");
    ui.row("Codex", "OpenAI · Not installed");
    ui.row(
        "Answer With",
        "Install a client above and use its Sandbox Sign-In",
    );
    capture("not-installed");
    let install = "Install Claude Code?";
    ui.install_claude();
    ui.dialog(install);
    capture("install-dialog");
    ui.answer(install, "Cancel");
    ui.row("Claude Code", "Anthropic · Not installed");
    assert!(!ui.log("npm/log").contains("install"));

    ui.write("npm/slow", "");
    ui.install_claude();
    ui.answer(install, "Install");
    ui.row("Claude Code", "Downloading");
    capture("downloading");
    let helper = ui.slow_helper();
    ui.click("Cancel");
    ui.row("Claude Code", "Anthropic · Not installed");
    gone(&helper);
    ui.no_staging();
    ui.delete("npm/slow");

    ui.write("npm/signature", "unknown");
    ui.install_claude();
    ui.answer(install, "Install");
    ui.row(
        "Claude Code",
        "npm signed Claude Code with a new key. Update A5OS, then try again.",
    );
    ui.write("npm/signature", "other");
    ui.click("Try Again");
    ui.answer(install, "Install");
    ui.row(
        "Claude Code",
        "The signature of Claude Code could not be verified. Nothing was changed.",
    );
    capture("failed");
    ui.click("Copy Details");
    ui.no_staging();
    ui.delete("npm/signature");
    ui.click("Try Again");
    ui.dialog(install);
    // The page looks for an update once, right after this install.
    ui.write("npm/tags", "latest: 0.180.0\nstable: 2.1.358\n");
    ui.answer(install, "Install");
    ui.row("Claude Code", "Sign in for terminal use");
    capture("signed-out");
}

fn signs_in(ui: &Ui, ready: &str) {
    ui.write("closed-early", "");
    ui.click("Sign In");
    wait("closed terminal", || {
        ui.log(".fake/log").contains("auth login").then_some(())
    });
    ui.row("Claude Code", "Sign in for terminal use");
    ui.delete("closed-early");
    ui.write("terminal", "");
    ui.click("Sign In");
    ui.row("Claude Code", "Finish signing in through Ghostty");
    ui.delete("terminal");
    assert!(has_icon(&ui.row("Claude Code", ready)));
    // Their own sign-in is ready, and does not make the client a choice.
    assert_eq!(choices(ui), ["None"], "offered outside the sandbox");
    // The account name in the status output stays out of the page.
    assert!(
        find(&ui.window, &|label: &gtk::Label| label
            .text()
            .contains("example.invalid"))
        .is_none()
    );
}

const NEEDED: &str = "Sign in separately for Lumen and sandboxed workspaces";
const NO_SANDBOX: &str = "Answers in Lumen need the A5OS sandbox, which is not installed. Install the newest updates, or reinstall a5os-apps";

fn sandbox(ui: &Ui, ready: &str) {
    let title = "Sandbox Sign-In";
    ui.expand("Claude Code");
    ui.row(title, NEEDED);
    let prefs = gio::Settings::new("org.a5os.agents");
    let saved = |id| prefs.set_string("default-client", id).unwrap();
    saved("claude");
    ui.row("Answer With", "Claude Code needs its Sandbox Sign-In first");
    capture("sandbox-sign-in");
    ui.click("Sign In");
    ui.row(title, "Signed in for Lumen and sandboxed workspaces");
    ui.row("Answer With", "Questions go to Anthropic");
    prefs.reset("default-client");
    ui.row("Answer With", "Choose a client to answer questions");
    assert_eq!(choices(ui), ["None", "Claude Code"]);
    ui.row("Claude Code", ready);
    assert!(
        ui.log(".fake/log")
            .contains("usr/bin/agent-sandbox login claude\n")
    );
    ui.write("sandbox-hangs", "");
    ui.open("about");
    ui.open("ai");
    ui.row(title, "Did not respond");
    ui.row("Claude Code", ready);
    // A sign-in that cannot be confirmed is no sign-in.
    assert_eq!(choices(ui), ["None"]);
    ui.delete("sandbox-hangs");
    ui.write("sandbox-fails", "");
    ui.open("about");
    ui.open("ai");
    ui.row(title, "Could not read the sign-in state");
    assert_eq!(choices(ui), ["None"]);
    ui.delete("sandbox-fails");
    ui.open("about");
    ui.open("ai");
    ui.row(title, "Signed in for Lumen and sandboxed workspaces");
}

/// How many times the helper removed a sign-in.
fn logouts(ui: &Ui) -> usize {
    ui.log(".fake/log")
        .matches("sandbox logout claude\n")
        .count()
}

fn text(dialog: &adw::AlertDialog, words: &str) -> bool {
    find(dialog, &|label: &gtk::Label| label.text().contains(words)).is_some()
}

/// The dialog says plainly what stays possible, and where to end it.
fn explains_revoking(dialog: &adw::AlertDialog) {
    for words in [
        "Workspaces that are running keep their copy until they stop.",
        "A copied token keeps working until you revoke it there.",
        "This does not end the sign-in at Anthropic.",
        "On claude.ai, open Settings → Account and choose Log out of all devices.",
    ] {
        assert!(text(dialog, words), "{words}");
    }
    let link = find(dialog, &|_: &gtk::LinkButton| true).unwrap();
    assert!(link.uri().starts_with("https://support.claude.com/"));
}

fn removes_sandbox_sign_in(ui: &Ui, ready: &str) {
    let ready_text = "Signed in for Lumen and sandboxed workspaces";
    let heading = "Remove the sandbox sign-in of Claude Code?";
    let offer = || {
        // The previous removal may still be reading back the keyring.
        // Look up the current row on every pass as the old one is replaced.
        wait("Remove sandbox sign-in", || {
            let row = find(&ui.window, &|row: &adw::ActionRow| {
                row.is_mapped()
                    && row.title() == "Sandbox Sign-In"
                    && row.subtitle().as_deref() == Some(ready_text)
            })?;
            button(&row, "Remove…")
        })
        .emit_clicked();
        ui.dialog(heading)
    };
    explains_revoking(&offer());
    capture_styles(ui, "remove-sign-in");
    ui.cancel_resized();
    ui.row("Sandbox Sign-In", ready_text);
    assert_eq!(logouts(ui), 0);

    // A locked keyring. Nothing may look removed.
    ui.write("sandbox-keeps", "");
    offer();
    ui.answer(heading, "Remove");
    ui.answer("Could Not Remove the Sandbox Sign-In", "Close");
    ui.row("Sandbox Sign-In", ready_text);
    ui.delete("sandbox-keeps");

    offer();
    ui.answer(heading, "Remove");
    ui.row("Sandbox Sign-In", NEEDED);
    assert_eq!(logouts(ui), 1);
    // Only the sandbox sign-in went, and Lumen can no longer ask.
    ui.row("Claude Code", ready);
    assert_eq!(choices(ui), ["None"]);

    // Removed in a terminal while the dialog was open.
    ui.click("Sign In");
    offer();
    ui.delete("sandbox-claude");
    ui.answer(heading, "Remove");
    ui.row("Sandbox Sign-In", NEEDED);
    assert_eq!(logouts(ui), 1);
    ui.click("Sign In");
    ui.row("Sandbox Sign-In", ready_text);
}

fn answers(ui: &Ui) {
    let prefs = gio::Settings::new("org.a5os.agents");
    let choice = || {
        ui.row("Answer With", "Choose a client to answer questions")
            .downcast::<adw::ComboRow>()
            .unwrap()
    };
    // Neither installing nor signing in chooses a provider.
    let names = |row: &adw::ComboRow| {
        let model = row.model().unwrap().downcast::<gtk::StringList>().unwrap();
        (0..model.n_items())
            .map(|i| model.string(i).unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let row = choice();
    assert_eq!(
        (row.selected(), names(&row)),
        (0, vec!["None".into(), "Claude Code".into()])
    );
    assert!(prefs.user_value("default-client").is_none());
    row.set_selected(1);
    ui.row("Answer With", "Questions go to Anthropic");
    assert!(has_icon(&row));
    assert_eq!(prefs.string("default-client"), "claude");
    prefs
        .set_string("default-client", "removed-client")
        .unwrap();
    assert_eq!(choice().selected(), 0);
    assert_eq!(prefs.string("default-client"), "removed-client");
    choice().set_selected(1);
    switch(ui, "Ask in Lumen", true).set_active(false);
    assert!(!prefs.boolean("ask-enabled") && !row.is_sensitive());
    ui.row("Answer With", "Ask is off");
    switch(ui, "Ask in Lumen", false).set_active(true);
    assert!(row.is_sensitive());
}

fn undoes_half_a_connection(ui: &Ui) {
    ui.write(".fake/claude/fail-plugin", "");
    switch(ui, "Activity", false).set_active(true);
    ui.answer("Connect Activity?", "Connect");
    ui.answer("Could Not Change Activity", "Close");
    switch(ui, "Activity", false);
    assert!(!ui.path(".fake/claude/marketplace").exists());
    ui.delete(".fake/claude/fail-plugin");
}

fn changes(ui: &Ui) {
    let moved = "Dock moved from Left to Right  ·  12\u{a0}Dec";
    let gaps = "Window gaps turned off  ·  12\u{a0}Dec";
    let since = "\nThe setting has changed since.";
    ui.row("Claude Code", moved);
    let style = ui.row(
        "Approved in Lumen",
        &format!("Style changed from Dark to Light  ·  12\u{a0}Dec{since}"),
    );
    assert!(button(&style, "Undo").is_none());
    capture_styles(ui, "full");
    ui.click("Undo");
    wait("undone change", || (!shows(ui, moved)).then_some(()));
    assert_eq!(ui.log("broker-log"), "Undo c1\n");
    // The person changed this one after the list was read.
    ui.row("Claude Code", gaps);
    ui.click("Undo");
    ui.answer("Could Not Undo", "Close");
    ui.row("Claude Code", &format!("{gaps}{since}"));
    ui.write("old-broker", "");
    ui.open("about");
    ui.open("ai");
    ui.row(
        "Claude Code",
        "Search file names in your home folder  ·  Allowed\u{a0}12\u{a0}Dec",
    );
    wait("hidden changes", || {
        (!shows(ui, &format!("{gaps}{since}"))).then_some(())
    });
    ui.delete("old-broker");
    ui.delete("broker-log");
}

fn shows(ui: &Ui, subtitle: &str) -> bool {
    find(&ui.window, &|row: &adw::ActionRow| {
        row.is_mapped() && row.subtitle().as_deref() == Some(subtitle)
    })
    .is_some()
}

fn permissions(ui: &Ui) {
    let search = "Search file names in your home folder  ·  Allowed\u{a0}12\u{a0}Dec";
    let windows = "See open windows and their titles  ·  Allowed\u{a0}12\u{a0}Dec";
    ui.row(
        "Workspace “ui-tests”",
        "Open pages in Settings  ·  Allowed\u{a0}12\u{a0}Dec",
    );
    ui.row("“other”", "Unknown permission  ·  Allowed\u{a0}12\u{a0}Dec");
    assert!(has_icon(&ui.row("Claude Code", search)));
    capture_end(ui, "permissions");
    ui.click("Revoke");
    ui.row("Claude Code", windows);
    wait("revoked row", || {
        find(&ui.window, &|row: &adw::ActionRow| {
            row.subtitle().as_deref() == Some(search)
        })
        .is_none()
        .then_some(())
    });
    assert_eq!(ui.log("broker-log"), "Revoke g1\n");

    // Disconnecting takes the client's remaining permissions with it.
    connects(
        ui,
        "This Desktop",
        "Find files and see open windows, with your permission",
    );
    assert_eq!(ui.log("broker-log"), "Revoke g1\nRevokeAll label:claude\n");
    wait("revoked client", || {
        find(&ui.window, &|row: &adw::ActionRow| {
            row.subtitle().as_deref() == Some(windows)
        })
        .is_none()
        .then_some(())
    });
    assert!(ui.has("“other”"));

    ui.write("broker-fails", "");
    ui.click("Revoke");
    ui.answer("Could Not Revoke", "Close");
    ui.row("Permissions are unavailable", "");
    ui.row("Recent changes are unavailable", "");
    capture_end(ui, "permissions-unavailable");
    assert!(!ui.has("No saved permissions"));
    switch(ui, "This Desktop", false).set_active(true);
    ui.answer("Connect This Desktop?", "Connect");
    switch(ui, "This Desktop", true).set_active(false);
    ui.answer("Disconnect This Desktop?", "Disconnect");
    ui.answer("Permissions Were Not Revoked", "Close");
    switch(ui, "This Desktop", false);
    ui.delete("broker-fails");
    ui.click("Refresh clients and permissions");
    for _ in ["g3", "g4"] {
        ui.click("Revoke");
        spin(Duration::from_millis(300));
    }
    ui.row(
        "No saved permissions",
        "Clients ask before using desktop features",
    );
}

/// The switch with this title, once it can be used and has this position.
fn switch(ui: &Ui, title: &str, on: bool) -> adw::SwitchRow {
    wait(&format!("{title} {on}"), || {
        find(&ui.window, &|row: &adw::SwitchRow| {
            row.is_mapped() && row.is_sensitive() && row.title() == title && row.is_active() == on
        })
    })
}

fn connects(ui: &Ui, title: &str, detail: &str) {
    ui.expand("Claude Code");
    ui.row(title, detail);
    let changes = || {
        let log = ui.log(".fake/log");
        let change = |line: &&str| {
            [" add ", " remove ", " install ", " uninstall "]
                .iter()
                .any(|word| line.contains(word))
        };
        log.lines().filter(change).count()
    };
    let before = changes();
    let (connect, disconnect) = (format!("Connect {title}?"), format!("Disconnect {title}?"));
    switch(ui, title, false).set_active(true);
    let dialog = ui.dialog(&connect);
    assert!(
        find(&dialog, &|label: &gtk::Label| label.text()
            == "~/.claude and ~/.claude.json")
        .is_some()
    );
    capture(&format!(
        "connect-{}",
        title.replace(' ', "-").to_lowercase()
    ));
    ui.answer(&connect, "Cancel");
    switch(ui, title, false);
    assert_eq!(changes(), before);
    switch(ui, title, false).set_active(true);
    ui.answer(&connect, "Connect");
    switch(ui, title, true);
    let connected = changes();
    assert!(connected > before);
    switch(ui, title, true).set_active(false);
    ui.answer(&disconnect, "Cancel");
    switch(ui, title, true);
    assert_eq!(changes(), connected);
    switch(ui, title, true).set_active(false);
    ui.answer(&disconnect, "Disconnect");
    switch(ui, title, false);
    assert!(changes() > connected);
}

fn keeps_personal_entries(ui: &Ui) {
    let title = "Private Desktops";
    let entry = ".fake/claude/servers/a5os-screen";
    let mine = "  Type: stdio\n  Command: /opt/mine\n";
    let reopen = || {
        ui.open("about");
        ui.open("ai");
    };
    // Added while the confirmation is open.
    switch(ui, title, false).set_active(true);
    ui.dialog("Connect Private Desktops?");
    ui.write(entry, mine);
    ui.answer("Connect Private Desktops?", "Connect");
    let failure = ui.dialog("Could Not Change Private Desktops");
    assert!(failure.body().contains("left alone"));
    ui.answer("Could Not Change Private Desktops", "Close");
    ui.row(title, "Changed outside Settings");
    capture("changed-outside");
    assert!(button(&ui.window, "Copy the command that removes it").is_some());
    assert_eq!(ui.log(entry), mine);
    ui.delete(entry);

    ui.write(".fake/claude/garbage", "");
    reopen();
    ui.row(title, "Could not read this connection");
    ui.delete(".fake/claude/garbage");

    ui.write(".fake/claude/fail-add", "");
    reopen();
    switch(ui, title, false).set_active(true);
    ui.answer("Connect Private Desktops?", "Connect");
    ui.answer("Could Not Change Private Desktops", "Close");
    switch(ui, title, false);
    ui.delete(".fake/claude/fail-add");
}

fn updates(ui: &Ui, ready: &str) {
    let heading = "Update Claude Code to 2.1.358?";
    ui.expand("Claude Code");
    ui.row("Update to 2.1.358", "");
    capture("ready");
    ui.click("Update…");
    ui.answer(heading, "Cancel");
    ui.row("Claude Code", ready);

    ui.delete("npm/helper");
    ui.write("npm/slow", "");
    ui.click("Update…");
    ui.answer(heading, "Update");
    let helper = ui.slow_helper();
    ui.open("about");
    spin(Duration::from_millis(300));
    ui.open("ai");
    ui.row("Updating to 2.1.358", "Downloading");
    ui.row("Claude Code", "Downloading");
    capture("updating");
    ui.click("Cancel");
    gone(&helper);
    ui.row("Claude Code", ready);
    ui.delete("npm/slow");

    ui.write("npm/signature", "garbage");
    ui.click("Update…");
    ui.answer(heading, "Update");
    ui.row(
        "Update failed",
        "The signature of Claude Code could not be verified. Nothing was changed.",
    );
    ui.row("Claude Code", "Update failed");
    capture("update-failed");
    ui.delete("npm/signature");
    ui.click("Try Again");
    ui.answer(heading, "Update");
    ui.row("Claude Code", "Signed in · 2.1.358");
    assert!(!ui.has("Update to 2.1.358") && !ui.has("Update failed"));

    ui.click("Open in Terminal");
    wait("client in a terminal", || {
        let log = ui.log(".fake/log");
        let last = log.lines().rfind(|line| line.starts_with("ghostty"))?;
        last.ends_with("agent-tools/bin/claude").then_some(())
    });
    ui.click("Sign Out…");
    let dialog = ui.dialog("Sign out of Claude Code?");
    let stays = "The sandbox sign-in is separate and stays.";
    assert!(dialog.body().contains(stays));
    ui.answer("Sign out of Claude Code?", "Cancel");
    assert!(!ui.log(".fake/log").contains("auth logout"));
    ui.click("Sign Out…");
    ui.answer("Sign out of Claude Code?", "Sign Out");
    ui.row("Claude Code", "Sign in for terminal use");
    removes(ui);
}

const LEFTOVER: (&str, &str) = (
    "Sandbox Sign-In of Claude Code",
    "Still on this computer, although the client is not installed",
);

fn removes(ui: &Ui) {
    let heading = "Remove Claude Code?";
    let removed = logouts(ui);
    let check = || {
        let dialog = ui.dialog(heading);
        explains_revoking(&dialog);
        find(&dialog, &|_: &gtk::CheckButton| true).unwrap()
    };
    ui.click_client("Remove…");
    assert!(check().is_active());
    capture_styles(ui, "remove-dialog");
    ui.cancel_resized();
    ui.row("Claude Code", "Sign in for terminal use");

    // A client that cannot be removed keeps its sign-in.
    let lock = fs::File::open(ui.path(".local/share/a5os/agent-tools/lock")).unwrap();
    lock.lock().unwrap();
    ui.click_client("Remove…");
    ui.answer(heading, "Remove");
    ui.answer("Could Not Remove Claude Code", "Close");
    ui.row(
        "Sandbox Sign-In",
        "Signed in for Lumen and sandboxed workspaces",
    );
    drop(lock);

    // The person keeps the sign-in. It stays in view and can go later.
    ui.click_client("Remove…");
    check().set_active(false);
    ui.answer(heading, "Remove");
    ui.row("Claude Code", "Anthropic · Not installed");
    ui.row(LEFTOVER.0, LEFTOVER.1);
    ui.row("Answer With", "Claude Code is not installed");
    assert_eq!(logouts(ui), removed);
    capture_styles(ui, "leftover-sign-in");
    let row = ui.row(LEFTOVER.0, LEFTOVER.1);
    button(&row, "Remove…").unwrap().emit_clicked();
    let sandbox = "Remove the sandbox sign-in of Claude Code?";
    explains_revoking(&ui.dialog(sandbox));
    ui.answer(sandbox, "Remove");
    wait("no leftover", || (!ui.has(LEFTOVER.0)).then_some(()));
    ui.row("Claude Code", "Anthropic · Not installed");
    assert_eq!(logouts(ui), removed + 1);

    // Both at once, first with a keyring that refuses.
    for keeps in [true, false] {
        ui.write("sandbox-claude", "");
        ui.install_claude();
        ui.answer("Install Claude Code?", "Install");
        ui.row("Claude Code", "Sign in for terminal use");
        ui.expand("Claude Code");
        if keeps {
            ui.write("sandbox-keeps", "");
        }
        ui.click_client("Remove…");
        ui.answer(heading, "Remove");
        if keeps {
            let failure = ui.dialog("Could Not Remove the Sandbox Sign-In");
            assert!(failure.body().starts_with("Claude Code was removed. "));
            ui.answer("Could Not Remove the Sandbox Sign-In", "Close");
            ui.row(LEFTOVER.0, LEFTOVER.1);
            ui.delete("sandbox-keeps");
        } else {
            ui.row("Claude Code", "Anthropic · Not installed");
            assert!(!ui.has(LEFTOVER.0));
            assert_eq!(logouts(ui), removed + 2);
        }
    }

    // Nothing to offer without a sandbox sign-in.
    ui.install_claude();
    ui.answer("Install Claude Code?", "Install");
    ui.row("Claude Code", "Sign in for terminal use");
    // Let the check for an update finish. The next part counts every use of npm.
    wait("version check", || {
        let log = ui.log("npm/log");
        log.lines().last()?.starts_with("dist-tag").then_some(())
    });
    ui.expand("Claude Code");
    ui.click_client("Remove…");
    let dialog = ui.dialog(heading);
    assert!(find(&dialog, &|_: &gtk::CheckButton| true).is_none());
    ui.answer(heading, "Remove");
    ui.row("Claude Code", "Anthropic · Not installed");
    // The next part starts with one.
    ui.write("sandbox-claude", "");
}

/// The clients that "Answer With" offers.
fn choices(ui: &Ui) -> Vec<String> {
    let row = find(&ui.window, &|row: &adw::ComboRow| {
        row.title() == "Answer With"
    })
    .unwrap();
    let model = row.model().and_downcast::<gtk::StringList>().unwrap();
    (0..model.n_items())
        .map(|i| model.string(i).unwrap().into())
        .collect()
}

fn codex_install(ui: &Ui) {
    let codex = ui.row("Codex", "OpenAI · Not installed");
    wait("Install Codex", || button(&codex, "Install…")).emit_clicked();
    let heading = "Install Codex?";
    let dialog = ui.dialog(heading);
    assert!(text(&dialog, "@openai/codex"));
    assert!(text(&dialog, "0.180.0"));
    ui.answer(heading, "Install");
    let row = ui.row("Codex", "Sign in for terminal use");
    assert!(has_icon(&row));
    ui.expand("Codex");
    ui.row("Sandbox Sign-In", NEEDED);
    // No implicit selection or sign-in when adding a second client.
    assert_eq!(choices(ui), ["None", "Claude Code"]);
    ui.click_client("Remove…");
    ui.answer("Remove Codex?", "Remove");
    ui.row("Codex", "OpenAI · Not installed");
}

fn foreign_copies(ui: &Ui) {
    let before = ui.log("npm/log");
    let reopen = || {
        ui.open("about");
        ui.open("ai");
    };
    let copy = |path: &str| {
        let path = ui.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(std::env::var_os("A5OS_FAKE_CLIENT").unwrap(), path).unwrap();
    };
    copy(".local/share/claude/versions/2.1.300");
    ui.write(".fake/claude/version", "2.1.300");
    ui.write(".fake/claude/signed-in", "");
    fs::create_dir_all(ui.path(".local/bin")).unwrap();
    std::os::unix::fs::symlink(
        ui.path(".local/share/claude/versions/2.1.300"),
        ui.path(".local/bin/claude"),
    )
    .unwrap();
    reopen();
    ui.row(
        "Claude Code",
        "Update needed for Lumen answers · 2.1.300 · Updates itself",
    );
    ui.expand("Claude Code");
    ui.row(
        "Update Claude Code in a terminal",
        "~/.local/bin/claude update",
    );
    let own = find(&ui.window, &|actions: &adw::WrapBox| actions.is_mapped()).unwrap();
    assert!(button(&own, "Remove…").is_none());
    capture("too-old");
    ui.write(".fake/claude/version", "2.1.400");
    copy("bin/codex");
    ui.write(".fake/codex/hang", "");
    reopen();
    ui.row("Claude Code", "Signed in · 2.1.400 · Updates itself");
    ui.row("Codex", "Did not respond");
    capture("other-copies");
    ui.delete(".fake/codex/hang");
    ui.write(".fake/codex/signed-in", "");
    reopen();
    ui.row("Codex", "Signed in · 0.180.0");
    ui.expand("Codex");
    // Two expanded clients have the same switches. Close the first.
    let claude = find(&ui.window, &|row: &adw::ExpanderRow| {
        row.is_mapped() && row.title() == "Claude Code"
    });
    claude.unwrap().set_expanded(false);
    spin(Duration::from_millis(300));
    ui.row("Sandbox Sign-In", NEEDED);
    assert_eq!(choices(ui), ["None", "Claude Code"]);
    ui.click("Sign In");
    ui.row(
        "Sandbox Sign-In",
        "Signed in for Lumen and sandboxed workspaces",
    );
    assert_eq!(choices(ui), ["None", "Claude Code", "Codex"]);
    // The sandbox does not use the person's own sign-in.
    ui.delete(".fake/codex/signed-in");
    reopen();
    ui.row("Codex", "Sign in for terminal use");
    assert_eq!(choices(ui), ["None", "Claude Code", "Codex"]);
    ui.write(".fake/codex/signed-in", "");
    ui.delete("usr/lib/a5os/agent-sandbox");
    reopen();
    ui.row("Codex", "Signed in · 0.180.0");
    ui.expand("Codex");
    ui.row("Sandbox Sign-In", NO_SANDBOX);
    // Both have a sign-in, as the person and for the sandbox. Without the
    // sandbox itself, only the saved choice stays, with the reason.
    assert_eq!(choices(ui), ["None", "Claude Code"]);
    ui.row("Answer With", "The A5OS sandbox is missing");
    capture_styles(ui, "no-sandbox");
    switch(ui, "Activity", false).set_active(true);
    ui.answer("Connect Activity?", "Connect");
    ui.row("Activity", "Approve in Codex with /hooks");
    capture("codex");
    ui.delete("bin/codex");
    ui.delete(".local/bin/claude");
    reopen();
    ui.row("Claude Code", "Anthropic · Not installed");
    // Only the helper knows about its sign-ins, and it is gone here.
    assert!(!ui.has(LEFTOVER.0));
    // Nothing on this page may contact npm for a copy A5OS does not manage.
    let log = ui.log("npm/log");
    assert_eq!(&log[..before.len()], before);
    assert_eq!(&log[before.len()..], "", "npm ran for a foreign copy");
}

/// A crash is the hardest case, since no code in Settings runs then.
fn stops_with_settings(ui: &Ui) {
    ui.delete("npm/helper");
    ui.write("npm/slow", "");
    let mut settings = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "ai::tests::install_until_killed", "--ignored"])
        .spawn()
        .unwrap();
    let helper = ui.slow_helper();
    settings.kill().unwrap();
    settings.wait().unwrap();
    gone(&helper);
    wait("deleted staging folder", || {
        let mut clients = fs::read_dir(ui.path(".local/share/a5os/agent-tools/clients")).ok()?;
        clients.next().is_none().then_some(())
    });
    ui.delete("npm/slow");
}

#[test]
#[ignore = "started by ai_page"]
fn install_until_killed() {
    let ui = Ui::new();
    ui.install_claude();
    ui.answer("Install Claude Code?", "Install");
    spin(Duration::from_secs(20));
}

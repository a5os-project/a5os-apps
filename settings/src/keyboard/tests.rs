//! Drive the page with real key presses in the private session of
//! tests/keyboard.sh. Layout names come from the installed xkb-data.
use super::{
    SCHEMA, SWITCH_KEY, SWITCH_SCHEMA,
    sources::{Source, ibus, xkb},
};
use crate::desktop::tests::find;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

fn spin(time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wait<T>(label: &str, get: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = get() {
            return value;
        }
        if start.elapsed() > Duration::from_secs(5) {
            capture("timeout");
            panic!("Timed out waiting for {label}");
        }
        spin(Duration::from_millis(3));
    }
}

fn check(label: &str, test: impl Fn() -> bool) {
    wait(label, || test().then_some(()));
}

/// Real input through the X server, so focus and shortcuts are part of the test.
fn xdotool(args: &[&str]) {
    spin(Duration::from_millis(30));
    // Keep the interface running while the keys arrive.
    let child = RefCell::new(Command::new("xdotool").args(args).spawn().unwrap());
    check("xdotool", || {
        let status = child.borrow_mut().try_wait().unwrap();
        status.is_some_and(|status| status.success())
    });
    spin(Duration::from_millis(30));
}

fn key(name: &str) {
    xdotool(&["key", "--clearmodifiers", name]);
}

fn write(text: &str) {
    xdotool(&["type", "--delay", "8", text]);
}

fn capture(name: &str) {
    if let Some(folder) = std::env::var_os("A5OS_CAPTURES") {
        spin(Duration::from_millis(120));
        let file = PathBuf::from(folder).join(format!("{name}.png"));
        let args = ["-window", "root"];
        let status = Command::new("import").args(args).arg(file).status();
        assert!(status.unwrap().success());
    }
}

struct Ui {
    window: gtk::Window,
    prefs: gio::Settings,
}

impl Ui {
    fn sources(&self) -> Vec<Source> {
        self.prefs.get("sources")
    }

    fn recent(&self) -> Vec<Source> {
        self.prefs.get("mru-sources")
    }

    fn row(&self, title: &str) -> Option<adw::ActionRow> {
        find(&self.window, &|row: &adw::ActionRow| {
            row.is_mapped() && row.title() == title
        })
    }

    fn button(&self, label: &str) -> Option<gtk::Button> {
        find(&self.window, &|button: &gtk::Button| {
            button.is_mapped() && button.label().as_deref() == Some(label)
        })
    }

    fn focused(&self) -> Option<gtk::Widget> {
        gtk::prelude::RootExt::focus(&self.window)
    }

    fn focused_row(&self) -> String {
        self.focused()
            .and_then(|widget| {
                widget
                    .downcast_ref::<adw::ActionRow>()
                    .cloned()
                    .or_else(|| {
                        widget
                            .ancestor(adw::ActionRow::static_type())?
                            .downcast()
                            .ok()
                    })
            })
            .map_or(String::new(), |row| row.title().into())
    }

    fn expect(&self, label: &str, sources: &[Source], focus: &str) {
        let start = Instant::now();
        while self.sources() != sources || self.focused_row() != focus {
            if start.elapsed() > Duration::from_secs(5) {
                capture("timeout");
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{label}: {:?}, focus on {:?}",
                self.sources(),
                self.focused_row()
            );
            spin(Duration::from_millis(3));
        }
    }

    /// Reach a control with Tab alone.
    fn tab_to(&self, label: &str) {
        for _ in 0..40 {
            if self.focused().is_some_and(|widget| {
                widget
                    .downcast_ref::<gtk::Button>()
                    .is_some_and(|button| button.label().as_deref() == Some(label))
            }) {
                return;
            }
            key("Tab");
        }
        capture("timeout");
        panic!("Tab never reached {label}");
    }

    fn dialog(&self) -> Option<adw::Dialog> {
        find(&self.window, &|dialog: &adw::Dialog| {
            dialog.is_mapped() && dialog.title() == "Add Layout"
        })
    }

    fn open_dialog(&self) -> adw::Dialog {
        self.tab_to("Add…");
        key("Return");
        let dialog = wait("the Add dialog", || self.dialog());
        check("focus in the search", || {
            self.focused()
                .is_some_and(|widget| widget.ancestor(gtk::SearchEntry::static_type()).is_some())
        });
        dialog
    }

    fn results(&self, dialog: &adw::Dialog) -> u32 {
        find(dialog, &|_: &gtk::ListView| true)
            .and_then(|list| list.model())
            .map_or(0, |model| model.n_items())
    }

    /// The same state in every style and at both widths.
    fn capture_styles(&self, name: &str) {
        if std::env::var_os("A5OS_CAPTURES").is_none() {
            return;
        }
        let style = gio::Settings::new("org.gnome.desktop.interface");
        let access = gio::Settings::new("org.gnome.desktop.a11y.interface");
        for (width, size) in [(980, "normal"), (360, "narrow")] {
            self.window.set_default_size(width, 740);
            check("the window width", || {
                let split = find(&self.window, &|_: &adw::NavigationSplitView| true);
                split.is_some_and(|split| split.is_collapsed() == (width < 720))
            });
            for (look, scheme, contrast) in [
                ("light", "prefer-light", false),
                ("dark", "prefer-dark", false),
                ("contrast", "prefer-light", true),
            ] {
                style.set_string("color-scheme", scheme).unwrap();
                access.set_boolean("high-contrast", contrast).unwrap();
                capture(&format!("{name}-{size}-{look}"));
            }
            style.set_string("color-scheme", "prefer-light").unwrap();
            access.set_boolean("high-contrast", false).unwrap();
        }
        self.window.set_default_size(980, 740);
        spin(Duration::from_millis(150));
    }

    fn scroll_to_end(&self, end: bool) {
        let page = find(&self.window, &|p: &adw::PreferencesPage| p.is_mapped()).unwrap();
        let scroll = find(&page, &|_: &gtk::ScrolledWindow| true).unwrap();
        let position = scroll.vadjustment();
        spin(Duration::from_millis(50));
        position.set_value(if end { position.upper() } else { 0. });
    }
}

fn open(prefs: &gio::Settings) -> Ui {
    let app = adw::Application::builder()
        .application_id("org.a5os.Settings.Test")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    // The longest time in which the interface could not react.
    let (last, longest) = (Rc::new(Cell::new(Instant::now())), Rc::new(Cell::default()));
    let tick = glib::timeout_add_local(
        Duration::from_millis(1),
        glib::clone!(
            #[strong]
            longest,
            move || {
                let pause = last.replace(Instant::now()).elapsed();
                longest.set(Duration::max(longest.get(), pause));
                glib::ControlFlow::Continue
            }
        ),
    );
    let start = Instant::now();
    crate::activate(&app, crate::activation::section("input-sources", None));
    let ui = Ui {
        window: app.active_window().unwrap(),
        prefs: prefs.clone(),
    };
    let shown = start.elapsed();
    wait("the list", || ui.row("English (US)"));
    println!(
        "Window and page built in {shown:?}, layouts listed after {:?}, longest pause {:?}",
        start.elapsed(),
        longest.get()
    );
    tick.remove();
    // The application must outlive the window.
    std::mem::forget(app);
    ui
}

#[test]
#[ignore = "requires tests/keyboard.sh and its private session"]
fn keyboard_page() {
    assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(home.join("ibus").exists(), "run through tests/keyboard.sh");
    crate::styles();
    gio::Settings::new("org.gnome.desktop.interface")
        .set_boolean("enable-animations", false)
        .unwrap();
    let prefs = gio::Settings::new(SCHEMA);
    let odd = ("future".to_owned(), "x+y".to_owned());
    let (us, dk, de, pinyin) = (xkb("us"), xkb("dk"), xkb("de"), ibus("libpinyin"));
    let start = [us.clone(), odd.clone(), dk.clone()];
    prefs.set("sources", &start[..]).unwrap();
    prefs
        .set("mru-sources", &[dk.clone(), us.clone()][..])
        .unwrap();
    let ui = open(&prefs);

    // An unknown entry is shown and explained. The system layout is listed.
    let unknown = ui.row("x+y").unwrap();
    assert!(unknown.subtitle().unwrap().starts_with("Not recognized"));
    let system = wait("the system keyboard", || {
        ui.row("System Keyboard")
            .filter(|row| row.subtitle().as_deref() == Some("Danish"))
    });
    assert!(!system.is_activatable());
    assert!(ui.row("Password prompts still use Danish").is_none());
    assert!(ui.button("Undo").is_none());
    ui.capture_styles("page");
    ui.scroll_to_end(true);
    ui.capture_styles("page-end");
    ui.scroll_to_end(false);

    // Search by country, step into the list and add the first match.
    let dialog = ui.open_dialog();
    let all = ui.results(&dialog);
    assert!(all > 400, "{all} results");
    // Enter before a search must not add whatever comes first.
    key("Return");
    assert!(ui.dialog().is_some());
    ui.capture_styles("add");
    write("germany");
    check("fewer results", || (1..all).contains(&ui.results(&dialog)));
    ui.capture_styles("add-search");
    key("Down");
    key("Return");
    let added = [us.clone(), odd.clone(), dk.clone(), de.clone()];
    ui.expect("add German", &added, "German");
    assert_eq!(ui.recent(), [dk.clone(), us.clone()]);

    // Moving it to the top also makes it start the next session.
    key("alt+Up");
    ui.expect(
        "move up",
        &[us.clone(), odd.clone(), de.clone(), dk.clone()],
        "German",
    );
    assert_eq!(ui.recent(), [dk.clone(), us.clone()]);
    key("alt+Up");
    key("alt+Up");
    let moved = [de.clone(), us.clone(), odd.clone(), dk.clone()];
    ui.expect("move to the top", &moved, "German");
    assert_eq!(ui.recent(), moved);
    key("alt+Up");
    ui.expect("stay at the top", &moved, "German");

    // Removing the system's layout warns and offers it again.
    key("End");
    check("the last row", || ui.focused_row() == "Danish");
    key("Delete");
    let without = [de.clone(), us.clone(), odd.clone()];
    ui.expect("remove Danish", &without, "x+y");
    assert_eq!(ui.recent(), without);
    check("the warning", || {
        ui.row("Password prompts still use Danish").is_some()
    });
    ui.capture_styles("warning");
    key("ctrl+z");
    ui.expect("undo the removal", &moved, "German");
    assert_eq!(ui.recent(), moved);
    check("no warning", || {
        ui.row("Password prompts still use Danish").is_none()
    });
    key("End");
    key("Delete");
    ui.expect("remove again", &without, "x+y");
    ui.tab_to("Add to List");
    key("space");
    ui.expect("add it back", &moved, "Danish");

    // A method whose package lists its engines on request.
    ui.open_dialog();
    write("pinyin");
    key("Return");
    let mut list = moved.to_vec();
    list.push(pinyin.clone());
    ui.expect("add Pinyin", &list, "Chinese (Intelligent Pinyin)");
    let row = ui.row("Chinese (Intelligent Pinyin)").unwrap();
    assert_eq!(row.subtitle().as_deref(), Some("Input method"));

    // What is not installed comes with instructions. Escape steps back.
    let dialog = ui.open_dialog();
    write("hangul");
    key("Return");
    let command = wait("the instructions", || {
        find(&ui.window, &|label: &gtk::Label| {
            label.is_mapped() && label.label() == "sudo apt install ibus-hangul"
        })
    });
    ui.capture_styles("missing");
    key("Escape");
    check("instructions closed", || !command.is_mapped());
    assert!(ui.dialog().is_some());
    // An entry that is already in the list stays there once.
    key("ctrl+a");
    write("danish");
    key("Return");
    assert!(ui.dialog().is_some());
    key("ctrl+a");
    write("klingon base");
    check("no results", || ui.results(&dialog) == 0);
    capture("add-empty");
    key("Escape");
    check("everything again", || ui.results(&dialog) == all);
    key("Escape");
    check("dialog closed", || ui.dialog().is_none());
    assert_eq!(ui.sources(), list);

    // The menu of a row has the same actions and opens the layout viewer.
    ui.row("German").unwrap().grab_focus();
    key("Return");
    let menu = wait("the menu", || {
        find(&ui.window, &|menu: &gtk::PopoverMenu| menu.is_mapped())
    });
    capture("menu");
    // Its first item is Show Layout, and it already has the focus.
    key("Return");
    check("the layout viewer", || {
        std::fs::read_to_string(home.join("viewed")).is_ok_and(|text| text == "de\n")
    });
    check("menu closed", || !menu.is_mapped());

    // Another program's change shows up and ends the undo history.
    assert!(ui.button("Undo").is_some());
    prefs
        .set("sources", &[odd.clone(), us.clone()][..])
        .unwrap();
    check("the new list", || ui.row("German").is_none());
    assert!(ui.button("Undo").is_none());
    // Let the page first return the focus to the position it had.
    spin(Duration::from_millis(100));
    assert_eq!(ui.focused_row(), "x+y");
    // US is the last one that works, so only the unknown entry can go.
    ui.row("English (US)").unwrap().grab_focus();
    key("Delete");
    ui.expect(
        "keep the last layout",
        &[odd.clone(), us.clone()],
        "English (US)",
    );
    key("Up");
    key("Delete");
    ui.expect(
        "remove the unknown",
        std::slice::from_ref(&us),
        "English (US)",
    );
    key("Delete");
    ui.expect(
        "keep the only one",
        std::slice::from_ref(&us),
        "English (US)",
    );
    // An input method that has been uninstalled stays in the list.
    prefs
        .set("sources", &[us.clone(), ibus("hangul")][..])
        .unwrap();
    let row = wait("Hangul", || ui.row("Korean (Hangul)"));
    assert!(row.subtitle().unwrap().starts_with("Not installed"));
    capture("uninstalled");

    // An empty list means the system's layout until the first change.
    prefs.reset("sources");
    check("the system layout", || ui.row("Danish").is_some());
    ui.open_dialog();
    write("us+intl");
    key("Return");
    ui.expect(
        "add to the system layout",
        &[dk.clone(), xkb("us+intl")],
        "English (US, intl., with dead keys)",
    );
    key("ctrl+z");
    check("empty again", || ui.sources().is_empty());

    // Options keep what they do not offer.
    let combo =
        |title: &str| find(&ui.window, &|row: &adw::ComboRow| row.title() == title).unwrap();
    let options = || prefs.get::<Vec<String>>("xkb-options");
    prefs
        .set("xkb-options", &["grp:alt_shift_toggle", "caps:hyper"][..])
        .unwrap();
    let caps = combo("Caps Lock Key");
    assert_eq!(caps.selected(), 4);
    combo("Compose Key").set_selected(1);
    check("Compose", || {
        options() == ["grp:alt_shift_toggle", "caps:hyper", "compose:ralt"]
    });
    // Choosing one of the names also drops "Custom" from them.
    caps.set_selected(1);
    check("Caps Lock", || {
        options() == ["grp:alt_shift_toggle", "compose:ralt", "ctrl:nocaps"]
    });
    assert_eq!((caps.selected(), caps.model().unwrap().n_items()), (1, 4));
    prefs.reset("xkb-options");
    assert_eq!((caps.selected(), combo("Compose Key").selected()), (0, 0));
    let window = find(&ui.window, &|row: &adw::SwitchRow| {
        row.title() == "Separate Layout for Each Window"
    });
    window.unwrap().set_active(true);
    assert!(prefs.boolean("per-window"));

    // The shortcut is shown as in the guide and leads to its page.
    let keys = gio::Settings::new(SWITCH_SCHEMA);
    keys.set_strv(SWITCH_KEY, ["<Super><Shift>space", "XF86Keyboard"])
        .unwrap();
    let switch = ui.row("Switch to the Next Layout").unwrap();
    assert_eq!(switch.subtitle().as_deref(), Some("Super+Shift+Space"));
    keys.set_strv(SWITCH_KEY, Vec::<&str>::new()).unwrap();
    assert_eq!(switch.subtitle().as_deref(), Some("No shortcut set"));
    switch.grab_focus();
    key("Return");
    check("the Shortcuts page", || {
        find(&ui.window, &|page: &adw::NavigationPage| {
            page.is_mapped() && page.title() == "Shortcuts"
        })
        .is_some()
    });
}

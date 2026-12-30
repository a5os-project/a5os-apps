use crate::widgets::*;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn privacy(page: &adw::PreferencesPage) {
    let alerts = group(page, "Notifications");
    if let Some(prefs) = settings(
        &alerts,
        "org.gnome.desktop.notifications",
        &["show-banners", "show-in-lock-screen"],
    ) {
        switch(
            &alerts,
            &prefs,
            "show-banners",
            "Notification Banners",
            "Show a banner when a notification arrives",
        );
        switch(
            &alerts,
            &prefs,
            "show-in-lock-screen",
            "Lock Screen Notifications",
            "Show notifications when the screen is locked",
        );
    }
    for (title, schema, rows) in [
        (
            "History",
            "org.gnome.desktop.privacy",
            &[
                ("remember-recent-files", "Remember Recent Files"),
                ("remember-app-usage", "Remember Frequently Used Apps"),
                (
                    "remove-old-temp-files",
                    "Automatically Remove Old Temporary Files",
                ),
            ][..],
        ),
        (
            "Device Access",
            "org.gnome.desktop.privacy",
            &[
                ("disable-camera", "Block Camera Access"),
                ("disable-microphone", "Block Microphone Access"),
            ][..],
        ),
        (
            "Location",
            "org.gnome.system.location",
            &[("enabled", "Location Services")][..],
        ),
        (
            "Screen Lock",
            "org.gnome.desktop.screensaver",
            &[("lock-enabled", "Lock After Screen Blanks")][..],
        ),
    ] {
        let controls = group(page, title);
        let keys = rows.iter().map(|r| r.0).collect::<Vec<_>>();
        if let Some(prefs) = settings(&controls, schema, &keys) {
            for &(key, label) in rows {
                switch(&controls, &prefs, key, label, "");
            }
        }
    }
}

pub fn system(page: &adw::PreferencesPage) {
    let people = group(page, "Accounts");
    info(
        &people,
        "Current Account",
        &glib::user_name().to_string_lossy(),
    );
    launch(
        &people,
        "Change Password",
        "Use the secure system prompt in Terminal",
        "/usr/bin/ghostty",
        &["--gtk-single-instance=false", "-e", "/usr/bin/passwd"],
    );
    launch(
        &people,
        "Online Accounts",
        "Connect calendars, mail and cloud storage",
        "/usr/bin/gnome-online-accounts-gtk",
        &[],
    );
    let clock = group(page, "Clock");
    if let Some(prefs) = settings(
        &clock,
        "org.gnome.desktop.interface",
        &[
            "clock-show-weekday",
            "clock-show-date",
            "clock-show-seconds",
        ],
    ) {
        switch(&clock, &prefs, "clock-show-weekday", "Show Weekday", "");
        switch(&clock, &prefs, "clock-show-date", "Show Date", "");
        switch(&clock, &prefs, "clock-show-seconds", "Show Seconds", "");
    }
    let access = group(page, "Accessibility");
    if let Some(prefs) = settings(
        &access,
        "org.gnome.desktop.a11y.interface",
        &["high-contrast", "reduced-motion"],
    ) {
        switch(&access, &prefs, "high-contrast", "High Contrast", "");
        reduce_motion(&access, &prefs);
    }
    if let Some(prefs) = settings(
        &access,
        "org.gnome.desktop.a11y.applications",
        &["screen-keyboard-enabled", "screen-reader-enabled"],
    ) {
        switch(
            &access,
            &prefs,
            "screen-keyboard-enabled",
            "On-Screen Keyboard",
            "",
        );
        switch(
            &access,
            &prefs,
            "screen-reader-enabled",
            "Screen Reader",
            "",
        );
    }
}

// This key names a preference, which a switch cannot bind to directly.
fn reduce_motion(group: &adw::PreferencesGroup, prefs: &gio::Settings) {
    let row = adw::SwitchRow::builder().title("Reduce Motion").build();
    prefs
        .bind("reduced-motion", &row, "active")
        .mapping(|value, _| Some((value.str()? == "reduce").to_value()))
        .set_mapping(|value, _| {
            let on = value.get::<bool>().ok()?;
            Some(if on { "reduce" } else { "no-preference" }.to_variant())
        })
        .build();
    group.add(&row);
}

mod packagekit;
mod updates;
pub use updates::updates;

pub fn developer(page: &adw::PreferencesPage) {
    let tools = group(page, "Development Tools");
    tools.set_description(Some("Programs found in the system binary directory"));
    for (title, names) in [
        (
            "Compilers and Runtimes",
            &["rustc", "cargo", "clang", "go", "node", "python3"][..],
        ),
        (
            "Terminal and Utilities",
            &["ghostty", "git", "podman", "sculta"][..],
        ),
    ] {
        let installed = names
            .iter()
            .filter(|name| Path::new("/usr/bin").join(name).is_file())
            .copied()
            .collect::<Vec<_>>();
        info(
            &tools,
            title,
            &if installed.is_empty() {
                "None detected".to_string()
            } else {
                installed.join("  ·  ")
            },
        );
    }
    let agents = group(page, "Agent Workspaces");
    agents.set_description(Some(
        "Run these commands in a terminal. Workspaces share your file permissions.",
    ));
    for (title, command) in [
        ("Check workstation health", "agent-doctor"),
        ("Start a separate checkout", "agent-worktree NAME"),
        ("Limit a build’s resource use", "agent-job COMMAND"),
        ("List running workspaces", "agent-list"),
        (
            "Read the local guide",
            "less /usr/share/doc/a5os-desktop/agents.md",
        ),
    ] {
        let row = info(&agents, title, command);
        let copy = a5os_ui::button("edit-copy-symbolic", "Copy command");
        copy.set_valign(gtk::Align::Center);
        copy.add_css_class("flat");
        copy.connect_clicked(move |button| button.clipboard().set_text(command));
        row.add_suffix(&copy);
    }
}

fn field(text: &str, name: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().to_owned())
}

pub fn about(page: &adw::PreferencesPage) {
    let identity = group(page, "");
    let brand = gtk::Image::builder()
        .pixel_size(64)
        .halign(gtk::Align::Center)
        .margin_top(18)
        .build();
    brand.update_property(&[gtk::accessible::Property::Label("A5OS")]);
    let prefs = gtk::gio::Settings::new("org.gnome.desktop.interface");
    let style = adw::StyleManager::default();
    let refresh = glib::clone!(
        #[weak]
        brand,
        move |prefs: &gtk::gio::Settings, style: &adw::StyleManager| {
            let name = prefs.string("accent-color");
            let dark = style.is_dark();
            let color = a5os_ui::ACCENTS
                .iter()
                .find(|(key, _, _)| *key == name.as_str())
                .map(|&(_, day, dusk)| if dark { dusk } else { day })
                .unwrap_or(if dark { "#ff9566" } else { "#a23e0c" });
            let svg = include_str!("../data/wordmark.svg")
                .replace("#fff5ec", if dark { "#fff5ec" } else { "#17171f" })
                .replace("#ff9566", color);
            brand.set_paintable(Some(&gtk::Svg::from_bytes(&glib::Bytes::from_owned(svg))));
        }
    );
    refresh(&prefs, &style);
    let update = refresh.clone();
    prefs.connect_changed(
        Some("accent-color"),
        glib::clone!(
            #[weak]
            style,
            move |prefs, _| update(prefs, &style)
        ),
    );
    let handler = style.connect_dark_notify(move |style| refresh(&prefs, style));
    let handler = std::cell::Cell::new(Some(handler));
    brand.connect_destroy(move |_| {
        if let Some(id) = handler.take() {
            style.disconnect(id);
        }
    });
    identity.add(&brand);
    identity.add(
        &gtk::Label::builder()
            .label("Horizon")
            .css_classes(["dim-label"])
            .margin_bottom(8)
            .build(),
    );
    let software = group(page, "Software");
    info(&software, "Operating System", "A5OS Horizon");
    if let Some(base) = fs::read_to_string("/etc/debian_version")
        .ok()
        .and_then(|version| base_name(&version))
    {
        info(&software, "Based On", &base);
    }
    if let Ok(kernel) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        info(&software, "Linux Kernel", kernel.trim());
    }
    let device = group(page, "Hardware");
    info(&device, "Architecture", std::env::consts::ARCH);
    if let Some(cpu) = fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| field(&s, "model name"))
    {
        info(
            &device,
            "Processor",
            &format!("{cpu} × {}", glib::num_processors()),
        );
    }
    if let Some(kib) = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| field(&s, "MemTotal"))
        .and_then(|s| s.strip_suffix(" kB")?.parse::<u64>().ok())
    {
        info(
            &device,
            "Usable Memory",
            &format!("{:.1} GiB", kib as f64 / 1048576.),
        );
    }
    let cards = graphics(Path::new("/sys/bus/pci/devices"));
    for card in &cards {
        info(&device, "Graphics", &card.summary());
    }
    if cards.iter().any(Graphics::needs_review) {
        launch(
            &device,
            "NVIDIA Driver",
            "Install or check the driver in Terminal",
            "/usr/bin/ghostty",
            &[
                "--gtk-single-instance=false",
                "-e",
                "/usr/bin/python3",
                "-I",
                "/usr/share/a5os/nvidia.py",
                "review",
            ],
        );
    }
}

// Debian testing names both suites here, a release has its number.
fn base_name(version: &str) -> Option<String> {
    let version = version.trim().trim_end_matches("/sid");
    (!version.is_empty()).then(|| format!("Debian {version}"))
}

struct Graphics {
    vendor: String,
    driver: Option<String>,
}

impl Graphics {
    fn summary(&self) -> String {
        let vendor = match self.vendor.as_str() {
            "0x10de" => "NVIDIA",
            "0x1002" => "AMD",
            "0x8086" => "Intel",
            _ => "Graphics device",
        };
        match &self.driver {
            Some(driver) => format!("{vendor}  ·  {driver} driver"),
            None => format!("{vendor}  ·  No driver in use"),
        }
    }

    fn needs_review(&self) -> bool {
        self.vendor == "0x10de" && !matches!(self.driver.as_deref(), Some("nvidia" | "vfio-pci"))
    }
}

fn graphics(root: &Path) -> Vec<Graphics> {
    let read = |path: PathBuf| {
        fs::read_to_string(path)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let mut devices = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|device| read(device.join("class")).starts_with("0x03"))
        .collect::<Vec<_>>();
    devices.sort();
    devices
        .iter()
        .map(|device| Graphics {
            vendor: read(device.join("vendor")),
            driver: fs::read_link(device.join("driver"))
                .ok()
                .and_then(|link| Some(link.file_name()?.to_str()?.to_owned())),
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Runs with the other bindings, which need a private display.
    pub(crate) fn reduce_motion_binding() {
        let page = adw::PreferencesPage::new();
        system(&page);
        let row = crate::desktop::tests::find(&page, &|row: &adw::SwitchRow| {
            row.title() == "Reduce Motion"
        })
        .unwrap();
        let prefs = gio::Settings::new("org.gnome.desktop.a11y.interface");
        assert!(!row.is_active());
        row.set_active(true);
        assert_eq!(prefs.string("reduced-motion"), "reduce");
        prefs.set_string("reduced-motion", "no-preference").unwrap();
        assert!(!row.is_active());
        prefs.set_string("reduced-motion", "reduce").unwrap();
        assert!(row.is_active());
        row.set_active(false);
        assert_eq!(prefs.string("reduced-motion"), "no-preference");
    }

    #[test]
    fn parse_proc_fields_by_exact_name() {
        assert_eq!(
            field("model : 1\nmodel name\t: Sample CPU\n", "model name").as_deref(),
            Some("Sample CPU")
        );
        assert_eq!(field("MemFree: 42 kB", "MemTotal"), None);
    }

    #[test]
    fn name_the_debian_base() {
        assert_eq!(base_name("forky/sid\n").as_deref(), Some("Debian forky"));
        assert_eq!(base_name("14.2\n").as_deref(), Some("Debian 14.2"));
        assert_eq!(base_name("\n"), None);
    }

    #[test]
    fn list_graphics_and_offer_the_nvidia_review() {
        let root = std::env::temp_dir().join(format!("a5os-graphics-{}", std::process::id()));
        for (slot, vendor, class, driver) in [
            ("0000:00:02.0", "0x8086", "0x030000", Some("i915")),
            ("0000:01:00.0", "0x10de", "0x030200", Some("nouveau")),
            ("0000:01:00.1", "0x10de", "0x040300", Some("snd_hda_intel")),
            ("0000:02:00.0", "0x10de", "0x030000", None),
        ] {
            let device = root.join(slot);
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("vendor"), format!("{vendor}\n")).unwrap();
            fs::write(device.join("class"), format!("{class}\n")).unwrap();
            if let Some(driver) = driver {
                std::os::unix::fs::symlink(
                    Path::new("../../drivers").join(driver),
                    device.join("driver"),
                )
                .unwrap();
            }
        }
        let cards = graphics(&root);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            cards.iter().map(Graphics::summary).collect::<Vec<_>>(),
            [
                "Intel  ·  i915 driver",
                "NVIDIA  ·  nouveau driver",
                "NVIDIA  ·  No driver in use",
            ]
        );
        assert_eq!(
            cards.iter().map(Graphics::needs_review).collect::<Vec<_>>(),
            [false, true, true]
        );
        for driver in ["nvidia", "vfio-pci"] {
            let card = Graphics {
                vendor: "0x10de".into(),
                driver: Some(driver.into()),
            };
            assert!(!card.needs_review());
        }
        assert!(graphics(&root).is_empty());
    }
}

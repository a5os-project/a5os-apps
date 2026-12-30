use crate::widgets::{group, launch};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{collections::HashSet, fs, path::Path, process::Command};

pub fn about(page: &adw::PreferencesPage) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    group(page, "").add(
        &adw::Clamp::builder()
            .maximum_size(445)
            .child(&content)
            .build(),
    );
    content.append(&wordmark());
    let title = gtk::Label::builder()
        .css_classes(["title-1"])
        .justify(gtk::Justification::Center)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .margin_top(12)
        .build();
    content.append(&title);
    let release = gtk::Label::builder()
        .label("A5OS Horizon")
        .css_classes(["a5os-muted"])
        .margin_top(2)
        .build();
    content.append(&release);

    let page = page.downgrade();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(Overview::read).await;
        let Some(page) = page.upgrade() else { return };
        let Ok(overview) = result else {
            title.set_label("Hardware information unavailable");
            return;
        };
        title.set_label(&overview.model);
        release.set_label(&overview.release);
        content.append(&specifications(&overview.rows));
        let caption = adw::ButtonContent::builder()
            .icon_name("edit-copy-symbolic")
            .label("Copy System Details")
            .build();
        let copy = gtk::Button::builder()
            .child(&caption)
            .halign(gtk::Align::Center)
            .margin_top(18)
            .build();
        let summary = overview.summary();
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&summary);
            caption.set_icon_name("object-select-symbolic");
            glib::timeout_add_seconds_local_once(
                2,
                glib::clone!(
                    #[weak]
                    caption,
                    move || {
                        caption.set_icon_name("edit-copy-symbolic");
                    }
                ),
            );
        });
        content.append(&copy);
        if overview.review {
            launch(
                &group(&page, ""),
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
    });
}

fn wordmark() -> gtk::Image {
    let brand = gtk::Image::builder()
        .pixel_size(64)
        .halign(gtk::Align::Center)
        .margin_top(18)
        .build();
    brand.update_property(&[gtk::accessible::Property::Label("A5OS")]);
    let prefs = gio::Settings::new("org.gnome.desktop.interface");
    let style = adw::StyleManager::default();
    let custom = a5os_appearance::settings();
    let refresh = glib::clone!(
        #[weak]
        brand,
        move |prefs: &gio::Settings, style: &adw::StyleManager, custom: Option<&gio::Settings>| {
            let name = prefs.string("accent-color");
            let dark = style.is_dark();
            let color = a5os_ui::ACCENTS
                .iter()
                .find(|(key, _, _)| *key == name.as_str())
                .map(|&(_, day, dusk)| if dark { dusk } else { day })
                .unwrap_or(if dark { "#ff9566" } else { "#a23e0c" });
            let tint = custom
                .and_then(|settings| a5os_appearance::active(prefs, settings))
                .map(|rgb| a5os_appearance::hex(a5os_appearance::readable(rgb, dark)));
            let svg = include_str!("../../data/wordmark.svg")
                .replace("#fff5ec", if dark { "#fff5ec" } else { "#17171f" })
                .replace("#ff9566", tint.as_deref().unwrap_or(color));
            brand.set_paintable(Some(&gtk::Svg::from_bytes(&glib::Bytes::from_owned(svg))));
        }
    );
    refresh(&prefs, &style, custom.as_ref());
    if let Some(settings) = &custom {
        settings.connect_changed(
            Some(a5os_appearance::KEY),
            glib::clone!(
                #[weak]
                prefs,
                #[weak]
                style,
                #[strong]
                refresh,
                move |custom, _| refresh(&prefs, &style, Some(custom))
            ),
        );
    }
    let update = refresh.clone();
    prefs.connect_changed(
        Some("accent-color"),
        glib::clone!(
            #[weak]
            style,
            #[strong]
            custom,
            move |prefs, _| update(prefs, &style, custom.as_ref())
        ),
    );
    let handler = style.connect_dark_notify(move |style| refresh(&prefs, style, custom.as_ref()));
    let handler = std::cell::Cell::new(Some(handler));
    brand.connect_destroy(move |_| {
        if let Some(id) = handler.take() {
            style.disconnect(id);
        }
    });
    brand
}

struct Spec {
    label: &'static str,
    value: String,
    detail: String,
}

impl Spec {
    fn new(label: &'static str, value: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            detail: detail.into(),
        }
    }
}

fn specifications(rows: &[Spec]) -> gtk::Grid {
    let grid = gtk::Grid::builder()
        .column_spacing(22)
        .margin_top(22)
        .css_classes(["card", "about-specifications"])
        .build();
    for (i, row) in rows.iter().enumerate() {
        let y = i as i32 * 2;
        if y != 0 {
            grid.attach(
                &gtk::Separator::new(gtk::Orientation::Horizontal),
                0,
                y - 1,
                2,
                1,
            );
        }
        let label = gtk::Label::builder()
            .label(row.label)
            .valign(gtk::Align::Start)
            .xalign(1.)
            .margin_top(9)
            .css_classes(["about-key"])
            .build();
        grid.attach(&label, 0, y, 1, 1);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_margin_top(9);
        text.set_margin_bottom(9);
        for (s, style) in [(&row.value, "heading"), (&row.detail, "about-detail")] {
            if s.is_empty() {
                continue;
            }
            let value = gtk::Label::builder()
                .label(s)
                .xalign(0.)
                .hexpand(true)
                .selectable(true)
                .focusable(false)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes([style])
                .build();
            value.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);
            text.append(&value);
        }
        grid.attach(&text, 1, y, 1, 1);
    }
    grid
}

struct Overview {
    model: String,
    release: String,
    rows: Vec<Spec>,
    review: bool,
}

impl Overview {
    fn read() -> Self {
        let model = computer_model(Path::new("/sys/class/dmi/id"))
            .or_else(|| read(Path::new("/sys/firmware/devicetree/base/model")))
            .unwrap_or_else(|| glib::host_name().to_string());
        let release = match (glib::os_info("ID"), glib::os_info("VERSION_ID")) {
            (Some(id), Some(version)) if id == "a5os" => format!("A5OS Horizon {version}"),
            _ => "A5OS Horizon".to_owned(),
        };
        let mut rows = vec![processor(
            &fs::read_to_string("/proc/cpuinfo").unwrap_or_default(),
        )];
        if let Ok(text) = fs::read_to_string("/proc/meminfo")
            && let Some(memory) = usable_memory(&text)
        {
            rows.push(Spec::new("Memory", memory, ""));
        }
        let cards = graphics(Path::new("/sys/bus/pci/devices"));
        for card in &cards {
            rows.push(Spec::new("Graphics", &card.model, card.driver_label()));
        }
        if let Some(volume) = system_volume() {
            rows.push(volume);
        }
        rows.push(Spec::new("Architecture", std::env::consts::ARCH, ""));
        if let Some(kernel) = read(Path::new("/proc/sys/kernel/osrelease")) {
            rows.push(Spec::new("Linux Kernel", kernel, ""));
        }
        Self {
            model,
            release,
            rows,
            review: cards.iter().any(Graphics::needs_review),
        }
    }

    fn summary(&self) -> String {
        let mut text = format!("{}\n{}", self.model, self.release);
        for row in &self.rows {
            text.push_str(&format!("\n{}: {}", row.label, row.value));
            if !row.detail.is_empty() {
                text.push_str(&format!(" ({})", row.detail));
            }
        }
        text
    }
}

fn read(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text
        .trim_matches('\0')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}

fn computer_model(root: &Path) -> Option<String> {
    let dmi = |key| {
        read(&root.join(key)).filter(|value| {
            !matches!(
                value.to_ascii_lowercase().as_str(),
                "to be filled by o.e.m."
                    | "default string"
                    | "system product name"
                    | "system manufacturer"
                    | "system version"
                    | "not specified"
                    | "unknown"
                    | "none"
            )
        })
    };
    let mut vendor = dmi("sys_vendor").unwrap_or_default();
    // Lenovo puts the machine type code in product_name and the model in product_version.
    let model = if vendor.eq_ignore_ascii_case("lenovo") {
        vendor = "Lenovo".into();
        dmi("product_version").or_else(|| dmi("product_name"))
    } else {
        dmi("product_name")
    }?;
    if vendor.is_empty() || model.to_lowercase().starts_with(&vendor.to_lowercase()) {
        Some(model)
    } else {
        Some(format!("{vendor} {model}"))
    }
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(name, value)| (name.trim() == key).then(|| value.trim()))
        .filter(|value| !value.is_empty())
}

fn processor(text: &str) -> Spec {
    let model = field(text, "model name")
        .or_else(|| field(text, "Hardware"))
        .or_else(|| field(text, "Processor"))
        .unwrap_or(std::env::consts::ARCH)
        .replace("(R)", "")
        .replace("(TM)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut cores = HashSet::new();
    let mut threads = 0;
    let mut complete = true;
    for cpu in text
        .split("\n\n")
        .filter(|cpu| field(cpu, "processor").is_some())
    {
        threads += 1;
        if let (Some(socket), Some(core)) = (field(cpu, "physical id"), field(cpu, "core id")) {
            cores.insert((socket, core));
        } else {
            complete = false;
        }
    }
    let count = |n, unit| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    let detail = if threads == 0 {
        String::new()
    } else if complete {
        format!(
            "{} · {}",
            count(cores.len(), "core"),
            count(threads, "thread")
        )
    } else {
        count(threads, "logical processor")
    };
    Spec::new("Processor", model, detail)
}

fn usable_memory(text: &str) -> Option<String> {
    let kib = field(text, "MemTotal")?
        .strip_suffix(" kB")?
        .parse::<u64>()
        .ok()?;
    (kib > 0).then(|| format!("{:.1} GiB usable", kib as f64 / 1048576.))
}

fn system_volume() -> Option<Spec> {
    let info = gio::File::for_path("/")
        .query_filesystem_info("filesystem::size,filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    let size = info.attribute_uint64("filesystem::size");
    let free = info.attribute_uint64("filesystem::free");
    if size == 0 || !info.has_attribute("filesystem::free") || free > size {
        return None;
    }
    Some(Spec::new(
        "Storage",
        format!("{} system volume", glib::format_size(size)),
        format!("{} free", glib::format_size(free)),
    ))
}

struct Graphics {
    model: String,
    vendor: String,
    driver: Option<String>,
}

impl Graphics {
    fn driver_label(&self) -> String {
        match &self.driver {
            Some(driver) => format!("{driver} driver"),
            None => "No driver in use".into(),
        }
    }

    fn needs_review(&self) -> bool {
        self.vendor == "0x10de" && !matches!(self.driver.as_deref(), Some("nvidia" | "vfio-pci"))
    }
}

fn graphics_model(device: &Path, vendor: &str) -> String {
    let database = Command::new("/usr/bin/udevadm")
        .args([
            "info",
            "--query=property",
            "--value",
            "--property=ID_MODEL_FROM_DATABASE",
        ])
        .arg(device)
        .output()
        .ok()
        .filter(|result| result.status.success())
        .and_then(|result| String::from_utf8(result.stdout).ok());
    model_name(vendor, database.as_deref().unwrap_or_default())
}

fn model_name(vendor: &str, description: &str) -> String {
    let name = match vendor {
        "0x10de" => "NVIDIA",
        "0x1002" => "AMD",
        "0x8086" => "Intel",
        _ => "",
    };
    let description = description.trim();
    // In PCI IDs a common format is AD104 [GeForce RTX 4070].
    let model = description
        .strip_suffix(']')
        .and_then(|s| s.rsplit_once('['))
        .map(|(_, s)| s)
        .filter(|s| {
            [
                "GeForce",
                "Quadro",
                "Radeon",
                "UHD Graphics",
                "HD Graphics",
                "Iris",
            ]
            .iter()
            .any(|prefix| s.starts_with(prefix))
        })
        .unwrap_or(description);
    match (name, model) {
        ("", "") => "Graphics device".to_owned(),
        (_, "") => name.to_owned(),
        _ if model.starts_with(name) => model.to_owned(),
        _ => format!("{name} {model}"),
    }
}

fn graphics(root: &Path) -> Vec<Graphics> {
    let mut devices = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|device| read(&device.join("class")).is_some_and(|class| class.starts_with("0x03")))
        .collect::<Vec<_>>();
    devices.sort();
    devices
        .iter()
        .map(|device| {
            let vendor = read(&device.join("vendor")).unwrap_or_default();
            Graphics {
                model: graphics_model(device, &vendor),
                vendor,
                driver: fs::read_link(device.join("driver"))
                    .ok()
                    .and_then(|link| Some(link.file_name()?.to_str()?.to_owned())),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_topology_from_logical_processor_count() {
        let cpu = processor(
            "processor: 0\nmodel name: Intel(R)   Core(TM) i7\nphysical id: 0\ncore id: 0\n\nprocessor: 1\nphysical id: 0\ncore id: 0\n\nprocessor: 2\nphysical id: 1\ncore id: 0\n",
        );
        assert_eq!(cpu.value, "Intel Core i7");
        assert_eq!(cpu.detail, "2 cores · 3 threads");
        let cpu = processor(
            "processor: 0\nphysical id: 0\ncore id: 0\n\nprocessor: 1\nHardware: ARM CPU",
        );
        assert_eq!(cpu.value, "ARM CPU");
        assert_eq!(cpu.detail, "2 logical processors");
        assert!(processor("").detail.is_empty());
    }

    #[test]
    fn memory_is_kernel_usable_capacity() {
        assert_eq!(
            usable_memory("MemTotal:    1572864 kB\nMemFree: 1 kB").as_deref(),
            Some("1.5 GiB usable")
        );
        assert_eq!(usable_memory("MemTotal: 256 GB"), None);
        assert_eq!(usable_memory("MemTotal: 0 kB"), None);
    }

    #[test]
    fn prefers_a_readable_product_name_and_skips_placeholders() {
        let root = std::env::temp_dir().join(format!("a5os-model-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("sys_vendor"), "LENOVO\n").unwrap();
        fs::write(root.join("product_name"), "30FR0022MT\n").unwrap();
        fs::write(root.join("product_version"), "ThinkStation P2 Tower\n").unwrap();
        assert_eq!(
            computer_model(&root).as_deref(),
            Some("Lenovo ThinkStation P2 Tower")
        );
        fs::write(root.join("sys_vendor"), "HP\n").unwrap();
        fs::write(root.join("product_name"), "HP Spectre\n").unwrap();
        assert_eq!(computer_model(&root).as_deref(), Some("HP Spectre"));
        fs::write(root.join("product_name"), "To Be Filled By O.E.M.\n").unwrap();
        assert_eq!(computer_model(&root), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn graphics_names_use_the_retail_model_when_known() {
        assert_eq!(
            model_name("0x10de", "AD104 [GeForce RTX 4070]\n"),
            "NVIDIA GeForce RTX 4070"
        );
        assert_eq!(
            model_name("0x8086", "Raptor Lake-S GT1 [UHD Graphics 770]"),
            "Intel UHD Graphics 770"
        );
        assert_eq!(model_name("0x1002", "AMD Radeon 780M"), "AMD Radeon 780M");
        assert_eq!(model_name("0x1234", "Virtual display"), "Virtual display");
        assert_eq!(model_name("", ""), "Graphics device");
    }

    #[test]
    fn parse_proc_fields_by_exact_name() {
        assert_eq!(
            field("model : 1\nmodel name\t: Sample CPU\n", "model name"),
            Some("Sample CPU")
        );
        assert_eq!(field("MemFree: 42 kB", "MemTotal"), None);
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
            cards
                .iter()
                .map(|card| format!("{}  ·  {}", card.model, card.driver_label()))
                .collect::<Vec<_>>(),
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
                model: "NVIDIA".into(),
                vendor: "0x10de".into(),
                driver: Some(driver.into()),
            };
            assert!(!card.needs_review());
        }
        assert!(graphics(&root).is_empty());
    }
}

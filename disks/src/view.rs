use crate::{
    Window,
    storage::{Drive, Request, Volume, clean},
};
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::rc::Rc;

fn bytes(size: u64) -> String {
    glib::format_size(size)
        .to_string()
        .replace(".0\u{a0}", "\u{a0}")
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .accessible_role(if matches!(class, "a5os-heading" | "a5os-section") {
            gtk::AccessibleRole::Heading
        } else {
            gtk::AccessibleRole::Label
        })
        .xalign(0.)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    l.set_has_tooltip(true);
    l.connect_query_tooltip(|label, _, _, _, tooltip| {
        if !label.layout().is_ellipsized() {
            return false;
        }
        tooltip.set_text(Some(&label.label()));
        true
    });
    l.add_css_class(class);
    l
}

pub fn sidebar_key(d: &Drive) -> (&str, &str, u64, &str, bool) {
    (&d.id, &d.name, d.size, &d.kind, d.removable)
}

pub fn sidebar_item(d: &Drive) -> gtk::Box {
    let row = gtk::Box::new(Horizontal, 12);
    row.add_css_class("disk-item");
    let icon = if d.removable {
        "drive-removable-media-symbolic"
    } else {
        "drive-harddisk-symbolic"
    };
    row.append(&gtk::Image::builder().icon_name(icon).pixel_size(18).build());
    let details = gtk::Box::new(Vertical, 2);
    details.append(&label(&d.name, "heading"));
    let kind = label(&format!("{}  ·  {}", bytes(d.size), d.kind), "a5os-muted");
    kind.add_css_class("a5os-caption");
    details.append(&kind);
    row.append(&details);
    row
}

// Each volume supplies a themed dot, rail and map segment. Keep colors in
// CSS so appearance changes and high contrast work without rebuilding a page.
fn marker(index: usize) -> gtk::Box {
    let dot = gtk::Box::new(Horizontal, 0);
    dot.add_css_class("disk-dot");
    dot.add_css_class(&format!("part{}", index % 4));
    dot.set_valign(Align::Center);
    dot.set_accessible_role(gtk::AccessibleRole::Presentation);
    dot
}

fn segment(
    width: f64,
    size: u64,
    count: usize,
    index: usize,
    offset: u64,
    length: u64,
) -> (f64, f64) {
    let min = 6_f64.min(width / (count.max(1) as f64 * 2.));
    let scale = (width - min * count as f64) / size.max(1) as f64;
    let x = offset as f64 * scale + index as f64 * min;
    let len = length as f64 * scale + min;
    (x, len)
}

// Preserve gaps in the partition table, even on a drive with no volumes.
fn map(d: &Drive, markers: &[gtk::Box]) -> gtk::DrawingArea {
    let bar = gtk::DrawingArea::builder()
        .accessible_role(gtk::AccessibleRole::Presentation)
        .content_height(16)
        .css_classes(["disk-map"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    let parts: Vec<_> = d
        .volumes
        .iter()
        .zip(markers)
        .map(|(v, dot)| {
            (
                v.offset,
                v.size,
                dot.clone(),
                format!("{} · {}", v.name, bytes(v.size)),
            )
        })
        .collect();
    let size = d.size;
    let parts = Rc::new(parts);
    let spans = parts.clone();
    bar.set_draw_func(move |_, c, width, height| {
        for (index, (offset, length, dot, _)) in spans.iter().enumerate() {
            let (x, len) = segment(width.into(), size, spans.len(), index, *offset, *length);
            let color = dot.color();
            c.set_source_rgba(
                color.red().into(),
                color.green().into(),
                color.blue().into(),
                color.alpha().into(),
            );
            let gap = if index + 1 == spans.len() {
                0.
            } else {
                2_f64.min(len * 0.25)
            };
            c.rectangle(x, 0., len - gap, height.into());
            let _ = c.fill();
        }
    });
    bar.set_has_tooltip(true);
    bar.connect_query_tooltip(move |bar, x, _, _, tooltip| {
        for (index, (offset, length, _, name)) in parts.iter().enumerate() {
            let (start, len) = segment(
                bar.width().into(),
                size,
                parts.len(),
                index,
                *offset,
                *length,
            );
            if (start..start + len).contains(&f64::from(x)) {
                tooltip.set_text(Some(name));
                return true;
            }
        }
        false
    });
    bar
}

impl Window {
    fn button(self: &Rc<Self>, request: &Request) -> gtk::Button {
        let button = gtk::Button::with_label(request.method);
        button.set_valign(Align::Center);
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=this)]
            self,
            #[strong]
            request,
            move |_| this.reload(Some(request.clone()), false)
        ));
        button
    }

    fn volume(
        self: &Rc<Self>,
        index: usize,
        dot: &gtk::Box,
        v: &Volume,
        queries: &mut Vec<Usage>,
    ) -> gtk::Box {
        let body = gtk::Box::new(Vertical, 3);
        body.add_css_class("disk-volume");
        let heading = gtk::Box::new(Horizontal, 8);
        let name = label(&v.name, "heading");
        name.set_hexpand(true);
        heading.append(dot);
        heading.append(&name);
        heading.append(&label(&bytes(v.size), "heading"));
        if let Some(action) = &v.action {
            heading.append(&self.button(action));
        }
        body.append(&heading);
        let meta = gtk::Box::new(Horizontal, 0);
        let info = label(&format!("{}  ·  {}", v.device, v.format), "a5os-muted");
        info.add_css_class("a5os-caption");
        info.set_selectable(true);
        meta.append(&info);
        if !v.mounts.is_empty() {
            let sep = label("  ·  ", "a5os-muted");
            self.split
                .bind_property("collapsed", &sep, "visible")
                .invert_boolean()
                .sync_create()
                .build();
            self.split
                .bind_property("collapsed", &meta, "orientation")
                .transform_to(|_, narrow: bool| Some(if narrow { Vertical } else { Horizontal }))
                .sync_create()
                .build();
            meta.append(&sep);
        }
        meta.set_margin_start(18);
        body.append(&meta);
        for (i, mount) in v.mounts.iter().enumerate() {
            let mount_row = gtk::Box::new(Horizontal, 8);
            if i == 0 {
                meta.append(&mount_row);
            } else {
                body.append(&mount_row);
            }
            let path = label(&clean(&mount.to_string_lossy()), "a5os-muted");
            path.add_css_class("a5os-caption");
            path.set_selectable(true);
            path.set_hexpand(true);
            path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            mount_row.append(&path);
            let open = a5os_ui::button("folder-open-symbolic", "Open in Files");
            open.set_valign(Align::Center);
            open.connect_clicked(glib::clone!(
                #[weak(rename_to=this)]
                self,
                #[strong]
                mount,
                move |_| {
                    let uri = gio::File::for_path(&mount).uri();
                    let this = this.clone();
                    glib::spawn_future_local(async move {
                        if let Err(e) = gio::AppInfo::launch_default_for_uri_future(
                            &uri,
                            gio::AppLaunchContext::NONE,
                        )
                        .await
                        {
                            this.message(&format!("Can’t open folder. {e}"));
                        }
                    });
                }
            ));
            if v.mounts.len() == 1 {
                heading.append(&open);
            } else {
                mount_row.append(&open);
            }
        }
        if let Some(path) = v.mounts.first() {
            let usage = label("Checking space…", "a5os-muted");
            usage.add_css_class("a5os-caption");
            let meter = gtk::ProgressBar::new();
            meter.set_margin_top(4);
            meter.set_margin_start(18);
            usage.set_margin_start(18);
            meter.add_css_class("disk-usage");
            meter.add_css_class(&format!("part{}", index % 4));
            meter.set_visible(false);
            body.append(&meter);
            body.append(&usage);
            queries.push(Usage {
                file: gio::File::for_path(path),
                label: usage,
                meter,
            });
        }
        body
    }

    pub fn cancel_usage(&self) {
        if let Some(job) = self.usage.take() {
            job.abort();
        }
    }

    pub fn show(self: &Rc<Self>, d: &Drive) {
        let mut queries = vec![];
        let page = gtk::Box::new(Vertical, 12);
        page.add_css_class("a5os-page");
        self.title.set_title(&d.name);
        self.title.set_subtitle(&d.device);
        let top = gtk::Box::new(Horizontal, 12);
        let details = gtk::Box::new(Vertical, 3);
        details.set_hexpand(true);
        details.append(&label(&bytes(d.size), "a5os-heading"));
        let mut description = d.kind.clone();
        if !d.table.is_empty() {
            description.push_str(&format!("  ·  {}", d.table));
        }
        details.append(&label(&description, "a5os-muted"));
        top.append(&details);
        if let Some(request) = &d.eject {
            top.append(&self.button(request));
        }
        page.append(&top);
        let first = usize::from(d.volumes.len() == 1);
        let markers: Vec<_> = (0..d.volumes.len()).map(|i| marker(first + i)).collect();
        page.append(&map(d, &markers));
        let health = gtk::Box::new(Horizontal, 6);
        if let Some((warning, text)) = &d.health {
            let icon = gtk::Image::from_icon_name(if *warning {
                "dialog-warning-symbolic"
            } else {
                "object-select-symbolic"
            });
            icon.add_css_class(if *warning { "warning" } else { "success" });
            health.append(&icon);
            health.append(&label(
                text,
                if *warning { "warning" } else { "a5os-muted" },
            ));
        } else {
            health.append(&label("Health unavailable", "a5os-muted"));
        }
        let allocated = d
            .volumes
            .iter()
            .fold(0_u64, |sum, v| sum.saturating_add(v.size));
        let unused = d.size.saturating_sub(allocated);
        if unused > 4 * 1024 * 1024 {
            health.append(&label(
                &format!(" · {} outside volumes", bytes(unused)),
                "a5os-muted",
            ));
        }
        health.add_css_class("a5os-caption");
        page.append(&health);
        let title = label("Volumes", "a5os-section");
        title.set_margin_top(12);
        page.append(&title);
        let volumes = gtk::Box::new(Vertical, 0);
        volumes.add_css_class("a5os-card");
        volumes.add_css_class("volumes");
        for (index, v) in d.volumes.iter().enumerate() {
            if index > 0 {
                volumes.append(&gtk::Separator::new(Horizontal));
            }
            volumes.append(&self.volume(first + index, &markers[index], v, &mut queries));
        }
        if d.volumes.is_empty() {
            volumes.append(&a5os_ui::empty_state(
                "drive-harddisk-symbolic",
                "No volumes",
                "This disk has no visible partitions.",
            ));
        }
        page.append(&volumes);
        let clamp = adw::Clamp::builder()
            .tightening_threshold(680)
            .maximum_size(850)
            .child(&page)
            .build();
        self.page.set_child(Some(&clamp));
        self.page.vadjustment().set_value(0.);
        // Show the map immediately. Probe mounted filesystems one at a time
        // and drop outstanding GIO work whenever the selection changes.
        self.queries.replace(queries.into());
        self.refresh_usage();
    }

    pub fn refresh_usage(&self) {
        self.cancel_usage();
        let queries = self.queries.borrow().clone();
        if !queries.is_empty() {
            self.usage
                .replace(Some(glib::spawn_future_local(async move {
                    for Usage { file, label, meter } in queries.iter() {
                        if let Some((total, free)) = space(file.clone()).await
                            && total > 0
                            && free <= total
                        {
                            label.set_label(&format!(
                                "{} used  ·  {} free",
                                bytes(total - free),
                                bytes(free)
                            ));
                            meter.set_fraction((total - free) as f64 / total as f64);
                            meter.set_visible(true);
                        } else {
                            meter.set_visible(false);
                            label.set_label("Space unavailable");
                        }
                    }
                })));
        }
    }
}

pub struct Usage {
    file: gio::File,
    label: gtk::Label,
    meter: gtk::ProgressBar,
}

#[cfg(not(test))]
async fn space(file: gio::File) -> Option<(u64, u64)> {
    let info = file
        .query_filesystem_info_future("filesystem::size,filesystem::free", glib::Priority::DEFAULT)
        .await
        .ok()?;
    if !info.has_attribute("filesystem::free") {
        return None;
    }
    Some((
        info.attribute_uint64("filesystem::size"),
        info.attribute_uint64("filesystem::free"),
    ))
}

#[cfg(test)]
async fn space(file: gio::File) -> Option<(u64, u64)> {
    eprintln!("Usage");
    match file.path()?.to_str()? {
        "/" => Some((640_000_000_000, 248_000_000_000)),
        "/mnt/projects" => Some((359_000_000_000, 290_000_000_000)),
        "/media/studio" => Some((500_000_000_000, 312_000_000_000)),
        _ => None,
    }
}

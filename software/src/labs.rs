//! Labs collects experimental apps from several sources. This page only
//! browses the bundled selection. Opening a project checks its sources, and
//! software changes only from there.
use crate::{
    Store,
    model::App,
    sources::{PROJECTS, Project},
    views::{flow, icon, list, page, section, text},
};
use a5os_appearance::motion;
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{self, Horizontal, Vertical},
    accessible::Property,
    gdk, glib,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const PAGE: usize = 4;
const LANGUAGES: [&str; 3] = ["All", "Rust", "Blood"];

/// Artwork with a transparent background. CSS tints the frame behind it.
struct Drawing {
    name: &'static str,
    svg: &'static [u8],
    tone: &'static str,
}

macro_rules! drawing {
    ($name:literal, $tone:literal) => {
        Drawing {
            name: $name,
            svg: include_bytes!(concat!("../art/labs-", $name, ".svg")),
            tone: $tone,
        }
    };
}

const INTRO: [(Drawing, &str, &str, &str); 3] = [
    (
        drawing!("browse", "labs"),
        "start",
        "Browse experiments",
        "Find desktop apps and terminal tools, including early work.",
    ),
    (
        drawing!("check", "labs"),
        "shape",
        "Check the source",
        "Opening a project looks online for its versions and publishers.",
    ),
    (
        drawing!("choose", "labs"),
        "finish",
        "Choose what to install",
        "Pick a source and review the change. Nothing installs by itself.",
    ),
];

impl Drawing {
    fn image(&self, size: i32) -> gtk::Image {
        thread_local! {
            static ART: RefCell<HashMap<&'static str, gdk::Texture>> = RefCell::default();
        }
        let texture = ART.with_borrow_mut(|art| {
            art.entry(self.name)
                .or_insert_with(|| {
                    let art = gtk::gdk_pixbuf::Pixbuf::from_read(self.svg).unwrap();
                    // The replacement needs GTK 4.20, which this crate does not require.
                    #[allow(deprecated)]
                    gdk::Texture::for_pixbuf(&art)
                })
                .clone()
        });
        gtk::Image::builder()
            .paintable(&texture)
            .pixel_size(size)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build()
    }
}

fn topic(project: &Project) -> Drawing {
    match project.topic {
        "Productivity" => drawing!("productivity", "productivity"),
        "Development" => drawing!("development", "development"),
        "Media" => drawing!("media", "media"),
        "Local AI" => drawing!("ai", "ai"),
        "Utilities" => drawing!("utilities", "utilities"),
        _ => drawing!("browse", "labs"),
    }
}

/// The app's own icon, when Flathub's catalog has one on this computer.
fn app_icon(project: &Project, size: i32) -> Option<gtk::Image> {
    if project.flatpak.is_empty() {
        return None;
    }
    let image = icon(
        &App {
            id: project.flatpak.into(),
            origin: "flathub".into(),
            ..App::default()
        },
        size,
    );
    (image.icon_name().as_deref() != Some("package-x-generic-symbolic")).then_some(image)
}

/// A square picture for a project. Use the app's icon if there is one and a
/// framed drawing of its topic otherwise.
pub fn artwork(project: &Project, size: i32) -> gtk::Image {
    app_icon(project, size).unwrap_or_else(|| {
        let drawing = topic(project);
        let image = drawing.image(size * 3 / 4);
        image.set_size_request(size, size);
        image.set_halign(Align::Center);
        image.set_valign(Align::Center);
        image.add_css_class("lab-art");
        image.add_css_class(drawing.tone);
        image
    })
}

/// Up to three projects to lead with, then the rest. Cover different topics
/// first and otherwise keep the order of the selection.
fn arrange(language: &str) -> (Vec<&'static Project>, Vec<&'static Project>) {
    let mut lead: Vec<&Project> = Vec::new();
    let mut rest = Vec::new();
    for project in PROJECTS
        .iter()
        .filter(|project| language == LANGUAGES[0] || project.language == language)
    {
        if lead.len() < 3 && lead.iter().all(|other| other.topic != project.topic) {
            lead.push(project);
        } else {
            rest.push(project);
        }
    }
    let spare = rest.len().min(3 - lead.len());
    lead.extend(rest.drain(..spare));
    (lead, rest)
}

/// Name the language beside its color so neither has to carry it alone.
fn tag(project: &Project, label: &str) -> gtk::Box {
    let tag = gtk::Box::new(Horizontal, 6);
    let dot = gtk::Box::builder()
        .valign(Align::Center)
        .css_classes(["lab-dot"])
        .build();
    dot.add_css_class(&project.language.to_lowercase());
    tag.append(&dot);
    let label = gtk::Label::new(Some(label));
    label.set_css_classes(&["a5os-muted", "a5os-caption"]);
    tag.append(&label);
    tag
}

impl Store {
    /// Turn a row into a column, or a column into a row, in a narrow window.
    fn adapt(&self, group: &gtk::Box, wide: Orientation, narrow: Orientation) {
        self.sidebar
            .split
            .bind_property("collapsed", group, "orientation")
            .transform_to(move |_, collapsed: bool| Some(if collapsed { narrow } else { wide }))
            .sync_create()
            .build();
    }

    pub fn labs(self: &Rc<Self>) {
        // Turning Labs on or off replaces the button that did it.
        let focused = self.pages[PAGE].focus_child().is_some();
        let content = page();
        if self.labs.enabled.get() {
            self.labs_home(&content);
        } else {
            self.labs_intro(&content);
        }
        self.present_page(PAGE, &content);
        if focused {
            content.child_focus(gtk::DirectionType::TabForward);
        }
    }

    fn labs_head(&self, detail: &str, action: &impl IsA<gtk::Widget>) -> gtk::Box {
        let head = gtk::Box::new(Horizontal, 12);
        self.adapt(&head, Horizontal, Vertical);
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(4)
            .hexpand(true)
            .build();
        let title = text("Labs", &["a5os-heading"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        labels.append(&title);
        labels.append(&text(detail, &["a5os-muted"]));
        head.append(&labels);
        action.set_halign(Align::Start);
        action.set_valign(Align::Center);
        head.append(action);
        head
    }

    fn labs_intro(self: &Rc<Self>, content: &gtk::Box) {
        let enable = a5os_ui::primary_button("Turn On Labs");
        enable.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.set_labs(true)
        ));
        content.append(&self.labs_head(
            "Discover experimental apps built with Rust and Blood.",
            &enable,
        ));
        let card = gtk::Box::builder()
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["a5os-card", "lab-intro"])
            .build();
        self.adapt(&card, Horizontal, Vertical);
        self.sidebar
            .split
            .bind_property("collapsed", &card, "homogeneous")
            .invert_boolean()
            .sync_create()
            .build();
        for (drawing, stage, title, detail) in INTRO {
            let step = gtk::Box::new(Vertical, 0);
            self.adapt(&step, Vertical, Horizontal);
            step.append(&self.scene(drawing.image(80), drawing.tone, stage));
            let labels = gtk::Box::builder()
                .orientation(Vertical)
                .spacing(4)
                .hexpand(true)
                .css_classes(["project-label"])
                .build();
            let title = text(title, &["a5os-section"]);
            title.set_accessible_role(gtk::AccessibleRole::Heading);
            labels.append(&title);
            labels.append(&text(detail, &["a5os-muted"]));
            step.append(&labels);
            card.append(&step);
        }
        content.append(&card);
        let (lead, rest) = arrange(LANGUAGES[0]);
        let names: Vec<_> = lead.iter().map(|project| project.name).collect();
        let notes = gtk::Box::new(Vertical, 4);
        notes.append(&text(
            &format!("Includes {} and {} more.", names.join(", "), rest.len()),
            &["heading"],
        ));
        notes.append(&text(
            "Labs apps can be unfinished, change quickly or stop working. You can turn Labs off at any time.",
            &["a5os-muted", "a5os-caption"],
        ));
        content.append(&notes);
    }

    /// Frame a picture as a banner, or as a side panel in a narrow window.
    fn scene(&self, image: gtk::Image, tone: &str, stage: &str) -> gtk::Image {
        for class in ["scene", tone, stage] {
            image.add_css_class(class);
        }
        let size = image.pixel_size();
        self.sidebar
            .split
            .bind_property("collapsed", &image, "pixel-size")
            .transform_to(move |_, collapsed: bool| Some(if collapsed { 56 } else { size }))
            .sync_create()
            .build();
        image
    }

    fn labs_home(self: &Rc<Self>, content: &gtk::Box) {
        let filter = gtk::Box::builder()
            .accessible_role(gtk::AccessibleRole::Group)
            .css_classes(["lab-filter"])
            .build();
        filter.update_property(&[Property::Label("Filter by language")]);
        // Replace only the results, so the filter keeps focus.
        let results = motion::page_stack();
        let selected = self.labs.filter.get().min(LANGUAGES.len() - 1);
        let mut group: Option<gtk::ToggleButton> = None;
        for (index, language) in LANGUAGES.iter().enumerate() {
            let button = gtk::ToggleButton::with_label(language);
            button.set_group(group.as_ref());
            button.set_active(index == selected);
            button.connect_toggled(glib::clone!(
                #[weak(rename_to=s)]
                self,
                #[weak]
                results,
                move |button| {
                    if button.is_active() {
                        s.labs.filter.set(index);
                        motion::replace_page(&results, &s.labs_results(language), true);
                    }
                }
            ));
            filter.append(&button);
            group.get_or_insert(button);
        }
        motion::replace_page(&results, &self.labs_results(LANGUAGES[selected]), false);
        content.append(&self.labs_head(
            "Experimental apps and tools. Open one to compare its sources.",
            &filter,
        ));
        content.append(&results);

        let footer = gtk::Box::new(Horizontal, 12);
        self.adapt(&footer, Horizontal, Vertical);
        let note = text(
            "Nothing installs until you choose a source. If you turn Labs off, the apps you installed stay.",
            &["a5os-muted", "a5os-caption"],
        );
        note.set_hexpand(true);
        footer.append(&note);
        let disable = gtk::Button::builder()
            .label("Turn Off Labs")
            .halign(Align::Start)
            .valign(Align::Center)
            .build();
        disable.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.set_labs(false)
        ));
        footer.append(&disable);
        content.append(&footer);
    }

    fn labs_results(self: &Rc<Self>, language: &str) -> gtk::Box {
        let results = gtk::Box::new(Vertical, 22);
        let (lead, rest) = arrange(language);
        if lead.is_empty() {
            results.append(&a5os_ui::empty_state(
                "applications-science-symbolic",
                "No Projects Yet",
                "Choose another language.",
            ));
            return results;
        }
        let cards = flow(3);
        cards.set_column_spacing(16);
        cards.set_row_spacing(16);
        // Tags expand to line up inside a card. Don't stretch the cards too.
        cards.set_vexpand(false);
        cards.update_property(&[Property::Label("Featured projects")]);
        for project in &lead {
            cards.append(&self.lab_card(project));
        }
        cards.connect_child_activated(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_, card| {
                card.grab_focus();
                s.open_project(lead[card.index() as usize]);
            }
        ));
        results.append(&cards);

        let groups: Vec<_> = [("Desktop", "Desktop apps"), ("Terminal", "Terminal tools")]
            .into_iter()
            .filter_map(|(kind, title)| {
                let projects: Vec<_> = rest
                    .iter()
                    .copied()
                    .filter(|project| project.kind == kind)
                    .collect();
                if projects.is_empty() {
                    return None;
                }
                let rows = list();
                for project in &projects {
                    rows.append(&Self::lab_row(project));
                }
                rows.connect_row_activated(glib::clone!(
                    #[weak(rename_to=s)]
                    self,
                    move |_, row| s.open_project(projects[row.index() as usize])
                ));
                let (group, _) = section(title);
                group.append(&rows);
                Some(group)
            })
            .collect();
        if !groups.is_empty() {
            // A single group gets the full width.
            let columns = flow(groups.len() as u32);
            columns.set_column_spacing(16);
            columns.set_row_spacing(22);
            for group in groups {
                // Leave the wrapper out of the Tab order.
                let cell = gtk::FlowBoxChild::builder()
                    .child(&group)
                    .focusable(false)
                    .build();
                columns.append(&cell);
            }
            results.append(&columns);
        }
        results
    }

    fn lab_card(&self, project: &Project) -> gtk::FlowBoxChild {
        let drawing = topic(project);
        let image = app_icon(project, 64).unwrap_or_else(|| drawing.image(64));
        let body = gtk::Box::new(Vertical, 0);
        self.adapt(&body, Vertical, Horizontal);
        body.append(&self.scene(image, drawing.tone, "shape"));
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(2)
            .hexpand(true)
            .css_classes(["project-label"])
            .build();
        for label in [
            text(project.name, &["a5os-section"]),
            text(project.summary, &["a5os-muted"]),
        ] {
            // Bound the natural width, which decides how many cards fit.
            label.set_max_width_chars(18);
            labels.append(&label);
        }
        let details = format!("{} · {}", project.language, project.kind);
        let tag = tag(project, &details);
        tag.set_margin_top(6);
        tag.set_valign(Align::End);
        tag.set_vexpand(true);
        labels.append(&tag);
        body.append(&labels);
        let card = gtk::FlowBoxChild::builder()
            .child(&body)
            .focusable(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["a5os-card", "project"])
            .build();
        card.update_property(&[
            Property::Label(project.name),
            Property::Description(&format!("{} {details}", project.summary)),
        ]);
        card
    }

    fn lab_row(project: &Project) -> gtk::ListBoxRow {
        let body = gtk::Box::builder()
            .spacing(12)
            .css_classes(["lab-row"])
            .build();
        body.append(&artwork(project, 42));
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        for label in [
            text(project.name, &[]),
            text(project.summary, &["a5os-muted", "a5os-caption"]),
        ] {
            // Long summaries wrap so both lists fit side by side.
            label.set_max_width_chars(20);
            labels.append(&label);
        }
        body.append(&labels);
        body.append(&tag(project, project.language));
        let row = gtk::ListBoxRow::builder().child(&body).build();
        row.update_property(&[
            Property::Label(project.name),
            Property::Description(&format!("{} {}", project.summary, project.language)),
        ]);
        row
    }
}

#[test]
fn each_filter_shows_every_matching_project_once() {
    for language in LANGUAGES {
        let (lead, rest) = arrange(language);
        let expected: Vec<_> = PROJECTS
            .iter()
            .filter(|project| language == "All" || project.language == language)
            .map(|project| project.slug)
            .collect();
        assert!(!expected.is_empty());
        assert_eq!(lead.len(), expected.len().min(3));
        let mut shown: Vec<_> = lead.iter().chain(&rest).map(|p| p.slug).collect();
        shown.sort_unstable();
        let mut expected = expected;
        expected.sort_unstable();
        assert_eq!(shown, expected);
    }
    assert!(arrange("Other").0.is_empty());
}

#[test]
fn projects_have_a_section_and_a_drawing_of_their_own() {
    for project in PROJECTS {
        assert!(LANGUAGES[1..].contains(&project.language));
        assert!(["Desktop", "Terminal"].contains(&project.kind));
        assert_ne!(topic(project).name, "browse", "{}", project.topic);
    }
}

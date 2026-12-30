//! Editorial suggestions refer to catalog IDs, never shell commands or
//! offline copies of package metadata. Missing apps drop out of a guide.
use crate::{
    Store,
    model::{App, Catalog},
    views::{flow, icon, list, page, section, text},
};
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    accessible::Property,
    gdk, glib,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

struct Project {
    title: &'static str,
    outcome: &'static str,
    terms: &'static str,
    /// The CSS class that tints this project's storyboard.
    tone: &'static str,
    steps: [Step; 3],
}

struct Step {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    art: &'static [u8],
}

/// Tints deepen from the first step to the finished work.
const STAGES: [&str; 3] = ["start", "shape", "finish"];

const PROJECTS: [Project; 3] = [
    Project {
        title: "Design a poster",
        outcome: "From a first sketch to a print-ready PDF.",
        terms: "draw paint illustration art graphics poster print design",
        tone: "poster",
        steps: [
            Step {
                id: "org.kde.krita",
                title: "Paint the artwork",
                detail: "Sketch on a separate layer, add color with textured brushes and export a transparent PNG.",
                art: include_bytes!("../art/poster-paint.svg"),
            },
            Step {
                id: "org.inkscape.Inkscape",
                title: "Add lettering",
                detail: "Place your artwork, set the headline and draw shapes that stay crisp at any size.",
                art: include_bytes!("../art/poster-letter.svg"),
            },
            Step {
                id: "net.scribus.Scribus",
                title: "Prepare for print",
                detail: "Set the page size and bleed, check your colors and export a print-ready PDF.",
                art: include_bytes!("../art/poster-print.svg"),
            },
        ],
    },
    Project {
        title: "Record a podcast",
        outcome: "From a test recording to a finished episode.",
        terms: "podcast audio voice record microphone edit sound mix",
        tone: "sound",
        steps: [
            Step {
                id: "org.gnome.SoundRecorder",
                title: "Capture a take",
                detail: "Record a test clip to check your microphone, then save each interview as a separate file.",
                art: include_bytes!("../art/sound-record.svg"),
            },
            Step {
                id: "org.audacityteam.Audacity",
                title: "Clean up speech",
                detail: "Trim long pauses and use a few seconds of room tone to reduce background noise.",
                art: include_bytes!("../art/sound-clean.svg"),
            },
            Step {
                id: "org.ardour.Ardour",
                title: "Mix the episode",
                detail: "Balance voices on separate tracks, fade in your intro and export the final mix.",
                art: include_bytes!("../art/sound-mix.svg"),
            },
        ],
    },
    Project {
        title: "Cut a short film",
        outcome: "From a screen recording to a file that’s easy to share.",
        terms: "video movie film edit cut trim screen recording screencast compress",
        tone: "film",
        steps: [
            Step {
                id: "io.github.seadve.Kooha",
                title: "Capture the screen",
                detail: "Record a window or a section of the desktop, with narration if you need it.",
                art: include_bytes!("../art/film-capture.svg"),
            },
            Step {
                id: "org.kde.kdenlive",
                title: "Cut your story",
                detail: "Arrange clips on the timeline, add a title and line up sound with the action.",
                art: include_bytes!("../art/film-cut.svg"),
            },
            Step {
                id: "fr.handbrake.ghb",
                title: "Make a smaller copy",
                detail: "Choose a web preset and encode a copy for sharing while keeping the original.",
                art: include_bytes!("../art/film-export.svg"),
            },
        ],
    },
];

/// Lead with the task. The app that does it is the supporting detail.
type Shelf = (&'static str, [(&'static str, &'static str); 5]);
const SHELVES: [Shelf; 2] = [
    (
        "Everyday tools",
        [
            ("app.drey.Warp", "Send files between devices"),
            ("org.gnome.World.PikaBackup", "Back up personal folders"),
            (
                "com.github.jeromerobert.pdfarranger",
                "Reorder and merge PDF pages",
            ),
            ("app.drey.Dialect", "Translate text as you work"),
            ("com.github.tchx84.Flatseal", "Review Flatpak permissions"),
        ],
    ),
    (
        "Take a break",
        [
            (
                "com.github.johnfactotum.Foliate",
                "Read and annotate e-books",
            ),
            ("io.bassi.Amberol", "Listen to your music library"),
            ("de.haeckerfelix.Shortwave", "Find live radio stations"),
            ("org.gnome.Podcasts", "Catch up on podcasts"),
            ("com.rafaelmardojai.Blanket", "Mix ambient sounds"),
        ],
    ),
];

impl Catalog {
    pub fn by_id(&self, id: &str) -> Option<&App> {
        self.apps.iter().find(|app| app.id == id)
    }
}

impl Project {
    /// Steps whose app is in the catalog, with their place in the storyboard.
    fn available<'a>(&self, catalog: &'a Catalog) -> Vec<(usize, &'a App)> {
        self.steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| Some((index, catalog.by_id(step.id)?)))
            .collect()
    }

    /// One drawing on a tinted frame. The tint comes from CSS, so the same
    /// artwork suits light, dark and high contrast. Decode each file once.
    fn scene(&self, index: usize, size: i32) -> gtk::Image {
        thread_local! {
            static ART: RefCell<HashMap<&'static str, gdk::Texture>> = RefCell::default();
        }
        let step = &self.steps[index];
        let texture = ART.with_borrow_mut(|art| {
            art.entry(step.id)
                .or_insert_with(|| {
                    let art = gtk::gdk_pixbuf::Pixbuf::from_read(step.art).unwrap();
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
            .css_classes(["scene", self.tone, STAGES[index]])
            .build()
    }

    fn storyboard(&self, steps: &[(usize, &App)], size: i32) -> gtk::Box {
        let strip = gtk::Box::builder()
            .homogeneous(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["storyboard"])
            .build();
        for (index, _) in steps {
            let scene = self.scene(*index, size);
            scene.set_hexpand(true);
            strip.append(&scene);
        }
        strip
    }
}

fn matches_task(project: &Project, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    let title = project.title.to_lowercase();
    query.len() > 2
        && query.split_whitespace().all(|word| {
            project
                .terms
                .split_whitespace()
                .chain(title.split_whitespace())
                .any(|token| token.starts_with(word))
        })
}

pub fn suggestions(query: &str) -> Vec<&'static str> {
    let projects = PROJECTS
        .iter()
        .filter(|project| matches_task(project, query))
        .flat_map(|project| project.steps.iter().map(|step| step.id));
    let tools = SHELVES
        .iter()
        .flat_map(|(_, tools)| tools)
        .filter(|(_, task)| {
            let task = task.to_lowercase();
            query.len() > 2 && query.split_whitespace().all(|word| task.contains(word))
        })
        .map(|(id, _)| *id);
    projects.chain(tools).collect()
}

fn names(steps: &[(usize, &App)]) -> String {
    let names: Vec<_> = steps.iter().map(|(_, app)| app.name.as_str()).collect();
    names.join(" · ")
}

fn heading(title: &str, detail: &str) -> gtk::Box {
    let group = gtk::Box::new(Vertical, 4);
    let title = text(title, &["a5os-heading"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    group.append(&title);
    group.append(&text(detail, &["a5os-muted"]));
    group
}

/// Flow boxes supply responsive columns here. Keep their wrapper out of the
/// Tab order so focus goes straight to the controls inside.
fn cell(child: &impl IsA<gtk::Widget>) -> gtk::FlowBoxChild {
    gtk::FlowBoxChild::builder()
        .child(child)
        .focusable(false)
        .build()
}

impl Store {
    pub fn featured(self: &Rc<Self>, content: &gtk::Box, catalog: &Catalog) {
        let cards = flow(3);
        cards.set_column_spacing(16);
        cards.set_row_spacing(16);
        cards.update_property(&[Property::Label("Project guides")]);
        let mut shown = Vec::new();
        for project in &PROJECTS {
            let steps = project.available(catalog);
            if steps.is_empty() {
                continue;
            }
            let apps = names(&steps);
            let labels = gtk::Box::builder()
                .orientation(Vertical)
                .spacing(2)
                .css_classes(["project-label"])
                .build();
            for label in [
                text(project.title, &["a5os-section"]),
                text(&apps, &["a5os-muted", "a5os-caption"]),
            ] {
                // Bound the natural width, which decides how many cards fit.
                label.set_max_width_chars(20);
                labels.append(&label);
            }
            let body = gtk::Box::new(Vertical, 0);
            body.append(&project.storyboard(&steps, 64));
            body.append(&labels);
            // The card itself takes focus, so the arrow keys move between
            // projects and Enter opens one.
            let card = gtk::FlowBoxChild::builder()
                .child(&body)
                .focusable(true)
                .overflow(gtk::Overflow::Hidden)
                .css_classes(["a5os-card", "project"])
                .build();
            card.update_property(&[Property::Label(project.title), Property::Description(&apps)]);
            cards.append(&card);
            shown.push(project);
        }
        if !shown.is_empty() {
            cards.connect_child_activated(glib::clone!(
                #[weak(rename_to=s)]
                self,
                move |_, card| {
                    card.grab_focus();
                    s.guide(shown[card.index() as usize]);
                }
            ));
            let group = gtk::Box::new(Vertical, 16);
            group.append(&heading(
                "Start a project",
                "One app for each step, start to finish.",
            ));
            group.append(&cards);
            content.append(&group);
        }
        let shelves = flow(2);
        shelves.set_column_spacing(16);
        shelves.set_row_spacing(22);
        for (title, tools) in SHELVES {
            let rows = list();
            for (id, task) in tools {
                if let Some(app) = catalog.by_id(id) {
                    rows.append(&self.tool(app, task));
                }
            }
            if rows.first_child().is_some() {
                let (group, _) = section(title);
                group.append(&rows);
                shelves.append(&cell(&group));
            }
        }
        if shelves.first_child().is_some() {
            content.append(&shelves);
        }
        let browse = gtk::Button::builder()
            .halign(Align::Center)
            .label("Browse All Apps")
            .build();
        browse.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.navigate(crate::TABS.len())
        ));
        content.append(&browse);
    }

    fn has(&self, app: &App) -> bool {
        let data = self.data.borrow();
        data.installed(data.resolve(app)).is_some()
    }

    fn view(self: &Rc<Self>, app: &App) {
        let app = self.data.borrow().resolve(app).clone();
        self.show(app);
    }

    fn tool(self: &Rc<Self>, app: &App, task: &str) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .activatable(true)
            .build();
        row.set_title(task);
        row.set_subtitle(&if self.has(app) {
            format!("{} · Installed", app.name)
        } else {
            app.name.clone()
        });
        row.add_prefix(&icon(app, 42));
        row.add_suffix(&self.star(&app.id, &app.name));
        let app = app.clone();
        row.connect_activated(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.view(&app)
        ));
        row
    }

    pub fn task_link(self: &Rc<Self>, query: &str, catalog: &Catalog) -> Option<gtk::Button> {
        let (project, steps) = PROJECTS
            .iter()
            .filter(|project| matches_task(project, query))
            .map(|project| (project, project.available(catalog)))
            .find(|(_, steps)| !steps.is_empty())?;
        let body = gtk::Box::new(Horizontal, 12);
        let storyboard = project.storyboard(&steps, 32);
        storyboard.set_valign(Align::Center);
        // Scenes expand to fill a project card. Keep this strip compact.
        storyboard.set_hexpand(false);
        body.append(&storyboard);
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .valign(Align::Center)
            .hexpand(true)
            .build();
        labels.append(&text(project.title, &["heading"]));
        labels.append(&text("Project guide", &["a5os-muted", "a5os-caption"]));
        body.append(&labels);
        body.append(&gtk::Image::from_icon_name("go-next-symbolic"));
        let link = gtk::Button::builder()
            .child(&body)
            .css_classes(["a5os-card", "guide-link"])
            .build();
        link.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| s.guide(project)
        ));
        Some(link)
    }

    /// Lay a row out as a column while the window is narrow.
    fn stack_when_narrow(&self, row: &gtk::Box) {
        self.sidebar
            .split
            .bind_property("collapsed", row, "orientation")
            .transform_to(|_, narrow: bool| Some(if narrow { Vertical } else { Horizontal }))
            .sync_create()
            .build();
    }

    fn guide(self: &Rc<Self>, project: &'static Project) {
        // Every guide opens from the root page. A double click opens just one.
        if self
            .nav
            .visible_page()
            .and_then(|page| page.tag())
            .as_deref()
            != Some("root")
        {
            return;
        }
        let data = self.data.borrow();
        let Some(catalog) = data.catalog.value.as_ref() else {
            return;
        };
        let steps = project.available(catalog);
        let content = page();
        let head = gtk::Box::new(Horizontal, 12);
        self.stack_when_narrow(&head);
        let title = heading(project.title, project.outcome);
        title.set_hexpand(true);
        head.append(&title);
        let ids = steps.iter().map(|(_, app)| app.id.clone()).collect();
        let save = self.save_button(ids, "");
        // The steps are the main actions. Keep saving within reach but quiet.
        save.remove_css_class("suggested-action");
        save.remove_css_class("a5os-primary");
        save.set_halign(Align::Start);
        head.append(&save);
        content.append(&head);
        let card = gtk::Box::builder()
            .orientation(Vertical)
            .css_classes(["a5os-card", "steps"])
            .build();
        for (number, (index, app)) in steps.iter().enumerate() {
            if number > 0 {
                card.append(&gtk::Separator::new(Horizontal));
            }
            card.append(&self.step(project, *index, number + 1, app));
        }
        content.append(&card);
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.add_css_class("a5os-header");
        toolbar.add_top_bar(&header);
        let clamp = adw::Clamp::builder()
            .maximum_size(780)
            .child(&content)
            .build();
        toolbar.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&clamp)
                .build(),
        ));
        self.nav
            .push(&adw::NavigationPage::new(&toolbar, "Project Guide"));
    }

    fn step(
        self: &Rc<Self>,
        project: &Project,
        index: usize,
        number: usize,
        app: &App,
    ) -> gtk::Box {
        let step = &project.steps[index];
        let row = gtk::Box::builder()
            .spacing(16)
            .css_classes(["step"])
            .build();
        self.stack_when_narrow(&row);
        let scene = project.scene(index, 80);
        scene.set_valign(Align::Start);
        // A shorter banner keeps the app in view below it on small screens.
        self.sidebar
            .split
            .bind_property("collapsed", &scene, "pixel-size")
            .transform_to(|_, narrow: bool| Some(if narrow { 56 } else { 80 }))
            .sync_create()
            .build();
        row.append(&scene);
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        labels.append(&text(
            &format!("Step {number}"),
            &["a5os-muted", "a5os-caption"],
        ));
        let title = text(step.title, &["a5os-section"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        labels.append(&title);
        labels.append(&text(step.detail, &["a5os-muted"]));
        labels.append(&self.step_app(app));
        row.append(&labels);
        row
    }

    /// The app for a step. Open it here once installed. Installing goes
    /// through its details, where the requested access is shown first.
    fn step_app(self: &Rc<Self>, app: &App) -> gtk::Box {
        let body = gtk::Box::new(Horizontal, 12);
        body.append(&icon(app, 36));
        let labels = gtk::Box::builder()
            .orientation(Vertical)
            .valign(Align::Center)
            .build();
        labels.append(&text(&app.name, &["heading"]));
        let status = text("", &["a5os-muted", "a5os-caption"]);
        labels.append(&status);
        body.append(&labels);
        let details = gtk::Button::builder()
            .child(&body)
            .hexpand(true)
            .css_classes(["flat"])
            .build();
        details.update_property(&[Property::Label(&format!("View {}", app.name))]);
        details.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            #[strong]
            app,
            move |_| s.view(&app)
        ));
        let open = gtk::Button::builder()
            .label("Open")
            .valign(Align::Center)
            .build();
        open.connect_clicked(glib::clone!(
            #[weak(rename_to=s)]
            self,
            #[strong]
            app,
            move |_| {
                let app = s.data.borrow().resolve(&app).clone();
                s.launch(&app);
            }
        ));

        // The guide stays open while a change runs. These watches follow the
        // verified installation and end with the widgets they update.
        let installed = self.sidebar.installed().property_expression("label");
        let download = if app.download_size.is_empty() {
            app.source().to_owned()
        } else {
            format!("{} download", app.download_size)
        };
        installed
            .chain_closure_with_callback(glib::clone!(
                #[weak(rename_to=s)]
                self,
                #[strong]
                app,
                #[upgrade_or_default]
                move |_| if s.has(&app) {
                    "Installed".to_owned()
                } else {
                    download.clone()
                }
            ))
            .bind(&status, "label", gtk::Widget::NONE);
        installed
            .chain_closure_with_callback(glib::clone!(
                #[weak(rename_to=s)]
                self,
                #[strong]
                app,
                #[upgrade_or_default]
                move |_| s.has(&app)
            ))
            .bind(&open, "visible", gtk::Widget::NONE);

        let tool = gtk::Box::builder()
            .spacing(4)
            .css_classes(["step-app"])
            .build();
        tool.append(&details);
        tool.append(&open);
        tool.append(&self.star(&app.id, &app.name));
        tool
    }
}

#[test]
fn task_matches_are_specific_and_resolve_only_available_apps() {
    assert!(suggestions("edit video").contains(&"org.kde.kdenlive"));
    assert!(suggestions("poster").contains(&"org.kde.krita"));
    assert!(suggestions("send files").contains(&"app.drey.Warp"));
    assert!(suggestions("draw sound").is_empty());
    assert!(suggestions("").is_empty());
    let catalog = Catalog {
        apps: vec![App {
            id: "org.kde.krita".into(),
            ..App::default()
        }],
        ..Catalog::default()
    };
    assert_eq!(catalog.search("draw", None).len(), 1);
    assert!(catalog.search("draw", Some("Office")).is_empty());
}

#[test]
fn guides_keep_each_drawing_with_its_step_when_an_app_is_missing() {
    let app = |id: &str| App {
        id: id.into(),
        ..App::default()
    };
    let catalog = Catalog {
        apps: vec![app("net.scribus.Scribus"), app("org.kde.krita")],
        ..Catalog::default()
    };
    let steps = PROJECTS[0].available(&catalog);
    let found: Vec<_> = steps.iter().map(|(i, app)| (*i, app.id.as_str())).collect();
    assert_eq!(found, [(0, "org.kde.krita"), (2, "net.scribus.Scribus")]);
    assert!(PROJECTS[1].available(&catalog).is_empty());

    let mut ids: Vec<_> = PROJECTS
        .iter()
        .flat_map(|project| project.steps.iter().map(|step| step.id))
        .chain(
            SHELVES
                .iter()
                .flat_map(|(_, tools)| tools.iter().map(|tool| tool.0)),
        )
        .collect();
    let total = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), total, "each app appears once on Discover");
}

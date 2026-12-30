mod accounting;
mod companion;
mod controls;
mod graph;
mod inspector;
mod management;
use a5os_monitor::{metrics, process};
mod table;
mod threads;

use adw::prelude::*;
use gtk::{Orientation::Horizontal, accessible::Property, gdk, gio, glib};
use management::{Management, Page};
use process::Mode;
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
    time::{Duration, Instant},
};

fn main() -> glib::ExitCode {
    // Cairo-only sessions don't need GDK to initialize GL and Vulkan drivers.
    // Leave accelerated desktops and explicit backend choices untouched.
    if std::env::var("GSK_RENDERER").as_deref() == Ok("cairo")
        && std::env::var_os("GDK_DISABLE").is_none()
    {
        // SAFETY: single-threaded startup, before initializing GTK or any workers.
        unsafe { std::env::set_var("GDK_DISABLE", "gl,vulkan") };
    }
    glib::set_application_name("System Monitor");
    let app = adw::Application::builder()
        .application_id("org.a5os.Monitor")
        .build();
    app.set_accels_for_action("window.close", &["<Ctrl>w", "<Ctrl>q"]);
    app.set_accels_for_action("win.find", &["<Ctrl>f"]);
    app.set_accels_for_action("win.pause", &["<Ctrl>p"]);
    app.set_accels_for_action("win.processes", &["<Ctrl>1"]);
    app.set_accels_for_action("win.performance", &["<Ctrl>2"]);
    app.set_accels_for_action("win.history", &["<Ctrl>3"]);
    app.set_accels_for_action("win.users", &["<Ctrl>5"]);
    app.set_accels_for_action("win.details", &["<Ctrl>6"]);
    app.set_accels_for_action("win.startup", &["<Ctrl>4"]);
    app.set_accels_for_action("win.services", &["<Ctrl>7"]);
    app.connect_startup(|_| {
        a5os_ui::init();
        let style = gtk::CssProvider::new();
        style.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        show(app);
    });
    app.run()
}

fn show(app: &adw::Application) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("System Monitor")
        .default_width(1060)
        .default_height(710)
        .width_request(650)
        .height_request(430)
        .build();
    a5os_ui::style_window(&window);
    window.add_css_class("monitor");
    let style = adw::StyleManager::default();
    let palette = glib::clone!(
        #[weak]
        window,
        move |style: &adw::StyleManager| {
            if style.is_dark() {
                window.add_css_class("dark");
            } else {
                window.remove_css_class("dark");
            }
        }
    );
    palette(&style);
    style.connect_dark_notify(palette);
    let split = adw::OverlaySplitView::builder()
        .min_sidebar_width(210.)
        .max_sidebar_width(244.)
        .sidebar_width_fraction(0.215)
        .build();
    let sidebar = adw::ToolbarView::new();
    sidebar.add_css_class("a5os-sidebar");
    let sidebar_header = adw::HeaderBar::new();
    sidebar_header.set_title_widget(Some(&adw::WindowTitle::new("System Monitor", "")));
    sidebar.add_top_bar(&sidebar_header);
    let list = gtk::ListBox::builder()
        .css_classes(["navigation-sidebar"])
        .build();
    sidebar.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build(),
    ));
    split.set_sidebar(Some(&sidebar));
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("Performance", "");
    header.set_title_widget(Some(&title));
    let toggle = a5os_ui::button("sidebar-show-symbolic", "Show Sidebar");
    toggle.set_visible(false);
    toggle.connect_clicked(glib::clone!(
        #[weak]
        split,
        move |_| split.set_show_sidebar(!split.shows_sidebar())
    ));
    header.pack_start(&toggle);
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 880sp").unwrap());
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    narrow.add_setter(&toggle, "visible", Some(&true.to_value()));
    split.connect_collapsed_notify(glib::clone!(
        #[weak]
        list,
        move |split| {
            if !split.is_collapsed()
                && let Some(row) = list.selected_row()
            {
                row.grab_focus();
            }
        }
    ));
    let pause = gtk::ToggleButton::builder()
        .icon_name("media-playback-pause-symbolic")
        .tooltip_text("Pause Updates (Ctrl+P)")
        .css_classes(["flat", "a5os-icon-button"])
        .build();
    pause.update_property(&[Property::Label("Pause Updates")]);
    let status = gtk::Label::new(Some("Live"));
    status.set_css_classes(&["a5os-muted", "a5os-caption"]);
    header.pack_end(&pause);
    header.pack_end(&status);
    let companion = companion::Companion::new(&window, &header);
    companion.bind_pause(&pause);
    toolbar.add_top_bar(&header);
    let pages = gtk::Stack::builder()
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();
    toolbar.set_content(Some(&pages));
    split.set_content(Some(&toolbar));
    window.set_content(Some(&split));
    let graphs = Rc::new([
        graph::Graph::new("CPU", "cpu", "Total CPU usage across all cores", true),
        graph::Graph::new(
            "Memory",
            "ram",
            "Physical memory in use, excluding available cache",
            true,
        ),
        graph::Graph::new(
            "Disk",
            "disk",
            "Total bytes read and written per second",
            false,
        ),
        graph::Graph::new(
            "Network",
            "network",
            "Total bytes received and sent per second, excluding loopback",
            false,
        ),
        graph::Graph::new(
            "GPU",
            "gpu",
            "Utilization of the busiest supported GPU",
            true,
        ),
    ]);
    graphs[4].card.set_visible(false);
    for graph in graphs.iter() {
        list.append(&graph.card);
    }
    let table = Rc::new(OnceCell::new());
    let add_page = |name: &str, icon: &str| {
        let line = gtk::Box::new(Horizontal, 10);
        line.set_margin_top(6);
        line.set_margin_bottom(6);
        line.append(&gtk::Image::from_icon_name(icon));
        line.append(&gtk::Label::new(Some(name)));
        let row = gtk::ListBoxRow::builder().child(&line).build();
        list.append(&row);
        row
    };
    let processes = add_page("Processes", "view-list-symbolic");
    processes.add_css_class("tools");
    let history = add_page("App History", "document-open-recent-symbolic");
    let startup = add_page("Startup Apps", "media-playback-start-symbolic");
    let users = add_page("Users", "system-users-symbolic");
    let details = add_page("Details", "view-list-bullet-symbolic");
    let services = add_page("Services", "preferences-system-symbolic");
    let management = Rc::new([
        (
            startup.index(),
            "Startup Apps",
            Page::Startup,
            OnceCell::new(),
        ),
        (
            services.index(),
            "Services",
            Page::Services,
            OnceCell::new(),
        ),
    ]);
    let modes = [
        (processes.index(), Mode::Processes),
        (history.index(), Mode::History),
        (users.index(), Mode::Users),
        (details.index(), Mode::Details),
    ];
    let selection = Rc::new(Cell::new(None));

    // Interrupt only the wait between samples. If a scan is already running,
    // finish it before starting another, coalescing any further page switches.
    let waiting = Rc::new(Cell::new(None::<gio::Cancellable>));
    let wake = {
        let waiting = waiting.clone();
        move || {
            if let Some(wait) = waiting.take() {
                wait.cancel();
            }
        }
    };
    companion.connect_mini_visible(wake.clone());
    window.connect_visible_dialog_notify(glib::clone!(
        #[strong]
        wake,
        move |_| wake()
    ));

    list.connect_row_selected(glib::clone!(
        #[strong]
        graphs,
        #[weak]
        pages,
        #[weak]
        window,
        #[strong]
        wake,
        #[strong]
        table,
        #[strong]
        selection,
        #[strong]
        management,
        move |_, row| {
            let Some(row) = row else {
                return;
            };
            if let Some(graph) = graphs.get(row.index() as usize) {
                let view = graph.view();
                if view.parent().is_none() {
                    pages.add_child(view);
                }
                selection.set(None);
                pages.set_visible_child(view);
                if row == &graphs[4].card {
                    wake();
                }
                title.set_title("Performance");
                title.set_subtitle("");
            } else if let Some(&(_, mode)) = modes.iter().find(|(index, _)| *index == row.index()) {
                let table = table.get_or_init(|| {
                    let table = table::Table::new(&window);
                    table.view.add_css_class("a5os-page");
                    pages.add_child(&table.view);
                    table
                });
                selection.set(Some(mode));
                table.switch(mode);
                wake();
                pages.set_visible_child(&table.view);
                title.set_title(mode.title());
                title.set_subtitle(if mode == Mode::History {
                    "CPU time and peak memory while viewing processes"
                } else {
                    ""
                });
            } else if let Some((_, name, kind, page)) =
                management.iter().find(|(index, ..)| *index == row.index())
            {
                let page = page.get_or_init(|| {
                    let page = Management::new(*kind);
                    pages.add_child(&page.view);
                    page
                });
                selection.set(None);
                pages.set_visible_child(&page.view);
                title.set_title(name);
                title.set_subtitle("");
            }
        }
    ));
    list.connect_row_activated(glib::clone!(
        #[weak]
        split,
        move |_, _| {
            if split.is_collapsed() {
                split.set_show_sidebar(false);
            }
        }
    ));
    list.select_row(Some(&graphs[0].card));
    window.add_breakpoint(narrow);
    for (name, row) in [
        ("performance", &graphs[0].card),
        ("processes", &processes),
        ("find", &processes),
        ("history", &history),
        ("startup", &startup),
        ("services", &services),
        ("users", &users),
        ("details", &details),
    ] {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(glib::clone!(
            #[weak]
            row,
            #[weak]
            list,
            #[weak]
            split,
            #[strong]
            table,
            #[strong]
            management,
            move |_, _| {
                if name == "find"
                    && let Some(page) = management
                        .iter()
                        .filter_map(|(.., page)| page.get())
                        .find(|page| page.view.is_mapped())
                {
                    page.search.grab_focus();
                    page.search.select_region(0, -1);
                    return;
                }
                if name != "find" || !table.get().is_some_and(|t| t.view.is_mapped()) {
                    list.select_row(Some(&row));
                }
                if split.is_collapsed() {
                    split.set_show_sidebar(false);
                }
                if let Some(table) = table.get()
                    && table.view.is_mapped()
                {
                    if name == "find" {
                        table.search.grab_focus();
                        table.search.select_region(0, -1);
                    } else {
                        table.view.grab_focus();
                    }
                }
            }
        ));
        window.add_action(&action);
    }
    let toggle = gio::SimpleAction::new("pause", None);
    toggle.connect_activate(glib::clone!(
        #[weak]
        pause,
        move |_, _| pause.set_active(!pause.is_active())
    ));
    window.add_action(&toggle);
    window.connect_suspended_notify(glib::clone!(
        #[strong]
        wake,
        move |_| wake()
    ));
    window.connect_destroy(glib::clone!(
        #[strong]
        wake,
        move |_| wake()
    ));
    pause.connect_toggled(move |button| {
        wake();
        let paused = button.is_active();
        status.set_label(if paused { "Paused" } else { "Live" });
        button.set_icon_name(if paused {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        });
        let tip = if paused {
            "Resume Updates (Ctrl+P)"
        } else {
            "Pause Updates (Ctrl+P)"
        };
        button.set_tooltip_text(Some(tip));
        button.update_property(&[Property::Label(tip)]);
    });
    window.present();
    let weak = window.downgrade();
    glib::spawn_future_local(async move {
        let mut sampler = metrics::Sampler::with_accounting(accounting::connect);
        let mut first = true;
        let mut next_graph = Instant::now();
        let mut unavailable = [false; 5];
        while let Some((suspended, modal)) = weak
            .upgrade()
            .map(|w| (w.is_suspended(), w.visible_dialog().is_some()))
        {
            let wait = gio::Cancellable::new();
            waiting.set(Some(wait.clone()));
            // The modal inspector samples its own target. Don't re-enumerate
            // the entire machine underneath it. Closing it wakes the table.
            let mode = if suspended || modal {
                None
            } else {
                selection.get()
            };
            if sampler.gpu_pending()
                && ((!suspended && graphs[4].card.is_selected()) || companion.mini_visible())
            {
                let (next, reading) = gio::spawn_blocking(move || {
                    let reading = sampler.start_gpu();
                    (sampler, reading)
                })
                .await
                .unwrap();
                sampler = next;
                unavailable[4] = reading.is_none();
                graphs[4].update(reading);
                continue;
            }
            let pending = mode.is_some() && table.get().is_some_and(|t| t.pending.get());
            // A new table still needs its first snapshot when paused.
            if (suspended && !companion.mini_visible()) || (pause.is_active() && !pending) {
                sampler.suspend();
                wait.await;
                next_graph = Instant::now();
                continue;
            }

            let start = Instant::now();
            let extras = mode
                .and_then(|_| table.get())
                .map(|t| t.extras())
                .unwrap_or_default();
            let graphs_due =
                !pause.is_active() && next_graph.saturating_duration_since(start).as_millis() == 0;
            let (next, sample) = gio::spawn_blocking(move || {
                let sample = sampler.sample(mode, extras, graphs_due);
                (sampler, sample)
            })
            .await
            .unwrap();
            sampler = next;
            if let Some((groups, count)) = sample.processes
                && mode == selection.get()
                && weak.upgrade().is_some_and(|w| w.visible_dialog().is_none())
                && let Some(table) = table.get()
                && (!pause.is_active() || table.pending.get())
            {
                table.load(groups, count);
            }
            // Extra table scans must not advance the one-second chart history.
            // GLib truncates timer durations to whole milliseconds.
            if graphs_due && !pause.is_active() {
                companion.update(&sample.readings);
                let pending = sampler.gpu_pending() && sample.readings[4].is_none();
                if pending && !unavailable[4] {
                    unavailable[4] = true;
                    graphs[4].on_demand();
                }
                let gpu = pending || sample.readings[4].is_some();
                if !gpu && graphs[4].card.is_selected() {
                    list.select_row(Some(&graphs[0].card));
                }
                graphs[4].card.set_visible(gpu);
                for ((graph, missing), reading) in
                    graphs.iter().zip(&mut unavailable).zip(sample.readings)
                {
                    if reading.is_none() && (first || *missing) {
                        continue;
                    }
                    *missing = reading.is_none();
                    graph.update(reading);
                }
                next_graph = start
                    + if first {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs(1)
                    };
                first = false;
            }
            let delay = next_graph.saturating_duration_since(Instant::now());
            let _ = gio::CancellableFuture::new(glib::timeout_future(delay), wait).await;
        }
    });
}

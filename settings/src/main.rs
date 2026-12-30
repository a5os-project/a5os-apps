mod accounts;
mod activation;
mod ai;
mod connections;
mod desktop;
mod handlers;
mod hardware;
mod keyboard;
mod peripherals;
use a5os_actions::panels as routes;
#[cfg(test)]
mod service_tests;
mod services;
mod system;
mod widgets;

use a5os_appearance::motion;
use adw::prelude::*;
use gtk::{gio, glib};

struct Section {
    panel: &'static routes::Panel,
    populate: fn(&adw::PreferencesPage),
}

const SECTIONS: &[Section] = &[
    Section {
        panel: &routes::APPEARANCE,
        populate: desktop::appearance,
    },
    Section {
        panel: &routes::DOCK,
        populate: desktop::dock,
    },
    Section {
        panel: &routes::WORKSPACES,
        populate: desktop::workspaces,
    },
    Section {
        panel: &routes::SHORTCUTS,
        populate: desktop::shortcuts,
    },
    Section {
        panel: &routes::KEYBOARD,
        populate: keyboard::keyboard,
    },
    Section {
        panel: &routes::NETWORK,
        populate: connections::connections,
    },
    Section {
        panel: &routes::BLUETOOTH,
        populate: connections::bluetooth_devices,
    },
    Section {
        panel: &routes::VPN,
        populate: connections::profiles::profiles,
    },
    Section {
        panel: &routes::DISPLAY,
        populate: hardware::displays,
    },
    Section {
        panel: &routes::HARDWARE,
        populate: hardware::hardware,
    },
    Section {
        panel: &routes::APPLICATIONS,
        populate: handlers::defaults,
    },
    Section {
        panel: &routes::AI,
        populate: ai::ai,
    },
    Section {
        panel: &routes::PRIVACY,
        populate: system::privacy,
    },
    Section {
        panel: &routes::REGION,
        populate: accounts::region,
    },
    Section {
        panel: &routes::SYSTEM,
        populate: system::system,
    },
    Section {
        panel: &routes::UPDATES,
        populate: system::updates,
    },
    Section {
        panel: &routes::DEVELOPER,
        populate: system::developer,
    },
    Section {
        panel: &routes::ABOUT,
        populate: system::about,
    },
];

fn section_view(index: usize, route: &str) -> adw::ToolbarView {
    let section = &SECTIONS[index];
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    let build = |populate: fn(&adw::PreferencesPage)| {
        let page = adw::PreferencesPage::new();
        page.add_css_class("settings-page");
        populate(&page);
        page
    };

    // Load only the selected service, including on direct launches and search.
    let secondary: fn(&adw::PreferencesPage);
    let (main, other, target) = match section.panel.id {
        "display" => {
            secondary = peripherals::color;
            ("Monitors", "Color", "color")
        }
        "hardware" => {
            secondary = peripherals::printers;
            ("Devices", "Printers", "printers")
        }
        _ => {
            view.set_content(Some(&build(section.populate)));
            return view;
        }
    };
    let tabs = adw::ToggleGroup::builder()
        .homogeneous(true)
        .halign(gtk::Align::Center)
        .margin_bottom(6)
        .build();
    for title in [main, other] {
        tabs.add(adw::Toggle::builder().label(title).build());
    }
    view.add_top_bar(&tabs);
    let pages = [section.populate, secondary];
    let selected = usize::from(section.panel.route(route) == Some(target));
    tabs.set_active(selected as u32);
    let content = motion::page_stack();
    content.add_child(&build(pages[selected]));
    view.set_content(Some(&content));
    tabs.connect_active_notify(move |tabs| {
        if let Some(&populate) = pages.get(tabs.active() as usize) {
            motion::replace_page(&content, &build(populate), true);
        }
    });
    view
}

fn activate(app: &adw::Application, route: &str) {
    if let Some(window) = app.active_window() {
        window
            .activate_action("win.section", Some(&route.to_variant()))
            .ok();
        window.present();
        return;
    }
    let split = adw::NavigationSplitView::builder()
        .min_sidebar_width(220.)
        .max_sidebar_width(268.)
        .sidebar_width_fraction(0.27)
        .build();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Settings")
        .icon_name("org.a5os.Settings")
        .default_width(980)
        .default_height(740)
        .width_request(340)
        .height_request(380)
        .content(&split)
        .build();
    a5os_ui::style_window(&window);
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 720sp").unwrap());
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(narrow);

    let sidebar = adw::ToolbarView::new();
    sidebar.add_css_class("a5os-sidebar");
    sidebar.add_top_bar(&adw::HeaderBar::new());
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search settings")
        .tooltip_text("Search settings (Ctrl+F)")
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search settings")]);
    sidebar.add_top_bar(&search);
    let list = gtk::ListBox::builder()
        .css_classes(["navigation-sidebar"])
        .build();
    let mut rows = Vec::new();
    for section in SECTIONS {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        item.append(&gtk::Image::from_icon_name(section.panel.icon));
        item.append(&gtk::Label::new(Some(section.panel.name)));
        let row = gtk::ListBoxRow::builder().child(&item).build();
        if matches!(
            section.panel.name,
            "Connections" | "Default Apps" | "System"
        ) {
            row.add_css_class("section-start");
        }
        list.append(&row);
        rows.push(row);
    }
    let empty = a5os_ui::empty_state("system-search-symbolic", "No matches", "Try another search");
    empty.set_visible(false);
    let results = gtk::Box::new(gtk::Orientation::Vertical, 12);
    results.append(&list);
    results.append(&empty);
    sidebar.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&results)
            .build(),
    ));
    split.set_sidebar(Some(&adw::NavigationPage::new(&sidebar, "Settings")));
    let content = motion::page_stack();
    let page = adw::NavigationPage::new(&content, "Settings");
    split.set_content(Some(&page));
    let display = glib::clone!(
        #[weak]
        split,
        move |index: usize, route: &str| {
            let view = section_view(index, route);
            page.set_title(SECTIONS[index].panel.name);
            // NavigationSplitView already animates forwards and back on small screens.
            let animate = !split.is_collapsed() || split.shows_content();
            motion::replace_page(&content, &view, animate);
            split.set_show_content(true);
        }
    );
    list.connect_row_activated(glib::clone!(
        #[strong]
        display,
        #[weak]
        search,
        #[strong]
        rows,
        move |_, row| {
            if let Some(index) = rows.iter().position(|item| item == row) {
                display(index, &search.text().trim().to_lowercase());
            }
        }
    ));
    search.connect_changed(glib::clone!(
        #[weak]
        list,
        #[strong]
        rows,
        move |entry| {
            let query = entry.text().trim().to_lowercase();
            let mut found = false;
            let rank = rows
                .iter()
                .zip(SECTIONS)
                .enumerate()
                .map(|(i, (row, section))| {
                    let score = section.panel.rank(&query);
                    row.set_visible(score.is_some());
                    found |= score.is_some();
                    (row.clone(), (score.unwrap_or(routes::Rank::Keyword), i))
                })
                .collect::<std::collections::HashMap<_, _>>();
            list.set_sort_func(move |a, b| rank[a].cmp(&rank[b]).into());
            if query.is_empty() {
                list.remove_css_class("filtered");
            } else {
                list.add_css_class("filtered");
            }
            empty.set_visible(!found);
        }
    ));
    search.connect_activate(glib::clone!(
        #[weak]
        list,
        move |_| {
            if let Some(row) = (0..SECTIONS.len() as i32)
                .filter_map(|i| list.row_at_index(i))
                .find(|row| row.get_visible())
            {
                list.select_row(Some(&row));
                row.activate();
            }
        }
    ));
    search.connect_stop_search(|entry| entry.set_text(""));
    let find = gio::SimpleAction::new("find", None);
    find.connect_activate(glib::clone!(
        #[weak]
        split,
        #[weak]
        search,
        move |_, _| {
            split.set_show_content(false);
            search.grab_focus();
            search.select_region(0, -1);
        }
    ));
    window.add_action(&find);
    app.set_accels_for_action("win.find", &["<Control>f"]);
    app.set_accels_for_action("window.close", &["<Control>w"]);
    let select = gio::SimpleAction::new("section", Some(glib::VariantTy::STRING));
    select.connect_activate(glib::clone!(
        #[weak]
        list,
        #[weak]
        search,
        #[strong]
        display,
        move |_, value| {
            if let Some(route) = value.and_then(|v| v.str()) {
                let index = activation::section(route);
                search.set_text("");
                list.select_row(Some(&rows[index]));
                display(index, route);
            }
        }
    ));
    window.add_action(&select);
    let index = activation::section(route);
    list.select_row(list.row_at_index(index as i32).as_ref());
    display(index, route);
    window.present();
}

fn styles() {
    a5os_appearance::init();
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::gdk::Display::default().unwrap(),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn main() -> glib::ExitCode {
    // The shortcut, desktop menu and Lumen share this command. Dispatch before
    // registering Settings so an open Settings window never takes focus.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "wallpaper")
    {
        return desktop::wallpaper::run();
    }
    let app = adw::Application::builder()
        .application_id("org.a5os.Settings")
        .build();
    app.connect_startup(|app| {
        let updates = gio::SimpleAction::new("updates", None);
        updates.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, _| {
                activate(&app, "updates");
            }
        ));
        app.add_action(&updates);
        activation::compatibility(app);
        styles();
    });
    app.connect_activate(|app| activate(app, "appearance"));
    app.set_flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    app.connect_command_line(|app, command| {
        let args = command.arguments();
        let mut words = args
            .iter()
            .skip(1)
            .filter_map(|s| s.to_str())
            .filter(|s| !s.starts_with('-'));
        let route = words.next().unwrap_or_default();
        activate(app, activation::route(route, words.next()));
        glib::ExitCode::SUCCESS
    });
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidebar_and_launcher_agree_on_search_and_activation() {
        for line in routes::SEARCH_CASES.lines().filter(|s| !s.starts_with('#')) {
            let mut fields = line.split('\t');
            let query = fields.next().unwrap().to_lowercase();
            let expected = fields.next().unwrap();
            let arg = fields.next().unwrap();
            let first = SECTIONS
                .iter()
                .filter_map(|s| Some((s.panel.rank(&query)?, s.panel.id)))
                .min_by_key(|(rank, _)| *rank)
                .unwrap();
            assert_eq!(first.1, expected, "{query}");
            assert_eq!(
                SECTIONS[activation::section(arg)].panel.id,
                expected,
                "{query}"
            );
        }
    }

    #[test]
    fn search_matches_all_words_across_title_and_keywords() {
        let matches = |section: &Section, query: &str| {
            section.panel.rank(&query.trim().to_lowercase()).is_some()
        };
        assert!(matches(&SECTIONS[1], " TOP  dock "));
        assert!(!matches(&SECTIONS[1], "dock bluetooth"));
        assert!(SECTIONS.iter().all(|s| matches(s, " ")));
        assert!(matches(&SECTIONS[0], "accent theme"));
        assert!(matches(&SECTIONS[0], "system overlays"));
        assert!(matches(&SECTIONS[2], "tiling gaps"));
        assert!(matches(&SECTIONS[3], "resize keys"));
        assert!(matches(&SECTIONS[4], "language"));
    }
}

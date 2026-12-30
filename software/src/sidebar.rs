use crate::{Store, TABS, views::text};
use adw::prelude::*;
use gtk::{Orientation::Horizontal, gio, glib};
use std::rc::Rc;

pub const CATEGORIES: [(&str, &str, &str); 8] = [
    ("Graphics", "Graphics", "applications-graphics-symbolic"),
    ("AudioVideo", "Media", "audio-headphones-symbolic"),
    ("Game", "Games", "input-gaming-symbolic"),
    ("Office", "Office", "x-office-document-symbolic"),
    ("Network", "Internet", "web-browser-symbolic"),
    ("Development", "Development", "utilities-terminal-symbolic"),
    ("Education", "Education", "applications-science-symbolic"),
    ("Utility", "Utilities", "applications-utilities-symbolic"),
];

pub struct Sidebar {
    pub split: adw::OverlaySplitView,
    pub list: gtk::ListBox,
    pub source: gtk::Label,
    badges: Vec<gtk::Label>,
}

impl Sidebar {
    pub fn new(
        window: &adw::ApplicationWindow,
        nav: &adw::NavigationView,
        header: &adw::HeaderBar,
    ) -> Self {
        let sidebar = adw::ToolbarView::new();
        sidebar.add_css_class("a5os-sidebar");
        let bar = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("Software", "");
        // The catalog's source and size sit under the app name, like the
        // device path in Disks.
        let source = gtk::Label::new(Some("Flatpak"));
        source
            .bind_property("label", &title, "subtitle")
            .sync_create()
            .build();
        bar.set_title_widget(Some(&title));
        sidebar.add_top_bar(&bar);

        let list = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .build();
        let mut badges = Vec::new();
        let mut add = |title: &str, icon: &str| {
            let item = gtk::Box::new(Horizontal, 12);
            item.append(&gtk::Image::from_icon_name(icon));
            let label = text(title, &[]);
            label.set_hexpand(true);
            item.append(&label);
            let badge = text("", &["a5os-caption", "a5os-muted", "numeric"]);
            item.append(&badge);
            badges.push(badge);
            let row = gtk::ListBoxRow::builder().child(&item).build();
            list.append(&row);
            row
        };
        for (_, title, icon) in TABS {
            add(title, icon);
        }
        add("All Apps", "view-app-grid-symbolic").add_css_class("section-start");
        for (_, title, icon) in CATEGORIES {
            add(title, icon).set_visible(false);
        }
        list.select_row(list.row_at_index(0).as_ref());
        sidebar.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&list)
                .build(),
        ));

        let split = adw::OverlaySplitView::builder()
            .min_sidebar_width(210.)
            .max_sidebar_width(244.)
            .sidebar_width_fraction(0.215)
            .sidebar(&sidebar)
            .content(nav)
            .build();
        header.pack_start(&a5os_appearance::sidebar_button(
            window,
            &split,
            &list,
            "Show Sidebar (F9)",
        ));
        let menu = a5os_ui::menu_button("open-menu-symbolic", "Open Main Menu");
        let model = gio::Menu::new();
        for (key, title, _) in TABS {
            model.append(Some(title), Some(&format!("win.{key}")));
        }
        let tools = gio::Menu::new();
        tools.append(Some("Update History"), Some("win.history"));
        tools.append(Some("Search Apps and Tools"), Some("win.search"));
        tools.append(Some("Focus Sidebar"), Some("win.sidebar"));
        tools.append(Some("Refresh"), Some("win.refresh"));
        model.append_section(None, &tools);
        menu.set_menu_model(Some(&model));
        header.pack_end(&menu);
        let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh (Ctrl+R)");
        refresh.set_action_name(Some("win.refresh"));
        header.pack_end(&refresh);

        let narrow =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 720sp").unwrap());
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        // Search needs the room. Refresh stays in the menu and on Ctrl+R.
        narrow.add_setter(&refresh, "visible", Some(&false.to_value()));
        window.add_breakpoint(narrow);
        Self {
            split,
            list,
            source,
            badges,
        }
    }

    /// The Installed count. It changes after each verified installation or
    /// removal, so open pages can follow it.
    pub fn installed(&self) -> &gtk::Label {
        &self.badges[1]
    }

    pub fn count(&self, index: usize, n: usize) {
        self.badges[index].set_label(&if n == 0 { String::new() } else { n.to_string() });
    }

    pub fn dismiss(&self) {
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }
}

impl Store {
    pub fn navigate(self: &Rc<Self>, index: usize) {
        self.request.take();
        self.nav.pop_to_tag("root");
        self.sidebar.dismiss();
        self.sidebar
            .list
            .select_row(self.sidebar.list.row_at_index(index as i32).as_ref());
        self.search.set_text("");
        self.section.set(index);
        let page = TABS.get(index).unwrap_or(&TABS[0]).0;
        self.views.set_visible_child_name(page);
        match page {
            "updates" => self.load_updates(),
            "explore" => self.reset_search(),
            "shortlist" => self.compare(),
            "labs" => self.labs(),
            "installed" => self.read_tools(),
            _ => {}
        }
        self.ensure_catalog();
        self.spinning();
    }

    pub fn connect_sidebar(self: &Rc<Self>) {
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_| {
                let list = &s.sidebar.list;
                list.select_row(list.row_at_index(s.section.get() as i32).as_ref());
            }
        ));
        self.sidebar.list.add_controller(focus);
        self.sidebar.list.connect_row_activated(glib::clone!(
            #[weak(rename_to=s)]
            self,
            move |_, row| s.navigate(row.index() as usize)
        ));
    }
}

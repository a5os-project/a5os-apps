//! Filter the actual controls so changes stay live and open groups survive a search.
use super::bindings;
use crate::widgets::group;
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

mod catalog;
pub(super) mod keys;

struct Shortcut {
    row: adw::ActionRow,
    prefs: gio::Settings,
    key: String,
    toggle: Option<&'static str>,
    caps: gtk::Box,
    labels: RefCell<Vec<String>>,
}

impl Shortcut {
    fn new(prefs: &gio::Settings, key: &str, title: &str) -> Self {
        let row = adw::ActionRow::builder()
            .title(title)
            .use_markup(false)
            .build();
        let name = key.to_string();
        prefs.bind_writable(key, &row, "activatable", false);
        row.connect_activated(glib::clone!(
            #[strong]
            prefs,
            move |row| bindings::edit(row, &prefs, &name)
        ));
        let shortcut = Self::with_row(prefs, key, row, None);
        let edit = gtk::Image::from_icon_name("document-edit-symbolic");
        edit.add_css_class("dim-label");
        shortcut
            .row
            .bind_property("activatable", &edit, "visible")
            .sync_create()
            .build();
        shortcut.row.add_suffix(&edit);
        shortcut
    }

    fn terminal(
        prefs: &gio::Settings,
        key: &'static str,
        title: &str,
        accel: &'static str,
    ) -> Self {
        let row = adw::ActionRow::builder()
            .title(title)
            .use_markup(false)
            .build();
        let shortcut = Self::with_row(prefs, key, row, Some(accel));
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        shortcut.row.add_suffix(&switch);
        shortcut.row.set_activatable_widget(Some(&switch));
        prefs
            .bind(key, &switch, "active")
            .mapping(move |v, _| {
                Some(
                    v.get::<Vec<String>>()?
                        .iter()
                        .any(|s| s == accel)
                        .to_value(),
                )
            })
            .set_mapping(glib::clone!(
                #[strong]
                prefs,
                move |v, _| {
                    let mut keys = prefs.get::<Vec<String>>(key);
                    keys.retain(|s| s != accel);
                    if v.get::<bool>().ok()? {
                        keys.push(accel.to_owned());
                    }
                    Some(keys.to_variant())
                }
            ))
            .build();
        shortcut
    }

    fn with_row(
        prefs: &gio::Settings,
        key: &str,
        row: adw::ActionRow,
        toggle: Option<&'static str>,
    ) -> Self {
        let caps = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .spacing(5)
            .margin_top(8)
            .margin_bottom(8)
            .build();
        row.add_suffix(&caps);
        Self {
            row,
            prefs: prefs.clone(),
            key: key.to_owned(),
            toggle,
            caps,
            labels: RefCell::default(),
        }
    }

    fn matches(&self, query: &str, category: &str) -> bool {
        let action = self.key.trim_start_matches("a5os-").replace('-', " ");
        let text = format!(
            "{} {} {action} {category}",
            self.row.title(),
            self.row.subtitle().unwrap_or_default()
        );
        keys::matches(&text, &self.labels.borrow(), query)
    }

    fn refresh(&self) {
        let mut accels = self.prefs.get::<Vec<String>>(&self.key);
        accels.retain(|s| !s.is_empty());
        // A terminal switch controls one key only, even when other bindings exist.
        let mut disabled = accels.is_empty();
        if let Some(toggle) = self.toggle {
            disabled = !accels.iter().any(|s| s == toggle);
            accels.retain(|s| s != toggle);
            let extra = accels
                .iter()
                .map(|s| keys::label(s))
                .collect::<Vec<_>>()
                .join(", ");
            self.row.set_subtitle(&if extra.is_empty() {
                String::new()
            } else {
                format!("Also assigned: {extra}")
            });
            accels.insert(0, toggle.to_owned());
        }
        let mut labels = accels.iter().map(|s| keys::label(s)).collect::<Vec<_>>();
        let shown = if self.toggle.is_some() {
            &accels[..1]
        } else {
            &accels
        };
        keys::render(&self.caps, shown);
        if disabled {
            labels.push("Disabled".into());
        }
        self.row
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Description(&labels.join(" or "))]);
        self.labels.replace(labels);
    }
}

struct ShortcutGroup {
    group: adw::PreferencesGroup,
    lists: Vec<ShortcutList>,
}

struct ShortcutList {
    expander: Option<(adw::ExpanderRow, gtk::Label)>,
    expanded_before_search: Cell<Option<bool>>,
    rows: Vec<Rc<Shortcut>>,
}

impl ShortcutGroup {
    fn new(page: &adw::PreferencesPage, title: &str) -> Self {
        Self {
            group: group(page, title),
            lists: Vec::new(),
        }
    }

    fn add(&mut self, rows: Vec<Shortcut>) {
        for item in &rows {
            self.group.add(&item.row);
        }
        self.lists.push(ShortcutList {
            expander: None,
            expanded_before_search: Cell::new(None),
            rows: rows.into_iter().map(Rc::new).collect(),
        });
    }

    fn expand(&mut self, title: &str, detail: &str, icon: &str, rows: Vec<Shortcut>) {
        if rows.is_empty() {
            return;
        }
        let expander = adw::ExpanderRow::builder()
            .title(title)
            .subtitle(detail)
            .use_markup(false)
            .build();
        let image = gtk::Image::from_icon_name(icon);
        image.add_css_class("shortcut-icon");
        expander.add_prefix(&image);
        let count = gtk::Label::builder()
            .label(rows.len().to_string())
            .css_classes(["shortcut-count", "a5os-caption"])
            .valign(gtk::Align::Center)
            .build();
        expander.add_suffix(&count);
        for item in &rows {
            expander.add_row(&item.row);
        }
        self.group.add(&expander);
        self.lists.push(ShortcutList {
            expander: Some((expander, count)),
            expanded_before_search: Cell::new(None),
            rows: rows.into_iter().map(Rc::new).collect(),
        });
    }

    fn items(&self) -> impl Iterator<Item = &Rc<Shortcut>> {
        self.lists.iter().flat_map(|list| &list.rows)
    }

    fn filter(&self, query: &str, include_categories: bool) -> usize {
        let mut found = 0;
        for list in &self.lists {
            let category = if include_categories {
                let name = list
                    .expander
                    .as_ref()
                    .map(|(e, _)| e.title())
                    .unwrap_or_default();
                format!("{} {name}", self.group.title())
            } else {
                String::new()
            };
            let mut matches = 0;
            for item in &list.rows {
                let show = query.is_empty() || item.matches(query, &category);
                item.row.set_visible(show);
                matches += usize::from(show);
            }
            if let Some((expander, count)) = &list.expander {
                count.set_label(&matches.to_string());
                let expand = if query.is_empty() {
                    list.expanded_before_search
                        .take()
                        .unwrap_or(expander.is_expanded())
                } else {
                    if list.expanded_before_search.get().is_none() {
                        list.expanded_before_search
                            .set(Some(expander.is_expanded()));
                    }
                    matches > 0
                };
                if expand != expander.is_expanded() {
                    expander.set_visible(false);
                    expander.set_expanded(expand);
                }
                expander.set_visible(matches > 0);
            }
            found += matches;
        }
        self.group.set_visible(found > 0 || query.is_empty());
        found
    }
}

pub fn shortcuts(page: &adw::PreferencesPage) {
    page.add_css_class("shortcut-page");
    let filter = gtk::SearchEntry::builder()
        .placeholder_text("Find an action or key combination")
        .build();
    let search = group(page, "");
    let help = "Select a shortcut to edit it. Super is the Windows or Command key.";
    let hint = gtk::Label::builder()
        .label(help)
        .xalign(0.)
        .wrap(true)
        .margin_top(8)
        .css_classes(["a5os-caption", "a5os-muted"])
        .build();
    search.add(&filter);
    search.add(&hint);
    let groups = Rc::new(catalog::groups(page));
    let empty = a5os_ui::empty_state(
        "system-search-symbolic",
        "No shortcuts found",
        "Try an action like “Lock” or a key like “F12”.",
    );
    empty.set_visible(false);
    search.add(&empty);

    // Prefer action names over broad category matches. "Terminal" should only
    // show its two shortcuts, while "tiling F8" can also use the group title.
    let apply = Rc::new(glib::clone!(
        #[strong]
        groups,
        move |query: &str| {
            let include_categories = !query.is_empty()
                && !groups
                    .iter()
                    .flat_map(ShortcutGroup::items)
                    .any(|item| item.matches(query, ""));
            let found: usize = groups
                .iter()
                .map(|group| group.filter(query, include_categories))
                .sum();
            empty.set_visible(found == 0 && !query.is_empty());
            hint.set_visible(found > 0 || query.is_empty());
            hint.set_label(&if query.is_empty() {
                help.to_owned()
            } else if found == 1 {
                "1 shortcut found".to_owned()
            } else {
                format!("{found} shortcuts found")
            });
        }
    ));
    for item in groups.iter().flat_map(ShortcutGroup::items) {
        item.refresh();
        item.prefs.connect_changed(
            Some(&item.key),
            glib::clone!(
                #[weak]
                filter,
                #[weak]
                apply,
                #[weak]
                item,
                move |_, _| {
                    item.refresh();
                    let text = filter.text();
                    if !text.trim().is_empty() {
                        apply(text.trim());
                    }
                }
            ),
        );
    }
    filter.connect_activate(glib::clone!(
        #[strong]
        groups,
        move |entry| {
            if entry.text().trim().is_empty() {
                return;
            }
            if let Some(item) = groups
                .iter()
                .flat_map(ShortcutGroup::items)
                .find(|item| item.row.get_visible() && item.row.is_activatable())
            {
                let row = &item.row;
                if item.toggle.is_some() {
                    row.grab_focus();
                } else {
                    ActionRowExt::activate(row);
                }
            }
        }
    ));
    filter.connect_changed(glib::clone!(
        #[weak]
        page,
        move |entry| {
            apply(entry.text().trim());
            page.scroll_to_top();
        }
    ));
    filter.connect_stop_search(|entry| entry.set_text(""));
    page.connect_map(move |_| {
        filter.grab_focus();
    });
}

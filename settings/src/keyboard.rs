//! Keyboard layouts and input methods of this account. GNOME Shell applies
//! each change at once. The keyboard of the disk, sign-in and console prompts
//! belongs to the system and is only shown here.
use crate::{
    services::Service,
    widgets::{error, group, info, settings, switch},
};
use adw::prelude::*;
use catalog::{Catalog, Kind};
use gtk::{gio, glib};
use sources::{CAPS_LOCK, COMPOSE, Family, KEYS, SCHEMA, Snapshot, Source, xkb};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};

mod catalog;
mod picker;
mod sources;
#[cfg(test)]
mod tests;

const LOCALED: &str = "org.freedesktop.locale1";
const SWITCH_SCHEMA: &str = "org.gnome.desktop.wm.keybindings";
const SWITCH_KEY: &str = "switch-input-source";

struct Page {
    prefs: gio::Settings,
    group: adw::PreferencesGroup,
    loading: adw::ActionRow,
    rows: RefCell<Vec<adw::ActionRow>>,
    add: gtk::Button,
    undo: gtk::Button,
    notice: adw::PreferencesGroup,
    notice_row: adw::ActionRow,
    system_row: adw::ActionRow,
    catalog: OnceCell<Rc<Catalog>>,
    /// Layouts of the prompts outside the session. They start on the first.
    system: RefCell<Vec<Source>>,
    history: RefCell<Vec<Snapshot>>,
    /// The list this page wrote last. Any other change ends the undo history.
    written: RefCell<Option<Vec<Source>>>,
    focus: Cell<Option<usize>>,
}

impl Page {
    /// Before the first sign-in the list is empty and the system's applies.
    fn current(&self) -> Snapshot {
        let mut current = Snapshot::read(&self.prefs);
        if current.sources.is_empty() {
            current.sources = self.system.borrow().clone();
        }
        if current.sources.is_empty() {
            current.sources.push(xkb("us"));
        }
        current
    }

    fn name(&self, source: &Source) -> String {
        match self.catalog.get() {
            Some(catalog) => catalog.name(source).to_owned(),
            None => source.1.clone(),
        }
    }

    /// Tell a screen reader what a change did. The rows only show the result.
    fn announce(&self, message: &str) {
        self.add
            .announce(message, gtk::AccessibleAnnouncementPriority::Medium);
    }

    fn write(&self, next: &Snapshot, focus: usize, message: &str) -> bool {
        self.focus.set(Some(focus));
        self.written.replace(Some(next.sources.clone()));
        if let Err(err) = next.write() {
            self.focus.set(None);
            error(&self.group, "Could not save your layouts", &err.to_string());
            return false;
        }
        self.announce(message);
        true
    }

    fn change(&self, next: &Snapshot, focus: usize, message: &str) {
        let before = Snapshot::read(&self.prefs);
        // Record it first. The list may already be drawn again while writing.
        self.history.borrow_mut().push(before);
        if !self.write(next, focus, message) {
            self.history.borrow_mut().pop();
        }
    }

    fn undo(&self) {
        let last = self.history.borrow_mut().pop();
        if let Some(before) = last
            && !self.write(&before, 0, "Change undone")
        {
            self.history.borrow_mut().push(before);
        }
    }

    fn insert(&self, source: Source) {
        let current = self.current();
        let name = self.name(&source);
        if let Some(next) = current.add(source) {
            let last = next.sources.len() - 1;
            self.change(&next, last, &format!("{name} added"));
        }
    }

    fn remove(&self, index: usize) {
        let current = self.current();
        if let Some(catalog) = self.catalog.get()
            && current.removable(index, |source| catalog.works(source))
        {
            let name = self.name(&current.sources[index]);
            let focus = index.min(current.sources.len() - 2);
            self.change(&current.remove(index), focus, &format!("{name} removed"));
        }
    }

    fn shift(&self, from: usize, to: Option<usize>) {
        let current = self.current();
        let count = current.sources.len();
        if let Some(to) = to.filter(|to| *to < count && from < count) {
            let name = self.name(&current.sources[from]);
            let message = format!("{name} moved to position {} of {count}", to + 1);
            self.change(&current.shift(from, to), to, &message);
        }
    }

    fn row(
        self: &Rc<Self>,
        catalog: &Rc<Catalog>,
        list: &Snapshot,
        index: usize,
    ) -> adw::ActionRow {
        let source = &list.sources[index];
        let name = catalog.name(source);
        let entry = catalog.get(source);
        let row = adw::ActionRow::builder()
            .title(name)
            .use_markup(false)
            .subtitle(match entry.map(|entry| entry.kind) {
                Some(Kind::Layout) => "",
                Some(Kind::Method) => "Input method",
                Some(Kind::Missing(_)) => "Not installed. Skipped when you switch.",
                None => "Not recognized. Skipped when you switch.",
            })
            .build();
        if let Some(Kind::Missing(package)) = entry.map(|entry| entry.kind) {
            let install = gtk::Button::builder()
                .label("How to Install")
                .valign(gtk::Align::Center)
                .build();
            let name = name.to_owned();
            install.connect_clicked(move |button| {
                picker::explain_missing(button, &name, package);
            });
            row.add_suffix(&install);
        }

        let actions = gio::SimpleActionGroup::new();
        let writable = self.prefs.is_writable("sources");
        let last = list.sources.len() - 1;
        let removable = list.removable(index, |source| catalog.works(source));
        for (name, enabled, run) in [
            (
                "up",
                writable && index > 0,
                (|page, index| page.shift(index, index.checked_sub(1))) as fn(&Self, usize),
            ),
            ("down", writable && index < last, |page, index| {
                page.shift(index, Some(index + 1));
            }),
            ("remove", writable && removable, Self::remove),
            ("view", picker::viewable(source), |page, index| {
                if let Some(source) = page.current().sources.get(index) {
                    picker::view(&page.group, source);
                }
            }),
        ] {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(enabled);
            action.connect_activate(glib::clone!(
                #[weak(rename_to = page)]
                self,
                move |_, _| run(&page, index)
            ));
            actions.add_action(&action);
        }
        row.insert_action_group("source", Some(&actions));

        let menu = gio::Menu::new();
        let order = gio::Menu::new();
        let last = gio::Menu::new();
        if entry.is_some_and(|entry| entry.kind == Kind::Layout) && picker::viewable(source) {
            menu.append(Some("Show Layout"), Some("source.view"));
        }
        let keys = gtk::ShortcutController::new();
        for (section, label, action, accel) in [
            (&order, "Move Up", "source.up", "<Alt>Up"),
            (&order, "Move Down", "source.down", "<Alt>Down"),
            (&last, "Remove", "source.remove", "Delete"),
        ] {
            let item = gio::MenuItem::new(Some(label), Some(action));
            item.set_attribute_value("accel", Some(&accel.to_variant()));
            section.append_item(&item);
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(accel),
                Some(gtk::NamedAction::new(action)),
            ));
        }
        menu.append_section(None, &order);
        menu.append_section(None, &last);
        row.add_controller(keys);
        let button = a5os_ui::menu_button("view-more-symbolic", &format!("Options for {name}"));
        button.set_valign(gtk::Align::Center);
        button.set_menu_model(Some(&menu));
        row.add_suffix(&button);
        row.set_activatable_widget(Some(&button));
        // The row names its activatable widget after itself. Say what it does.
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        row
    }

    fn render(self: &Rc<Self>) {
        let Some(catalog) = self.catalog.get() else {
            return;
        };
        let raw = Snapshot::read(&self.prefs).sources;
        if self.written.borrow().as_ref() != Some(&raw) {
            self.history.borrow_mut().clear();
        }
        let list = self.current();
        let old = self.rows.take();
        let focus = self.focus.take().or_else(|| old.iter().position(focused));
        for row in &old {
            self.group.remove(row);
        }
        self.loading.set_visible(false);
        let rows: Vec<_> = (0..list.sources.len())
            .map(|index| self.row(catalog, &list, index))
            .collect();
        for row in &rows {
            self.group.add(row);
        }
        if let Some(row) = focus.and_then(|index| rows.get(index.min(rows.len() - 1))) {
            // At once, or the next key of a quick series finds no row.
            row.grab_focus();
            // A closing menu or dialog still returns the focus to its opener. Take
            // it back then, but not from a row that the person moved to meanwhile.
            glib::idle_add_local_once(glib::clone!(
                #[weak(rename_to = page)]
                self,
                #[weak]
                row,
                move || {
                    if !page.rows.borrow().iter().any(focused) {
                        row.grab_focus();
                    }
                }
            ));
        }
        self.rows.replace(rows);
        self.undo.set_visible(!self.history.borrow().is_empty());
        self.add
            .set_sensitive(self.prefs.is_writable("sources") && !catalog.is_empty());
        self.prompts(&list);
    }

    /// The prompts before the desktop, and a reminder if the list lacks them.
    fn prompts(&self, list: &Snapshot) {
        let system = self.system.borrow();
        let Some(first) = system.first() else {
            return;
        };
        let name = self.name(first);
        self.system_row.set_subtitle(&name);
        self.notice_row
            .set_title(&format!("Password prompts still use {name}"));
        let missing = !list.sources.contains(first);
        if missing && !self.notice.get_visible() {
            self.announce(&format!("Sign-in and disk unlock still use {name}"));
        }
        self.notice.set_visible(missing);
    }
}

fn focused(row: &adw::ActionRow) -> bool {
    row.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) || row.has_focus()
}

async fn system_layouts() -> crate::services::Result<Vec<Source>> {
    let properties = Service::new(LOCALED)
        .await?
        .properties("/org/freedesktop/locale1", LOCALED)
        .await?;
    let text = |key| {
        let value: Option<&glib::Variant> = properties.get(key);
        value.and_then(|value| value.str()).unwrap_or_default()
    };
    Ok(sources::system(text("X11Layout"), text("X11Variant")))
}

/// The first shortcut in the order of the shortcut guide.
fn switch_shortcut(accels: &[String]) -> String {
    use gtk::gdk::ModifierType;
    let Some((key, held)) = accels.iter().find_map(gtk::accelerator_parse) else {
        return "No shortcut set".into();
    };
    [
        (ModifierType::SUPER_MASK, "Super+"),
        (ModifierType::CONTROL_MASK, "Ctrl+"),
        (ModifierType::ALT_MASK, "Alt+"),
        (ModifierType::SHIFT_MASK, "Shift+"),
    ]
    .iter()
    .filter(|(modifier, _)| held.contains(*modifier))
    .map(|(_, name)| (*name).to_owned())
    .chain([gtk::accelerator_get_label(key, ModifierType::empty()).into()])
    .collect()
}

fn shortcut_row(group: &adw::PreferencesGroup) {
    let Some(keys) = settings(group, SWITCH_SCHEMA, &[SWITCH_KEY]) else {
        return;
    };
    let row = info(group, "Switch to the Next Layout", "");
    row.set_subtitle_selectable(false);
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row.set_tooltip_text(Some("Change it in Shortcuts"));
    row.set_activatable(true);
    row.connect_activated(|row| {
        let index = crate::activation::section("shortcuts", None) as u32;
        row.activate_action("win.section", Some(&index.to_variant()))
            .ok();
    });
    keys.bind(SWITCH_KEY, &row, "subtitle")
        .get_only()
        .mapping(|value, _| Some(switch_shortcut(&value.get::<Vec<String>>()?).to_value()))
        .build();
}

fn option_row(group: &adw::PreferencesGroup, prefs: &gio::Settings, family: &'static Family) {
    let row = adw::ComboRow::builder()
        .title(family.title)
        .subtitle(family.detail)
        .build();
    let options = |prefs: &gio::Settings| prefs.get::<Vec<String>>("xkb-options");
    // Replacing the names selects the first one for a moment. That must not
    // overwrite an option that only another program can set.
    let showing = Rc::new(Cell::new(false));
    let shown = showing.clone();
    let show = move |prefs: &gio::Settings, row: &adw::ComboRow| {
        shown.set(true);
        let selected = family.selected(&options(prefs));
        let mut names: Vec<_> = family.choices.iter().map(|(name, _)| *name).collect();
        if selected.is_none() {
            names.push("Custom");
        }
        if row.model().map_or(0, |model| model.n_items()) as usize != names.len() {
            row.set_model(Some(&gtk::StringList::new(&names)));
        }
        row.set_selected(selected.unwrap_or(family.choices.len()) as u32);
        shown.set(false);
    };
    show(prefs, &row);
    prefs.bind_writable("xkb-options", &row, "sensitive", false);
    prefs.connect_changed(
        Some("xkb-options"),
        glib::clone!(
            #[weak]
            row,
            #[strong]
            show,
            move |prefs, _| show(prefs, &row)
        ),
    );
    row.connect_selected_notify(glib::clone!(
        #[strong]
        prefs,
        move |row| {
            let choice = row.selected() as usize;
            if showing.get() || choice >= family.choices.len() {
                return;
            }
            // Saving can replace the names. The row still uses them here.
            glib::idle_add_local_once(glib::clone!(
                #[strong]
                prefs,
                #[strong]
                show,
                #[weak]
                row,
                move || {
                    let current = options(&prefs);
                    if family.selected(&current) == Some(choice) {
                        return;
                    }
                    if let Err(err) = prefs.set("xkb-options", family.select(&current, choice)) {
                        error(&row, "Could not change the key", &err.to_string());
                        show(&prefs, &row);
                    }
                }
            ));
        }
    ));
    group.add(&row);
}

pub fn keyboard(page: &adw::PreferencesPage) {
    let list = group(page, "Layouts and Input Methods");
    let Some(prefs) = settings(&list, SCHEMA, &KEYS) else {
        return;
    };
    list.set_description(Some(
        "A new session starts with the layout you used last. Move one to the top to start with it instead.",
    ));
    let undo = gtk::Button::builder()
        .label("Undo")
        .tooltip_text("Undo the last change to this list (Ctrl+Z)")
        .css_classes(["flat"])
        .visible(false)
        .build();
    let add = gtk::Button::builder()
        .label("Add…")
        .tooltip_text("Add a layout or input method")
        .sensitive(false)
        .build();
    let buttons = gtk::Box::builder()
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();
    buttons.append(&undo);
    buttons.append(&add);
    list.set_header_suffix(Some(&buttons));
    let loading = info(&list, "Loading layouts…", "");

    let notice = group(page, "");
    notice.set_visible(false);
    let notice_row = info(
        &notice,
        "",
        "Sign-in and disk unlock keep this layout. Check that you can still type your password there.",
    );
    notice_row.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
    let restore = gtk::Button::builder()
        .label("Add to List")
        .valign(gtk::Align::Center)
        .build();
    notice_row.add_suffix(&restore);

    let trial = group(page, "");
    trial.add(
        &adw::EntryRow::builder()
            .title("Type here to try your layouts")
            .build(),
    );

    let switching = group(page, "Switching");
    shortcut_row(&switching);
    switch(
        &switching,
        &prefs,
        "per-window",
        "Separate Layout for Each Window",
        "Return to the layout you last used in a window",
    );

    let keys = group(page, "Special Keys");
    option_row(&keys, &prefs, &COMPOSE);
    option_row(&keys, &prefs, &CAPS_LOCK);

    let prompts = group(page, "Sign-In and Disk Unlock");
    prompts.set_description(Some(
        "The disk passphrase, sign-in and text consoles use the system keyboard chosen in setup. Changes on this page do not affect them. The lock screen uses your list above.",
    ));
    let system_row = info(&prompts, "System Keyboard", "Chosen in setup");

    let state = Rc::new(Page {
        prefs: prefs.clone(),
        group: list,
        loading,
        rows: RefCell::default(),
        add,
        undo,
        notice,
        notice_row,
        system_row,
        catalog: OnceCell::new(),
        system: RefCell::default(),
        history: RefCell::default(),
        written: RefCell::default(),
        focus: Cell::default(),
    });
    state.add.connect_clicked(glib::clone!(
        #[weak]
        state,
        move |button| {
            if let Some(catalog) = state.catalog.get() {
                picker::present(
                    button,
                    catalog.clone(),
                    state.current().sources,
                    glib::clone!(
                        #[weak]
                        state,
                        move |source| state.insert(source)
                    ),
                );
            }
        }
    ));
    state.undo.connect_clicked(glib::clone!(
        #[weak]
        state,
        move |_| state.undo()
    ));
    restore.connect_clicked(glib::clone!(
        #[weak]
        state,
        move |_| {
            let first = state.system.borrow().first().cloned();
            if let Some(source) = first {
                state.insert(source);
            }
        }
    ));
    // A text field handles its own undo before this sees the key.
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>z"),
        Some(gtk::CallbackAction::new(glib::clone!(
            #[weak]
            state,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _| {
                state.undo();
                glib::Propagation::Stop
            }
        ))),
    ));
    page.add_controller(shortcuts);
    prefs.connect_changed(
        Some("sources"),
        glib::clone!(
            #[weak]
            state,
            move |_, _| state.render()
        ),
    );

    glib::spawn_future_local(glib::clone!(
        #[weak]
        state,
        async move {
            // The system layout is a hint. The page works without it.
            if let Ok(system) = system_layouts().await {
                state.system.replace(system);
                state.render();
            }
        }
    ));
    glib::spawn_future_local(glib::clone!(
        #[weak]
        state,
        async move {
            let catalog = Catalog::load().await;
            state.catalog.set(Rc::new(catalog)).ok();
            state.render();
        }
    ));
    // The page owns the state. Everything else refers to it weakly.
    page.connect_destroy(move |_| {
        let _owner = &state;
    });
}

//! On-demand startup entries and systemd service controls. No background polling.
mod details;
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::{
    cell::RefCell,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

const DESKTOP: &str = "Desktop Entry";
const DISABLED: &str = "[Desktop Entry]\nType=Application\nHidden=true\nX-A5OS-Monitor=true\n";

#[derive(Clone)]
struct Entry {
    name: String,
    path: PathBuf,
    data: String,
    destination: PathBuf,
    enabled: bool,
    masked: bool,
}

impl Entry {
    fn load(path: PathBuf, destination: PathBuf, masked: bool) -> Option<Self> {
        let data = fs::read_to_string(&path).ok()?;
        let key = glib::KeyFile::new();
        key.load_from_data(&data, glib::KeyFileFlags::NONE).ok()?;
        if key.string(DESKTOP, "Type").ok()?.as_str() != "Application"
            || key.boolean(DESKTOP, "NoDisplay").unwrap_or(false)
            || key
                .has_key(DESKTOP, "X-GNOME-Autostart-Phase")
                .unwrap_or(false)
            || key.string(DESKTOP, "Exec").is_err()
        {
            return None;
        }
        let name = key.locale_string(DESKTOP, "Name", None).ok()?.to_string();
        let enabled = !key.boolean(DESKTOP, "Hidden").unwrap_or(false)
            && key
                .boolean(DESKTOP, "X-GNOME-Autostart-enabled")
                .unwrap_or(true);
        if path != destination && !enabled {
            return None;
        }
        Some(Self {
            name,
            path,
            destination,
            data,
            enabled: enabled && !masked,
            masked,
        })
    }

    fn toggle(&self) -> Result<(), String> {
        let changed = "Startup entry changed. Refresh and try again.";
        if fs::read_to_string(&self.path).ok().as_ref() != Some(&self.data) {
            return Err(changed.into());
        }
        if self.masked {
            if fs::read_to_string(&self.destination).as_deref().ok() != Some(DISABLED) {
                return Err(changed.into());
            }
            return fs::remove_file(&self.destination).map_err(|e| e.to_string());
        }
        if self.path != self.destination {
            // A minimal per-user mask allows package updates to the system file.
            use std::io::Write;
            fs::create_dir_all(self.destination.parent().unwrap()).map_err(|e| e.to_string())?;
            let mut file = fs::File::create_new(&self.destination).map_err(|e| e.to_string())?;
            return file
                .write_all(DISABLED.as_bytes())
                .map_err(|e| e.to_string());
        }
        if self.path.is_symlink() {
            return Err("Use the original file to edit this link.".into());
        }
        let file = gio::File::for_path(&self.path);
        let (original, etag) = file
            .load_contents(gio::Cancellable::NONE)
            .map_err(|e| e.to_string())?;
        if original.as_ref() != self.data.as_bytes() {
            return Err(changed.into());
        }
        let key = glib::KeyFile::new();
        key.load_from_data(
            &self.data,
            glib::KeyFileFlags::KEEP_COMMENTS | glib::KeyFileFlags::KEEP_TRANSLATIONS,
        )
        .map_err(|e| e.to_string())?;
        key.set_boolean(DESKTOP, "Hidden", self.enabled);
        if key
            .has_key(DESKTOP, "X-GNOME-Autostart-enabled")
            .unwrap_or(false)
        {
            key.set_boolean(DESKTOP, "X-GNOME-Autostart-enabled", !self.enabled);
        }
        file.replace_contents(
            key.to_data().as_bytes(),
            etag.as_deref(),
            false,
            gio::FileCreateFlags::REPLACE_DESTINATION,
            gio::Cancellable::NONE,
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
}

fn startup(user: &Path, system: &[PathBuf]) -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut masked = HashSet::new();
    let mut result = Vec::new();
    for root in std::iter::once(user).chain(system.iter().map(PathBuf::as_path)) {
        let Ok(dir) = fs::read_dir(root.join("autostart")) else {
            continue;
        };
        for file in dir.flatten() {
            let path = file.path();
            let id = file.file_name();
            if path.extension().is_none_or(|ext| ext != "desktop") || !path.is_file() {
                continue;
            }
            if root == user && fs::read_to_string(&path).as_deref().ok() == Some(DISABLED) {
                masked.insert(id);
                continue;
            }
            if seen.insert(id.clone())
                && let Some(entry) =
                    Entry::load(path, user.join("autostart").join(&id), masked.contains(&id))
            {
                result.push(entry);
            }
        }
    }
    result.sort_by_cached_key(|e| e.name.to_lowercase());
    result
}

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Startup,
    Services,
}

#[derive(Clone)]
enum Action {
    Startup(Entry),
    Unit(gio::BusType, String, bool, String),
}

struct Item {
    name: String,
    detail: String,
    action: Action,
}

async fn systemd(
    bus: gio::BusType,
    method: &str,
    parameters: glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    gio::bus_get_future(bus)
        .await?
        .call_future(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            method,
            Some(&parameters),
            None,
            if method.starts_with("List") {
                gio::DBusCallFlags::NO_AUTO_START
            } else {
                gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION
            },
            if method.starts_with("List") {
                5000
            } else {
                120000
            },
        )
        .await
}

async fn services(bus: gio::BusType) -> Result<Vec<Item>, String> {
    let result = systemd(
        bus,
        "ListUnitsByPatterns",
        (Vec::<String>::new(), vec!["*.service"]).to_variant(),
    )
    .await
    .map_err(|e| e.to_string())?;
    if result.type_().as_str() != "(a(ssssssouso))" {
        return Err("Unexpected systemd response".into());
    }
    let mut items = Vec::new();
    for unit in result.child_value(0).iter() {
        let field = |i| unit.child_value(i).str().unwrap_or_default().to_owned();
        let id = field(0);
        let state = field(3);
        if !id.ends_with(".service") || field(2) != "loaded" {
            continue;
        }
        items.push(Item {
            name: id.clone(),
            detail: format!("{} · {}", field(4), field(1)),
            action: Action::Unit(bus, id, state == "active", field(6)),
        });
    }
    items.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(items)
}

pub struct Management {
    pub view: gtk::Box,
    pub search: gtk::SearchEntry,
    list: gtk::ListBox,
    scope: gtk::DropDown,
    message: gtk::Label,
    items: RefCell<Vec<Item>>,
    page: Page,
    refresh: gtk::Button,
}

impl Management {
    pub fn new(page: Page) -> Rc<Self> {
        let view = gtk::Box::new(Vertical, 12);
        view.add_css_class("a5os-page");
        let bar = gtk::Box::new(Horizontal, 10);
        let scope = gtk::DropDown::from_strings(&["User services", "System services"]);
        scope.set_visible(page == Page::Services);
        bar.append(&scope);
        let search = gtk::SearchEntry::builder()
            .hexpand(true)
            .placeholder_text("Search")
            .build();
        bar.append(&search);
        let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh");
        bar.append(&refresh);
        view.append(&bar);
        let message = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .css_classes(["a5os-muted"])
            .build();
        view.append(&message);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .valign(gtk::Align::Start)
            .build();
        view.append(
            &gtk::ScrolledWindow::builder()
                .child(&list)
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
        );
        let this = Rc::new(Self {
            view,
            scope,
            search,
            refresh,
            list,
            message,
            items: RefCell::default(),
            page,
        });
        this.view.connect_map(glib::clone!(
            #[weak]
            this,
            move |_| this.reload()
        ));
        this.scope.connect_selected_notify(glib::clone!(
            #[weak]
            this,
            move |_| this.reload()
        ));
        this.refresh.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| this.reload()
        ));
        this.search.connect_search_changed(glib::clone!(
            #[weak]
            this,
            move |_| this.render()
        ));
        this.search.connect_stop_search(|entry| entry.set_text(""));
        this
    }

    fn busy(&self, busy: bool) {
        self.scope.set_sensitive(!busy);
        self.refresh.set_sensitive(!busy);
        self.list.set_sensitive(!busy);
        self.search.set_sensitive(!busy);
    }

    fn reload(self: &Rc<Self>) {
        if !self.refresh.is_sensitive() {
            return;
        }
        self.busy(true);
        self.message.set_label("Loading…");
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = if this.page == Page::Startup {
                let entries = gio::spawn_blocking(|| {
                    startup(&glib::user_config_dir(), &glib::system_config_dirs())
                })
                .await
                .map_err(|_| "Couldn’t read startup apps".to_owned());
                match entries {
                    Err(e) => Err(e),
                    Ok(entries) => {
                        let times = glib::future_with_timeout(
                            std::time::Duration::from_millis(150),
                            details::timings(&entries),
                        )
                        .await
                        .unwrap_or_default();
                        let mut items: Vec<_> = entries
                            .into_iter()
                            .map(|e| Item {
                                name: e.name.clone(),
                                detail: if e.enabled { "Enabled" } else { "Disabled" }.into(),
                                action: Action::Startup(e),
                            })
                            .collect();
                        for (index, time) in times {
                            items[index]
                                .detail
                                .push_str(&format!(" · Last activation {time}"));
                        }
                        Ok(items)
                    }
                }
            } else {
                services(if this.scope.selected() == 0 {
                    gio::BusType::Session
                } else {
                    gio::BusType::System
                })
                .await
            };
            this.busy(false);
            match result {
                Ok(items) => {
                    this.items.replace(items);
                    this.render();
                }
                Err(error) => {
                    this.items.borrow_mut().clear();
                    this.list.remove_all();
                    this.message.set_label(&error);
                }
            }
        });
    }

    fn render(self: &Rc<Self>) {
        self.list.remove_all();
        let query = self.search.text().trim().to_lowercase();
        let items = self.items.borrow();
        let mut count = 0;
        for item in items.iter().filter(|item| {
            item.name.to_lowercase().contains(&query) || item.detail.to_lowercase().contains(&query)
        }) {
            count += 1;
            if count > 80 {
                continue;
            }
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&item.name)
                .subtitle(&item.detail)
                .title_lines(1)
                .subtitle_lines(2)
                .build();
            if let Action::Unit(bus, id, _, path) = item.action.clone() {
                let info =
                    a5os_ui::button("dialog-information-symbolic", "Service details and logs");
                info.set_valign(gtk::Align::Center);
                info.connect_clicked(glib::clone!(
                    #[weak(rename_to=this)]
                    self,
                    move |_| details::show(&this.view, bus, id.clone(), path.clone())
                ));
                row.add_suffix(&info);
            }
            let actions: &[&str] = match &item.action {
                Action::Startup(e) => {
                    if e.enabled {
                        &["Disable"]
                    } else {
                        &["Enable"]
                    }
                }
                Action::Unit(_, _, true, _) => &["Restart", "Stop"],
                Action::Unit(_, _, false, _) => &["Start"],
            };
            for &verb in actions {
                let button = gtk::Button::builder()
                    .label(verb)
                    .valign(gtk::Align::Center)
                    .build();
                let action = item.action.clone();
                let name = item.name.clone();
                button.connect_clicked(glib::clone!(
                    #[weak(rename_to=this)]
                    self,
                    move |_| this.confirm(&name, verb, action.clone())
                ));
                row.add_suffix(&button);
            }
            self.list.append(&row);
        }
        self.message.set_label(if count == 0 {
            "No matching entries"
        } else if count > 80 {
            "First 80 results · Search to narrow the list"
        } else if self.page == Page::Startup {
            "Changes apply at your next sign-in."
        } else {
            "Loaded services · Refresh to see the latest state."
        });
    }

    fn confirm(self: &Rc<Self>, name: &str, verb: &'static str, action: Action) {
        let body = match action {
            Action::Startup(_) => "This changes startup for your account only.",
            Action::Unit(gio::BusType::System, _, _, _) => {
                "This can interrupt work for everyone on this computer."
            }
            _ => "This can interrupt your current session.",
        };
        let alert = adw::AlertDialog::new(Some(&format!("{verb} {name}?")), Some(body));
        alert.set_heading_use_markup(false);
        alert.add_responses(&[("cancel", "Cancel"), ("apply", verb)]);
        alert.set_default_response(Some("cancel"));
        alert.set_close_response("cancel");
        if matches!(verb, "Stop" | "Restart") {
            alert.set_response_appearance("apply", adw::ResponseAppearance::Destructive);
        }
        alert.connect_response(
            Some("apply"),
            glib::clone!(
                #[weak(rename_to=this)]
                self,
                move |_, _| {
                    let action = action.clone();
                    this.busy(true);
                    let this = this.clone();
                    glib::spawn_future_local(async move {
                        let result = match action {
                            Action::Startup(entry) => {
                                gio::spawn_blocking(move || entry.toggle()).await.unwrap()
                            }
                            Action::Unit(bus, id, _, _) => {
                                let method = match verb {
                                    "Stop" => "StopUnit",
                                    "Restart" => "RestartUnit",
                                    _ => "StartUnit",
                                };
                                systemd(bus, method, (id, "fail").to_variant())
                                    .await
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            }
                        };
                        this.busy(false);
                        if let Err(message) = result {
                            a5os_ui::error_dialog("Couldn’t apply change", &message)
                                .present(Some(&this.view));
                        }
                        this.reload();
                    });
                }
            ),
        );
        alert.present(Some(&self.view));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overrides_are_private_reversible_and_conflict_checked() {
        let root =
            std::env::temp_dir().join(format!("a5os-monitor-{}", glib::uuid_string_random()));
        fs::create_dir(&root).unwrap();
        let user = root.join("user");
        let system = root.join("system");
        let app = system.join("autostart/test.desktop");
        let local = user.join("autostart/test.desktop");
        let data = "[Desktop Entry]\nType=Application\nName=Test\nExec=/bin/true\n";
        fs::create_dir_all(app.parent().unwrap()).unwrap();
        fs::write(&app, data).unwrap();
        let entry = || startup(&user, std::slice::from_ref(&system)).pop().unwrap();
        entry().toggle().unwrap();
        assert_eq!(fs::read_to_string(&app).unwrap(), data);
        assert!(!entry().enabled);
        entry().toggle().unwrap();
        assert!(!local.exists());
        fs::write(&local, data).unwrap();
        entry().toggle().unwrap();
        assert!(!entry().enabled);
        let stale = entry();
        fs::write(&local, "# user edits").unwrap();
        assert!(stale.toggle().is_err());
        assert_eq!(fs::read_to_string(&local).unwrap(), "# user edits");
        fs::remove_dir_all(root).unwrap();
    }
}

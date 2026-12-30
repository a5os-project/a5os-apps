//! Entry points only select a view. An app ID or link is never permission
//! to launch a program, install anything or replace a software source.
use crate::{Store, views};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

pub fn register(app: &adw::Application) {
    let details =
        gio::SimpleAction::new("details", Some(&<(String, String)>::static_variant_type()));
    details.connect_activate(glib::clone!(
        #[weak]
        app,
        move |_, value| {
            if let Some((id, _)) = value.and_then(|v| v.get::<(String, String)>()) {
                app.activate();
                if let Some(window) = app.active_window().and_downcast::<adw::ApplicationWindow>()
                    && window.visible_dialog().is_none()
                {
                    let _ = gtk::prelude::WidgetExt::activate_action(
                        &window,
                        "win.details",
                        Some(&id.to_variant()),
                    );
                }
            }
        }
    ));
    app.add_action(&details);
    // GNOME Shell 51 uses this fixed name and (ss) action in its app menu.
    // Keep the compatibility name local to A5OS and never replace an owner.
    if std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|s| s.split(':').any(|d| d == "A5OS")) {
        let alias = gio::Application::new(
            Some("org.gnome.Software"),
            gio::ApplicationFlags::IS_SERVICE,
        );
        alias.add_action(&details);
        alias.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_| app.activate()
        ));
        if let Err(error) = alias.register(gio::Cancellable::NONE) {
            eprintln!("Shell app details unavailable: {error}");
        }
        app.set_default();
        app.connect_shutdown(move |_| {
            let _keep_registered = &alias;
        });
    }
}

pub fn app_id(raw: &str) -> Option<&str> {
    let id = raw.strip_suffix(".desktop").unwrap_or(raw);
    (!id.is_empty()
        && id.len() <= 255
        && !id.starts_with(['-', '.'])
        && id.split('.').all(|part| !part.is_empty())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c)))
    .then_some(id)
}

pub fn link_id(uri: &str) -> Option<&str> {
    if let Some(id) = uri.strip_prefix("appstream:") {
        let id = id.strip_prefix("//").unwrap_or(id);
        return app_id(id.strip_suffix('/').unwrap_or(id));
    }
    // A web page can point to an app, but cannot supply a repository,
    // a key or an installer. Resolve the name against the local catalog.
    let id = uri
        .strip_prefix("flatpak+https://dl.flathub.org/repo/appstream/")
        .or_else(|| uri.strip_prefix("flatpak+https://flathub.org/repo/appstream/"))?;
    app_id(id.strip_suffix(".flatpakref")?)
}

impl Store {
    pub fn request_details(self: &Rc<Self>, raw: &str) {
        let Some(id) = app_id(raw) else {
            self.toast("Invalid application ID.");
            return;
        };
        self.navigate(0);
        let id = gio_unix::DesktopAppInfo::new(&format!("{id}.desktop"))
            .and_then(|desktop| desktop.string("X-Flatpak"))
            .filter(|s| app_id(s).is_some())
            .map_or_else(|| id.to_owned(), |id| id.to_string());
        self.search.set_text(&id);
        self.request.replace(Some(id));
        self.resolve_request();
    }

    pub fn resolve_request(self: &Rc<Self>) {
        let Some(id) = self.request.borrow().clone() else {
            return;
        };
        let data = self.data.borrow();
        if data.installed.task.is_some() {
            return;
        }
        let installed = data
            .installed
            .value
            .iter()
            .flatten()
            .find(|app| app.id == id);
        let catalog = data.catalog.value.as_ref();
        let found = installed
            .or_else(|| catalog.and_then(|c| c.by_id(&id)))
            .cloned();
        if found.is_none() && data.catalog.task.is_some() {
            return;
        }
        drop(data);
        self.request.take();
        if self.search.text() != id
            || self.nav.visible_page().and_then(|p| p.tag()).as_deref() != Some("root")
        {
            return;
        }
        if let Some(app) = found {
            self.show(app);
            return;
        }
        // Keep native launchers useful even without Flathub or a network.
        let Some(desktop) = gio_unix::DesktopAppInfo::new(&format!("{id}.desktop")) else {
            self.toast("No exact match. Check the app ID or try another search.");
            return;
        };
        let page = views::page();
        let title = views::text(&desktop.display_name(), &["a5os-heading"]);
        if let Some(icon) = desktop.icon() {
            let image = gtk::Image::from_gicon(&icon);
            image.set_pixel_size(64);
            image.set_halign(gtk::Align::Start);
            page.append(&image);
        }
        page.append(&title);
        if let Some(description) = desktop.description() {
            page.append(&views::text(&description, &[]));
        }
        page.append(&views::text(&id, &["a5os-muted"]));
        page.append(&views::text("This launcher is managed outside Flatpak. Use its original installer to update or remove it.", &[]));
        self.push_view("App Details", &page);
    }

    pub fn push_view(&self, title: &str, content: &impl IsA<gtk::Widget>) {
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.add_css_class("a5os-header");
        toolbar.add_top_bar(&header);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        scroll.set_child(Some(
            &adw::Clamp::builder()
                .maximum_size(760)
                .child(content)
                .build(),
        ));
        toolbar.set_content(Some(&scroll));
        self.nav.push(&adw::NavigationPage::new(&toolbar, title));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_are_only_exact_ids() {
        for uri in [
            "appstream:org.kde.krita",
            "appstream://org.kde.krita.desktop/",
            "flatpak+https://dl.flathub.org/repo/appstream/org.kde.krita.flatpakref",
        ] {
            assert_eq!(link_id(uri), Some("org.kde.krita"));
        }
        for uri in [
            "appstream://",
            "appstream://../foo",
            "appstream:--install",
            "appstream:org.kde.krita?install=true",
            "appstream:foo%2Fbar",
            "flatpak+https://untrusted.invalid/app.flatpakref",
        ] {
            assert_eq!(link_id(uri), None);
        }
        assert_eq!(
            app_id("org.mozilla.firefox.desktop"),
            Some("org.mozilla.firefox")
        );
    }
}

//! Shared support for on-demand service pages. Reload from the authoritative
//! source after each operation, including cancellation and permission errors.
use crate::widgets::{error, group, info};
use adw::prelude::*;
use glib::{Variant, variant::ObjectPath};
use gtk::{gio, glib};
use std::{collections::HashMap, ffi::OsStr, time::Duration};

pub type Props = HashMap<String, Variant>;
pub type Result<T = ()> = std::result::Result<T, glib::Error>;
pub fn unavailable(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}

#[derive(Clone)]
pub struct Service(gio::DBusConnection, &'static str);

impl Service {
    pub async fn new(name: &'static str) -> Result<Self> {
        Ok(Self(gio::bus_get_future(gio::BusType::System).await?, name))
    }

    pub fn connection(&self) -> &gio::DBusConnection {
        &self.0
    }

    pub async fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<Variant>,
    ) -> Result<Variant> {
        let read =
            method.starts_with("Get") || method.starts_with("List") || method.starts_with("Find");
        self.0
            .call_future(
                Some(self.1),
                path,
                interface,
                method,
                args.as_ref(),
                None,
                if read {
                    gio::DBusCallFlags::NONE
                } else {
                    gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION
                },
                if read { 5000 } else { 120000 },
            )
            .await
    }

    pub async fn list(&self, path: &str, interface: &str, method: &str) -> Result<Vec<ObjectPath>> {
        self.call(path, interface, method, None)
            .await?
            .get::<(Vec<ObjectPath>,)>()
            .map(|r| r.0)
            .ok_or_else(|| unavailable("Unsupported list response"))
    }

    pub async fn properties(&self, path: &str, interface: &str) -> Result<Props> {
        self.call(
            path,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some((interface,).to_variant()),
        )
        .await?
        .get::<(Props,)>()
        .map(|r| r.0)
        .ok_or_else(|| unavailable("Unsupported properties"))
    }
}

pub async fn command(args: &[&str]) -> Result<String> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    );
    launcher.setenv("LC_ALL", "C", true);
    let child = launcher.spawn(&args.iter().map(OsStr::new).collect::<Vec<_>>())?;
    let output =
        glib::future_with_timeout(Duration::from_secs(30), child.communicate_utf8_future(None))
            .await
            .map_err(|_| {
                child.force_exit();
                unavailable("The service timed out")
            })??;
    if !child.is_successful() {
        return Err(unavailable(
            "Check that the service is running and you have permission to make this change.",
        ));
    }
    Ok(output.0.unwrap_or_default().into())
}

#[derive(Clone)]
pub struct Refresh {
    body: glib::WeakRef<gtk::Box>,
    button: glib::WeakRef<gtk::Button>,
}

impl Refresh {
    pub fn reload(&self) {
        if let Some(button) = self.button.upgrade()
            && button.is_sensitive()
        {
            button.emit_clicked();
        }
    }

    pub fn run(&self, task: impl Future<Output = Result> + 'static) {
        let (Some(body), Some(button)) = (self.body.upgrade(), self.button.upgrade()) else {
            return;
        };
        if !button.is_sensitive() {
            return;
        }
        body.set_sensitive(false);
        button.set_sensitive(false);
        glib::spawn_future_local(async move {
            let result = task.await;
            if let Err(e) = result
                && body.is_mapped()
            {
                error(&body, "Could not save changes", &e.to_string());
            }
            button.set_sensitive(true);
            button.emit_clicked();
        });
    }

    pub fn action<F: Future<Output = Result> + 'static>(
        &self,
        row: &adw::ActionRow,
        label: &str,
        task: impl Fn() -> F + 'static,
    ) {
        let button = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .label(label)
            .build();
        let refresh = self.clone();
        button.connect_clicked(move |_| refresh.run(task()));
        row.add_suffix(&button);
        row.set_activatable_widget(Some(&button));
    }
}

pub fn panel<F: Future<Output = Result> + 'static>(
    page: &adw::PreferencesPage,
    title: &str,
    load: impl Fn(gtk::Box, Refresh) -> F + 'static,
) {
    let outer = group(page, title);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    outer.add(&body);
    let reload = a5os_ui::button("view-refresh-symbolic", "Refresh");
    outer.set_header_suffix(Some(&reload));
    reload.connect_clicked(move |button| {
        button.set_sensitive(false);
        body.set_sensitive(false);
        while let Some(old) = body.first_child() {
            body.remove(&old);
        }
        let status = gtk::Label::new(Some("Loading…"));
        body.append(&status);
        let refresh = Refresh {
            body: body.downgrade(),
            button: button.downgrade(),
        };
        let task = load(body.clone(), refresh);
        glib::spawn_future_local(glib::clone!(
            #[weak]
            body,
            #[weak]
            button,
            async move {
                let result = task.await;
                body.remove(&status);
                if let Err(e) = result {
                    let message = section(&body, "");
                    info(&message, "Service unavailable", &e.to_string());
                }
                body.set_sensitive(true);
                button.set_sensitive(true);
            }
        ));
    });
    reload.emit_clicked();
}

pub fn section(body: &gtk::Box, title: &str) -> adw::PreferencesGroup {
    let section = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(title))
        .build();
    body.append(&section);
    section
}

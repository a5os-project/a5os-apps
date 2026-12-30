mod account;
mod compose;
mod connection;
mod drafts;
mod inbox;
mod links;
mod message;
mod reader;
mod transfer;

use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

type Result<T> = std::result::Result<T, &'static str>;

async fn worker<T: Send + 'static>(task: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    gio::spawn_blocking(task)
        .await
        .unwrap_or(Err("Mail couldn’t finish the operation. Please try again."))
}

fn action(
    window: &adw::ApplicationWindow,
    name: &str,
    keys: &[&str],
    run: impl Fn() + 'static,
) -> gio::SimpleAction {
    let a = gio::SimpleAction::new(name, None);
    a.connect_activate(move |_, _| run());
    window.add_action(&a);
    window
        .application()
        .unwrap()
        .set_accels_for_action(&format!("win.{name}"), keys);
    a
}

fn button(name: &str, icon: &str, tip: &str) -> gtk::Button {
    let b = a5os_ui::button(icon, tip);
    b.set_action_name(Some(&format!("win.{name}")));
    b
}

fn window(app: &adw::Application, title: &str, width: i32, height: i32) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(title)
        .icon_name("org.a5os.Mail")
        .default_width(width)
        .default_height(height)
        .width_request(340)
        .height_request(380)
        .build();
    a5os_ui::style_window(&window);
    window.add_css_class("mail");
    window
}

fn chooser(name: &str) -> gtk::DropDown {
    let choice = gtk::DropDown::from_strings(&[]);
    choice.add_css_class("flat");
    choice.update_property(&[gtk::accessible::Property::Label(name)]);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .xalign(0.)
            .hexpand(true)
            .build();
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let text = item
            .item()
            .and_downcast::<gtk::StringObject>()
            .unwrap()
            .string();
        let label = item.child().and_downcast::<gtk::Label>().unwrap();
        label.set_label(&text);
        label.set_tooltip_text(Some(&text));
    });
    choice.set_factory(Some(&factory));
    choice
}

fn set_content(window: &adw::ApplicationWindow, view: &adw::ToolbarView) {
    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(view));
    window.set_content(Some(&overlay));
}

fn feedback(window: &adw::ApplicationWindow, message: &str) {
    if let Some(overlay) = window.content().and_downcast::<adw::ToastOverlay>() {
        overlay.add_toast(
            adw::Toast::builder()
                .title(message)
                .use_markup(false)
                .timeout(2)
                .build(),
        );
    }
}

fn accounts_setup(parent: &adw::ApplicationWindow) {
    let Ok(mut child) = std::process::Command::new("/usr/bin/gnome-online-accounts-gtk").spawn()
    else {
        a5os_ui::error_dialog(
            "Couldn’t open Online Accounts",
            "Open Settings and choose System, then Online Accounts.",
        )
        .present(Some(parent));
        return;
    };
    let weak = parent.downgrade();
    glib::spawn_future_local(async move {
        if let Ok(Ok(status)) = gio::spawn_blocking(move || child.wait()).await
            && status.success()
            && let Some(parent) = weak.upgrade()
            && let Some(refresh) = parent.lookup_action("refresh")
        {
            refresh.activate(None);
        }
    });
}

fn main() -> glib::ExitCode {
    glib::set_application_name("Mail");
    let app = adw::Application::builder()
        .application_id("org.a5os.Mail")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(|app| {
        a5os_appearance::init();
        let style = gtk::CssProvider::new();
        style.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        app.set_accels_for_action("window.close", &["<Ctrl>w"]);
    });
    let main = Rc::new(glib::WeakRef::<adw::ApplicationWindow>::new());
    app.connect_activate(move |app| {
        if let Some(window) = main.upgrade() {
            window.present();
        } else {
            let window = inbox::open(app);
            main.set(Some(&window));
        }
    });
    app.connect_open(|app, files, _| {
        let room = 8usize.saturating_sub(app.windows().len());
        for file in files.iter().take(room) {
            if file.has_uri_scheme("mailto") {
                match message::Draft::mailto(&file.uri()) {
                    Ok(draft) => compose::open(app, None, draft),
                    Err(msg) => {
                        app.activate();
                        a5os_ui::error_dialog("Can’t open email link", msg)
                            .present(app.active_window().as_ref());
                    }
                }
            } else {
                reader::open(app, file);
            }
        }
        if files.len() > room
            && let Some(w) = app.active_window()
        {
            w.present();
            a5os_ui::error_dialog(
                "Some messages couldn’t open",
                "Close a Mail window and open the remaining messages or email links again.",
            )
            .present(Some(&w));
        }
    });
    app.run()
}

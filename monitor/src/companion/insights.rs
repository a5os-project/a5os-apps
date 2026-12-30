use super::evidence::{self, Snapshot, Thermal};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib, pango,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn section(page: &gtk::Box, icon: &str, title: &str, class: &str) -> gtk::Box {
    let card = gtk::Box::new(Vertical, 8);
    card.add_css_class("a5os-card");
    let heading = gtk::Box::new(Horizontal, 8);
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class(class);
    heading.append(&image);
    let label = gtk::Label::new(Some(title));
    label.add_css_class("a5os-section");
    heading.append(&label);
    card.append(&heading);
    page.append(&card);
    card
}

fn detail(card: &gtk::Box, text: &str) {
    card.append(
        &gtk::Label::builder()
            .label(text)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .xalign(0.)
            .css_classes(["a5os-muted", "a5os-caption"])
            .build(),
    );
}

fn line(card: &gtk::Box, name: &str, note: &str, amount: &str) {
    let row = gtk::Box::new(Horizontal, 10);
    let label = gtk::Label::builder()
        .label(name)
        .tooltip_text(name)
        .ellipsize(pango::EllipsizeMode::End)
        .xalign(0.)
        .hexpand(true)
        .build();
    row.append(&label);
    if !note.is_empty() {
        row.append(
            &gtk::Label::builder()
                .label(note)
                .css_classes(["a5os-muted", "a5os-caption"])
                .build(),
        );
    }
    row.append(
        &gtk::Label::builder()
            .label(amount)
            .xalign(1.)
            .width_chars(9)
            .css_classes(["property"])
            .build(),
    );
    card.append(&row);
}

fn render(page: &gtk::Box, data: Snapshot, previous: &mut Thermal) {
    while let Some(child) = page.first_child() {
        page.remove(&child);
    }
    let memory = section(page, "computer-symbolic", "Top memory users", "ram");
    if data.consumers.is_empty() {
        detail(&memory, "No process memory readings available.");
    } else {
        for app in data.consumers {
            let count = if app.count == 1 {
                "1 process".to_owned()
            } else {
                format!("{} processes", app.count)
            };
            line(
                &memory,
                &app.name,
                &format!("{} · {count}", app.user),
                &app.memory,
            );
        }
        detail(
            &memory,
            "Resident memory can count shared pages more than once.",
        );
    }
    let heat = section(
        page,
        "power-profile-performance-symbolic",
        "CPU throttling",
        "cpu",
    );
    detail(&heat, data.thermal.report(previous));
    *previous = data.thermal;
    let sleep = section(
        page,
        "weather-clear-night-symbolic",
        "Sleep inhibitors",
        "network",
    );
    match data.sleep {
        None => detail(
            &sleep,
            "Couldn’t read sleep inhibitors from the system login service.",
        ),
        Some(list) if list.is_empty() => detail(&sleep, "No sleep or idle inhibitors reported."),
        Some(list) => {
            for row in list.iter().take(8) {
                line(&sleep, &row.who, "", row.effect);
                if !row.reason.is_empty() {
                    detail(&sleep, &row.reason);
                }
            }
            if list.len() > 8 {
                detail(&sleep, &format!("Showing 8 of {} inhibitors.", list.len()));
            }
        }
    }
}

pub(super) fn show(window: &adw::ApplicationWindow) {
    let dialog = adw::Dialog::builder()
        .title("Resource Insights")
        .content_width(470)
        .content_height(552)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("Resource Insights", "");
    header.set_title_widget(Some(&title));
    let refresh = a5os_ui::button("view-refresh-symbolic", "Refresh Insights");
    header.pack_start(&refresh);
    toolbar.add_top_bar(&header);
    let page = gtk::Box::new(Vertical, 10);
    page.add_css_class("a5os-page");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&page)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar));

    let previous = Rc::new(RefCell::new(Thermal::default()));
    let cancel = gio::Cancellable::new();
    dialog.connect_closed(glib::clone!(
        #[strong]
        cancel,
        move |_| cancel.cancel()
    ));
    let busy = Rc::new(Cell::new(false));
    refresh.connect_clicked(move |_| {
        if busy.replace(true) {
            return;
        }
        title.set_subtitle("Checking this computer…");
        let worker_cancel = cancel.clone();
        glib::spawn_future_local(glib::clone!(
            #[strong]
            busy,
            #[strong]
            cancel,
            #[strong]
            title,
            #[strong]
            page,
            #[strong]
            previous,
            async move {
                let result = gio::spawn_blocking(move || evidence::collect(worker_cancel)).await;
                if cancel.is_cancelled() {
                    return;
                }
                if let Ok(data) = result {
                    title.set_subtitle(&data.timestamp);
                    render(&page, data, &mut previous.borrow_mut());
                } else {
                    title.set_subtitle("Couldn’t refresh. Try again.");
                }
                busy.set(false);
            }
        ));
    });
    dialog.set_focus(Some(&refresh));
    dialog.present(Some(window));
    refresh.emit_clicked();
}

//! A read-only process snapshot. Actions that can change the process live in Controls.
pub(crate) mod chart;
mod descriptors;
pub(crate) mod list;
mod sample;
use crate::{metrics::bytes, process::Target};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib, pango,
};
use sample::Detail;
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

pub fn show(window: &adw::ApplicationWindow, target: Target) {
    open(window, target, "Overview");
}

fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .css_classes([class])
        .ellipsize(pango::EllipsizeMode::End)
        .build()
}

fn card() -> gtk::Box {
    let card = gtk::Box::new(Vertical, 6);
    card.add_css_class("a5os-card");
    card
}

struct Overview {
    page: gtk::Box,
    values: [gtk::Label; 3],
    state: gtk::Label,
    uptime: gtk::Label,
    path: gtk::Label,
    reveal: gtk::Button,
    copy: gtk::Button,
    info: Rc<RefCell<String>>,
    exe: Rc<RefCell<Option<PathBuf>>>,
}

impl Overview {
    fn new(window: &adw::ApplicationWindow, target: &Target, overlay: &adw::ToastOverlay) -> Self {
        let page = gtk::Box::new(Vertical, 10);
        let metrics = gtk::Box::new(Horizontal, 12);
        metrics.set_homogeneous(true);
        let values =
            [("CPU", "cpu"), ("Memory", "ram"), ("Threads", "disk")].map(|(name, class)| {
                let tile = card();
                tile.append(&label(name, "caption"));
                if name == "CPU" {
                    tile.set_tooltip_text(Some("100% equals one logical processor"));
                }
                let value = label("—", "title-1");
                value.add_css_class(class);
                tile.append(&value);
                metrics.append(&tile);
                value
            });
        page.append(&metrics);
        let facts = card();
        facts.set_spacing(6);
        let row = |title: &str, icon: &str| {
            let row = gtk::Box::new(Horizontal, 12);
            row.set_vexpand(true);
            row.set_valign(gtk::Align::Center);
            row.append(&gtk::Image::from_icon_name(icon));
            let name = label(title, "model");
            name.set_width_chars(10);
            row.append(&name);
            let value = label("—", "property");
            value.set_hexpand(true);
            value.set_xalign(1.);
            row.append(&value);
            facts.append(&row);
            (row, value)
        };
        let (_, state) = row("State", "dialog-information-symbolic");
        let (_, uptime) = row("Uptime", "document-open-recent-symbolic");
        let (_, owner) = row("Owner", "avatar-default-symbolic");
        owner.set_label(&format!("UID {}", target.owner.uid));
        facts.append(&gtk::Separator::new(Horizontal));
        let (line, path) = row("Executable", "application-x-executable-symbolic");
        path.set_selectable(true);
        path.set_ellipsize(pango::EllipsizeMode::Middle);
        let reveal = a5os_ui::button("folder-open-symbolic", "Show in Harbor");
        reveal.set_sensitive(false);
        line.append(&reveal);
        page.append(&facts);
        let exe = Rc::new(RefCell::new(None::<PathBuf>));
        reveal.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            overlay,
            #[strong]
            exe,
            #[strong]
            target,
            move |_| {
                let Some(path) = exe.borrow().clone() else {
                    return;
                };
                let target = target.clone();
                glib::spawn_future_local(async move {
                    let file = gio::File::for_path(&path);
                    let current = gio::spawn_blocking(move || {
                        target.is_current()
                            && fs_exe(target.pid).as_ref() == Some(&path)
                            && path.is_file()
                    })
                    .await;
                    if !matches!(current, Ok(true))
                        || gtk::FileLauncher::new(Some(&file))
                            .open_containing_folder_future(Some(&window))
                            .await
                            .is_err()
                    {
                        overlay
                            .add_toast(adw::Toast::new("Could not show the executable in Files"));
                    }
                });
            }
        ));
        let actions = gtk::Box::new(Horizontal, 10);
        actions.set_valign(gtk::Align::End);
        actions.set_vexpand(false);
        let info = Rc::new(RefCell::new(String::new()));
        let copy = gtk::Button::with_label("Copy Diagnostics");
        copy.set_tooltip_text(Some("Copy PID, state, uptime and resource usage only"));
        copy.set_sensitive(false);
        copy.connect_clicked(glib::clone!(
            #[weak]
            overlay,
            #[strong]
            info,
            move |button| {
                button.clipboard().set_text(&info.borrow());
                overlay.add_toast(adw::Toast::new("Diagnostics copied"));
            }
        ));
        actions.append(&copy);
        let controls = a5os_ui::primary_button("Process Controls…");
        controls.set_sensitive(target.allowed());
        controls.set_hexpand(true);
        controls.set_halign(gtk::Align::End);
        controls.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[strong]
            target,
            move |_| {
                crate::controls::show(&window, target.clone());
            }
        ));
        actions.append(&controls);
        page.append(&actions);
        Self {
            page,
            values,
            state,
            uptime,
            path,
            reveal,
            copy,
            info,
            exe,
        }
    }

    fn update(&self, pid: u32, data: sample::Summary) {
        let cpu = data.cpu.map_or_else(|| "—".into(), |v| format!("{v:.1}%"));
        let memory = bytes(data.memory as f64);
        self.values[0].set_label(&cpu);
        self.values[1].set_label(&memory);
        self.values[2].set_label(&data.threads.to_string());
        self.state.set_label(data.state);
        self.uptime.set_label(&data.uptime);
        if *self.exe.borrow() != data.exe || self.path.label() == "—" {
            let path = data
                .exe
                .as_ref()
                .map(|p| p.to_string_lossy().replace(char::is_control, " "));
            self.path
                .set_label(path.as_deref().unwrap_or("Unavailable"));
            self.path.set_tooltip_text(path.as_deref());
            self.reveal.set_sensitive(data.exe.is_some());
            self.exe.replace(data.exe);
        }
        self.info.replace(format!("PID {pid}\nState {}\nUptime {}\nCPU {cpu} (100% per logical processor)\nResident memory {memory}\nThreads {}", data.state, data.uptime, data.threads));
        self.copy.set_sensitive(true);
    }
}

fn fs_exe(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

pub(crate) fn open(window: &adw::ApplicationWindow, target: Target, initial: &str) {
    thread_local! {
        static STYLE: () = {
            let style = gtk::CssProvider::new();
            style.load_from_string(include_str!("inspector/style.css"));
            gtk::style_context_add_provider_for_display(&gtk::gdk::Display::default().unwrap(), &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        };
    }
    STYLE.with(|_| ());
    let dialog = adw::Dialog::builder()
        .title("Process Inspector")
        .content_width(660)
        .content_height(500)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(
        &target.owner.name,
        &format!("PID {}", target.pid),
    )));
    toolbar.add_top_bar(&header);
    let overlay = adw::ToastOverlay::new();
    let body = gtk::Box::new(Vertical, 12);
    body.set_css_classes(&["a5os-page", "inspector"]);
    let tabs = a5os_appearance::motion::crossfade();
    tabs.set_vexpand(true);
    let switcher = gtk::StackSwitcher::builder().stack(&tabs).build();
    body.append(&switcher);
    body.append(&tabs);
    let overview = Overview::new(window, &target, &overlay);
    let (performance, cpu, memory) = chart::performance();
    for (name, view) in [("Overview", &overview.page), ("Performance", &performance)] {
        let scroller = gtk::ScrolledWindow::builder()
            .child(view)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        tabs.add_titled(&scroller, Some(name), name);
    }
    let wake = Wake::default();
    let threads = crate::threads::Threads::new(&dialog, &wake);
    let files = list::List::new(list::Kind::Files, &dialog);
    let network = list::List::new(list::Kind::Network, &dialog);
    for (name, view) in [
        ("Threads", &threads.table.page),
        ("Files", &files.page),
        ("Network", &network.page),
    ] {
        tabs.add_titled(view, Some(name), name);
    }
    tabs.set_visible_child_name(initial);
    tabs.connect_visible_child_name_notify(glib::clone!(
        #[strong]
        wake,
        move |_| wake.notify()
    ));
    overlay.set_child(Some(&body));
    toolbar.set_content(Some(&overlay));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(window));
    if initial == "Threads" {
        threads.table.focus();
    }
    let on_change = window.connect_visible_dialog_notify(glib::clone!(
        #[strong]
        wake,
        move |_| wake.notify()
    ));
    let on_suspend = window.connect_suspended_notify(glib::clone!(
        #[strong]
        wake,
        move |_| wake.notify()
    ));
    let weak = dialog.downgrade();
    let host = window.downgrade();
    let job = glib::spawn_future_local(async move {
        let mut sampler = sample::Sampler::default();
        let mut first = true;
        while weak.upgrade().is_some_and(|d| d.is_mapped()) {
            let Some(window) = host.upgrade() else {
                break;
            };
            if window.is_suspended() || window.visible_dialog() != weak.upgrade() {
                drop(window);
                // Discard the CPU baseline so hidden time isn't reported on resume.
                sampler = sample::Sampler::default();
                wake.arm().future().await;
                continue;
            }
            drop(window);
            let page = tabs.visible_child_name().unwrap();
            let selected = threads.selected();
            let proc = target.clone();
            let signal = wake.arm();
            // A single outstanding read per dialog, even when switching rapidly.
            let Ok((next, data)) = gio::spawn_blocking(move || {
                let data = sampler.read(&proc, &page, selected);
                (sampler, data)
            })
            .await
            else {
                break;
            };
            sampler = next;
            let Some((summary, detail)) = data else {
                overlay.set_child(Some(&a5os_ui::empty_state(
                    "dialog-information-symbolic",
                    "Process unavailable",
                    "The process exited or its identity or permissions changed.",
                )));
                break;
            };
            if signal.is_cancelled() {
                // A discarded baseline might have been the first observation of a reused TID.
                sampler.reset_threads();
                continue;
            }
            if let Some(value) = summary.cpu {
                cpu.push(value);
            }
            memory.push(summary.memory as f64);
            overview.update(target.pid, summary);
            match detail {
                Detail::Threads(Some(rows), schedule) => threads.update(rows, schedule),
                Detail::Threads(None, _) => threads.unavailable(),
                Detail::Paths(entries) => {
                    let view = if tabs.visible_child_name().as_deref() == Some("Network") {
                        &network
                    } else {
                        &files
                    };
                    if let Some(data) = entries {
                        view.update(data.rows, data.partial);
                    } else {
                        view.unavailable();
                    }
                }
                Detail::Summary => {}
            }
            let delay = if first {
                Duration::from_millis(320)
            } else {
                Duration::from_secs(1)
            };
            first = false;
            let _ = glib::future_with_timeout(delay, signal.future()).await;
        }
    });
    let handlers = RefCell::new(Some([on_change, on_suspend]));
    dialog.connect_closed(glib::clone!(
        #[weak]
        window,
        move |_| {
            job.abort();
            if let Some(ids) = handlers.take() {
                for id in ids {
                    window.disconnect(id);
                }
            }
        }
    ));
}

#[derive(Clone, Default)]
pub(crate) struct Wake(Rc<RefCell<Option<gio::Cancellable>>>);

impl Wake {
    fn arm(&self) -> gio::Cancellable {
        let signal = gio::Cancellable::new();
        self.0.replace(Some(signal.clone()));
        signal
    }

    pub fn notify(&self) {
        if let Some(signal) = self.0.borrow().as_ref() {
            signal.cancel();
        }
    }
}

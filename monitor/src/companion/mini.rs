use super::{State, Values};
use crate::metrics::bytes;
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

pub(super) struct Mini {
    pub(super) window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    rows: [(gtk::Label, gtk::DrawingArea, gtk::Label); 4],
}

impl Mini {
    pub(super) fn set_paused(&self, paused: bool) {
        self.title.set_subtitle(if paused { "Paused" } else { "" });
    }

    pub(super) fn update(&self, values: &Values) {
        for (i, ((name, plot, value), sample)) in self.rows.iter().zip(values).enumerate() {
            let visible = i != 2 || sample.is_some();
            name.set_visible(visible);
            plot.set_visible(visible);
            value.set_visible(visible);
            let text = match sample {
                Some(n) if i == 3 => format!("{}/s", bytes(*n)),
                Some(n) => format!("{n:.0}%"),
                None => "—".into(),
            };
            value.set_label(&text);
            plot.queue_draw();
        }
    }
}

pub(super) fn show(parent: &adw::ApplicationWindow, state: &Rc<State>) {
    if let Some(mini) = state.mini.borrow().as_ref() {
        mini.window.present();
        return;
    }
    let window = adw::ApplicationWindow::builder()
        .application(&parent.application().unwrap())
        .title("Mini Monitor")
        .resizable(false)
        .build();
    a5os_ui::style_window(&window);
    // Match the main plots when the appearance changes.
    parent
        .bind_property("css-classes", &window, "css-classes")
        .sync_create()
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("Mini Monitor", "");
    header.set_title_widget(Some(&title));
    header.set_decoration_layout(Some(":close"));
    super::pin::install(&window, &header);
    toolbar.add_top_bar(&header);

    let grid = gtk::Grid::builder()
        .column_spacing(12)
        .row_spacing(8)
        .margin_start(16)
        .margin_end(16)
        .margin_bottom(16)
        .margin_top(4)
        .build();
    let rows = [
        ("CPU", "cpu", "Total CPU usage"),
        ("Memory", "ram", "Physical memory in use"),
        ("GPU", "gpu", "Busiest supported GPU"),
        ("Network", "network", "Combined receive and send rate"),
    ]
    .map(|(name, class, tip)| {
        let label = gtk::Label::builder()
            .label(name)
            .xalign(0.)
            .tooltip_text(tip)
            .build();
        let plot = gtk::DrawingArea::builder()
            .hexpand(true)
            .content_width(92)
            .content_height(26)
            .css_classes(["plot", class])
            .tooltip_text(tip)
            .build();
        let value = gtk::Label::builder()
            .width_chars(11)
            .xalign(1.)
            .css_classes(["property", "metric-title"])
            .build();
        (label, plot, value)
    });
    for (index, (label, plot, value)) in rows.iter().enumerate() {
        grid.attach(label, 0, index as i32, 1, 1);
        grid.attach(plot, 1, index as i32, 1, 1);
        grid.attach(value, 2, index as i32, 1, 1);
        plot.set_draw_func(glib::clone!(
            #[weak]
            state,
            move |area, cr, w, h| {
                let history = state.history.borrow();
                let scale = if index == 3 {
                    history
                        .iter()
                        .filter_map(|row| row[index])
                        .fold(1024., f64::max)
                } else {
                    100.
                };
                let color = area.color();
                cr.set_line_width(1.8);
                cr.set_line_join(gtk::cairo::LineJoin::Round);
                cr.set_source_rgb(
                    color.red().into(),
                    color.green().into(),
                    color.blue().into(),
                );
                let mut last = None;
                for (i, row) in history.iter().enumerate() {
                    let Some(n) = row[index] else {
                        last = None;
                        continue;
                    };
                    let x = 3.
                        + (w - 6) as f64 * i as f64 / history.len().saturating_sub(1).max(1) as f64;
                    let y = 3. + (h - 6) as f64 * (1. - (n / scale).clamp(0., 1.));
                    if last.is_none() {
                        cr.move_to(x, y);
                    } else {
                        cr.line_to(x, y);
                    }
                    last = Some((x, y));
                }
                let _ = cr.stroke();
                if let Some((x, y)) = last {
                    cr.arc(x, y, 2.4, 0., std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
        ));
    }
    toolbar.set_content(Some(&grid));
    window.set_content(Some(&toolbar));
    window.connect_suspended_notify(glib::clone!(
        #[weak]
        state,
        move |_| state.notify_visible()
    ));
    window.connect_close_request(glib::clone!(
        #[weak]
        state,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_| {
            state.mini.take();
            state.notify_visible();
            glib::Propagation::Proceed
        }
    ));
    for name in ["mini", "pause", "insights"] {
        let action = gtk::gio::SimpleAction::new(name, None);
        action.connect_activate(glib::clone!(
            #[weak]
            parent,
            #[weak]
            window,
            move |_, _| match name {
                "mini" => window.close(),
                _ => {
                    if name == "insights" {
                        parent.present();
                    }
                    gtk::gio::prelude::ActionGroupExt::activate_action(&parent, name, None);
                }
            }
        ));
        window.add_action(&action);
    }
    let mini = Mini {
        window,
        title,
        rows,
    };
    mini.set_paused(state.paused.get());
    mini.update(state.history.borrow().back().unwrap_or(&[None; 4]));
    mini.window.present();
    state.mini.replace(Some(mini));
    state.notify_visible();
}

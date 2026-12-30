use super::{bytes, card, label};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    cairo,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

const LIMIT: usize = 60;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct History(VecDeque<f64>);

impl History {
    pub fn push(&mut self, value: f64) {
        if self.0.len() == LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    fn draw(
        &self,
        area: &gtk::DrawingArea,
        cr: &cairo::Context,
        width: i32,
        height: i32,
        cpu: bool,
    ) {
        let color = area.color();
        let (r, g, b) = (
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
        );
        let width = (width - 10).max(1) as f64;
        let height = (height - 10).max(1) as f64;
        cr.translate(5., 5.);
        cr.set_source_rgba(r, g, b, 0.18);
        cr.set_line_width(1.);
        for i in 0..=4 {
            let y = (height * i as f64 / 4.).floor() + 0.5;
            cr.move_to(0., y);
            cr.line_to(width, y);
        }
        let _ = cr.stroke();
        let Some(&last) = self.0.back() else { return };
        let peak = self.0.iter().copied().fold(1., f64::max);
        let ceiling = if cpu {
            (peak / 100.).ceil() * 100.
        } else {
            peak * 1.15
        };
        let y = |v| height * (1. - v / ceiling);
        let dx = width / self.0.len().saturating_sub(1).max(1) as f64;
        cr.set_source_rgb(r, g, b);
        if self.0.len() > 1 {
            cr.move_to(0., y(self.0[0]));
            for (i, &v) in self.0.iter().enumerate().skip(1) {
                let x = i as f64 * dx;
                let mid = x - dx * 0.5;
                cr.curve_to(mid, y(self.0[i - 1]), mid, y(v), x, y(v));
            }
            cr.set_line_width(2.);
            let _ = cr.stroke_preserve();
            cr.line_to(width, height);
            cr.line_to(0., height);
            cr.close_path();
            let fill = cairo::LinearGradient::new(0., 0., 0., height);
            fill.add_color_stop_rgba(0., r, g, b, 0.33);
            fill.add_color_stop_rgba(1., r, g, b, 0.03);
            let _ = cr.set_source(&fill);
            let _ = cr.fill();
        }
        cr.set_source_rgb(r, g, b);
        cr.arc(
            if self.0.len() == 1 { 0. } else { width },
            y(last),
            3.,
            0.,
            std::f64::consts::TAU,
        );
        let _ = cr.fill();
    }
}

pub(crate) struct Chart {
    pub view: gtk::Box,
    pub title: gtk::Label,
    pub detail: gtk::Label,
    value: gtk::Label,
    area: gtk::DrawingArea,
    data: Rc<RefCell<History>>,
    cpu: bool,
}

impl Chart {
    pub fn new(name: &str, cpu: bool, compact: bool) -> Self {
        let view = card();
        let header = gtk::Box::new(Horizontal, 12);
        let title = label(name, "a5os-section");
        let detail = label("", "caption");
        detail.set_hexpand(true);
        let class = if cpu { "cpu" } else { "ram" };
        let value = label("—", if compact { "heading" } else { "title-2" });
        value.add_css_class(class);
        header.append(&title);
        header.append(&detail);
        header.append(&value);
        view.append(&header);
        let area = gtk::DrawingArea::builder()
            .content_height(if compact { 42 } else { 64 })
            .vexpand(true)
            .css_classes(["plot", class])
            .build();
        let data = Rc::new(RefCell::new(History::default()));
        let graph = data.clone();
        area.set_draw_func(move |area, cr, w, h| graph.borrow().draw(area, cr, w, h, cpu));
        view.append(&area);
        Self {
            view,
            title,
            detail,
            value,
            area,
            data,
            cpu,
        }
    }

    pub fn push(&self, value: f64) {
        self.data.borrow_mut().push(value);
        self.refresh();
    }

    pub fn set_history(&self, history: &History) {
        self.data.borrow_mut().0.clone_from(&history.0);
        self.refresh();
    }

    fn refresh(&self) {
        let data = self.data.borrow();
        let fmt = |value: &f64| {
            if self.cpu {
                format!("{value:.1}%")
            } else {
                bytes(*value)
            }
        };
        self.value
            .set_label(&data.0.back().map(fmt).unwrap_or_else(|| "—".into()));
        let peak = data.0.iter().max_by(|a, b| a.total_cmp(b));
        self.area.set_tooltip_text(
            peak.map(|v| format!("Peak {} · {} samples", fmt(v), data.0.len()))
                .as_deref(),
        );
        self.area.queue_draw();
    }
}

pub(super) fn performance() -> (gtk::Box, Chart, Chart) {
    let page = gtk::Box::new(Vertical, 12);
    let cpu = Chart::new("CPU", true, false);
    cpu.detail.set_label("100% per logical processor");
    let memory = Chart::new("Memory", false, false);
    memory.detail.set_label("Resident size");
    page.append(&cpu.view);
    page.append(&memory.view);
    page.append(&label(
        "Last 60 readings  ·  Latest on the right",
        "caption",
    ));
    (page, cpu, memory)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_keeps_the_latest_sixty_readings() {
        let mut data = History::default();
        for n in 0..70 {
            data.push(n as f64);
        }
        assert_eq!(data.0.len(), 60);
        assert_eq!(data.0.front(), Some(&10.));
        assert_eq!(data.0.back(), Some(&69.));
    }
}

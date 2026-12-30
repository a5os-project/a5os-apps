use crate::metrics::{Reading, bytes};
use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gdk, glib, pango,
};
use std::{
    cell::{Cell, OnceCell, Ref, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
};

const WINDOWS: [usize; 4] = [60, 300, 900, 3600];
const HISTORY: usize = WINDOWS[3];

fn duration(n: usize) -> String {
    match n {
        1 => "1 second".into(),
        2..=59 => format!("{n} seconds"),
        3600 => "1 hour".into(),
        _ if n.is_multiple_of(60) => format!("{} min", n / 60),
        _ => format!("{} min {} s", n / 60, n % 60),
    }
}

struct History {
    samples: VecDeque<f64>,
    percent: bool,
    range: usize,
}

impl History {
    fn push(&mut self, value: f64) {
        if self.samples.len() == HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back(value);
    }

    fn visible(&self) -> impl ExactSizeIterator<Item = &f64> + DoubleEndedIterator {
        self.samples
            .range(self.samples.len().saturating_sub(self.range)..)
    }

    fn peak(&self) -> f64 {
        self.visible().copied().fold(0., f64::max)
    }

    fn ceiling(&self) -> f64 {
        if self.percent {
            100.
        } else {
            // Powers of two keep the scale stable as the current rate changes.
            let peak = self.peak().max(1024.);
            2f64.powf(peak.log2().ceil())
        }
    }

    fn format(&self, value: f64) -> String {
        if self.percent {
            format!("{value:.0}%")
        } else {
            format!("{}/s", bytes(value))
        }
    }

    fn sample_at(&self, x: f64, width: i32) -> Option<(usize, f64)> {
        let last = self.visible().len().checked_sub(1)?;
        let fraction = ((x - 5.) / f64::from((width - 10).max(1))).clamp(0., 1.);
        let index = (fraction * last as f64).round() as usize;
        let age = last - index;
        Some((age, self.samples[self.samples.len() - 1 - age]))
    }

    fn describe(&self, age: usize, value: f64) -> String {
        let when = if age == 0 {
            "Latest".into()
        } else {
            format!("{} earlier", duration(age))
        };
        format!("{when} · {}", self.format(value))
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &gtk::cairo::Context, w: i32, h: i32, mini: bool) {
        let color = area.color();
        let ink = |alpha| {
            cr.set_source_rgba(
                color.red().into(),
                color.green().into(),
                color.blue().into(),
                alpha,
            )
        };
        let pad = if mini { 2. } else { 5. };
        let width = (w as f64 - 2. * pad).max(1.);
        let height = (h as f64 - 2. * pad).max(1.);
        cr.translate(pad, pad);
        if !mini {
            cr.set_line_width(1.);
            cr.set_source_rgba(0.52, 0.52, 0.56, 0.19);
            for i in 0..=4 {
                let y = (height * i as f64 / 4.).floor() + 0.5;
                cr.move_to(0., y);
                cr.line_to(width, y);
            }
            let _ = cr.stroke();
        }
        let Some(last) = self.samples.back() else {
            return;
        };
        let max = self.ceiling();
        let y = |v: &f64| height * (1. - (v / max).clamp(0., 1.));
        let count = self.visible().len();
        if count > 1 {
            let start = self.samples.len() - count;
            let step = width / (count - 1) as f64;
            let mut prev = y(&self.samples[start]);
            cr.move_to(0., prev);
            // Bound Cairo work by the display resolution even for an hour
            // of data. Keep both extremes in temporal order for each pixel.
            let stride = (count - 1).div_ceil(width as usize);
            for i in (1..count).step_by(stride) {
                let end = (i + stride).min(count);
                let mut low = i;
                let mut high = i;
                for k in i + 1..end {
                    if self.samples[start + k] < self.samples[start + low] {
                        low = k;
                    }
                    if self.samples[start + k] > self.samples[start + high] {
                        high = k;
                    }
                }
                let mut point = |index: usize| {
                    let x = index as f64 * step;
                    let next = y(&self.samples[start + index]);
                    if stride == 1 {
                        cr.curve_to(x - step * 0.62, prev, x - step * 0.38, next, x, next);
                    } else {
                        cr.line_to(x, next);
                    }
                    prev = next;
                };
                point(low.min(high));
                if low != high {
                    point(low.max(high));
                }
                if end == count && low.max(high) != count - 1 {
                    point(count - 1);
                }
            }
            cr.set_line_width(if mini { 1.6 } else { 2.35 });
            ink(1.);
            let _ = cr.stroke_preserve();
            cr.line_to(width, height);
            cr.line_to(0., height);
            cr.close_path();
            let gradient = gtk::cairo::LinearGradient::new(0., 0., 0., height);
            for (offset, opacity) in [(0., 0.46), (1., 0.045)] {
                gradient.add_color_stop_rgba(
                    offset,
                    color.red().into(),
                    color.green().into(),
                    color.blue().into(),
                    opacity,
                );
            }
            let _ = cr.set_source(&gradient);
            let _ = cr.fill();
        }
        if !mini {
            ink(0.16);
            cr.arc(width, y(last), 6., 0., std::f64::consts::TAU);
            let _ = cr.fill();
        }
        ink(1.);
        cr.arc(
            width,
            y(last),
            if mini { 1.7 } else { 3.4 },
            0.,
            std::f64::consts::TAU,
        );
        let _ = cr.fill();
    }
}

fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .css_classes([class])
        .build()
}

fn ends(left: &gtk::Label, right: &gtk::Label) -> gtk::Box {
    let line = gtk::Box::new(Horizontal, 12);
    right.set_hexpand(true);
    right.set_xalign(1.);
    right.set_ellipsize(pango::EllipsizeMode::End);
    line.append(left);
    line.append(right);
    line
}

struct Fields {
    card: gtk::Box,
    grid: gtk::Grid,
    cells: Vec<(gtk::Label, gtk::Label)>,
}

impl Fields {
    fn new(heading: &str) -> Self {
        let grid = gtk::Grid::builder()
            .column_spacing(12)
            .row_spacing(10)
            .build();
        let card = gtk::Box::new(Vertical, 14);
        card.set_css_classes(&["a5os-card", "facts"]);
        card.set_visible(false);
        card.append(&label(heading, "a5os-section"));
        card.append(&grid);
        Self {
            card,
            grid,
            cells: vec![],
        }
    }

    fn show(&mut self, data: &[(&str, String)]) {
        self.card.set_visible(!data.is_empty());
        for (i, (name, value)) in data.iter().enumerate() {
            if i == self.cells.len() {
                let title = label("", "model");
                let number = label("", "property");
                number.set_hexpand(true);
                number.set_xalign(1.);
                number.set_selectable(true);
                self.grid.attach(&title, 0, i as i32, 1, 1);
                self.grid.attach(&number, 1, i as i32, 1, 1);
                self.cells.push((title, number));
            }
            let (title, number) = &self.cells[i];
            title.set_visible(true);
            number.set_visible(true);
            title.set_label(name);
            number.set_label(value);
        }
        for (title, number) in &self.cells[data.len()..] {
            title.set_visible(false);
            number.set_visible(false);
        }
    }
}

struct ChartLabels {
    value: gtk::Label,
    span: gtk::Label,
    peak: gtk::Label,
    scale: gtk::Label,
    sample: gtk::Label,
    age: Cell<Option<usize>>,
}

impl ChartLabels {
    fn inspect(&self, chart: &History) {
        let Some(age) = self
            .age
            .get()
            .zip(chart.visible().len().checked_sub(1))
            .map(|(age, last)| age.min(last))
        else {
            self.age.set(None);
            self.sample.set_label("Latest");
            return;
        };
        self.age.set(Some(age));
        self.sample
            .set_label(&chart.describe(age, chart.samples[chart.samples.len() - 1 - age]));
    }

    fn update(&self, chart: &History) {
        if self.age.get().is_some() {
            self.inspect(chart);
        }
        if let Some(value) = chart.samples.back() {
            self.value.set_label(&chart.format(*value));
            let peak = chart.peak();
            self.peak
                .set_label(&format!("Peak  {}", chart.format(peak)));
            self.scale.set_label(&chart.format(chart.ceiling()));
            self.span.set_label(&duration(chart.visible().len()));
        } else {
            self.value.set_label("—");
            self.peak.set_label("");
            self.scale.set_label("");
            self.span.set_label("Waiting for data");
        }
    }
}

#[derive(Default)]
struct Breakdown {
    keys: Vec<String>,
    series: HashMap<String, History>,
}

impl Breakdown {
    fn update(&mut self, series: Vec<(String, f64)>, percent: bool, range: usize) -> bool {
        let changed = !self.keys.iter().eq(series.iter().map(|(key, _)| key));
        if changed {
            self.keys = series.iter().map(|(key, _)| key.clone()).collect();
            self.series.retain(|key, _| self.keys.contains(key));
        }
        for (key, value) in series {
            self.series
                .entry(key)
                .or_insert_with(|| History {
                    samples: VecDeque::with_capacity(WINDOWS[0]),
                    percent,
                    range,
                })
                .push(value);
        }
        changed
    }

    fn selected(&self, index: u32) -> Option<&History> {
        self.series
            .get(self.keys.get(index.checked_sub(1)? as usize)?)
    }
}

// The grid uses the same samples as the dropdown. Only allocate the small
// charts if the user asks for them, and skip their redraws off screen.
struct Processors {
    grid: gtk::Grid,
    cells: RefCell<Vec<(String, gtk::Label, gtk::DrawingArea)>>,
    source: Rc<RefCell<Breakdown>>,
    choose: gtk::DropDown,
    toggle: gtk::ToggleButton,
}

impl Processors {
    fn new(
        source: Rc<RefCell<Breakdown>>,
        choose: gtk::DropDown,
        toggle: gtk::ToggleButton,
    ) -> Rc<Self> {
        let grid = gtk::Grid::builder()
            .column_spacing(10)
            .row_spacing(7)
            .column_homogeneous(true)
            .vexpand(true)
            .build();
        let this = Rc::new(Self {
            grid,
            source,
            choose,
            toggle,
            cells: RefCell::default(),
        });
        this.grid.connect_map(glib::clone!(
            #[weak]
            this,
            move |_| this.refresh()
        ));
        this
    }

    fn refresh(&self) {
        if !self.grid.is_mapped() {
            return;
        }
        let data = self.source.borrow();
        let mut cells = self.cells.borrow_mut();
        if !cells.iter().map(|(key, _, _)| key).eq(data.keys.iter()) {
            while let Some(child) = self.grid.first_child() {
                self.grid.remove(&child);
            }
            cells.clear();
            let columns = match data.keys.len() {
                0..=4 => 2,
                5..=12 => 3,
                _ => 4,
            };
            for (i, key) in data.keys.iter().enumerate() {
                let item = gtk::Box::new(Vertical, 3);

                let percent = label("", "metric-title");
                let caption = key
                    .strip_prefix("CPU ")
                    .and_then(|id| id.parse().ok())
                    .and_then(crate::metrics::core_kind)
                    .map_or_else(|| key.clone(), |kind| format!("{key} · {kind}"));
                item.append(&ends(&label(&caption, "caption"), &percent));
                let chart = gtk::DrawingArea::builder()
                    .content_height(23)
                    .vexpand(true)
                    .css_classes(["plot", "cpu"])
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .build();
                let source = self.source.clone();
                let id = key.clone();
                chart.set_draw_func(move |area, cr, w, h| {
                    if let Some(history) = source.borrow().series.get(&id) {
                        history.draw(area, cr, w, h, true);
                    }
                });
                item.append(&chart);
                let idx = i as i32;
                let button = gtk::Button::builder()
                    .child(&item)
                    .css_classes(["flat", "processor"])
                    .tooltip_text(format!("Inspect {key}"))
                    .build();
                let choose = self.choose.clone();
                let toggle = self.toggle.clone();
                button.connect_clicked(move |_| {
                    toggle.set_active(false);
                    choose.set_selected(i as u32 + 1);
                    choose.grab_focus();
                });
                self.grid
                    .attach(&button, idx % columns, idx / columns, 1, 1);
                cells.push((key.clone(), percent, chart));
            }
        }
        for (key, percent, chart) in cells.iter() {
            if let Some(value) = data.series[key].samples.back() {
                percent.set_label(&format!("{value:.0}%"));
                if *value >= 80. {
                    percent.add_css_class("cpu");
                } else {
                    percent.remove_css_class("cpu");
                }
            }
            chart.queue_draw();
        }
    }
}

// Keep the newest measurements for hidden pages, without allocating or
// updating their GTK labels on every sample. Repaint on map even if paused.
struct Details {
    stats: Fields,
    hardware: Fields,
    pending: Option<Reading>,
}

impl Details {
    fn present(&mut self, model: &gtk::Label) {
        let Some(sample) = self.pending.take() else {
            return;
        };
        if model.label().as_str() != sample.model {
            model.set_label(&sample.model);
            model.set_tooltip_text((!sample.model.is_empty()).then_some(&sample.model));
        }
        model.set_visible(!sample.model.is_empty());
        self.stats.show(&sample.stats);
        self.hardware.show(&sample.hardware);
    }

    fn clear(&mut self, model: &gtk::Label) {
        self.pending = None;
        model.set_label("");
        model.set_visible(false);
        model.set_tooltip_text(None);
        self.stats.show(&[]);
        self.hardware.show(&[]);
    }
}

// Only sidebar plots and history need to exist for every resource on launch.
// A first visit constructs the page from the latest sample, even when paused.
pub struct Graph {
    pub card: gtk::ListBoxRow,
    title: &'static str,
    class: &'static str,
    summary: gtk::Label,
    mini: gtk::DrawingArea,
    history: Rc<RefCell<History>>,
    breakdown: Rc<RefCell<Breakdown>>,
    latest: RefCell<Option<Reading>>,
    page: OnceCell<Page>,
}

struct Page {
    view: gtk::ScrolledWindow,
    model: gtk::Label,
    labels: Rc<ChartLabels>,
    plot: gtk::DrawingArea,
    choose: gtk::DropDown,
    all: &'static str,
    processors: Option<Rc<Processors>>,
    details: Rc<RefCell<Details>>,
}

fn chart(class: &str, mini: bool) -> gtk::DrawingArea {
    gtk::DrawingArea::builder()
        .content_height(if mini { 32 } else { 140 })
        .content_width(if mini { 68 } else { 0 })
        .vexpand(!mini)
        .focusable(!mini)
        .accessible_role(if mini {
            gtk::AccessibleRole::Presentation
        } else {
            gtk::AccessibleRole::Img
        })
        .css_classes(["plot", class])
        .build()
}

impl Graph {
    pub fn new(title: &'static str, class: &'static str, description: &str, percent: bool) -> Self {
        let history = Rc::new(RefCell::new(History {
            samples: VecDeque::with_capacity(WINDOWS[0]),
            percent,
            range: WINDOWS[0],
        }));
        let breakdown = Rc::new(RefCell::new(Breakdown::default()));
        let row = gtk::Box::new(Horizontal, 10);
        let mini = chart(class, true);
        let points = history.clone();
        mini.set_draw_func(move |area, cr, w, h| points.borrow().draw(area, cr, w, h, true));
        mini.set_valign(gtk::Align::Center);
        let info = gtk::Box::new(Vertical, 3);
        info.set_valign(gtk::Align::Center);
        info.append(&label(title, "metric-title"));
        let summary = label("Measuring…", "caption");
        summary.set_ellipsize(pango::EllipsizeMode::End);
        summary.set_max_width_chars(21);
        info.append(&summary);
        info.set_hexpand(true);
        row.append(&info);
        row.append(&mini);
        let card = gtk::ListBoxRow::builder()
            .child(&row)
            .tooltip_text(description)
            .css_classes(["resource"])
            .build();

        Self {
            card,
            title,
            class,
            summary,
            mini,
            history,
            breakdown,
            latest: RefCell::default(),
            page: OnceCell::new(),
        }
    }

    pub fn view(&self) -> &gtk::ScrolledWindow {
        &self
            .page
            .get_or_init(|| {
                let page = Page::new(self);
                page.update(self, true);
                page
            })
            .view
    }

    pub fn focus_chart(&self) {
        if let Some(page) = self.page.get()
            && !page.plot.grab_focus()
        {
            page.view.child_focus(gtk::DirectionType::TabForward);
        }
    }

    pub fn on_demand(&self) {
        self.summary.set_label("On demand");
    }

    pub fn update(&self, mut reading: Option<Reading>) {
        let series = if let Some(sample) = &mut reading {
            let mut summary = std::mem::take(&mut sample.text);
            if !sample.detail.is_empty() {
                summary.push_str(" · ");
                summary.push_str(&sample.detail);
            }
            self.summary.set_label(&summary);
            self.history.borrow_mut().push(sample.value);
            std::mem::take(&mut sample.series)
        } else {
            self.summary.set_label("Unavailable");
            self.history.borrow_mut().samples.clear();
            vec![]
        };
        let history = self.history.borrow();
        let changed = self
            .breakdown
            .borrow_mut()
            .update(series, history.percent, history.range);
        self.latest.replace(reading);
        if let Some(page) = self.page.get() {
            page.update(self, changed);
        }
        self.mini.queue_draw();
    }
}

// Painting, pointer inspection and keyboard inspection always use the same series.
#[derive(Clone)]
struct ChartSource {
    overall: Rc<RefCell<History>>,
    channels: Rc<RefCell<Breakdown>>,
    selector: gtk::DropDown,
}

impl ChartSource {
    fn current(&self) -> Ref<'_, History> {
        Ref::filter_map(self.channels.borrow(), |channels| {
            channels.selected(self.selector.selected())
        })
        .unwrap_or_else(|_| self.overall.borrow())
    }
}

fn history_plot(
    graph: &Graph,
    choose: &gtk::DropDown,
    labels: &Rc<ChartLabels>,
) -> gtk::DrawingArea {
    let title = graph.title;
    let plot = chart(graph.class, false);
    plot.update_property(&[
            gtk::accessible::Property::Label(&format!("{title} history")),
            gtk::accessible::Property::Description("Use Left and Right to read samples. Home and End go to the oldest and latest. Escape clears the marker."),
        ]);
    let source = ChartSource {
        overall: graph.history.clone(),
        channels: graph.breakdown.clone(),
        selector: choose.clone(),
    };
    let draw = source.clone();
    let cursor = labels.clone();
    plot.set_draw_func(move |area, cr, w, h| {
        let chart = draw.current();
        chart.draw(area, cr, w, h, false);
        if let Some(age) = cursor.age.get() {
            let last = chart.visible().len().saturating_sub(1).max(1);
            let x = f64::from(w - 10) * (1. - age as f64 / last as f64);
            cr.set_line_width(1.5);
            cr.move_to(x, 0.);
            cr.line_to(x, f64::from(h - 10));
            let _ = cr.stroke();
        }
    });
    plot.set_has_tooltip(true);
    let query = source.clone();
    plot.connect_query_tooltip(move |plot, x, _, keyboard, tooltip| {
        let chart = query.current();
        let x = if keyboard { plot.width() } else { x };
        let Some((age, value)) = chart.sample_at(x.into(), plot.width()) else {
            return false;
        };
        tooltip.set_text(Some(&chart.describe(age, value)));
        true
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let cursor = labels.clone();
    keys.connect_key_pressed(move |keys, key, _, mods| {
        use gdk::Key;
        if !(mods & gtk::accelerator_get_default_mod_mask()).is_empty() {
            return glib::Propagation::Proceed;
        }
        let age = cursor.age.get().unwrap_or_default();
        cursor.age.set(match key {
            Key::Left => Some(age + 1),
            Key::Right => Some(age.saturating_sub(1)),
            Key::Home => Some(HISTORY),
            Key::End => Some(0),
            Key::Escape => None,
            _ => return glib::Propagation::Proceed,
        });
        cursor.inspect(&source.current());
        cursor.sample.announce(
            &cursor.sample.label(),
            gtk::AccessibleAnnouncementPriority::Low,
        );
        if let Some(plot) = keys.widget() {
            plot.queue_draw();
        }
        glib::Propagation::Stop
    });
    plot.add_controller(keys);
    let cursor = labels.clone();
    plot.connect_has_focus_notify(move |plot| {
        if !plot.has_focus() {
            cursor.age.set(None);
            cursor.sample.set_label("Latest");
            plot.queue_draw();
        }
    });
    plot
}

impl Page {
    fn new(graph: &Graph) -> Self {
        let title = graph.title;
        let class = graph.class;
        let history = graph.history.clone();
        let breakdown = graph.breakdown.clone();
        let all = match class {
            "cpu" => "All processors",
            "disk" => "All disks",
            "gpu" => "GPU utilization",
            _ => "All interfaces",
        };
        let choose = gtk::DropDown::from_strings(&[all]);
        choose.set_visible(false);
        choose.set_tooltip_text(Some("Choose a chart. Statistics below show the total."));
        choose.update_property(&[gtk::accessible::Property::Label("Choose a chart")]);
        choose.add_css_class("flat");
        let page = gtk::Box::new(Vertical, 0);
        page.add_css_class("details");
        let model = label("", "model");
        let header = gtk::Box::new(Horizontal, 12);
        let heading = gtk::Box::new(Vertical, 4);
        heading.set_hexpand(true);
        heading.append(&label(title, "a5os-heading"));
        model.set_ellipsize(pango::EllipsizeMode::End);
        model.set_single_line_mode(true);
        heading.append(&model);
        header.append(&heading);
        choose.set_valign(gtk::Align::Center);
        header.append(&choose);
        header.set_margin_bottom(18);
        page.append(&header);
        let chart_box = gtk::Box::new(Vertical, 6);
        chart_box.set_css_classes(&["a5os-card", "chart"]);
        page.append(&chart_box);
        let unit = match class {
            "ram" => "Memory in use",
            "disk" => "Read and write",
            "network" => "Receive and send",
            _ => "Utilization",
        };
        let labels = Rc::new(ChartLabels {
            value: label("—", "reading"),
            span: label("Measuring…", "caption"),
            peak: label("", "caption"),
            scale: label("", "caption"),
            sample: label("Latest", "caption"),
            age: Cell::new(None),
        });
        let value = gtk::Box::new(Horizontal, 12);
        value.append(&labels.value);
        value.append(&label(unit, "model"));
        labels.peak.set_hexpand(true);
        labels.peak.set_xalign(1.);
        value.append(&labels.peak);
        chart_box.append(&value);
        let plot = history_plot(graph, &choose, &labels);
        let plot_weak = plot.downgrade();
        let data = breakdown.clone();
        let total = history.clone();
        let current = labels.clone();
        choose.connect_selected_notify(move |choice| {
            let data = data.borrow();
            current.update(data.selected(choice.selected()).unwrap_or(&total.borrow()));
            if let Some(plot) = plot_weak.upgrade() {
                plot.queue_draw();
            }
        });
        let body = gtk::Box::new(Horizontal, 12);
        plot.set_hexpand(true);
        body.append(&plot);
        let axis = gtk::Box::new(Vertical, 0);
        labels.scale.set_xalign(1.);
        axis.append(&labels.scale);
        let zero = label("0", "caption");
        zero.set_xalign(1.);
        zero.set_vexpand(true);
        zero.set_valign(gtk::Align::End);
        axis.append(&zero);
        body.append(&axis);
        let plots = a5os_appearance::motion::crossfade();
        plots.add_named(&body, Some("chart"));
        chart_box.append(&plots);
        let processors = (class == "cpu").then(|| {
            let toggle = gtk::ToggleButton::builder()
                .icon_name("view-grid-symbolic")
                .tooltip_text("Show all logical processors")
                .valign(gtk::Align::Center)
                .css_classes(["flat", "a5os-icon-button"])
                .build();
            toggle.update_property(&[gtk::accessible::Property::Label(
                "Show all logical processors",
            )]);
            let processors = Processors::new(breakdown.clone(), choose.clone(), toggle.clone());
            header.append(&toggle);
            plots.add_named(&processors.grid, Some("grid"));
            toggle.connect_toggled(glib::clone!(
                #[weak]
                choose,
                #[weak]
                plots,
                move |button| {
                    plots.set_visible_child_name(if button.is_active() { "grid" } else { "chart" });
                    if button.is_active() {
                        choose.set_selected(0);
                    }
                    choose.set_sensitive(!button.is_active());
                }
            ));
            processors
        });
        let range = gtk::DropDown::from_strings(&["1 min", "5 min", "15 min", "1 hour"]);
        range.add_css_class("flat");
        range.set_tooltip_text(Some(
            "History length · Keeps samples while System Monitor is open",
        ));
        range.update_property(&[gtk::accessible::Property::Label("History length")]);
        let total = history.clone();
        let data = breakdown.clone();
        let current = labels.clone();
        let selector = choose.clone();
        let area = plot.downgrade();
        let spark = graph.mini.downgrade();
        let tiles = processors.as_ref().map(Rc::downgrade);
        range.connect_selected_notify(move |choice| {
            let Some(&size) = WINDOWS.get(choice.selected() as usize) else {
                return;
            };
            total.borrow_mut().range = size;
            for series in data.borrow_mut().series.values_mut() {
                series.range = size;
            }
            current.update(
                data.borrow()
                    .selected(selector.selected())
                    .unwrap_or(&total.borrow()),
            );
            if let Some(area) = area.upgrade() {
                area.queue_draw();
            }
            if let Some(area) = spark.upgrade() {
                area.queue_draw();
            }
            if let Some(grid) = tiles.as_ref().and_then(std::rc::Weak::upgrade) {
                grid.refresh();
            }
        });
        value.append(&range);
        chart_box.append(&ends(&labels.span, &labels.sample));
        let fields = gtk::Box::new(Horizontal, 16);
        fields.set_homogeneous(true);
        fields.set_margin_top(16);
        let (first, second) = match class {
            "cpu" => ("Activity", "Processor"),
            "ram" => ("Physical memory", "Swap"),
            "disk" => ("All disks", "Devices"),
            "network" => ("All interfaces", "Interfaces"),
            _ => ("Graphics", "Device"),
        };
        let stats = Fields::new(first);
        let hardware = Fields::new(second);
        fields.append(&stats.card);
        fields.append(&hardware.card);
        page.append(&fields);
        let view = gtk::ScrolledWindow::builder()
            .child(&page)
            .hexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let details = Rc::new(RefCell::new(Details {
            stats,
            hardware,
            pending: None,
        }));
        view.connect_map(glib::clone!(
            #[strong]
            details,
            #[weak]
            model,
            #[strong]
            labels,
            #[strong]
            history,
            #[strong]
            choose,
            #[strong]
            breakdown,
            move |_| {
                details.borrow_mut().present(&model);
                labels.update(
                    breakdown
                        .borrow()
                        .selected(choose.selected())
                        .unwrap_or(&history.borrow()),
                );
            }
        ));
        Self {
            view,
            model,
            labels,
            plot,
            choose,
            all,
            processors,
            details,
        }
    }

    fn update(&self, graph: &Graph, changed: bool) {
        if let Some(sample) = graph.latest.take() {
            let mut details = self.details.borrow_mut();
            details.pending = Some(sample);
            if self.view.is_mapped() {
                details.present(&self.model);
            }
        } else {
            self.details.borrow_mut().clear(&self.model);
        }
        if let Some(grid) = &self.processors {
            grid.refresh();
        }
        self.plot.queue_draw();
        let data = graph.breakdown.borrow();
        if changed {
            let previous = self
                .choose
                .selected_item()
                .and_downcast::<gtk::StringObject>()
                .map(|s| s.string());
            let mut keys = vec![self.all];
            keys.extend(data.keys.iter().map(String::as_str));
            self.choose.set_model(Some(&gtk::StringList::new(&keys)));
            let index = keys
                .iter()
                .position(|key| Some(*key) == previous.as_deref())
                .unwrap_or(0);
            self.choose.set_selected(index as u32);
            self.choose.set_visible(
                keys.len() > 2 || index != 0 || (self.all == "GPU utilization" && keys.len() > 1),
            );
        }
        if self.view.is_mapped() {
            self.labels.update(
                data.selected(self.choose.selected())
                    .unwrap_or(&graph.history.borrow()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_histories_follow_devices_instead_of_positions() {
        let mut data = Breakdown::default();
        for n in 0..HISTORY + 5 {
            data.update(vec![("a".into(), 2.), ("b".into(), n as f64)], false, 60);
        }
        let history = data.selected(2).unwrap();
        assert_eq!(history.samples.len(), HISTORY);
        assert_eq!(history.samples.front(), Some(&5.));
        assert_eq!(history.sample_at(0., 120), Some((59, 3545.)));
        assert_eq!(history.sample_at(120., 120), Some((0, 3604.)));
        assert!(data.update(vec![("b".into(), 2345.)], false, 60));
        assert_eq!(data.selected(1).unwrap().ceiling(), 4096.);
        let chart = data.series.get_mut("b").unwrap();
        chart.range = 300;
        assert_eq!(chart.sample_at(0., 120), Some((299, 3306.)));
        chart.range = HISTORY;
        assert_eq!(chart.sample_at(0., 120), Some((3599, 6.)));
        assert_eq!(duration(chart.visible().len()), "1 hour");
        assert!(!data.series.contains_key("a"));
        assert!(data.selected(0).is_none());
    }
}

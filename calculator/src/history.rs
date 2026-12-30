use super::*;

const LIMIT: u32 = 8;

impl Calculator {
    pub fn setup_history(self: &Rc<Self>) {
        let popover = gtk::Popover::new();
        popover.add_css_class("a5os-popover");
        self.history.set_popover(Some(&popover));

        let panel = gtk::Box::new(Vertical, 6);
        panel.set_width_request(232);
        let header = gtk::Box::new(Horizontal, 6);
        let title = gtk::Label::builder()
            .label("History")
            .xalign(0.)
            .hexpand(true)
            .margin_start(10)
            .css_classes(["heading"])
            .build();
        header.append(&title);
        let clear = a5os_ui::button("edit-clear-all-symbolic", "Clear History");
        clear.connect_clicked(glib::clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| {
                while let Some(row) = calc.recent.first_child() {
                    calc.recent.remove(&row);
                }
                calc.history.popdown();
            }
        ));
        header.append(&clear);
        panel.append(&header);
        let empty = gtk::Label::builder()
            .label("Press Enter or = to save a result until you close Calculator.")
            .wrap(true)
            .max_width_chars(28)
            .justify(gtk::Justification::Center)
            .css_classes(["a5os-muted"])
            .margin_top(12)
            .margin_bottom(24)
            .build();
        panel.append(&empty);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&self.recent)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(260)
            .propagate_natural_height(true)
            .build();
        panel.append(&scroll);
        popover.set_child(Some(&panel));
        popover.connect_show(glib::clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| {
                let has_items = calc.recent.first_child().is_some();
                clear.set_visible(has_items);
                empty.set_visible(!has_items);
                scroll.set_visible(has_items);
                scroll.vadjustment().set_value(0.);
                if let Some(first) = calc.recent.first_child() {
                    first.child_focus(gtk::DirectionType::TabForward);
                }
            }
        ));
    }

    pub fn remember(self: &Rc<Self>, expression: glib::GString, value: String) {
        let row = gtk::Box::new(Horizontal, 4);
        let labels = gtk::Box::new(Vertical, 0);
        let summary = self.answer.text();
        for (text, class) in [
            (expression.as_str(), "a5os-muted"),
            (summary.as_str(), "heading"),
        ] {
            let label = gtk::Label::builder()
                .label(text)
                .xalign(0.)
                .ellipsize(pango::EllipsizeMode::Middle)
                .max_width_chars(17)
                .css_classes([class])
                .build();
            labels.append(&label);
        }
        let reuse = gtk::Button::builder()
            .child(&labels)
            .hexpand(true)
            .css_classes(["flat"])
            .tooltip_text("Reuse Result")
            .build();
        reuse.connect_clicked(glib::clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| {
                calc.history.popdown();
                calc.input.set_text(&expression);
                calc.input.grab_focus_without_selecting();
                calc.input.set_position(-1);
                calc.committed.set(true);
            }
        ));
        row.append(&reuse);
        let copy = a5os_ui::button("edit-copy-symbolic", "Copy Result");
        copy.set_valign(gtk::Align::Center);
        on_copy(&copy, move || Some(value.clone()));
        row.append(&copy);
        self.recent.prepend(&row);
        if self.recent.observe_children().n_items() > LIMIT
            && let Some(last) = self.recent.last_child()
        {
            self.recent.remove(&last);
        }
    }
}

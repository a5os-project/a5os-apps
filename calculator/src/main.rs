mod history;
mod math;

use adw::prelude::*;
use gtk::{
    Orientation::{Horizontal, Vertical},
    accessible::Property,
    gdk, glib, pango,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn main() -> glib::ExitCode {
    glib::set_application_name("Calculator");
    let app = adw::Application::builder()
        .application_id("org.a5os.Calculator")
        .build();
    app.set_accels_for_action("window.close", &["<Ctrl>w", "<Ctrl>q"]);
    app.connect_startup(|_| {
        a5os_appearance::init();
        let style = gtk::CssProvider::new();
        style.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Calculator")
            .default_width(368)
            .default_height(568)
            .build();
        a5os_ui::style_window(&window);
        window.add_css_class("calculator");
        let calculator = Rc::new(Calculator::new());
        calculator.setup(&window);
        window.present();
        calculator.input.grab_focus();
    });
    app.run()
}

struct Calculator {
    input: gtk::Entry,
    answer: gtk::Label,
    copy: gtk::Button,
    history: gtk::MenuButton,
    recent: gtk::Box,
    result: RefCell<Result<math::Answer, &'static str>>,
    committed: Cell<bool>,
}

impl Calculator {
    fn new() -> Self {
        let input = gtk::Entry::builder()
            .has_frame(false)
            .xalign(1.)
            // Keep an extra character to detect an oversized paste instead
            // of computing a silently truncated expression.
            .max_length(math::MAX_INPUT as i32 + 1)
            .width_chars(1)
            .max_width_chars(1)
            .css_classes(["formula"])
            .build();
        input.update_property(&[Property::Label("Expression")]);
        let answer = gtk::Label::builder()
            .label("0")
            .hexpand(true)
            .xalign(1.)
            .css_classes(["answer", "large"])
            .build();
        Self {
            input,
            answer,
            copy: a5os_ui::button("edit-copy-symbolic", "Copy Result (Ctrl+C)"),
            history: a5os_ui::menu_button("document-open-recent-symbolic", "History (Ctrl+H)"),
            recent: gtk::Box::new(Vertical, 0),
            result: RefCell::new(math::evaluate("")),
            committed: Cell::new(false),
        }
    }

    fn setup(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        self.setup_history();
        let header = a5os_ui::header("Calculator");
        header.pack_start(&self.history);
        window.set_titlebar(Some(&header));

        let page = gtk::Box::new(Vertical, 0);
        let display = gtk::Box::new(Vertical, 4);
        display.add_css_class("display");
        display.append(&self.input);
        let row = gtk::Box::new(Horizontal, 8);
        self.copy.set_valign(gtk::Align::Center);
        self.copy.set_focus_on_click(false);
        row.set_height_request(60);
        row.append(&self.copy);
        let result = gtk::ScrolledWindow::builder()
            .child(&self.answer)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .build();
        row.append(&result);
        display.append(&row);
        page.append(&display);

        page.append(&self.keypad());
        window.set_child(Some(&page));
        self.connect_input(window);
        self.copy.set_sensitive(false);
    }

    fn keypad(self: &Rc<Self>) -> gtk::Grid {
        let grid = gtk::Grid::builder()
            .row_homogeneous(true)
            .column_homogeneous(true)
            .column_spacing(8)
            .row_spacing(8)
            .vexpand(true)
            .css_classes(["keypad"])
            .build();
        for (i, label) in [
            "AC", "( )", "%", "÷", "7", "8", "9", "×", "4", "5", "6", "−", "1", "2", "3", "+", "0",
            ".", "⌫", "=",
        ]
        .into_iter()
        .enumerate()
        {
            let key = match label {
                "=" => a5os_ui::primary_button(label),
                "⌫" => gtk::Button::from_icon_name("edit-clear-symbolic"),
                _ => gtk::Button::with_label(label),
            };
            key.set_focus_on_click(false);
            if label != "=" {
                key.add_css_class(match label {
                    "AC" | "( )" | "%" => "function",
                    "+" | "−" | "×" | "÷" => "operator",
                    _ => "digit",
                });
            }
            if label == "AC" {
                key.add_css_class("clear");
            }
            let name = match label {
                "AC" => "Clear (Esc)",
                "( )" => "Open or Close Parentheses",
                "⌫" => "Backspace",
                "=" => "Calculate (Enter)",
                "÷" => "Divide",
                "×" => "Multiply",
                "−" => "Subtract",
                "+" => "Add",
                "%" => "Percent",
                "." => "Decimal Point",
                _ => label,
            };
            key.update_property(&[Property::Label(name)]);
            if matches!(label, "AC" | "=" | "( )" | "⌫") {
                key.set_tooltip_text(Some(name));
            }
            key.connect_clicked(glib::clone!(
                #[weak(rename_to = calc)]
                self,
                move |_| calc.press(label)
            ));
            grid.attach(&key, i as i32 % 4, i as i32 / 4, 1, 1);
        }
        grid
    }

    fn connect_input(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        self.input.connect_cursor_position_notify(glib::clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| calc.committed.set(false)
        ));
        self.input.connect_changed(glib::clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| calc.refresh()
        ));
        self.input.connect_activate(glib::clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| calc.press("=")
        ));
        let weak = Rc::downgrade(self);
        on_copy(&self.copy, move || {
            weak.upgrade()?
                .result
                .borrow()
                .as_ref()
                .ok()
                .map(|answer| answer.value.clone())
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let calc = self.clone();
        keys.connect_key_pressed(move |_, key, _, state| calc.key(key, state).into());
        window.add_controller(keys);
    }

    fn refresh(&self) {
        self.committed.set(false);
        let input = self.input.text();
        let empty = input.trim().is_empty();
        let result = math::evaluate(&input);
        let (text, class) = match &result {
            Ok(answer) => {
                let text = if answer.rounded {
                    format!("≈ {}", answer.value)
                } else {
                    answer.value.clone()
                };
                let class = match text.len() {
                    0..=8 => "large",
                    9..=13 => "medium",
                    _ => "small",
                };
                (text, class)
            }
            Err(_) if empty => ("0".into(), "large"),
            Err("Enter a number" | "Missing closing parenthesis")
                if input
                    .trim_end()
                    .ends_with(|c: char| c.is_ascii_digit() || "+-−*/×÷.(%)".contains(c)) =>
            {
                ("…".into(), "pending")
            }
            Err(msg) => (msg.to_string(), "error"),
        };
        // Entry changes are synchronous. Keep the exact preview for Enter,
        // copying and chaining until the next edit, including invalid input.
        let valid = result.is_ok();
        *self.result.borrow_mut() = result;
        self.copy.set_sensitive(valid);
        self.display(&text, class);
    }

    fn display(&self, text: &str, class: &str) {
        if !self.answer.has_css_class(class) {
            self.answer.set_css_classes(&["answer", class]);
        }
        if self.answer.label() != text {
            self.answer.set_label(text);
        }
    }

    fn key(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType) -> bool {
        use gdk::{Key, ModifierType};
        if self.history.is_active() {
            return false;
        }
        if state.contains(ModifierType::CONTROL_MASK) {
            match key {
                Key::c if self.input.selection_bounds().is_none() => self.copy.emit_clicked(),
                Key::h => self.history.popup(),
                Key::v if self.committed.replace(false) => {
                    self.input.select_region(0, -1);
                    return false;
                }
                _ => {
                    self.committed.set(false);
                    return false;
                }
            }
        } else if state.intersects(ModifierType::ALT_MASK | ModifierType::SUPER_MASK) {
            return false;
        } else {
            match key {
                Key::Return | Key::KP_Enter => return false,
                Key::Escape => self.press("AC"),
                Key::equal | Key::KP_Equal => self.press("="),
                Key::KP_Decimal | Key::KP_Separator => self.press("."),
                Key::KP_Add => self.press("+"),
                Key::KP_Subtract => self.press("−"),
                Key::KP_Multiply => self.press("×"),
                Key::KP_Divide => self.press("÷"),
                _ => match key.to_unicode() {
                    Some('*') => self.press("×"),
                    Some('/') => self.press("÷"),
                    Some('-') => self.press("−"),
                    Some(c @ ('0'..='9' | '+' | '%' | '(' | ')' | '.')) => {
                        self.press(&c.to_string())
                    }
                    _ => {
                        if !matches!(
                            key,
                            Key::Shift_L | Key::Shift_R | Key::Control_L | Key::Control_R
                        ) {
                            self.committed.set(false);
                        }
                        return false;
                    }
                },
            }
        }
        true
    }

    fn press(self: &Rc<Self>, key: &str) {
        let input = &self.input;
        input.grab_focus_without_selecting();
        match key {
            "=" => {
                let expression = input.text();
                if expression.trim().is_empty() {
                    return;
                }
                match &*self.result.borrow() {
                    Ok(answer) if !self.committed.replace(true) => {
                        self.remember(expression, answer.value.clone())
                    }
                    Ok(_) => (),
                    Err(msg) => self.display(msg, "error"),
                }
                self.answer.announce(
                    &self.answer.text(),
                    gtk::AccessibleAnnouncementPriority::Medium,
                );
            }
            "AC" => input.set_text(""),
            "⌫" => {
                if input.selection_bounds().is_some() {
                    input.delete_selection();
                } else {
                    let end = input.position();
                    if end > 0 {
                        input.delete_text(end - 1, end);
                    }
                }
            }
            _ => {
                if self.committed.replace(false) {
                    if matches!(key, "+" | "−" | "÷" | "×" | "%") {
                        // Drop the borrow before set_text emits changed.
                        let next = match &*self.result.borrow() {
                            // Preserve exact fractions across chained calculations.
                            Ok(a) if a.rounded => Some(format!("({}){key}", input.text())),
                            Ok(a) => Some(format!("{}{key}", a.value)),
                            Err(_) => None,
                        };
                        if let Some(next) = next {
                            input.set_text(&next);
                            input.set_position(-1);
                            return;
                        }
                    } else {
                        input.set_text("");
                    }
                }
                input.delete_selection();
                let mut pos = input.position();
                let symbol = if key == "( )" {
                    let left = input.chars(0, pos);
                    if !left
                        .trim_end()
                        .ends_with(|c: char| c.is_ascii_digit() || matches!(c, ')' | '%' | '.'))
                    {
                        "("
                    } else if left.matches('(').count() > left.matches(')').count() {
                        ")"
                    } else {
                        "×("
                    }
                } else {
                    key
                };
                input.insert_text(symbol, &mut pos);
                input.set_position(pos);
            }
        }
    }
}

// Keep feedback local to the result that was copied. Repeated copies extend
// the checkmark instead of letting an earlier timer clear it prematurely.
fn on_copy(button: &gtk::Button, value: impl Fn() -> Option<String> + 'static) {
    let icons = a5os_appearance::motion::crossfade();
    for (name, icon) in [
        ("copy", "edit-copy-symbolic"),
        ("done", "object-select-symbolic"),
    ] {
        icons.add_named(&gtk::Image::from_icon_name(icon), Some(name));
    }
    button.set_child(Some(&icons));
    let timer = Rc::new(Cell::new(None::<glib::SourceId>));
    let pending = timer.clone();
    icons.connect_unmap(move |icons| {
        if let Some(id) = pending.take() {
            id.remove();
        }
        icons.set_visible_child_name("copy");
    });
    button.connect_clicked(move |button| {
        let Some(value) = value() else { return };
        button.clipboard().set_text(&value);
        button.announce("Result copied", gtk::AccessibleAnnouncementPriority::Medium);
        icons.set_visible_child_name("done");
        if let Some(id) = timer.take() {
            id.remove();
        }
        let pending = timer.clone();
        timer.set(Some(glib::timeout_add_local_once(
            std::time::Duration::from_secs(1),
            glib::clone!(
                #[weak]
                icons,
                move || {
                    pending.take();
                    icons.set_visible_child_name("copy");
                }
            ),
        )));
    });
}

mod document;
mod find;
mod json;
mod syntax;
mod words;

use adw::prelude::*;
use document::Document;
use gtk::{
    Orientation::{Horizontal, Vertical},
    gio, glib,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use syntax::{Highlight, Language};

fn main() -> glib::ExitCode {
    glib::set_application_name("Editor");
    let app = adw::Application::builder()
        .application_id("org.a5os.Editor")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(|_| a5os_appearance::init());
    let windows = Rc::new(RefCell::new(Vec::<Rc<Editor>>::new()));
    app.connect_window_removed(glib::clone!(
        #[strong]
        windows,
        move |_, window| {
            windows.borrow_mut().retain(|e| e.window != *window);
        }
    ));
    app.connect_activate(glib::clone!(
        #[strong]
        windows,
        move |app| {
            windows.borrow_mut().push(Editor::new(app, None));
        }
    ));
    app.connect_open(move |app, files, _| {
        for file in files {
            if let Some(editor) = windows
                .borrow()
                .iter()
                .find(|e| e.file.borrow().as_ref().is_some_and(|f| f.equal(file)))
            {
                editor.window.present();
                continue;
            }
            windows
                .borrow_mut()
                .push(Editor::new(app, Some(file.clone())));
        }
    });
    app.run()
}

struct Editor {
    window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    view: gtk::TextView,
    buffer: gtk::TextBuffer,
    position: gtk::Label,
    mode: gtk::Label,
    state: gtk::Label,
    count: gtk::Label,
    count_pending: Cell<Option<glib::SourceId>>,
    saving: Cell<bool>,
    file: RefCell<Option<gio::File>>,
    document: RefCell<Option<Document>>,
    highlight: RefCell<Highlight>,
    pending: Cell<Option<glib::SourceId>>,
    busy: Cell<bool>,
    find: find::Find,
    notices: adw::ToastOverlay,
    revision: Cell<u64>,
}

fn button(icon: &str, tooltip: &str, action: &str) -> gtk::Button {
    let b = a5os_ui::button(icon, tooltip);
    b.set_action_name(Some(action));
    b
}

// Keep the editable widgets outside the breakpoint bin so crossing the
// breakpoint while typing doesn't move keyboard focus to the header.
fn compact_bar<W: IsA<gtk::Widget>>(
    bar: &impl IsA<gtk::Widget>,
    hide: &[&W],
) -> adw::BreakpointBin {
    let bin = adw::BreakpointBin::new();
    bin.set_child(Some(bar));
    bin.set_size_request(320, bar.measure(Vertical, -1).0);
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 520sp").unwrap());
    for widget in hide {
        narrow.add_setter(widget.as_ref(), "visible", Some(&false.to_value()));
    }
    bin.add_breakpoint(narrow);
    bin
}

fn gutter(view: &gtk::TextView, scroll: &gtk::ScrolledWindow) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(52).build();
    area.add_css_class("view");
    area.set_draw_func(glib::clone!(
        #[weak]
        view,
        move |area, cr, width, height| {
            let rect = view.visible_rect();
            let (mut line, _) = view.line_at_y(rect.y());
            let current = view
                .buffer()
                .iter_at_mark(&view.buffer().get_insert())
                .line();
            let color = area.color();
            cr.select_font_face(
                "monospace",
                gtk::cairo::FontSlant::Normal,
                gtk::cairo::FontWeight::Normal,
            );
            cr.set_font_size(12.);
            loop {
                let location = view.iter_location(&line);
                let y = location.y() - rect.y();
                if y > height {
                    break;
                }
                let number = (line.line() + 1).to_string();
                let alpha = if current == line.line() { 0.95 } else { 0.48 };
                cr.set_source_rgba(
                    color.red() as f64,
                    color.green() as f64,
                    color.blue() as f64,
                    alpha,
                );
                if let Ok(extents) = cr.text_extents(&number) {
                    cr.move_to(
                        (width - 12) as f64 - extents.width(),
                        (y + location.height() / 2 + 4) as f64,
                    );
                    let _ = cr.show_text(&number);
                }
                if line.is_end() {
                    break;
                }
                line.forward_line();
                if line.is_end() && !line.starts_line() {
                    break;
                }
            }
        }
    ));
    let redraw = glib::clone!(
        #[weak]
        area,
        move || area.queue_draw()
    );
    scroll.vadjustment().connect_value_changed(glib::clone!(
        #[strong]
        redraw,
        move |_| redraw()
    ));
    // Horizontal movement only changes the status label, not the gutter.
    let last_line = Cell::new(0);
    view.buffer().connect_cursor_position_notify(glib::clone!(
        #[strong]
        redraw,
        move |buffer| {
            let line = buffer.iter_at_mark(&buffer.get_insert()).line();
            if last_line.replace(line) != line {
                redraw();
            }
        }
    ));
    view.buffer().connect_changed(glib::clone!(
        #[weak]
        area,
        move |buffer| {
            let digits = buffer.line_count().ilog10() as i32 + 1;
            area.set_content_width(52.max(24 + digits * 8));
            redraw();
        }
    ));
    view.connect_wrap_mode_notify(glib::clone!(
        #[weak]
        area,
        move |_| area.queue_draw()
    ));
    area
}

impl Editor {
    fn new(app: &adw::Application, file: Option<gio::File>) -> Rc<Self> {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(900)
            .default_height(630)
            .build();
        a5os_ui::style_window(&window);
        let layout = adw::ToolbarView::new();
        window.set_content(Some(&layout));
        let header = a5os_ui::header("Editor");
        let title = adw::WindowTitle::new("Untitled", "");
        header.set_title_widget(Some(&title));
        let open = gtk::Button::with_label("Open");
        open.set_action_name(Some("win.open"));
        open.set_tooltip_text(Some("Open Files (Ctrl+O)"));
        header.pack_start(&open);
        let find_button = button("edit-find-symbolic", "Find (Ctrl+F)", "win.find");
        header.pack_start(&find_button);

        let menu = gio::Menu::new();
        for group in [
            &[
                ("New Window", "win.new"),
                ("Open…", "win.open"),
                ("Save As…", "win.save-as"),
            ][..],
            &[
                ("Undo", "win.undo"),
                ("Redo", "win.redo"),
                ("Find", "win.find"),
                ("Find and Replace", "win.replace"),
                ("Format JSON", "win.format-json"),
            ],
            &[("Wrap Lines", "win.wrap"), ("Line Numbers", "win.numbers")],
            &[("Close Window", "win.close")],
        ] {
            let section = gio::Menu::new();
            for &(label, action) in group {
                section.append(Some(label), Some(action));
            }
            menu.append_section(None, &section);
        }
        let menu_button = a5os_ui::menu_button("open-menu-symbolic", "Main Menu (F10)");
        menu_button.set_primary(true);
        menu_button.set_menu_model(Some(&menu));
        header.pack_end(&menu_button);
        let save = gtk::Button::with_label("Save");
        save.set_action_name(Some("win.save"));
        save.set_tooltip_text(Some("Save (Ctrl+S)"));
        save.add_css_class("a5os-primary");
        header.pack_end(&save);
        layout.add_top_bar(&compact_bar(&header, &[&open, &find_button]));

        let body = gtk::Box::new(Vertical, 0);
        let row = gtk::Box::new(Horizontal, 0);
        let code = file.as_ref().and_then(|f| f.basename()).is_some_and(|p| {
            matches!(Language::from_name(&p.to_string_lossy()), Language::Code(_))
        });
        let view = gtk::TextView::builder()
            .monospace(true)
            .left_margin(if code { 16 } else { 24 })
            .right_margin(24)
            .top_margin(20)
            .bottom_margin(24)
            .pixels_below_lines(if code { 4 } else { 6 })
            .wrap_mode(gtk::WrapMode::WordChar)
            .build();
        let mut tabs = gtk::pango::TabArray::new(1, true);
        tabs.set_tab(
            0,
            gtk::pango::TabAlign::Left,
            view.create_pango_layout(Some("    ")).pixel_size().0,
        );
        view.set_tabs(&tabs);
        let buffer = view.buffer();
        buffer.set_enable_undo(true);
        buffer.set_max_undo_levels(500);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&view)
            .hexpand(true)
            .vexpand(true)
            .build();
        let numbers = gutter(&view, &scroll);
        let gutter = gtk::Box::new(Horizontal, 0);
        gutter.append(&numbers);
        gutter.append(&gtk::Separator::new(Vertical));
        gutter.set_visible(code);
        row.append(&gutter);
        row.append(&scroll);
        let find = find::Find::new();
        body.append(&find.panel);
        body.append(&row);
        let notices = adw::ToastOverlay::new();
        notices.set_child(Some(&body));
        layout.set_content(Some(&notices));
        let status = gtk::Box::new(Horizontal, 14);
        status.add_css_class("a5os-status");
        let state = gtk::Label::new(None);
        let count = gtk::Label::builder()
            .hexpand(true)
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let mode = gtk::Label::new(None);
        let encoding = gtk::Label::new(Some("UTF-8"));
        let position = gtk::Label::new(None);
        status.append(&state);
        for label in [&count, &mode, &encoding, &position] {
            label.add_css_class("a5os-muted");
            status.append(label);
        }
        layout.add_bottom_bar(&compact_bar(&status, &[&mode, &encoding]));

        let highlight = RefCell::new(Highlight::new(&buffer));
        let e = Rc::new(Self {
            find,
            notices,
            revision: Cell::default(),
            window,
            title,
            view,
            buffer,
            mode,
            position,
            state,
            count,
            count_pending: Cell::default(),
            saving: Cell::default(),
            file: RefCell::new(file.clone()),
            document: RefCell::default(),
            highlight,
            pending: Cell::default(),
            busy: Cell::default(),
        });
        e.buffer.connect_cursor_position_notify(glib::clone!(
            #[weak]
            e,
            move |_| e.cursor()
        ));
        e.buffer.connect_modified_changed(glib::clone!(
            #[weak]
            e,
            move |_| e.update_title()
        ));
        e.buffer.connect_changed(glib::clone!(
            #[weak]
            e,
            move |buffer| {
                e.revision.set(e.revision.get().wrapping_add(1));
                if let Some(id) = e.pending.take() {
                    id.remove()
                }
                if !e.highlight.borrow().needed(buffer) {
                    return;
                }
                e.pending.set(Some(glib::timeout_add_local_once(
                    std::time::Duration::from_millis(120),
                    glib::clone!(
                        #[weak]
                        e,
                        move || {
                            e.pending.take();
                            e.highlight.borrow().apply(&e.buffer);
                        }
                    ),
                )));
            }
        ));
        e.buffer.connect_modified_changed(move |buffer| {
            if buffer.is_modified() {
                save.add_css_class("suggested-action");
            } else {
                save.remove_css_class("suggested-action");
            }
        });
        let style = adw::StyleManager::default();
        let update = glib::clone!(
            #[weak]
            e,
            move |style: &adw::StyleManager| e.highlight.borrow().update_colors(style)
        );
        let listeners = Cell::new(Some([
            style.connect_dark_notify(update.clone()),
            style.connect_high_contrast_notify(update),
        ]));
        e.window.connect_destroy(move |_| {
            if let Some(ids) = listeners.take() {
                for id in ids {
                    style.disconnect(id);
                }
            }
        });
        e.actions(&gutter);
        e.setup_find();
        e.setup_words();
        e.cursor();
        e.configure();
        e.window.present();
        if let Some(file) = file {
            e.busy.set(true);
            e.view.set_editable(false);
            glib::spawn_future_local(glib::clone!(
                #[strong]
                e,
                async move {
                    match Document::load(file).await {
                        Ok((doc, text)) => {
                            e.document.replace(Some(doc));
                            e.buffer.set_text(&text);
                            e.buffer.set_modified(false);
                            e.buffer.place_cursor(&e.buffer.start_iter());
                            e.configure();
                        }
                        Err(message) => {
                            e.file.replace(None);
                            e.configure();
                            e.error("Could Not Open File", &message).await;
                        }
                    }
                    e.busy.set(false);
                    e.view.set_editable(true);
                    e.view.grab_focus();
                }
            ));
        } else {
            e.view.grab_focus();
        }
        e
    }

    fn cursor(&self) {
        let iter = self.buffer.iter_at_mark(&self.buffer.get_insert());
        self.position.set_label(&format!(
            "Ln {}, Col {}",
            iter.line() + 1,
            iter.line_offset() + 1
        ));
    }

    fn name(&self) -> String {
        self.file
            .borrow()
            .as_ref()
            .and_then(|f| f.basename())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    fn update_title(&self) {
        let prefix = if self.buffer.is_modified() {
            "• "
        } else {
            ""
        };
        let name = self.name();
        self.title.set_title(&name);
        self.state.set_label(if self.saving.get() {
            "Saving…"
        } else if self.buffer.is_modified() {
            "Unsaved"
        } else if self.document.borrow().is_some() {
            "Saved"
        } else if self.file.borrow().is_some() {
            "Opening…"
        } else {
            "New"
        });
        self.window
            .set_title(Some(&format!("{prefix}{name} — Editor")));
    }

    fn configure(&self) {
        self.update_title();
        let language = Language::from_name(&self.name());
        self.mode.set_label(language.name());
        self.highlight.borrow_mut().configure(language);
        if let Some(parent) = self.file.borrow().as_ref().and_then(|f| f.parent()) {
            let subtitle = parent
                .path()
                .and_then(|path| {
                    path.strip_prefix(glib::home_dir())
                        .ok()
                        .map(|p| std::path::Path::new("~").join(p).display().to_string())
                })
                .unwrap_or_else(|| parent.parse_name().to_string());
            self.title.set_subtitle(&subtitle);
        } else {
            self.title.set_subtitle("");
        }
    }

    async fn error(&self, heading: &str, message: &str) {
        a5os_ui::error_dialog(heading, message)
            .choose_future(Some(&self.window))
            .await;
    }
}

impl Editor {
    fn action(self: &Rc<Self>, name: &str, keys: &[&str], run: impl Fn(&Rc<Self>) + 'static) {
        let action = gio::SimpleAction::new(name, None);
        let e = self;
        action.connect_activate(glib::clone!(
            #[weak]
            e,
            move |_, _| {
                if !e.busy.get() {
                    run(&e);
                }
            }
        ));
        self.window.add_action(&action);
        if !keys.is_empty() {
            self.window
                .application()
                .unwrap()
                .set_accels_for_action(&format!("win.{name}"), keys);
        }
    }

    fn toggle(&self, name: &str, initial: bool, update: impl Fn(bool) + 'static) {
        let action = gio::SimpleAction::new_stateful(name, None, &initial.to_variant());
        action.connect_activate(move |a, _| {
            let on = !a.state().unwrap().get::<bool>().unwrap();
            a.set_state(&on.to_variant());
            update(on);
        });
        self.window.add_action(&action);
    }

    fn actions(self: &Rc<Self>, numbers: &gtk::Box) {
        self.toggle(
            "numbers",
            numbers.get_visible(),
            glib::clone!(
                #[weak]
                numbers,
                move |on| numbers.set_visible(on)
            ),
        );
        let view = &self.view;
        self.toggle(
            "wrap",
            true,
            glib::clone!(
                #[weak]
                view,
                move |on| view.set_wrap_mode(if on {
                    gtk::WrapMode::WordChar
                } else {
                    gtk::WrapMode::None
                })
            ),
        );
        self.action("new", &["<Control>n"], |e| {
            e.window.application().unwrap().activate()
        });
        self.action("open", &["<Control>o"], |e| {
            e.busy.set(true);
            glib::spawn_future_local(glib::clone!(
                #[strong]
                e,
                async move {
                    let chooser = gtk::FileDialog::builder().title("Open Files").build();
                    match chooser.open_multiple_future(Some(&e.window)).await {
                        Ok(list) => {
                            let files = list.iter::<gio::File>().flatten().collect::<Vec<_>>();
                            if !files.is_empty() {
                                e.window.application().unwrap().open(&files, "");
                            }
                        }
                        Err(err) if !err.matches(gtk::DialogError::Dismissed) => {
                            e.error("Could Not Open Files", &err.to_string()).await
                        }
                        Err(_) => {}
                    }
                    e.busy.set(false);
                }
            ));
        });
        for (name, keys, as_new) in [
            ("save", "<Control>s", false),
            ("save-as", "<Control><Shift>s", true),
        ] {
            self.action(name, &[keys], move |e| {
                e.busy.set(true);
                glib::spawn_future_local(glib::clone!(
                    #[strong]
                    e,
                    async move {
                        e.save(as_new).await;
                        e.busy.set(false);
                    }
                ));
            });
        }
        self.action("undo", &["<Control>z"], |e| {
            if e.buffer.can_undo() {
                e.buffer.undo();
            }
        });
        self.action("redo", &["<Control><Shift>z", "<Control>y"], |e| {
            if e.buffer.can_redo() {
                e.buffer.redo();
            }
        });
        for key in ["undo", "redo"] {
            let action = self.window.lookup_action(key).unwrap();
            self.buffer
                .bind_property(&format!("can-{key}"), &action, "enabled")
                .sync_create()
                .build();
        }
        self.action("format-json", &["<Control><Shift>j"], |e| {
            e.busy.set(true);
            glib::spawn_future_local(glib::clone!(
                #[strong]
                e,
                async move {
                    e.format_json().await;
                    e.busy.set(false);
                }
            ));
        });
        self.action("close", &["<Control>w"], |e| e.window.close());
        let e = self;
        self.window.connect_close_request(glib::clone!(
            #[weak]
            e,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                if e.busy.get() {
                    return glib::Propagation::Stop;
                }
                if !e.buffer.is_modified() {
                    return glib::Propagation::Proceed;
                }
                e.busy.set(true);
                glib::spawn_future_local(glib::clone!(
                    #[strong]
                    e,
                    async move {
                        let alert = adw::AlertDialog::new(
                            Some("Save Changes?"),
                            Some(&format!(
                                "Changes to “{}” will be lost if you don’t save them.",
                                e.name()
                            )),
                        );
                        alert.add_responses(&[
                            ("cancel", "Cancel"),
                            ("discard", "Discard"),
                            ("save", "Save"),
                        ]);
                        alert.set_close_response("cancel");
                        alert.set_default_response(Some("save"));
                        alert.set_response_appearance(
                            "discard",
                            adw::ResponseAppearance::Destructive,
                        );
                        alert.set_response_appearance("save", adw::ResponseAppearance::Suggested);
                        let close = match alert.choose_future(Some(&e.window)).await.as_str() {
                            "discard" => true,
                            "save" => e.save(false).await,
                            _ => false,
                        };
                        e.busy.set(false);
                        if close {
                            e.window.destroy();
                        }
                    }
                ));
                glib::Propagation::Stop
            }
        ));
    }

    fn replace_document(&self, text: &str) {
        let (start, end) = self.buffer.bounds();
        self.replace_range(start, end, text);
    }

    fn replace_range(&self, mut start: gtk::TextIter, mut end: gtk::TextIter, text: &str) {
        let b = &self.buffer;
        // GTK 4.24 can merge a replacement into a preceding redone edit.
        // Close that group before starting the new, independently undoable edit.
        b.begin_user_action();
        b.end_user_action();
        b.begin_user_action();
        b.delete(&mut start, &mut end);
        b.insert(&mut start, text);
        b.place_cursor(&start);
        b.end_user_action();
    }

    async fn format_json(&self) {
        let b = &self.buffer;
        let revision = self.revision.get();
        let input = b.text(&b.start_iter(), &b.end_iter(), true);
        let result = gio::spawn_blocking(move || {
            json::format(&input).map(|text| (text != input.as_str()).then_some(text))
        })
        .await;
        let message = if revision != self.revision.get() {
            "Document changed during formatting. Try again."
        } else {
            match result {
                Ok(Ok(Some(text))) => {
                    self.replace_document(&text);
                    b.place_cursor(&b.start_iter());
                    self.view.scroll_to_mark(&b.get_insert(), 0., true, 0., 0.);
                    self.view.grab_focus();
                    "JSON formatted"
                }
                Ok(Ok(None)) => "JSON is already formatted",
                Ok(Err(reason)) => {
                    self.error("Could Not Format JSON", &reason).await;
                    return;
                }
                Err(_) => "Formatting failed. Your document is unchanged.",
            }
        };
        self.notices.add_toast(adw::Toast::new(message));
    }

    async fn choose_destination(&self, current: Option<&Document>) -> Option<gio::File> {
        let chooser = gtk::FileDialog::builder().title("Save As").build();
        if let Some(doc) = current {
            chooser.set_initial_file(Some(&doc.file));
        } else {
            chooser.set_initial_name(Some("Untitled.txt"));
        }
        match chooser.save_future(Some(&self.window)).await {
            Ok(file) => Some(file),
            Err(err) => {
                if !err.matches(gtk::DialogError::Dismissed) {
                    self.error("Could Not Choose File", &err.to_string()).await;
                }
                None
            }
        }
    }

    async fn save(&self, as_new: bool) -> bool {
        let current = self.document.borrow().clone();
        let mut destination = current.as_ref().filter(|_| !as_new).map(|d| d.file.clone());
        loop {
            let file = match destination.take() {
                Some(file) => file,
                None => {
                    let Some(file) = self.choose_destination(current.as_ref()).await else {
                        return false;
                    };
                    file
                }
            };
            let b = &self.buffer;
            let revision = self.revision.get();
            let snapshot = b.text(&b.start_iter(), &b.end_iter(), true);
            self.saving.set(true);
            self.update_title();
            let result = Document::write(current.as_ref(), file, snapshot).await;
            self.saving.set(false);
            self.update_title();
            let doc = match result {
                Ok(doc) => doc,
                Err(message) => {
                    let alert = adw::AlertDialog::new(Some("Could Not Save File"), Some(&message));
                    alert.add_responses(&[("cancel", "Cancel"), ("save-as", "Save As…")]);
                    alert.set_close_response("cancel");
                    alert.set_default_response(Some("save-as"));
                    alert.set_response_appearance("save-as", adw::ResponseAppearance::Suggested);
                    if alert.choose_future(Some(&self.window)).await == "save-as" {
                        continue;
                    }
                    return false;
                }
            };
            let renamed = current
                .as_ref()
                .is_none_or(|old| !old.file.equal(&doc.file));
            self.file.replace(Some(doc.file.clone()));
            self.document.replace(Some(doc));
            // Keep later edits dirty if the user typed during asynchronous I/O.
            let changed = self.revision.get() != revision;
            b.set_modified(changed);
            if renamed {
                self.configure();
                self.highlight.borrow().apply(b);
            }
            return !changed;
        }
    }
}

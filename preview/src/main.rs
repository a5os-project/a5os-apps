mod dialogs;
mod document;
mod input;
mod view;

use adw::prelude::*;
use document::{Edit, Frame, Image, Rect};
use gtk::{cairo, gdk, gio, glib};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use view::{Layout, View};

const APP_ID: &str = "org.a5os.Preview";
const MAX_WINDOWS: usize = 6;

fn main() -> glib::ExitCode {
    glib::set_application_name("Preview");
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(|_| {
        a5os_appearance::init();
        let style = gtk::CssProvider::new();
        style.load_from_string(include_str!("preview.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(|app| Viewer::open(app, None));
    app.connect_open(|app, files, _| {
        for file in files
            .iter()
            .take(MAX_WINDOWS.saturating_sub(app.windows().len()) + 1)
        {
            Viewer::open(app, Some(file));
        }
    });
    app.run()
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Tool {
    #[default]
    Pan,
    Copy,
    Crop,
    Mark,
}

#[derive(Default)]
struct State {
    path: PathBuf,
    page: u32,
    pages: Option<u32>,
    image: Option<Image>,
    surface: Option<cairo::ImageSurface>,
    undo: Option<(Image, bool)>,
    view: View,
    tool: Tool,
    selection: Option<Rect>,
    dirty: bool,
    busy: bool,
}

struct Viewer {
    window: glib::WeakRef<adw::ApplicationWindow>,
    title: adw::WindowTitle,
    overlay: adw::ToastOverlay,
    body: gtk::Stack,
    empty: gtk::ScrolledWindow,
    files: gtk::Box,
    tools: gtk::Box,
    copy: gtk::Button,
    cancel: gtk::Button,
    spinner: gtk::Spinner,
    canvas: gtk::DrawingArea,
    footer: gtk::Stack,
    hint: gtk::Label,
    navigation: gtk::Box,
    page: gtk::Label,
    zoom: gtk::Button,
    state: RefCell<State>,
}

fn button(name: &str, icon: &str, tip: &str) -> gtk::Button {
    let b = a5os_ui::button(icon, tip);
    b.set_action_name(Some(&format!("win.{name}")));
    b
}

fn selection_button(
    narrow: &adw::Breakpoint,
    action: &str,
    icon: &str,
    label: &str,
    tip: &str,
) -> gtk::Button {
    let button = button(action, icon, tip);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let text = gtk::Label::new(Some(label));
    narrow.add_setter(&text, "visible", Some(&false.to_value()));
    content.append(&gtk::Image::from_icon_name(icon));
    content.append(&text);
    button.set_child(Some(&content));
    button
}

fn tools_menu() -> gtk::MenuButton {
    let menu = a5os_ui::menu_button("open-menu-symbolic", "Show Document Tools (F10)");
    menu.set_primary(true);
    let model = gio::Menu::new();
    for items in [
        &[
            ("Open File…", "open"),
            ("Fit to Window", "fit"),
            ("Rotate Clockwise", "rotate"),
        ][..],
        &[
            ("Copy Area", "copy"),
            ("Crop Selection", "crop"),
            ("Draw Rectangle", "mark"),
            ("Resize…", "resize"),
            ("Undo Edit", "undo"),
        ],
        &[("Recognize Text…", "ocr"), ("Export PNG Copy…", "export")],
    ] {
        let section = gio::Menu::new();
        for (label, action) in items {
            section.append(Some(label), Some(&format!("win.{action}")));
        }
        model.append_section(None, &section);
    }
    menu.set_menu_model(Some(&model));
    menu
}

fn prompt(icon: &str, title: &str, detail: &str) -> gtk::Box {
    let page = a5os_ui::empty_state(icon, title, detail);
    let open = a5os_ui::primary_button("Open File…");
    open.set_halign(gtk::Align::Center);
    open.set_action_name(Some("win.open"));
    page.append(&open);
    page
}

impl Viewer {
    fn open(app: &adw::Application, file: Option<&gio::File>) {
        if app.windows().len() >= MAX_WINDOWS {
            if let Some(window) = app.active_window() {
                window.present();
                a5os_ui::error_dialog(
                    "Six Documents Open",
                    "Close a Preview window before opening another file.",
                )
                .present(Some(&window));
            }
            return;
        }
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Preview")
            .default_width(960)
            .default_height(720)
            .width_request(320)
            .height_request(280)
            .build();
        a5os_ui::style_window(&window);
        let narrow =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 520sp").unwrap());
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.add_css_class("a5os-header");
        let title = adw::WindowTitle::new("Preview", "");
        header.set_title_widget(Some(&title));
        let files = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let open = button("open", "document-open-symbolic", "Open File (Ctrl+O)");
        narrow.add_setter(&open, "visible", Some(&false.to_value()));
        files.append(&open);
        let copy = selection_button(
            &narrow,
            "copy",
            "edit-copy-symbolic",
            "Copy Area",
            "Copy Area (Ctrl+C)",
        );
        let cancel = selection_button(
            &narrow,
            "cancel",
            "process-stop-symbolic",
            "Cancel",
            "Cancel Selection (Esc)",
        );
        files.append(&copy);
        files.append(&cancel);
        header.pack_start(&files);
        let spinner = gtk::Spinner::new();
        header.pack_start(&spinner);
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let rotate = button(
            "rotate",
            "object-rotate-right-symbolic",
            "Rotate Clockwise (Ctrl+R)",
        );
        narrow.add_setter(&rotate, "visible", Some(&false.to_value()));
        tools.append(&rotate);
        tools.append(&tools_menu());
        header.pack_end(&tools);
        toolbar.add_top_bar(&header);

        let empty = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&prompt(
                "image-x-generic-symbolic",
                "Open an Image or PDF",
                "Drop a file here or choose one from your computer.",
            ))
            .build();
        let canvas = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .accessible_role(gtk::AccessibleRole::Img)
            .css_classes(["preview-canvas"])
            .build();
        let body = a5os_appearance::motion::crossfade();
        body.add_child(&empty);
        body.add_child(&canvas);
        let overlay = adw::ToastOverlay::new();
        overlay.set_child(Some(&body));
        toolbar.set_content(Some(&overlay));

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        controls.set_halign(gtk::Align::Center);
        controls.set_margin_top(6);
        controls.set_margin_bottom(6);
        let navigation = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let page = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .width_chars(7)
            .build();
        let jump = gtk::Button::builder()
            .child(&page)
            .action_name("win.jump")
            .tooltip_text("Go to Page (Ctrl+G)")
            .css_classes(["flat", "numeric", "preview-value"])
            .build();
        navigation.append(&button(
            "previous",
            "go-previous-symbolic",
            "Previous Page (Page Up)",
        ));
        navigation.append(&jump);
        navigation.append(&button("next", "go-next-symbolic", "Next Page (Page Down)"));
        let separator = gtk::Separator::new(gtk::Orientation::Vertical);
        separator.set_margin_start(8);
        separator.set_margin_end(8);
        separator.set_margin_top(6);
        separator.set_margin_bottom(6);
        navigation.append(&separator);
        controls.append(&navigation);
        controls.append(&button("out", "zoom-out-symbolic", "Zoom Out (−)"));
        let zoom = gtk::Button::builder()
            .action_name("win.actual")
            .tooltip_text("Actual Size (Ctrl+1)")
            .css_classes(["flat", "numeric", "preview-value"])
            .build();
        controls.append(&zoom);
        controls.append(&button("in", "zoom-in-symbolic", "Zoom In (+)"));
        let fit = button("fit", "zoom-fit-best-symbolic", "Fit to Window (Ctrl+0)");
        narrow.add_setter(&fit, "visible", Some(&false.to_value()));
        controls.append(&fit);
        let footer = a5os_appearance::motion::crossfade();
        let hint = gtk::Label::builder()
            .css_classes(["a5os-toolbar"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        footer.add_named(&controls, Some("controls"));
        footer.add_named(&hint, Some("selection"));
        toolbar.add_bottom_bar(&footer);
        window.set_content(Some(&toolbar));
        window.add_breakpoint(narrow);
        let viewer = Rc::new(Self {
            window: window.downgrade(),
            title,
            overlay,
            body,
            empty,
            files,
            tools,
            copy,
            cancel,
            canvas,
            footer,
            hint,
            navigation,
            page,
            zoom,
            spinner,
            state: RefCell::default(),
        });
        viewer.setup(app, &window);
        viewer.input(&window);
        viewer.refresh();
        window.present();
        if let Some(file) = file {
            viewer.load(file, 1, None);
        }
    }

    fn setup(self: &Rc<Self>, app: &adw::Application, window: &adw::ApplicationWindow) {
        for (name, keys) in [
            ("open", &["<Ctrl>o"][..]),
            ("close", &["<Ctrl>w"]),
            ("rotate", &["<Ctrl>r"]),
            ("out", &["minus", "<Ctrl>minus"]),
            ("in", &["plus", "equal", "<Ctrl>equal", "<Ctrl>plus"]),
            ("actual", &["<Ctrl>1"]),
            ("fit", &["<Ctrl>0"]),
            ("jump", &["<Ctrl>g"]),
            ("previous", &["Page_Up", "Left"]),
            ("next", &["Page_Down", "Right"]),
            ("export", &["<Ctrl><Shift>s"]),
            ("undo", &["<Ctrl>z"]),
            ("mark", &["m"]),
            ("crop", &["c"]),
            ("copy", &["<Ctrl>c"]),
            ("resize", &["<Ctrl>e"]),
            ("ocr", &["<Ctrl>t"]),
            ("cancel", &["Escape"]),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let viewer = self.clone();
            action.connect_activate(move |_, _| viewer.action(name));
            window.add_action(&action);
            app.set_accels_for_action(&format!("win.{name}"), keys);
        }
        let weak = Rc::downgrade(self);
        self.canvas.set_draw_func(move |_, cr, _, _| {
            if let Some(viewer) = weak.upgrade() {
                viewer.draw(cr);
            }
        });
        let weak = Rc::downgrade(self);
        self.canvas.connect_resize(move |_, _, _| {
            // Updating the footer during allocation invalidates the toolbar's layout.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(viewer) = weak.upgrade() {
                    viewer.update_zoom();
                }
            });
        });
    }

    fn layout(&self, state: &State) -> Layout {
        let image = state.image.as_ref().unwrap();
        state.view.layout(
            (self.canvas.width(), self.canvas.height()),
            (image.width, image.height),
        )
    }

    fn draw(&self, cr: &cairo::Context) {
        let state = self.state.borrow();
        let Some(surface) = &state.surface else {
            return;
        };
        let layout = self.layout(&state);
        cr.translate(layout.x, layout.y);
        cr.scale(layout.scale, layout.scale);
        let _ = cr.set_source_surface(surface, 0., 0.);
        let _ = cr.paint();
        if let Some(r) = state.selection {
            cr.rectangle(r.x as f64, r.y as f64, r.width as f64, r.height as f64);
            let (red, green, blue) = if state.tool == Tool::Mark {
                // Match the stroke that will be written into the image.
                (0.9, 0.24, 0.21)
            } else {
                let c = self.canvas.color();
                (c.red().into(), c.green().into(), c.blue().into())
            };
            cr.set_source_rgba(red, green, blue, 0.15);
            let _ = cr.fill_preserve();
            // Preserve a contrasting edge over arbitrary document colors.
            let outline = if 0.21 * red + 0.72 * green + 0.07 * blue > 0.5 {
                0.
            } else {
                1.
            };
            cr.set_source_rgb(outline, outline, outline);
            cr.set_line_width(4. / layout.scale);
            let _ = cr.stroke_preserve();
            cr.set_source_rgb(red, green, blue);
            cr.set_line_width(2. / layout.scale);
            let _ = cr.stroke();
        }
    }

    fn update_zoom(&self) {
        let state = self.state.borrow();
        if state.image.is_some() {
            let layout = self.layout(&state);
            self.zoom.set_label(&format!("{:.0}%", layout.scale * 100.));
            self.canvas
                .set_cursor_from_name(Some(if state.tool != Tool::Pan {
                    "crosshair"
                } else if layout.can_pan() {
                    "grab"
                } else {
                    "default"
                }));
        }
    }

    fn refresh(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = self.state.borrow();
        let loaded = state.image.is_some();
        self.spinner.set_visible(state.busy);
        self.spinner.set_spinning(state.busy);
        self.files.set_visible(loaded);
        self.tools.set_visible(loaded);
        self.copy.set_visible(state.tool == Tool::Pan);
        self.cancel.set_visible(state.tool != Tool::Pan);
        self.footer.set_visible(loaded);
        self.footer
            .set_visible_child_name(if state.tool == Tool::Pan {
                "controls"
            } else {
                "selection"
            });
        self.navigation.set_visible(state.pages.unwrap_or(1) > 1);
        if let Some(count) = state.pages {
            self.page.set_label(&format!("{} of {count}", state.page));
        }
        if let Some(image) = &state.image {
            let name = state.path.file_name().unwrap_or_default().to_string_lossy();
            self.title.set_title(&name);
            let prefix = if state.dirty { "Edited · " } else { "" };
            let dimensions = format!("{prefix}{} × {} px", image.width, image.height);
            self.title.set_subtitle(&dimensions);
            let verb = match state.tool {
                Tool::Copy => "copy",
                Tool::Crop => "crop",
                Tool::Mark => "mark",
                Tool::Pan => "",
            };
            let help = if state.tool == Tool::Pan {
                "Use Ctrl and the arrow keys to pan when zoomed.".to_owned()
            } else {
                let help = format!("Drag or use arrows · Shift to resize · Enter to {verb}");
                self.hint.set_label(&help);
                help
            };
            self.canvas.update_property(&[
                gtk::accessible::Property::Label(&format!("{name}, {dimensions}")),
                gtk::accessible::Property::Description(&help),
            ]);
            window.set_title(Some(&format!("{name} — Preview")));
        }
        for name in window.list_actions() {
            let Some(action) = window
                .lookup_action(&name)
                .and_downcast::<gio::SimpleAction>()
            else {
                continue;
            };
            action.set_enabled(match name.as_str() {
                "open" => !state.busy,
                "close" => true,
                "cancel" => !state.busy && state.tool != Tool::Pan,
                "in" | "out" | "fit" | "actual" => loaded,
                "jump" => !state.busy && state.pages.unwrap_or(1) > 1,
                "previous" => !state.busy && state.page > 1,
                "next" => !state.busy && state.page < state.pages.unwrap_or(1),
                "undo" => !state.busy && state.undo.is_some(),
                _ => loaded && !state.busy,
            });
        }
        self.update_zoom();
        self.canvas.queue_draw();
    }

    fn work<T: Send + 'static>(
        self: &Rc<Self>,
        task: impl FnOnce() -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&Self, T) + 'static,
    ) {
        self.state.borrow_mut().busy = true;
        self.refresh();
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(task)
                .await
                .unwrap_or_else(|_| Err("The operation failed.".into()));
            viewer.state.borrow_mut().busy = false;
            match result {
                Ok(value) => done(&viewer, value),
                Err(message) => viewer.error(&message),
            }
            viewer.refresh();
        });
    }

    fn error(&self, message: &str) {
        if self.state.borrow().image.is_none() {
            self.empty.set_child(Some(&prompt(
                "dialog-warning-symbolic",
                "Cannot Open File",
                message,
            )));
        } else {
            let detail = gtk::Label::builder()
                .label(message)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build();
            self.overlay
                .add_toast(adw::Toast::builder().custom_title(&detail).build());
        }
    }

    fn load(self: &Rc<Self>, file: &gio::File, page: u32, known_pages: Option<u32>) {
        let Some(path) = file.path() else {
            return self.error("Choose a local file or a mounted location.");
        };
        self.work(
            move || document::load(&path, page, known_pages).map(|result| (path, result)),
            move |viewer, (path, (frame, pages))| {
                let view = viewer
                    .state
                    .borrow()
                    .view
                    .next_page(frame.image.height, viewer.canvas.height());
                *viewer.state.borrow_mut() = State {
                    path,
                    page,
                    pages,
                    ..Default::default()
                };
                viewer.display(frame, view);
            },
        );
    }

    fn go_to_page(self: &Rc<Self>, page: u32) {
        let state = self.state.borrow();
        if state.busy || state.page == page || !(1..=state.pages.unwrap_or(0)).contains(&page) {
            return;
        }
        if state.dirty {
            self.confirm_discard(Some(page));
        } else {
            drop(state);
            self.load_page(page);
        }
    }

    fn load_page(self: &Rc<Self>, page: u32) {
        let state = self.state.borrow();
        let file = gio::File::for_path(&state.path);
        let pages = state.pages;
        drop(state);
        self.load(&file, page, pages);
    }

    fn display(&self, frame: Frame, view: View) {
        let mut state = self.state.borrow_mut();
        state.image = Some(frame.image);
        state.surface = Some(frame.surface.into_inner());
        state.view = view;
        state.tool = Tool::Pan;
        state.selection = None;
        drop(state);
        self.body.set_visible_child(&self.canvas);
        self.canvas.grab_focus();
    }

    fn edit(self: &Rc<Self>, edit: Edit) {
        let image = self.state.borrow().image.clone().unwrap();
        let modifies = !matches!(edit, Edit::Rotate);
        self.work(
            move || image.edit(edit),
            move |viewer, frame| {
                let mut state = viewer.state.borrow_mut();
                state.undo = Some((state.image.take().unwrap(), state.dirty));
                state.dirty |= modifies;
                drop(state);
                viewer.display(frame, View::default());
            },
        );
    }

    fn copy_area(self: &Rc<Self>, area: Rect) {
        let image = self.state.borrow().image.clone().unwrap();
        self.work(
            move || image.region(area),
            |viewer, selection| {
                let Some(window) = viewer.window.upgrade() else {
                    return;
                };
                let content = gdk::ContentProvider::for_value(&selection.texture().to_value());
                if window.clipboard().set_content(Some(&content)).is_err() {
                    viewer.error("Could not copy the selection.");
                    return;
                }
                viewer.overlay.add_toast(adw::Toast::new(&format!(
                    "Copied {} × {} pixels",
                    selection.width, selection.height
                )));
            },
        );
    }

    fn zoom_by(&self, factor: f64, anchor: Option<(f64, f64)>) {
        let mut state = self.state.borrow_mut();
        if state.image.is_none() {
            return;
        }
        state.view = self.layout(&state).zoom_by(factor, anchor);
        drop(state);
        self.update_zoom();
        self.canvas.queue_draw();
    }

    fn action(self: &Rc<Self>, name: &str) {
        match name {
            "open" | "export" => self.choose_file(name == "export"),
            "ocr" => {
                let image = self.state.borrow().image.clone().unwrap();
                self.work(move || image.recognize(), Self::show_text);
            }
            "resize" => self.resize(),
            "copy" | "mark" | "crop" | "cancel" => {
                let mut state = self.state.borrow_mut();
                state.tool = match name {
                    "copy" => Tool::Copy,
                    "crop" => Tool::Crop,
                    "mark" => Tool::Mark,
                    _ => Tool::Pan,
                };
                state.selection = None;
                drop(state);
                self.refresh();
                self.canvas.grab_focus();
            }
            "undo" => {
                let (image, dirty) = self.state.borrow_mut().undo.take().unwrap();
                self.work(
                    move || document::frame(image.pixbuf()),
                    move |viewer, frame| {
                        viewer.state.borrow_mut().dirty = dirty;
                        viewer.display(frame, View::default());
                    },
                );
            }
            "close" => self.window.upgrade().unwrap().close(),
            "rotate" => self.edit(Edit::Rotate),
            "jump" => self.jump(),
            "previous" | "next" => {
                let current = self.state.borrow().page;
                self.go_to_page(if name == "next" {
                    current + 1
                } else {
                    current - 1
                });
            }
            "in" => self.zoom_by(1.25, None),
            "out" => self.zoom_by(0.8, None),
            "fit" | "actual" => {
                self.state.borrow_mut().view = View {
                    zoom: (name == "actual").then_some(1.),
                    ..Default::default()
                };
                self.update_zoom();
                self.canvas.queue_draw();
            }
            _ => {}
        }
    }
}

//! A standalone, keyboard-first window. Browsing changes only the preview.
use super::artwork::Artwork;
use super::controls;
use super::coverflow::Carousel;
use super::live::{self, Catalog, Live, Look};
use super::*;
use crate::widgets::error;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

// Let the strip get most of the way to its destination before starting
// a full-size decode. Live previews never wait for a photo.
const PREVIEW_DELAY: Duration = Duration::from_millis(140);

pub(crate) fn run() -> glib::ExitCode {
    let prepare = std::env::args_os()
        .nth(2)
        .is_some_and(|arg| arg == "--prepare");
    // A pre-upgrade service execs this binary with its old environment.
    // Drop that unit's renderer overrides before GTK opens the display.
    if !prepare
        && std::env::var("GSK_RENDERER").as_deref() == Ok("cairo")
        && std::env::var("GDK_DISABLE").as_deref() == Ok("gl,vulkan")
        && std::env::var("MALLOC_TRIM_THRESHOLD_").as_deref() == Ok("67108864")
        && let Ok(program) = std::env::current_exe()
    {
        use std::os::unix::process::CommandExt;
        let error = std::process::Command::new(program)
            .arg("wallpaper")
            .env_remove("GDK_DISABLE")
            .env("GSK_RENDERER", "gl")
            .exec();
        glib::g_warning!(
            "a5os-settings",
            "Cannot refresh the picker renderer: {error}"
        );
    }
    // A login preparation must never activate a window. Only this instance
    // stays registered after the last window closes. Without it, the same
    // command starts a normal single-use GTK application.
    let cache = Rc::new(Artwork::default());
    let app = adw::Application::builder()
        .flags(if prepare {
            gio::ApplicationFlags::IS_SERVICE
        } else {
            gio::ApplicationFlags::default()
        })
        .application_id("org.a5os.Wallpaper")
        .build();
    let _hold = prepare.then(|| app.hold());
    if prepare {
        let artwork = cache.clone();
        app.connect_window_removed(move |_, _| artwork.release_when_idle());
    }
    let initial = cache.clone();
    app.connect_startup(move |_| {
        a5os_appearance::init();
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("picker.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        if prepare {
            initial.prepare();
        }
    });
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window().filter(|w| w.is_visible()) {
            window.present();
        } else if app.windows().is_empty() {
            if prepare && let Some(program) = replaced(&std::env::current_exe()) {
                restart(&program);
            }
            // A second activation can arrive while the first window prepares.
            open(app, cache.clone());
        }
    });
    app.run_with_args(&["a5os-settings"])
}

// The kernel marks the path of a running program whose file an update replaced.
fn replaced(program: &std::io::Result<PathBuf>) -> Option<PathBuf> {
    let path = program.as_ref().ok()?.to_str()?;
    let path = PathBuf::from(path.strip_suffix(" (deleted)")?);
    path.is_file().then_some(path)
}

// The waiting picker would show the pictures and options of the old version
// until the next login. Hand this request to the new program instead.
fn restart(program: &Path) {
    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new(program).arg("wallpaper").exec();
    glib::g_warning!("a5os-settings", "Cannot start the updated picker: {error}");
}

pub(super) struct Item {
    title: String,
    uri: String,
    pub(super) texture: RefCell<Option<gdk::Texture>>,
    pub(super) loaded: Cell<bool>,
    native_wide: Cell<bool>,
}

impl Item {
    fn new(title: String, uri: String) -> Self {
        Self {
            title,
            uri,
            texture: RefCell::default(),
            loaded: Cell::new(false),
            native_wide: Cell::new(false),
        }
    }

    fn set_texture(&self, image: Option<&gdk::Texture>) {
        self.texture.replace(image.cloned());
        self.loaded.set(true);
    }
}

/// The live wallpaper, when the desktop package has one.
pub(super) struct Motion {
    pub(super) catalog: Rc<Catalog>,
    pub(super) prefs: gio::Settings,
    view: Live,
    sides: [Live; 4],
}

impl Motion {
    fn new() -> Option<Self> {
        let prefs = live::settings()?;
        let catalog = Rc::new(Catalog::load()?);
        prefs.delay();
        let view = Live::new(catalog.clone());
        Some(Self {
            sides: std::array::from_fn(|_| Live::new(catalog.clone())),
            catalog,
            prefs,
            view,
        })
    }
}

pub(super) struct Picker {
    pub(super) motion: Option<Motion>,
    bar: RefCell<Option<(gtk::Widget, gtk::DrawingArea)>>,
    cache: Rc<Artwork>,
    draft: gio::Settings,
    pub(super) items: RefCell<Vec<Item>>,
    pub(super) visible: RefCell<Vec<usize>>,
    index: Cell<Option<usize>>,
    flow: Carousel,
    background: RefCell<Option<String>>,
    decoding: Cell<bool>,
    preview_timer: RefCell<Option<glib::SourceId>>,
    search: gtk::Entry,
    preview: gtk::Picture,
    status: gtk::Label,
    covers: gtk::Overlay,
    keep: gtk::Button,
    target: gtk::DropDown,
    wide: Cell<bool>,
    pub(super) choosing: Cell<bool>,
    opening: Cell<bool>,
    loading: Cell<bool>,
    reload: Cell<bool>,
}

impl Picker {
    fn new(dark: bool, wide: bool, cache: Rc<Artwork>) -> Rc<Self> {
        let draft = gio::Settings::new(SCHEMA);
        draft.delay();
        let current = draft.string(if dark { DARK } else { LIGHT });
        let motion = Motion::new();
        let selected = motion
            .as_ref()
            .and_then(|motion| motion.catalog.selected(&motion.prefs))
            .map(|index| PICTURES + index)
            .or_else(|| builtin(&current).map(|(i, dusk)| i * 2 + usize::from(dusk)));
        let picker = Rc::new(Picker {
            motion,
            bar: RefCell::default(),
            cache,
            draft,
            flow: glib::Object::new(),
            visible: RefCell::default(),
            index: Cell::new(selected.or(Some(usize::from(dark)))),
            background: RefCell::default(),
            decoding: Cell::new(false),
            preview_timer: RefCell::default(),
            items: RefCell::default(),
            preview: gtk::Picture::new(),
            status: gtk::Label::builder()
                .can_target(false)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .css_classes(["caption"])
                .build(),
            covers: gtk::Overlay::builder().css_classes(["shade"]).build(),
            search: gtk::Entry::builder()
                .placeholder_text("Search…")
                .primary_icon_name("system-search-symbolic")
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Start)
                .margin_top(40)
                .opacity(0.)
                .can_target(false)
                .css_classes(["query"])
                .build(),
            target: gtk::DropDown::from_strings(&["Light style", "Dark style", "Day & dusk pair"]),
            keep: gtk::Button::builder()
                .label("Keep")
                .sensitive(false)
                .css_classes(["suggested-action", "a5os-primary"])
                .build(),
            wide: Cell::new(wide),
            choosing: Cell::new(false),
            opening: Cell::new(true),
            loading: Cell::new(false),
            reload: Cell::new(false),
        });
        picker.search.update_property(&[
            gtk::accessible::Property::Label("Search wallpapers"),
            gtk::accessible::Property::Description("Use the arrow keys to browse. Enter keeps the wallpaper. F10 opens options. Escape cancels."),
        ]);
        picker
            .target
            .update_property(&[gtk::accessible::Property::Label("Apply wallpaper to")]);
        picker.target.set_selected(u32::from(dark));
        picker.target.set_tooltip_text(Some(
            "Apply to one style or use the scene’s day and dusk pictures together",
        ));
        for scene in SCENES {
            for (dusk, label) in [(false, "Day"), (true, "Dusk")] {
                picker.items.borrow_mut().push(Item::new(
                    format!("{} {label}", scene.name),
                    uri(scene.path(dusk)),
                ));
            }
        }
        if let Some(motion) = &picker.motion {
            for (index, background) in motion.catalog.backgrounds.iter().enumerate() {
                let still = motion.catalog.still(index);
                picker.items.borrow_mut().push(Item::new(
                    format!("{} Live", background.title),
                    gio::File::for_path(still).uri().to_string(),
                ));
            }
            let bar = controls::bar(&picker, motion);
            bar.0.set_visible(false);
            picker.covers.add_overlay(&bar.0);
            picker.bar.replace(Some(bar));
            for side in &motion.sides {
                side.set_parent(&picker.flow);
            }
            motion.view.card().connect_invalidate_contents(glib::clone!(
                #[weak(rename_to = flow)]
                picker.flow,
                move |_| flow.queue_draw()
            ));
        }
        picker.visible.replace((0..picker.built_in()).collect());
        picker.flow.attach(&picker);
        picker
    }

    pub(super) fn selected(&self) -> Option<usize> {
        self.index.get()
    }

    /// Pictures and live backgrounds come first. A personal file follows them.
    fn built_in(&self) -> usize {
        PICTURES
            + self
                .motion
                .as_ref()
                .map_or(0, |motion| motion.catalog.backgrounds.len())
    }

    /// Position in the live catalog, for the item of a live background.
    pub(super) fn animated(&self, item: usize) -> Option<usize> {
        (PICTURES..self.built_in())
            .contains(&item)
            .then(|| item - PICTURES)
    }

    pub(super) fn moving(&self, item: usize) -> Option<gdk::Paintable> {
        let motion = self.motion.as_ref()?;
        let card = motion.view.card();
        (self.selected() == Some(item) && self.animated(item).is_some() && card.widget().is_some())
            .then(|| card.clone().upcast())
    }

    pub(super) fn window(&self) -> Option<gtk::Window> {
        self.flow.root().and_downcast()
    }

    pub(super) fn side(&self, item: usize) -> Option<&Live> {
        let index = self.animated(item)?;
        self.motion
            .as_ref()?
            .sides
            .iter()
            .find(|view| view.scene() == Some(index))
    }

    pub(super) fn look(&self) -> Option<Look> {
        self.look_for(self.animated(self.selected()?)?)
    }

    fn look_for(&self, index: usize) -> Option<Look> {
        let motion = self.motion.as_ref()?;
        Some(Look {
            colors: motion.catalog.colors(&motion.prefs, index),
            speed: motion.prefs.double("speed"),
            mark: motion
                .prefs
                .boolean("show-mark")
                .then(|| motion.prefs.double("mark-size")),
        })
    }

    /// The center shares the full-screen frame. Only the two neighbors on
    /// either side need their own small render targets.
    pub(super) fn play(&self) {
        let Some(motion) = &self.motion else { return };
        let index = self.selected().and_then(|item| self.animated(item));
        motion.view.show_scene(index.zip(self.look()));
        let mut neighbors = self.flow.neighbors(self).into_iter();
        for side in &motion.sides {
            let neighbor = neighbors.next().and_then(|item| self.animated(item));
            side.show_scene(neighbor.and_then(|i| self.look_for(i).map(|look| (i, look))));
        }
        if let Some((bar, original)) = self.bar.borrow().as_ref() {
            original.queue_draw();
            bar.set_visible(index.is_some());
        }
    }

    fn cancel_preview(&self) {
        // An in-flight decode may finish after another selection or Escape.
        self.background.take();
        if let Some(timer) = self.preview_timer.take() {
            timer.remove();
        }
    }

    fn schedule_preview(self: &Rc<Self>, path: Option<String>) {
        self.cancel_preview();
        let Some(path) = path.filter(|_| self.preview.root().is_some()) else {
            return;
        };
        if self.opening.get() {
            self.load_preview(path);
            return;
        }
        let timer = glib::timeout_add_local_once(
            PREVIEW_DELAY,
            glib::clone!(
                #[weak(rename_to = picker)]
                self,
                move || {
                    picker.preview_timer.take();
                    picker.load_preview(path);
                }
            ),
        );
        self.preview_timer.replace(Some(timer));
    }

    fn load_preview(self: &Rc<Self>, path: String) {
        self.background.replace(Some(path));
        if self.decoding.replace(true) {
            return;
        }
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                // A slow file can outlive the delay for the next selection.
                // Keep one worker and pick up only the latest settled request.
                while picker.preview.root().is_some() {
                    let Some(path) = picker.background.borrow().clone() else {
                        break;
                    };
                    let full = if builtin(&path).is_some() {
                        picker.cache.native(&path, picker.opening.get()).await
                    } else {
                        decode(&gio::File::for_uri(&path), 3840, 2160).await
                    };
                    if picker.background.borrow().as_ref() == Some(&path) {
                        if let Some(texture) = full {
                            picker.preview.set_paintable(Some(&texture));
                        }
                        break;
                    }
                }
                picker.decoding.set(false);
                picker.reveal();
            }
        ));
    }

    fn show_selection(self: &Rc<Self>) {
        let animated = self.selected().and_then(|item| self.animated(item));
        let items = self.items.borrow();
        let selected = self.selected().and_then(|i| items.get(i));
        let image = selected.and_then(|item| item.texture.borrow().clone());
        let title = match selected {
            None => "No matching wallpapers",
            Some(item) if item.loaded.get() && image.is_none() => "Preview unavailable",
            Some(item) => &item.title,
        };
        if self.status.label() != title {
            self.status.set_label(title);
            self.flow
                .update_property(&[gtk::accessible::Property::Label(title)]);
            self.status
                .announce(title, gtk::AccessibleAnnouncementPriority::Medium);
        }
        self.flow.queue_draw();
        self.preview.set_alternative_text(Some(title));
        // Immediately paint the cached preview. Decode only one native
        // full-screen texture at a time, coalescing rapid arrow presses.
        let path = selected.filter(|_| image.is_some()).map(|item| {
            if item.native_wide.get() {
                item.uri.replace(ROOT, WIDE)
            } else {
                item.uri.clone()
            }
        });
        if animated.is_some() {
            self.cancel_preview();
            self.preview.set_paintable(image.as_ref());
        } else if self.preview_timer.borrow().is_some() || *self.background.borrow() != path {
            self.preview.set_paintable(image.as_ref());
            self.schedule_preview(path);
        }
        self.play();
        let pair = self.target.selected() == 2;
        self.target.set_sensitive(animated.is_none());
        let allowed = match self.target.selected() {
            _ if animated.is_some() => self.motion.as_ref().is_some_and(|motion| {
                motion.prefs.is_writable("enabled") && motion.prefs.is_writable("scene")
            }),
            0 => self.draft.is_writable(LIGHT),
            1 => self.draft.is_writable(DARK),
            _ => self.draft.is_writable(LIGHT) && self.draft.is_writable(DARK),
        };
        let ready = !pair
            || animated.is_some()
            || self
                .selected()
                .is_some_and(|i| i < PICTURES && items[i ^ 1].texture.borrow().is_some());
        self.keep.set_sensitive(allowed && ready && image.is_some());
        self.keep.set_tooltip_text(if !allowed {
            Some("This wallpaper is managed by your administrator")
        } else if pair && !ready {
            Some("Choose a built-in scene with both pictures available")
        } else {
            Some("Keep wallpaper (Enter)")
        });
    }

    // A fullscreen Wayland surface can have a black backing even when its
    // contents are transparent. Let Shell animate a single complete frame.
    fn reveal(&self) {
        if self.opening.get()
            && !self.loading.get()
            && !self.decoding.get()
            && self.items.borrow().iter().all(|item| item.loaded.get())
            && let Some(window) = self.flow.root().and_downcast::<gtk::Window>()
        {
            self.opening.set(false);
            window.present();
            self.search.grab_focus();
        }
    }

    fn filter(self: &Rc<Self>) {
        let query = self.search.text().to_lowercase();
        self.search.set_can_target(!query.is_empty());
        self.search
            .set_opacity(if query.is_empty() { 0. } else { 1. });
        let matches: Vec<_> = self
            .items
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let name = item.title.to_lowercase();
                query
                    .split_whitespace()
                    .all(|word| name.contains(word))
                    .then_some(i)
            })
            .collect();
        if self.selected().is_none_or(|i| !matches.contains(&i)) {
            self.index.set(matches.first().copied());
        }
        self.visible.replace(matches);
        self.flow.slide(0);
        self.show_selection();
    }

    fn step(self: &Rc<Self>, delta: i32) {
        let Some(index) = self.selected() else { return };
        let visible = self.visible.borrow();
        if visible.len() < 2 {
            return;
        }
        let Some(old) = visible.iter().position(|&i| i == index) else {
            return;
        };
        let next = (old as i32 + delta).rem_euclid(visible.len() as i32) as usize;
        self.index.set(Some(visible[next]));
        self.flow.slide(match visible.len() {
            2 => next as i32 - old as i32,
            // A filtered strip has no off-screen space to wrap through.
            3 | 4 => 0,
            _ => delta,
        });
        self.show_selection();
    }

    fn set_picture(&self, key: &str, item: &Item) -> Result<(), glib::BoolError> {
        // Normally Shell resolves the catalog URI on each monitor change.
        // Sessions upgraded in place may already use an explicit wide image.
        // Keep that convention for every scene until Shell takes over.
        let explicit = [LIGHT, DARK].into_iter().any(|key| {
            let current = self.draft.string(key);
            builtin(&current).is_some() && current.starts_with(&format!("file://{WIDE}/"))
        });
        let path = if explicit
            && self.wide.get()
            && self.draft.string(FIT) == "zoom"
            && item.native_wide.get()
        {
            item.uri.replace(ROOT, WIDE)
        } else {
            item.uri.clone()
        };
        if self.draft.string(key) == path {
            return Ok(());
        }
        self.draft.set_string(key, &path)
    }

    fn keep(&self) {
        if !self.keep.is_sensitive() {
            return;
        }
        let Some(i) = self.selected() else { return };
        if let Some(motion) = &self.motion
            && let Err(e) = self.keep_motion(motion, self.animated(i))
        {
            motion.prefs.revert();
            error(&self.flow, "Could not set wallpaper", &e.to_string());
            return;
        }
        let items = self.items.borrow();
        let target = self.target.selected();
        let result = if self.animated(i).is_some() {
            Ok(())
        } else if target == 2 {
            let day = i - i % 2;
            self.set_picture(LIGHT, &items[day])
                .and_then(|_| self.set_picture(DARK, &items[day + 1]))
        } else {
            self.set_picture(if target == 0 { LIGHT } else { DARK }, &items[i])
        };
        if let Err(e) = result {
            self.draft.revert();
            error(&self.flow, "Could not set wallpaper", &e.to_string());
            return;
        }
        self.draft.apply();
        // Preserve the full image for the next opening. Never promote the
        // small cover if Enter arrived before the native decode finished.
        if i < PICTURES
            && let Some(path) = self.background.borrow().as_ref()
            && let Some(image) = self.preview.paintable().and_downcast::<gdk::Texture>()
            && items[i].texture.borrow().as_ref() != Some(&image)
        {
            self.cache.remember(path, image);
        }
        if let Some(window) = self.flow.root().and_downcast::<gtk::Window>() {
            window.close();
        }
    }

    // The pictures of both styles stay chosen underneath a live wallpaper.
    // They return with the lock screen or as soon as someone picks a picture.
    fn keep_motion(&self, motion: &Motion, index: Option<usize>) -> Result<(), glib::BoolError> {
        if let Some(index) = index {
            motion
                .prefs
                .set_string("scene", &motion.catalog.backgrounds[index].id)?;
        } else {
            motion.prefs.revert();
        }
        if motion.prefs.boolean("enabled") != index.is_some() {
            motion.prefs.set_boolean("enabled", index.is_some())?;
        }
        motion.prefs.apply();
        Ok(())
    }
}

impl Picker {
    fn load_covers(self: &Rc<Self>) {
        let wide = self.wide.get() && self.draft.string(FIT) == "zoom";
        let stills = self.motion.as_ref().map_or_else(Vec::new, |motion| {
            (0..motion.catalog.backgrounds.len())
                .map(|index| motion.catalog.still(index))
                .collect()
        });
        let covers = self.cache.covers(wide, stills);
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let covers = covers.await;
                if picker.reload.replace(false) {
                    picker.load_covers();
                    return;
                }
                for (item, (image, native_wide)) in picker.items.borrow().iter().zip(covers) {
                    item.native_wide.set(native_wide);
                    item.set_texture(image.as_ref());
                }
                picker.loading.set(false);
                picker.show_selection();
                picker.reveal();
            }
        ));
    }

    fn set_placement(self: &Rc<Self>, reload: bool) {
        let mode = self.draft.string(FIT);
        self.preview.set_content_fit(match mode.as_str() {
            "zoom" => gtk::ContentFit::Cover,
            "scaled" => gtk::ContentFit::Contain,
            "stretched" => gtk::ContentFit::Fill,
            _ => gtk::ContentFit::ScaleDown,
        });
        self.preview
            .set_opacity(if mode == "none" { 0. } else { 1. });
        if reload || self.wide.get() {
            if self.loading.replace(true) {
                self.reload.set(true);
                return;
            }
            self.load_covers();
        }
    }

    fn add_file(self: &Rc<Self>, file: &gio::File, texture: Option<&gdk::Texture>) {
        let name = file
            .basename()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let item = Item::new(name, file.uri().to_string());
        if texture.is_some() {
            item.set_texture(texture);
        }
        let index = self.built_in();
        self.items.borrow_mut().truncate(index);
        self.items.borrow_mut().push(item);
        self.index.set(Some(index));
        self.search.set_text("");
        self.filter();
        self.search.grab_focus();
    }

    async fn choose_file(self: &Rc<Self>, window: &adw::ApplicationWindow) {
        let filter = gtk::FileFilter::new();
        for mime in ["image/jpeg", "image/png", "image/webp"] {
            filter.add_mime_type(mime)
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Choose Wallpaper")
            .filters(&filters)
            .build();
        match chooser.open_future(Some(window)).await {
            Ok(file) => {
                if let Some(texture) = decode(&file, 1440, 900).await {
                    self.add_file(&file, Some(&texture));
                } else {
                    error(
                        window,
                        "Cannot preview this picture",
                        "Choose a local JPEG, PNG or WebP under 64 MiB and 64 megapixels.",
                    );
                }
            }
            Err(err)
                if !err.matches(gtk::DialogError::Dismissed)
                    && !err.matches(gtk::DialogError::Cancelled) =>
            {
                error(window, "Could not open file chooser", &err.to_string())
            }
            _ => (),
        }
    }
}

fn placement(draft: &gio::Settings) -> gtk::DropDown {
    // Preserve a placement chosen elsewhere, including spanned backgrounds.
    let original = draft.string(FIT);
    let mut labels = vec!["Crop", "Fit"];
    if !matches!(original.as_str(), "zoom" | "scaled") {
        labels.push(match original.as_str() {
            "none" => "None",
            "centered" => "Center",
            "wallpaper" => "Tile",
            "stretched" => "Stretch",
            "spanned" => "Span",
            _ => "Custom",
        });
    }
    let fit = gtk::DropDown::from_strings(&labels);
    fit.update_property(&[gtk::accessible::Property::Label("Wallpaper placement")]);
    fit.set_tooltip_text(Some("Wallpaper placement for both styles"));
    draft
        .bind(FIT, &fit, "selected")
        .mapping(|v, _| {
            Some(
                match v.str()? {
                    "zoom" => 0u32,
                    "scaled" => 1,
                    _ => 2,
                }
                .to_value(),
            )
        })
        .set_mapping(move |v, _| {
            Some(
                match v.get::<u32>().ok()? {
                    0 => "zoom",
                    1 => "scaled",
                    2 => original.as_str(),
                    _ => return None,
                }
                .to_variant(),
            )
        })
        .build();
    fit
}

// Keep secondary actions off the launcher surface. F10 or a secondary
// click opens the same controls for mouse and keyboard users.
fn options(picker: &Rc<Picker>, file: &gtk::Button) -> gtk::Popover {
    let fit = placement(&picker.draft);
    fit.connect_selected_notify(glib::clone!(
        #[weak]
        picker,
        move |_| picker.set_placement(false)
    ));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.append(file);
    body.append(&picker.target);
    body.append(&fit);
    body.append(&picker.keep);
    gtk::Popover::builder()
        .child(&body)
        .css_classes(["a5os-popover"])
        .has_arrow(false)
        .position(gtk::PositionType::Bottom)
        .build()
}

fn open(app: &adw::Application, cache: Rc<Artwork>) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Wallpaper")
        .decorated(false)
        .fullscreened(true)
        .css_classes(["wallpaper-launcher"])
        .build();
    a5os_ui::style_window(&window);
    let dark = dark_style();
    let display = gtk::prelude::WidgetExt::display(&window);
    let picker = Picker::new(dark, ultrawide(&display), cache);
    let content = gtk::Overlay::new();
    content.add_overlay(&picker.preview);
    if let Some(motion) = &picker.motion {
        content.add_overlay(&motion.view);
    }
    picker.covers.set_child(Some(&picker.flow));
    picker.covers.add_overlay(&picker.status);
    picker.covers.connect_get_child_position(glib::clone!(
        #[weak]
        picker,
        #[upgrade_or]
        None,
        move |area, child| {
            (child == &picker.status).then(|| {
                Carousel::caption(
                    area.width(),
                    area.height(),
                    &picker.status,
                    picker.selected().is_some(),
                )
            })
        }
    ));
    content.add_overlay(&picker.covers);
    content.add_overlay(&picker.search);
    window.set_content(Some(&content));
    let file = gtk::Button::with_label("Open Picture…");
    file.set_tooltip_text(Some("Ctrl+O"));
    let menu = options(&picker, &file);
    menu.set_parent(&content);
    content.connect_destroy(glib::clone!(
        #[weak]
        menu,
        move |_| menu.unparent()
    ));
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    click.connect_pressed(glib::clone!(
        #[weak]
        menu,
        move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            menu.popup();
        }
    ));
    content.add_controller(click);
    menu.connect_closed(glib::clone!(
        #[weak]
        picker,
        move |_| {
            picker.search.grab_focus_without_selecting();
        }
    ));
    connect(&window, &picker, &menu, &file);
    picker.show_selection();
    window.connect_map(glib::clone!(
        #[weak]
        picker,
        move |window| {
            let Some(surface) = window.surface() else {
                return;
            };
            let update = glib::clone!(
                #[weak]
                picker,
                move |surface: &gdk::Surface| {
                    let display = surface.display();
                    let wide = ultrawide(&display);
                    if picker.wide.replace(wide) != wide {
                        picker.set_placement(true);
                    }
                }
            );
            update(&surface);
            let entered = update.clone();
            surface.connect_enter_monitor(move |surface, _| entered(surface));
            let changed = update.clone();
            surface.connect_layout(move |surface, _, _| changed(surface));
            let monitors = surface.display().monitors();
            // Mutter may change a mode in place without replacing its monitor.
            let mut watched = Vec::new();
            for monitor in monitors.iter::<gdk::Monitor>().flatten() {
                let refresh = update.clone();
                let id = monitor.connect_notify_local(
                    None,
                    glib::clone!(
                        #[weak]
                        surface,
                        move |_, property| {
                            if matches!(property.name(), "geometry" | "scale") {
                                refresh(&surface);
                            }
                        }
                    ),
                );
                watched.push((monitor, id));
            }
            let id = monitors.connect_items_changed(glib::clone!(
                #[weak]
                surface,
                move |_, _, _, _| update(&surface)
            ));
            let subscription = Cell::new(Some((monitors, id, watched)));
            window.connect_destroy(move |_| {
                if let Some((monitors, id, watched)) = subscription.take() {
                    monitors.disconnect(id);
                    for (monitor, id) in watched {
                        monitor.disconnect(id);
                    }
                }
            });
        }
    ));
    picker.set_placement(true);
    picker.load_current(dark);
    gtk::prelude::WidgetExt::realize(&window);
}

fn connect(
    window: &adw::ApplicationWindow,
    picker: &Rc<Picker>,
    menu: &gtk::Popover,
    file: &gtk::Button,
) {
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_PRIMARY)
        .build();
    click.connect_released(glib::clone!(
        #[weak]
        picker,
        #[weak]
        window,
        move |_, _, x, y| {
            let Some(id) = picker.flow.hit(&picker, x, y) else {
                window.close();
                return;
            };
            if picker.selected() == Some(id) {
                picker.keep();
                return;
            }
            let visible = picker.visible.borrow();
            if let Some(old) = visible.iter().position(|i| Some(*i) == picker.selected())
                && let Some(next) = visible.iter().position(|&i| i == id)
            {
                let count = visible.len() as i32;
                let mut delta = next as i32 - old as i32;
                if delta.abs() > count / 2 {
                    delta -= delta.signum() * count;
                }
                picker.step(delta);
            }
        }
    ));
    picker.flow.add_controller(click);
    let wheel = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
    );
    wheel.connect_scroll(glib::clone!(
        #[weak]
        picker,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, dx, dy| {
            if dx + dy != 0. {
                picker.step(if dx + dy > 0. { 1 } else { -1 });
            }
            glib::Propagation::Stop
        }
    ));
    picker.flow.add_controller(wheel);
    picker.target.connect_selected_notify(glib::clone!(
        #[weak]
        picker,
        move |_| picker.show_selection()
    ));
    picker.search.connect_changed(glib::clone!(
        #[weak]
        picker,
        move |_| picker.filter()
    ));
    picker.keep.connect_clicked(glib::clone!(
        #[weak]
        picker,
        move |_| picker.keep()
    ));
    let open_file = glib::clone!(
        #[weak]
        window,
        #[weak]
        picker,
        #[weak]
        menu,
        move || {
            if picker.choosing.replace(true) {
                return;
            }
            menu.popdown();
            glib::spawn_future_local(glib::clone!(
                #[weak]
                window,
                #[weak]
                picker,
                async move {
                    picker.choose_file(&window).await;
                    picker.choosing.set(false);
                    picker.search.grab_focus_without_selecting();
                }
            ));
        }
    );
    let choose = open_file.clone();
    file.connect_clicked(move |_| choose());
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        window,
        #[weak]
        picker,
        #[weak]
        menu,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, mods| {
            use gdk::Key;
            if window.visible_dialog().is_some() || menu.is_visible() || picker.choosing.get() {
                return glib::Propagation::Proceed;
            }
            // The options below the cards use the arrow keys themselves.
            let options = picker.bar.borrow();
            let focus = gtk::prelude::GtkWindowExt::focus(&window);
            if key != Key::Escape
                && let (Some(options), Some(focus)) = (options.as_ref().map(|(bar, _)| bar), focus)
                && focus.is_ancestor(options)
            {
                return glib::Propagation::Proceed;
            }
            match key {
                Key::Escape => window.close(),
                Key::space if picker.search.text().is_empty() && mods.is_empty() => {
                    picker.covers.set_opacity(0.);
                }
                Key::Return | Key::KP_Enter => {
                    if mods.contains(gdk::ModifierType::SHIFT_MASK)
                        && picker.selected().is_some_and(|i| i < PICTURES)
                    {
                        picker.target.set_selected(2);
                    }
                    picker.keep();
                }
                Key::o if mods.contains(gdk::ModifierType::CONTROL_MASK) => open_file(),
                Key::F10 | Key::Menu => {
                    menu.set_pointing_to(Some(&gdk::Rectangle::new(
                        window.width() / 2,
                        window.height() / 2,
                        1,
                        1,
                    )));
                    menu.popup();
                }
                Key::Left | Key::Up => picker.step(-1),
                Key::Right | Key::Down => picker.step(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }
    ));
    keys.connect_key_released(glib::clone!(
        #[weak]
        picker,
        move |_, key, _, _| {
            if key == gdk::Key::space {
                picker.covers.set_opacity(1.);
            }
        }
    ));
    window.add_controller(keys);
    window.connect_is_active_notify(glib::clone!(
        #[weak]
        picker,
        #[weak]
        menu,
        move |window| {
            if !window.is_active()
                && !picker.choosing.get()
                && !menu.is_visible()
                && window.visible_dialog().is_none()
            {
                // GTK also drops focus during destruction. Avoid closing the
                // same window recursively while the application removes it.
                glib::idle_add_local_once(glib::clone!(
                    #[weak]
                    window,
                    move || {
                        if window.is_mapped() && !window.is_active() {
                            window.close();
                        }
                    }
                ));
            }
        }
    ));
    window.connect_close_request(glib::clone!(
        #[strong]
        picker,
        move |_| {
            picker.cancel_preview();
            picker.draft.revert();
            if let Some(motion) = &picker.motion {
                motion.prefs.revert();
            }
            glib::Propagation::Proceed
        }
    ));
}

impl Picker {
    fn load_current(self: &Rc<Self>, dark: bool) {
        let current = self.draft.string(if dark { DARK } else { LIGHT });
        let chosen = self.selected();
        if builtin(&current).is_none() && !current.is_empty() {
            let file = gio::File::for_uri(&current);
            self.add_file(&file, None);
            if chosen.is_some_and(|item| self.animated(item).is_some()) {
                self.index.set(chosen);
                self.show_selection();
            }
            glib::spawn_future_local(glib::clone!(
                #[weak(rename_to = picker)]
                self,
                async move {
                    let image = decode(&file, 1440, 900).await;
                    if let Some(item) = picker
                        .items
                        .borrow()
                        .last()
                        .filter(|item| item.uri == current)
                    {
                        item.set_texture(image.as_ref());
                        picker.show_selection();
                        picker.reveal();
                    }
                }
            ));
        }
    }
}

#[cfg(test)]
pub(super) fn test_selection() {
    let prefs = gio::Settings::new(SCHEMA);
    let original = uri(SCENES[1].dusk).replace(ROOT, WIDE);
    prefs.set_string(DARK, &original).unwrap();
    prefs.set_string(LIGHT, "file:///light.png").unwrap();
    prefs.set_string(FIT, "spanned").unwrap();
    // The opening gate must wait for both the strip and its backdrop. A
    // failed cover is settled too, and a late decode cannot reopen a picker.
    let pending = Picker::new(true, true, Rc::default());
    let surface = gtk::Window::new();
    let content = gtk::Overlay::new();
    content.set_child(Some(&pending.flow));
    content.add_overlay(&pending.search);
    surface.set_child(Some(&content));
    pending.reveal();
    assert!(!surface.is_visible());
    for item in pending.items.borrow().iter() {
        item.set_texture(None);
    }
    pending.decoding.set(true);
    pending.reveal();
    assert!(!surface.is_visible());
    pending.decoding.set(false);
    pending.reveal();
    assert!(surface.is_visible());
    surface.set_visible(false);
    pending.reveal();
    assert!(!surface.is_visible());
    surface.destroy();

    let picker = Picker::new(true, true, Rc::default());
    let fit = placement(&picker.draft);
    assert_eq!(fit.selected(), 2);
    assert_eq!(picker.selected(), Some(3));
    picker.show_selection();
    assert!(!picker.keep.is_sensitive());
    let image: gdk::Texture = gdk::MemoryTexture::new(
        1,
        1,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_static(&[0; 3]),
        3,
    )
    .upcast();
    test_browsing(&image);
    for item in picker.items.borrow().iter() {
        item.set_texture(Some(&image));
    }
    fit.set_selected(0);
    for item in picker.items.borrow().iter().take(PICTURES) {
        item.native_wide.set(true);
        picker.set_picture(DARK, item).unwrap();
        assert_eq!(picker.draft.string(DARK), item.uri.replace(ROOT, WIDE));
    }
    picker.set_picture(DARK, &picker.items.borrow()[3]).unwrap();
    assert_eq!(picker.draft.string(DARK), original);
    picker.draft.revert();
    picker.search.set_text("dusk");
    picker.filter();
    for scene in 2..SCENES.len() + 2 {
        picker.step(1);
        assert_eq!(picker.selected(), Some(scene % SCENES.len() * 2 + 1));
    }
    picker.search.set_text("missing");
    picker.filter();
    assert_eq!(picker.selected(), None);
    assert!(!picker.keep.is_sensitive());
    picker.search.set_text("");
    picker.filter();
    picker.step(-1);
    assert_eq!(picker.selected(), Some(picker.built_in() - 1));
    picker.search.set_text("beacon dusk");
    picker.filter();
    assert_eq!(picker.selected(), Some(5));
    picker.search.set_text("");
    picker.filter();
    fit.set_selected(0);
    picker.draft.revert();
    assert_eq!(fit.selected(), 2);
    assert_eq!(prefs.string(FIT), "spanned");
    assert_eq!(prefs.string(DARK), original);
    picker.show_selection();
    picker.keep();
    assert_eq!(prefs.string(DARK), uri(SCENES[2].dusk));
    assert_eq!(prefs.string(LIGHT), "file:///light.png");

    picker.target.set_selected(2);
    fit.set_selected(1);
    for (i, scene) in SCENES.iter().enumerate() {
        picker.index.set(Some(i * 2));
        picker.show_selection();
        picker.keep();
        assert_eq!(prefs.string(LIGHT), uri(scene.day));
        assert_eq!(prefs.string(DARK), uri(scene.dusk));
    }
    assert_eq!(prefs.string(FIT), "scaled");
    picker.add_file(&gio::File::for_path("/tmp/sample.png"), Some(&image));
    assert!(!picker.keep.is_sensitive());
    picker.target.set_selected(0);
    picker.show_selection();
    picker.keep();
    assert_eq!(prefs.string(LIGHT), "file:///tmp/sample.png");
    let dusk = uri(SCENES[SCENES.len() - 1].dusk);
    assert_eq!(prefs.string(DARK), dusk);

    test_motion(&image, &prefs, &dusk);
}

#[cfg(test)]
fn test_browsing(cover: &gdk::Texture) {
    let picker = Picker::new(true, false, Rc::default());
    let window = gtk::Window::builder().child(&picker.preview).build();
    picker.opening.set(false);
    for item in picker.items.borrow().iter() {
        item.set_texture(Some(cover));
    }

    // Arrow repeats update the picture and Keep immediately, without
    // starting any full-size loads, even when animations are disabled.
    for _ in 0..6 {
        picker.step(1);
        assert!(picker.keep.is_sensitive());
        assert_eq!(
            picker
                .preview
                .paintable()
                .and_downcast::<gdk::Texture>()
                .as_ref(),
            Some(cover)
        );
        assert!(picker.preview_timer.borrow().is_some());
        assert!(!picker.decoding.get());
        assert!(picker.background.borrow().is_none());
    }
    picker.search.set_text("no results");
    picker.filter();
    assert!(picker.preview_timer.borrow().is_none());
    assert!(picker.preview.paintable().is_none());

    // A worker still finishing the previous picture must see only the
    // last request once the delay expires. Cancellation clears it too.
    picker.decoding.set(true);
    picker.search.set_text("dusk");
    picker.filter();
    picker.step(1);
    let context = glib::MainContext::default();
    context.block_on(glib::timeout_future(
        PREVIEW_DELAY + Duration::from_millis(30),
    ));
    assert!(picker.preview_timer.borrow().is_none());
    assert_eq!(*picker.background.borrow(), Some(uri(SCENES[1].dusk)));
    picker.cancel_preview();
    assert!(picker.background.borrow().is_none());
    window.destroy();
}

#[cfg(test)]
fn test_motion(image: &gdk::Texture, prefs: &gio::Settings, dusk: &str) {
    let open = || {
        let picker = Picker::new(true, false, Rc::default());
        for item in picker.items.borrow().iter() {
            item.set_texture(Some(image));
        }
        picker.show_selection();
        picker
    };
    let shown = |picker: &Picker| picker.bar.borrow().as_ref().unwrap().0.get_visible();
    let saved = live::settings().unwrap();
    let picker = open();
    let draft = picker.motion.as_ref().unwrap().prefs.clone();
    assert!(!shown(&picker) && picker.target.is_sensitive());

    // Browsing and changing options stay in the draft until Keep.
    picker.search.set_text("silk live");
    picker.filter();
    let silk = picker.selected().unwrap();
    assert_eq!(picker.animated(silk), Some(1));
    assert!(shown(&picker) && !picker.target.is_sensitive() && picker.keep.is_sensitive());
    draft.set_string("palette", "rose").unwrap();
    draft.set_double("speed", 2.).unwrap();
    assert_eq!(picker.look().unwrap().speed, 2.);
    assert_eq!(saved.string("palette"), "scene");
    picker.keep();
    assert!(saved.boolean("enabled"));
    assert_eq!(
        (
            saved.string("scene").as_str(),
            saved.string("palette").as_str()
        ),
        ("silk", "rose")
    );
    assert_eq!(
        prefs.string(DARK),
        dusk,
        "the picture stays for the lock screen"
    );

    // It opens on the live wallpaper. A custom set starts from its colors.
    let picker = open();
    assert_eq!(picker.selected(), Some(silk));
    let draft = picker.motion.as_ref().unwrap().prefs.clone();
    let rose = picker.look().unwrap().colors;
    draft.set_boolean("show-mark", false).unwrap();
    assert!(picker.look().unwrap().mark.is_none());
    let sets = picker
        .bar
        .borrow()
        .as_ref()
        .unwrap()
        .0
        .first_child()
        .unwrap();
    let last = sets.first_child().unwrap().last_child().unwrap();
    last.downcast::<gtk::ToggleButton>()
        .unwrap()
        .set_active(true);
    assert_eq!(draft.string("palette"), "custom");
    assert_eq!(
        picker.look().unwrap().colors.each_ref().map(live::hex),
        rose.each_ref().map(live::hex)
    );
    draft.revert();
    assert_eq!(saved.string("palette"), "rose");

    // Choosing any picture turns the live wallpaper off again.
    picker.search.set_text("cobalt dusk");
    picker.filter();
    assert!(!shown(&picker) && picker.look().is_none());
    picker.target.set_selected(1);
    picker.keep();
    assert!(!saved.boolean("enabled"));
    assert_eq!(saved.string("scene"), "silk");
    assert_eq!(builtin(&prefs.string(DARK)), Some((3, true)));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_updated_program_is_replaced() {
        let current = std::env::current_exe().unwrap();
        assert_eq!(replaced(&Ok(current.clone())), None);
        let old = PathBuf::from(format!("{} (deleted)", current.display()));
        assert_eq!(replaced(&Ok(old)), Some(current));
        assert_eq!(replaced(&Ok("/missing/program (deleted)".into())), None);
    }

    #[test]
    fn physical_display_size_chooses_native_artwork() {
        assert!(prefer_wide([(3440, 1440, 1.)]));
        assert!(prefer_wide([(2752, 1152, 1.25)]));
        assert!(prefer_wide([(1720, 720, 2.), (1920, 1080, 1.)]));
        assert!(!prefer_wide([(3440, 1440, 1.), (1920, 1080, 2.)]));
        assert!(!prefer_wide([(3840, 2160, 1.)]));
        assert!(!prefer_wide([(2560, 1440, 1.)]));
        assert!(!prefer_wide([]));
    }
}

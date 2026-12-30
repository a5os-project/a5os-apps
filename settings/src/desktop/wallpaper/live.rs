//! The live wallpaper. GNOME Shell and this preview draw the same shader files,
//! so browsing shows exactly what the desktop will do.
use super::uri;
use gtk::{gdk, gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const SCHEMA: &str = "org.a5os.backdrop";
// The A5 mark in units of 24 x 14, as in the wordmark.
const MARK: [&str; 2] = [
    "M0 19 6 5H9L15 19H11.4L7.5 9.3 3.6 19Z",
    "M10.6 5H24L22.8 8H15L16 10H19.5A4.5 4.5 0 1 1 19.5 19H16.8L15.5 16H19.5A1.5 1.5 0 1 0 19.5 13H14Z",
];
const FRAME_US: i64 = 33_000;

pub(super) type Colors = [gdk::RGBA; 3];

pub(super) struct Background {
    pub(super) id: String,
    pub(super) title: String,
    palette: String,
}

/// Everything the desktop package provides for the live wallpaper.
pub(super) struct Catalog {
    folder: PathBuf,
    pub(super) backgrounds: Vec<Background>,
    pub(super) palettes: Vec<(String, Colors)>,
}

pub(super) fn title(id: &str) -> String {
    let mut text = id.to_owned();
    text[..1].make_ascii_uppercase();
    text
}

fn colors<'a>(list: impl Iterator<Item = &'a str>) -> Option<Colors> {
    let colors: Option<Vec<_>> = list.map(|text| gdk::RGBA::parse(text).ok()).collect();
    colors?.try_into().ok()
}

impl Catalog {
    pub(super) fn load() -> Option<Self> {
        glib::system_data_dirs()
            .iter()
            .find_map(|dir| Self::read(&dir.join("a5os/live")))
    }

    fn read(folder: &Path) -> Option<Self> {
        let file = glib::KeyFile::new();
        file.set_list_separator(glib::Char::from(b';'));
        file.load_from_file(folder.join("scenes.conf"), glib::KeyFileFlags::NONE)
            .ok()?;
        let mut palettes = Vec::new();
        for name in file.keys("Palettes").ok()?.iter() {
            let list = file.string_list("Palettes", name.as_str()).ok()?;
            palettes.push((name.to_string(), colors(list.iter().map(|c| c.as_str()))?));
        }
        let mut backgrounds = Vec::new();
        for id in file.groups().iter().filter(|id| id.as_str() != "Palettes") {
            backgrounds.push(Background {
                id: id.to_string(),
                title: title(id),
                palette: file.string(id, "Palette").ok()?.to_string(),
            });
        }
        (!backgrounds.is_empty()).then(|| Self {
            folder: folder.into(),
            backgrounds,
            palettes,
        })
    }

    pub(super) fn still(&self, index: usize) -> PathBuf {
        self.folder
            .join(format!("{}.jpg", self.backgrounds[index].id))
    }

    pub(super) fn own_colors(&self, index: usize) -> Colors {
        self.named(&self.backgrounds[index].palette).unwrap_or([
            gdk::RGBA::BLACK,
            gdk::RGBA::BLUE,
            gdk::RGBA::WHITE,
        ])
    }

    fn named(&self, name: &str) -> Option<Colors> {
        self.palettes
            .iter()
            .find(|(id, _)| id == name)
            .map(|(_, colors)| *colors)
    }

    pub(super) fn colors(&self, prefs: &gio::Settings, index: usize) -> Colors {
        match prefs.string("palette").as_str() {
            "custom" => custom(prefs).unwrap_or_else(|| self.own_colors(index)),
            name => self.named(name).unwrap_or_else(|| self.own_colors(index)),
        }
    }

    pub(super) fn selected(&self, prefs: &gio::Settings) -> Option<usize> {
        let scene = prefs.string("scene");
        let index = self.backgrounds.iter().position(|b| b.id == scene)?;
        prefs.boolean("enabled").then_some(index)
    }

    pub(super) fn stills() -> Vec<PathBuf> {
        if settings().is_none() {
            return Vec::new();
        }
        Self::load().map_or_else(Vec::new, |catalog| {
            (0..catalog.backgrounds.len())
                .map(|index| catalog.still(index))
                .collect()
        })
    }

    fn shader(&self, id: &str, es: bool) -> std::io::Result<String> {
        let read = |name: &str| std::fs::read_to_string(self.folder.join(name));
        let version = if es {
            "#version 300 es\nprecision highp float;"
        } else {
            "#version 330 core"
        };
        Ok(format!(
            "{version}
uniform vec2 size;
uniform float t, shade;
uniform vec3 A, B, C;
out vec4 color;
{}
void main() {{
    float px = 1.0 / size.y;
    vec2 p = (gl_FragCoord.xy - 0.5 * size) / size.y;
    p.y = -p.y;
    vec3 col = A;
    {{ {} }}
    {}
    color = vec4(col, 1.0);
}}
",
            read("common.glsl")?,
            read(&format!("{id}.glsl"))?,
            read("finish.glsl")?
        ))
    }
}

pub(super) fn custom(prefs: &gio::Settings) -> Option<Colors> {
    colors(prefs.strv("colors").iter().map(|c| c.as_str()))
}

pub(super) fn hex(color: &gdk::RGBA) -> String {
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(color.red()),
        byte(color.green()),
        byte(color.blue())
    )
}

/// The settings exist only with a desktop package that has the live wallpaper.
pub(super) fn settings() -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()?.lookup(SCHEMA, true)?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

/// The picture that stands in for a live wallpaper on the Appearance page.
pub(super) fn current_still(prefs: Option<&gio::Settings>) -> Option<String> {
    let prefs = prefs.filter(|prefs| prefs.boolean("enabled"))?;
    let catalog = Catalog::load()?;
    let index = catalog.selected(prefs)?;
    Some(uri(catalog.still(index).to_str()?))
}

// GTK already loads its GL functions through epoxy.
mod gl {
    use std::ffi::{c_char, c_int, c_uint};

    pub const FRAGMENT_SHADER: c_uint = 0x8B30;
    pub const VERTEX_SHADER: c_uint = 0x8B31;
    pub const COMPILE_STATUS: c_uint = 0x8B81;
    pub const LINK_STATUS: c_uint = 0x8B82;
    pub const TRIANGLES: c_uint = 4;
    pub const COLOR_BUFFER_BIT: c_uint = 0x4000;

    macro_rules! functions {
        ($($symbol:ident as $name:ident($($arg:ident: $kind:ty),*) $(-> $result:ty)?;)*) => {
            #[link(name = "epoxy")]
            unsafe extern "C" {
                $(static $symbol: unsafe extern "C" fn($($kind),*) $(-> $result)?;)*
            }
            $(pub unsafe fn $name($($arg: $kind),*) $(-> $result)? {
                // SAFETY: epoxy resolves the pointer on first use. The caller
                // has made a GL context current.
                unsafe { $symbol($($arg),*) }
            })*
        };
    }

    functions! {
        epoxy_glClearColor as clear_color(r: f32, g: f32, b: f32, a: f32);
        epoxy_glClear as clear(mask: c_uint);
        epoxy_glCreateShader as create_shader(kind: c_uint) -> c_uint;
        epoxy_glShaderSource as shader_source(id: c_uint, count: c_int, text: *const *const c_char, length: *const c_int);
        epoxy_glCompileShader as compile_shader(id: c_uint);
        epoxy_glGetShaderiv as shader_status(id: c_uint, name: c_uint, out: *mut c_int);
        epoxy_glGetShaderInfoLog as shader_log(id: c_uint, size: c_int, length: *mut c_int, text: *mut c_char);
        epoxy_glDeleteShader as delete_shader(id: c_uint);
        epoxy_glCreateProgram as create_program() -> c_uint;
        epoxy_glAttachShader as attach_shader(program: c_uint, id: c_uint);
        epoxy_glLinkProgram as link_program(program: c_uint);
        epoxy_glGetProgramiv as program_status(program: c_uint, name: c_uint, out: *mut c_int);
        epoxy_glUseProgram as use_program(program: c_uint);
        epoxy_glDeleteProgram as delete_program(program: c_uint);
        epoxy_glGetUniformLocation as uniform(program: c_uint, name: *const c_char) -> c_int;
        epoxy_glUniform1f as uniform_1f(at: c_int, x: f32);
        epoxy_glUniform2f as uniform_2f(at: c_int, x: f32, y: f32);
        epoxy_glUniform3f as uniform_3f(at: c_int, x: f32, y: f32, z: f32);
        epoxy_glGenVertexArrays as new_vertex_arrays(count: c_int, out: *mut c_uint);
        epoxy_glBindVertexArray as bind_vertex_array(id: c_uint);
        epoxy_glDeleteVertexArrays as delete_vertex_arrays(count: c_int, ids: *const c_uint);
        epoxy_glDrawArrays as draw_arrays(kind: c_uint, first: c_int, count: c_int);
    }
}

fn compile(kind: u32, text: &str) -> Result<u32, String> {
    let length = text.len() as i32;
    let source = text.as_ptr().cast();
    // SAFETY: GTK made its context current. GL copies the text before returning.
    unsafe {
        let shader = gl::create_shader(kind);
        gl::shader_source(shader, 1, &source, &length);
        gl::compile_shader(shader);
        let mut done = 0;
        gl::shader_status(shader, gl::COMPILE_STATUS, &mut done);
        if done != 0 {
            return Ok(shader);
        }
        let mut log = vec![0u8; 1024];
        let mut length = 0;
        gl::shader_log(shader, 1024, &mut length, log.as_mut_ptr().cast());
        gl::delete_shader(shader);
        log.truncate(length.max(0) as usize);
        Err(String::from_utf8_lossy(&log).into_owned())
    }
}

fn link(fragment: &str, es: bool) -> Result<u32, String> {
    let version = if es { "300 es" } else { "330 core" };
    let vertex = compile(
        gl::VERTEX_SHADER,
        &format!(
            "#version {version}\nvoid main() {{ vec2 v = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); gl_Position = vec4(v * 2.0 - 1.0, 0.0, 1.0); }}\n"
        ),
    )?;
    let fragment = compile(gl::FRAGMENT_SHADER, fragment);
    // SAFETY: as above. Deleting an attached shader only marks it.
    unsafe {
        let result = fragment.and_then(|fragment| {
            let program = gl::create_program();
            gl::attach_shader(program, vertex);
            gl::attach_shader(program, fragment);
            gl::link_program(program);
            gl::delete_shader(fragment);
            let mut done = 0;
            gl::program_status(program, gl::LINK_STATUS, &mut done);
            if done == 0 {
                gl::delete_program(program);
                return Err("The shader does not link".into());
            }
            Ok(program)
        });
        gl::delete_shader(vertex);
        result
    }
}

#[derive(Clone, Copy)]
pub(super) struct Look {
    pub(super) colors: Colors,
    pub(super) speed: f64,
    pub(super) mark: Option<f64>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Live {
        pub(super) area: gtk::GLArea,
        pub(super) catalog: RefCell<Option<std::rc::Rc<Catalog>>>,
        pub(super) scene: Cell<Option<usize>>,
        pub(super) look: Cell<Option<Look>>,
        pub(super) time: Cell<f64>,
        pub(super) last: Cell<i64>,
        pub(super) programs: RefCell<HashMap<usize, Option<u32>>>,
        pub(super) vertices: Cell<u32>,
        pub(super) drawn: Cell<bool>,
        pub(super) ticking: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) card: OnceCell<gtk::WidgetPaintable>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Live {
        const NAME: &'static str = "A5LiveWallpaper";
        type Type = super::Live;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Live {
        fn constructed(&self) {
            self.parent_constructed();
            self.time.set(40.);
            let live = self.obj();
            self.area.set_parent(&*live);
            self.area.connect_render(glib::clone!(
                #[weak]
                live,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |area, _| {
                    live.imp().render(area);
                    glib::Propagation::Stop
                }
            ));
            self.area.connect_unrealize(glib::clone!(
                #[weak]
                live,
                move |area| live.imp().release(area)
            ));
            // Without GL the area would paint an error over the still picture.
            self.area
                .connect_realize(|area| area.set_visible(area.error().is_none()));
        }

        fn dispose(&self) {
            self.area.unparent();
        }
    }

    impl WidgetImpl for Live {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let live = self.obj();
            live.snapshot_child(&self.area, snapshot);
            let Some(size) = self.look.get().and_then(|look| look.mark) else {
                return;
            };
            if !self.drawn.get() {
                return; // the still below already has a mark
            }
            // Measure narrow and portrait displays by their width, as Shell does.
            let (w, h) = (live.width() as f32, live.height() as f32);
            let unit = h.min(w * 0.75) * size as f32 / 14.;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(w / 2., h / 2.));
            snapshot.scale(unit, unit);
            snapshot.translate(&graphene::Point::new(-12., -12.));
            for path in MARK {
                if let Ok(path) = gsk::Path::parse(path) {
                    snapshot.append_fill(&path, gsk::FillRule::Winding, &gdk::RGBA::WHITE);
                }
            }
            snapshot.restore();
        }
    }

    impl Live {
        pub(super) fn tick(&self, now: i64) {
            let live = self.obj();
            if self.drawn.get()
                && let Some(card) = self.card.get()
                && card.widget().is_none()
            {
                card.set_widget(Some(&*live));
            }
            let Some(look) = self.look.get() else { return };
            let elapsed = now - self.last.get();
            if elapsed < FRAME_US {
                return;
            }
            self.last.set(now);
            let live = self.obj();
            if look.speed > 0. && live.settings().is_gtk_enable_animations() {
                let step = (elapsed as f64 / 1e6).min(0.1) * look.speed * 1.6;
                self.time.set(self.time.get() + step);
                self.area.queue_render();
                live.queue_draw();
            }
        }

        fn program(&self, index: usize, es: bool) -> Option<u32> {
            *self.programs.borrow_mut().entry(index).or_insert_with(|| {
                let catalog = self.catalog.borrow();
                let catalog = catalog.as_ref()?;
                let id = &catalog.backgrounds[index].id;
                catalog
                    .shader(id, es)
                    .map_err(|error| error.to_string())
                    .and_then(|text| link(&text, es))
                    .inspect_err(|error| {
                        glib::g_warning!("a5os-settings", "Live wallpaper {id}: {error}")
                    })
                    .ok()
            })
        }

        fn render(&self, area: &gtk::GLArea) {
            let program = match (self.scene.get(), area.context()) {
                (Some(index), Some(context)) if area.error().is_none() => {
                    self.program(index, context.uses_es())
                }
                _ => None,
            };
            let (Some(program), Some(look)) = (program, self.look.get()) else {
                self.drawn.set(false);
                // SAFETY: GLArea has bound its context and framebuffer.
                unsafe {
                    gl::clear_color(0., 0., 0., 0.);
                    gl::clear(gl::COLOR_BUFFER_BIT);
                }
                return;
            };
            let scale = area.scale_factor();
            let (w, h) = (
                (area.width() * scale) as f32,
                (area.height() * scale) as f32,
            );
            // SAFETY: GLArea has bound its context and framebuffer. Names are
            // null-terminated literals and the program belongs to this context.
            unsafe {
                if self.vertices.get() == 0 {
                    let mut id = 0;
                    gl::new_vertex_arrays(1, &mut id);
                    self.vertices.set(id);
                }
                gl::use_program(program);
                let at = |name: &std::ffi::CStr| gl::uniform(program, name.as_ptr());
                gl::uniform_2f(at(c"size"), w, h);
                gl::uniform_1f(at(c"t"), self.time.get() as f32);
                gl::uniform_1f(at(c"shade"), 0.32);
                for (name, c) in [c"A", c"B", c"C"].into_iter().zip(look.colors) {
                    gl::uniform_3f(at(name), c.red(), c.green(), c.blue());
                }
                gl::bind_vertex_array(self.vertices.get());
                gl::draw_arrays(gl::TRIANGLES, 0, 3);
                gl::bind_vertex_array(0);
                gl::use_program(0);
            }
            self.drawn.set(true);
        }

        fn release(&self, area: &gtk::GLArea) {
            area.make_current();
            let programs = self.programs.take();
            if area.error().is_some() {
                return;
            }
            // SAFETY: the context that owns these objects is current.
            unsafe {
                for program in programs.into_values().flatten() {
                    gl::delete_program(program);
                }
                gl::delete_vertex_arrays(1, &self.vertices.replace(0));
            }
        }
    }
}

glib::wrapper! {
    pub struct Live(ObjectSubclass<imp::Live>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Live {
    pub(super) fn new(catalog: std::rc::Rc<Catalog>) -> Self {
        let live: Self = glib::Object::new();
        live.set_visible(false);
        live.set_can_target(false);
        live.imp().catalog.replace(Some(catalog));
        live
    }

    pub(super) fn scene(&self) -> Option<usize> {
        self.imp().scene.get()
    }

    /// Draw a background, or none to stop all work.
    pub(super) fn show_scene(&self, scene: Option<(usize, Look)>) {
        let imp = self.imp();
        imp.scene.set(scene.map(|(index, _)| index));
        imp.look.set(scene.map(|(_, look)| look));
        self.set_visible(scene.is_some());
        // An idle picker must not keep the frame clock running.
        if scene.is_none() {
            imp.drawn.set(false);
            if let Some(card) = imp.card.get() {
                card.set_widget(gtk::Widget::NONE);
            }
            if let Some(tick) = imp.ticking.take() {
                tick.remove();
            }
        } else if imp.ticking.borrow().is_none() {
            let tick = self.add_tick_callback(|live, clock| {
                live.imp().tick(clock.frame_time());
                glib::ControlFlow::Continue
            });
            imp.ticking.replace(Some(tick));
        }
        imp.area.queue_render();
        self.queue_draw();
    }

    /// False until a frame is ready, and whenever GL is unavailable.
    #[cfg(test)]
    fn is_drawn(&self) -> bool {
        self.is_visible() && self.imp().drawn.get()
    }

    /// The moving picture for the card in the center, once there is one.
    pub(super) fn card(&self) -> &gtk::WidgetPaintable {
        self.imp()
            .card
            .get_or_init(|| gtk::WidgetPaintable::new(gtk::Widget::NONE))
    }
}

#[cfg(test)]
pub(super) fn test_live() {
    let catalog = std::rc::Rc::new(Catalog::load().expect("the desktop package has live scenes"));
    assert!(catalog.backgrounds.len() >= 2 && catalog.palettes.len() >= 2);
    let prefs = settings().unwrap();
    assert_eq!(catalog.selected(&prefs), None);
    let schema = prefs.settings_schema().unwrap();
    let allowed = |key: &str| schema.key(key).range().child_value(1).child_value(0);
    let scenes = allowed("scene").get::<Vec<String>>().unwrap();
    let ids: Vec<_> = catalog.backgrounds.iter().map(|b| b.id.clone()).collect();
    assert_eq!(scenes, ids, "schema and files list the same backgrounds");
    let palettes = allowed("palette").get::<Vec<String>>().unwrap();
    for (name, _) in &catalog.palettes {
        assert!(palettes.contains(name), "schema misses {name}");
    }
    assert!(colors(["#101010", "red", "nonsense"].into_iter()).is_none());
    assert!(colors(["#101010", "red"].into_iter()).is_none());
    assert_eq!(hex(&gdk::RGBA::parse("#0a5fF0").unwrap()), "#0a5ff0");

    let live = Live::new(catalog.clone());
    let window = gtk::Window::builder()
        .default_width(320)
        .default_height(180)
        .child(&live)
        .build();
    window.present();
    let context = glib::MainContext::default();
    for (index, background) in catalog.backgrounds.iter().enumerate() {
        assert!(
            catalog.still(index).is_file(),
            "{} has no still",
            background.id
        );
        let look = Look {
            colors: catalog.own_colors(index),
            speed: 1.,
            mark: Some(0.15),
        };
        live.show_scene(Some((index, look)));
        let start = std::time::Instant::now();
        while !live.imp().programs.borrow().contains_key(&index) {
            assert!(
                start.elapsed().as_secs() < 10,
                "{} never drew",
                background.id
            );
            context.iteration(true);
        }
        assert!(live.is_drawn(), "{} did not compile", background.id);
    }
    let before = live.imp().time.get();
    let start = std::time::Instant::now();
    while live.imp().time.get() <= before {
        assert!(start.elapsed().as_secs() < 5, "the preview stands still");
        context.iteration(true);
    }
    live.show_scene(None);
    assert!(!live.is_drawn());
    window.destroy();
}

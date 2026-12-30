use super::{DAY, DUSK};

use adw::prelude::*;
use gtk::{gdk, gdk_pixbuf::Pixbuf, gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::Path,
};

mod artwork;
mod controls;
mod coverflow;
mod live;
mod picker;
pub(crate) use picker::run;

const SCHEMA: &str = "org.gnome.desktop.background";
const LIGHT: &str = "picture-uri";
const DARK: &str = "picture-uri-dark";
const FIT: &str = "picture-options";

const ROOT: &str = "/usr/share/backgrounds/a5os";
const WIDE: &str = "/usr/share/backgrounds/a5os/3440x1440";

// Match the Shell's shared zoom texture on mixed and fractional-scale displays.
fn ultrawide(display: &gdk::Display) -> bool {
    prefer_wide(
        display
            .monitors()
            .iter::<gdk::Monitor>()
            .flatten()
            .map(|m| {
                let size = m.geometry();
                (size.width(), size.height(), m.scale())
            }),
    )
}

fn prefer_wide(monitors: impl IntoIterator<Item = (i32, i32, f64)>) -> bool {
    let mut wide = false;
    for (width, height, scale) in monitors {
        if f64::from(width) * scale > 3440. || f64::from(height) * scale > 1440. {
            return false;
        }
        wide |= width >= 2 * height;
    }
    wide
}

fn dark_style() -> bool {
    gio::Settings::new("org.gnome.desktop.interface").string("color-scheme") == "prefer-dark"
}

struct Scene {
    name: &'static str,
    day: &'static str,
    dusk: &'static str,
}

const SCENES: &[Scene] = &[
    Scene {
        name: "Horizon",
        day: DAY,
        dusk: DUSK,
    },
    Scene {
        name: "Ascent",
        day: "/usr/share/backgrounds/a5os/horizon-ascent-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-ascent-dusk.jpg",
    },
    Scene {
        name: "Beacon",
        day: "/usr/share/backgrounds/a5os/horizon-beacon-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-beacon-dusk.jpg",
    },
    Scene {
        name: "Cobalt",
        day: "/usr/share/backgrounds/a5os/horizon-cobalt-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-cobalt-dusk.jpg",
    },
    Scene {
        name: "Terrace",
        day: "/usr/share/backgrounds/a5os/horizon-terrace-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-terrace-dusk.jpg",
    },
    Scene {
        name: "Inlay",
        day: "/usr/share/backgrounds/a5os/horizon-inlay-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-inlay-dusk.jpg",
    },
    Scene {
        name: "Veil",
        day: "/usr/share/backgrounds/a5os/horizon-veil-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-veil-dusk.jpg",
    },
    Scene {
        name: "Stream",
        day: "/usr/share/backgrounds/a5os/horizon-stream-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-stream-dusk.jpg",
    },
    Scene {
        name: "Bokeh",
        day: "/usr/share/backgrounds/a5os/horizon-bokeh-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-bokeh-dusk.jpg",
    },
    Scene {
        name: "Cubes",
        day: "/usr/share/backgrounds/a5os/horizon-cubes-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-cubes-dusk.jpg",
    },
    Scene {
        name: "Comet",
        day: "/usr/share/backgrounds/a5os/horizon-comet-day.jpg",
        dusk: "/usr/share/backgrounds/a5os/horizon-comet-dusk.jpg",
    },
];
const PICTURES: usize = SCENES.len() * 2;

impl Scene {
    fn path(&self, dusk: bool) -> &'static str {
        if dusk { self.dusk } else { self.day }
    }
}

// Both native sizes identify the same scene. Do not match personal files
// that happen to use one of the catalog's basenames.
fn builtin(uri: &str) -> Option<(usize, bool)> {
    let path = Path::new(uri.strip_prefix("file://")?);
    let parent = path.parent()?;
    if parent != Path::new(ROOT) && parent != Path::new(WIDE) {
        return None;
    }
    let file = path.file_name()?;
    SCENES.iter().enumerate().find_map(|(index, scene)| {
        [false, true]
            .into_iter()
            .find(|&dusk| Path::new(scene.path(dusk)).file_name() == Some(file))
            .map(|dusk| (index, dusk))
    })
}

// Share only the small preview textures for the Appearance style cards.
async fn artwork(path: &str) -> Option<gdk::Texture> {
    thread_local! {
        static CACHE: RefCell<HashMap<String, glib::WeakRef<gdk::Texture>>> = RefCell::default();
    }
    if let Some(texture) = CACHE.with_borrow(|cache| cache.get(path)?.upgrade()) {
        return Some(texture);
    }
    let texture = decode(&gio::File::for_uri(path), 640, 360).await?;
    CACHE.with_borrow_mut(|cache| cache.insert(path.to_owned(), texture.downgrade()));
    Some(texture)
}

pub(super) fn style_preview(picture: &gtk::Picture, fallback: &'static str) {
    let key = if fallback == DAY { LIGHT } else { DARK };
    let prefs = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(SCHEMA, true))
        .filter(|schema| schema.has_key(key))
        .map(|schema| gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None));
    let animated = live::settings();
    let source = animated.clone();
    let selected = move |prefs: Option<&gio::Settings>| {
        // A live wallpaper covers the pictures of both styles.
        live::current_still(source.as_ref()).unwrap_or_else(|| {
            let picture = prefs
                .and_then(|prefs| builtin(&prefs.string(key)))
                .map(|(index, dusk)| SCENES[index].path(dusk));
            uri(picture.unwrap_or(fallback))
        })
    };
    let picture_ref = picture.downgrade();
    let update = move |prefs: Option<&gio::Settings>| {
        let path = selected(prefs);
        let picture = picture_ref.clone();
        let prefs = prefs.cloned();
        let selected = selected.clone();
        glib::spawn_future_local(async move {
            let texture = match artwork(&path).await {
                None if path != uri(fallback) => artwork(&uri(fallback)).await,
                texture => texture,
            };
            // A new selection may have arrived while the file decoded.
            if let Some(picture) = picture.upgrade()
                && selected(prefs.as_ref()) == path
            {
                picture.set_paintable(texture.as_ref());
            }
        });
    };
    update(prefs.as_ref());
    let mut watched = Vec::new();
    if let Some(animated) = animated {
        let (prefs, update) = (prefs.clone(), update.clone());
        let id = animated.connect_changed(None, move |_, key| {
            if matches!(key, "enabled" | "scene") {
                update(prefs.as_ref());
            }
        });
        watched.push((animated, id));
    }
    if let Some(prefs) = prefs {
        let id = prefs.connect_changed(Some(key), move |prefs, _| update(Some(prefs)));
        watched.push((prefs, id));
    }
    let subscription = RefCell::new(watched);
    picture.connect_destroy(move |_| {
        for (prefs, id) in subscription.take() {
            prefs.disconnect(id);
        }
    });
}

fn uri(path: &str) -> String {
    gio::File::for_path(path).uri().to_string()
}

async fn decode(file: &gio::File, max_width: i32, max_height: i32) -> Option<gdk::Texture> {
    let path = file.path()?;
    gio::spawn_blocking(move || {
        let meta = path.metadata().ok()?;
        if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
            return None;
        }
        let (format, w, h) = Pixbuf::file_info(&path)?;
        if !matches!(format.name()?.as_str(), "jpeg" | "png" | "webp")
            || w <= 0
            || h <= 0
            || i64::from(w) * i64::from(h) > 64_000_000
        {
            return None;
        }
        let image = Pixbuf::from_file_at_scale(path, max_width, max_height, true)
            .ok()?
            .apply_embedded_orientation()?;
        Some(texture(&image))
    })
    .await
    .ok()?
}

fn texture(image: &Pixbuf) -> gdk::Texture {
    let format = if image.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    gdk::MemoryTexture::new(
        image.width(),
        image.height(),
        format,
        &image.read_pixel_bytes(),
        image.rowstride() as usize,
    )
    .upcast()
}

#[cfg(test)]
pub(super) fn test_picker() {
    let (file, _) = gio::File::new_tmp(Some("a5os-wallpaper-XXXXXX.png")).unwrap();
    let path = file.path().unwrap();
    let context = glib::MainContext::default();
    std::fs::write(&path, b"not an image").unwrap();
    assert!(context.block_on(decode(&file, 1024, 640)).is_none());
    let source = Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 320, 1280).unwrap();
    source.fill(0x302060ff);
    source.savev(&path, "png", &[]).unwrap();
    let scaled = context.block_on(decode(&file, 1024, 640)).unwrap();
    assert_eq!((scaled.width(), scaled.height()), (160, 640));
    let native = context.block_on(decode(&file, -1, -1)).unwrap();
    assert_eq!((native.width(), native.height()), (320, 1280));
    std::fs::remove_file(path).unwrap();

    artwork::test_cache(&scaled);
    live::test_live();
    picker::test_selection();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_resolutions_refer_to_the_same_pictures() {
        for (index, scene) in SCENES.iter().enumerate() {
            for dusk in [false, true] {
                let uri = uri(scene.path(dusk));
                assert_eq!(builtin(&uri), Some((index, dusk)));
                assert_eq!(builtin(&uri.replace(ROOT, WIDE)), Some((index, dusk)));
                assert_eq!(builtin(&uri.replace(ROOT, "/tmp")), None);
            }
        }
        assert_eq!(builtin("https://example.com/horizon-day.jpg"), None);
    }
}

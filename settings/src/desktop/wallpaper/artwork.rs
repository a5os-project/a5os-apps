//! Keep the decoded built-ins in reclaimable files while the picker is closed.
use super::*;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::rc::Rc;
use std::sync::Arc;

type Covers = Vec<(Option<gdk::Texture>, bool)>;

// Private, unlinked files live only as long as this instance. The kernel
// can evict their clean pages without swapping out the desktop. No personal
// image goes through this cache, and a miss always falls back to the catalog.
struct Pixels {
    file: File,
    width: i32,
    height: i32,
    stride: usize,
}

impl Pixels {
    const FORMAT: gdk::MemoryFormat = gdk::MemoryFormat::B8g8r8a8Premultiplied;

    fn store(image: &gdk::Texture) -> Option<Arc<Self>> {
        let dir = glib::user_cache_dir();
        std::fs::create_dir_all(&dir).ok()?;
        let mut file = File::options()
            .custom_flags(libc::O_TMPFILE)
            .mode(0o600)
            .read(true)
            .write(true)
            .open(dir)
            .ok()?;
        let mut download = gdk::TextureDownloader::new(image);
        download.set_format(Self::FORMAT);
        let (bytes, stride) = download.download_bytes();
        file.write_all(&bytes).ok()?;
        Some(Arc::new(Self {
            file,
            width: image.width(),
            height: image.height(),
            stride,
        }))
    }

    fn load(&self) -> Option<gdk::Texture> {
        // SAFETY: this file is unlinked and never modified after store().
        // GBytes takes its own reference to the read-only mapping, which
        // lives until GDK drops the last texture using it.
        let bytes: glib::Bytes = unsafe {
            let map = glib::ffi::g_mapped_file_new_from_fd(
                self.file.as_raw_fd(),
                glib::ffi::GFALSE,
                std::ptr::null_mut(),
            );
            if map.is_null() {
                return None;
            }
            // If the kernel evicted these pages, fault them back in here
            // on the image worker, before GTK paints its first frame.
            let ready = libc::madvise(
                glib::ffi::g_mapped_file_get_contents(map).cast(),
                glib::ffi::g_mapped_file_get_length(map),
                libc::MADV_POPULATE_READ,
            );
            if ready != 0 {
                glib::ffi::g_mapped_file_unref(map);
                return None;
            }
            let bytes = glib::translate::from_glib_full(glib::ffi::g_mapped_file_get_bytes(map));
            glib::ffi::g_mapped_file_unref(map);
            bytes
        };
        Some(
            gdk::MemoryTexture::new(self.width, self.height, Self::FORMAT, &bytes, self.stride)
                .upcast(),
        )
    }
}

type SavedCovers = Vec<(Arc<Pixels>, bool)>;

#[derive(Default)]
pub(super) struct Artwork {
    prepared: Cell<bool>,
    trim: Cell<Option<glib::SourceId>>,
    covers: RefCell<Option<(bool, SavedCovers)>>,
    background: RefCell<Option<(String, Arc<Pixels>)>>,
    pending: RefCell<Option<String>>,
}

impl Artwork {
    // Cairo can reuse large scratch buffers throughout a slide. Give the
    // allocator a chance to release them once the window and any outstanding
    // image workers are done, including after sign-in preparation.
    pub(super) fn release_when_idle(self: &Rc<Self>) {
        if !self.prepared.get() {
            return;
        }
        if let Some(id) = self.trim.take() {
            id.remove();
        }
        let cache = self.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
            cache.trim.take();
            if gio::Application::default()
                .and_downcast::<gtk::Application>()
                .is_some_and(|app| app.windows().is_empty())
            {
                gio::spawn_blocking(|| {
                    // SAFETY: glibc's thread-safe malloc_trim only releases
                    // free pages and takes no application-owned pointers.
                    unsafe {
                        libc::malloc_trim(0);
                    }
                });
            }
        });
        self.trim.set(Some(id));
    }

    pub(super) fn prepare(self: &Rc<Self>) {
        self.prepared.set(true);
        let prefs = gio::Settings::new(SCHEMA);
        let wide = ultrawide(&gdk::Display::default().unwrap()) && prefs.string(FIT) == "zoom";
        let current = prefs.string(if dark_style() { DARK } else { LIGHT });
        let covers = self.covers(wide);
        let cache = self.clone();
        glib::spawn_future_local(async move {
            let covers = covers.await;
            if let Some((i, dusk)) = builtin(&current) {
                let mut path = uri(SCENES[i].path(dusk));
                if covers[i * 2 + usize::from(dusk)].1 {
                    path = path.replace(ROOT, WIDE);
                }
                cache.native(&path, true).await;
            }
            cache.release_when_idle();
        });
    }

    pub(super) async fn native(self: &Rc<Self>, path: &str, retain: bool) -> Option<gdk::Texture> {
        let cached = self
            .background
            .borrow()
            .as_ref()
            .filter(|(key, _)| key == path)
            .map(|(_, image)| image.clone());
        let file = gio::File::for_uri(path);
        let (image, hit) = gio::spawn_blocking(move || {
            if let Some(texture) = cached.and_then(|image| image.load()) {
                return Some((texture, true));
            }
            Some((gdk::Texture::from_file(&file).ok()?, false))
        })
        .await
        .ok()??;
        if !hit && retain {
            self.remember(path, image.clone());
        }
        Some(image)
    }

    pub(super) fn remember(self: &Rc<Self>, path: &str, image: gdk::Texture) {
        if !self.prepared.get() || builtin(path).is_none() {
            return;
        }
        if self
            .background
            .borrow()
            .as_ref()
            .is_some_and(|(key, _)| key == path)
        {
            self.pending.take();
            return;
        }
        if self.pending.borrow().as_deref() == Some(path) {
            return;
        }
        let cache = self.clone();
        let path = path.to_owned();
        cache.pending.replace(Some(path.clone()));
        glib::spawn_future_local(async move {
            let saved = gio::spawn_blocking(move || Pixels::store(&image)).await;
            // A later selection can finish writing first.
            if cache.pending.borrow().as_ref() == Some(&path) {
                cache.pending.take();
                if let Ok(Some(pixels)) = saved {
                    cache.background.replace(Some((path, pixels)));
                }
            }
            cache.release_when_idle();
        });
    }

    // Only use paths from the packaged catalog here. Their format and size
    // are validated at build time. Personal files always go through decode().
    fn cover(path: &'static str, wide: bool) -> (Option<gdk::Texture>, bool) {
        let scaled = |file: &str| {
            Pixbuf::from_file_at_scale(file, 1440, 900, true)
                .ok()
                .map(|p| texture(&p))
        };
        if wide && let Some(image) = scaled(&path.replace(ROOT, WIDE)) {
            return (Some(image), true);
        }
        let small = path.replace(ROOT, &format!("{ROOT}/720"));
        (
            gdk::Texture::from_filename(small)
                .ok()
                .or_else(|| scaled(path)),
            false,
        )
    }

    pub(super) fn covers(self: &Rc<Self>, wide: bool) -> impl Future<Output = Covers> + use<> {
        let cache = self.clone();
        let cached = self
            .covers
            .borrow()
            .as_ref()
            .filter(|(mode, _)| *mode == wide)
            .map(|(_, images)| images.clone());
        let jobs: Vec<_> = SCENES
            .iter()
            .enumerate()
            .map(|(i, scene)| {
                let pair = cached
                    .as_ref()
                    .map(|images| [images[i * 2].clone(), images[i * 2 + 1].clone()]);
                gio::spawn_blocking(move || {
                    if let Some(pair) = pair {
                        let images = pair.map(|(pixels, native)| (pixels.load(), native));
                        if images.iter().all(|(item, _)| item.is_some()) {
                            return images;
                        }
                    }
                    [Self::cover(scene.day, wide), Self::cover(scene.dusk, wide)]
                })
            })
            .collect();
        async move {
            let mut covers = Vec::with_capacity(SCENES.len() * 2);
            for job in jobs {
                covers.extend(job.await.unwrap_or_default());
            }
            if cache.prepared.get() && cached.is_none() {
                let images = covers.clone();
                glib::spawn_future_local(async move {
                    let saved = gio::spawn_blocking(move || {
                        images
                            .into_iter()
                            .map(|(image, native)| Some((Pixels::store(&image?)?, native)))
                            .collect::<Option<SavedCovers>>()
                    })
                    .await;
                    if let Ok(Some(images)) = saved {
                        cache.covers.replace(Some((wide, images)));
                    }
                    cache.release_when_idle();
                });
            }
            covers
        }
    }
}

#[cfg(test)]
pub(super) fn test_cache(image: &gdk::Texture) {
    use std::os::unix::fs::MetadataExt;

    let saved = Pixels::store(image).unwrap();
    assert_eq!(saved.file.metadata().unwrap().nlink(), 0);
    let restored = saved.load().unwrap();
    drop(saved);
    // The texture must own its mapping even if the cached file is replaced.
    assert_eq!(restored.width(), image.width());
    assert_eq!(restored.height(), image.height());
    let pixels = |texture: &gdk::Texture| {
        let stride = texture.width() as usize * 4;
        let mut bytes = vec![0; stride * texture.height() as usize];
        texture.download(&mut bytes, stride);
        bytes
    };
    assert_eq!(pixels(&restored), pixels(image));

    let artwork = Rc::new(Artwork::default());
    artwork.remember(&uri(SCENES[0].day), image.clone());
    assert!(artwork.pending.borrow().is_none());
    artwork.prepared.set(true);
    artwork.remember("file:///tmp/horizon-day.jpg", image.clone());
    assert!(artwork.pending.borrow().is_none());
}

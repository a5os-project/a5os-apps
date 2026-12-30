//! Minimal libmpv 2 client and OpenGL render API. All handles and render
//! operations remain on GTK's thread. Core commands and replies are asynchronous.
use gtk::glib;
use libloading::Library;
use std::{
    cell::Cell,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU8, Ordering},
};

type Ptr = *mut c_void;
type Callback = Option<extern "C" fn(Ptr)>;

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    data_id: u64,
    data: Ptr,
}

#[repr(C)]
struct Property {
    name: *const c_char,
    format: c_int,
    data: Ptr,
}

#[repr(C)]
struct FileEnd {
    reason: c_int,
    error: c_int,
}

#[repr(C)]
struct Param(c_int, Ptr);

#[repr(C)]
struct GlInit {
    resolve: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    data: Ptr,
}

// Both the GLArea context and the GL symbols belong to the desktop's GLVND.
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetProcAddress(name: *const c_char) -> Ptr;
}

#[link(name = "GL")]
unsafe extern "C" {
    fn glGetIntegerv(parameter: u32, result: *mut c_int);
    fn glBindFramebuffer(target: u32, id: u32);
}

unsafe extern "C" fn resolve(_: Ptr, name: *const c_char) -> Ptr {
    unsafe { eglGetProcAddress(name) }
}

macro_rules! api {
    ($($name:ident: ($($arg:ty),*) $(-> $ret:ty)?),* $(,)?) => {
        struct Api {
            _library: Library,
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }
        impl Api {
            fn open() -> Result<Self, libloading::Error> {
                // SAFETY: signatures match libmpv.so.2 client.h and render.h.
                // Holding the library through destruction keeps all symbols live.
                unsafe {
                    let library = Library::new("libmpv.so.2")?;
                    Ok(Self {
                        $($name: *library.get(stringify!($name).as_bytes())?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

api! {
    mpv_create: () -> Ptr,
    mpv_initialize: (Ptr) -> c_int,
    mpv_set_option_string: (Ptr, *const c_char, *const c_char) -> c_int,
    mpv_set_wakeup_callback: (Ptr, Callback, Ptr),
    mpv_command_async: (Ptr, u64, *const *const c_char) -> c_int,
    mpv_observe_property: (Ptr, u64, *const c_char, c_int) -> c_int,
    mpv_wait_event: (Ptr, f64) -> *const Event,
    mpv_terminate_destroy: (Ptr),
    mpv_error_string: (c_int) -> *const c_char,
    mpv_render_context_create: (*mut Ptr, Ptr, *mut Param) -> c_int,
    mpv_render_context_set_update_callback: (Ptr, Callback, Ptr),
    mpv_render_context_render: (Ptr, *mut Param) -> c_int,
    mpv_render_context_free: (Ptr),
}

pub struct Engine {
    api: Api,
    handle: Ptr,
    context: Cell<Ptr>,
}

pub enum Update {
    Loaded,
    Restarted,
    Index(i64),
    Count(i64),
    Error(String),
    CommandError(String),
    Paused(bool),
    Eof(bool),
    Muted(bool),
    Video(bool),
    Time(f64),
    Duration(f64),
    Volume(f64),
    Title(String),
}

// libmpv may wake us from any thread. Queue only, never touch GTK or call
// back into the engine here. Both callbacks carry no pointer to Rust state.
extern "C" fn events_ready(_: Ptr) {
    wake(EVENTS);
}

extern "C" fn frame_ready(_: Ptr) {
    wake(FRAME);
}

const EVENTS: u8 = 1;
const FRAME: u8 = 2;

// A frame and its clock update often arrive together. Share one idle source
// for the single active player. Clear the flags before dispatch so a callback
// racing with drain or queue_render always schedules another pass.
fn wake(flag: u8) {
    static PENDING: AtomicU8 = AtomicU8::new(0);
    if PENDING.fetch_or(flag, Ordering::AcqRel) == 0 {
        glib::idle_add_once(|| {
            let pending = PENDING.swap(0, Ordering::Acquire);
            crate::active(|player| {
                if pending & EVENTS != 0 {
                    player.drain();
                }
                if pending & FRAME != 0 {
                    player.video.queue_render();
                }
            });
        });
    }
}

use gtk::prelude::GLAreaExt;

const STRING: c_int = 1;
const FLAG: c_int = 3;
const DOUBLE: c_int = 5;

impl Engine {
    pub fn new() -> Result<Self, String> {
        let api = Api::open().map_err(|e| format!("Install libmpv2 to play media. {e}"))?;
        let handle = unsafe { (api.mpv_create)() };
        if handle.is_null() {
            return Err("Could not start libmpv.".into());
        }
        let engine = Self {
            api,
            handle,
            context: Cell::new(null_mut()),
        };
        let api = &engine.api;
        for (key, value) in [
            // The general resampler can produce a black grid when resizing under llvmpipe.
            (c"scale", c"bilinear"),
            (c"dscale", c"bilinear"),
            (c"correct-downscaling", c"no"),
            (c"vo", c"libmpv"),
            (c"hwdec", c"auto-copy"),
            (c"keep-open", c"yes"),
            (c"video-timing-offset", c"0"),
            (c"config", c"no"),
            (c"load-scripts", c"no"),
            (c"ytdl", c"no"),
            // Player opens local files only. A text file with the name of a
            // video can be a playlist, and following it would send whatever it
            // says to any address. So no file leads to another one, and the
            // decoders have no protocol to open one with.
            (c"access-references", c"no"),
            (c"load-unsafe-playlists", c"no"),
            (c"demuxer-lavf-o", c"protocol_whitelist=none"),
            (c"stream-lavf-o", c"protocol_whitelist=none"),
            (c"input-default-bindings", c"no"),
            (c"osc", c"no"),
            (c"sub-auto", c"exact"),
            (c"audio-display", c"no"),
            (c"volume-max", c"100"),
        ] {
            engine.check(unsafe {
                (api.mpv_set_option_string)(handle, key.as_ptr(), value.as_ptr())
            })?;
        }
        engine.check(unsafe { (api.mpv_initialize)(handle) })?;
        for (name, fmt) in [
            (c"playlist-pos", 4),
            (c"playlist-count", 4),
            (c"pause", FLAG),
            (c"eof-reached", FLAG),
            (c"mute", FLAG),
            (c"time-pos", DOUBLE),
            (c"duration", DOUBLE),
            (c"volume", DOUBLE),
            (c"media-title", STRING),
            (c"video-format", STRING),
        ] {
            engine.check(unsafe { (api.mpv_observe_property)(handle, 0, name.as_ptr(), fmt) })?;
        }
        unsafe { (api.mpv_set_wakeup_callback)(handle, Some(events_ready), null_mut()) };
        Ok(engine)
    }

    fn check(&self, code: i32) -> Result<(), String> {
        if code < 0 {
            Err(unsafe { CStr::from_ptr((self.api.mpv_error_string)(code)) }
                .to_string_lossy()
                .into())
        } else {
            Ok(())
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let parts = args
            .iter()
            .map(|arg| CString::new(*arg))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Invalid argument")?;
        let pointers = parts
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([null()])
            .collect::<Vec<_>>();
        // mpv_command_async copies the null-terminated argument vector.
        self.check(unsafe { (self.api.mpv_command_async)(self.handle, 0, pointers.as_ptr()) })
    }

    pub fn next(&self) -> Option<Update> {
        loop {
            // SAFETY: mpv owns the event and its payload until the next call
            // to mpv_wait_event. Only copy data for the documented type.
            unsafe {
                let event = &*(self.api.mpv_wait_event)(self.handle, 0.0);
                match event.id {
                    0 => return None,
                    5 if event.error < 0 => {
                        return Some(Update::CommandError(self.check(event.error).unwrap_err()));
                    }
                    7 => {
                        let end = &*event.data.cast::<FileEnd>();
                        if let Err(message) = self.check(end.error) {
                            return Some(Update::Error(message));
                        }
                    }
                    8 => return Some(Update::Loaded),
                    21 => return Some(Update::Restarted),
                    22 => {
                        let prop = &*event.data.cast::<Property>();
                        let name = CStr::from_ptr(prop.name).to_bytes();
                        let data = prop.data;
                        let update = match (name, prop.format) {
                            (b"playlist-pos", 4) => Update::Index(*data.cast::<i64>()),
                            (b"playlist-count", 4) => Update::Count(*data.cast::<i64>()),
                            (b"pause", FLAG) => Update::Paused(*data.cast::<i32>() != 0),
                            (b"mute", FLAG) => Update::Muted(*data.cast::<i32>() != 0),
                            (b"eof-reached", FLAG) => Update::Eof(*data.cast::<i32>() != 0),
                            (b"duration", DOUBLE) => Update::Duration(*data.cast::<f64>()),
                            (b"time-pos", DOUBLE) => Update::Time(*data.cast::<f64>()),
                            (b"volume", DOUBLE) => Update::Volume(*data.cast::<f64>()),
                            (b"video-format", _) => Update::Video(prop.format == STRING),
                            (b"media-title", STRING) => Update::Title(
                                CStr::from_ptr(*data.cast::<*const c_char>())
                                    .to_string_lossy()
                                    .into(),
                            ),
                            _ => continue,
                        };
                        return Some(update);
                    }
                    _ => {}
                }
            }
        }
    }

    // Called after GLArea.make_current() at realize time.
    pub fn attach(&self) -> Result<(), String> {
        let mut context = null_mut();
        let mut init = GlInit {
            resolve,
            data: null_mut(),
        };
        let mut params = [
            Param(1, c"opengl".as_ptr().cast_mut().cast()),
            Param(2, (&raw mut init).cast()),
            Param(0, null_mut()),
        ];
        unsafe {
            self.check((self.api.mpv_render_context_create)(
                &mut context,
                self.handle,
                params.as_mut_ptr(),
            ))?;
            self.context.set(context);
            (self.api.mpv_render_context_set_update_callback)(
                context,
                Some(frame_ready),
                null_mut(),
            );
        }
        Ok(())
    }

    // Only during the GLArea render signal with its framebuffer bound.
    pub fn draw(&self) -> Result<(), String> {
        let ctx = self.context.get();
        if ctx.is_null() {
            return Ok(());
        }
        let mut viewport = [0_i32; 4];
        let mut fbo = [0_i32; 4];
        unsafe {
            glGetIntegerv(0x8CA6, &mut fbo[0]); // GL_DRAW_FRAMEBUFFER_BINDING
            glGetIntegerv(0x0BA2, viewport.as_mut_ptr()); // GL_VIEWPORT, in physical pixels
        }
        fbo[1] = viewport[2];
        fbo[2] = viewport[3];
        let mut flip = 1_i32;
        let mut block = 0_i32;
        let mut params = [
            Param(3, fbo.as_mut_ptr().cast()), // mpv_opengl_fbo
            Param(4, (&raw mut flip).cast()),
            Param(12, (&raw mut block).cast()),
            Param(0, null_mut()),
        ];
        self.check(unsafe { (self.api.mpv_render_context_render)(ctx, params.as_mut_ptr()) })?;
        // libmpv leaves the default framebuffer bound. GTK reads from the GLArea FBO.
        unsafe {
            glBindFramebuffer(0x8D40, fbo[0] as u32);
        }
        Ok(())
    }

    // GTK makes the same GL context current before unrealizing the widget.
    pub fn detach(&self) {
        let ctx = self.context.replace(null_mut());
        if !ctx.is_null() {
            unsafe { (self.api.mpv_render_context_free)(ctx) };
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.detach();
        unsafe {
            (self.api.mpv_set_wakeup_callback)(self.handle, None, null_mut());
            (self.api.mpv_terminate_destroy)(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    /// Whether the file plays, or the error.
    fn open(engine: &Engine, words: &[&str]) -> Result<(), String> {
        while engine.next().is_some() {}
        engine.command(words).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            match engine.next() {
                Some(Update::Loaded) => return Ok(()),
                Some(Update::Error(text) | Update::CommandError(text)) => return Err(text),
                Some(_) => {}
                None => thread::sleep(Duration::from_millis(5)),
            }
        }
        panic!("mpv said nothing about {words:?}");
    }

    fn silence() -> Vec<u8> {
        let (rate, size) = (8000_u32, 8000_u32);
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(rate.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend(b"\x01\0\x08\0data");
        wav.extend(size.to_le_bytes());
        wav.resize(wav.len() + size as usize, 128);
        wav
    }

    #[test]
    fn a_local_file_never_leads_to_an_address() {
        let engine = match Engine::new() {
            Err(message) if message.starts_with("Install libmpv2") => {
                eprintln!("Skipped. {message}");
                return;
            }
            engine => engine.unwrap(),
        };
        // No sound may reach the computer that runs the test.
        engine.command(&["set", "ao", "null"]).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/?data=secret", server.local_addr().unwrap());
        let visits = Arc::new(AtomicUsize::new(0));
        let counter = visits.clone();
        thread::spawn(move || {
            // Hanging up at once ends the attempt.
            while server.accept().is_ok() {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        let dir = glib::mkdtemp(glib::tmp_dir().join("player-XXXXXX")).unwrap();
        let real = dir.join("real.wav");
        fs::write(&real, silence()).unwrap();
        let real = real.to_str().unwrap();
        let hls = "#EXTM3U\n#EXT-X-TARGETDURATION:9\n#EXTINF:9,\nADDRESS\n#EXT-X-ENDLIST\n";
        let dash = r#"<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT9S"><Period><AdaptationSet mimeType="video/mp4"><Representation id="1" bandwidth="1"><BaseURL>ADDRESS</BaseURL><SegmentBase indexRange="0-9"/></Representation></AdaptationSet></Period></MPD>"#;
        let mut reached = vec![];
        for (name, text) in [
            ("clip.mp4", "#EXTM3U\nADDRESS\n"),
            ("song.mp3", "[playlist]\nNumberOfEntries=1\nFile1=ADDRESS\n"),
            ("old.mov", "[Reference]\nRef1=ADDRESS\n"),
            ("edit.mkv", "# mpv EDL v0\nADDRESS\n"),
            ("parts.mp4", "ffconcat version 1.0\nfile 'ADDRESS'\n"),
            ("stream.ts", hls),
            ("stream.m3u8", hls),
            ("dash.mp4", dash),
            ("plain.m3u", "ADDRESS\n"),
            ("link.url", "[InternetShortcut]\nURL=ADDRESS\n"),
        ] {
            let path = dir.join(name);
            fs::write(&path, text.replace("ADDRESS", &url)).unwrap();
            let path = path.to_str().unwrap();
            let before = visits.load(Ordering::SeqCst);
            for words in [&["loadfile", path][..], &["sub-add", path]] {
                if words[0] == "sub-add" {
                    open(&engine, &["loadfile", real]).unwrap();
                }
                let result = open(&engine, words);
                thread::sleep(Duration::from_millis(50));
                if result.is_ok() || visits.load(Ordering::SeqCst) > before {
                    reached.push(format!("{} {name}", words[0]));
                }
            }
        }
        assert!(reached.is_empty(), "followed: {reached:?}");
        // Several files, as from Files, still play one after the other.
        open(&engine, &["loadfile", real]).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}

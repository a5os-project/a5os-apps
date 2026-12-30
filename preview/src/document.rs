//! Decoders and pixel operations. Only immutable pixel data crosses to the UI.
use gtk::gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufRotation};
use gtk::{cairo, gdk, glib, prelude::*};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

#[path = "sandbox.rs"]
mod sandbox;
use sandbox::INPUT;

type Result<T> = std::result::Result<T, String>;
pub const MAX_SIDE: i32 = 4096;

#[derive(Clone)]
pub struct Image {
    pub width: i32,
    pub height: i32,
    stride: i32,
    alpha: bool,
    pixels: glib::Bytes,
}

pub struct Frame {
    pub image: Image,
    pub surface: cairo::ImageSurfaceDataOwned,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub enum Edit {
    Rotate,
    Resize(i32),
    Crop(Rect),
    Mark(Rect),
}

impl Image {
    pub fn pixbuf(&self) -> Pixbuf {
        Pixbuf::from_bytes(
            &self.pixels,
            Colorspace::Rgb,
            self.alpha,
            8,
            self.width,
            self.height,
            self.stride,
        )
    }

    // A clipboard provider can outlive the window. Keep only the selected
    // pixels, with no row padding or references to the surrounding document.
    pub fn region(&self, r: Rect) -> Result<Self> {
        if r.x < 0
            || r.y < 0
            || r.width <= 0
            || r.height <= 0
            || r.x > self.width - r.width
            || r.y > self.height - r.height
        {
            return Err("Select an area inside the image.".into());
        }
        let channels = if self.alpha { 4 } else { 3 };
        let stride = r.width * channels;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact((stride * r.height) as usize)
            .map_err(|_| "Cannot allocate the selection.")?;
        for y in r.y..r.y + r.height {
            let start = (y * self.stride + r.x * channels) as usize;
            bytes.extend_from_slice(&self.pixels[start..start + stride as usize]);
        }
        Ok(Self {
            width: r.width,
            height: r.height,
            stride,
            alpha: self.alpha,
            pixels: glib::Bytes::from_owned(bytes),
        })
    }

    pub fn texture(&self) -> gdk::Texture {
        let format = if self.alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        };
        gdk::MemoryTexture::new(
            self.width,
            self.height,
            format,
            &self.pixels,
            self.stride as usize,
        )
        .upcast()
    }

    pub fn edit(&self, edit: Edit) -> Result<Frame> {
        let src = self.pixbuf();
        let dst = match edit {
            Edit::Rotate => src.rotate_simple(PixbufRotation::Clockwise),
            Edit::Resize(width) => {
                let height = (width as f64 * self.height as f64 / self.width as f64).round() as i32;
                if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
                    return Err(format!(
                        "Each side must be between 1 and {MAX_SIDE} pixels."
                    ));
                }
                src.scale_simple(width, height, InterpType::Bilinear)
            }
            Edit::Crop(r) => Some(self.region(r)?.pixbuf()),
            Edit::Mark(r) => {
                let dst = src.copy().ok_or("Cannot allocate the image.")?;
                let t = (self.width.max(self.height) / 250)
                    .clamp(2, 16)
                    .min(r.width)
                    .min(r.height);
                for x in [r.x, r.x + r.width - t] {
                    dst.new_subpixbuf(x, r.y, t, r.height).fill(0xe63c35ff);
                }
                for y in [r.y, r.y + r.height - t] {
                    dst.new_subpixbuf(r.x, y, r.width, t).fill(0xe63c35ff);
                }
                Some(dst)
            }
        };
        frame(dst.ok_or("Cannot allocate the image.")?)
    }

    fn png(&self) -> Result<Vec<u8>> {
        self.pixbuf()
            .save_to_bufferv("png", &[])
            .map_err(|e| e.to_string())
    }

    pub fn export(&self, path: &Path) -> Result<()> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err("Choose a filename ending in .png.".into());
        }
        let bytes = self.png()?;
        let mut file = File::create_new(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "This file already exists. Choose a new name for the copy.".into()
            } else {
                e.to_string()
            }
        })?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())
    }

    pub fn recognize(&self) -> Result<String> {
        let text = self.text()?;
        if text.is_empty() {
            Err("No text was found in the image.".into())
        } else {
            Ok(text)
        }
    }

    /// The recognized text, which is empty for a page without any.
    pub fn text(&self) -> Result<String> {
        let mut command = helper("tesseract", None)?;
        command.args(["stdin", "stdout"]).stdin(Stdio::piped());
        // Temporary OCR input favors throughput over compression ratio.
        let bytes = self
            .pixbuf()
            .save_to_bufferv("png", &[("compression", "1")])
            .map_err(|e| e.to_string())?;
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let mut input = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || input.write_all(&bytes));
        let result = output(
            child,
            1024 * 1024,
            "Text recognition failed. Check Tesseract and its language data.",
        );
        let _ = writer.join();
        Ok(String::from_utf8_lossy(&result?).trim().to_owned())
    }
}

pub fn frame(pixbuf: Pixbuf) -> Result<Frame> {
    let (width, height) = (pixbuf.width(), pixbuf.height());
    let image = Image {
        width,
        height,
        pixels: pixbuf.read_pixel_bytes(),
        alpha: pixbuf.has_alpha(),
        stride: pixbuf.rowstride(),
    };
    // A memory texture converts directly into Cairo's native premultiplied
    // format. Painting a pixbuf via a Cairo context needs another full surface.
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .map_err(|e| e.to_string())?;
    let stride = surface.stride() as usize;
    image
        .texture()
        .download(&mut surface.data().map_err(|e| e.to_string())?, stride);
    Ok(Frame {
        image,
        surface: surface.take_data().map_err(|e| e.to_string())?,
    })
}

fn helper(name: &str, file: Option<&File>) -> Result<Command> {
    file.map(File::try_clone)
        .transpose()
        .and_then(|file| sandbox::command(name, file))
        .map_err(|e| e.to_string())
}

fn output(mut child: std::process::Child, max: u64, message: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(max + 1)
        .read_to_end(&mut bytes);
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() || read.is_err() || bytes.len() as u64 > max {
        if !sandbox::works() {
            return Err(
                "The sandbox for opening files could not start. Nothing was opened.".into(),
            );
        }
        Err(message.into())
    } else {
        Ok(bytes)
    }
}

// Select a raster decoder explicitly. Never pass user filenames to ImageMagick's
// command language, or let its generic reader dispatch to a document delegate.
fn format(h: &[u8]) -> Option<&'static str> {
    match h {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Some("png:/input[0]"),
        [0xff, 0xd8, 0xff, ..] => Some("jpeg:/input[0]"),
        [b'B', b'M', ..] => Some("bmp:/input[0]"),
        _ if h.starts_with(b"GIF87a") || h.starts_with(b"GIF89a") => Some("gif:/input[0]"),
        _ if h.starts_with(b"II*\0") || h.starts_with(b"MM\0*") => Some("tiff:/input[0]"),
        _ if h.starts_with(b"RIFF") && h.get(8..12) == Some(b"WEBP") => Some("webp:/input[0]"),
        _ if h.get(4..8) == Some(b"ftyp")
            && matches!(
                h.get(8..12),
                Some(b"heic" | b"heix" | b"mif1" | b"avif" | b"avis")
            ) =>
        {
            Some("heic:/input[0]")
        }
        _ => None,
    }
}

fn run(command: &mut Command, max: u64, message: &str) -> Result<Vec<u8>> {
    output(command.spawn().map_err(|e| e.to_string())?, max, message)
}

fn page_count(file: &File) -> Result<u32> {
    let error = "Cannot read this PDF. It may be damaged or password protected.";
    let bytes = run(
        helper("pdfinfo", Some(file))?.arg(INPUT),
        1024 * 1024,
        error,
    )?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| line.strip_prefix("Pages:"))
        .find_map(|s| s.trim().parse::<u32>().ok().filter(|n| *n > 0))
        .ok_or(error.into())
}

pub fn load(path: &Path, page: u32, known_pages: Option<u32>) -> Result<(Frame, Option<u32>)> {
    // Serialize decodes to bound peak memory when opening several files at once.
    static DECODE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = DECODE.lock().unwrap_or_else(|e| e.into_inner());
    let metadata = path.metadata().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            "The file could not be found. It may have moved.".to_string()
        }
        std::io::ErrorKind::PermissionDenied => {
            "You do not have permission to read this file.".to_string()
        }
        _ => e.to_string(),
    })?;
    if !metadata.is_file() || metadata.len() > 512 * 1024 * 1024 {
        return Err("Choose a regular file up to 512 MiB.".into());
    }
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut header = [0; 16];
    file.read_exact(&mut header)
        .map_err(|_| "The file is incomplete.")?;
    let mut command;
    let pages;
    if header.starts_with(b"%PDF-") {
        pages = Some(match known_pages {
            Some(count) => count,
            None => page_count(&file)?,
        });
        command = helper("pdftoppm", Some(&file))?;
        command
            .args(["-singlefile", "-scale-to", "2800", "-f", &page.to_string()])
            .arg(INPUT);
    } else {
        pages = None;
        let coder = format(&header).ok_or("Choose a supported image or a PDF.")?;
        command = helper("magick", Some(&file))?;
        command.args([
            "-limit",
            "thread",
            "2",
            "-limit",
            "memory",
            "512MiB",
            "-limit",
            "map",
            "0",
            "-limit",
            "disk",
            "0",
            coder,
            "-auto-orient",
            "-resize",
            &format!("{MAX_SIDE}x{MAX_SIDE}>"),
            "-strip",
            "-colorspace",
            "sRGB",
            "-depth",
            "8",
            "-format",
            "%w %h\n",
            "-write",
            "info:-",
            "rgba:-",
        ]);
    }
    let bytes = run(
        &mut command,
        70 * 1024 * 1024,
        "Cannot render this file. It may be damaged or too large.",
    )?;
    let pixbuf =
        decoder_pixels(bytes, pages.is_some()).ok_or("Invalid image data from decoder.")?;
    Ok((frame(pixbuf)?, pages))
}

// Avoid encoding and then decompressing a full PNG for each preview. Poppler
// emits binary PPM, ImageMagick emits the same dimension line followed by RGBA.
fn decoder_pixels(bytes: Vec<u8>, pdf: bool) -> Option<Pixbuf> {
    let payload = if pdf {
        bytes.strip_prefix(b"P6\n")?
    } else {
        &bytes
    };
    let end = payload.iter().take(24).position(|b| *b == b'\n')?;
    let (w, h) = std::str::from_utf8(&payload[..end]).ok()?.split_once(' ')?;
    let (w, h) = (w.parse::<i32>().ok()?, h.parse::<i32>().ok()?);
    if !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
        return None;
    }
    let pixels = &payload[end + 1..];
    let pixels = if pdf {
        pixels.strip_prefix(b"255\n")?
    } else {
        pixels
    };
    let stride = w * if pdf { 3 } else { 4 };
    if pixels.len() != (stride * h) as usize {
        return None;
    }
    let offset = bytes.len() - pixels.len();
    let data = glib::Bytes::from_bytes(&glib::Bytes::from_owned(bytes), offset..);
    Some(Pixbuf::from_bytes(
        &data,
        Colorspace::Rgb,
        !pdf,
        8,
        w,
        h,
        stride,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn display_surface_matches_pixbuf_paint_for_rgb_and_alpha() {
        // Odd-width RGB rows have padding. Include transparent, translucent
        // and opaque pixels to check Cairo's premultiplied channel values.
        for alpha in [false, true] {
            let pixbuf = Pixbuf::new(Colorspace::Rgb, alpha, 8, 3, 2).unwrap();
            for (x, color) in [0xf0102000, 0x3377bb83, 0x1020f0ff].into_iter().enumerate() {
                pixbuf.new_subpixbuf(x as i32, 0, 1, 2).fill(color);
            }
            let expected = cairo::ImageSurface::create(cairo::Format::ARgb32, 3, 2).unwrap();
            {
                let context = cairo::Context::new(&expected).unwrap();
                context.set_source_pixbuf(&pixbuf, 0., 0.);
                context.paint().unwrap();
            }
            let actual = frame(pixbuf).unwrap();
            assert_eq!(&*actual.surface, &*expected.take_data().unwrap());
        }
    }

    #[test]
    fn decoder_requires_valid_dimensions_and_exact_payload() {
        for data in [
            "",
            "0 1\n",
            "4097 1\n",
            "1 1\na",
            "1 1\nextra",
            "9999999999 1\n",
        ] {
            assert!(decoder_pixels(data.as_bytes().to_vec(), false).is_none());
        }
        assert!(decoder_pixels(b"P6\n1 1\n256\nABC".to_vec(), true).is_none());
    }

    #[test]
    fn selection_is_tightly_packed_and_preserves_every_channel() {
        for (pdf, header, channels) in [(true, "P6\n3 2\n255\n", 3u8), (false, "3 2\n", 4u8)] {
            let mut raw = header.as_bytes().to_vec();
            raw.extend(0..6 * channels);
            let image = frame(decoder_pixels(raw, pdf).unwrap()).unwrap().image;
            let r = Rect {
                x: 1,
                y: 0,
                width: 2,
                height: 2,
            };
            let selection = image.region(r).unwrap();
            let expected: Vec<_> = (channels..3 * channels)
                .chain(4 * channels..6 * channels)
                .collect();
            assert_eq!(selection.pixels.as_ref(), expected);
            assert!(image.region(Rect { x: 2, ..r }).is_err());
            assert!(image.region(Rect { width: 0, ..r }).is_err());
        }
    }

    fn sample() -> Image {
        let pixbuf = Pixbuf::new(Colorspace::Rgb, true, 8, 80, 40).unwrap();
        pixbuf.fill(0xffffffff);
        frame(pixbuf).unwrap().image
    }

    #[test]
    fn raster_edits_preserve_the_source() {
        let image = sample();
        let r = Rect {
            x: 4,
            y: 8,
            width: 40,
            height: 20,
        };
        let marked = image.edit(Edit::Mark(r)).unwrap().image;
        let offset = (8 * image.stride + 4 * 4) as usize;
        assert_eq!(&image.pixels[offset..offset + 4], &[255; 4]);
        assert_eq!(&marked.pixels[offset..offset + 4], &[230, 60, 53, 255]);
        let cropped = marked.edit(Edit::Crop(r)).unwrap().image;
        assert_eq!((cropped.width, cropped.height), (40, 20));
        let rotated = cropped.edit(Edit::Rotate).unwrap().image;
        assert_eq!((rotated.width, rotated.height), (20, 40));
        let small = rotated.edit(Edit::Resize(10)).unwrap().image;
        assert_eq!((small.width, small.height), (10, 20));
        assert!(rotated.edit(Edit::Resize(MAX_SIDE)).is_err());
    }

    #[test]
    fn export_cannot_overwrite_and_round_trips_unusual_names() {
        let dir = glib::mkdtemp(glib::tmp_dir().join("preview-XXXXXX")).unwrap();
        let path = dir.join("a photo [3] %d.png");
        let image = sample();
        image.export(&path).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(
            image
                .edit(Edit::Rotate)
                .unwrap()
                .image
                .export(&path)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(image.export(&dir.join("wrong.jpg")).is_err());
        let (render, count) = load(&path, 1, None).unwrap();
        assert_eq!(
            (render.image.width, render.image.height, count),
            (80, 40, None)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_files_and_non_raster_inputs_fail() {
        let dir = glib::mkdtemp(glib::tmp_dir().join("preview-XXXXXX")).unwrap();
        let path = dir.join("invalid.png");
        for data in [
            "",
            "not a valid image file",
            "%PDF-1.6 invalid document",
            "<svg width='100' height='20'/>",
        ] {
            fs::write(&path, data).unwrap();
            assert!(load(&path, 1, None).is_err());
        }
        assert!(load(&dir, 1, None).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn renders_selected_pdf_page_and_recognizes_text() {
        let dir = glib::mkdtemp(glib::tmp_dir().join("preview-XXXXXX")).unwrap();
        let path = dir.join("Notes.pdf");
        assert!(
            Command::new("/usr/bin/python3")
                .args([
                    "-I",
                    "-c",
                    r#"
import cairo, sys
surface = cairo.PDFSurface(sys.argv[1], 600, 300)
context = cairo.Context(surface)
for word in ("FIRST PAGE", "SECOND PAGE"):
    context.move_to(90, 150)
    context.set_font_size(40)
    context.show_text(word)
    context.show_page()
surface.finish()
"#
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let (_, count) = load(&path, 1, None).unwrap();
        assert_eq!(count, Some(2));
        let (second, _) = load(&path, 2, count).unwrap();
        assert_eq!((second.image.width, second.image.height), (2800, 1400));
        assert!(second.image.recognize().unwrap().contains("SECOND PAGE"));
        fs::remove_dir_all(dir).unwrap();
    }
}

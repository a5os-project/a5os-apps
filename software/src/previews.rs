//! Flathub-generated thumbnails only. One on-demand request per gallery,
//! no redirects, no config files, no persistent browsing history.
use adw::prelude::*;
use gtk::{Align, Orientation::Horizontal, gdk, gio, glib};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    rc::Rc,
};

pub fn allowed(url: &str) -> bool {
    url.strip_prefix("https://dl.flathub.org/media/")
        .is_some_and(|path| {
            path.len() < 512
                && path.ends_with(".png")
                && !path.contains("..")
                && path
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/@_-.".contains(&c))
        })
}

struct Image {
    width: i32,
    height: i32,
    stride: usize,
    pixels: Vec<u8>,
    alpha: bool,
}

fn decode(data: &[u8]) -> Option<Image> {
    if data.len() > 2_097_152 {
        return None;
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_limits(png::Limits {
        bytes: 8 * 1024 * 1024,
    });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let info = decoder.read_header_info().ok()?;
    if info.width > 752 || info.height > 1504 || info.animation_control.is_some() {
        return None;
    }
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut pixels).ok()?;
    let alpha = match frame.color_type {
        png::ColorType::Rgb => false,
        png::ColorType::Rgba => true,
        _ => return None,
    };
    Some(Image {
        width: frame.width as i32,
        height: frame.height as i32,
        stride: frame.line_size,
        pixels,
        alpha,
    })
}

async fn fetch(url: &str, task: &gio::Cancellable) -> Option<gdk::MemoryTexture> {
    if !allowed(url) || task.is_cancelled() {
        return None;
    }
    let args = [
        "curl",
        "--disable",
        "--silent",
        "--fail",
        "--proto",
        "=https",
        "--max-filesize",
        "2097152",
        "--max-time",
        "10",
        "--url",
        url,
    ];
    let process = gio::Subprocess::newv(
        &args.map(OsStr::new),
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .ok()?;
    let child = process.clone();
    let signal = task.connect_cancelled_local(move |_| child.force_exit());
    let result = process.communicate_future(None).await;
    if let Some(signal) = signal {
        task.disconnect_cancelled(signal);
    }
    let data = result.ok()?.0?;
    if !process.is_successful() || task.is_cancelled() {
        return None;
    }
    let image = gio::spawn_blocking(move || decode(&data)).await.ok()??;
    let format = if image.alpha {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    Some(gdk::MemoryTexture::new(
        image.width,
        image.height,
        format,
        &glib::Bytes::from_owned(image.pixels),
        image.stride,
    ))
}

pub struct Gallery {
    pub widget: gtk::Box,
    picture: gtk::Picture,
    number: gtk::Label,
    spinner: gtk::Spinner,
    urls: Vec<String>,
    index: Cell<usize>,
    task: RefCell<gio::Cancellable>,
}

impl Drop for Gallery {
    fn drop(&mut self) {
        self.task.borrow().cancel();
    }
}

impl Gallery {
    pub fn new(urls: &[String], name: &str) -> Rc<Self> {
        let widget = gtk::Box::new(Horizontal, 6);
        let picture = gtk::Picture::builder()
            .alternative_text(format!("{name} screenshot"))
            .content_fit(gtk::ContentFit::Contain)
            .build();
        let frame = gtk::Overlay::builder()
            .height_request(276)
            .hexpand(true)
            .build();
        frame.add_overlay(&picture);
        let spinner = gtk::Spinner::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .width_request(28)
            .height_request(28)
            .build();
        frame.add_overlay(&spinner);
        let number = gtk::Label::builder()
            .halign(Align::Center)
            .valign(Align::End)
            .css_classes(["osd", "caption"])
            .build();
        number.set_visible(urls.len() > 1);
        frame.add_overlay(&number);
        let previous = a5os_ui::button("go-previous-symbolic", "Previous Screenshot");
        let next = a5os_ui::button("go-next-symbolic", "Next Screenshot");
        widget.append(&previous);
        widget.append(&frame);
        widget.append(&next);
        let gallery = Rc::new(Self {
            widget,
            picture,
            number,
            spinner,
            urls: urls.to_vec(),
            index: Cell::new(0),
            task: RefCell::default(),
        });
        for (button, step) in [(previous, urls.len() - 1), (next, 1)] {
            button.set_visible(urls.len() > 1);
            button.set_valign(Align::Center);
            button.connect_clicked(glib::clone!(
                #[weak]
                gallery,
                move |_| {
                    gallery.load((gallery.index.get() + step) % gallery.urls.len());
                }
            ));
        }
        gallery.load(0);
        gallery
    }

    fn load(self: &Rc<Self>, index: usize) {
        let task = gio::Cancellable::new();
        self.task.replace(task.clone()).cancel();
        self.index.set(index);
        self.spinner.set_spinning(true);
        self.number
            .set_label(&format!("  {} / {}  ", index + 1, self.urls.len()));
        let weak = Rc::downgrade(self);
        let url = self.urls[index].clone();
        glib::spawn_future_local(async move {
            let image = fetch(&url, &task).await;
            if let Some(gallery) = weak.upgrade()
                && !task.is_cancelled()
            {
                gallery.spinner.set_spinning(false);
                if let Some(image) = image {
                    gallery.picture.set_paintable(Some(&image));
                } else if gallery.picture.paintable().is_none() {
                    gallery.widget.set_visible(false);
                } else {
                    gallery.number.set_label("  Screenshot unavailable  ");
                }
            }
        });
    }
}

#[test]
fn only_accept_flathub_media_and_bounded_png() {
    assert!(allowed(
        "https://dl.flathub.org/media/a/b/image-1_624x456@1.png"
    ));
    for input in [
        "http://dl.flathub.org/media/x.png",
        "https://dl.flathub.org/media/../x.png",
        "https://dl.flathub.org/media/x.png#evil",
        "https://example.org/media/a.png",
    ] {
        assert!(!allowed(input));
    }
    assert!(decode(b"not an image").is_none());
    let mut buffer = vec![];
    let mut encoder = png::Encoder::new(&mut buffer, 753, 1);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&vec![0; 753 * 3])
        .unwrap();
    assert!(decode(&buffer).is_none());
}

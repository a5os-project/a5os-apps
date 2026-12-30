//! Optional details from Flatpak's own AppStream checkout. Remote refs remain
//! authoritative even if metadata is absent, malformed or out of date.
use crate::model::{Metadata, Scope};
use gtk::{gio, glib, prelude::*};
use quick_xml::{Reader, escape::unescape, events::Event};
use std::{collections::HashMap, io::Read, path::PathBuf};

pub fn root(scope: Scope) -> PathBuf {
    match scope {
        Scope::User => std::env::var_os("FLATPAK_USER_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| glib::user_data_dir().join("flatpak")),
        Scope::System => std::env::var_os("FLATPAK_SYSTEM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/var/lib/flatpak".into()),
    }
}

pub fn active(scope: Scope) -> PathBuf {
    root(scope)
        .join("appstream/flathub")
        .join(std::env::consts::ARCH)
        .join("active")
}

pub fn load(scope: Scope, cancel: &gio::Cancellable) -> Option<HashMap<String, Metadata>> {
    let file = std::fs::File::open(active(scope).join("appstream.xml")).ok()?;
    let mut xml = Vec::new();
    file.take(96 * 1024 * 1024).read_to_end(&mut xml).ok()?;
    parse(&xml, cancel).ok()
}

fn parse(xml: &[u8], cancel: &gio::Cancellable) -> quick_xml::Result<HashMap<String, Metadata>> {
    let mut reader = Reader::from_reader(xml);
    let mut result = HashMap::new();
    let mut info = Metadata::default();
    let mut bundle = String::new();
    let mut developer = false;
    let mut in_release = false;
    let mut thumbnail = None;
    let mut width = 0;
    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => {
                let key = tag.name();
                match key.as_ref() {
                    b"components" | b"component" | b"categories" | b"custom" | b"provides"
                    | b"screenshots" | b"releases" | b"ul" | b"ol" => continue,
                    b"keywords" if tag.try_get_attribute("xml:lang")?.is_none() => continue,
                    b"keyword" | b"mediatype" if tag.try_get_attribute("xml:lang")?.is_none() => (),
                    b"value"
                        if tag.try_get_attribute("key")?.is_some_and(|a| {
                            a.value.as_ref() == b"flathub::verification::verified"
                        }) => {}
                    b"release" if info.release.is_none() && info.notes.is_empty() => {
                        in_release = true;
                        info.release = tag
                            .try_get_attribute("timestamp")?
                            .and_then(|a| std::str::from_utf8(&a.value).ok()?.parse().ok());
                        continue;
                    }
                    b"screenshot" if info.screenshots.len() < 5 => {
                        width = 0;
                        continue;
                    }
                    b"image"
                        if tag
                            .try_get_attribute("type")?
                            .is_some_and(|a| a.value.as_ref() == b"thumbnail") =>
                    {
                        let size = tag
                            .try_get_attribute("width")?
                            .and_then(|a| std::str::from_utf8(&a.value).ok()?.parse::<u32>().ok())
                            .unwrap_or_default();
                        let url = reader.read_text(key)?.decode()?.into_owned();
                        if size > width
                            && (224..=752).contains(&size)
                            && crate::previews::allowed(&url)
                        {
                            width = size;
                            thumbnail = Some(url);
                        }
                        continue;
                    }
                    b"developer" => {
                        developer = true;
                        continue;
                    }
                    b"description"
                        if !developer && tag.try_get_attribute("xml:lang")?.is_none() =>
                    {
                        continue;
                    }
                    b"name" if developer && tag.try_get_attribute("xml:lang")?.is_none() => (),
                    b"p" | b"li"
                        if info.description.len() + info.notes.len() < 64 * 1024
                            && tag.try_get_attribute("xml:lang")?.is_none() => {}
                    b"category" | b"bundle" | b"project_license" | b"developer_name" => (),
                    _ => {
                        reader.read_to_end(key)?;
                        continue;
                    }
                }
                let raw = reader.read_text(key)?;
                let text = raw.decode()?;
                // Plain labels only. Strip inline AppStream emphasis before
                // decoding entities so escaped angle brackets stay visible.
                let plain = text.replace("<em>", "");
                let plain = plain
                    .replace("</em>", "")
                    .replace("<code>", "")
                    .replace("</code>", "");
                let value = unescape(&plain)?
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                match key.as_ref() {
                    b"bundle" => bundle = value,
                    b"project_license" => info.license = value,
                    b"value" => info.verified = value == "true",
                    b"keyword" | b"category" | b"mediatype" => {
                        info.keywords.push(' ');
                        info.keywords.push_str(&value.to_lowercase());
                        if key.as_ref() == b"category" {
                            info.categories.push(value);
                        }
                    }
                    b"p" | b"li" => {
                        let body = if in_release {
                            &mut info.notes
                        } else {
                            &mut info.description
                        };
                        if key.as_ref() == b"li" {
                            body.push_str("\n• ");
                        } else if !body.is_empty() {
                            body.push_str("\n\n");
                        }
                        body.push_str(&value);
                    }
                    _ => info.developer = value,
                }
            }
            Event::End(tag) if tag.name().as_ref() == b"release" => in_release = false,
            Event::End(tag) if tag.name().as_ref() == b"screenshot" => {
                if let Some(url) = thumbnail.take() {
                    info.screenshots.push(url);
                }
            }
            Event::End(tag) if tag.name().as_ref() == b"developer" => developer = false,
            Event::End(tag) if tag.name().as_ref() == b"component" => {
                if cancel.is_cancelled() {
                    break;
                }
                if !bundle.is_empty() {
                    result.insert(std::mem::take(&mut bundle), std::mem::take(&mut info));
                } else {
                    info = Metadata::default();
                }
            }
            _ => (),
        }
    }
    Ok(result)
}

#[test]
fn metadata_is_keyed_by_full_ref_and_keeps_plain_text() {
    let xml = br#"<components><component><name>Test</name>
        <description xml:lang="fr"><p>Ignore</p></description>
        <description><p>Edit &amp; <em>share</em> photos.</p><p>More</p></description>
        <developer><name>Example</name></developer><categories><category>Graphics</category></categories>
        <bundle type="flatpak">app/org.example.Test/x86_64/stable</bundle></component></components>"#;
    let data = parse(xml, &gio::Cancellable::new()).unwrap();
    let info = &data["app/org.example.Test/x86_64/stable"];
    assert_eq!(info.developer, "Example");
    assert_eq!(info.description, "Edit & share photos.\n\nMore");
    assert_eq!(info.categories, ["Graphics"]);
}

#[test]
fn appstream_media_and_first_release_are_scoped_to_the_component() {
    let xml = br#"<components><component><bundle>a</bundle>
        <custom><value key="flathub::verification::verified">true</value></custom>
        <keywords><keyword>Music</keyword></keywords><provides><mediatype>audio/ogg</mediatype></provides>
        <screenshots><screenshot>
        <image type="thumbnail" width="624">https://dl.flathub.org/media/foo/image-1.png</image>
        <image type="thumbnail" width="752">https://evil.example/media/foo/fake.png</image>
        <image type="thumbnail" width="224">https://dl.flathub.org/media/foo/small.png</image>
        </screenshot></screenshots>
        <releases><release timestamp="12345"><description><p>Fixed</p><ul><li>one</li></ul></description></release>
        <release timestamp="11111"><description><p>older</p></description></release></releases>
        </component><component><bundle>b</bundle></component></components>"#;
    let catalog = parse(xml, &gio::Cancellable::new()).unwrap();
    let a = &catalog["a"];
    assert_eq!(a.release, Some(12345));
    assert_eq!(a.notes, "Fixed\n• one");
    assert_eq!(
        a.screenshots,
        ["https://dl.flathub.org/media/foo/image-1.png"]
    );
    assert!(a.verified && !catalog["b"].verified);
    assert!(a.keywords.contains("music") && a.keywords.contains("audio/ogg"));
}

use gtk::{gio, gio::prelude::*, glib};

#[derive(Clone, Default)]
struct Format {
    bom: bool,
    crlf: bool,
}

impl Format {
    fn decode(bytes: &[u8]) -> Result<(Self, String), String> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "Only UTF-8 text is supported. The file was left unchanged.")?;
        if text.contains('\0') {
            return Err("This file contains binary data and cannot be edited as text.".into());
        }
        let bom = text.starts_with('\u{feff}');
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        // Keep mixed line endings untouched. Only normalize uniformly CRLF files.
        let crlf = text.contains("\r\n")
            && text
                .match_indices('\r')
                .all(|(i, _)| text.as_bytes().get(i + 1) == Some(&b'\n'))
            && text
                .match_indices('\n')
                .all(|(i, _)| i > 0 && text.as_bytes()[i - 1] == b'\r');
        Ok((
            Self { bom, crlf },
            if crlf {
                text.replace("\r\n", "\n")
            } else {
                text.into()
            },
        ))
    }

    pub fn encode(&self, text: &str) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(text.len());
        if self.bom {
            bytes.extend_from_slice(b"\xef\xbb\xbf");
        }
        if self.crlf {
            for part in text.split_inclusive('\n') {
                if let Some(line) = part.strip_suffix('\n') {
                    bytes.extend_from_slice(line.strip_suffix('\r').unwrap_or(line).as_bytes());
                    bytes.extend_from_slice(b"\r\n");
                } else {
                    bytes.extend_from_slice(part.as_bytes());
                }
            }
        } else {
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }
}

#[derive(Clone)]
pub struct Document {
    pub file: gio::File,
    format: Format,
    etag: Option<glib::GString>,
}

const CONFLICT: &str = "The file has changed or was removed since you opened it. Use Save As to keep your edits in another file.";

// Never overwrite a file created by another application between the
// destination check and the write.
async fn create(file: &gio::File, data: Vec<u8>) -> Result<Option<glib::GString>, glib::Error> {
    let priority = glib::Priority::DEFAULT;
    let stream = file
        .create_future(gio::FileCreateFlags::NONE, priority)
        .await?;
    let result = stream.write_all_future(data, priority).await;
    stream.close_future(priority).await?;
    match result {
        Err((_, error)) | Ok((_, _, Some(error))) => Err(error),
        Ok(_) => Ok(stream.etag()),
    }
}

async fn info(file: &gio::File) -> Result<gio::FileInfo, glib::Error> {
    file.query_info_future(
        "standard::type,standard::size,etag::value",
        gio::FileQueryInfoFlags::NONE,
        glib::Priority::DEFAULT,
    )
    .await
}

impl Document {
    pub async fn load(file: gio::File) -> Result<(Self, String), String> {
        let metadata = info(&file).await.map_err(|e| e.to_string())?;
        if metadata.file_type() != gio::FileType::Regular {
            return Err("Choose a regular text file.".into());
        }
        if metadata.size() > 32 * 1024 * 1024 {
            return Err("This file exceeds the 32 MiB editing limit.".into());
        }
        let (bytes, etag) = file
            .load_contents_future()
            .await
            .map_err(|e| e.to_string())?;
        let (format, text) = gio::spawn_blocking(move || Format::decode(&bytes))
            .await
            .map_err(|_| "Could not decode the file.")??;
        Ok((Self { file, format, etag }, text))
    }

    pub async fn write(
        current: Option<&Self>,
        file: gio::File,
        text: impl Into<glib::GString>,
    ) -> Result<Self, String> {
        let format = current.map(|d| d.format.clone()).unwrap_or_default();
        let text = text.into();
        let encoding = gio::spawn_blocking(move || {
            let bytes = format.encode(&text);
            (format, bytes)
        });
        let same = current.filter(|d| d.file.equal(&file));
        // Check the destination immediately, while the snapshot is encoded.
        let metadata = info(&file).await;
        let (format, bytes) = encoding
            .await
            .map_err(|_| "Could not encode the document.")?;
        // GIO may create a missing file even with an expected etag. Detect removals
        // explicitly, and also pass the tag to the backend for the write itself.
        let expected = if let Some(doc) = same {
            let tag = doc.etag.as_ref().ok_or(
                "This location cannot verify changes. Use Save As to choose another file.",
            )?;
            if metadata.map_err(|_| CONFLICT)?.etag().as_ref() != Some(tag) {
                return Err(CONFLICT.into());
            }
            Some(tag.clone())
        } else {
            // GtkFileDialog confirms overwriting an existing Save As destination.
            match metadata {
                Ok(info) if info.file_type() == gio::FileType::Regular => info.etag(),
                Ok(_) => return Err("Choose a regular file as the destination.".into()),
                Err(e) if e.matches(gio::IOErrorEnum::NotFound) => {
                    let etag = create(&file, bytes).await.map_err(|e| e.to_string())?;
                    return Ok(Self { file, format, etag });
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        let (_, etag) = file
            .replace_contents_future(
                bytes,
                expected.as_deref(),
                false,
                gio::FileCreateFlags::NONE,
            )
            .await
            .map_err(|(_, e)| {
                if e.matches(gio::IOErrorEnum::WrongEtag) {
                    CONFLICT.into()
                } else {
                    e.to_string()
                }
            })?;
        Ok(Self { file, format, etag })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_utf8_and_line_endings() {
        for input in [
            "",
            "café 🖋\n",
            "\u{feff}a\r\nb\r\n",
            "x\r\ny\nz",
            "a\rb",
            "a\r\r\nb",
            "no newline",
        ] {
            let (format, text) = Format::decode(input.as_bytes()).unwrap();
            assert_eq!(format.encode(&text), input.as_bytes());
        }
        let (dos, _) = Format::decode(b"a\r\nb").unwrap();
        assert_eq!(dos.encode("x\ny\r\nz"), b"x\r\ny\r\nz");
    }

    #[test]
    fn binary_and_invalid_utf8_are_rejected() {
        assert!(Format::decode(b"a\0b").is_err());
        assert!(Format::decode(b"\xff").is_err());
    }

    #[test]
    fn stale_saves_preserve_external_edits_and_deletions() {
        let path = std::env::temp_dir().join(format!("a5os-editor-{}", glib::uuid_string_random()));
        let file = gio::File::for_path(&path);
        glib::MainContext::new().block_on(async {
            let created = Document::write(None, file.clone(), "original")
                .await
                .unwrap();
            assert!(create(&file, b"collision".to_vec()).await.is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
            let saved = Document::write(Some(&created), file.clone(), "second")
                .await
                .unwrap();
            let (loaded, text) = Document::load(file.clone()).await.unwrap();
            assert_eq!(text, "second");
            std::thread::sleep(std::time::Duration::from_millis(5));
            std::fs::write(&path, "outside").unwrap();
            assert!(
                Document::write(Some(&loaded), file.clone(), "draft")
                    .await
                    .is_err()
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "outside");
            std::fs::remove_file(&path).unwrap();
            assert!(Document::write(Some(&saved), file, "draft").await.is_err());
            assert!(!path.exists());
        });
    }
}

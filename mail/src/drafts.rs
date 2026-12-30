//! Private, local drafts. The first line is a versioned JSON index. Raw text
//! and file bytes follow, so listing drafts never decodes the attachments.
mod picker;
pub use picker::show;

use crate::{
    Result,
    message::{Draft, FilePart, LIMIT, MAX_FILES},
};
use gtk::glib;
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const SAVE: &str =
    "Couldn’t save the draft. Check disk space and your data folder, then try again.";
const READ: &str = "Couldn’t read this draft. The local copy was left untouched.";
const INDEX_LIMIT: usize = 1024 * 1024;
const BODY_LIMIT: usize = LIMIT * 4;

pub type Sender = (String, String);

pub struct Snapshot {
    pub sender: Option<Sender>,
    pub draft: Draft,
}

#[derive(Serialize, Deserialize)]
struct Part {
    name: String,
    mime: Option<String>,
    size: usize,
}

#[derive(Serialize, Deserialize)]
struct Index {
    version: u8,
    sender: Option<Sender>,
    draft: Draft,
    body_len: usize,
    parts: Vec<Part>,
}

fn root() -> PathBuf {
    glib::user_data_dir().join("a5os-mail/drafts")
}

#[derive(Clone)]
pub struct Key(PathBuf);

impl Key {
    pub fn new() -> Self {
        Self(root().join(format!("{}.draft", glib::uuid_string_random())))
    }

    pub fn window_name(&self) -> String {
        format!("draft-{}", self.0.file_stem().unwrap().to_string_lossy())
    }

    fn save(&self, snapshot: Snapshot) -> Result<()> {
        let parent = self.0.parent().ok_or(SAVE)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|_| SAVE)?;
        let info = parent.symlink_metadata().map_err(|_| SAVE)?;
        if !info.is_dir() || info.permissions().mode() & 0o077 != 0 {
            return Err(SAVE);
        }
        let Snapshot { sender, draft } = snapshot;
        if draft.text.len() > BODY_LIMIT
            || draft.files.len() > MAX_FILES
            || draft.files.iter().map(|f| f.bytes.len()).sum::<usize>() > LIMIT
        {
            return Err("This draft is too large to save. Reduce the text or attachments.");
        }
        let index = Index {
            version: 1,
            sender,
            body_len: draft.text.len(),
            parts: draft
                .files
                .iter()
                .map(|f| Part {
                    name: f.name.clone(),
                    mime: f.mime.clone(),
                    size: f.bytes.len(),
                })
                .collect(),
            draft,
        };
        let header = serde_json::to_vec(&index).map_err(|_| SAVE)?;
        if header.len() >= INDEX_LIMIT {
            return Err("The draft headers are too large to save.");
        }
        let temp = parent.join(format!(".{}.tmp", glib::uuid_string_random()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|_| SAVE)?;
        let mut commit = || -> std::io::Result<()> {
            file.write_all(&header)?;
            file.write_all(b"\n")?;
            file.write_all(index.draft.text.as_bytes())?;
            for part in &index.draft.files {
                file.write_all(&part.bytes)?;
            }
            file.sync_all()?;
            fs::rename(&temp, &self.0)?;
            File::open(parent)?.sync_all()
        };
        if commit().is_err() {
            let _ = fs::remove_file(temp);
            return Err(SAVE);
        }
        Ok(())
    }

    fn index(&self) -> Result<(Index, BufReader<File>)> {
        let info = self.0.symlink_metadata().map_err(|_| READ)?;
        if !info.is_file() || info.permissions().mode() & 0o077 != 0 {
            return Err(READ);
        }
        let mut reader = BufReader::new(File::open(&self.0).map_err(|_| READ)?);
        let mut header = Vec::new();
        (&mut reader)
            .take(INDEX_LIMIT as u64)
            .read_until(b'\n', &mut header)
            .map_err(|_| READ)?;
        let index: Index = serde_json::from_slice(&header).map_err(|_| READ)?;
        let bytes = index
            .parts
            .iter()
            .try_fold(0usize, |n, f| n.checked_add(f.size))
            .ok_or(READ)?;
        if index.version != 1
            || index.body_len > BODY_LIMIT
            || header.last() != Some(&b'\n')
            || index.parts.len() > MAX_FILES
            || bytes > LIMIT
            || [
                &index.draft.to,
                &index.draft.cc,
                &index.draft.bcc,
                &index.draft.subject,
            ]
            .iter()
            .any(|field| field.contains(['\0', '\r', '\n']))
            || index
                .parts
                .iter()
                .any(|part| part.name.chars().any(crate::message::invisible))
            || index
                .draft
                .reply_id
                .iter()
                .chain(&index.draft.references)
                .any(|id| {
                    !id.starts_with('<')
                        || !id.ends_with('>')
                        || !id.bytes().all(|c| c.is_ascii_graphic())
                })
            || info.len() != (header.len() + index.body_len + bytes) as u64
        {
            return Err(READ);
        }
        Ok((index, reader))
    }

    fn read(&self) -> Result<Snapshot> {
        let (index, mut reader) = self.index()?;
        let mut draft = index.draft;
        let mut bytes = vec![0; index.body_len];
        reader.read_exact(&mut bytes).map_err(|_| READ)?;
        draft.text = String::from_utf8(bytes).map_err(|_| READ)?;
        if draft.text.contains('\0') {
            return Err(READ);
        }
        for part in index.parts {
            let mut bytes = vec![0; part.size];
            reader.read_exact(&mut bytes).map_err(|_| READ)?;
            draft.files.push(FilePart {
                name: part.name,
                mime: part.mime,
                bytes: bytes.into(),
            });
        }
        Ok(Snapshot {
            sender: index.sender,
            draft,
        })
    }

    fn remove(&self) -> Result<()> {
        match fs::remove_file(&self.0) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err("Couldn’t remove the saved draft. Check your data folder permissions."),
        }
    }
}

// A close, discard or successful send can overtake a pending autosave.
// Assign revisions on the GTK thread and serialize commits on workers.
pub struct Writer {
    key: Key,
    next: Cell<u64>,
    applied: Arc<Mutex<u64>>,
}

impl Writer {
    pub fn new(key: Key) -> Self {
        Self {
            key,
            next: Cell::default(),
            applied: Arc::default(),
        }
    }

    pub fn operation(
        &self,
        snapshot: Option<Snapshot>,
    ) -> impl FnOnce() -> Result<()> + Send + 'static {
        let revision = self.next.get() + 1;
        self.next.set(revision);
        let key = self.key.clone();
        let applied = self.applied.clone();
        move || {
            let mut last = applied.lock().map_err(|_| SAVE)?;
            if revision <= *last {
                return Ok(());
            }
            *last = revision;
            match snapshot {
                Some(data) => key.save(data),
                None => key.remove(),
            }
        }
    }
}

struct Entry {
    key: Key,
    subject: String,
    recipient: String,
    modified: std::time::SystemTime,
    files: usize,
}

fn list(root: &Path) -> Result<Vec<Entry>> {
    let entries = match fs::read_dir(root) {
        Ok(d) => d,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("Couldn’t open the local drafts folder. Check its permissions."),
    };
    let mut drafts = vec![];
    for file in entries {
        let file = file.map_err(|_| READ)?;
        let path = file.path();
        if path.extension().is_none_or(|s| s != "draft")
            || !file.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        let key = Key(path);
        let modified = file
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let (subject, recipient, files) = match key.index() {
            Ok((index, _)) => (index.draft.subject, index.draft.to, index.parts.len()),
            Err(_) => ("Unreadable draft".into(), "Open for details".into(), 0),
        };
        drafts.push(Entry {
            key,
            subject,
            recipient,
            modified,
            files,
        });
    }
    drafts.sort_by_key(|draft| std::cmp::Reverse(draft.modified));
    Ok(drafts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(body: &str) -> Snapshot {
        Snapshot {
            sender: Some(("/account/1".into(), "me@example.test".into())),
            draft: Draft {
                to: "unfinished@".into(),
                bcc: "blind@example.test".into(),
                text: body.into(),
                reply_id: Some("<id@test>".into()),
                files: vec![FilePart {
                    name: "résumé.pdf".into(),
                    mime: Some("application/pdf".into()),
                    bytes: Arc::from([0, 255, 17]),
                }],
                ..Draft::default()
            },
        }
    }

    #[test]
    fn private_atomic_draft_with_attachment_and_out_of_order_saves() {
        let dir = std::env::temp_dir().join(glib::uuid_string_random().as_str());
        let key = Key(dir.join("local.draft"));
        let writer = Writer::new(key.clone());
        let late = writer.operation(Some(sample("stale")));
        writer.operation(Some(sample("Hi\nCafé")))().unwrap();
        late().unwrap();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(
            key.0.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        let saved = key.read().unwrap();
        assert_eq!(saved.sender, sample("").sender);
        assert_eq!(saved.draft.text, "Hi\nCafé");
        assert_eq!(saved.draft.to, "unfinished@");
        assert_eq!(saved.draft.bcc, "blind@example.test");
        assert_eq!(saved.draft.reply_id.as_deref(), Some("<id@test>"));
        assert_eq!(&*saved.draft.files[0].bytes, &[0, 255, 17]);
        assert_eq!(
            saved.draft.files[0].mime.as_ref().unwrap(),
            "application/pdf"
        );
        assert_eq!(list(&dir).unwrap().len(), 1);
        let late = writer.operation(Some(sample("resurrected")));
        writer.operation(None)().unwrap();
        late().unwrap();
        assert!(list(&dir).unwrap().is_empty());
        key.save(sample("draft")).unwrap();
        File::options()
            .write(true)
            .open(&key.0)
            .unwrap()
            .set_len(10)
            .unwrap();
        assert!(key.read().is_err() && key.0.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

//! A validated request. Nothing else in the desktop parses agent arguments.
use crate::{ActionId, Caller, Change, Code, Error, Result, Setting, panels, panels::Panel};
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};

pub const MAX_ARGUMENTS: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    FilesSearch { query: String, limit: u32 },
    WindowsList,
    WindowsAttention { id: String },
    WindowsFocus { id: String },
    SettingsOpen { panel: &'static Panel },
    SettingsSet(Change),
    FilesReveal { path: PathBuf },
    AppsLaunch { app: String },
    FilesOpen { path: PathBuf },
    RecognizeText { path: PathBuf, page: u32 },
}

impl Action {
    /// Check who asks before looking at what they ask for.
    pub fn parse(caller: Caller, action: &str, arguments: &str) -> Result<Self> {
        let id = ActionId::for_caller(caller, action)?;
        if arguments.len() > MAX_ARGUMENTS {
            return Err(Error::invalid("The arguments are too long."));
        }
        let value = serde_json::from_str(arguments)
            .map_err(|_| Error::invalid("The arguments are not valid JSON."))?;
        Self::build(caller, id, value)
    }

    pub(crate) fn build(caller: Caller, id: ActionId, arguments: Value) -> Result<Self> {
        let Value::Object(map) = arguments else {
            return Err(Error::invalid("The arguments must be a JSON object."));
        };
        let mut fields = Fields(map);
        let action = match id {
            ActionId::FilesSearch => {
                let query = fields.text("query", 256)?.trim().to_owned();
                if query.chars().count() < 2 {
                    return Err(Error::invalid("query needs at least 2 characters."));
                }
                let limit = fields.number("limit", 1, 24, Some(10))?;
                Self::FilesSearch { query, limit }
            }
            ActionId::WindowsList => Self::WindowsList,
            ActionId::WindowsAttention | ActionId::WindowsFocus => {
                let window = fields.text("id", 40)?;
                if !window_id(caller, &window) {
                    return Err(Error::invalid("id must come from windows.list."));
                }
                match id {
                    ActionId::WindowsFocus => Self::WindowsFocus { id: window },
                    _ => Self::WindowsAttention { id: window },
                }
            }
            ActionId::SettingsOpen => {
                let panel = fields.text("panel", 40)?;
                let panel = panels::ALL
                    .iter()
                    .find(|known| known.id == panel)
                    .ok_or_else(|| Error::invalid("panel is not a page in Settings."))?;
                Self::SettingsOpen { panel }
            }
            ActionId::SettingsSet => {
                let key = fields.text("key", 64)?;
                let setting = Setting::find(&key)
                    .ok_or_else(|| Error::invalid("key is not a setting agents can change."))?;
                let value = setting.value(&fields.take("value")?)?;
                Self::SettingsSet(Change { setting, value })
            }
            ActionId::FilesReveal => Self::FilesReveal {
                path: fields.file("uri")?,
            },
            ActionId::AppsLaunch => {
                let app = fields.text("app", 255)?;
                if !app.ends_with(".desktop") || app.contains('/') {
                    return Err(Error::invalid(
                        "app must be a desktop ID ending in .desktop.",
                    ));
                }
                Self::AppsLaunch { app }
            }
            ActionId::FilesOpen => Self::FilesOpen {
                path: fields.file("uri")?,
            },
            ActionId::RecognizeText => Self::RecognizeText {
                path: fields.file("uri")?,
                page: fields.number("page", 1, 9999, Some(1))?,
            },
        };
        fields.finish()?;
        Ok(action)
    }

    pub fn id(&self) -> ActionId {
        match self {
            Self::FilesSearch { .. } => ActionId::FilesSearch,
            Self::WindowsList => ActionId::WindowsList,
            Self::WindowsAttention { .. } => ActionId::WindowsAttention,
            Self::WindowsFocus { .. } => ActionId::WindowsFocus,
            Self::SettingsOpen { .. } => ActionId::SettingsOpen,
            Self::SettingsSet(_) => ActionId::SettingsSet,
            Self::FilesReveal { .. } => ActionId::FilesReveal,
            Self::AppsLaunch { .. } => ActionId::AppsLaunch,
            Self::FilesOpen { .. } => ActionId::FilesOpen,
            Self::RecognizeText { .. } => ActionId::RecognizeText,
        }
    }

    /// One line in the words of the system, for a plan's review list. It names
    /// an argument only after `plain`.
    pub fn title(&self) -> String {
        match self {
            Self::FilesSearch { query, .. } => format!("Search file names for “{}”", plain(query)),
            Self::WindowsList => "List open windows".into(),
            Self::WindowsAttention { .. } => "Mark a window as needing attention".into(),
            Self::WindowsFocus { .. } => "Switch to a window".into(),
            Self::SettingsOpen { panel } => format!("Open {} in Settings", panel.name),
            Self::SettingsSet(change) => change.title(),
            Self::FilesReveal { path } => format!("Show {} in Files", file_name(path)),
            Self::AppsLaunch { app } => {
                let name = app.strip_suffix(".desktop").unwrap_or(app);
                format!("Open {}", plain(name))
            }
            Self::FilesOpen { path } => format!("Open {}", file_name(path)),
            Self::RecognizeText { path, page } => {
                format!("Read the text on page {page} of {}", file_name(path))
            }
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::FilesReveal { path }
            | Self::FilesOpen { path }
            | Self::RecognizeText { path, .. } => Some(path),
            _ => None,
        }
    }
}

fn file_name(path: &Path) -> String {
    plain(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
}

/// The names of files, apps and devices can hide text or change its order.
/// Make that visible before they become part of a sentence.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}' => '\u{fffd}',
            '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// An agent's ID carries a token from this login. Start's own list was taken
/// moments ago, so its plan uses the bare window number.
fn window_id(caller: Caller, id: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (caller, id.split_once('-')) {
        (Caller::Person, None) => number(id),
        (Caller::Person, Some(_)) | (_, None) => false,
        (_, Some((token, sequence))) => {
            number(sequence)
                && token.len() >= 4
                && token
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        }
    }
}

struct Fields(Map<String, Value>);

impl Fields {
    fn take(&mut self, name: &str) -> Result<Value> {
        self.0
            .remove(name)
            .ok_or_else(|| Error::invalid(format!("{name} is missing.")))
    }

    fn text(&mut self, name: &str, max: usize) -> Result<String> {
        let Value::String(text) = self.take(name)? else {
            return Err(Error::invalid(format!("{name} must be text.")));
        };
        if text.is_empty() || text.chars().count() > max {
            return Err(Error::invalid(format!(
                "{name} must have 1 to {max} characters."
            )));
        }
        if text.chars().any(char::is_control) {
            return Err(Error::invalid(format!(
                "{name} must not contain control characters."
            )));
        }
        Ok(text)
    }

    fn number(&mut self, name: &str, min: u32, max: u32, default: Option<u32>) -> Result<u32> {
        match (self.0.remove(name), default) {
            (None, Some(value)) => Some(value),
            (value, _) => value
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (min..=max).contains(n)),
        }
        .ok_or_else(|| Error::invalid(format!("{name} must be an integer from {min} to {max}.")))
    }

    fn file(&mut self, name: &str) -> Result<PathBuf> {
        let uri = self.text(name, 4096)?;
        file_path(&uri).ok_or_else(|| {
            Error::invalid(format!(
                "{name} must be a file:/// address on this computer."
            ))
        })
    }

    fn finish(self) -> Result<()> {
        match self.0.keys().next() {
            None => Ok(()),
            Some(name) if name.len() <= 40 && !name.chars().any(char::is_control) => {
                Err(Error::invalid(format!("Unknown field: {name}.")))
            }
            Some(_) => Err(Error::invalid("Unknown field.")),
        }
    }
}

/// The path in a local file URI. It must read the same to every program, so
/// refuse relative parts, control characters and names that are not UTF-8.
/// The broker still resolves links and checks that it is inside the home folder.
pub fn file_path(uri: &str) -> Option<PathBuf> {
    let text = uri.strip_prefix("file://")?;
    if !text.starts_with('/') || text.contains(['?', '#']) {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        if *first == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    if path.chars().any(char::is_control) || path.split('/').any(|part| part == ".") {
        return None;
    }
    let path = PathBuf::from(path);
    path.components()
        .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
        .then_some(path)
}

pub(crate) fn refused(id: ActionId, caller: Caller) -> Error {
    match caller {
        Caller::Program | Caller::Workspace if id == ActionId::WindowsFocus => Error::new(
            Code::Denied,
            "Agents cannot switch windows. Use windows.attention to ask the user to look at one.",
        ),
        Caller::Program => Error::new(
            Code::Denied,
            format!(
                "{} is only available to agents in a sandboxed workspace.",
                id.id()
            ),
        ),
        _ => Error::new(Code::Denied, format!("{} is not available here.", id.id())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(action: &str, arguments: Value) -> Result<Action> {
        Action::parse(Caller::Workspace, action, &arguments.to_string())
    }

    #[test]
    fn valid_requests() {
        assert_eq!(
            parse("files.search", json!({"query": " invoice "})).unwrap(),
            Action::FilesSearch {
                query: "invoice".into(),
                limit: 10
            }
        );
        assert_eq!(parse("windows.list", json!({})), Ok(Action::WindowsList));
        assert!(parse("windows.attention", json!({"id": "k3f9-42"})).is_ok());
        assert_eq!(
            parse("settings.open", json!({"panel": "bluetooth"}))
                .unwrap()
                .title(),
            "Open Bluetooth in Settings"
        );
        let open = parse(
            "files.open",
            json!({"uri": "file:///home/a/Invoice%20%E2%84%961.pdf"}),
        )
        .unwrap();
        assert_eq!(open.title(), "Open Invoice №1.pdf");
        assert_eq!(open.path(), Some(Path::new("/home/a/Invoice №1.pdf")));
        assert_eq!(
            parse("apps.launch", json!({"app": "org.a5os.Editor.desktop"}))
                .unwrap()
                .title(),
            "Open org.a5os.Editor"
        );
    }

    #[test]
    fn titles_show_disguised_names() {
        let open = parse(
            "files.open",
            json!({"uri": "file:///home/a/x%E2%80%AEfdp.txt"}),
        );
        assert_eq!(open.unwrap().title(), "Open x\u{fffd}fdp.txt");
        assert_eq!(plain("a\nb\u{2066}c🧑\u{200d}💻"), "a�b�c🧑\u{200d}💻");
    }

    #[test]
    fn malformed_requests_never_echo_long_values() {
        let long = "x".repeat(5000);
        for (action, arguments) in [
            ("files.search", json!({})),
            ("files.search", json!({"query": "a"})),
            ("files.search", json!({"query": 12})),
            ("files.search", json!({"query": "a\nb"})),
            ("files.search", json!({"query": long})),
            ("files.search", json!({"query": "ab", "limit": 0})),
            ("files.search", json!({"query": "ab", "limit": 25})),
            ("files.search", json!({"query": "ab", "limit": "5"})),
            ("files.search", json!({"query": "ab", "hidden": true})),
            (
                "files.search",
                json!({"query": "ab", (long.as_str()): true}),
            ),
            ("windows.list", json!({"all": true})),
            ("windows.list", json!([])),
            ("windows.attention", json!({"id": "42"})),
            ("windows.attention", json!({"id": "k3f9-"})),
            ("windows.attention", json!({"id": "K3F9-42"})),
            ("settings.open", json!({"panel": "wifi"})),
            ("settings.open", json!({"panel": "--help"})),
            (
                "settings.set",
                json!({"key": "screen.lock", "value": false}),
            ),
            ("settings.set", json!({"key": "dock.position"})),
            (
                "settings.set",
                json!({"key": "dock.position", "value": long}),
            ),
            ("apps.launch", json!({"app": "../x.desktop"})),
            ("apps.launch", json!({"app": "sh"})),
        ] {
            let error = parse(action, arguments).unwrap_err();
            assert_eq!(error.code, Code::InvalidArguments);
            assert!(error.message.len() < 160, "{}", error.message);
        }
        let big = json!({"query": "x".repeat(MAX_ARGUMENTS)}).to_string();
        for text in [big.as_str(), "", "{", "null", "{\"query\":\"ab\"} {}"] {
            let error = Action::parse(Caller::Program, "files.search", text).unwrap_err();
            assert_eq!(error.code, Code::InvalidArguments);
        }
    }

    #[test]
    fn excluded_actions_do_not_exist() {
        for name in ["power.off", "files.delete", "shell.run", "", "Files.Search"] {
            for caller in [Caller::Program, Caller::Workspace, Caller::Person] {
                let error = Action::parse(caller, name, "{}").unwrap_err();
                assert_eq!(error.code, Code::UnknownAction);
            }
        }
    }

    #[test]
    fn window_ids_depend_on_the_caller() {
        let accepts = |caller, action: &str, id: &str| {
            Action::parse(caller, action, &json!({ "id": id }).to_string()).is_ok()
        };
        assert!(accepts(Caller::Person, "windows.focus", "42"));
        assert!(!accepts(Caller::Person, "windows.focus", "k3f9-42"));
        for caller in [Caller::Program, Caller::Workspace] {
            assert!(!accepts(caller, "windows.attention", "42"));
            assert!(accepts(caller, "windows.attention", "k3f9-42"));
            assert!(!accepts(caller, "windows.focus", "k3f9-42"));
        }
    }

    #[test]
    fn file_uris_are_local_and_plain() {
        assert_eq!(
            file_path("file:///home/a/x%25y"),
            Some("/home/a/x%y".into())
        );
        for uri in [
            "/home/a/x",
            "file://server/x",
            "file:x",
            "http:///x",
            "FILE:///x",
            "file:///home/a/../b",
            "file:///home/a/%2e%2e/b",
            "file:///home/a/%2E/b",
            "file:///home/a%00b",
            "file:///home/a%0Ab",
            "file:///home/%ff",
            "file:///home/%+1",
            "file:///home/%4",
            "file:///home/a?x=1",
            "file:///home/a#x",
            "file://",
        ] {
            assert_eq!(file_path(uri), None, "{uri}");
        }
    }
}

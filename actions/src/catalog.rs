//! The catalog. An action that is not listed here does not exist for an agent.
use crate::{Code, Error, Result, SETTINGS, action::refused, panels};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionId {
    FilesSearch,
    WindowsList,
    WindowsAttention,
    WindowsFocus,
    SettingsOpen,
    SettingsSet,
    FilesReveal,
    AppsLaunch,
    FilesOpen,
    RecognizeText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Returns information and changes nothing. Asks once per client and scope.
    Read,
    /// Visible and trivially undone. Asks like `Read`.
    Navigate,
    /// Alters a setting or hands a file to an app. Asks every time.
    Change,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// An MCP client outside a sandbox. Its name is only a claim.
    Program,
    /// A sandboxed workspace that the broker checked with systemd.
    Workspace,
    /// A plan the person approved in Start.
    Person,
}

impl ActionId {
    pub const ALL: [Self; 10] = [
        Self::FilesSearch,
        Self::WindowsList,
        Self::WindowsAttention,
        Self::WindowsFocus,
        Self::SettingsOpen,
        Self::SettingsSet,
        Self::FilesReveal,
        Self::AppsLaunch,
        Self::FilesOpen,
        Self::RecognizeText,
    ];

    /// The one rule about who may ask for what. The broker enforces it, and
    /// the MCP server and Ask use it to decide what to offer.
    ///
    /// A program outside a sandbox gets no action that changes the desktop.
    /// Nothing stops it from reaching the desktop another way, so a prompt
    /// would suggest a protection that is not there.
    ///
    /// No agent moves the keyboard focus. A window that takes it in a pause
    /// could catch a password. An agent may only mark a window.
    pub fn allowed(self, caller: Caller) -> bool {
        match (self, caller) {
            (Self::WindowsFocus, _) => caller == Caller::Person,
            // Ask sends one request. Nothing could use what the last two return.
            (Self::WindowsAttention | Self::WindowsList | Self::RecognizeText, Caller::Person) => {
                false
            }
            (_, Caller::Program) => self.tier() != Tier::Change,
            (_, Caller::Workspace | Caller::Person) => true,
        }
    }

    pub(crate) fn for_caller(caller: Caller, name: &str) -> Result<Self> {
        let id = Self::from_id(name)
            .ok_or_else(|| Error::new(Code::UnknownAction, "There is no such desktop action."))?;
        if id.allowed(caller) {
            Ok(id)
        } else {
            Err(refused(id, caller))
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::FilesSearch => "files.search",
            Self::WindowsList => "windows.list",
            Self::WindowsAttention => "windows.attention",
            Self::WindowsFocus => "windows.focus",
            Self::SettingsOpen => "settings.open",
            Self::SettingsSet => "settings.set",
            Self::FilesReveal => "files.reveal",
            Self::AppsLaunch => "apps.launch",
            Self::FilesOpen => "files.open",
            Self::RecognizeText => "documents.recognize_text",
        }
    }

    pub fn from_id(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == name)
    }

    /// MCP tool names cannot contain dots in every client.
    pub fn tool(self) -> String {
        self.id().replace('.', "_")
    }

    pub fn from_tool(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.tool() == name)
    }

    pub fn tier(self) -> Tier {
        match self {
            Self::FilesSearch | Self::WindowsList | Self::RecognizeText => Tier::Read,
            Self::WindowsAttention
            | Self::WindowsFocus
            | Self::SettingsOpen
            | Self::FilesReveal
            | Self::AppsLaunch => Tier::Navigate,
            Self::SettingsSet | Self::FilesOpen => Tier::Change,
        }
    }

    /// What a remembered permission covers, or `None` to ask every time. A
    /// new action needs a new scope, so an upgrade never widens an old one.
    /// The broker adds the folder to `documents.text`.
    ///
    /// `windows` once covered switching windows too. It must never do so again,
    /// because people have saved it. `windows.focus` has no scope, since only
    /// a plan that the person approved may use it.
    pub fn scope(self) -> Option<&'static str> {
        match self {
            Self::FilesSearch => Some("files.names"),
            Self::WindowsList => Some("windows"),
            Self::WindowsAttention => Some("windows.attention"),
            Self::SettingsOpen => Some("settings.open"),
            Self::FilesReveal => Some("files.reveal"),
            Self::AppsLaunch => Some("apps.launch"),
            Self::RecognizeText => Some("documents.text"),
            Self::WindowsFocus | Self::SettingsSet | Self::FilesOpen => None,
        }
    }

    /// Time to act, without the time a person takes to answer.
    pub fn deadline(self) -> Duration {
        Duration::from_secs(match self {
            Self::WindowsList | Self::WindowsAttention => 2,
            Self::FilesSearch | Self::SettingsSet => 3,
            Self::WindowsFocus
            | Self::SettingsOpen
            | Self::FilesReveal
            | Self::AppsLaunch
            | Self::FilesOpen => 8,
            Self::RecognizeText => 75,
        })
    }

    /// Whether it shows a window. For an agent, that window stays behind.
    fn opens(self) -> bool {
        matches!(
            self,
            Self::SettingsOpen | Self::FilesReveal | Self::AppsLaunch | Self::FilesOpen
        )
    }

    /// What an agent reads.
    fn tool_description(self) -> String {
        let text = match self {
            Self::AppsLaunch => "Open an installed app.".into(),
            _ => self.description(),
        };
        if self.opens() {
            format!(
                "{text} The window never takes the keyboard. If it is not in view, it is marked as needing attention."
            )
        } else {
            text
        }
    }

    /// Written for a model, about a step in a plan that a person approves.
    pub fn description(self) -> String {
        match self {
            Self::FilesSearch => "Search file and folder names in the user's home folder. Does not read contents.".into(),
            Self::WindowsList => "List open windows on the user's desktop, most recently used first.".into(),
            Self::WindowsAttention => "Ask the user to look at a window, using an id from windows_list. Marks it as needing attention. Never switches to it.".into(),
            Self::WindowsFocus => "Switch to an open window.".into(),
            Self::SettingsOpen => "Open a page of A5OS Settings. Changes nothing.".into(),
            Self::SettingsSet => {
                let keys: Vec<_> = SETTINGS
                    .iter()
                    .map(|setting| format!("{}: {}", setting.key, setting.accepts()))
                    .collect();
                format!(
                    "Change one desktop setting. The user confirms every change and can undo it. Keys and values: {}.",
                    keys.join("; ")
                )
            }
            Self::FilesReveal => "Show a file or folder from the user's home folder in the file manager.".into(),
            Self::AppsLaunch => "Open an installed app, or switch to it if it is running.".into(),
            Self::FilesOpen => "Open a file from the user's home folder in its default app. The user confirms every time. Refuses programs, scripts, launchers, packages, web pages and SVG files.".into(),
            Self::RecognizeText => "Recognize the text on one page of a PDF or image in the user's home folder.".into(),
        }
    }

    /// JSON Schema for the arguments. Without `oneOf`, which some clients drop.
    pub fn schema(self) -> Value {
        let uri =
            || json!({"type": "string", "maxLength": 4096, "description": "A file:/// address"});
        let (properties, required) = match self {
            Self::FilesSearch => (
                json!({
                    "query": {"type": "string", "minLength": 2, "maxLength": 256},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 24}
                }),
                vec!["query"],
            ),
            Self::WindowsList => (json!({}), vec![]),
            Self::WindowsAttention | Self::WindowsFocus => (
                json!({"id": {"type": "string", "maxLength": 40}}),
                vec!["id"],
            ),
            Self::SettingsOpen => {
                let panels: Vec<_> = panels::ALL.iter().map(|panel| panel.id).collect();
                (
                    json!({"panel": {"type": "string", "enum": panels}}),
                    vec!["panel"],
                )
            }
            Self::SettingsSet => {
                let keys: Vec<_> = SETTINGS.iter().map(|setting| setting.key).collect();
                (
                    json!({
                        "key": {"type": "string", "enum": keys},
                        "value": {"type": ["boolean", "integer", "string"]}
                    }),
                    vec!["key", "value"],
                )
            }
            Self::FilesReveal | Self::FilesOpen => (json!({"uri": uri()}), vec!["uri"]),
            Self::AppsLaunch => (
                json!({"app": {"type": "string", "maxLength": 255, "description": "A desktop ID such as org.a5os.Calculator.desktop"}}),
                vec!["app"],
            ),
            Self::RecognizeText => (
                json!({"uri": uri(), "page": {"type": "integer", "minimum": 1, "maximum": 9999}}),
                vec!["uri"],
            ),
        };
        let mut schema =
            json!({"type": "object", "additionalProperties": false, "properties": properties});
        if !required.is_empty() {
            schema["required"] = json!(required);
        }
        schema
    }
}

/// The MCP tool list for one kind of caller.
pub fn tools(caller: Caller) -> Value {
    ActionId::ALL
        .into_iter()
        .filter(|action| action.allowed(caller))
        .map(|action| {
            json!({
                "name": action.tool(),
                "description": action.tool_description(),
                "inputSchema": action.schema(),
            })
        })
        .collect()
}

/// What a remembered permission allows, for the prompt and for Settings.
pub fn scope_title(scope: &str) -> String {
    match scope.split_once(':') {
        Some(("documents.text", folder)) => return format!("Read text in files in {folder}"),
        Some(_) => return "Unknown permission".into(),
        None => {}
    }
    match scope {
        "files.names" => "Search file names in your home folder",
        "windows" => "See open windows and their titles",
        "windows.attention" => "Mark windows as needing your attention",
        "settings.open" => "Open pages in Settings",
        "files.reveal" => "Show files in the file manager",
        "apps.launch" => "Open apps",
        // Saved by a newer version.
        _ => "Unknown permission",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel list belongs to Settings, so the golden file leaves it out.
    fn golden(caller: Caller, expected: &str) {
        let mut list = tools(caller);
        for tool in list.as_array_mut().unwrap() {
            if tool["name"] == "settings_open" {
                let ids: Vec<_> = panels::ALL.iter().map(|panel| panel.id).collect();
                let slot = &mut tool["inputSchema"]["properties"]["panel"]["enum"];
                assert_eq!(*slot, json!(ids));
                *slot = json!(["…"]);
            }
        }
        let expected: Value = serde_json::from_str(expected).unwrap();
        assert_eq!(list, expected, "{list:#}");
    }

    #[test]
    fn golden_tool_lists() {
        golden(Caller::Program, include_str!("../tests/program.json"));
        golden(Caller::Workspace, include_str!("../tests/workspace.json"));
    }

    #[test]
    fn programs_outside_a_sandbox_change_nothing() {
        let refused: Vec<_> = ActionId::ALL
            .into_iter()
            .filter(|action| !action.allowed(Caller::Program))
            .map(ActionId::id)
            .collect();
        assert_eq!(refused, ["windows.focus", "settings.set", "files.open"]);
        for name in refused {
            let error = ActionId::for_caller(Caller::Program, name).unwrap_err();
            assert_eq!(error.code, Code::Denied);
            assert!(ActionId::for_caller(Caller::Person, name).is_ok());
        }
        for name in ["settings.set", "files.open"] {
            assert!(ActionId::for_caller(Caller::Workspace, name).is_ok());
        }
    }

    #[test]
    fn no_agent_moves_the_focus() {
        let focus = ActionId::WindowsFocus;
        for caller in [Caller::Program, Caller::Workspace] {
            let error = ActionId::for_caller(caller, "windows.focus").unwrap_err();
            assert_eq!(error.code, Code::Denied);
            assert!(error.message.contains("windows.attention"));
            assert!(ActionId::WindowsAttention.allowed(caller));
            let list = tools(caller).to_string();
            assert!(
                !list.contains("windows_focus") && !list.to_lowercase().contains("switch to it if")
            );
        }
        assert!(focus.allowed(Caller::Person));
        assert!(!ActionId::WindowsAttention.allowed(Caller::Person));
        // People have saved `windows`. It may cover only the list from now on.
        let covered: Vec<_> = ActionId::ALL
            .into_iter()
            .filter(|action| action.scope() == Some("windows"))
            .collect();
        assert_eq!(covered, [ActionId::WindowsList]);
    }

    #[test]
    fn only_changes_ask_every_time() {
        for action in ActionId::ALL {
            // A plan that the person approved needs no saved permission.
            let agents = action.allowed(Caller::Workspace);
            let every_time = action.tier() == Tier::Change || !agents;
            assert_eq!(action.scope().is_none(), every_time);
            assert_eq!(ActionId::from_id(action.id()), Some(action));
            assert_eq!(ActionId::from_tool(&action.tool()), Some(action));
            if let Some(scope) = action.scope().filter(|s| *s != "documents.text") {
                assert_ne!(scope_title(scope), "Unknown permission");
            }
        }
        assert_eq!(
            scope_title("documents.text:/home/a/B:c"),
            "Read text in files in /home/a/B:c"
        );
        assert_eq!(scope_title("windows:x"), "Unknown permission");
    }
}

//! Who a call says it comes from. A label is only a claim. The broker checks a
//! workspace against systemd before it believes the name.
use crate::{Error, Result};
use std::fmt;

/// Stands in for a client in the list of changes, for plans approved in Start.
pub const PERSON: &str = "person";
const MAX_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Client {
    Label(String),
    Workspace(String),
}

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_')
}

fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && name.chars().all(allowed) && name.trim() == name
}

impl Client {
    /// Make a label from a name that an MCP client chose freely.
    pub fn from_name(name: &str) -> Self {
        let name: String = name.chars().filter(|c| allowed(*c)).collect();
        let name: String = name.trim().chars().take(MAX_NAME).collect();
        let name = name.trim_end();
        Self::Label(if name.is_empty() { "unnamed" } else { name }.into())
    }

    pub fn parse(text: &str) -> Result<Self> {
        let client = match text.split_once(':') {
            Some(("label", name)) if valid_name(name) => Self::Label(name.into()),
            Some(("workspace", name)) if valid_name(name) => Self::Workspace(name.into()),
            _ => return Err(Error::invalid("Invalid client name.")),
        };
        Ok(client)
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Label(name) | Self::Workspace(name) => name,
        }
    }
}

impl fmt::Display for Client {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Label(name) => write!(f, "label:{name}"),
            Self::Workspace(name) => write!(f, "workspace:{name}"),
        }
    }
}

/// A caller names its own request so that it can cancel it.
pub fn valid_request(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_and_short() {
        for text in [
            "label:claude",
            "workspace:ui-tests",
            "label:Claude Code 2.1",
        ] {
            assert_eq!(Client::parse(text).unwrap().to_string(), text);
        }
        for text in [
            "",
            "claude",
            "label:",
            "label: x",
            "label:a\nb",
            "label:a:b",
            "root:x",
            "label:\u{202e}x",
            &format!("label:{}", "x".repeat(41)),
        ] {
            assert!(Client::parse(text).is_err(), "{text:?}");
        }
        assert_eq!(
            Client::from_name("  “claude”\n<b> ").to_string(),
            "label:claudeb"
        );
        assert_eq!(Client::from_name("日本").to_string(), "label:unnamed");
        for name in [&"x ".repeat(60), "a5os/agent:1"] {
            assert!(Client::parse(&Client::from_name(name).to_string()).is_ok());
        }
    }

    #[test]
    fn request_ids() {
        assert!(valid_request("mcp-1_A"));
        for id in ["", "a b", "a/b", &"x".repeat(65)] {
            assert!(!valid_request(id));
        }
    }
}

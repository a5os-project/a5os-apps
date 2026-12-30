//! Supported AI clients. Read by Settings, Lumen and the sandbox. No GTK.
//!
//! ```no_run
//! use a5os_clients::{Catalog, Host};
//!
//! let host = Host::current();
//! let catalog = Catalog::load(&host).unwrap();
//! let client = catalog.client("claude").unwrap();
//! if let Some(program) = host.find(client) {
//!     println!("{:?} {:?}", program.path, host.signed_in(client, &program));
//! }
//! ```
//!
//! Functions on [`Host`] that run a client block for up to [`Host::timeout`]
//! per command. Call them from a worker thread.
mod ask;
mod connect;
mod detect;
mod sandbox;
#[cfg(test)]
mod tests;

pub use ask::{Command, Request, RequestFiles, Unavailable};
pub use connect::{Connection, Link, PLUGINS, Plan};
pub use detect::{Failure, Host, Origin, Program, Version};
pub use sandbox::SANDBOX;

use serde::Deserialize;
use std::collections::BTreeMap;

/// The catalog format this crate understands.
pub const FORMAT: u64 = 1;

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    servers: BTreeMap<String, Vec<String>>,
    pub clients: Vec<Client>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogError {
    /// Written for a newer A5OS. Ask the person to update.
    Newer,
    Unreadable,
}

impl Catalog {
    /// Commands in the catalog run as the user, so there is no override in the
    /// home directory or the environment.
    pub fn load(host: &Host) -> Result<Self, CatalogError> {
        std::fs::read_to_string(host.usr.join("share/a5os/agents/clients.json"))
            .map_err(|_| CatalogError::Unreadable)
            .and_then(|text| Self::parse(&text))
    }

    pub fn parse(text: &str) -> Result<Self, CatalogError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| CatalogError::Unreadable)?;
        match value["version"].as_u64() {
            Some(FORMAT) => serde_json::from_value(value).map_err(|_| CatalogError::Unreadable),
            Some(newer) if newer > FORMAT => Err(CatalogError::Newer),
            _ => Err(CatalogError::Unreadable),
        }
    }

    pub fn client(&self, id: &str) -> Option<&Client> {
        self.clients.iter().find(|client| client.id == id)
    }

    /// The command a client should start for one of our MCP servers.
    pub fn server(&self, name: &str, client: &Client) -> Option<Vec<String>> {
        Some(expand(
            self.servers.get(name)?,
            &[("{id}", std::slice::from_ref(&client.id))],
        ))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub program: String,
    /// The oldest version checked against this catalog.
    pub minimum: Version,
    pub source: Source,
    pub vendor: Option<Vendor>,
    #[serde(default)]
    pub launch_env: BTreeMap<String, String>,
    pub state: State,
    pub auth: Auth,
    mcp: Mcp,
    pub hooks: Option<Hooks>,
    pub ask: Option<Ask>,
    pub sandbox: Option<Sandbox>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    pub npm: String,
    pub channel: String,
    pub scripts: bool,
}

/// Where the vendor's own installer puts the client, and how that copy updates.
#[derive(Debug, Clone, Deserialize)]
pub struct Vendor {
    pub path: String,
    pub update: Vec<String>,
}

/// The client's own folders. The sandbox never mounts them.
#[derive(Debug, Clone, Deserialize)]
pub struct State {
    pub env: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Auth {
    pub login: Vec<String>,
    pub logout: Vec<String>,
    status: Vec<String>,
    signed_in: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Mcp {
    get: Vec<String>,
    format: McpFormat,
    add: Vec<String>,
    remove: Vec<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum McpFormat {
    ClaudeText,
    CodexJson,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Hooks {
    list: Vec<String>,
    add: Vec<Vec<String>>,
    /// Undoes `add` in reverse order.
    remove: Vec<Vec<String>>,
    /// What the person types in the client to approve the hooks, if it asks.
    pub review: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ask {
    input: AskInput,
    args: Vec<String>,
    pub format: AskFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum AskInput {
    Stdin,
    StdinWithInstructions,
}

/// How to read the reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AskFormat {
    /// Claude Code's `stream-json` events on standard output.
    ClaudeStream,
    /// The last message, in the file passed as [`RequestFiles::output`].
    CodexFile,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sandbox {
    pub hosts: Vec<String>,
    /// Also allowed while the person signs in.
    pub login_hosts: Vec<String>,
    /// For interactive workspaces. Never combined with the Ask options.
    pub args: Vec<String>,
    pub credential: Credential,
    pub revoke: Option<Revoke>,
}

/// How a person ends the sandbox sign-in at the provider. Removing it here
/// deletes only the copy on this computer.
#[derive(Debug, Clone, Deserialize)]
pub struct Revoke {
    /// Whole sentences.
    pub how: String,
    /// The provider's own instructions.
    pub page: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Credential {
    /// `login` prints a token that the client reads from `env`.
    Token { login: Vec<String>, env: String },
    /// `login` writes `path` below the client's state folder.
    File { login: Vec<String>, path: String },
}

/// Placeholders are whole arguments. One can stand for several, and nothing
/// is ever substituted inside an argument or passed to a shell.
fn expand(template: &[String], values: &[(&str, &[String])]) -> Vec<String> {
    template
        .iter()
        .flat_map(
            |arg| match values.iter().find(|(name, _)| name == arg).map(|v| v.1) {
                Some(value) => value,
                None => std::slice::from_ref(arg),
            },
        )
        .cloned()
        .collect()
}

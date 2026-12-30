//! Connect a client through its own commands. Read the entry first, change it
//! only while it is ours, and read it again afterwards.
use crate::{Catalog, Client, Failure, Host, McpFormat, Program, detect::Output, expand};
use serde_json::Value;
use std::path::Path;

/// The local marketplace with the hooks plugin.
pub const PLUGINS: &str = "/usr/share/a5os/agents/plugins";
const PLUGIN: &str = "a5os-state@a5os";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link<'a> {
    /// An MCP server from the catalog, by name.
    Server(&'a str),
    /// The hooks plugin that reports activity.
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Off,
    On,
    /// An entry with our name that Settings did not write. Never touch it.
    Changed,
}

/// Arguments for the client's own program, one list per command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub add: Vec<Vec<String>>,
    /// Undoes `add` in reverse order.
    pub remove: Vec<Vec<String>>,
}

impl Client {
    /// `None` if the client does not support this connection.
    pub fn plan(&self, catalog: &Catalog, link: Link) -> Option<Plan> {
        let plugins = [PLUGINS.to_owned()];
        match link {
            Link::Server(name) => {
                let command = catalog.server(name, self)?;
                let name = [name.to_owned()];
                let values: [(&str, &[String]); 2] = [("{server}", &name), ("{command}", &command)];
                Some(Plan {
                    add: vec![expand(&self.mcp.add, &values)],
                    remove: vec![expand(&self.mcp.remove, &values)],
                })
            }
            Link::Activity => {
                let hooks = self.hooks.as_ref()?;
                let fill = |steps: &[Vec<String>]| {
                    steps
                        .iter()
                        .map(|step| expand(step, &[("{plugins}", &plugins)]))
                        .collect()
                };
                Some(Plan {
                    add: fill(&hooks.add),
                    remove: fill(&hooks.remove),
                })
            }
        }
    }
}

impl Host {
    pub fn connection(
        &self,
        catalog: &Catalog,
        client: &Client,
        program: &Program,
        link: Link,
    ) -> Result<Connection, Failure> {
        match link {
            Link::Server(name) => {
                let command = catalog.server(name, client).ok_or(Failure::Unreadable)?;
                let get = expand(&client.mcp.get, &[("{server}", &[name.to_owned()])]);
                let output = self.run(client, program, &get)?;
                server(client.mcp.format, &output, &command)
            }
            Link::Activity => {
                let hooks = client.hooks.as_ref().ok_or(Failure::Unreadable)?;
                plugin(&self.run(client, program, &hooks.list)?)
            }
        }
    }

    /// Returns the new state, which is always the one asked for. Fails without
    /// a change if the entry is not ours.
    pub fn connect(
        &self,
        catalog: &Catalog,
        client: &Client,
        program: &Program,
        link: Link,
        on: bool,
    ) -> Result<Connection, Failure> {
        let (wanted, before) = if on {
            (Connection::On, Connection::Off)
        } else {
            (Connection::Off, Connection::On)
        };
        let read = || self.connection(catalog, client, program, link);
        match read()? {
            state if state == wanted => return Ok(state),
            state if state != before => return Err(Failure::Conflict),
            _ => {}
        }
        let plan = client.plan(catalog, link).ok_or(Failure::Unreadable)?;
        let run = |args: &Vec<String>| match self.run(client, program, args)?.code {
            0 => Ok(()),
            code => Err(Failure::Failed(code)),
        };
        if on {
            for (done, step) in plan.add.iter().enumerate() {
                if let Err(failure) = run(step) {
                    for undo in &plan.remove[plan.remove.len().saturating_sub(done)..] {
                        let _ = run(undo);
                    }
                    return Err(failure);
                }
            }
        } else {
            plan.remove.iter().try_for_each(run)?;
        }
        match read()? {
            state if state == wanted => Ok(state),
            _ => Err(Failure::Unreadable),
        }
    }

    /// Commands as a person can paste them, one per line.
    pub fn shell_text(&self, program: &Path, steps: &[Vec<String>]) -> String {
        let program = match program.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", quote(&rest.to_string_lossy())),
            Err(_) => quote(&program.to_string_lossy()),
        };
        steps
            .iter()
            .map(|step| {
                std::iter::once(program.clone())
                    .chain(step.iter().map(|arg| quote(arg)))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn quote(arg: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-@=:,+".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        arg.into()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

fn server(format: McpFormat, output: &Output, command: &[String]) -> Result<Connection, Failure> {
    if output.code != 0 {
        // Both clients use this sentence and exit 1. Any other failure must
        // not look like a missing entry, because the next step would add one.
        return if output.stderr.contains("No MCP server named") {
            Ok(Connection::Off)
        } else {
            Err(Failure::Failed(output.code))
        };
    }
    let ours = match format {
        McpFormat::ClaudeText => claude_entry(&output.stdout, command)?,
        McpFormat::CodexJson => codex_entry(&output.stdout, command)?,
    };
    Ok(if ours {
        Connection::On
    } else {
        Connection::Changed
    })
}

/// Claude Code prints arguments joined with spaces, so an entry that splits
/// them differently reads the same.
fn claude_entry(text: &str, command: &[String]) -> Result<bool, Failure> {
    let (mut scope, mut kind, mut ours) = (None, None, true);
    let (mut program, mut args) = ("", "");
    let fields = text.lines().skip(1).take_while(|line| !line.is_empty());
    // Deeper lines belong to a field such as Environment, which is not ours.
    for line in fields.filter(|line| !line.starts_with("    ")) {
        let (key, value) = line.split_once(':').ok_or(Failure::Unreadable)?;
        let value = value.trim();
        match key.trim() {
            "Scope" => scope = Some(value),
            "Type" => kind = Some(value),
            "Command" => program = value,
            "Args" => args = value,
            "Status" | "Issue" => {}
            // Environment variables, headers and anything added later.
            _ => ours = false,
        }
    }
    let (scope, kind) = (
        scope.ok_or(Failure::Unreadable)?,
        kind.ok_or(Failure::Unreadable)?,
    );
    Ok(ours
        && scope.starts_with("User config")
        && kind == "stdio"
        && program == command[0]
        && args == command[1..].join(" "))
}

fn codex_entry(text: &str, command: &[String]) -> Result<bool, Failure> {
    let entry: Value = serde_json::from_str(text).map_err(|_| Failure::Unreadable)?;
    let transport = &entry["transport"];
    if !transport.is_object() {
        return Err(Failure::Unreadable);
    }
    let unset = |value: &Value| match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
        _ => false,
    };
    Ok(entry["enabled"] == true
        && transport["type"] == "stdio"
        && transport["command"] == command[0]
        && transport["args"] == Value::from(&command[1..])
        && ["env", "env_vars", "cwd"]
            .iter()
            .all(|key| unset(&transport[key])))
}

/// Claude Code prints a list with `id`. Codex prints `installed` with
/// `pluginId`. Both name the folder the plugin came from.
fn plugin(output: &Output) -> Result<Connection, Failure> {
    if output.code != 0 {
        return Err(Failure::Failed(output.code));
    }
    let value: Value = serde_json::from_str(&output.stdout).map_err(|_| Failure::Unreadable)?;
    let list = value
        .as_array()
        .or_else(|| value["installed"].as_array())
        .ok_or(Failure::Unreadable)?;
    let Some(entry) = list
        .iter()
        .find(|entry| entry["id"] == PLUGIN || entry["pluginId"] == PLUGIN)
    else {
        return Ok(Connection::Off);
    };
    let folder = entry["readFromFolder"]
        .as_str()
        .or_else(|| entry["source"]["path"].as_str());
    let ours = entry["enabled"] == true
        && folder.is_none_or(|folder| Path::new(folder).starts_with(PLUGINS));
    Ok(if ours {
        Connection::On
    } else {
        Connection::Changed
    })
}

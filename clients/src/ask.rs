//! The command for one Lumen request. It only ever runs in the sandbox.
use crate::{AskFormat, AskInput, Client, expand};

pub struct Request<'a> {
    pub instructions: &'a str,
    /// The JSON Schema of the reply, as text.
    pub schema: &'a str,
    /// Needed by clients that take files. Paths are the ones the client sees.
    pub files: Option<RequestFiles<'a>>,
}

#[derive(Clone, Copy)]
pub struct RequestFiles<'a> {
    pub schema: &'a str,
    pub output: &'a str,
}

/// Run in a new empty directory, with [`Client::launch_env`] set.
#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub args: Vec<String>,
    /// Write this to standard input before the request. Empty for clients
    /// that take the instructions as an argument.
    pub preamble: String,
    pub format: AskFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The catalog has no Ask options or no sandbox for this client.
    Unsupported,
    /// The client needs [`Request::files`].
    NeedsFiles,
}

impl Client {
    /// Whether this client can answer Lumen at all. It also needs the sandbox
    /// and a sign-in there, see [`crate::Host::sandbox_sign_in`].
    pub fn can_ask(&self) -> bool {
        self.ask.is_some() && self.sandbox.is_some()
    }

    /// For `agent-sandbox once` only. In the person's session, the client would
    /// have all of their access.
    pub fn ask(&self, request: &Request) -> Result<Command, Unavailable> {
        let ask = self.ask.as_ref().filter(|_| self.can_ask());
        let ask = ask.ok_or(Unavailable::Unsupported)?;
        let mut values = vec![
            ("{instructions}", [request.instructions.to_owned()]),
            ("{schema}", [request.schema.to_owned()]),
        ];
        if let Some(files) = request.files {
            values.push(("{schema_file}", [files.schema.to_owned()]));
            values.push(("{output_file}", [files.output.to_owned()]));
        } else if ask
            .args
            .iter()
            .any(|arg| arg == "{schema_file}" || arg == "{output_file}")
        {
            return Err(Unavailable::NeedsFiles);
        }
        let values = values
            .iter()
            .map(|(name, value)| (*name, &value[..]))
            .collect::<Vec<_>>();
        Ok(Command {
            args: expand(&ask.args, &values),
            preamble: match ask.input {
                AskInput::Stdin => String::new(),
                AskInput::StdinWithInstructions => format!("{}\n\n", request.instructions),
            },
            format: ask.format,
        })
    }
}

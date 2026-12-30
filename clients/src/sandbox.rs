//! The sandbox's own sign-in for a client, through the helper that keeps it.
//! The helper prints a state in fixed words. Nothing here sees a credential.
use crate::{Client, Failure, Host};
use std::{
    process::{Command, Output, Stdio},
    time::Duration,
};

/// The command a person can run as well.
pub const SANDBOX: &str = "/usr/bin/agent-sandbox";
/// The keyring can ask for its password. The helper stops waiting before this.
const REMOVAL: Duration = Duration::from_secs(180);

impl Host {
    /// Whether this computer has the sandbox and it knows this client. Reads
    /// the file system only.
    pub fn has_sandbox(&self, client: &Client) -> bool {
        client.sandbox.is_some() && self.system("/usr/lib/a5os/agent-sandbox").is_file()
    }

    /// Whether the client is signed in for the sandbox, separately from the
    /// person's own sign-in. `None` while the sandbox is not installed. Blocks.
    pub fn sandbox_sign_in(&self, client: &Client) -> Option<Result<bool, Failure>> {
        if !self.has_sandbox(client) {
            return None;
        }
        let output = self.sandbox(&["login", "--status", &client.id], self.timeout);
        let Ok(output) = output else {
            return Some(Err(Failure::Failed(127)));
        };
        Some(match (output.status.code(), output.stdout.trim_ascii()) {
            // `timeout` was itself killed if there is no code.
            (Some(124 | 137) | None, _) => Err(Failure::NoResponse),
            (Some(0), b"Ready") => Ok(true),
            (Some(0), b"Sign in to use") => Ok(false),
            (Some(0), _) => Err(Failure::Unreadable),
            (Some(code), _) => Err(Failure::Failed(code)),
        })
    }

    /// Deletes the copy on this computer. The provider is not told, and running
    /// workspaces keep theirs. Succeeds only if the sign-in is gone afterwards,
    /// whoever removed it. Blocks, and can wait for the keyring's password.
    pub fn sandbox_sign_out(&self, client: &Client) -> Result<(), Failure> {
        let removed = self.sandbox(&["logout", &client.id], REMOVAL);
        match self.sandbox_sign_in(client) {
            Some(Ok(false)) => Ok(()),
            Some(Err(failure)) => Err(failure),
            Some(Ok(true)) | None => Err(Failure::Failed(
                removed.map_or(127, |output| output.status.code().unwrap_or(137)),
            )),
        }
    }

    fn sandbox(&self, args: &[&str], limit: Duration) -> std::io::Result<Output> {
        Command::new("/usr/bin/timeout")
            .args(["--kill-after=2", &limit.as_secs_f64().to_string()])
            .arg(self.system(SANDBOX))
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
    }
}

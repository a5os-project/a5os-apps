//! Run agent-tools. It verifies and installs clients and cleans up after
//! itself when it is stopped.
use a5os_clients::{Client, Host, Version};
use gtk::{gio, glib, prelude::*};
use std::process::{Command, Stdio};

/// Exit codes of agent-clients.
const UNVERIFIED: i32 = 65;
const UNAVAILABLE: i32 = 69;
const BUSY: i32 = 75;
const NEW_KEY: i32 = 78;

#[derive(Clone)]
pub enum Job {
    Idle,
    /// Looking up the version to install.
    Resolving,
    Running {
        version: Version,
        stage: &'static str,
        process: gio::Subprocess,
    },
    Failed(Problem),
}

/// Client output can name the account, so neither text includes it.
#[derive(Clone)]
pub struct Problem {
    pub sentence: String,
    pub details: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Resolve,
    Install(&'static str),
    Remove,
}

pub fn problem(client: &Client, step: Step, code: i32, version: Option<Version>) -> Problem {
    let name = &client.name;
    let sentence = match (step, code) {
        (_, BUSY) if step != Step::Remove => {
            "Another install is running. Try again when it has finished.".into()
        }
        (Step::Remove, BUSY) => format!("Close {name} before removing it."),
        (Step::Remove, _) => format!("{name} could not be removed."),
        (Step::Resolve, _) => {
            format!("The version of {name} could not be checked. Check your connection.")
        }
        (_, UNVERIFIED) => {
            format!("The signature of {name} could not be verified. Nothing was changed.")
        }
        (_, NEW_KEY) => {
            format!("npm signed {name} with a new key. Update A5OS, then try again.")
        }
        (_, UNAVAILABLE) => format!("{name} could not be downloaded. Check your connection."),
        _ => format!("{name} could not be set up. Nothing was changed."),
    };
    let label = match step {
        Step::Resolve => "Checking the version",
        Step::Install(stage) => stage,
        Step::Remove => "Removing",
    };
    let version = version.map_or_else(|| "unknown".into(), |v| v.to_string());
    Problem {
        sentence,
        details: format!("{name}\nVersion: {version}\nStep: {label}\nExit code: {code}"),
    }
}

/// Blocks. Returns the exit code and standard output.
pub fn tool(host: &Host, args: &[&str]) -> (i32, String) {
    match Command::new(host.system("/usr/bin/agent-tools"))
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).trim().into(),
        ),
        Err(_) => (127, String::new()),
    }
}

/// The kernel sends SIGTERM when Settings goes away, even if it crashes.
/// agent-tools then stops npm and deletes its staging folder.
pub fn start(
    host: &Host,
    client: &Client,
    version: Version,
) -> Result<gio::Subprocess, glib::Error> {
    let tool = host.system("/usr/bin/agent-tools");
    gio::Subprocess::newv(
        &[
            "/usr/bin/setpriv".as_ref(),
            "--pdeathsig".as_ref(),
            "TERM".as_ref(),
            tool.as_os_str(),
            "install".as_ref(),
            client.id.as_ref(),
            version.to_string().as_ref(),
        ],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
}

/// Reports each stage, then returns the exit code.
pub async fn follow(process: &gio::Subprocess, report: impl Fn(&'static str)) -> i32 {
    if let Some(output) = process.stdout_pipe() {
        let lines = gio::DataInputStream::new(&output);
        while let Ok(Some(line)) = lines.read_line_utf8_future(glib::Priority::DEFAULT).await {
            for stage in ["Downloading", "Verifying", "Finishing"] {
                if line.starts_with(stage) {
                    report(stage);
                }
            }
        }
    }
    let _ = process.wait_future().await;
    if process.has_exited() {
        process.exit_status()
    } else {
        -1
    }
}

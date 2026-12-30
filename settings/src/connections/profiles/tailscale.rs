//! Tailscaled owns the credentials and connection. Only the user's explicit
//! Sign In action may pass a one-time authentication URL to their browser.
use super::{Refresh, Result, display_name, info, unavailable};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::Value;
use std::{ffi::OsStr, net::IpAddr, time::Duration};

const DENIED: &str = "Ask an administrator to grant your account Tailscale operator access.";
const DAEMON: &str = "Check that the Tailscale service (tailscaled) is running, then refresh.";
const FAILED: &str = "Tailscale could not change the connection. Check your network and try again.";
const TIMEOUT: &str = "Tailscale did not respond in time. Refresh to check the connection.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    SignIn,
    Connect,
    Disconnect,
}

struct Status {
    title: &'static str,
    detail: String,
    action: Option<Action>,
}

fn status(json: &str) -> Result<Status> {
    let invalid = || unavailable("The Tailscale client returned an unrecognized status.");
    let data: Value = serde_json::from_str(json).map_err(|_| invalid())?;
    let (title, detail, action) = match data["BackendState"].as_str() {
        Some("Running") => {
            let mut details = Vec::new();
            if let Some(name) = data["CurrentTailnet"]["Name"]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                details.push(display_name(name));
            }
            if let Some(ips) = data["TailscaleIPs"]
                .as_array()
                .or_else(|| data["Self"]["TailscaleIPs"].as_array())
            {
                for ip in ips
                    .iter()
                    .filter_map(|v| v.as_str()?.parse::<IpAddr>().ok())
                {
                    details.push(ip.to_string());
                }
            }
            let title = if data["Self"]["Online"] == false {
                "Offline"
            } else {
                "Connected"
            };
            (title, details.join(" · "), Some(Action::Disconnect))
        }
        Some("Stopped") => ("Disconnected", String::new(), Some(Action::Connect)),
        Some("NeedsLogin") => {
            let detail = if data["AuthURL"].as_str().is_some_and(|s| !s.is_empty()) {
                "Complete sign-in in your browser, then refresh."
            } else {
                "Sign in with your browser to join a Tailscale network."
            };
            ("Sign-in required", detail.into(), Some(Action::SignIn))
        }
        Some("NeedsMachineAuth") => (
            "Waiting for approval",
            "Ask your network administrator to approve this device, then refresh.".into(),
            Some(Action::Disconnect),
        ),
        Some("Starting") => (
            "Connecting…",
            "Refresh to check progress.".into(),
            Some(Action::Disconnect),
        ),
        Some("NoState") => (
            "Starting Tailscale…",
            "Refresh to check progress.".into(),
            None,
        ),
        Some("InUseOtherUser") => ("In use by another user", String::new(), None),
        _ => return Err(invalid()),
    };
    Ok(Status {
        title,
        detail,
        action,
    })
}

// Never include client diagnostics, login links or account data in errors.
fn failure(stderr: &str) -> Option<&'static str> {
    let message = stderr.to_ascii_lowercase();
    if [
        "access denied",
        "permission denied",
        "not permitted",
        "as root",
        "--operator",
    ]
    .iter()
    .any(|needle| message.contains(needle))
    {
        Some(DENIED)
    } else if message.contains("failed to connect to local tailscaled") {
        Some(DAEMON)
    } else {
        None
    }
}

fn spawn(args: &[&str]) -> Result<gio::Subprocess> {
    let program = glib::find_program_in_path("tailscale").ok_or_else(|| {
        unavailable("Install the Tailscale client and start tailscaled, then refresh.")
    })?;
    let stdout = if args.first() == Some(&"status") {
        gio::SubprocessFlags::STDOUT_PIPE
    } else {
        gio::SubprocessFlags::STDOUT_SILENCE
    };
    let launcher = gio::SubprocessLauncher::new(stdout | gio::SubprocessFlags::STDERR_PIPE);
    launcher.setenv("LC_ALL", "C", true);
    let argv: Vec<_> = std::iter::once(program.as_os_str())
        .chain(args.iter().map(OsStr::new))
        .collect();
    launcher
        .spawn(&argv)
        .map_err(|_| unavailable("Could not start the Tailscale client."))
}

async fn run(args: &[&str], fallback: &'static str) -> Result<String> {
    let child = spawn(args)?;
    let output =
        glib::future_with_timeout(Duration::from_secs(8), child.communicate_utf8_future(None))
            .await
            .map_err(|_| {
                child.force_exit();
                unavailable(TIMEOUT)
            })?
            .map_err(|_| unavailable(fallback))?;
    if !child.is_successful() {
        return Err(unavailable(
            failure(output.1.as_deref().unwrap_or_default()).unwrap_or(fallback),
        ));
    }
    Ok(output.0.unwrap_or_default().into())
}

fn login_url(line: &str) -> bool {
    line.strip_prefix("https://login.tailscale.com/a/")
        .is_some_and(|code| {
            !code.is_empty()
                && code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

// A bare "up" preserves existing routes, DNS, operator and other preferences.
// It writes the login link to stderr and then waits indefinitely for approval.
// Once prompted, only the CLI waiter needs to exit. Tailscaled continues login.
async fn wait_for_up(child: &gio::Subprocess, action: Action) -> Result<Option<String>> {
    let lines = gio::DataInputStream::new(&child.stderr_pipe().unwrap());
    let mut error = None;
    while let Some(line) = lines
        .read_line_utf8_future(glib::Priority::DEFAULT)
        .await
        .map_err(|_| unavailable(FAILED))?
    {
        let line = line.trim();
        if line.starts_with("To approve your machine") {
            return Ok(None);
        }
        if line.starts_with("https://") {
            if action != Action::SignIn {
                return Err(unavailable("Sign in to Tailscale to connect."));
            }
            if !login_url(line) {
                return Err(unavailable(
                    "The client did not provide a supported Tailscale sign-in link.",
                ));
            }
            return Ok(Some(line.to_owned()));
        }
        error = error.or_else(|| failure(line));
    }
    child
        .wait_check_future()
        .await
        .map_err(|_| unavailable(error.unwrap_or(FAILED)))?;
    Ok(None)
}

async fn change(action: Action, row: glib::WeakRef<adw::ActionRow>) -> Result {
    if action == Action::Disconnect {
        run(&["down"], FAILED).await?;
        return Ok(());
    }

    let child = spawn(&["up"])?;
    let shutdown = gio::Application::default().map(|app| {
        let process = child.clone();
        let id = app.connect_shutdown(move |_| process.force_exit());
        (app, id)
    });
    let outcome =
        glib::future_with_timeout(Duration::from_secs(20), wait_for_up(&child, action)).await;
    if let Some((app, id)) = shutdown {
        app.disconnect(id);
    }
    if child.identifier().is_some() {
        child.force_exit();
    }
    if let Some(link) = outcome.map_err(|_| unavailable(TIMEOUT))??
        && let Some(row) = row.upgrade().filter(|row| row.is_mapped())
    {
        let parent = row.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(&link)
            .launch_future(parent.as_ref())
            .await
            .map_err(|_| unavailable("Could not open your browser to sign in to Tailscale."))?;
    }
    Ok(())
}

pub(super) async fn load(body: gtk::Box, refresh: Refresh) -> Result {
    let state = match run(&["status", "--json", "--peers=false"], DAEMON)
        .await
        .and_then(|json| status(&json))
    {
        Ok(state) => state,
        Err(error) => Status {
            title: "Unavailable",
            detail: error.message().into(),
            action: None,
        },
    };
    let section = crate::services::section(&body, "");
    let row = info(&section, state.title, &state.detail);
    let theme = gtk::IconTheme::for_display(&row.display());
    let icon = if theme.has_icon("tailscale") {
        "tailscale"
    } else {
        "network-vpn-symbolic"
    };
    row.add_prefix(&gtk::Image::from_icon_name(icon));
    if let Some(action) = state.action {
        let label = match action {
            Action::SignIn => "Sign In",
            Action::Connect => "Connect",
            Action::Disconnect => "Disconnect",
        };
        let row_ref = row.downgrade();
        refresh.action(&row, label, move || change(action, row_ref.clone()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_network_and_addresses_are_displayed() {
        let state = status(
            r#"{
            "BackendState":"Running", "CurrentTailnet":{"Name":"Work\u0000"},
            "Self":{"Online":true}, "TailscaleIPs":["100.70.0.2","fd7a::1","invalid"],
            "AuthURL":"private", "User":{"1":{"LoginName":"private"}},
            "Peer":{"key":{"TailscaleIPs":["100.70.0.9"]}}
        }"#,
        )
        .unwrap();
        assert_eq!(state.title, "Connected");
        assert_eq!(state.detail, "Work� · 100.70.0.2 · fd7a::1");
        assert_eq!(state.action, Some(Action::Disconnect));

        let state = status(
            r#"{"BackendState":"Running","Self":{"Online":false,"TailscaleIPs":["100.70.0.3"]}}"#,
        )
        .unwrap();
        assert_eq!(state.title, "Offline");
        assert_eq!(state.detail, "100.70.0.3");
    }

    #[test]
    fn controls_follow_the_backend() {
        for (backend, action) in [
            ("Stopped", Some(Action::Connect)),
            ("NeedsLogin", Some(Action::SignIn)),
            ("NeedsMachineAuth", Some(Action::Disconnect)),
            ("Starting", Some(Action::Disconnect)),
            ("NoState", None),
            ("InUseOtherUser", None),
        ] {
            let json = serde_json::json!({"BackendState": backend, "AuthURL":"private"});
            let state = status(&json.to_string()).unwrap();
            assert_eq!(state.action, action);
            assert!(!state.detail.contains("private"));
        }
        for data in ["", "{}", r#"{"BackendState":"unknown"}"#] {
            assert!(status(data).is_err());
        }
    }

    #[test]
    fn sign_in_only_opens_tailscale_login_links() {
        assert!(login_url("https://login.tailscale.com/a/abc123"));
        for link in [
            "https://login.tailscale.com/a/",
            "https://login.tailscale.com/a/../admin",
            "http://login.tailscale.com/a/abc",
            "https://login.tailscale.com.example.org/a/abc",
            "https://login.tailscale.com/a/abc?redirect=example.org",
            "file:///tmp/test",
        ] {
            assert!(!login_url(link));
        }
    }

    #[test]
    fn client_prompts_and_errors_are_handled_without_echoing_diagnostics() {
        glib::MainContext::new().block_on(async {
            let fake = |script: &str| {
                gio::Subprocess::newv(
                    &["/bin/sh".as_ref(), "-c".as_ref(), script.as_ref()],
                    gio::SubprocessFlags::STDERR_PIPE,
                )
                .unwrap()
            };
            let prompt =
                r#"printf 'To authenticate, visit:\n\n\thttps://login.tailscale.com/a/test\n' >&2"#;
            let link = wait_for_up(&fake(prompt), Action::SignIn).await.unwrap();
            assert_eq!(link.as_deref(), Some("https://login.tailscale.com/a/test"));
            assert!(wait_for_up(&fake(prompt), Action::Connect).await.is_err());
            let denied = fake("echo 'Access denied: private' >&2; exit 1");
            assert_eq!(
                wait_for_up(&denied, Action::Connect)
                    .await
                    .unwrap_err()
                    .message(),
                DENIED
            );
            let approval = fake("echo 'To approve your machine, visit (as admin):' >&2");
            assert_eq!(wait_for_up(&approval, Action::SignIn).await.unwrap(), None);
            assert_eq!(
                wait_for_up(&fake("exit 0"), Action::Connect).await.unwrap(),
                None
            );
        });
    }
}

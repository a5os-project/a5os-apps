//! Flatpak 1.18 supplies machine-readable refs, sizes and commit IDs. No
//! shell, privilege escalation, automatic remote changes or implicit updates.
use crate::{
    appstream,
    model::{App, Catalog, Change, Scope},
    sources::Source,
};
use gtk::{gio, prelude::*};
use serde::Deserialize;
use std::ffi::OsStr;

const INSTALLED: &str =
    "--columns=application,name,description,arch,branch,version,origin,size,active";
const REMOTE: &str = "--columns=application,name,description,arch,branch,version,origin,download-size,installed-size,commit";
type Result<T> = std::result::Result<T, String>;

pub async fn run(cancel: &gio::Cancellable, args: &[impl AsRef<OsStr>]) -> Result<String> {
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    let argv: Vec<_> = std::iter::once(OsStr::new("flatpak"))
        .chain(args.iter().map(AsRef::as_ref))
        .collect();
    let process = gio::Subprocess::newv(
        &argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    )
    .map_err(|_| {
        "Could not start Flatpak. Check that Flatpak 1.18 or later is installed.".to_owned()
    })?;
    let child = process.clone();
    let handle = cancel.connect_cancelled_local(move |_| {
        // Give Flatpak a chance to cancel its transaction and clean up before
        // terminating a stalled command. Only signal this GSubprocess.
        child.send_signal(2);
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
            if child.identifier().is_some() {
                child.force_exit();
            }
        });
    });
    let result = process.communicate_utf8_future(None).await;
    if let Some(handle) = handle {
        cancel.disconnect_cancelled(handle);
    }
    let (out, err) = result.map_err(|e| e.to_string())?;
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    if !process.is_successful() {
        let detail = err
            .as_deref()
            .unwrap_or("")
            .lines()
            .rev()
            .find(|line| !line.is_empty())
            .unwrap_or("Flatpak could not complete the request.");
        // Do not surface repository URLs, which may contain credentials.
        return Err(detail
            .trim_start_matches("error: ")
            .split_whitespace()
            .map(|word| {
                if word.contains("://") {
                    "[repository]"
                } else {
                    word
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(360)
            .collect());
    }
    Ok(out.unwrap_or_default().into())
}

fn parse(text: &str, scope: Scope) -> Result<Vec<App>> {
    // Flatpak prints nothing for an empty list, including --updates.
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut apps: Vec<App> = serde_json::from_str(text)
        .map_err(|_| "Could not read Flatpak’s app list. Refresh to try again.".to_owned())?;
    for app in &mut apps {
        if !app.valid() {
            return Err("Flatpak returned an invalid application reference.".into());
        }
        app.scope = scope;
        if app.name.is_empty() {
            app.name.clone_from(&app.id);
        }
    }
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    Ok(apps)
}

#[derive(Deserialize)]
struct Remote {
    name: String,
    url: String,
    #[serde(default)]
    options: String,
}

fn has_flathub(json: &str) -> Result<bool> {
    let sources: Vec<Remote> = serde_json::from_str(json)
        .map_err(|_| "Could not read Flatpak’s software sources.".to_owned())?;
    Ok(sources.iter().any(|r| {
        r.name == "flathub"
            && !r.options.contains("no-gpg-verify")
            && matches!(
                r.url.trim_end_matches('/'),
                "https://dl.flathub.org/repo" | "https://flathub.org/repo"
            )
    }))
}

async fn flathub(cancel: &gio::Cancellable, scope: Scope) -> Result<bool> {
    let sources = run(
        cancel,
        &[
            "remotes",
            scope.flag(),
            "--columns=name,url,options",
            "--json",
        ],
    )
    .await?;
    has_flathub(&sources)
}

// A5OS Labs is provisioned by the administrator. Never infer trust from
// the name of a personal remote or import keys supplied by a project.
const LABS: &str = "a5os-labs";

fn signed_labs(sources: &str) -> Result<bool> {
    let remotes: Vec<Remote> =
        serde_json::from_str(sources).map_err(|_| "Couldn’t read the system Flatpak sources.")?;
    let Some(remote) = remotes.iter().find(|r| r.name == LABS) else {
        return Ok(false);
    };
    if !remote.url.starts_with("https://") || remote.options.contains("no-gpg-verify") {
        return Err("A5OS Labs needs a signed system repository over HTTPS.".into());
    }
    Ok(true)
}

async fn labs_remote(task: &gio::Cancellable) -> Result<bool> {
    let json = run(
        task,
        &[
            "remotes",
            "--system",
            "--columns=name,url,options",
            "--json",
        ],
    )
    .await?;
    signed_labs(&json)
}

pub async fn project(task: &gio::Cancellable, source: Source, id: &str) -> Result<Option<App>> {
    let (origin, scope) = if source == Source::A5os {
        if !labs_remote(task).await? {
            return Ok(None);
        }
        (LABS, Scope::System)
    } else if flathub(task, Scope::User).await? {
        ("flathub", Scope::User)
    } else if flathub(task, Scope::System).await? {
        ("flathub", Scope::System)
    } else {
        return Err("Set up Flathub in Discover to use this source.".into());
    };
    let args = ["remote-ls", scope.flag(), "--app", "--json", REMOTE, origin];
    let json = run(task, &args).await?;
    let app_id = id.to_owned();
    gio::spawn_blocking(move || {
        parse(&json, scope)?
            .into_iter()
            .find(|app| {
                app.id == app_id
                    && app.origin == origin
                    && app.branch == "stable"
                    && app.arch == std::env::consts::ARCH
            })
            .map(Some)
            .ok_or_else(|| "No stable build for this computer.".to_owned())
    })
    .await
    .map_err(|_| "Couldn’t check the Flatpak build.")?
}

pub async fn add_repository(
    cancel: &gio::Cancellable,
    name: &str,
    url: &str,
    key: &str,
) -> Result<()> {
    use std::io::Write;
    let definition = format!("[Flatpak Repo]\nUrl={url}\nGPGKey={key}\n");
    let (fd, path) =
        gtk::glib::file_open_tmp(Some("a5os-source-XXXXXX")).map_err(|e| e.to_string())?;
    let result = async {
        std::fs::File::from(fd)
            .write_all(definition.as_bytes())
            .map_err(|e| e.to_string())?;
        let args: &[&OsStr] = &[
            "remote-add".as_ref(),
            "--user".as_ref(),
            "--from".as_ref(),
            "--no-use-for-deps".as_ref(),
            "--no-authenticator-install".as_ref(),
            "--no-follow_redirect".as_ref(),
            name.as_ref(),
            path.as_os_str(),
        ];
        run(cancel, args).await?;
        let json = run(
            &gio::Cancellable::new(),
            &["remotes", "--user", "--columns=name,url,options", "--json"],
        )
        .await?;
        let sources: Vec<Remote> =
            serde_json::from_str(&json).map_err(|_| "Couldn’t read software sources.")?;
        if sources.iter().any(|r| {
            r.name == name
                && r.url.trim_end_matches('/') == url.trim_end_matches('/')
                && !r.options.contains("no-gpg-verify")
        }) {
            Ok(())
        } else {
            Err("Couldn’t verify the new repository.".into())
        }
    }
    .await;
    let _ = std::fs::remove_file(path);
    result
}

pub async fn add_flathub(cancel: &gio::Cancellable) -> Result<()> {
    let definition = "/usr/share/a5os/flathub.flatpakrepo";
    let source = if std::path::Path::new(definition).is_file() {
        definition
    } else {
        "https://dl.flathub.org/repo/flathub.flatpakrepo"
    };
    run(
        cancel,
        &["remote-add", "--user", "--from", "flathub", source],
    )
    .await?;
    if !flathub(cancel, Scope::User).await? {
        return Err("Could not verify the new Flathub source.".into());
    }
    Ok(())
}

pub async fn change(
    cancel: &gio::Cancellable,
    change: Change,
    target: &App,
    local: Option<&App>,
) -> Result<String> {
    // The source or installation could have changed while the dialog was open.
    if change == Change::Install {
        let trusted = match target.origin.as_str() {
            "flathub" => flathub(cancel, target.scope).await?,
            LABS if target.scope == Scope::System => labs_remote(cancel).await?,
            _ => false,
        };
        if !trusted {
            return Err("The software source has changed. Refresh before installing.".into());
        }
    } else if change == Change::Update
        && target.origin == LABS
        && (target.scope != Scope::System || !labs_remote(cancel).await?)
    {
        return Err("Check the signed A5OS Labs repository before updating.".into());
    }
    let json = run(
        cancel,
        &["list", target.scope.flag(), "--app", "--json", INSTALLED],
    )
    .await?;
    let installed = parse(&json, target.scope)?;
    let actual = installed.iter().find(|app| app.same_installation(target));
    let unchanged = match (change, actual, local) {
        (Change::Install, None, None) => true,
        (Change::Remove | Change::Update, Some(now), Some(previous)) => {
            now.origin == target.origin && now.commit == previous.commit
        }
        _ => false,
    };
    if !unchanged {
        return Err(
            "This installation has changed. Review the installed app and try again.".into(),
        );
    }
    run(cancel, &change.args(target)).await
}

pub async fn catalog(cancel: &gio::Cancellable, refresh: bool) -> Result<Catalog> {
    for scope in [Scope::User, Scope::System] {
        if !flathub(cancel, scope).await? {
            continue;
        }
        let mut warning = None;
        let xml = appstream::active(scope).join("appstream.xml");
        if refresh || !xml.is_file() {
            warning = run(
                cancel,
                &[
                    "update",
                    scope.flag(),
                    "--appstream",
                    "--noninteractive",
                    "flathub",
                ],
            )
            .await
            .err();
        }
        let args = [
            "remote-ls",
            scope.flag(),
            "--app",
            "--json",
            REMOTE,
            "flathub",
        ];
        let json = match run(cancel, &args).await {
            Ok(json) => json,
            Err(error) => {
                let mut cached = args.to_vec();
                cached.insert(2, "--cached");
                let json = run(cancel, &cached).await.map_err(|_| error.clone())?;
                warning = Some(format!("Showing the saved catalog. {error}"));
                json
            }
        };
        let cancel = cancel.clone();
        return gio::spawn_blocking(move || {
            let mut apps = parse(&json, scope)?;
            apps.retain(|a| a.origin == "flathub" && a.branch == "stable");
            if apps.is_empty() {
                return Err(
                    "Flathub returned no stable applications. Try refreshing the catalog.".into(),
                );
            }
            let metadata = appstream::load(scope, &cancel).unwrap_or_default();
            Ok(Catalog {
                apps,
                metadata,
                warning,
            })
        })
        .await
        .map_err(|_| "Could not read the app catalog.".to_owned())?;
    }
    let all = run(
        cancel,
        &[
            "remotes",
            "--user",
            "--show-disabled",
            "--columns=name,url,options",
            "--json",
        ],
    )
    .await?;
    let sources: Vec<Remote> = serde_json::from_str(&all).map_err(|e| e.to_string())?;
    if sources.iter().any(|r| r.name == "flathub") {
        return Err("The personal Flathub source is disabled or uses a different address or verification policy. Check your Flatpak sources and refresh.".into());
    }
    // A successfully read but empty catalog signals first-run setup.
    Ok(Catalog::default())
}

pub async fn local(cancel: &gio::Cancellable, updates: bool) -> Result<Vec<App>> {
    let mut apps = Vec::new();
    for scope in [Scope::User, Scope::System] {
        let args = if updates {
            &[
                "remote-ls",
                scope.flag(),
                "--updates",
                "--app",
                "--json",
                REMOTE,
            ][..]
        } else {
            &["list", scope.flag(), "--app", "--json", INSTALLED][..]
        };
        let json = run(cancel, args).await?;
        apps.extend(parse(&json, scope)?);
    }
    Ok(apps)
}

pub fn launch(app: &App) -> Result<gio::Subprocess> {
    let args = [
        "flatpak",
        "run",
        app.scope.flag(),
        &format!("--branch={}", app.branch),
        &format!("--arch={}", app.arch),
        &app.id,
    ];
    gio::Subprocess::newv(
        &args.map(OsStr::new),
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_flatpak_columns_and_absent_results() {
        let json = r#"[{"application_id":"org.example.Scratch","name":"Scratch","description":"","arch":"x86_64","branch":"stable","version":"","origin":"scratch","installed_size":"1.0 kB","active_commit":"32c5abe9e2fa"}]"#;
        let a = parse(json, Scope::System).unwrap().remove(0);
        assert_eq!(a.release(), "32c5abe9e2fa");
        assert_eq!(a.scope, Scope::System);
        assert!(parse("", Scope::User).unwrap().is_empty());
        assert!(parse("[]", Scope::User).unwrap().is_empty());
        assert!(parse("oops", Scope::User).is_err());
        for invalid in ["--all", "../a/b", "org.fake/App", "org.test.Broken stable"] {
            assert!(parse(&json.replace("org.example.Scratch", invalid), Scope::User).is_err());
        }
    }
    #[test]
    fn a_remote_name_alone_does_not_identify_flathub() {
        assert!(
            has_flathub(r#"[{"name":"flathub","url":"https://dl.flathub.org/repo/"}]"#).unwrap()
        );
        assert!(!has_flathub(r#"[{"name":"flathub","url":"https://example.org/repo/"}]"#).unwrap());
        assert!(!has_flathub(r#"[{"name":"flathub","url":"https://dl.flathub.org/repo/","options":"no-gpg-verify"}]"#).unwrap());
    }
}

#[test]
fn labs_requires_a_signed_https_system_remote() {
    let source =
        r#"[{"name":"a5os-labs","url":"https://repo.example.org/labs","options":"system"}]"#;
    assert!(signed_labs(source).unwrap());
    assert!(!signed_labs("[]").unwrap());
    assert!(signed_labs(&source.replace("system", "system,no-gpg-verify")).is_err());
    assert!(signed_labs(&source.replace("https:", "http:")).is_err());
    let app = App {
        id: "org.example.App".into(),
        origin: LABS.into(),
        scope: Scope::System,
        ..App::default()
    };
    assert_eq!(Change::Install.args(&app)[5], LABS);
}

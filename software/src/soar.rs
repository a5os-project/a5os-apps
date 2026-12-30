//! Soar 0.15. Scope every operation to exactly one package/version/repository.
//! Do not pass an upstream URL, a script, a wildcard or a verification bypass.
use crate::{
    model::Change,
    sources::{self, Project},
};
use gtk::{gio, glib};
use serde::Deserialize;

const UNAVAILABLE: &str = "Check that Soar 0.15 or later is available and retry.";
const AMBIGUOUS: &str = "Multiple, modified or incomplete copies found. Review them in Soar.";

#[derive(Deserialize)]
struct Listing<T> {
    items: Vec<T>,
    total: usize,
}

fn listing<T: serde::de::DeserializeOwned>(json: &str) -> Result<Vec<T>, String> {
    // When Soar syncs before a query it emits progress records first.
    let result: Listing<T> = serde_json::from_str(
        json.lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or(""),
    )
    .map_err(|_| UNAVAILABLE)?;
    if result.items.len() != result.total {
        return Err("Soar returned an incomplete list.".into());
    }
    Ok(result.items)
}

#[derive(Deserialize)]
struct Repo {
    name: String,
    url: String,
    enabled: bool,
    signature_verification: bool,
}

fn repository(text: &str) -> Result<bool, String> {
    let url = format!(
        "https://github.com/pkgforge/soarpkgs/releases/latest/download/metadata-{}-linux.sdb.zstd",
        std::env::consts::ARCH
    );
    let list = listing::<Repo>(text)?;
    let mut repos = list.iter().filter(|r| r.name == "soarpkgs");
    let Some(repo) = repos.next() else {
        return Err("No soarpkgs repository configured.".into());
    };
    if repos.next().is_some() || !repo.enabled || repo.url != url {
        return Err(
            "The default soarpkgs repository is disabled or has a different address.".into(),
        );
    }
    Ok(repo.signature_verification)
}

#[derive(Deserialize)]
pub struct Local {
    name: String,
    repo: String,
    family: Option<String>,
    version: String,
    healthy: bool,
    modified: bool,
}

pub fn current(list: &[Local], p: &Project) -> Result<Option<String>, String> {
    let mut matches = list.iter().filter(|a| a.name == p.soar);
    let Some(app) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some()
        || app.repo != "soarpkgs"
        || !app.healthy
        || app.modified
        || app.family.is_some()
        || !sources::version(&app.version)
    {
        return Err(AMBIGUOUS.into());
    }
    Ok(Some(app.version.clone()))
}

pub async fn installed(task: &gio::Cancellable) -> Result<Vec<Local>, String> {
    let text = sources::output(task, "soar", &["--json", "info"])
        .await
        .map_err(|_| UNAVAILABLE)?;
    listing(&text)
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Available {
    name: String,
    repo: String,
    family: Option<String>,
    pub version: String,
    pub size: Option<u64>,
    pub checksum: String,
    pub download_url: String,
    pub pkg_type: Option<String>,
}

fn select(text: &str, p: &Project) -> Result<Available, String> {
    let mut items = listing::<Available>(text)?;
    let bad = "Soar did not find one matching, checksum-pinned build.";
    if items.len() != 1 {
        return Err(bad.into());
    }
    let item = items.remove(0);
    if item.name != p.soar
        || item.repo != "soarpkgs"
        || item.family.is_some()
        || !sources::version(&item.version)
        || !item.download_url.starts_with("https://")
        || item.checksum.len() != 64
        || !item.checksum.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(bad.into());
    }
    Ok(item)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub available: Option<Available>,
    pub installed: Option<String>,
    pub signed: bool,
}

pub async fn check(p: &Project, task: &gio::Cancellable) -> Result<Package, String> {
    if glib::find_program_in_path("soar").is_none() {
        return Err("Soar is not installed. Version 0.15 or later is needed.".into());
    }
    let local = current(&installed(task).await?, p)?;
    let result = async {
        let config = sources::output(task, "soar", &["--json", "repo", "list"])
            .await
            .map_err(|_| UNAVAILABLE)?;
        let signed = repository(&config)?;
        let text = sources::output(
            task,
            "soar",
            &["--json", "query", &format!("{}:soarpkgs", p.soar)],
        )
        .await
        .map_err(|_| "Couldn’t find this build in soarpkgs.")?;
        Ok::<_, String>((select(&text, p)?, signed))
    }
    .await;
    match result {
        Ok((available, signed)) => Ok(Package {
            installed: local,
            available: Some(available),
            signed,
        }),
        Err(_) if local.is_some() => Ok(Package {
            installed: local,
            available: None,
            signed: false,
        }),
        Err(e) => Err(e),
    }
}

pub async fn change(
    p: &Project,
    pkg: &Package,
    change: Change,
    task: &gio::Cancellable,
) -> Result<(), String> {
    let (action, version, expected) = if change == Change::Remove {
        if current(&installed(task).await?, p)? != pkg.installed {
            return Err(AMBIGUOUS.into());
        }
        ("remove", pkg.installed.as_ref().ok_or(AMBIGUOUS)?, None)
    } else {
        if &check(p, task).await? != pkg {
            return Err("This Soar build changed. Refresh and review it again.".into());
        }
        let version = &pkg.available.as_ref().ok_or(UNAVAILABLE)?.version;
        ("install", version, Some(version.as_str()))
    };
    let selector = format!("{}@{}:soarpkgs", p.soar, version);
    let result =
        sources::output(task, "soar", &["--no-progress", action, "--yes", &selector]).await;
    let actual = current(&installed(&gio::Cancellable::new()).await?, p)?;
    if actual.as_deref() == expected {
        return Ok(());
    }
    result?;
    Err("Soar did not report the expected installation. Refresh and try again.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_unambiguous_versions_only() {
        let p = crate::sources::PROJECTS
            .iter()
            .find(|p| p.slug == "yazi")
            .unwrap();
        let data = r#"{"type":"sync_progress"}
{"items":[{"name":"yazi","repo":"soarpkgs","version":"26.9.1","checksum":"6e5b56aa93750407882dc93bf1cb05927d03118967dea6183f77359fd6a0c009","download_url":"https://example.org/yazi"}],"total":1}"#;
        assert!(select(data, p).is_ok());
        for bad in [
            data.replace("yazi", "xyz"),
            data.replace("soarpkgs", "other"),
            data.replace("26.9.1", "1:other"),
            data.replace("6e5b", "bad"),
        ] {
            assert!(select(&bad, p).is_err());
        }
        let local = r#"{"items":[{"name":"yazi","repo":"soarpkgs","version":"1","healthy":true,"modified":false}],"total":1}"#;
        assert!(current(&listing(&local.replace("false", "true")).unwrap(), p).is_err());
        assert_eq!(
            current(&listing(local).unwrap(), p).unwrap().as_deref(),
            Some("1")
        );
    }
}

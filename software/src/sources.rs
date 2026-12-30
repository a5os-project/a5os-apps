//! The selection is bundled. Opening a project resolves the available
//! builds against the corresponding services, without searching by name.
use crate::{flatpak, model::App, portable, soar};
use gtk::{gio, prelude::*};
use serde::Deserialize;
use std::ffi::OsStr;

#[derive(Debug)]
pub struct Project {
    pub slug: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub language: &'static str,
    pub kind: &'static str,
    pub topic: &'static str,
    pub repo: &'static str,
    pub flatpak: &'static str,
    pub soar: &'static str,
}

macro_rules! project {
    ($slug:literal, $name:literal, $summary:literal, $language:literal, $kind:literal, $topic:literal, $repo:literal, $flatpak:literal, $soar:literal) => {
        Project {
            slug: $slug,
            name: $name,
            summary: $summary,
            language: $language,
            kind: $kind,
            topic: $topic,
            repo: $repo,
            flatpak: $flatpak,
            soar: $soar,
        }
    };
}

#[rustfmt::skip]
pub static PROJECTS: &[Project] = &[
    project!("switchblade", "Switchblade", "Launch apps, find files and get quick answers from the keyboard.", "Blood", "Desktop", "Productivity", "anomalyco/switchblade", "", ""),
    project!("zed", "Zed", "Write code with a teammate in a shared editor.", "Rust", "Desktop", "Development", "zed-industries/zed", "dev.zed.Zed", "zed"),
    project!("bledout", "bledout", "Find out when your laptop woke up and drained its battery.", "Blood", "Terminal", "Utilities", "ChaoticNebula5/bledout", "", ""),
    project!("shortwave", "Shortwave", "Tune in to internet radio stations around the world.", "Rust", "Desktop", "Media", "", "de.haeckerfelix.Shortwave", ""),
    project!("yazi", "Yazi", "Browse folders and preview files in the terminal.", "Rust", "Terminal", "Productivity", "sxyazi/yazi", "", "yazi"),
    project!("bloodfetch", "bloodfetch", "Show your operating system, hardware and disk space.", "Blood", "Terminal", "Utilities", "mortezaom/bloodfetch", "", ""),
    project!("video-trimmer", "Video Trimmer", "Cut a clip from a video without re-encoding it.", "Rust", "Desktop", "Media", "", "org.gnome.gitlab.YaLTeR.VideoTrimmer", ""),
    project!("helix", "Helix", "Edit code with multiple selections and syntax-aware navigation.", "Rust", "Terminal", "Development", "helix-editor/helix", "com.helix_editor.Helix", ""),
    project!("llama-blood", "llama.blood", "Run local language models on supported graphics hardware.", "Blood", "Terminal", "Local AI", "Heman10x-NGU/llama.blood", "", ""),
    project!("moly", "Moly", "Download models and chat with them on your computer.", "Rust", "Desktop", "Local AI", "moly-ai/moly-ai", "", ""),
    project!("czkawka", "Czkawka", "Find duplicate files and similar pictures.", "Rust", "Desktop", "Utilities", "qarmin/czkawka", "com.github.qarmin.czkawka", ""),
    project!("uv", "uv", "Create Python environments and manage project dependencies.", "Rust", "Terminal", "Development", "astral-sh/uv", "", ""),
    project!("ripgrep", "ripgrep", "Search files for text and regular expressions.", "Rust", "Terminal", "Development", "BurntSushi/ripgrep", "", "ripgrep"),
    project!("zellij", "Zellij", "Arrange terminal tabs and panes into reusable workspaces.", "Rust", "Terminal", "Productivity", "zellij-org/zellij", "", "zellij"),
];

impl Project {
    pub fn labs_id(&self) -> String {
        if self.flatpak.is_empty() {
            format!("org.a5os.Labs.{}", self.slug)
        } else {
            self.flatpak.into()
        }
    }

    pub fn matches(&self, query: &str) -> bool {
        let terms = [
            self.name,
            self.slug,
            self.summary,
            self.language,
            self.kind,
            self.topic,
            self.repo,
            self.flatpak,
            self.soar,
        ]
        .join(" ")
        .to_lowercase();
        !query.trim().is_empty()
            && query
                .to_lowercase()
                .split_whitespace()
                .all(|word| terms.contains(word))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Flathub,
    A5os,
    Github,
    Soar,
}

impl Source {
    pub fn title(self) -> &'static str {
        match self {
            Self::Flathub => "Flathub",
            Self::A5os => "A5OS Labs",
            Self::Github => "GitHub Releases",
            Self::Soar => "Soar",
        }
    }

    pub async fn check(
        self,
        p: &'static Project,
        task: &gio::Cancellable,
    ) -> Result<Build, String> {
        match self {
            Self::Github => {
                let url = format!("https://api.github.com/repos/{}/releases/latest", p.repo);
                let text = output(task, "curl", &["--disable","--silent","--fail","--proto","=https",
                    "--max-filesize","1048576","--max-time","12","--url",&url]).await
                    .map_err(|_| "Couldn’t check the latest release. GitHub may be offline or limiting requests.")?;
                parse_release(&text).map(Build::Github)
            }
            Self::Soar => soar::check(p, task).await.map(Build::Soar),
            Self::Flathub | Self::A5os => {
                let id = p.labs_id();
                flatpak::project(task, self, &id)
                    .await
                    .map(|app| app.map_or(Build::Unconfigured, Build::Flatpak))
            }
        }
    }
}

pub enum Build {
    Unconfigured,
    Flatpak(App),
    Github(Release),
    Soar(soar::Package),
}

#[derive(Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub published_at: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn parse_release(text: &str) -> Result<Release, String> {
    let bad = "GitHub did not return a published release.";
    let release: Release = serde_json::from_str(text).map_err(|_| bad)?;
    if release.draft
        || release.prerelease
        || !version(&release.tag_name)
        || release.published_at.get(..10).is_none()
        || gtk::glib::DateTime::from_iso8601(&release.published_at, None).is_err()
    {
        return Err(bad.into());
    }
    Ok(release)
}

pub fn version(value: &str) -> bool {
    value.len() <= 80
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

pub async fn output(
    task: &gio::Cancellable,
    command: &str,
    args: &[&str],
) -> Result<String, String> {
    let mut argv = vec![OsStr::new(command)];
    argv.extend(args.iter().map(OsStr::new));
    let bytes = subprocess(task, &argv).await?;
    String::from_utf8(bytes.as_ref().into())
        .map_err(|_| "Couldn’t read the source response.".into())
}

pub async fn subprocess(
    task: &gio::Cancellable,
    argv: &[&OsStr],
) -> Result<gtk::glib::Bytes, String> {
    if task.is_cancelled() {
        return Err("Cancelled".into());
    }
    let child = gio::Subprocess::newv(
        argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .map_err(|_| "The required program is unavailable.")?;
    let proc = child.clone();
    let signal = task.connect_cancelled_local(move |_| proc.force_exit());
    let result = child.communicate_future(None).await;
    if let Some(signal) = signal {
        task.disconnect_cancelled(signal);
    }
    if task.is_cancelled() {
        return Err("Cancelled".into());
    }
    let bytes = result.map_err(|_| "Couldn’t read the source response.")?.0;
    if !child.is_successful() {
        return Err("The source did not complete the request.".into());
    }
    Ok(bytes.unwrap_or_else(|| gtk::glib::Bytes::from_static(&[])))
}

#[derive(Clone)]
pub enum Package {
    Github(Option<portable::Installed>),
    Soar(soar::Package),
}

#[derive(Clone)]
pub struct Transaction {
    pub project: &'static Project,
    pub change: crate::model::Change,
    pub package: Package,
}

impl Transaction {
    pub async fn run(&self, task: &gio::Cancellable) -> Result<(), String> {
        match &self.package {
            Package::Github(old) => {
                portable::change(self.project, old.as_ref(), self.change, task).await
            }
            Package::Soar(pkg) => soar::change(self.project, pkg, self.change, task).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn curated_identities_are_unique_and_searchable() {
        let mut ids = std::collections::HashSet::new();
        for p in PROJECTS {
            assert!(version(p.slug) && ids.insert(p.slug));
            assert!(p.matches(p.name));
            assert!(!p.matches(" "));
            assert!(!p.flatpak.is_empty() || p.repo.split('/').count() == 2);
            assert!(p.repo.is_empty() || p.repo.split('/').all(version));
            assert!(p.soar.is_empty() || version(p.soar));
            assert!(
                App {
                    id: p.labs_id(),
                    branch: "stable".into(),
                    arch: "x86_64".into(),
                    ..App::default()
                }
                .valid()
            );
        }
        assert!(PROJECTS.iter().any(|p| p.matches("blood battery")));
        assert!(PROJECTS.iter().any(|p| p.matches("rust local ai")));
    }

    #[test]
    fn releases_are_data_only() {
        let valid = r#"{"tag_name":"v1.0","published_at":"2026-12-29T10:00:00Z","html_url":"https://example.org"}"#;
        assert!(parse_release(valid).is_ok());
        assert!(parse_release(&valid.replace("v1.0", "../tool")).is_err());
        assert!(parse_release(&valid.replace("2026-12-29", "invalid")).is_err());
        assert!(
            parse_release(
                &valid
                    .replace("html_url", "draft")
                    .replace("\"https://example.org\"", "true")
            )
            .is_err()
        );
    }
}

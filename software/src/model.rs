//! Keep installation, branch, architecture and origin together. An app ID alone
//! is ambiguous, including on a machine with just one account.
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    User,
    System,
}

impl Scope {
    pub fn flag(self) -> &'static str {
        match self {
            Self::User => "--user",
            Self::System => "--system",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::User => "Just You",
            Self::System => "All Users",
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Deserialize)]
pub struct App {
    #[serde(rename = "application_id")]
    pub id: String,
    pub arch: String,
    pub branch: String,
    pub origin: String,
    #[serde(skip)]
    pub scope: Scope,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub installed_size: String,
    #[serde(default)]
    pub download_size: String,
    #[serde(alias = "active_commit")]
    pub commit: String,
}

impl App {
    pub fn valid(&self) -> bool {
        fn token(s: &str) -> bool {
            !s.is_empty()
                && !s.starts_with(['-', '.'])
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }
        token(&self.id)
            && self.id.split('.').count() >= 3
            && token(&self.arch)
            && token(&self.branch)
    }

    pub fn reference(&self) -> String {
        format!("app/{}/{}/{}", self.id, self.arch, self.branch)
    }

    pub fn same_ref(&self, other: &Self) -> bool {
        self.id == other.id && self.arch == other.arch && self.branch == other.branch
    }

    pub fn same_installation(&self, other: &Self) -> bool {
        self.scope == other.scope && self.same_ref(other)
    }

    pub fn source(&self) -> &str {
        match self.origin.as_str() {
            "flathub" => "Flathub",
            "a5os-labs" if self.scope == Scope::System => "A5OS Labs",
            "" => "Local Flatpak",
            other => other,
        }
    }

    pub fn release(&self) -> &str {
        if self.version.is_empty() {
            &self.commit
        } else {
            &self.version
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Metadata {
    pub developer: String,
    pub license: String,
    pub description: String,
    pub categories: Vec<String>,
    pub keywords: String,
    pub verified: bool,
    pub screenshots: Vec<String>,
    pub release: Option<i64>,
    pub notes: String,
}

#[derive(Default)]
pub struct Catalog {
    pub apps: Vec<App>,
    pub metadata: std::collections::HashMap<String, Metadata>,
    pub warning: Option<String>,
}

impl Catalog {
    pub fn info(&self, app: &App) -> Option<&Metadata> {
        if app.origin != "flathub" {
            return None;
        }
        self.metadata.get(&app.reference())
    }

    pub fn search(&self, query: &str, category: Option<&str>) -> Vec<&App> {
        let query = query.trim().to_lowercase();
        let suggested = crate::projects::suggestions(&query);
        let mut results = Vec::new();
        for app in &self.apps {
            if let Some(key) = category
                && !self
                    .info(app)
                    .is_some_and(|m| m.categories.iter().any(|c| c == key))
            {
                continue;
            }
            if query.is_empty() {
                results.push((0, app));
                continue;
            }
            let name = app.name.to_lowercase();
            let id = app.id.to_lowercase();
            let rank = if name == query || id == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) || id.contains(&query) {
                2
            } else {
                let keywords = self.info(app).map_or("", |info| info.keywords.as_str());
                let text = format!("{name} {id} {}", app.description.to_lowercase());
                let task = suggested.contains(&app.id.as_str());
                let matches = query.split_whitespace().all(|word| text.contains(word));
                if task && matches {
                    3
                } else if task {
                    4
                } else if matches {
                    5
                } else if query
                    .split_whitespace()
                    .all(|word| text.contains(word) || keywords.contains(word))
                {
                    6
                } else {
                    continue;
                }
            };
            results.push((rank, app));
        }
        results.sort_by_key(|(rank, _)| *rank);
        results.into_iter().map(|(_, app)| app).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Install,
    Update,
    Remove,
}

impl Change {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Remove => "Remove",
            Self::Update => "Update",
        }
    }

    pub fn progress(self) -> &'static str {
        match self {
            Self::Install => "Installing",
            Self::Remove => "Removing",
            Self::Update => "Updating",
        }
    }

    pub fn args(self, app: &App) -> Vec<String> {
        let command = match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Remove => "uninstall",
        };
        let mut args = vec![command, app.scope.flag(), "--app", "--noninteractive", "-y"];
        if self == Self::Install {
            args.push(&app.origin);
        }
        let mut args: Vec<_> = args.into_iter().map(str::to_owned).collect();
        args.push(app.reference());
        args
    }

    pub fn verified(self, target: &App, installed: &[App]) -> bool {
        let actual = installed.iter().find(|a| a.same_installation(target));
        match self {
            Self::Remove => actual.is_none(),
            Self::Install => actual.is_some_and(|a| a.origin == target.origin),
            Self::Update => {
                actual.is_some_and(|a| a.origin == target.origin && a.commit == target.commit)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str) -> App {
        App {
            id: format!("org.example.{name}"),
            name: name.into(),
            origin: "flathub".into(),
            arch: "x86_64".into(),
            branch: "stable".into(),
            commit: "abcd".into(),
            description: "Edit photos".into(),
            ..App::default()
        }
    }

    #[test]
    fn search_ranks_exact_and_prefix_matches_before_descriptions() {
        let catalog = Catalog {
            apps: vec![app("A"), app("PhotoLab"), app("Photo")],
            ..Catalog::default()
        };
        assert_eq!(catalog.search(" PHOTO ", None)[0].name, "Photo");
        assert_eq!(catalog.search("photo", None)[1].name, "PhotoLab");
        assert_eq!(catalog.search("org.example.a", None).len(), 1);
        assert_eq!(catalog.search("photos edit", None).len(), 3);
        assert!(catalog.search("", Some("Game")).is_empty());
    }

    #[test]
    fn changes_address_only_the_reviewed_ref() {
        let a = app("Sample");
        assert_eq!(
            Change::Install.args(&a),
            [
                "install",
                "--user",
                "--app",
                "--noninteractive",
                "-y",
                "flathub",
                "app/org.example.Sample/x86_64/stable"
            ]
        );
        let system = App {
            scope: Scope::System,
            ..a.clone()
        };
        assert_eq!(
            Change::Remove.args(&system),
            [
                "uninstall",
                "--system",
                "--app",
                "--noninteractive",
                "-y",
                "app/org.example.Sample/x86_64/stable"
            ]
        );
        assert!(Change::Remove.verified(&system, std::slice::from_ref(&a)));
        assert!(!Change::Install.verified(&system, std::slice::from_ref(&a)));
        assert!(!Change::Update.verified(
            &a,
            &[App {
                commit: "old".into(),
                ..a.clone()
            }]
        ));
        assert!(Change::Update.verified(&a, std::slice::from_ref(&a)));
        assert!(!Change::Install.verified(
            &a,
            &[App {
                origin: "other".into(),
                ..a.clone()
            }]
        ));
    }
}

#[test]
fn task_tools_beat_incidental_keyword_matches() {
    let catalog = Catalog {
        apps: vec![
            App {
                id: "org.example.Audio".into(),
                name: "Audio".into(),
                description: "Edit audio for video".into(),
                ..App::default()
            },
            App {
                id: "org.kde.kdenlive".into(),
                name: "Kdenlive".into(),
                description: "Video editor".into(),
                ..App::default()
            },
        ],
        ..Catalog::default()
    };
    assert_eq!(catalog.search("edit video", None)[0].name, "Kdenlive");
}

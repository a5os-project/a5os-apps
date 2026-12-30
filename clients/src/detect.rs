//! Find the client a workspace would start and ask it for its state.
use crate::Client;
use serde::Deserialize;
use std::{
    ffi::OsString,
    fmt,
    fs::{DirBuilder, File},
    io::{Read, Seek},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    str::FromStr,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

/// The account and system files to look at. Tests point it at a fixture.
#[derive(Debug, Clone)]
pub struct Host {
    pub home: PathBuf,
    pub usr: PathBuf,
    /// The caller's `PATH`, before the workspace directories are added.
    pub path: OsString,
    /// How long one client command may take.
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub path: PathBuf,
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Installed by `agent-tools`. The only copy A5OS updates or removes.
    Managed,
    Vendor,
    Apt,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Stopped after [`Host::timeout`].
    NoResponse,
    /// The command failed with this exit code.
    Failed(i32),
    /// The output has a form this catalog does not know.
    Unreadable,
    /// The entry is no longer the one Settings showed. Nothing was changed.
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct Version(u64, u64, u64);

impl FromStr for Version {
    type Err = ();
    /// `X.Y.Z`, with any pre-release suffix ignored.
    fn from_str(text: &str) -> Result<Self, ()> {
        let mut parts = text.split('-').next().unwrap_or_default().split('.');
        let mut next = || parts.next().and_then(|n| n.parse().ok()).ok_or(());
        let version = Self(next()?, next()?, next()?);
        parts.next().is_none().then_some(version).ok_or(())
    }
}

impl TryFrom<String> for Version {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse().map_err(|()| "expected X.Y.Z")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

pub(crate) struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// A client can start servers or read instructions from a project it trusts.
/// Give each command a directory that is new, empty and removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
        let name = format!(
            "a5os-clients-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = base.join(name);
        DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }

    /// Output can hold account details, so the file has no name while in use.
    /// A pipe would block if the client left a background process behind.
    fn file(&self) -> std::io::Result<File> {
        let path = self.0.join("output");
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        std::fs::remove_file(path)?;
        Ok(file)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(mut file: File) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    file.rewind()?;
    file.take(1 << 20).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

impl Host {
    pub fn current() -> Self {
        Self {
            home: std::env::var_os("HOME").unwrap_or_default().into(),
            usr: "/usr".into(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            timeout: Duration::from_secs(10),
        }
    }

    /// A path from the catalog, which always names files below `/usr`.
    pub fn system(&self, path: &str) -> PathBuf {
        self.usr.join(path.strip_prefix("/usr/").unwrap_or(path))
    }

    pub fn expand_home(&self, path: &str) -> PathBuf {
        match path.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => path.into(),
        }
    }

    /// The order of `headless` in the dispatcher, so that every caller sees
    /// the client a workspace would start. A test compares the two.
    pub fn search_path(&self) -> OsString {
        let home = |path: &str| self.home.join(path);
        let mut dirs = vec![
            home(".local/share/a5os/agent-tools/bin"),
            home(".local/bin"),
            home(".local/share/mise/shims"),
        ];
        dirs.extend(std::env::split_paths(&self.path));
        dirs.extend(
            [
                ".cargo/bin",
                "go/bin",
                ".bun/bin",
                ".opencode/bin",
                ".local/share/pnpm",
                ".local/share/pnpm/bin",
                ".local/share/vite-plus/bin",
                ".vite-plus/bin",
            ]
            .map(home),
        );
        dirs.push(self.usr.join("share/a5os/agent-bin"));
        std::env::join_paths(dirs).unwrap_or_default()
    }

    pub fn find(&self, client: &Client) -> Option<Program> {
        let path = std::env::split_paths(&self.search_path())
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(&client.program))
            .find(|path| {
                path.metadata()
                    .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
            })?;
        let origin = self.origin(client, &path);
        Some(Program { path, origin })
    }

    fn origin(&self, client: &Client, path: &Path) -> Origin {
        if path.starts_with(self.home.join(".local/share/a5os/agent-tools")) {
            return Origin::Managed;
        }
        let real = |path: PathBuf| path.canonicalize().unwrap_or(path);
        let target = real(path.into());
        let usr = real(self.usr.clone());
        match &client.vendor {
            Some(vendor) if target.starts_with(real(self.expand_home(&vendor.path))) => {
                Origin::Vendor
            }
            _ if target.starts_with(&usr) && !target.starts_with(usr.join("local")) => Origin::Apt,
            _ => Origin::Other,
        }
    }

    pub fn version(&self, client: &Client, program: &Program) -> Result<Version, Failure> {
        let output = self.run(client, program, &["--version".into()])?;
        if output.code != 0 {
            return Err(Failure::Failed(output.code));
        }
        output
            .stdout
            .split_whitespace()
            .find_map(|word| word.parse().ok())
            .ok_or(Failure::Unreadable)
    }

    /// Keeps only the answer. The rest of the output names the account.
    pub fn signed_in(&self, client: &Client, program: &Program) -> Result<bool, Failure> {
        let output = self.run(client, program, &client.auth.status)?;
        let Some(field) = &client.auth.signed_in else {
            return Ok(output.code == 0);
        };
        serde_json::from_str::<serde_json::Value>(&output.stdout)
            .ok()
            .and_then(|status| status.pointer(field)?.as_bool())
            .map(|signed_in| signed_in && output.code == 0)
            .ok_or(Failure::Unreadable)
    }

    pub fn sign_out(&self, client: &Client, program: &Program) -> Result<(), Failure> {
        match self.run(client, program, &client.auth.logout)?.code {
            0 => Ok(()),
            code => Err(Failure::Failed(code)),
        }
    }

    pub(crate) fn run(
        &self,
        client: &Client,
        program: &Program,
        args: &[String],
    ) -> Result<Output, Failure> {
        let start = || -> std::io::Result<Output> {
            let scratch = Scratch::new()?;
            let (stdout, stderr) = (scratch.file()?, scratch.file()?);
            // Coreutils stops the whole process group, including helpers.
            let status = Command::new("/usr/bin/timeout")
                .args(["--kill-after=2", &self.timeout.as_secs_f64().to_string()])
                .arg(&program.path)
                .args(args)
                .current_dir(&scratch.0)
                .env("HOME", &self.home)
                .env("PATH", self.search_path())
                .envs(&client.launch_env)
                .stdin(Stdio::null())
                .stdout(stdout.try_clone()?)
                .stderr(stderr.try_clone()?)
                .status()?;
            Ok(Output {
                // `timeout` was itself killed if there is no code.
                code: status.code().unwrap_or(137),
                stdout: text(stdout)?,
                stderr: text(stderr)?,
            })
        };
        match start() {
            Ok(output) if matches!(output.code, 124 | 137) => Err(Failure::NoResponse),
            Ok(output) => Ok(output),
            Err(_) => Err(Failure::Failed(127)),
        }
    }
}

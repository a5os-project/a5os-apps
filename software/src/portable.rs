//! A release API response can describe an update, never select an executable.
//! These are the only standalone upstream artifacts the store may install.
use crate::{
    model::Change,
    sources::{self, Project},
};
use gtk::{gio, glib, prelude::*};
use std::{
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, symlink},
    path::{Path, PathBuf},
};

pub struct Pin {
    pub slug: &'static str,
    pub arch: &'static str,
    pub tag: &'static str,
    pub asset: &'static str,
    pub size: usize,
    pub digest: &'static str,
}

#[rustfmt::skip]
const PINS: &[Pin] = &[
    Pin {slug:"switchblade",arch:"x86_64",tag:"v0.1.21",asset:"switchblade-0.1.21-linux-x64.AppImage",size:11049464,digest:"9dbe69bdcb0bfed3e620908dd05c0eef13b55d2cbe5086108393567eeebaa146"},
    Pin {slug:"bloodfetch",arch:"x86_64",tag:"v0.1.5",asset:"bloodfetch-linux-x86_64",size:265872,digest:"0035ea9fc1b8fac8c8f2bce085ea4cfd2f10f14e9c8b60a8aaf676b3140cfe3e"},
    Pin {slug:"bloodfetch",arch:"aarch64",tag:"v0.1.5",asset:"bloodfetch-linux-arm64",size:272576,digest:"91e00c8be646646f227cf31d258d204563e2324f808b29b4165f49590d186848"},
    Pin {slug:"helix",arch:"x86_64",tag:"25.07.1",asset:"helix-25.07.1-x86_64.AppImage",size:24979960,digest:"0d00848ca858e415a4b4a90612702a35aa491421c658c45a06774a265bc4c4f6"},
    Pin {slug:"czkawka",arch:"x86_64",tag:"12.0.2",asset:"linux_czkawka_gui_x86_64",size:34934432,digest:"cb97a6a0668f0d33087fc4a5d28da15a29de2ea91861db18755176fb65810072"},
    Pin {slug:"czkawka",arch:"aarch64",tag:"12.0.2",asset:"linux_czkawka_gui_arm64",size:29997112,digest:"f5d162c85646409c34cbd95391530bf3f044e93250ad222242944067aec289c5"},
    Pin {slug:"moly",arch:"x86_64",tag:"v0.2.4",asset:"moly_0.2.4_x86_64.AppImage",size:56871416,digest:"b0fb3dcf88ffd63dff5bc426fd3f79e98312fc883edb2b4f7b41db31c6a7b7e6"},
];

pub fn pin(project: &Project) -> Option<&'static Pin> {
    PINS.iter()
        .find(|p| p.slug == project.slug && p.arch == std::env::consts::ARCH)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub tag: String,
    pub digest: String,
}

pub fn path(project: &Project) -> PathBuf {
    if project.kind == "Desktop" {
        glib::user_data_dir().join(format!(
            "applications/org.a5os.Software.Labs.{}.desktop",
            project.slug
        ))
    } else {
        glib::home_dir().join(".local/bin").join(project.slug)
    }
}

struct Paths<'a> {
    project: &'a Project,
    root: PathBuf,
    link: PathBuf,
}

fn paths(p: &Project) -> Paths<'_> {
    Paths {
        project: p,
        root: glib::user_data_dir()
            .join("org.a5os.Software/labs")
            .join(p.slug),
        link: path(p),
    }
}

fn digest(bytes: &[u8]) -> String {
    glib::compute_checksum_for_data(glib::ChecksumType::Sha256, bytes)
        .unwrap()
        .to_string()
}

fn conflict() -> io::Error {
    io::Error::other(
        "A file already exists or was changed outside Software. It has been left alone.",
    )
}

fn write_new(path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

impl Paths<'_> {
    fn directory(&self, installed: &Installed) -> PathBuf {
        self.root
            .join(format!("{}-{}", installed.digest, installed.tag))
    }

    fn destination(&self, installed: &Installed) -> PathBuf {
        self.directory(installed)
            .join(if self.project.kind == "Desktop" {
                "app.desktop"
            } else {
                "program"
            })
    }

    fn desktop(&self, installed: &Installed) -> io::Result<String> {
        let path = self.directory(installed).join("program");
        let path = path
            .to_str()
            .filter(|s| !s.chars().any(|c| c.is_control() || "\\`$\"".contains(c)))
            .ok_or_else(|| io::Error::other("This path cannot be used in a desktop launcher."))?
            .replace('%', "%%");
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName={} (Labs)\nExec=\"{path}\"\nIcon=applications-science\nCategories=Utility;\nTerminal=false\n",
            self.project.name
        ))
    }

    // Only the registration link is authoritative. Never overwrite another
    // package manager's program, even when it happens to have the same name.
    fn read(&self, verify: bool) -> io::Result<Option<Installed>> {
        let target = match fs::read_link(&self.link) {
            Ok(p) => p,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(conflict()),
        };
        let (hash, tag) = target
            .parent()
            .and_then(Path::file_name)
            .and_then(OsStr::to_str)
            .and_then(|s| s.split_once('-'))
            .ok_or_else(conflict)?;
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || !sources::version(tag)
        {
            return Err(conflict());
        }
        let current = Installed {
            tag: tag.into(),
            digest: hash.into(),
        };
        let dir = self.directory(&current);
        if self.destination(&current) != target || !dir.symlink_metadata()?.is_dir() {
            return Err(conflict());
        }
        let file = dir.join("program");
        let meta = file.symlink_metadata()?;
        if !meta.is_file()
            || meta.len() > 64 * 1024 * 1024
            || (verify && digest(&fs::read(file)?) != hash)
        {
            return Err(conflict());
        }
        if self.project.kind == "Desktop"
            && (!target.symlink_metadata()?.is_file()
                || target.metadata()?.len() > 8192
                || fs::read_to_string(target)? != self.desktop(&current)?)
        {
            return Err(conflict());
        }
        Ok(Some(current))
    }

    fn cleanup(&self, installed: &Installed) {
        let dir = self.directory(installed);
        let _ = fs::remove_file(dir.join("program"));
        if self.project.kind == "Desktop" {
            let _ = fs::remove_file(dir.join("app.desktop"));
        }
        let _ = fs::remove_dir(dir);
    }

    fn publish(
        &self,
        old: Option<&Installed>,
        pin: &Pin,
        bytes: &[u8],
        task: &gio::Cancellable,
    ) -> io::Result<()> {
        if bytes.len() != pin.size || !bytes.starts_with(b"\x7fELF") || digest(bytes) != pin.digest
        {
            return Err(io::Error::other(
                "The downloaded file does not match the pinned release. Nothing was installed.",
            ));
        }
        let next = Installed {
            tag: pin.tag.into(),
            digest: pin.digest.into(),
        };
        let dir = self.directory(&next);
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(self.link.parent().unwrap())?;
        fs::create_dir(&dir)?;
        let result = (|| {
            write_new(&dir.join("program"), bytes, 0o755)?;
            if self.project.kind == "Desktop" {
                write_new(
                    &dir.join("app.desktop"),
                    self.desktop(&next)?.as_bytes(),
                    0o644,
                )?;
            }
            if self.read(true)?.as_ref() != old || task.is_cancelled() {
                return Err(conflict());
            }
            let target = self.destination(&next);
            if old.is_some() {
                let staged = self
                    .link
                    .with_file_name(format!(".a5os-{}", glib::uuid_string_random()));
                symlink(target, &staged)?;
                if let Err(e) = fs::rename(&staged, &self.link) {
                    let _ = fs::remove_file(staged);
                    return Err(e);
                }
            } else {
                symlink(target, &self.link)?;
            }
            Ok(())
        })();
        if result.is_err() {
            self.cleanup(&next);
        }
        result?;
        if self.read(true)?.as_ref() != Some(&next) {
            return Err(conflict());
        }
        if let Some(old) = old {
            self.cleanup(old);
        }
        Ok(())
    }

    fn remove(&self, old: &Installed) -> io::Result<()> {
        if self.read(true)?.as_ref() != Some(old) {
            return Err(conflict());
        }
        fs::remove_file(&self.link)?;
        self.cleanup(old);
        if self.read(false)?.is_some() {
            return Err(conflict());
        }
        Ok(())
    }
}

pub fn installed(p: &Project) -> Result<Option<Installed>, String> {
    paths(p).read(false).map_err(|e| e.to_string())
}

pub async fn change(
    p: &'static Project,
    old: Option<&Installed>,
    change: Change,
    task: &gio::Cancellable,
) -> Result<(), String> {
    let old = old.cloned();
    let task = task.clone();
    let payload = if change == Change::Remove {
        None
    } else {
        let pin = pin(p).ok_or("No pinned artifact is available for this computer.")?;
        let url = format!(
            "https://github.com/{}/releases/download/{}/{}",
            p.repo, pin.tag, pin.asset
        );
        let size = pin.size.to_string();
        let args = [
            "curl",
            "--disable",
            "--silent",
            "--fail",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--location",
            "--max-redirs",
            "3",
            "--max-filesize",
            &size,
            "--max-time",
            "120",
            "--url",
            &url,
        ];
        let bytes = sources::subprocess(&task, &args.map(OsStr::new))
            .await
            .map_err(|_| "Couldn’t download the pinned release. Check the connection and retry.")?;
        Some((pin, bytes))
    };
    gio::spawn_blocking(move || {
        if task.is_cancelled() {
            return Err("Cancelled".to_owned());
        }
        let paths = paths(p);
        match payload {
            Some((pin, bytes)) => paths.publish(old.as_ref(), pin, bytes.as_ref(), &task),
            None => paths.remove(old.as_ref().ok_or("No installed copy to remove.")?),
        }
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Couldn’t finish the change.")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::PROJECTS;
    #[test]
    fn only_fixed_artifacts_and_known_projects() {
        for p in PINS {
            assert!(
                PROJECTS
                    .iter()
                    .any(|e| p.slug == e.slug && !e.repo.is_empty())
            );
            assert_eq!(p.digest.len(), 64);
            assert!(p.digest.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(sources::version(p.tag) && sources::version(p.asset));
            assert!(p.size < 64 * 1024 * 1024);
        }
    }

    #[test]
    fn verified_install_update_and_removal_leave_other_files_alone() {
        let tmp = std::env::temp_dir().join(format!("labs-{}", glib::uuid_string_random()));
        fs::create_dir(&tmp).unwrap();
        for slug in ["bloodfetch", "switchblade"] {
            let paths = Paths {
                project: PROJECTS.iter().find(|p| p.slug == slug).unwrap(),
                root: tmp.join(slug),
                link: tmp.join("bin").join(slug),
            };
            let task = gio::Cancellable::new();
            let bytes = b"\x7fELFtest";
            let mut pin = Pin {
                slug,
                arch: "x86_64",
                tag: "v1",
                asset: "test",
                size: bytes.len(),
                digest: "7a603f26f456e7c130bdb2e456f21e24e3d1ff93170168b5424fdd8f372f8866",
            };
            assert!(paths.publish(None, &pin, b"not real", &task).is_err());
            assert!(paths.read(true).unwrap().is_none());
            paths.publish(None, &pin, bytes, &task).unwrap();
            let old = paths.read(true).unwrap().unwrap();
            pin.tag = "v2";
            paths.publish(Some(&old), &pin, bytes, &task).unwrap();
            let new = paths.read(true).unwrap().unwrap();
            assert!(paths.remove(&old).is_err());
            paths.remove(&new).unwrap();
            fs::write(&paths.link, b"mine").unwrap();
            assert!(paths.publish(None, &pin, bytes, &task).is_err());
            assert_eq!(fs::read(&paths.link).unwrap(), b"mine");
        }
        fs::remove_dir_all(tmp).unwrap();
    }
}

//! Application identity is for presentation only. Controls always receive the
//! original PID, start time, credentials and kernel name from /proc/PID/stat.
use super::{OwnerName, Process};
use std::collections::HashMap;

pub(super) fn cgroup(text: &str) -> &str {
    text.lines()
        .find_map(|line| line.strip_prefix("0::/"))
        .or_else(|| {
            text.lines()
                .find_map(|line| line.split_once(":name=systemd:/").map(|(_, path)| path))
        })
        .unwrap_or_default()
}

pub(super) fn search(name: &str, alias: &str) -> String {
    if name == alias {
        name.to_lowercase()
    } else {
        format!("{name}\n{alias}").to_lowercase()
    }
}

// GNOME and Flatpak launch separate instances of a desktop ID in transient
// scopes. Ignore instance IDs, including when helpers moved into sub-cgroups.
fn app_unit(unit: &str) -> Option<String> {
    let app = unit.strip_prefix("app-")?;
    let app = app
        .strip_prefix("gnome-")
        .or_else(|| app.strip_prefix("flatpak-"))
        .unwrap_or(app);
    let name = if let Some(scope) = app.strip_suffix(".scope") {
        let (base, suffix) = scope.rsplit_once('-')?;
        if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        base
    } else {
        app.strip_suffix(".service")?.split('@').next()?
    };
    (!name.is_empty()).then(|| name.replace(r"\x2d", "-"))
}

pub(super) fn system_unit(path: &str) -> Option<&str> {
    let unit = path.strip_prefix("system.slice/")?;
    (!unit.contains('/') && (unit.ends_with(".service") || unit.ends_with(".scope")))
        .then_some(unit)
}

fn launcher(name: &str) -> bool {
    matches!(
        name,
        "systemd"
            | "init"
            | "kthreadd"
            | "gnome-shell"
            | "gnome-session-b"
            | "dbus-daemon"
            | "dbus-broker"
            | "sshd"
            | "sshd-session"
            | "sudo"
            | "sh"
            | "bash"
            | "dash"
            | "zsh"
            | "fish"
            | "tmux: server"
            | "env"
    )
}

pub(super) fn identify(processes: &[Process]) -> Vec<OwnerName> {
    // Only shared-session descendants need parent traversal. Scopes and
    // services identify themselves, even after reparenting.
    let mut by_pid = None;
    processes
        .iter()
        .map(|p| {
            let uid = p.target.owner.uid;
            let name = p
                .cgroup
                .split('/')
                .find_map(app_unit)
                .or_else(|| {
                    system_unit(&p.cgroup)?
                        .strip_suffix(".service")
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| {
                    // In shared sessions don't swallow independent programs under
                    // a login shell or session manager. Bound malformed parent chains.
                    let mut root = p;
                    for _ in 0..32 {
                        if root.parent <= 2 {
                            break;
                        }
                        let parents = by_pid.get_or_insert_with(|| {
                            processes
                                .iter()
                                .map(|p| (p.target.pid, p))
                                .collect::<HashMap<_, _>>()
                        });
                        let Some(&parent) = parents.get(&root.parent) else {
                            break;
                        };
                        if parent.target.start > root.target.start
                            || parent.target.owner.uid != uid
                            || parent.cgroup != p.cgroup
                            || launcher(&parent.target.owner.name)
                        {
                            break;
                        }
                        root = parent;
                    }
                    root.target.owner.name.clone()
                });
            OwnerName { uid, name }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_systemd_cgroups_and_transient_desktop_ids() {
        assert_eq!(
            cgroup("1:name=systemd:/legacy\n0::/user.slice/example\n"),
            "user.slice/example"
        );
        assert_eq!(cgroup("1:name=systemd:/legacy\n"), "legacy");
        assert_eq!(
            app_unit("app-org.example.Editor@abcd.service").as_deref(),
            Some("org.example.Editor")
        );
        assert_eq!(app_unit("app.slice"), None);
        assert_eq!(app_unit("session-3.scope"), None);
        assert_eq!(system_unit("system.slice/user.service/group"), None);
    }
}

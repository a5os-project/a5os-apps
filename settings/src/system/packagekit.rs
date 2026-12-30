//! PackageKit transactions reply before the work is complete. Subscribe before
//! starting each request and wait for Finished, even when Cancel succeeds.
use crate::services::{Props, Service};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

const SERVICE: &str = "org.freedesktop.PackageKit";
const ROOT: &str = "/org/freedesktop/PackageKit";
const TRANSACTION: &str = "org.freedesktop.PackageKit.Transaction";
// PackageKit's PkBitfield uses 1 << the corresponding enum value.
const ONLY_TRUSTED: u64 = 1 << 1;
const INSTALLED: u64 = 1 << 2;

#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Restart {
    #[default]
    None,
    Applications,
    Session,
    System,
}

pub struct Package {
    pub id: String,
    pub name: String,
    pub version: String,
    pub arch: String,
    pub summary: String,
    pub installed: Option<String>,
    info: u32,
}

impl Package {
    fn parse((info, id, summary): (u32, String, String)) -> Option<Self> {
        let [name, version, arch, _] = id.split(';').collect::<Vec<_>>().try_into().ok()?;
        if name.is_empty() || version.is_empty() {
            return None;
        }
        Some(Self {
            name: name.into(),
            version: version.into(),
            arch: arch.into(),
            id,
            summary,
            installed: None,
            // Newer daemons encode update severity in the upper 16 bits.
            info: info & 0xffff,
        })
    }

    pub fn blocked(&self) -> bool {
        matches!(self.info, 9 | 23 | 25)
    }

    pub fn security(&self) -> bool {
        self.info == 8
    }
}

#[derive(Clone)]
pub struct Cancel(Service, glib::variant::ObjectPath);

impl Cancel {
    pub async fn request(&self) -> bool {
        self.0
            .call(&self.1, TRANSACTION, "Cancel", None)
            .await
            .is_ok()
    }
}

pub enum Progress {
    Stage(&'static str),
    Percentage(u32),
    Status(&'static str),
    Cancel(Option<Cancel>),
    Restart(Restart),
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    Failed(&'static str),
}

impl From<glib::Error> for Failure {
    fn from(error: glib::Error) -> Self {
        match gio::DBusError::remote_error(&error).as_deref() {
            Some(
                "org.freedesktop.PackageKit.Denied"
                | "org.freedesktop.PackageKit.Transaction.RefusedByPolicy"
                | "org.freedesktop.DBus.Error.AccessDenied",
            ) => failure(48),
            _ => Self::Failed(
                "Could not reach PackageKit. Check the system update service and try again.",
            ),
        }
    }
}

// Raw backend messages can include private repository URLs.
fn failure(code: u32) -> Failure {
    Failure::Failed(match code {
        2 | 10 | 37 | 43 | 64 => {
            "Check your network connection and package sources, then try again."
        }
        5 | 30 | 31 | 50 | 51 => {
            "A package or source signature could not be verified. Check your package sources."
        }
        13 | 35 | 36 | 39 => {
            "Package dependencies conflict. Review the packages in APT before trying again."
        }
        17 | 65 => return Failure::Cancelled,
        26 | 67 => "Another package manager is busy. Wait for it to finish and try again.",
        46 => "Free up disk space and try again.",
        48 => "Authorization was denied. Check again to retry.",
        _ => "PackageKit could not finish. Check again to see which updates remain.",
    })
}

type Result<T> = std::result::Result<T, Failure>;
type Report = Rc<dyn Fn(Progress)>;

#[derive(Default)]
struct Response {
    packages: Vec<Package>,
    error: Option<Failure>,
    exit: Option<u32>,
}

impl Response {
    fn package(&mut self, data: (u32, String, String)) {
        if let Some(package) = Package::parse(data) {
            self.packages.push(package);
        } else {
            self.error = Some(Failure::Failed(
                "PackageKit returned an invalid package ID.",
            ));
        }
    }

    fn finish(self) -> Result<Vec<Package>> {
        match (self.exit, self.error) {
            (Some(3 | 9), _) => Err(Failure::Cancelled),
            (_, Some(error)) => Err(error),
            (Some(1), _) => Ok(self.packages),
            (Some(4 | 8), _) => Err(failure(30)),
            (Some(_), _) => Err(failure(0)),
            (None, _) => Err(Failure::Failed(
                "Lost contact with PackageKit. Work may still be in progress. Check again before retrying.",
            )),
        }
    }
}

async fn transaction(
    service: &Service,
    method: &'static str,
    args: glib::Variant,
    report: &Report,
) -> Result<Vec<Package>> {
    let (path,) = service
        .call(ROOT, SERVICE, "CreateTransaction", None)
        .await?
        .get::<(glib::variant::ObjectPath,)>()
        .ok_or(Failure::Failed(
            "PackageKit returned an invalid transaction.",
        ))?;
    let response = Rc::new(RefCell::new(Response::default()));
    let done = gio::Cancellable::new();
    let cancel = Cancel(service.clone(), path.clone());
    let _owner = service.connection().subscribe_to_signal(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        Some(SERVICE),
        gio::DBusSignalFlags::NONE,
        glib::clone!(
            #[strong]
            done,
            move |_| done.cancel()
        ),
    );
    let _signals = service.connection().subscribe_to_signal(
        Some(SERVICE),
        None,
        None,
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        glib::clone!(
            #[strong]
            response,
            #[strong]
            done,
            #[strong]
            report,
            move |signal| {
                if done.is_cancelled() {
                    return;
                }
                let data = signal.parameters;
                if signal.interface_name == "org.freedesktop.DBus.Properties"
                    && signal.signal_name == "PropertiesChanged"
                    && let Some((iface, props, _)) = data.get::<(String, Props, Vec<String>)>()
                    && iface == TRANSACTION
                {
                    if let Some(status) = props.get("Status").and_then(|v| v.get::<u32>()) {
                        report(Progress::Status(match status {
                            8 | 20..=25 => "Downloading packages and metadata…",
                            9 | 10 | 16 => "Applying package changes…",
                            11 => "Cleaning up…",
                            13 => "Checking dependencies…",
                            14 => "Verifying signatures…",
                            19 => "Cancelling…",
                            30 => "Waiting for another package manager…",
                            31 => "Waiting for authorization…",
                            _ => "Waiting for PackageKit to finish…",
                        }));
                    }
                    if let Some(percent) = props.get("Percentage").and_then(|v| v.get::<u32>()) {
                        report(Progress::Percentage(percent));
                    }
                    if let Some(allowed) = props.get("AllowCancel").and_then(|v| v.get::<bool>()) {
                        report(Progress::Cancel(allowed.then(|| cancel.clone())));
                    }
                    return;
                }
                if signal.interface_name != TRANSACTION {
                    return;
                }
                let mut result = response.borrow_mut();
                match signal.signal_name {
                    "Package" if let Some(package) = data.get() => result.package(package),
                    "Packages"
                        if let Some((packages,)) = data.get::<(Vec<(u32, String, String)>,)>() =>
                    {
                        for package in packages {
                            result.package(package);
                        }
                    }
                    "RequireRestart" if let Some((kind, _)) = data.get::<(u32, String)>() => {
                        report(Progress::Restart(match kind {
                            2 => Restart::Applications,
                            3 | 5 => Restart::Session,
                            4 | 6 => Restart::System,
                            _ => Restart::None,
                        }));
                    }
                    "ErrorCode" if let Some((code, _)) = data.get::<(u32, String)>() => {
                        result.error = Some(failure(code));
                    }
                    "Finished" => {
                        result.exit = data.get::<(u32, u32)>().map(|r| r.0);
                        done.cancel();
                    }
                    "Destroy" => done.cancel(),
                    _ => {}
                }
            }
        ),
    );
    service
        .call(
            &path,
            TRANSACTION,
            "SetHints",
            Some((vec!["interactive=true", "supports-plural-signals=true"],).to_variant()),
        )
        .await?;
    service.call(&path, TRANSACTION, method, Some(args)).await?;
    let _ = glib::future_with_timeout(Duration::from_secs(3600), done.future()).await;
    report(Progress::Cancel(None));
    response.take().finish()
}

pub async fn check(report: Report) -> Result<Vec<Package>> {
    let service = Service::new(SERVICE).await?;
    transaction(&service, "RefreshCache", (true,).to_variant(), &report).await?;
    report(Progress::Stage("Checking for updates…"));
    let mut updates = transaction(&service, "GetUpdates", (0u64,).to_variant(), &report).await?;
    updates.sort_by(|a, b| {
        (a.blocked(), !a.security(), &a.id).cmp(&(b.blocked(), !b.security(), &b.id))
    });
    updates.dedup_by(|a, b| a.id == b.id);
    if !updates.is_empty() {
        report(Progress::Stage("Reading installed versions…"));
        let names = updates.iter().map(|p| p.name.as_str()).collect::<Vec<_>>();
        let current = transaction(
            &service,
            "Resolve",
            (INSTALLED, names).to_variant(),
            &report,
        )
        .await?;
        let versions: HashMap<_, _> = current
            .iter()
            .map(|p| ((&p.name, &p.arch), &p.version))
            .collect();
        for update in &mut updates {
            update.installed = versions
                .get(&(&update.name, &update.arch))
                .copied()
                .cloned();
        }
    }
    Ok(updates)
}

pub async fn install(ids: Vec<String>, report: Report) -> Result<()> {
    let service = Service::new(SERVICE).await?;
    transaction(
        &service,
        "UpdatePackages",
        (ONLY_TRUSTED, ids).to_variant(),
        &report,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_or_invalid_results_never_become_an_empty_success() {
        let mut response = Response::default();
        response.package((5, "incomplete;1".into(), "".into()));
        response.exit = Some(1);
        assert!(response.finish().is_err());
        assert!(Response::default().finish().is_err());
    }

    #[test]
    fn severity_bits_do_not_hide_security_or_blocked_packages() {
        let package = |info| Package::parse((info, "app;2:1.0;amd64;".into(), "".into())).unwrap();
        assert!(package((7 << 16) | 8).security());
        for info in [9, 23, 25] {
            assert!(package((5 << 16) | info).blocked());
        }
        assert!(!package(5).blocked());
    }
}

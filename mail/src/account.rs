//! Account metadata lives in GNOME Online Accounts. Request authentication
//! only for the selected account, inside the worker doing the transfer.
use crate::Result;
use gtk::{
    gio,
    glib::{self, variant::ObjectPath},
    prelude::*,
};
use std::collections::HashMap;

const GOA: &str = "org.gnome.OnlineAccounts";
const ROOT: &str = "/org/gnome/OnlineAccounts";
const LOGIN: &str = "Sign in again in Online Accounts, then refresh Mail.";
const OFFLINE: &str = "Online Accounts is unavailable. Check your desktop session and try again.";
type Properties = HashMap<String, glib::Variant>;
type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;

#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub ssl: bool,
}

impl Server {
    fn new(props: &Properties, proto: &str, email: &str) -> Option<Self> {
        let yes = |key| {
            props
                .get(&format!("{proto}{key}"))
                .and_then(|v| v.get::<bool>())
                .unwrap_or_default()
        };
        let text = |key| {
            props
                .get(&format!("{proto}{key}"))
                .and_then(|v| v.str())
                .unwrap_or_default()
        };
        let ssl = yes("UseSsl");
        if !yes("Supported") || !(ssl || yes("UseTls")) {
            return None;
        }
        let default_port = match (proto, ssl) {
            ("Imap", true) => 993,
            ("Imap", false) => 143,
            (_, true) => 465,
            (_, false) => 587,
        };
        let address = gio::NetworkAddress::parse(text("Host"), default_port).ok()?;
        let host = address.hostname().to_string();
        if host.is_empty()
            || host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "/@".contains(c))
        {
            return None;
        }
        let user = text("UserName");
        Some(Self {
            host,
            port: address.port(),
            user: if user.is_empty() { email } else { user }.to_owned(),
            ssl,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    path: String,
    pub email: String,
    pub name: String,
    pub imap: Server,
    pub smtp: Option<Server>,
    pub oauth: bool,
    pub smtp_auth: bool,
}

fn request(
    path: &str,
    interface: &str,
    method: &str,
    args: Option<glib::Variant>,
) -> Result<glib::Variant> {
    let bus =
        gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|_| OFFLINE)?;
    bus.call_sync(
        Some(GOA),
        path,
        interface,
        method,
        args.as_ref(),
        None,
        gio::DBusCallFlags::NONE,
        30_000,
        gio::Cancellable::NONE,
    )
    .map_err(|_| if path == ROOT { OFFLINE } else { LOGIN })
}

pub fn accounts() -> Result<Vec<Account>> {
    let result = request(
        ROOT,
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        None,
    )?;
    let (objects,) = result.get::<(Objects,)>().ok_or(OFFLINE)?;
    let mut list = Vec::new();
    let mut unsupported = false;
    for (path, interfaces) in objects {
        if interfaces
            .get("org.gnome.OnlineAccounts.Account")
            .and_then(|account| account.get("MailDisabled"))
            .and_then(|v| v.get::<bool>())
            == Some(true)
        {
            continue;
        }
        let Some(mail) = interfaces.get("org.gnome.OnlineAccounts.Mail") else {
            continue;
        };
        let Some(email) = mail
            .get("EmailAddress")
            .and_then(|v| v.str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(imap) = Server::new(mail, "Imap", email) else {
            unsupported = true;
            continue;
        };
        let oauth = interfaces.contains_key("org.gnome.OnlineAccounts.OAuth2Based");
        if !oauth && !interfaces.contains_key("org.gnome.OnlineAccounts.PasswordBased") {
            unsupported = true;
            continue;
        }
        list.push(Account {
            path: path.to_string(),
            email: email.into(),
            imap,
            oauth,
            name: mail
                .get("Name")
                .and_then(|v| v.str())
                .unwrap_or_default()
                .into(),
            smtp: Server::new(mail, "Smtp", email),
            smtp_auth: mail
                .get("SmtpUseAuth")
                .and_then(|v| v.get())
                .unwrap_or(true)
                || oauth,
        });
    }
    if list.is_empty() && unsupported {
        return Err("Choose an account that supports IMAP over TLS in Online Accounts.");
    }
    list.sort_by(|a, b| a.email.cmp(&b.email));
    Ok(list)
}

impl Account {
    pub fn identity(&self) -> (String, String) {
        (self.path.clone(), self.email.clone())
    }

    pub fn authorize(&self, outgoing: bool) -> Result<String> {
        // An open draft must not send through a newly reconfigured account.
        if !accounts()?.contains(self) {
            return Err("This account changed. Refresh Mail and check the sender.");
        }
        if outgoing && !self.smtp_auth {
            return Ok(String::new());
        }
        let response = if self.oauth {
            request(
                &self.path,
                "org.gnome.OnlineAccounts.OAuth2Based",
                "GetAccessToken",
                None,
            )?
        } else {
            let purpose = if outgoing {
                "smtp-password"
            } else {
                "imap-password"
            };
            request(
                &self.path,
                "org.gnome.OnlineAccounts.PasswordBased",
                "GetPassword",
                Some((purpose,).to_variant()),
            )?
        };
        response
            .try_child_value(0)
            .and_then(|s| s.get::<String>())
            .filter(|s| !s.is_empty())
            .ok_or(LOGIN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_tls_and_honor_explicit_ports() {
        let mut props = Properties::from([
            ("ImapHost".into(), "imap.example.test".to_variant()),
            ("ImapSupported".into(), true.to_variant()),
        ]);
        let email = "a@example.test";
        assert!(Server::new(&props, "Imap", email).is_none());
        props.insert("ImapUseTls".into(), true.to_variant());
        let server = Server::new(&props, "Imap", email).unwrap();
        assert!(!server.ssl);
        assert_eq!(server.port, 143);
        assert_eq!(server.user, email);
        props.insert("ImapUseSsl".into(), true.to_variant());
        assert_eq!(Server::new(&props, "Imap", email).unwrap().port, 993);
        props.insert("ImapHost".into(), "imap.example.test:1993".to_variant());
        let server = Server::new(&props, "Imap", email).unwrap();
        assert_eq!(server.host, "imap.example.test");
        assert_eq!(server.port, 1993);
    }
}

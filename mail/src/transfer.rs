//! Blocking transports run off the GTK thread. Never surface server replies
//! verbatim, as these may include addresses or authentication material.
mod moves;
use crate::{
    Result,
    account::{self, Account},
    connection::{self, Request, Stream},
    message::{self, Header, Letter},
};
use imap::{Session, types::Flag};
use lettre::{
    SmtpTransport, Transport,
    transport::smtp::authentication::{Credentials, Mechanism},
};
pub use moves::{MoveJob, Special};
use std::{
    net::TcpStream,
    sync::{Arc, Mutex},
    time::Duration,
};

pub const PAGE: u32 = 40;
pub(crate) const CONNECTION: &str =
    "Couldn’t connect securely. Check your network and the server in Online Accounts.";
const CHANGED: &str = "This mailbox changed. Refresh it before trying again.";
const LOGIN: &str =
    "The mail server didn’t accept the sign-in. Check Online Accounts and try again.";
const TIMEOUT: Duration = Duration::from_secs(30);

struct OAuth<'a>(&'a str, &'a str);
impl imap::Authenticator for OAuth<'_> {
    type Response = String;
    fn process(&self, challenge: &[u8]) -> String {
        if challenge.is_empty() {
            format!("user={}\x01auth=Bearer {}\x01\x01", self.0, self.1)
        } else {
            String::new()
        }
    }
}

struct Live {
    session: Session<Stream>,
    socket: TcpStream,
}

fn connect(account: &Account, request: &Request) -> Result<Live> {
    if request.cancelled() {
        return Err(CONNECTION);
    }
    let access = account.authorize(false)?;
    let server = &account.imap;
    let (client, socket) = connection::secure(server, TIMEOUT, request)?;
    let session = if account.oauth {
        client.authenticate("XOAUTH2", &OAuth(&server.user, &access))
    } else {
        client.login(&server.user, access)
    }
    .map_err(|_| LOGIN)?;
    Ok(Live { session, socket })
}

#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    pub uid: u32,
    pub header: Header,
    pub read: bool,
    pub starred: bool,
    pub size: u32,
}

#[derive(PartialEq, Eq)]
pub struct Page {
    pub folders: Vec<String>,
    pub special: Special,
    pub items: Vec<Item>,
    pub off_page: Option<Item>,
    pub validity: u32,
    pub count: u32,
    pub offset: u32,
}

#[derive(Clone)]
pub struct Folder {
    pub account: Account,
    pub name: String,
    pub query: String,
    idle: Arc<Mutex<Option<Live>>>,
}

// UID SEARCH accepts an IMAP expression verbatim. Keep user input inside
// a quoted string and fit the entire command inside a 4 KiB command line.
fn search_expression(query: &str) -> Result<String> {
    if query.len() > 900 || query.chars().any(char::is_control) {
        return Err("Use a shorter search without line breaks.");
    }
    let charset = if query.is_ascii() {
        ""
    } else {
        "CHARSET UTF-8 "
    };
    let quoted = query.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!(
        "{charset}OR FROM \"{quoted}\" SUBJECT \"{quoted}\""
    ))
}

// IMAP4rev1 uses modified UTF-7 in LIST. Keep the wire name for EXAMINE.
pub fn folder_title(name: &str) -> String {
    if name.eq_ignore_ascii_case("INBOX") {
        return "Inbox".into();
    }
    let mut plain = String::new();
    let mut rest = name;
    while let Some((head, tail)) = rest.split_once('&') {
        plain.push_str(head);
        let Some((code, after)) = tail.split_once('-') else {
            return name.to_owned();
        };
        rest = after;
        if code.is_empty() {
            plain.push('&');
            continue;
        }
        if !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b','))
        {
            return name.to_owned();
        }
        let mut encoded = code.replace(',', "/");
        while !encoded.len().is_multiple_of(4) {
            encoded.push('=');
        }
        let bytes = gtk::glib::base64_decode(&encoded);
        if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
            return name.to_owned();
        }
        for ch in char::decode_utf16(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes),
        ) {
            match ch {
                Ok(c) if !message::invisible(c) => plain.push(c),
                _ => return name.to_owned(),
            }
        }
    }
    plain.push_str(rest);
    plain
}

impl Folder {
    pub fn new(account: Account, name: String) -> Self {
        Self {
            account,
            name,
            query: String::new(),
            idle: Arc::default(),
        }
    }

    pub fn page(&self, offset: u32, open: Option<&Item>, request: &Request) -> Result<Page> {
        self.fetch_page(offset, open, connect(&self.account, request)?)
    }

    pub fn sync(&self, offset: u32, open: Option<&Item>, request: &Request) -> Result<Page> {
        let previous = self.idle.lock().unwrap().take();
        if let Some(live) = previous {
            if !account::accounts()?.contains(&self.account) {
                return Err("The account changed. Refresh Mail to reconnect.");
            }
            request.watch(&live.socket)?;
            if let Ok(page) = self.fetch_page(offset, open, live) {
                return Ok(page);
            }
        }
        // The server may have closed an idle connection. Retry only reads.
        self.page(offset, open, request)
    }

    fn fetch_page(&self, offset: u32, open: Option<&Item>, mut live: Live) -> Result<Page> {
        let client = &mut live.session;
        let mut folders = vec!["INBOX".to_string()];
        let mut special = Special::default();
        if let Ok(names) = client.list(Some(""), Some("*")) {
            for name in names.iter() {
                if !name.name().eq_ignore_ascii_case("INBOX")
                    && !name
                        .attributes()
                        .contains(&imap_proto::NameAttribute::NoSelect)
                {
                    special.observe(name.name(), name.attributes());
                    folders.push(name.name().to_owned());
                }
            }
        }
        if !folders.contains(&self.name) {
            folders.push(self.name.clone());
        }
        let mailbox = client
            .examine(&self.name)
            .map_err(|_| "Couldn’t open this folder. Refresh or choose another folder.")?;
        let hits = if self.query.is_empty() {
            None
        } else {
            let mut ids = client.uid_search(search_expression(&self.query)?)
                .map_err(|_| "The server couldn’t search this folder. Try a different sender or subject.")?
                .into_iter().collect::<Vec<_>>();
            ids.sort_unstable_by(|a, b| b.cmp(a));
            Some(ids)
        };
        let count = hits.as_ref().map_or(mailbox.exists, |ids| ids.len() as u32);
        let open = open
            .filter(|item| count > PAGE && hits.as_ref().is_none_or(|ids| ids.contains(&item.uid)));
        let offset = offset.min(count.saturating_sub(1) / PAGE * PAGE);
        let mut items = Vec::new();
        if count > 0 {
            const HEADERS: &str = "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER]<0.65536>)";
            let rows = if let Some(ids) = hits {
                let page = ids
                    .iter()
                    .skip(offset as usize)
                    .take(PAGE as usize)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                client.uid_fetch(page, HEADERS)
            } else {
                let end = count - offset;
                let start = end.saturating_sub(PAGE) + 1;
                client.fetch(format!("{start}:{end}"), HEADERS)
            }
            .map_err(|_| "Couldn’t load the message list. Refresh to try again.")?;
            for row in rows.iter() {
                let Some(uid) = row.uid else { continue };
                let Some(header) = row.header().and_then(message::summary) else {
                    continue;
                };
                items.push(Item {
                    uid,
                    header,
                    size: row.size.unwrap_or_default(),
                    read: row.flags().contains(&Flag::Seen),
                    starred: row.flags().contains(&Flag::Flagged),
                });
            }
            if items.is_empty() {
                return Err("The server returned no readable headers. Refresh this folder.");
            }
            items.sort_by_key(|row| std::cmp::Reverse(row.uid));
        }
        // A missing row can mean that new arrivals pushed it off this page
        // or that it was removed by another client. Check before retaining it.
        let mut off_page = None;
        if let Some(item) = open.filter(|o| !items.iter().any(|i| i.uid == o.uid)) {
            let rows = client
                .uid_fetch(item.uid.to_string(), "(UID FLAGS)")
                .map_err(|_| CONNECTION)?;
            if let Some(row) = rows.iter().find(|r| r.uid == Some(item.uid)) {
                off_page = Some(Item {
                    read: row.flags().contains(&Flag::Seen),
                    starred: row.flags().contains(&Flag::Flagged),
                    ..item.clone()
                });
            }
        }
        *self.idle.lock().unwrap() = Some(live);
        Ok(Page {
            folders,
            special,
            items,
            off_page,
            count,
            offset,
            validity: mailbox.uid_validity.ok_or(CHANGED)?,
        })
    }

    fn session(&self, validity: u32, write: bool, request: &Request) -> Result<Live> {
        let select = |live: &mut Live| {
            if write {
                live.session.select(&self.name)
            } else {
                live.session.examine(&self.name)
            }
        };
        let validate = |mailbox: imap::types::Mailbox, live| {
            if mailbox.uid_validity != Some(validity) {
                Err(CHANGED)
            } else if write && mailbox.is_read_only {
                Err("This folder is read-only. Check its permissions.")
            } else {
                Ok(live)
            }
        };
        // Take the session out while using it. Never hold a mutex over I/O,
        // and never replay a write after a connection error.
        let previous = self.idle.lock().unwrap().take();
        if let Some(mut live) = previous {
            if !account::accounts()?.contains(&self.account) {
                return Err("This account changed. Refresh Mail.");
            }
            request.watch(&live.socket)?;
            if let Ok(mailbox) = select(&mut live) {
                return validate(mailbox, live);
            }
        }
        let mut live = connect(&self.account, request)?;
        let mailbox = select(&mut live).map_err(|_| CHANGED)?;
        validate(mailbox, live)
    }

    pub fn read(&self, validity: u32, item: &Item, request: &Request) -> Result<Letter> {
        if item.size as usize > message::LIMIT {
            return Err(message::TOO_LARGE);
        }
        let mut live = self.session(validity, false, request)?;
        let response = live
            .session
            .uid_fetch(
                item.uid.to_string(),
                format!("(UID BODY.PEEK[]<0.{}>)", message::LIMIT + 1),
            )
            .map_err(|_| CONNECTION)?;
        let bytes = response
            .iter()
            .find(|f| f.uid == Some(item.uid))
            .and_then(|f| f.body())
            .ok_or(CHANGED)?;
        if request.cancelled() {
            return Err(CONNECTION);
        }
        *self.idle.lock().unwrap() = Some(live);
        message::parse(bytes)
    }

    pub fn flag(&self, validity: u32, uid: u32, flag: Flag<'static>, enabled: bool) -> Result<()> {
        let mut live = self.session(validity, true, &Request::default())?;
        let client = &mut live.session;
        let mode = if enabled { "+" } else { "-" };
        let result = client
            .uid_store(uid.to_string(), format!("{mode}FLAGS ({flag})"))
            .map_err(|_| "Couldn’t update the message. Check folder permissions.")?;
        let result = if result.iter().any(|row| row.uid == Some(uid)) {
            result
        } else {
            client
                .uid_fetch(uid.to_string(), "(UID FLAGS)")
                .map_err(|_| CHANGED)?
        };
        let verified = result
            .iter()
            .any(|row| row.uid == Some(uid) && row.flags().contains(&flag) == enabled);
        *self.idle.lock().unwrap() = Some(live);
        if verified { Ok(()) } else { Err(CHANGED) }
    }
}

pub fn send(account: &Account, message: lettre::Message) -> Result<()> {
    let server = account
        .smtp
        .as_ref()
        .ok_or("Enable secure SMTP in Online Accounts to send mail.")?;
    let access = account.authorize(true)?;
    let mut builder = if server.ssl {
        SmtpTransport::relay(&server.host)
    } else {
        SmtpTransport::starttls_relay(&server.host)
    }
    .map_err(|_| CONNECTION)?
    .port(server.port)
    .timeout(Some(TIMEOUT));
    if account.smtp_auth {
        builder = builder.credentials(Credentials::new(server.user.clone(), access));
        if account.oauth {
            builder = builder.authentication(vec![Mechanism::Xoauth2]);
        }
    }
    builder.build().send(&message).map(|_| ()).map_err(|e| {
        if e.is_permanent() {
            "The server rejected this message. Check the recipients and your sending account before trying again."
        } else if e.is_transient() {
            "The server temporarily refused this message. It wasn’t sent. Try again later."
        } else {
            "Delivery wasn’t confirmed. Check Sent and your SMTP settings before trying again."
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_is_a_single_quoted_expression() {
        assert_eq!(
            search_expression(r#"A "note" \ B"#).unwrap(),
            r#"OR FROM "A \"note\" \\ B" SUBJECT "A \"note\" \\ B""#
        );
        assert!(
            search_expression("Café")
                .unwrap()
                .starts_with("CHARSET UTF-8 ")
        );
        assert!(search_expression("hello\r\n").is_err());
        assert!(search_expression(&"x".repeat(901)).is_err());
    }

    #[test]
    fn folder_names_are_decoded_for_display_only() {
        assert_eq!(folder_title("Envoy&AOk-s"), "Envoyés");
        assert_eq!(folder_title("A &- B"), "A & B");
        assert_eq!(folder_title("A & B"), "A & B");
        assert_eq!(folder_title("Archives/&ZeVnLIqe-"), "Archives/日本語");
    }
}

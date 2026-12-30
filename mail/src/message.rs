//! Keep untrusted mail as text. No remote images, HTML engine or automatic opens.
use crate::Result;
use lettre::message::{Attachment, Mailbox, Mailboxes, MultiPart, SinglePart, header::ContentType};
use mail_parser::{Message, MessageParser};
use percent_encoding::percent_decode_str;
use std::{collections::HashSet, io::Read, path::Path, sync::Arc};

pub const LIMIT: usize = 25 * 1024 * 1024;
pub const MAX_FILES: usize = 100;
pub const TOO_LARGE: &str =
    "This message exceeds the 25 MiB limit. Open it in your provider’s webmail.";
const INVALID: &str = "This file doesn’t contain a readable email message.";

#[derive(Clone, PartialEq, Eq)]
pub struct Header {
    pub from: String,
    pub address: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub date: Option<i64>,
    pub reply: Vec<String>,
    pub id: Option<String>,
    pub references: Vec<String>,
}

impl Header {
    pub fn title(&self) -> &str {
        if self.subject.is_empty() {
            "(No subject)"
        } else {
            &self.subject
        }
    }
}

pub(crate) fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !invisible(*c))
        .take(1024)
        .collect::<String>()
        .trim()
        .to_owned()
}

// Never turn a truncated or edited address into the recipient of a reply.
fn mailbox(value: &str) -> String {
    if value.len() > 254
        || value.chars().any(invisible)
        || value.trim().parse::<lettre::Address>().is_err()
    {
        return String::new();
    }
    value.trim().to_owned()
}

fn addresses(list: Option<mail_parser::AddressList<'_>>) -> Vec<String> {
    list.into_iter()
        .flat_map(|list| list.mailboxes())
        .filter_map(|m| m.address().map(mailbox))
        .filter(|s| !s.is_empty())
        .collect()
}

fn message_id(id: &str) -> Option<String> {
    (!id.is_empty()
        && id.len() <= 512
        && id
            .bytes()
            .all(|c| c.is_ascii_graphic() && c != b'<' && c != b'>'))
    .then(|| format!("<{id}>"))
}

fn header(m: &Message<'_>) -> Header {
    let sender = m.from().and_then(|a| a.first());
    let address = sender
        .and_then(|s| s.address())
        .map(mailbox)
        .unwrap_or_default();
    let from = sender
        .and_then(|s| s.name())
        .map(clean)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if address.is_empty() {
                "Unknown sender".into()
            } else {
                address.clone()
            }
        });
    let reply = addresses(m.reply_to().or_else(|| m.from()));
    let references = m
        .references()
        .or_else(|| m.in_reply_to())
        .into_iter()
        .flat_map(|v| v.iter())
        .filter_map(message_id)
        .collect();
    Header {
        from,
        address,
        reply,
        to: addresses(m.to()),
        cc: addresses(m.cc()),
        subject: m.subject().map(clean).unwrap_or_default(),
        date: m.date().map(|d| d.to_timestamp()),
        id: m.message_id().and_then(message_id),
        references,
    }
}

pub fn summary(bytes: &[u8]) -> Option<Header> {
    MessageParser::default()
        .parse_headers(bytes)
        .as_ref()
        .map(header)
}

#[derive(Clone)]
pub struct FilePart {
    pub name: String,
    pub bytes: Arc<[u8]>,
    pub mime: Option<String>,
}

pub struct Letter {
    pub header: Header,
    pub text: String,
    pub files: Vec<FilePart>,
}

pub fn parse(bytes: &[u8]) -> Result<Letter> {
    if bytes.len() > LIMIT {
        return Err(TOO_LARGE);
    }
    let m = MessageParser::default().parse(bytes).ok_or(INVALID)?;
    if m.from().is_none() && m.to().is_none() && m.subject().is_none() && m.date().is_none() {
        return Err(INVALID);
    }
    let mut text = String::new();
    for part in m.text_body() {
        if let Some(content) = part.text() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            if part.is_content_type("text", "html") {
                text.push_str(crate::links::plain_html(&content).trim_end());
            } else {
                text.push_str(content.trim_end());
            }
        }
    }
    let mut files = vec![];
    let mut remaining = LIMIT;
    for part in m.attachments() {
        if files.len() == MAX_FILES {
            return Err("This message has more than 100 attachments.");
        }
        let name = part
            .attachment_name()
            .and_then(|n| n.rsplit(['/', '\\']).next())
            .map(clean)
            .filter(|s| !s.is_empty() && !s.starts_with('.'))
            .unwrap_or_else(|| format!("Attachment {}", files.len() + 1));
        let data = part.decoded();
        remaining = remaining.checked_sub(data.len()).ok_or(TOO_LARGE)?;
        files.push(FilePart {
            name,
            bytes: Arc::from(data.as_ref()),
            mime: part
                .content_type()
                .and_then(|ty| Some(format!("{}/{}", ty.ctype(), ty.subtype()?))),
        });
    }
    Ok(Letter {
        header: header(&m),
        text: text.replace('\0', "�").replace("\r\n", "\n"),
        files,
    })
}

pub fn read_file(path: &Path) -> Result<FilePart> {
    let err = "Couldn’t read this file. Check its location and permissions.";
    if !path.is_file() {
        return Err(err);
    }
    let file = std::fs::File::open(path).map_err(|_| err)?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(err);
    }
    let mut data = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| err)?;
    if data.len() > LIMIT {
        return Err("Choose a file smaller than 25 MiB.");
    }
    let name = clean(&path.file_name().ok_or(err)?.to_string_lossy());
    Ok(FilePart {
        name,
        bytes: data.into(),
        mime: None,
    })
}

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    #[serde(skip)]
    pub text: String,
    pub reply_id: Option<String>,
    pub references: Vec<String>,
    #[serde(skip)]
    pub files: Vec<FilePart>,
    pub original_recipients: Vec<String>,
}

pub struct Prepared {
    pub message: lettre::Message,
    pub details: String,
}

// People often paste a semicolon-delimited list. Delimiters in a quoted
// display name are part of the name and must survive the conversion.
fn recipients(field: &str) -> Option<Mailboxes> {
    let mut list = String::new();
    let (mut quote, mut escape) = (false, false);
    for c in field.chars() {
        if escape {
            escape = false;
        } else if c == '\\' && quote {
            escape = true;
        } else if c == '"' {
            quote = !quote;
        }
        list.push(if !quote && c == ';' { ',' } else { c });
    }
    if quote {
        return None;
    }
    list.trim().trim_end_matches(',').trim_end().parse().ok()
}

impl Draft {
    pub fn reply(letter: &Letter, own: &str, all: bool) -> Self {
        let header = &letter.header;
        let subject =
            if header.subject.is_empty() || header.subject.to_lowercase().starts_with("re:") {
                header.subject.clone()
            } else {
                format!("Re: {}", header.subject)
            };
        let mut text = format!("\n\n{} wrote", header.from);
        for line in letter.text.lines() {
            text.push_str("\n> ");
            text.push_str(line);
        }
        let mut used = HashSet::from([own.to_ascii_lowercase()]);
        let mut unique = |list: &[String]| {
            list.iter()
                .filter(|a| used.insert(a.to_ascii_lowercase()))
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut to = unique(&header.reply);
        let mut cc = Vec::new();
        if !own.is_empty() && header.address.eq_ignore_ascii_case(own) && to.is_empty() {
            to = unique(&header.to);
        }
        if to.is_empty() && !header.address.is_empty() {
            to.push(header.address.clone());
        }
        if all {
            cc.extend(unique(&header.to));
            cc.extend(unique(&header.cc));
        }
        let mut references = header.references.clone();
        if let Some(id) = &header.id
            && !references.contains(id)
        {
            references.push(id.clone());
        }
        Self {
            to: to.join(", "),
            cc: cc.join(", "),
            original_recipients: header.to.iter().chain(&header.cc).cloned().collect(),
            subject,
            text,
            reply_id: header.id.clone(),
            references,
            ..Self::default()
        }
    }

    pub fn forward(letter: &Letter) -> Self {
        let h = &letter.header;
        let subject = if h.subject.is_empty() || h.subject.to_ascii_lowercase().starts_with("fwd:")
        {
            h.subject.clone()
        } else {
            format!("Fwd: {}", h.subject)
        };
        let mut text = format!(
            "\n\n---------- Forwarded message ----------\nFrom: {}",
            h.from
        );
        if !h.address.is_empty() && h.from != h.address {
            text.push_str(&format!(" <{}>", h.address));
        }
        text.push_str(&format!("\nSubject: {}", h.subject));
        for (name, list) in [("To", &h.to), ("Cc", &h.cc)] {
            if !list.is_empty() {
                text.push_str(&format!("\n{name}: {}", list.join(", ")));
            }
        }
        text.push_str("\n\n");
        text.push_str(&letter.text);
        Self {
            subject,
            text,
            files: letter.files.clone(),
            original_recipients: h.to.iter().chain(&h.cc).cloned().collect(),
            ..Self::default()
        }
    }

    pub fn mailto(uri: &str) -> Result<Self> {
        const BAD: &str = "This email link is invalid. Check the address and try again.";
        fn decode(value: &str) -> Result<String> {
            let text = percent_decode_str(value).decode_utf8().map_err(|_| BAD)?;
            if text.contains('\0') {
                return Err(BAD);
            }
            Ok(text.into_owned())
        }
        let (_, target) = uri.split_once(':').ok_or(BAD)?;
        let (to, query) = target.split_once('?').unwrap_or((target, ""));
        let mut draft = Self {
            to: decode(to)?,
            ..Self::default()
        };
        for pair in query.split('&') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            match key.to_ascii_lowercase().as_str() {
                "to" | "cc" if !value.is_empty() => {
                    let list = if key.eq_ignore_ascii_case("to") {
                        &mut draft.to
                    } else {
                        &mut draft.cc
                    };
                    if !list.is_empty() {
                        list.push_str(", ");
                    }
                    list.push_str(&decode(value)?);
                }
                "subject" => draft.subject = decode(value)?,
                "body" => draft.text = decode(value)?.replace("\r\n", "\n"),
                _ => {} // Never accept hidden recipients, files or commands from a URI.
            }
        }
        draft.validate_headers()?;
        Ok(draft)
    }

    fn validate_headers(&self) -> Result<()> {
        if self.subject.chars().any(char::is_control) {
            return Err("Remove line breaks and control characters from the subject.");
        }
        if [&self.to, &self.cc, &self.bcc]
            .iter()
            .any(|field| field.chars().any(invisible))
        {
            return Err("An address contains hidden characters. Retype it without formatting.");
        }
        Ok(())
    }

    pub fn prepare(self, from: Mailbox) -> Result<Prepared> {
        self.validate_headers()?;
        if self.files.len() > MAX_FILES
            || self.text.len() + self.files.iter().map(|f| f.bytes.len()).sum::<usize>() > LIMIT
        {
            return Err("Keep the text and attachments under 25 MiB and use at most 100 files.");
        }
        let mut details = format!("From  {}", from.email);
        let id = format!(
            "<{}@{}>",
            gtk::glib::uuid_string_random(),
            from.email.domain()
        );
        let mut builder = lettre::Message::builder()
            .from(from)
            .subject(self.subject)
            .message_id(Some(id));
        // Show exactly the mailboxes used to build the envelope. Display names
        // and pasted comments must never obscure a destination in the review.
        for (name, field, error, add) in [
            (
                "To",
                self.to,
                "Check the To addresses. Separate addresses with commas.",
                lettre::message::MessageBuilder::to as fn(_, _) -> _,
            ),
            (
                "Cc",
                self.cc,
                "Check the Cc addresses. Separate addresses with commas.",
                lettre::message::MessageBuilder::cc,
            ),
            (
                "Bcc",
                self.bcc,
                "Check the Bcc addresses. Separate addresses with commas.",
                lettre::message::MessageBuilder::bcc,
            ),
        ] {
            if field.trim().is_empty() {
                continue;
            }
            let recipients = recipients(&field).ok_or(error)?;
            let mut addresses = Vec::new();
            for recipient in recipients {
                addresses.push(recipient.email.to_string());
                builder = add(builder, recipient);
            }
            details.push_str(&format!("\n{name}  {}", addresses.join(", ")));
        }
        if !self.files.is_empty() {
            details.push_str(&format!(
                "\n\nAttachments  {}",
                self.files
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(id) = self.reply_id {
            builder = builder.in_reply_to(id);
            if !self.references.is_empty() {
                builder = builder.references(self.references.join(" "));
            }
        }
        let text = SinglePart::plain(self.text);
        let built = if self.files.is_empty() {
            builder.singlepart(text)
        } else {
            let mut parts = MultiPart::mixed().singlepart(text);
            for file in self.files {
                let content = file
                    .mime
                    .and_then(|m| ContentType::parse(&m).ok())
                    .unwrap_or_else(|| {
                        let (kind, _) = gtk::gio::content_type_guess(Some(&file.name), None);
                        gtk::gio::content_type_get_mime_type(&kind)
                            .and_then(|s| ContentType::parse(&s).ok())
                            .unwrap_or_else(|| {
                                ContentType::parse("application/octet-stream").unwrap()
                            })
                    });
                parts =
                    parts.singlepart(Attachment::new(file.name).body(file.bytes.to_vec(), content));
            }
            builder.multipart(parts)
        };
        Ok(Prepared {
            message: built.map_err(|_| "Enter a recipient in To, Cc or Bcc.")?,
            details,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_are_never_silently_truncated() {
        assert_eq!(mailbox("a@example.test"), "a@example.test");
        assert!(mailbox("a@\nexample.test").is_empty());
        assert!(mailbox(&"a".repeat(255)).is_empty());
    }

    #[test]
    fn header_only_fetch_decodes_subject_and_uses_reply_to() {
        let bytes=b"From: Jamie <j@example.test>\r\nReply-To: Team <team@example.test>\r\nSubject: =?utf-8?Q?Caf=C3=A9?=\r\n\r\n";
        let header = summary(bytes).unwrap();
        assert_eq!(header.subject, "Café");
        assert_eq!(header.from, "Jamie");
        assert_eq!(header.address, "j@example.test");
        assert_eq!(header.reply, ["team@example.test"]);
    }

    #[test]
    fn links_cannot_add_unseen_fields_or_read_files() {
        let d = Draft::mailto("mailto:a+b@example.test?subject=Hello%20there&bcc=ignored&attach=/tmp/no&body=One%0D%0ATwo").unwrap();
        assert_eq!(
            (d.to.as_str(), d.subject.as_str(), d.text.as_str()),
            ("a+b@example.test", "Hello there", "One\nTwo")
        );
        assert!(d.files.is_empty());
        assert!(d.bcc.is_empty());
        assert!(Draft::mailto("mailto:a@example.test?subject=x%0aBcc%3Ay").is_err());
    }

    #[test]
    fn reply_all_handles_groups_and_keeps_thread_ancestry() {
        let letter = parse(
            concat!(
                "From: Ada <ada@example.test>\r\n",
                "Reply-To: Team <team@example.test>, ali@example.test\r\n",
                "To: Group: me@example.test, bob@example.test;\r\n",
                "Cc: Team@example.test, sam@example.test, BOB@example.test\r\n",
                "References: <first@example.test> <second@example.test>\r\n",
                "Message-ID: <third@example.test>\r\nSubject: Re: Dinner\r\n\r\nHello",
            )
            .as_bytes(),
        )
        .unwrap();
        let own = "Me@example.test";
        assert_eq!(letter.header.to, ["me@example.test", "bob@example.test"]);
        let direct = Draft::reply(&letter, own, false);
        assert_eq!(direct.to, "team@example.test, ali@example.test");
        assert!(direct.cc.is_empty());
        let reply = Draft::reply(&letter, own, true);
        assert_eq!(reply.to, direct.to);
        assert_eq!(reply.cc, "bob@example.test, sam@example.test");
        assert_eq!(reply.subject, "Re: Dinner");
        let bytes = reply
            .prepare(own.parse().unwrap())
            .unwrap()
            .message
            .formatted();
        let parsed = MessageParser::default().parse(&bytes).unwrap();
        assert_eq!(
            parsed.in_reply_to().unwrap().iter().collect::<Vec<_>>(),
            ["third@example.test"]
        );
        assert_eq!(
            header(&parsed).references,
            [
                "<first@example.test>",
                "<second@example.test>",
                "<third@example.test>"
            ]
        );
    }

    #[test]
    fn sent_reply_omits_self_and_forward_starts_fresh() {
        let mut letter = parse(b"From: me@example.test\r\nTo: jo@example.test\r\nMessage-ID: <one@example.test>\r\nSubject: Plans\r\n\r\nDinner").unwrap();
        letter.files.push(FilePart {
            mime: None,
            name: "menu.txt".into(),
            bytes: Arc::from(&b"Menu"[..]),
        });
        let reply = Draft::reply(&letter, "me@example.test", false);
        assert_eq!(reply.to, "jo@example.test");
        assert!(reply.files.is_empty());
        let fwd = Draft::forward(&letter);
        assert_eq!(fwd.subject, "Fwd: Plans");
        assert!(fwd.to.is_empty() && fwd.cc.is_empty() && fwd.bcc.is_empty());
        assert!(fwd.reply_id.is_none() && fwd.references.is_empty());
        assert!(fwd.text.contains("From: me@example.test\n"));
        assert!(fwd.text.ends_with("Dinner"));
        assert_eq!(fwd.files[0].bytes.as_ref(), b"Menu");
    }

    #[test]
    fn review_uses_delivery_addresses_and_blind_copies_stay_private() {
        let draft = Draft {
            to: "\"Other Name\" <to@example.test>".into(),
            cc: "copy@example.test".into(),
            bcc: "private@example.test".into(),
            ..Draft::default()
        };
        let prepared = draft.prepare("me@example.test".parse().unwrap()).unwrap();
        let envelope = prepared
            .message
            .envelope()
            .to()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(
            envelope,
            [
                "to@example.test",
                "copy@example.test",
                "private@example.test"
            ]
        );
        for address in envelope {
            assert!(prepared.details.contains(&address));
        }
        assert!(!prepared.details.contains("Other Name"));
        let raw = String::from_utf8(prepared.message.formatted()).unwrap();
        assert!(!raw.contains("private@example.test") && !raw.contains("Bcc:"));
    }

    #[test]
    fn incomplete_or_obscured_addresses_never_reach_review() {
        for address in [
            "",
            "broken",
            "a@example.test, broken",
            "a@\u{202e}example.test",
        ] {
            let draft = Draft {
                to: address.into(),
                ..Draft::default()
            };
            assert!(
                draft.prepare("me@example.test".parse().unwrap()).is_err(),
                "{address:?}"
            );
        }
    }
    #[test]
    fn round_trip_unicode_attachments_and_reply() {
        let draft = Draft {
            to: "Alice <alice@example.test>".into(),
            subject: "Héllo".into(),
            text: "Book a meeting".into(),
            files: vec![FilePart {
                mime: None,
                name: "../agenda.txt".into(),
                bytes: Arc::from(&b"notes"[..]),
            }],
            ..Draft::default()
        };
        let raw = draft
            .prepare("Bob <bob@example.test>".parse().unwrap())
            .unwrap()
            .message
            .formatted();
        let letter = parse(&raw).unwrap();
        assert_eq!(letter.header.subject, "Héllo");
        assert_eq!(letter.files[0].name, "agenda.txt");
        assert_eq!(letter.files[0].bytes.as_ref(), b"notes");
        let reply = Draft::reply(&letter, "alice@example.test", false);
        assert_eq!(reply.to, "bob@example.test");
        assert!(reply.reply_id.is_some() && reply.text.contains("> Book a meeting"));
    }
    #[test]
    fn recipient_pastes_and_repeated_link_fields_are_preserved() {
        let draft = Draft::mailto(
            "mailto:jo@example.test?to=sam@example.test&cc=ali@example.test&cc=bob@example.test",
        )
        .unwrap();
        assert_eq!(draft.to, "jo@example.test, sam@example.test");
        assert_eq!(draft.cc, "ali@example.test, bob@example.test");
        let mailboxes = recipients("\"Jo; Smith\" <jo@example.test>; sam@example.test, ").unwrap();
        let names = mailboxes.into_iter().collect::<Vec<_>>();
        assert_eq!(names.len(), 2);
        assert_eq!(names[0].name.as_deref(), Some("Jo; Smith"));
    }

    #[test]
    fn replies_to_self_and_empty_subjects() {
        let note = parse(b"From: me@example.test\r\nTo: me@example.test\r\n\r\nNotes").unwrap();
        let reply = Draft::reply(&note, "me@example.test", false);
        assert_eq!(reply.to, "me@example.test");
        assert_eq!(note.header.title(), "(No subject)");
        assert!(reply.subject.is_empty());
        let redirected =
            parse(b"From: jo@example.test\r\nReply-To: me@example.test\r\n\r\nHello").unwrap();
        assert_eq!(
            Draft::reply(&redirected, "me@example.test", true).to,
            "jo@example.test"
        );
    }

    #[test]
    fn html_is_read_as_text() {
        let msg = parse(b"Subject: Test\r\nContent-Type: text/html\r\n\r\n<p>Hello</p><img src=\"https://example.test/track\">").unwrap();
        assert!(msg.text.contains("Hello") && !msg.text.contains("<img"));
        assert!(parse(b"not mail").is_err());
    }
}

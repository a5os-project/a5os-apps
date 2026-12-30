use super::{CHANGED, CONNECTION, Folder, Request, Result};
use imap_proto::{NameAttribute, Response, ResponseCode, Status, UidSetMember};

#[derive(Default, PartialEq, Eq)]
pub struct Special {
    pub archive: Option<String>,
    pub trash: Option<String>,
}

impl Special {
    pub(super) fn observe(&mut self, name: &str, attributes: &[NameAttribute<'_>]) {
        // A provider's special-use attribute wins over a conventional name.
        // Never infer Trash from an arbitrary nested folder with the same leaf.
        for (slot, role, names) in [
            (
                &mut self.archive,
                NameAttribute::Archive,
                ["Archive", "Archives"],
            ),
            (
                &mut self.trash,
                NameAttribute::Trash,
                ["Trash", "Deleted Items"],
            ),
        ] {
            if attributes.contains(&role)
                || (slot.is_none() && names.iter().any(|s| name.eq_ignore_ascii_case(s)))
            {
                *slot = Some(name.to_owned());
            }
        }
    }
}

#[derive(Clone)]
pub struct MoveJob {
    pub source: Folder,
    pub validity: u32,
    pub uid: u32,
    pub destination: String,
}

fn quoted(name: &str) -> Result<String> {
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("Choose a different destination folder.");
    }
    Ok(format!(
        "\"{}\"",
        name.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

// RFC 6851 permits COPYUID in an untagged OK before EXPUNGE. UID COPY
// normally reports it in the final tagged OK. Never guess a destination UID.
fn receipt(mut bytes: &[u8], uid: u32) -> Option<(u32, u32)> {
    fn single(ids: &[UidSetMember]) -> Option<u32> {
        match ids {
            [UidSetMember::Uid(n)] => Some(*n),
            [UidSetMember::UidRange(r)] if r.start() == r.end() => Some(*r.start()),
            _ => None,
        }
    }
    while !bytes.is_empty() {
        let (rest, response) = imap_proto::parser::parse_response(bytes).ok()?;
        bytes = rest;
        let code = match response {
            Response::Data {
                status: Status::Ok,
                code,
                ..
            }
            | Response::Done {
                status: Status::Ok,
                code,
                ..
            } => code,
            _ => continue,
        };
        if let Some(ResponseCode::CopyUid(validity, from, to)) = code
            && validity != 0
            && single(&from) == Some(uid)
            && let Some(dest) = single(&to).filter(|n| *n != 0)
        {
            return Some((validity, dest));
        }
    }
    None
}

impl MoveJob {
    /// Return the inverse operation only when the server identified the copy.
    pub fn execute(&self) -> Result<Option<Self>> {
        const UNCERTAIN: &str =
            "The move wasn’t confirmed. Refresh both folders before trying again.";
        const PARTIAL: &str =
            "A copy was made, but removing the original wasn’t confirmed. Check both folders.";
        if self.source.name == self.destination || self.uid == 0 {
            return Err(CHANGED);
        }
        let destination = quoted(&self.destination)?;
        let mut live = self
            .source
            .session(self.validity, true, &Request::default())?;
        let client = &mut live.session;
        let caps = client.capabilities().map_err(|_| CONNECTION)?;
        let native = caps.has_str("MOVE") || caps.has_str("IMAP4rev2");
        if !native && !caps.has_str("UIDPLUS") {
            return Err(
                "This server doesn’t support safe message moves. Use the provider’s webmail.",
            );
        }
        let uid = self.uid.to_string();
        let rows = client
            .uid_fetch(&uid, "(UID FLAGS)")
            .map_err(|_| CONNECTION)?;
        let row = rows
            .iter()
            .find(|row| row.uid == Some(self.uid))
            .ok_or(CHANGED)?;
        if row.flags().contains(&imap::types::Flag::Deleted) {
            return Err(CHANGED);
        }
        // Session::uid_mv discards COPYUID. Keep the complete response so
        // Undo is bound to the returned mailbox generation and UID.
        let verb = if native { "MOVE" } else { "COPY" };
        let (bytes, _) = client
            .run(format!("UID {verb} {uid} {destination}"))
            .map_err(|e| match e {
                imap::Error::No(_) | imap::Error::Bad(_) => {
                    "The server refused the move. Check the destination and folder permissions."
                }
                _ => UNCERTAIN,
            })?;
        let inverse = receipt(&bytes, self.uid).map(|(validity, uid)| Self {
            source: Folder::new(self.source.account.clone(), self.destination.clone()),
            validity,
            uid,
            destination: self.source.name.clone(),
        });
        if !native {
            if inverse.is_none() {
                return Err(
                    "The copy wasn’t identified. The original was kept. Check the destination before retrying.",
                );
            }
            client
                .uid_store(&uid, r"+FLAGS.SILENT (\Deleted)")
                .map_err(|_| PARTIAL)?;
            // A plain EXPUNGE would also remove unrelated messages.
            client.uid_expunge(&uid).map_err(|_| PARTIAL)?;
        }
        let remaining = client
            .uid_fetch(&uid, "(UID FLAGS)")
            .map_err(|_| UNCERTAIN)?;
        if remaining.iter().any(|row| row.uid == Some(self.uid)) {
            return Err(if native { UNCERTAIN } else { PARTIAL });
        }
        Ok(inverse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_uses_only_an_exact_server_mapping() {
        assert_eq!(
            receipt(
                b"* OK [COPYUID 88 17 2] Moved\r\n* 3 EXPUNGE\r\na4 OK done\r\n",
                17
            ),
            Some((88, 2))
        );
        assert_eq!(
            receipt(b"a4 OK [COPYUID 88 17 2] copied\r\n", 17),
            Some((88, 2))
        );
        assert_eq!(receipt(b"a4 OK [COPYUID 88 17:20 2:5] wrong\r\n", 17), None);
        assert_eq!(receipt(b"a4 OK [COPYUID 88 19 2] wrong\r\n", 17), None);
        assert_eq!(receipt(b"a4 OK done\r\n", 17), None);
    }

    #[test]
    fn provider_roles_and_wire_names_are_preserved() {
        let mut special = Special::default();
        special.observe("Project/Trash", &[]);
        assert!(special.trash.is_none());
        special.observe("Archive", &[]);
        special.observe("Post/Arkiv", &[NameAttribute::Archive]);
        special.observe("Papirkurv", &[NameAttribute::Trash]);
        special.observe("Trash", &[]);
        assert_eq!(special.archive.as_deref(), Some("Post/Arkiv"));
        assert_eq!(special.trash.as_deref(), Some("Papirkurv"));
        assert_eq!(quoted("My \"mail\"").unwrap(), "\"My \\\"mail\\\"\"");
        assert!(quoted("Bad\nname").is_err());
    }
}

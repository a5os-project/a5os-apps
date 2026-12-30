//! One error list for D-Bus, MCP and Lumen.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    InvalidArguments,
    UnknownAction,
    Denied,
    NoApproval,
    Unavailable,
    NotFound,
    Busy,
    TimedOut,
    Cancelled,
}

const NAMES: [(Code, &str, &str); 9] = [
    (
        Code::InvalidArguments,
        "InvalidArguments",
        "invalid-arguments",
    ),
    (Code::UnknownAction, "UnknownAction", "unknown-action"),
    (Code::Denied, "Denied", "denied"),
    (Code::NoApproval, "NoApproval", "no-approval"),
    (Code::Unavailable, "Unavailable", "unavailable"),
    (Code::NotFound, "NotFound", "not-found"),
    (Code::Busy, "Busy", "busy"),
    (Code::TimedOut, "TimedOut", "timed-out"),
    (Code::Cancelled, "Cancelled", "cancelled"),
];
const PREFIX: &str = "org.a5os.Actions.Error.";

impl Code {
    /// The code in MCP results and in a plan's failed steps.
    pub fn id(self) -> &'static str {
        NAMES.iter().find(|row| row.0 == self).unwrap().2
    }

    pub fn dbus_name(self) -> String {
        let name = NAMES.iter().find(|row| row.0 == self).unwrap().1;
        format!("{PREFIX}{name}")
    }

    pub fn from_dbus_name(name: &str) -> Option<Self> {
        let name = name.strip_prefix(PREFIX)?;
        NAMES.iter().find(|row| row.1 == name).map(|row| row.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Code::InvalidArguments, message)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for (code, _, id) in NAMES {
            assert_eq!(Code::from_dbus_name(&code.dbus_name()), Some(code));
            assert_eq!(code.id(), id);
        }
        assert_eq!(Code::from_dbus_name("org.freedesktop.DBus.Error"), None);
    }
}

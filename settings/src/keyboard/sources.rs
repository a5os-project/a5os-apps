//! Rules for editing the account's input sources. GNOME Shell reads the list
//! at once and skips entries it does not know, so keep those as they are.
use gtk::{gio, glib, prelude::*};

pub const SCHEMA: &str = "org.gnome.desktop.input-sources";
pub const KEYS: [&str; 4] = ["sources", "mru-sources", "xkb-options", "per-window"];

/// A type such as `xkb` or `ibus` and its ID, for example `us+intl`.
pub type Source = (String, String);

pub fn xkb(id: &str) -> Source {
    ("xkb".into(), id.into())
}

pub fn ibus(id: &str) -> Source {
    ("ibus".into(), id.into())
}

/// The list and the order in which its entries were last used. A new session
/// starts with the last used entry, so both belong to the same change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub sources: Vec<Source>,
    recent: Vec<Source>,
}

impl Snapshot {
    pub fn read(prefs: &gio::Settings) -> Self {
        let list = |key| prefs.value(key).get().unwrap_or_default();
        Self {
            sources: list("sources"),
            recent: list("mru-sources"),
        }
    }

    /// Write both lists together so Shell never sees half a change.
    pub fn write(&self) -> Result<(), glib::BoolError> {
        let writer = gio::Settings::new(SCHEMA);
        writer.delay();
        let result = writer
            .set("sources", &self.sources)
            .and_then(|()| writer.set("mru-sources", &self.recent));
        if result.is_ok() {
            writer.apply();
        } else {
            writer.revert();
        }
        result
    }

    pub fn add(&self, source: Source) -> Option<Self> {
        if self.sources.contains(&source) {
            return None;
        }
        let mut next = self.clone();
        next.sources.push(source);
        Some(next)
    }

    /// At least one entry must keep working. Without any, Shell falls back to
    /// US keys that the person never chose.
    pub fn removable(&self, index: usize, works: impl Fn(&Source) -> bool) -> bool {
        self.sources.len() > 1
            && self.sources.get(index).is_some_and(|source| {
                !works(source)
                    || self
                        .sources
                        .iter()
                        .enumerate()
                        .any(|(i, other)| i != index && works(other))
            })
    }

    pub fn remove(&self, index: usize) -> Self {
        let mut next = self.clone();
        let removed = next.sources.remove(index);
        if !next.sources.contains(&removed) {
            next.recent.retain(|source| *source != removed);
        }
        next
    }

    /// Moving another entry to the top also makes it the one that the next
    /// session starts with. The running session keeps its current layout.
    pub fn shift(&self, from: usize, to: usize) -> Self {
        let mut next = self.clone();
        let source = next.sources.remove(from);
        next.sources.insert(to, source);
        if next.sources.first() != self.sources.first() {
            next.recent = next.sources.clone();
        }
        next
    }
}

/// The comma-separated lists of systemd-localed, in the format used above.
pub fn system(layouts: &str, variants: &str) -> Vec<Source> {
    let mut variants = variants.split(',');
    layouts
        .split(',')
        .map(|layout| (layout, variants.next().unwrap_or_default()))
        .filter(|(layout, _)| !layout.is_empty())
        .map(|(layout, variant)| match variant {
            "" => xkb(layout),
            _ => xkb(&format!("{layout}+{variant}")),
        })
        .collect()
}

/// One choice made of XKB options that exclude each other.
pub struct Family {
    pub title: &'static str,
    pub detail: &'static str,
    prefixes: &'static [&'static str],
    /// The first choice sets no option.
    pub choices: &'static [(&'static str, &'static str)],
}

pub const COMPOSE: Family = Family {
    title: "Compose Key",
    detail: "Press it, then two keys such as ' and e for é",
    prefixes: &["compose:"],
    choices: &[
        ("Off", ""),
        ("Right Alt", "compose:ralt"),
        ("Right Ctrl", "compose:rctrl"),
        ("Right Super", "compose:rwin"),
        ("Menu", "compose:menu"),
    ],
};

pub const CAPS_LOCK: Family = Family {
    title: "Caps Lock Key",
    detail: "",
    prefixes: &["caps:", "ctrl:nocaps", "ctrl:swapcaps"],
    choices: &[
        ("Caps Lock", ""),
        ("Ctrl", "ctrl:nocaps"),
        ("Escape", "caps:escape"),
        ("Off", "caps:none"),
    ],
};

impl Family {
    fn owns(&self, option: &str) -> bool {
        self.prefixes.iter().any(|p| option.starts_with(p))
    }

    /// `None` for a combination this page does not offer.
    pub fn selected(&self, options: &[String]) -> Option<usize> {
        let mut own = options.iter().filter(|option| self.owns(option));
        let Some(option) = own.next() else {
            return Some(0);
        };
        if own.next().is_some() {
            return None;
        }
        self.choices.iter().position(|(_, value)| value == option)
    }

    /// Replace only this family. Other options stay in their order.
    pub fn select(&self, options: &[String], choice: usize) -> Vec<String> {
        let mut options = options.to_vec();
        options.retain(|option| !self.owns(option));
        if let Some((_, value)) = self.choices.get(choice).filter(|(_, v)| !v.is_empty()) {
            options.push((*value).into());
        }
        options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(sources: &[Source], recent: &[Source]) -> Snapshot {
        Snapshot {
            sources: sources.to_vec(),
            recent: recent.to_vec(),
        }
    }

    #[test]
    fn adding_keeps_variants_apart_and_refuses_duplicates() {
        let start = list(&[xkb("us")], &[]);
        assert!(start.add(xkb("us")).is_none());
        let next = start.add(xkb("us+intl")).unwrap();
        let next = next.add(ibus("libpinyin")).unwrap();
        // The same ID under another type is another source.
        let next = next.add(ibus("us")).unwrap();
        assert_eq!(
            next.sources,
            [xkb("us"), xkb("us+intl"), ibus("libpinyin"), ibus("us")]
        );
        assert!(next.add(xkb("us+intl")).is_none());
    }

    #[test]
    fn unknown_entries_survive_every_edit() {
        let odd = ("future".to_owned(), "x+y,z".to_owned());
        let start = list(&[xkb("dk"), odd.clone(), xkb("nosuch"), xkb("de")], &[]);
        let next = start.shift(3, 0).remove(1).add(xkb("fr")).unwrap();
        assert_eq!(next.sources, [xkb("de"), odd, xkb("nosuch"), xkb("fr")]);
    }

    #[test]
    fn something_that_works_always_remains() {
        let works = |s: &Source| s.0 == "xkb" && s.1 != "nosuch";
        assert!(!list(&[xkb("dk")], &[]).removable(0, works));
        assert!(!list(&[xkb("nosuch")], &[]).removable(0, works));
        let mixed = list(&[xkb("dk"), xkb("nosuch")], &[]);
        assert!(!mixed.removable(0, works));
        assert!(mixed.removable(1, works));
        assert!(!mixed.removable(2, works));
        assert!(list(&[xkb("dk"), xkb("de")], &[]).removable(0, works));
        // A repeated entry is still there after removing one copy.
        assert!(list(&[xkb("dk"), xkb("dk")], &[]).removable(0, works));
    }

    #[test]
    fn a_new_first_entry_starts_the_next_session() {
        let start = list(
            &[xkb("us"), xkb("dk"), ibus("libpinyin")],
            &[ibus("libpinyin"), xkb("us"), xkb("dk")],
        );
        // Moves below the top leave the last used layout alone.
        assert_eq!(start.shift(2, 1).recent, start.recent);
        let next = start.shift(1, 0);
        assert_eq!(next.recent, [xkb("dk"), xkb("us"), ibus("libpinyin")]);
        assert_eq!(next.recent, next.sources);
    }

    #[test]
    fn removal_forgets_the_entry_unless_a_copy_remains() {
        let start = list(&[xkb("us"), xkb("dk")], &[xkb("dk"), xkb("us")]);
        assert_eq!(start.remove(1).recent, [xkb("us")]);
        // Removing the first one is not a wish to change the last used one.
        assert_eq!(start.remove(0).recent, [xkb("dk")]);
        let twice = list(&[xkb("dk"), xkb("dk")], &[xkb("dk")]);
        assert_eq!(twice.remove(0), list(&[xkb("dk")], &[xkb("dk")]));
    }

    #[test]
    fn system_layouts_pair_with_their_variants() {
        assert_eq!(system("dk", ""), [xkb("dk")]);
        assert_eq!(system("us,gr", ","), [xkb("us"), xkb("gr")]);
        assert_eq!(system("us,ru", ",phonetic")[1], xkb("ru+phonetic"));
        assert_eq!(system("de,fr", "nodeadkeys")[0], xkb("de+nodeadkeys"));
        assert!(system("", "").is_empty());
    }

    #[test]
    fn options_change_one_family_and_keep_the_rest() {
        let options = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let start = options(&["grp:alt_shift_toggle", "compose:ralt", "ctrl:nocaps"]);
        assert_eq!(COMPOSE.selected(&start), Some(1));
        assert_eq!(CAPS_LOCK.selected(&start), Some(1));
        assert_eq!(
            COMPOSE.select(&start, 4),
            options(&["grp:alt_shift_toggle", "ctrl:nocaps", "compose:menu"])
        );
        assert_eq!(
            CAPS_LOCK.select(&start, 0),
            options(&["grp:alt_shift_toggle", "compose:ralt"])
        );
        // Unknown and combined options are shown as custom, not replaced.
        assert_eq!(CAPS_LOCK.selected(&options(&["caps:hyper"])), None);
        let both = options(&["compose:ralt", "compose:menu"]);
        assert_eq!(COMPOSE.selected(&both), None);
        assert_eq!(COMPOSE.select(&both, 0), options(&[]));
        assert_eq!(
            COMPOSE.selected(&options(&["ctrl:swap_lalt_lctl"])),
            Some(0)
        );
        assert_eq!(
            CAPS_LOCK.selected(&options(&["ctrl:swap_lalt_lctl"])),
            Some(0)
        );
    }
}

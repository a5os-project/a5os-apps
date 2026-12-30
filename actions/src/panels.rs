//! The Settings sidebar and Start share destination names, activation IDs and
//! search terms. Keep this table independent of GTK and of either application.

/// Shared search expectations for Settings and Lumen.
pub const SEARCH_CASES: &str = include_str!("../tests/search-v1.tsv");

#[derive(Debug, PartialEq, Eq)]
pub struct Panel {
    pub name: &'static str,
    pub icon: &'static str,
    pub id: &'static str,
    routes: &'static [&'static str],
    aliases: &'static [&'static str],
    keywords: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    Title,
    Alias,
    Prefix,
    Keyword,
}

impl Panel {
    pub fn route(&self, query: &str) -> Option<&'static str> {
        // Preserve the destination of searches for the nested device pages.
        match (self.id, query) {
            ("display", "colour" | "calibration" | "icc" | "colord" | "color management") => {
                return Some("color");
            }
            (
                "hardware",
                "printer" | "print" | "printing" | "imprimante" | "drucker" | "cups"
                | "print queue",
            ) => return Some("printers"),
            _ => {}
        }
        std::iter::once(self.id)
            .chain(self.routes.iter().copied())
            .find(|name| *name == query)
    }

    /// The caller normalizes the query once before walking the panels.
    pub fn rank(&self, query: &str) -> Option<Rank> {
        if query.is_empty() || self.name.eq_ignore_ascii_case(query) {
            return Some(Rank::Title);
        }
        if self.route(query).is_some() || self.aliases.contains(&query) {
            return Some(Rank::Alias);
        }
        let name = self.name.to_ascii_lowercase();
        if name.starts_with(query) {
            return Some(Rank::Prefix);
        }
        query
            .split_whitespace()
            .all(|word| {
                name.contains(word)
                    || self.keywords.contains(word)
                    || self.aliases.iter().any(|alias| alias.contains(word))
            })
            .then_some(Rank::Keyword)
    }
}

pub const APPEARANCE: Panel = Panel {
    name: "Appearance",
    icon: "preferences-desktop-appearance-symbolic",
    id: "appearance",
    routes: &["background"],
    aliases: &[
        "top bar",
        "control center",
        "control centre",
        "desktop controls",
        "theme",
    ],
    keywords: "light dark style accent custom color hex theme animation top bar desktop controls control center calendar notifications overview switcher system overlays power menu edge snapping tiling",
};

pub const DOCK: Panel = Panel {
    name: "Dock",
    icon: "view-grid-symbolic",
    id: "dock",
    routes: &[],
    aliases: &["favorites", "favourites"],
    keywords: "desktop position edge left top right bottom size icons opacity autohide auto-hide smart hide favorites pins delay slide duration indicators badges progress counts urgent",
};

pub const WORKSPACES: Panel = Panel {
    name: "Workspaces",
    icon: "preferences-desktop-multitasking-symbolic",
    id: "workspaces",
    routes: &["multitasking"],
    aliases: &[
        "workspace",
        "desktops",
        "tiling",
        "window tiling",
        "focus border",
    ],
    keywords: "desktops dynamic fixed multitasking monitors window tiling automatic floating gaps gap size focus border snap layout columns monocle center switcher",
};

pub const SHORTCUTS: Panel = Panel {
    name: "Shortcuts",
    icon: "preferences-desktop-keyboard-shortcuts-symbolic",
    id: "shortcuts",
    routes: &[],
    aliases: &["hotkeys", "key bindings", "keyboard shortcuts"],
    keywords: "keyboard bindings hotkeys keys terminal ghostty super f12 lumen a5snap screenshot screen capture workspace tiling layout resize gaps lock screen",
};

// GNOME calls its own keyboard panel "keyboard".
pub const KEYBOARD: Panel = Panel {
    name: "Keyboard",
    icon: "input-keyboard-symbolic",
    id: "input-sources",
    routes: &["keyboard"],
    aliases: &[
        "layout",
        "layouts",
        "keyboard layout",
        "keyboard layouts",
        "input",
        "input source",
        "input sources",
        "input method",
        "input methods",
        "input language",
        "pinyin",
        "compose key",
        "caps lock",
        "tastatur",
    ],
    keywords: "language languages typing variant dead keys accents compose caps lock ime ibus chinese japanese korean vietnamese mozc hangul",
};

pub const NETWORK: Panel = Panel {
    name: "Connections",
    icon: "preferences-system-network-symbolic",
    id: "network",
    routes: &["wifi", "wwan", "connections", "sharing"],
    aliases: &[
        "wi-fi", "wi fi", "wi‑fi", "wi‐fi", "wireless", "ethernet", "netværk",
    ],
    keywords: "network wi-fi wifi wireless wired ethernet password",
};

pub const BLUETOOTH: Panel = Panel {
    name: "Bluetooth",
    icon: "bluetooth-symbolic",
    id: "bluetooth",
    routes: &[],
    aliases: &["pair device"],
    keywords: "paired devices pair discover headphones headset keyboard mouse",
};

pub const VPN: Panel = Panel {
    name: "VPN & Networks",
    icon: "network-vpn-symbolic",
    id: "vpn",
    routes: &["network-profiles", "tailscale"],
    aliases: &["wireguard", "vpn and networks"],
    keywords: "saved connections advanced network profiles dns metered routes wireguard ipv4 ipv6 tailscale tailnet",
};

pub const DISPLAY: Panel = Panel {
    name: "Displays",
    icon: "video-display-symbolic",
    id: "display",
    routes: &["displays", "color"],
    aliases: &["resolution", "monitor", "screen scale", "skærm"],
    keywords: "screen scale monitor resolution placement primary layout arrange monitors mirror refresh rate color colour icc profile calibration colord",
};

pub const HARDWARE: Panel = Panel {
    name: "Hardware",
    icon: "preferences-system-devices-symbolic",
    id: "hardware",
    routes: &["sound", "mouse", "wacom", "power", "printers"],
    aliases: &[
        "volume",
        "audio",
        "touchpad",
        "touch pad",
        "battery",
        "pegefelt",
    ],
    keywords: "screen text size sound audio volume microphone keyboard mouse touchpad power battery percentage printers printing cups print queue jobs cancel",
};

pub const APPLICATIONS: Panel = Panel {
    name: "Default Apps",
    icon: "application-x-executable-symbolic",
    id: "applications",
    routes: &["default-apps"],
    aliases: &["default applications", "open with"],
    keywords: "applications files open with default email music photo pdf text video archive",
};

pub const AI: Panel = Panel {
    name: "AI",
    icon: "chat-message-new-symbolic",
    id: "ai",
    routes: &[],
    aliases: &[
        "agents",
        "assistant",
        "claude",
        "codex",
        "agy",
        "antigravity",
    ],
    keywords: "ask artificial intelligence clients claude code codex agy antigravity anthropic openai mcp permissions sign in install update",
};

pub const PRIVACY: Panel = Panel {
    name: "Privacy",
    icon: "preferences-system-privacy-symbolic",
    id: "privacy",
    routes: &["notifications", "search", "wellbeing"],
    aliases: &["notification", "banners", "meddelelser"],
    keywords: "permissions notifications banners security lock location history camera microphone",
};

pub const REGION: Panel = Panel {
    name: "Language & Region",
    icon: "preferences-desktop-locale-symbolic",
    id: "region",
    routes: &[],
    aliases: &["language", "locale"],
    keywords: "language region formats numbers dates locale",
};

pub const SYSTEM: Panel = Panel {
    name: "System",
    icon: "preferences-system-symbolic",
    id: "system",
    routes: &["datetime", "online-accounts", "universal-access"],
    aliases: &[
        "system settings",
        "accessibility",
        "date and time",
        "online accounts",
        "accounts",
        "screen reader",
    ],
    keywords: "password online accounts date time clock seconds weekday accessibility contrast screen reader",
};

pub const UPDATES: Panel = Panel {
    name: "Updates",
    icon: "software-update-available-symbolic",
    id: "updates",
    routes: &[],
    aliases: &[
        "check for updates",
        "system updates",
        "software updates",
        "opdateringer",
    ],
    keywords: "software packages apt channels stable testing automatic install daily",
};

pub const DEVELOPER: Panel = Panel {
    name: "Developer",
    icon: "utilities-terminal-symbolic",
    id: "developer",
    routes: &[],
    aliases: &["development", "developer tools"],
    keywords: "development tools agents worktree terminal podman containers rust cargo",
};

pub const ABOUT: Panel = Panel {
    name: "About",
    icon: "preferences-system-details-symbolic",
    id: "about",
    routes: &[],
    aliases: &["about a5os", "system information"],
    keywords: "system information a5os horizon version kernel processor cpu memory ram architecture graphics gpu hardware storage",
};

/// Every page of Settings, in sidebar order. Agents may open these by ID.
pub const ALL: &[&Panel] = &[
    &APPEARANCE,
    &DOCK,
    &WORKSPACES,
    &SHORTCUTS,
    &KEYBOARD,
    &NETWORK,
    &BLUETOOTH,
    &VPN,
    &DISPLAY,
    &HARDWARE,
    &APPLICATIONS,
    &AI,
    &PRIVACY,
    &REGION,
    &SYSTEM,
    &UPDATES,
    &DEVELOPER,
    &ABOUT,
];

#[cfg(test)]
mod tests {
    #[test]
    fn all_lists_every_panel() {
        let declared = include_str!("panels.rs")
            .matches(": Panel = Panel {")
            .count();
        // The search text above is one more match.
        assert_eq!(super::ALL.len(), declared - 1);
    }
}

//! The settings an agent may propose to change. Screen lock, privacy, shortcuts,
//! extensions, accounts and updates stay out on purpose.
use crate::{Error, Result};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub enum Kind {
    /// Titles for turning the setting on and off.
    Switch(&'static str, &'static str),
    /// What changes, and the values it accepts.
    Choice(&'static str, &'static [&'static str]),
    Number {
        label: &'static str,
        min: u32,
        max: u32,
        unit: &'static str,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SettingValue {
    Switch(bool),
    Choice(&'static str),
    Number(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub setting: &'static Setting,
    pub value: SettingValue,
}

const fn switch(key: &'static str, on: &'static str, off: &'static str) -> Setting {
    Setting {
        key,
        kind: Kind::Switch(on, off),
    }
}

const fn choice(
    key: &'static str,
    label: &'static str,
    values: &'static [&'static str],
) -> Setting {
    Setting {
        key,
        kind: Kind::Choice(label, values),
    }
}

const fn number(
    key: &'static str,
    label: &'static str,
    min: u32,
    max: u32,
    unit: &'static str,
) -> Setting {
    Setting {
        key,
        kind: Kind::Number {
            label,
            min,
            max,
            unit,
        },
    }
}

pub const SETTINGS: &[Setting] = &[
    choice(
        "appearance.style",
        "the desktop style",
        &["light", "dark", "system"],
    ),
    choice(
        "appearance.accent",
        "the accent color",
        &[
            "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate", "brown",
        ],
    ),
    switch(
        "appearance.animations",
        "Turn on animations",
        "Turn off animations",
    ),
    switch(
        "clock.seconds",
        "Show seconds in the clock",
        "Hide seconds in the clock",
    ),
    switch(
        "clock.weekday",
        "Show the weekday in the clock",
        "Hide the weekday in the clock",
    ),
    switch(
        "battery.percentage",
        "Show the battery percentage",
        "Hide the battery percentage",
    ),
    // Narrower than Settings, so that Undo stays on screen.
    number("text.size", "the text size", 75, 200, "%"),
    choice(
        "dock.position",
        "the dock position",
        &["left", "right", "top", "bottom"],
    ),
    number("dock.icon_size", "the dock icon size", 16, 44, " px"),
    number("dock.opacity", "the dock opacity", 0, 100, "%"),
    choice(
        "dock.hide",
        "when the dock hides",
        &["never", "smart", "always"],
    ),
    switch(
        "windows.gaps",
        "Turn on gaps between tiled windows",
        "Turn off gaps between tiled windows",
    ),
    number(
        "windows.gap_size",
        "the gap between tiled windows",
        0,
        48,
        " px",
    ),
    switch(
        "windows.center_new",
        "Center new windows",
        "Stop centering new windows",
    ),
    switch(
        "notifications.banners",
        "Turn on notification banners",
        "Turn off notification banners",
    ),
    switch(
        "accessibility.high_contrast",
        "Turn on high contrast",
        "Turn off high contrast",
    ),
    switch(
        "accessibility.reduce_motion",
        "Turn on reduced motion",
        "Turn off reduced motion",
    ),
    switch(
        "touchpad.natural_scroll",
        "Turn on natural scrolling for the touchpad",
        "Turn off natural scrolling for the touchpad",
    ),
    switch(
        "mouse.natural_scroll",
        "Turn on natural scrolling for the mouse",
        "Turn off natural scrolling for the mouse",
    ),
    switch(
        "bluetooth.enabled",
        "Turn on Bluetooth",
        "Turn off Bluetooth",
    ),
    number("sound.volume", "the volume", 0, 100, "%"),
    switch("sound.muted", "Mute the sound", "Unmute the sound"),
];

impl Setting {
    pub fn find(key: &str) -> Option<&'static Setting> {
        SETTINGS.iter().find(|setting| setting.key == key)
    }

    pub fn value(&self, value: &Value) -> Result<SettingValue> {
        match self.kind {
            Kind::Switch(..) => value.as_bool().map(SettingValue::Switch),
            Kind::Choice(_, values) => value
                .as_str()
                .and_then(|name| values.iter().find(|value| **value == name))
                .map(|value| SettingValue::Choice(value)),
            Kind::Number { min, max, .. } => value
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (min..=max).contains(n))
                .map(SettingValue::Number),
        }
        .ok_or_else(|| Error::invalid(format!("value must be {}.", self.accepts())))
    }

    /// The accepted values in words, for a model and for error messages.
    pub fn accepts(&self) -> String {
        match self.kind {
            Kind::Switch(..) => "true or false".into(),
            Kind::Choice(_, values) => values.join(", "),
            Kind::Number { min, max, .. } => format!("an integer from {min} to {max}"),
        }
    }

    /// The value as the person reads it.
    pub fn text(&self, value: SettingValue) -> String {
        match value {
            SettingValue::Switch(on) => if on { "On" } else { "Off" }.into(),
            SettingValue::Choice(name) => {
                let mut name = name.to_owned();
                name[..1].make_ascii_uppercase();
                name
            }
            SettingValue::Number(n) => match self.kind {
                Kind::Number { unit, .. } => format!("{n}{unit}"),
                _ => n.to_string(),
            },
        }
    }
}

impl Change {
    pub fn title(&self) -> String {
        match (&self.setting.kind, self.value) {
            (Kind::Switch(on, off), SettingValue::Switch(value)) => {
                if value { *on } else { *off }.into()
            }
            (Kind::Choice(label, _) | Kind::Number { label, .. }, value) => {
                format!("Change {label} to {}", self.setting.text(value))
            }
            (Kind::Switch(..), _) => unreachable!("Setting::value checks the kind"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn change(key: &str, value: Value) -> Result<Change> {
        let setting = Setting::find(key).unwrap();
        Ok(Change {
            setting,
            value: setting.value(&value)?,
        })
    }

    #[test]
    fn titles_and_ranges() {
        for (key, value, title) in [
            ("bluetooth.enabled", json!(false), "Turn off Bluetooth"),
            (
                "appearance.style",
                json!("light"),
                "Change the desktop style to Light",
            ),
            ("text.size", json!(125), "Change the text size to 125%"),
            (
                "dock.icon_size",
                json!(32),
                "Change the dock icon size to 32 px",
            ),
        ] {
            assert_eq!(change(key, value).unwrap().title(), title);
        }
        for (key, value) in [
            ("bluetooth.enabled", json!("false")),
            ("bluetooth.enabled", json!(0)),
            ("appearance.style", json!("Light")),
            ("text.size", json!(74)),
            ("text.size", json!(201)),
            ("text.size", json!(100.5)),
            ("sound.volume", json!(-1)),
            ("sound.volume", json!(4294967396u64)),
        ] {
            let error = change(key, value).unwrap_err();
            assert_eq!(error.code, crate::Code::InvalidArguments);
        }
    }

    #[test]
    fn protected_areas_are_absent() {
        // Screen lock, privacy, shortcuts, accounts and the rest would each
        // need a new prefix here.
        let areas = [
            "appearance",
            "clock",
            "battery",
            "text",
            "dock",
            "windows",
            "notifications",
            "accessibility",
            "touchpad",
            "mouse",
            "bluetooth",
            "sound",
        ];
        for setting in SETTINGS {
            assert!(areas.contains(&setting.key.split_once('.').unwrap().0));
        }
        assert!(Setting::find("accessibility.screen_reader").is_none());
    }
}

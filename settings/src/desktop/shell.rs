//! User overrides for components enabled by the A5OS session mode.
//! Leave the personal enabled list and all unrelated extensions alone.
use crate::widgets::{group, settings, switch};
use adw::prelude::*;

const DISABLED: &str = "disabled-extensions";
const COMPONENTS: &[(&str, &str, &str)] = &[
    (
        "panel@a5os",
        "Top Bar",
        "Hold Alt to move, hide or restore status icons",
    ),
    (
        "controls@a5os",
        "Control Center",
        "Open sound, power and system controls with Super+S",
    ),
    (
        "calendar@a5os",
        "Notifications",
        "Press Super+M for notifications or right-click the clock for Calendar",
    ),
    (
        "overview@a5os",
        "Workspace Overview",
        "Preview workspaces and drag windows between them",
    ),
    (
        "switcher@a5os",
        "Window Switcher",
        "Show window previews when pressing Alt+Tab",
    ),
    (
        "osd@a5os",
        "System Overlays",
        "Show levels for sound, microphone and brightness",
    ),
    (
        "power@a5os",
        "Power Menu",
        "Open session and power controls with Super+Escape",
    ),
    (
        "system@a5os",
        "Desktop and Dialogs",
        "Show desktop actions, system prompts and removable drive notifications",
    ),
    (
        "agents@a5os",
        "Agents",
        "Show running agents and confirm their requests. Turning this off refuses those requests",
    ),
    (
        "tiling@a5os",
        "Window Tiling",
        "Arrange windows with shortcuts and edge snapping",
    ),
];

pub(super) fn controls(page: &adw::PreferencesPage) {
    let section = group(page, "Desktop Controls");
    section.set_description(Some("Choose which controls are active for this account."));
    let Some(prefs) = settings(&section, "org.gnome.shell", &[DISABLED]) else {
        return;
    };
    for &(uuid, title, detail) in COMPONENTS {
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(detail)
            .build();
        let source = prefs.downgrade();
        prefs
            .bind(DISABLED, &row, "active")
            .mapping(move |v, _| {
                let disabled = v.get::<Vec<String>>()?;
                Some((!disabled.iter().any(|id| id == uuid)).to_value())
            })
            .set_mapping(move |v, _| {
                let mut disabled = source.upgrade()?.get::<Vec<String>>(DISABLED);
                disabled.retain(|id| id != uuid);
                if !v.get::<bool>().ok()? {
                    disabled.push(uuid.to_owned());
                }
                Some(disabled.to_variant())
            })
            .build();
        section.add(&row);
        if uuid == "panel@a5os"
            && let Some(panel) = settings(&section, "org.a5os.panel", &["auto-hide"])
        {
            let hide = switch(
                &section,
                &panel,
                "auto-hide",
                "Auto-hide Top Bar",
                "Move the pointer to the top edge to reveal the bar",
            );
            row.bind_property("active", &hide, "sensitive")
                .sync_create()
                .build();
        }
    }
}

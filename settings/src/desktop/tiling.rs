//! Window layout preferences, shared with tiling@a5os.
use crate::widgets::{group, switch};
use adw::prelude::*;
use gtk::{gio, glib};

mod exceptions;
mod preview;
#[cfg(test)]
pub(super) mod tests;

const LAYOUTS: [(&str, &str); 7] = [
    ("split", "Nested Splits"),
    ("columns", "Columns"),
    ("master", "Master and Stack"),
    ("centered", "Centered Master"),
    ("three-column", "Three Columns"),
    ("monocle", "Monocle"),
    ("scrolling", "Scrolling Columns"),
];

pub(super) fn controls(
    page: &adw::PreferencesPage,
    mutter: &gio::Settings,
    wm: Option<&gio::Settings>,
) {
    let Some(schema) = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup("org.a5os.tiling", true))
    else {
        return;
    };
    let prefs = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
    let tiles = group(page, "Window Tiling");
    // Upgrades can install Settings before the new desktop schemas.
    let extended = [
        "layout",
        "auto-workspaces",
        "floating-apps",
        "smart-gaps",
        "border-width",
        "border-maximized",
        "animations",
        "show-dimensions",
    ]
    .iter()
    .all(|key| schema.has_key(key));
    if extended {
        let layout = adw::ComboRow::builder()
            .title("Default Layout")
            .tooltip_text("Choosing a layout rearranges existing tiles")
            .use_subtitle(true)
            .expression(gtk::StringObject::this_expression("string"))
            .model(&gtk::StringList::new(&LAYOUTS.map(|(_, title)| title)))
            .build();
        layout.add_prefix(&preview::drawing(&prefs));
        prefs
            .bind("layout", &layout, "selected")
            .mapping(|v, _| {
                Some((LAYOUTS.iter().position(|&(id, _)| Some(id) == v.str())? as u32).to_value())
            })
            .set_mapping(|v, _| Some(LAYOUTS.get(v.get::<u32>().ok()? as usize)?.0.to_variant()))
            .build();
        tiles.add(&layout);
        tiles.add(&workspaces(&prefs, mutter, wm));
        tiles.add(&exceptions::row(&prefs));
    }
    let enabled = switch(
        &tiles,
        &prefs,
        "gaps-enabled",
        "Window Gaps",
        "Leave space between tiled windows",
    );
    let gap = adw::SpinRow::with_range(0., 48., 1.);
    gap.set_title("Gap Size in Pixels");
    prefs.bind("gap-size", &gap, "value").build();
    enabled
        .bind_property("active", &gap, "sensitive")
        .sync_create()
        .build();
    tiles.add(&gap);
    if !extended {
        return;
    }
    let smart = switch(
        &tiles,
        &prefs,
        "smart-gaps",
        "Smart Gaps",
        "Remove gaps when one tile fills the display",
    );
    enabled
        .bind_property("active", &smart, "sensitive")
        .sync_create()
        .build();
    switch(
        &tiles,
        &prefs,
        "show-dimensions",
        "Show Snap Dimensions",
        "Display the window size while snapping",
    );
    let focus = group(page, "Focus Border");
    let width = adw::SpinRow::with_range(0., 4., 1.);
    width.set_title("Border Width in Pixels");
    width.set_subtitle("Set to zero to hide the border");
    prefs.bind("border-width", &width, "value").build();
    focus.add(&width);
    for (key, title, detail) in [
        (
            "border-maximized",
            "Show When Maximized",
            "Keep the border on maximized windows",
        ),
        (
            "animations",
            "Animate Focus Changes",
            "Fade in the border when desktop animations are on",
        ),
    ] {
        let row = switch(&focus, &prefs, key, title, detail);
        prefs
            .bind("border-width", &row, "sensitive")
            .get_only()
            .mapping(|v, _| Some((v.get::<i32>()? > 0).to_value()))
            .build();
    }
}

fn workspaces(
    prefs: &gio::Settings,
    mutter: &gio::Settings,
    wm: Option<&gio::Settings>,
) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title("Automatic Tiling")
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(
        &gtk::Label::builder()
            .label("Select workspaces to arrange open windows and tile new ones automatically.")
            .wrap(true)
            .xalign(0.)
            .css_classes(["a5os-caption", "a5os-muted"])
            .build(),
    );
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(9)
        .halign(gtk::Align::Start)
        .build();
    for n in 1..=36 {
        let label = format!("Tile automatically on workspace {n}");
        let button = gtk::ToggleButton::builder()
            .label(n.to_string())
            .css_classes(["tiling-workspace"])
            .tooltip_text(&label)
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
        let source = prefs.downgrade();
        prefs
            .bind("auto-workspaces", &button, "active")
            .mapping(move |v, _| Some(v.get::<Vec<i32>>()?.contains(&n).to_value()))
            .set_mapping(move |v, _| {
                let mut numbers = source.upgrade()?.get::<Vec<i32>>("auto-workspaces");
                numbers.retain(|&x| x != n);
                if v.get::<bool>().ok()? {
                    numbers.push(n);
                    numbers.sort_unstable();
                }
                Some(numbers.to_variant())
            })
            .build();
        grid.append(&button);
    }
    // Keep selections for temporarily unavailable workspace numbers.
    let refresh = glib::clone!(
        #[weak]
        grid,
        #[weak]
        row,
        #[weak]
        prefs,
        #[weak]
        mutter,
        #[strong(rename_to = wm)]
        wm.map(|wm| wm.downgrade()),
        move |_: &gio::Settings, _: &str| {
            let count = if mutter.boolean("dynamic-workspaces") {
                36
            } else {
                wm.as_ref()
                    .and_then(|w| w.upgrade())
                    .map_or(36, |w| w.int("num-workspaces"))
            };
            for i in 0..36 {
                grid.child_at_index(i).unwrap().set_visible(i < count);
            }
            let active: Vec<_> = prefs
                .get::<Vec<i32>>("auto-workspaces")
                .into_iter()
                .filter(|n| (1..=count).contains(n))
                .collect();
            row.set_subtitle(&match active.as_slice() {
                [] => "Off · New windows open floating".to_string(),
                [n] => format!("Workspace {n}"),
                ns if ns.len() <= 5 => format!(
                    "Workspaces {}",
                    ns.iter().map(i32::to_string).collect::<Vec<_>>().join(", ")
                ),
                ns => format!("{} workspaces", ns.len()),
            });
        }
    );
    content.append(&grid);
    row.add_row(&content);
    refresh(prefs, "");
    if let Some(wm) = wm {
        wm.connect_changed(Some("num-workspaces"), refresh.clone());
    }
    mutter.connect_changed(Some("dynamic-workspaces"), refresh.clone());
    prefs.connect_changed(Some("auto-workspaces"), refresh);
    row
}

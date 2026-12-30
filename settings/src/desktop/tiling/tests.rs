use super::*;
use crate::desktop::tests::find;

pub(in crate::desktop) fn check_controls(
    page: &adw::PreferencesPage,
    prefs: &gio::Settings,
    shortcuts: &impl IsA<gtk::Widget>,
) {
    let schema = prefs.settings_schema().unwrap();
    let layout = find(page, &|r: &adw::ComboRow| r.title() == "Default Layout");
    if !schema.has_key("layout") {
        assert!(layout.is_none());
        return;
    }
    let layout = layout.unwrap();
    for (index, (id, name)) in LAYOUTS.iter().enumerate() {
        layout.set_selected(index as u32);
        assert_eq!(prefs.string("layout"), *id);
        assert_eq!(layout.subtitle().as_deref(), Some(*name));
    }
    prefs.reset("layout");
    assert_eq!(layout.selected(), 0);

    let toggle = |title| find(page, &|r: &adw::SwitchRow| r.title() == title).unwrap();
    for (key, title) in [
        ("smart-gaps", "Smart Gaps"),
        ("show-dimensions", "Show Snap Dimensions"),
        ("border-maximized", "Show When Maximized"),
        ("animations", "Animate Focus Changes"),
    ] {
        let row = toggle(title);
        let before = prefs.boolean(key);
        row.set_active(!before);
        assert_ne!(prefs.boolean(key), before);
        prefs.reset(key);
        assert_eq!(row.is_active(), before);
    }
    let width = find(page, &|r: &adw::SpinRow| {
        r.title() == "Border Width in Pixels"
    })
    .unwrap();
    width.set_value(0.);
    assert_eq!(prefs.int("border-width"), 0);
    assert!(!toggle("Show When Maximized").is_sensitive());
    prefs.set_int("border-width", 4).unwrap();
    assert!(toggle("Show When Maximized").is_sensitive());
    assert_eq!(width.value(), 4.);

    let automatic = find(page, &|r: &adw::ExpanderRow| {
        r.title() == "Automatic Tiling"
    })
    .unwrap();
    let button = |n: &str| {
        find(&automatic, &|b: &gtk::ToggleButton| {
            b.label().as_deref() == Some(n)
        })
        .unwrap()
    };
    button("3").emit_clicked();
    button("2").emit_clicked();
    assert_eq!(prefs.get::<Vec<i32>>("auto-workspaces"), [2, 3]);
    prefs.set("auto-workspaces", [3i32, 8].as_slice()).unwrap();
    assert!(!button("2").is_active() && button("8").is_active());
    toggle("Dynamic Workspaces").set_active(false); // Seven fixed workspaces in this test
    assert!(!button("8").parent().unwrap().get_visible());
    button("3").emit_clicked();
    assert_eq!(prefs.get::<Vec<i32>>("auto-workspaces"), [8]);
    toggle("Dynamic Workspaces").set_active(true);
    assert!(button("8").parent().unwrap().get_visible());
    assert_eq!(automatic.subtitle(), "Workspace 8");

    let row = find(page, &|r: &adw::ExpanderRow| r.title() == "Floating Apps").unwrap();
    let entry = find(&row, &|_: &adw::EntryRow| true).unwrap();
    prefs
        .set_strv("floating-apps", ["org.a5os.Editor"])
        .unwrap();
    for id in ["org.a5os.editor.desktop", "  org.a5os.Calculator "] {
        entry.set_text(id);
        entry.emit_by_name::<()>("entry-activated", &[]);
        assert!(entry.text().is_empty());
    }
    assert_eq!(
        prefs.get::<Vec<String>>("floating-apps"),
        ["org.a5os.Editor", "org.a5os.Calculator"]
    );
    find(&row, &|b: &gtk::Button| {
        b.tooltip_text().as_deref() == Some("Remove org.a5os.Editor")
    })
    .unwrap()
    .emit_clicked();
    assert_eq!(
        prefs.get::<Vec<String>>("floating-apps"),
        ["org.a5os.Calculator"]
    );
    // Only actual key bindings can be edited in Shortcuts.
    for key in schema.list_keys() {
        if prefs.value(&key).type_() == glib::VariantTy::STRING_ARRAY {
            let title = schema.key(&key).summary().unwrap();
            let found = find(shortcuts, &|r: &adw::ActionRow| r.title() == title);
            assert_eq!(found.is_some(), key != "floating-apps", "{key}");
        }
    }
}

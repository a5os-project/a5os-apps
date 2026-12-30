//! Mutter owns the confirmation dialog and the timeout, even if Settings exits.
use crate::widgets::{error, group, info};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

mod canvas;
mod geometry;
mod layout;
#[cfg(test)]
mod tests;
use layout::{Layout, global_scale};

const BUS: &str = "org.gnome.Mutter.DisplayConfig";
const PATH: &str = "/org/gnome/Mutter/DisplayConfig";

// GetCurrentState and ApplyMonitorsConfig use different monitor tuples.
type Properties = HashMap<String, glib::Variant>;
type Spec = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Properties);
type Monitor = (Spec, Vec<Mode>, Properties);
type Logical = (i32, i32, f64, u32, bool, Vec<Spec>, Properties);
type State = (u32, Vec<Monitor>, Vec<Logical>, Properties);

pub(super) fn monitors(page: &adw::PreferencesPage) {
    let slot = group(page, "");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    slot.add(&content);
    glib::spawn_future_local(async move {
        let flags =
            gio::DBusProxyFlags::DO_NOT_AUTO_START | gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES;
        let Ok(proxy) =
            gio::DBusProxy::for_bus_future(gio::BusType::Session, flags, None, BUS, PATH, BUS)
                .await
        else {
            info(
                &slot,
                "Display service unavailable",
                "A Mutter session is required",
            );
            return;
        };
        // Refresh on hotplug, on apply and when Mutter rolls a change back.
        let id = proxy.connect_local(
            "g-signal",
            false,
            glib::clone!(
                #[weak]
                slot,
                #[weak]
                content,
                #[upgrade_or]
                None,
                move |args| {
                    if args[2].get::<String>().ok().as_deref() == Some("MonitorsChanged") {
                        refresh(&args[0].get::<gio::DBusProxy>().ok()?, &slot, &content);
                    }
                    None
                }
            ),
        );
        refresh(&proxy, &slot, &content);
        let subscription = std::cell::Cell::new(Some((proxy, id)));
        slot.connect_destroy(move |_| {
            if let Some((proxy, id)) = subscription.take() {
                proxy.disconnect(id);
            }
        });
    });
}

fn refresh(proxy: &gio::DBusProxy, slot: &adw::PreferencesGroup, content: &gtk::Box) {
    let proxy = proxy.clone();
    let content = content.downgrade();
    let slot = slot.downgrade();
    glib::spawn_future_local(async move {
        let result = proxy
            .call_future(
                "GetCurrentState",
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                3000,
            )
            .await;
        let (Some(slot), Some(content)) = (slot.upgrade(), content.upgrade()) else {
            return;
        };
        while let Some(old) = content.first_child() {
            content.remove(&old);
        }
        let group = adw::PreferencesGroup::new();
        content.append(&group);
        let Some(state) = result.ok().and_then(|v| v.get::<State>()) else {
            info(
                &group,
                "Display controls unavailable",
                "A compatible Mutter session is required",
            );
            return;
        };
        if let Some(layout) = Layout::new(&state) {
            editor(&group, &content, &proxy, Rc::new(state), layout, None);
        } else {
            info(
                &group,
                "Layout unavailable",
                "The current display configuration cannot be edited",
            );
            for (spec, modes, props) in &state.1 {
                if let Some(current) = modes.iter().find(|mode| active(mode)) {
                    info(&group, name(spec, props), &label(current));
                }
            }
        }
        slot.set_visible(true);
    });
}

fn name<'a>(spec: &'a Spec, props: &'a Properties) -> &'a str {
    props
        .get("display-name")
        .and_then(|v| v.str())
        .unwrap_or(&spec.0)
}

fn active(mode: &Mode) -> bool {
    mode.6.get("is-current").and_then(|v| v.get::<bool>()) == Some(true)
}

fn label(mode: &Mode) -> String {
    format!("{} × {} · {:.2} Hz", mode.1, mode.2, mode.3)
}

fn output_options(properties: &Properties) -> Properties {
    let mut options = Properties::new();
    for key in ["color-mode", "rgb-range"] {
        if let Some(value) = properties.get(key) {
            options.insert(key.into(), value.clone());
        }
    }
    if let Some(value) = properties.get("is-underscanning") {
        options.insert("underscanning".into(), value.clone());
    }
    options
}

fn global_options(props: &Properties) -> Properties {
    let mut globals = Properties::new();
    if props
        .get("supports-changing-layout-mode")
        .and_then(|v| v.get::<bool>())
        == Some(true)
        && let Some(value) = props.get("layout-mode")
    {
        globals.insert("layout-mode".into(), value.clone());
    }
    globals
}

fn rebuild(
    content: &gtk::Box,
    proxy: &gio::DBusProxy,
    state: Rc<State>,
    layout: Layout,
    previous: Option<Layout>,
) {
    while let Some(old) = content.first_child() {
        content.remove(&old);
    }
    let group = adw::PreferencesGroup::new();
    content.append(&group);
    editor(&group, content, proxy, state, layout, previous);
}

fn editor(
    group: &adw::PreferencesGroup,
    content: &gtk::Box,
    proxy: &gio::DBusProxy,
    state: Rc<State>,
    layout: Layout,
    previous: Option<Layout>,
) {
    let multiple = layout.screens.len() > 1;
    let cloned = layout.screens.iter().any(|s| s.outputs.len() > 1);
    group.set_title(if multiple {
        "Arrange Displays"
    } else if cloned {
        "Mirrored Displays"
    } else {
        "Display"
    });
    let reset = gtk::Button::builder()
        .label("Reset")
        .sensitive(false)
        .build();
    let apply = gtk::Button::builder()
        .label("Apply")
        .css_classes(["suggested-action"])
        .sensitive(false)
        .build();
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    actions.set_valign(gtk::Align::Center);
    actions.append(&reset);
    actions.append(&apply);
    group.set_header_suffix(Some(&actions));
    let preview = gtk::DrawingArea::builder()
        .css_classes(["accent"])
        .content_height(if multiple { 208 } else { 152 })
        .hexpand(true)
        .build();
    let diagram = gtk::Box::new(gtk::Orientation::Vertical, 0);
    diagram.add_css_class("card");
    diagram.append(&preview);
    group.add(&diagram);
    let hint = if multiple {
        "Drag displays to arrange them.\nSpace selects · Arrows move · Shift + arrows fine-tune"
    } else if cloned {
        "These displays show the same desktop."
    } else {
        "Changes revert unless you confirm them."
    };
    let caption = gtk::Label::builder()
        .label(hint)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["caption", "dim-label"])
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .build();
    diagram.append(&caption);
    preview.update_property(&[gtk::accessible::Property::Description(hint)]);
    let warning = gtk::Label::builder()
        .css_classes(["warning", "caption"])
        .wrap(true)
        .visible(false)
        .label("This layout exceeds the display limits or uses an unsupported scale.")
        .build();
    group.add(&warning);

    let controls = adw::PreferencesGroup::builder().margin_top(12).build();
    if multiple || cloned {
        content.append(&controls);
        group.set_description(Some("Changes revert unless you confirm them."));
    }
    let arrangement = adw::ComboRow::builder()
        .title("Arrangement")
        .model(&gtk::StringList::new(&[
            "Manual",
            "Side by Side",
            "Stacked",
        ]))
        .build();
    let names = gtk::StringList::new(&[]);
    for (i, screen) in layout.screens.iter().enumerate() {
        names.append(&format!("{} · {}", i + 1, screen.title(&state)));
    }
    let primary = adw::ComboRow::builder()
        .title("Primary Display")
        .use_subtitle(true)
        .model(&names)
        .use_markup(false)
        .selected(layout.primary as u32)
        .build();
    if multiple {
        for kind in [1, 2] {
            let mut line = layout.clone();
            line.line(&state, kind == 2, None);
            if line == layout {
                arrangement.set_selected(kind);
                break;
            }
        }
        controls.add(&arrangement);
        controls.add(&primary);
    }
    let draft = Rc::new(RefCell::new(layout.clone()));
    if cloned || multiple {
        let mirror = adw::SwitchRow::builder()
            .title("Mirror Displays")
            .active(cloned)
            .build();
        if cloned && multiple {
            mirror.set_subtitle("Turn off to separate mirrored displays.");
        }
        if !cloned && layout.mirror(&state).is_none() {
            mirror.set_sensitive(false);
            mirror.set_subtitle("Mirroring is unavailable for these displays.");
        }
        controls.add(&mirror);
        mirror.connect_active_notify(glib::clone!(
            #[weak]
            content,
            #[strong]
            proxy,
            #[strong]
            state,
            #[strong]
            draft,
            move |row| {
                let current = draft.borrow().clone();
                let next = if row.is_active() {
                    current.mirror(&state)
                } else {
                    Some(previous.clone().unwrap_or_else(|| current.extend(&state)))
                };
                if let Some(next) = next {
                    rebuild(
                        &content,
                        &proxy,
                        state.clone(),
                        next,
                        row.is_active().then_some(current),
                    );
                }
            }
        ));
    }
    let mut buttons = Vec::new();
    let mut scales = Vec::new();
    let mut resolutions = Vec::new();
    for (i, screen) in layout.screens.iter().enumerate() {
        let section = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(&names.string(i as u32).unwrap()))
            .margin_top(20)
            .build();
        content.append(&section);
        if multiple {
            let first = gtk::Button::new();
            section.set_header_suffix(Some(&first));
            buttons.push(first);
        }
        let choices = screen.choices(&state);
        let labels = gtk::StringList::new(&[]);
        for outputs in &choices {
            let mode = outputs[0].mode(&state);
            let mut description = label(mode);
            if outputs[1..].iter().any(|o| o.mode(&state).3 != mode.3) {
                for output in &outputs[1..] {
                    description.push_str(&format!(" / {:.2} Hz", output.mode(&state).3));
                }
            }
            labels.append(&description);
        }
        let resolution = adw::ComboRow::builder()
            .title("Resolution and Refresh Rate")
            .use_subtitle(true)
            .model(&labels)
            .sensitive(choices.len() > 1)
            .selected(choices.iter().position(|o| *o == screen.outputs).unwrap() as u32)
            .build();
        section.add(&resolution);
        resolutions.push((resolution, choices));
        let scale = adw::ComboRow::builder().title("Display Scale").build();
        section.add(&scale);
        scales.push(scale);
    }
    if multiple && global_scale(&state) {
        group.set_description(Some(
            "Scale applies to all displays. Changes revert unless confirmed.",
        ));
    }
    let updating = Rc::new(Cell::new(false));
    let update = {
        let buttons: Vec<_> = buttons.iter().map(|b| b.downgrade()).collect();
        let scales: Vec<_> = scales.iter().map(|b| b.downgrade()).collect();
        let scale_models = RefCell::new(vec![Vec::new(); scales.len()]);
        let arrangement = arrangement.downgrade();
        let original = Layout::new(&state).unwrap();
        Rc::new(glib::clone!(
            #[weak]
            preview,
            #[weak]
            reset,
            #[weak]
            apply,
            #[weak]
            warning,
            #[strong]
            updating,
            #[strong]
            draft,
            #[strong]
            state,
            move || {
                let layout = draft.borrow();
                let changed = *layout != original;
                let valid = layout.config(&state).is_some();
                apply.set_sensitive(valid);
                reset.set_sensitive(changed);
                warning.set_visible(changed && !valid);
                preview.queue_draw();
                let kind = arrangement
                    .upgrade()
                    .map(|row| row.selected())
                    .unwrap_or_default();
                let first = layout.order()[0];
                for (i, button) in buttons.iter().enumerate() {
                    if let Some(button) = button.upgrade() {
                        button.set_sensitive(i != first || kind == 0);
                        button.set_label(match kind {
                            1 => "Move Leftmost",
                            2 => "Move to Top",
                            _ => "Move First",
                        });
                    }
                }
                updating.set(true);
                for (i, (screen, row)) in layout.screens.iter().zip(&scales).enumerate() {
                    if let Some(row) = row.upgrade() {
                        let values = screen.scales(&state);
                        // Replacing a model emits another selection notification, even
                        // if the scale is unchanged. Only rebuild for new mode choices.
                        if scale_models.borrow()[i] != values {
                            let model = gtk::StringList::new(&[]);
                            for scale in &values {
                                model.append(&format!("{:.0}%", scale * 100.));
                            }
                            row.set_model(Some(&model));
                            scale_models.borrow_mut()[i].clone_from(&values);
                        }
                        row.set_selected(
                            values
                                .iter()
                                .position(|v| *v == screen.scale)
                                .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
                        );
                        row.set_sensitive(values.len() > 1);
                    }
                }
                updating.set(false);
            }
        ))
    };
    update();
    let moved = Rc::new(glib::clone!(
        #[weak]
        arrangement,
        #[strong]
        update,
        move || {
            arrangement.set_selected(0);
            update();
        }
    ));
    canvas::install(&preview, state.clone(), draft.clone(), moved);
    primary.connect_selected_notify(glib::clone!(
        #[strong]
        draft,
        #[strong]
        update,
        move |row| {
            draft.borrow_mut().primary = row.selected() as usize;
            update();
        }
    ));
    arrangement.connect_selected_notify(glib::clone!(
        #[strong]
        draft,
        #[strong]
        state,
        #[strong]
        update,
        move |row| {
            if row.selected() > 0 {
                draft.borrow_mut().line(&state, row.selected() == 2, None);
            }
            update();
        }
    ));
    for (i, first) in buttons.iter().enumerate() {
        first.connect_clicked(glib::clone!(
            #[weak]
            arrangement,
            #[strong]
            draft,
            #[strong]
            update,
            #[strong]
            state,
            move |_| {
                draft
                    .borrow_mut()
                    .line(&state, arrangement.selected() == 2, Some(i));
                if arrangement.selected() == 0 {
                    arrangement.set_selected(1);
                }
                update();
            }
        ));
    }
    let resize = Rc::new(glib::clone!(
        #[strong]
        draft,
        #[strong]
        state,
        #[strong]
        update,
        #[weak_allow_none]
        arrangement,
        move |i: usize, scale: f64| {
            let mut layout = draft.borrow_mut();
            layout.resize(&state, i, scale);
            if let Some(row) = &arrangement
                && row.selected() > 0
            {
                layout.line(&state, row.selected() == 2, None);
            }
            drop(layout);
            update();
        }
    ));
    for (i, (resolution, choices)) in resolutions.into_iter().enumerate() {
        resolution.connect_selected_notify(glib::clone!(
            #[strong]
            draft,
            #[strong]
            state,
            #[strong]
            resize,
            move |row| {
                let Some(outputs) = choices.get(row.selected() as usize) else {
                    return;
                };
                let mut layout = draft.borrow_mut();
                let screen = &mut layout.screens[i];
                screen.outputs.clone_from(outputs);
                let scales = screen.scales(&state);
                let preferred = outputs[0].mode(&state).4;
                let scale = [screen.scale, preferred]
                    .into_iter()
                    .find(|s| scales.contains(s))
                    .unwrap_or(scales[0]);
                drop(layout);
                resize(i, scale);
            }
        ));
        scales[i].connect_selected_notify(glib::clone!(
            #[strong]
            draft,
            #[strong]
            state,
            #[strong]
            resize,
            #[strong]
            updating,
            move |row| {
                if updating.get() {
                    return;
                }
                let values = draft.borrow().screens[i].scales(&state);
                if let Some(value) = values.get(row.selected() as usize)
                    && *value != draft.borrow().screens[i].scale
                {
                    resize(i, *value);
                }
            }
        ));
    }
    reset.connect_clicked(glib::clone!(
        #[weak]
        content,
        #[strong]
        proxy,
        #[strong]
        state,
        move |_| rebuild(
            &content,
            &proxy,
            state.clone(),
            Layout::new(&state).unwrap(),
            None
        )
    ));
    apply.connect_clicked(glib::clone!(
        #[strong]
        proxy,
        #[weak]
        content,
        move |_| {
            let Some(args) = draft.borrow().config(&state) else {
                return;
            };
            content.set_sensitive(false);
            let request = proxy.call_future(
                "ApplyMonitorsConfig",
                Some(&args),
                gio::DBusCallFlags::NO_AUTO_START,
                5000,
            );
            glib::spawn_future_local(async move {
                let result = request.await;
                content.set_sensitive(true);
                if let Err(e) = result
                    && content.is_mapped()
                {
                    error(&content, "Could not apply display settings", &e.to_string());
                }
            });
        }
    ));
}

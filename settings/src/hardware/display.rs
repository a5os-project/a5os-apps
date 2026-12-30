//! Mutter owns the confirmation dialog and the timeout, even if Settings exits.
use crate::widgets::{error, group, info};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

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
        if state.2.len() == 1 && single(&group, &proxy, &state) {
            return;
        }
        if let Some(layout) = Layout::new(&state) {
            editor(&group, &content, &proxy, state, layout);
        } else {
            info(
                &group,
                "Layout unavailable",
                "Mirrored, inactive and unsupported configurations are read-only",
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

fn single(group: &adw::PreferencesGroup, proxy: &gio::DBusProxy, state: &State) -> bool {
    let ([(spec, modes, properties)], [logical]) = (state.1.as_slice(), state.2.as_slice()) else {
        return false;
    };
    if logical.5.as_slice() != std::slice::from_ref(spec) || !logical.4 {
        return false;
    }
    let Some(current) = modes.iter().position(active) else {
        return false;
    };
    if !modes[current].5.contains(&logical.2) {
        return false;
    }
    group.set_title(&glib::markup_escape_text(name(spec, properties)));
    let apply = gtk::Button::builder()
        .label("Apply")
        .sensitive(false)
        .valign(gtk::Align::Center)
        .build();
    group.set_header_suffix(Some(&apply));
    let labels = gtk::StringList::new(&[]);
    for mode in modes {
        labels.append(&label(mode));
    }
    let resolution = adw::ComboRow::builder()
        .title("Resolution and Refresh Rate")
        .use_subtitle(true)
        .model(&labels)
        .selected(current as u32)
        .build();
    group.add(&resolution);
    let scale = adw::ComboRow::builder().title("Display Scale").build();
    set_scales(&scale, &modes[current], logical.2);
    group.add(&scale);

    let state = std::rc::Rc::new(state.clone());
    resolution.connect_selected_notify(glib::clone!(
        #[strong]
        state,
        #[weak]
        scale,
        move |row| {
            if let Some(mode) = state.1[0].1.get(row.selected() as usize) {
                set_scales(&scale, mode, state.2[0].2);
            }
        }
    ));
    for row in [&resolution, &scale] {
        row.connect_selected_notify(glib::clone!(
            #[weak]
            resolution,
            #[weak]
            scale,
            #[weak]
            apply,
            #[strong]
            state,
            move |_| apply.set_sensitive(
                parameters(&state, resolution.selected(), scale.selected()).is_some()
            )
        ));
    }
    apply.connect_clicked(glib::clone!(
        #[weak]
        resolution,
        #[weak]
        scale,
        #[strong]
        proxy,
        #[weak]
        group,
        move |button| {
            let Some(config) = parameters(&state, resolution.selected(), scale.selected()) else {
                return;
            };
            button.set_sensitive(false);
            let request = proxy.call_future(
                "ApplyMonitorsConfig",
                Some(&config),
                gio::DBusCallFlags::NO_AUTO_START,
                5000,
            );
            let group = group.downgrade();
            let button = button.downgrade();
            glib::spawn_future_local(async move {
                if let Err(e) = request.await
                    && let (Some(group), Some(button)) = (group.upgrade(), button.upgrade())
                {
                    button.set_sensitive(true);
                    error(&group, "Could not apply display settings", &e.to_string());
                }
            });
        }
    ));
    true
}

fn set_scales(row: &adw::ComboRow, mode: &Mode, current: f64) {
    let model = gtk::StringList::new(&[]);
    for scale in &mode.5 {
        model.append(&format!("{:.0}%", scale * 100.));
    }
    let index = mode
        .5
        .iter()
        .position(|v| *v == current)
        .or_else(|| mode.5.iter().position(|v| *v == mode.4))
        .unwrap_or_default();
    row.set_model(Some(&model));
    row.set_selected(index as u32);
    row.set_sensitive(mode.5.len() > 1);
}

fn parameters(state: &State, index: u32, factor: u32) -> Option<glib::Variant> {
    let (serial, monitors, layout, props) = state;
    let ([(spec, modes, properties)], [logical]) = (monitors.as_slice(), layout.as_slice()) else {
        return None;
    };
    let mode = modes.get(index as usize)?;
    let scale = *mode.5.get(factor as usize)?;
    if active(mode) && scale == logical.2 {
        return None;
    }
    let options = output_options(properties);
    let globals = global_options(props);
    let monitor = (&spec.0, &mode.0, options);
    let display = (
        logical.0,
        logical.1,
        scale,
        logical.3,
        logical.4,
        vec![monitor],
    );
    // Method 2 requests timed confirmation. Never persist temporary test modes
    // ourselves, and always pass the original serial to reject stale layouts.
    Some((serial, 2u32, vec![display], globals).to_variant())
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

#[derive(Clone, Debug)]
struct Output {
    monitor: usize,
    mode: usize,
    scale: f64,
}

#[derive(Clone, Debug)]
struct Layout {
    outputs: Vec<Output>, // indexed like Mutter's logical displays
    order: Vec<usize>,
    primary: usize,
    arrangement: u32,
}

type Rect = (i32, i32, i32, i32);

impl Layout {
    fn new(state: &State) -> Option<Self> {
        if state.2.len() < 2 {
            return None;
        }
        let mut outputs = Vec::new();
        for logical in &state.2 {
            let [spec] = &logical.5[..] else { return None };
            let monitor = state.1.iter().position(|m| &m.0 == spec)?;
            let modes = &state.1[monitor].1;
            let mode = modes.iter().position(active)?;
            if !modes[mode].5.contains(&logical.2) || logical.2 <= 0. {
                return None;
            }
            outputs.push(Output {
                monitor,
                mode,
                scale: logical.2,
            });
        }
        let mut order: Vec<_> = (0..outputs.len()).collect();
        order.sort_by_key(|&i| (state.2[i].0, state.2[i].1));
        let primary = state.2.iter().position(|l| l.4)?;
        let mut layout = Self {
            outputs,
            order,
            primary,
            arrangement: 0,
        };
        let original = layout.rects(state);
        for kind in [1, 2] {
            layout.arrangement = kind;
            if original == layout.rects(state) {
                return Some(layout);
            }
        }
        layout.arrangement = 0;
        Some(layout)
    }

    fn rects(&self, state: &State) -> Vec<Rect> {
        let physical = state.3.get("layout-mode").and_then(|v| v.get::<u32>()) == Some(2);
        let mut rects = vec![(0, 0, 0, 0); self.order.len()];
        let (mut x, mut y) = (0, 0);
        for &i in &self.order {
            let output = &self.outputs[i];
            let mode = &state.1[output.monitor].1[output.mode];
            let logical = &state.2[i];
            let scale = if physical { 1. } else { output.scale };
            let mut width = (mode.1 as f64 / scale).round() as i32;
            let mut height = (mode.2 as f64 / scale).round() as i32;
            if logical.3 % 2 == 1 {
                std::mem::swap(&mut width, &mut height);
            }
            if self.arrangement == 0 {
                (x, y) = (logical.0, logical.1);
            }
            rects[i] = (x, y, width, height);
            if self.arrangement == 1 {
                x += width;
            } else {
                y += height;
            }
        }
        rects
    }

    fn config(&self, state: &State) -> Option<glib::Variant> {
        let rects = self.rects(state);
        // Current positions may be a staggered arrangement. A new mode or
        // scale can create gaps or overlaps, so rebuild a contiguous layout.
        if self.arrangement == 0
            && self.outputs.iter().enumerate().any(|(i, out)| {
                !active(&state.1[out.monitor].1[out.mode]) || out.scale != state.2[i].2
            })
        {
            return None;
        }
        let mut displays = Vec::new();
        let mut changed = false;
        for (i, output) in self.outputs.iter().enumerate() {
            let logical = &state.2[i];
            let (spec, modes, props) = &state.1[output.monitor];
            let mode = &modes[output.mode];
            let (x, y, _, _) = rects[i];
            let primary = self.primary == i;
            if !mode.5.contains(&output.scale)
                || (state
                    .3
                    .get("global-scale-required")
                    .and_then(|v| v.get::<bool>())
                    == Some(true)
                    && output.scale != self.outputs[0].scale)
            {
                return None;
            }
            changed |= (x, y, output.scale, primary)
                != (logical.0, logical.1, logical.2, logical.4)
                || !active(mode);
            displays.push((
                x,
                y,
                output.scale,
                logical.3,
                primary,
                vec![(&spec.0, &mode.0, output_options(props))],
            ));
        }
        changed.then(|| (state.0, 2u32, displays, global_options(&state.3)).to_variant())
    }
}

fn editor(
    group: &adw::PreferencesGroup,
    content: &gtk::Box,
    proxy: &gio::DBusProxy,
    state: State,
    layout: Layout,
) {
    group.set_title("Arrange Displays");
    group.set_description(Some(
        if state
            .3
            .get("global-scale-required")
            .and_then(|v| v.get::<bool>())
            == Some(true)
        {
            "Use the same scale on every display. Changes revert unless confirmed."
        } else {
            "Changes revert unless you confirm them."
        },
    ));
    let apply = gtk::Button::builder()
        .label("Apply")
        .css_classes(["suggested-action"])
        .sensitive(false)
        .build();
    group.set_header_suffix(Some(&apply));
    let preview = gtk::DrawingArea::builder()
        .content_height(134)
        .hexpand(true)
        .build();
    group.add(&preview);
    let arrangement = adw::ComboRow::builder()
        .title("Arrangement")
        .model(&gtk::StringList::new(&[
            "Current positions",
            "Side by side",
            "Stacked",
        ]))
        .selected(layout.arrangement)
        .build();
    group.add(&arrangement);
    let names = gtk::StringList::new(&[]);
    for (i, out) in layout.outputs.iter().enumerate() {
        let (spec, _, props) = &state.1[out.monitor];
        names.append(&format!("{} · {} ({})", i + 1, name(spec, props), spec.0));
    }
    let primary = adw::ComboRow::builder()
        .title("Primary Display")
        .use_subtitle(true)
        .model(&names)
        .use_markup(false)
        .selected(layout.primary as u32)
        .build();
    group.add(&primary);
    let move_buttons: Vec<_> = (0..layout.outputs.len())
        .map(|_| gtk::Button::with_label("Move First"))
        .collect();
    let state = Rc::new(state);
    let draft = Rc::new(RefCell::new(layout));
    preview.set_draw_func(glib::clone!(
        #[strong]
        state,
        #[strong]
        draft,
        move |area, cr, w, h| {
            let layout = draft.borrow();
            let rects = layout.rects(&state);
            let width = rects.iter().map(|r| r.0 + r.2).max().unwrap_or(1);
            let height = rects.iter().map(|r| r.1 + r.3).max().unwrap_or(1);
            let zoom = ((w - 24) as f64 / width as f64).min((h - 24) as f64 / height as f64);
            cr.translate(
                (w as f64 - width as f64 * zoom) / 2.,
                (h as f64 - height as f64 * zoom) / 2.,
            );
            let accent = adw::StyleManager::default().accent_color_rgba();
            for (i, (x, y, sw, sh)) in rects.into_iter().enumerate() {
                let (x, y, sw, sh) = (
                    x as f64 * zoom,
                    y as f64 * zoom,
                    sw as f64 * zoom,
                    sh as f64 * zoom,
                );
                let fg = area.color();
                let tint = if i == layout.primary { accent } else { fg };
                cr.set_source_rgba(
                    tint.red().into(),
                    tint.green().into(),
                    tint.blue().into(),
                    if i == layout.primary { 0.25 } else { 0.08 },
                );
                let radius = 8_f64.min(sw / 4.).min(sh / 4.);
                cr.new_sub_path();
                let q = std::f64::consts::FRAC_PI_2;
                for (cx, cy, start) in [
                    (x + sw - radius - 3., y + radius + 3., -q),
                    (x + sw - radius - 3., y + sh - radius - 3., 0.),
                    (x + radius + 3., y + sh - radius - 3., q),
                    (x + radius + 3., y + radius + 3., 2. * q),
                ] {
                    cr.arc(cx, cy, radius, start, start + q);
                }
                cr.close_path();
                let _ = cr.fill_preserve();
                cr.set_source_rgba(
                    tint.red().into(),
                    tint.green().into(),
                    tint.blue().into(),
                    if i == layout.primary { 1. } else { 0.5 },
                );
                cr.set_line_width(if i == layout.primary { 2.5 } else { 1. });
                let _ = cr.stroke();
                cr.set_source_rgb(fg.red().into(), fg.green().into(), fg.blue().into());
                cr.set_font_size(20.);
                cr.move_to(x + sw / 2. - 6., y + sh / 2. + 7.);
                let _ = cr.show_text(&(i + 1).to_string());
            }
        }
    ));
    let buttons: Vec<_> = move_buttons.iter().map(|b| b.downgrade()).collect();
    let update = Rc::new(glib::clone!(
        #[weak]
        preview,
        #[weak]
        apply,
        #[strong]
        draft,
        #[strong]
        state,
        move || {
            let layout = draft.borrow();
            for (i, button) in buttons.iter().enumerate() {
                if let Some(button) = button.upgrade() {
                    button.set_sensitive(i != layout.order[0] || layout.arrangement == 0);
                    button.set_label(match layout.arrangement {
                        1 => "Move Leftmost",
                        2 => "Move to Top",
                        _ => "Move First",
                    });
                }
            }
            preview.queue_draw();
            apply.set_sensitive(draft.borrow().config(&state).is_some());
        }
    ));
    update();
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
        update,
        move |row| {
            draft.borrow_mut().arrangement = row.selected();
            update();
        }
    ));
    for (i, out) in draft.borrow().outputs.iter().enumerate() {
        let (_, modes, _) = &state.1[out.monitor];
        let section = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(&names.string(i as u32).unwrap()))
            .margin_top(18)
            .build();
        content.append(&section);
        let first = &move_buttons[i];
        section.set_header_suffix(Some(first));
        first.connect_clicked(glib::clone!(
            #[strong]
            draft,
            #[weak]
            arrangement,
            #[strong]
            update,
            move |_| {
                let mut layout = draft.borrow_mut();
                layout.order.retain(|v| *v != i);
                layout.order.insert(0, i);
                drop(layout);
                if arrangement.selected() == 0 {
                    arrangement.set_selected(1);
                }
                update();
            }
        ));
        let labels = gtk::StringList::new(&[]);
        for mode in modes {
            labels.append(&label(mode));
        }
        let resolution = adw::ComboRow::builder()
            .title("Resolution and Refresh Rate")
            .use_subtitle(true)
            .model(&labels)
            .selected(out.mode as u32)
            .build();
        section.add(&resolution);
        let scale = adw::ComboRow::builder().title("Display Scale").build();
        set_scales(&scale, &modes[out.mode], out.scale);
        section.add(&scale);
        let monitor = out.monitor;
        resolution.connect_selected_notify(glib::clone!(
            #[strong]
            draft,
            #[strong]
            state,
            #[weak]
            scale,
            #[strong]
            update,
            #[weak]
            arrangement,
            move |row| {
                let mode = row.selected() as usize;
                draft.borrow_mut().outputs[i].mode = mode;
                let current = draft.borrow().outputs[i].scale;
                let selected = &state.1[monitor].1[mode];
                set_scales(&scale, selected, current);
                if let Some(value) = selected.5.get(scale.selected() as usize) {
                    draft.borrow_mut().outputs[i].scale = *value;
                }
                if arrangement.selected() == 0 {
                    arrangement.set_selected(1);
                }
                update();
            }
        ));
        scale.connect_selected_notify(glib::clone!(
            #[strong]
            draft,
            #[strong]
            state,
            #[strong]
            update,
            #[weak]
            arrangement,
            move |row| {
                let mode = draft.borrow().outputs[i].mode;
                if let Some(value) = state.1[monitor].1[mode].5.get(row.selected() as usize) {
                    draft.borrow_mut().outputs[i].scale = *value;
                    if arrangement.selected() == 0 {
                        arrangement.set_selected(1);
                    }
                    update();
                }
            }
        ));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_uses_current_serial_supported_scale_and_timed_confirmation() {
        let spec = ("DP-1".into(), "Test".into(), "".into(), "".into());
        let mode = (
            "native".into(),
            2560,
            1440,
            120.,
            1.,
            vec![1., 1.25],
            Properties::from([("is-current".into(), true.to_variant())]),
        );
        let monitor: Monitor = (
            spec.clone(),
            vec![mode],
            Properties::from([("color-mode".into(), 2u32.to_variant())]),
        );
        let logical: Logical = (0, 0, 1., 3, true, vec![spec], Properties::new());
        let mut state: State = (37, vec![monitor], vec![logical], Properties::new());
        assert_eq!(
            state.to_variant().type_().as_str(),
            "(ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv})"
        );
        assert!(parameters(&state, 0, 0).is_none());
        assert!(parameters(&state, 0, 2).is_none());
        assert!(parameters(&state, 1, 0).is_none());
        let args = parameters(&state, 0, 1).unwrap();
        assert_eq!(args.type_().as_str(), "(uua(iiduba(ssa{sv}))a{sv})");
        assert_eq!(args.child_get::<u32>(0), 37);
        assert_eq!(args.child_get::<u32>(1), 2);
        let display = args.child_value(2).child_value(0);
        assert_eq!(display.child_get::<f64>(2), 1.25);
        assert_eq!(display.child_get::<u32>(3), 3);
        let options = display
            .child_value(5)
            .child_value(0)
            .child_get::<Properties>(2);
        assert_eq!(options["color-mode"], 2u32.to_variant());
        state.1.push(state.1[0].clone());
        assert!(parameters(&state, 0, 1).is_none());
    }

    #[test]
    fn layout_matches_connectors_and_handles_rotation_and_global_scaling() {
        let mut state: State = (112, vec![], vec![], Properties::new());
        for i in 0..2 {
            let spec = (format!("DP-{i}"), "Test".into(), "".into(), "".into());
            let mode = (
                "native".into(),
                1920,
                1080,
                60.,
                1.,
                vec![1., 2.],
                Properties::from([("is-current".into(), true.to_variant())]),
            );
            state
                .1
                .insert(0, (spec.clone(), vec![mode], Properties::new()));
            state.2.push((
                1080 * i,
                0,
                1.,
                if i == 0 { 1 } else { 0 },
                i == 0,
                vec![spec],
                Properties::new(),
            ));
        }
        let mut layout = Layout::new(&state).unwrap();
        assert_eq!(layout.arrangement, 1);
        assert!(layout.config(&state).is_none());
        layout.outputs[0].scale = 2.;
        layout.primary = 1;
        let config = layout.config(&state).unwrap();
        assert_eq!(config.type_().as_str(), "(uua(iiduba(ssa{sv}))a{sv})");
        assert_eq!(config.child_get::<u32>(0), 112);
        assert_eq!(config.child_get::<u32>(1), 2);
        let displays = config.child_value(2);
        let first = displays.child_value(0);
        assert_eq!(
            first.child_value(5).child_value(0).child_get::<String>(0),
            "DP-0"
        );
        assert!(!first.child_get::<bool>(4));
        assert!(displays.child_value(1).child_get::<bool>(4));
        assert_eq!(displays.child_value(1).child_get::<i32>(0), 540);
        state.3.insert("layout-mode".into(), 2u32.to_variant());
        assert_eq!(layout.rects(&state)[1].0, 1080);
        state
            .3
            .insert("global-scale-required".into(), true.to_variant());
        assert!(layout.config(&state).is_none());
        let mirrored = state.2[1].5[0].clone();
        state.2[0].5.push(mirrored);
        assert!(Layout::new(&state).is_none());
    }
}

use super::*;
use geometry::Rect;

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
    let mut layout = Layout::new(&state).unwrap();
    assert!(layout.config(&state).is_none());
    layout.screens[0].scale = 3.;
    assert!(layout.config(&state).is_none());
    layout.resize(&state, 0, 1.25);
    let args = layout.config(&state).unwrap();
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
    state.2[0].5.clear();
    assert!(Layout::new(&state).is_none());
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
    assert!(geometry::valid(&layout.rects(&state)));
    assert!(layout.config(&state).is_none());
    layout.resize(&state, 0, 2.);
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
    assert_eq!(layout.rects(&state)[0].w, 1080);
    layout.line(&state, false, None);
    state
        .3
        .insert("global-scale-required".into(), true.to_variant());
    assert!(layout.config(&state).is_none());
    layout.resize(&state, 0, 2.);
    assert_eq!(layout.screens[1].scale, 2.);
    assert!(layout.config(&state).is_some());
    let mirrored = state.2[1].5[0].clone();
    state.2[0].5.push(mirrored);
    assert!(Layout::new(&state).is_none());
}

fn tile(x: i32, y: i32) -> Rect {
    Rect {
        x,
        y,
        w: 1600,
        h: 900,
    }
}

#[test]
fn snap_to_edges_preserves_offsets_and_reconnects_bridge() {
    let mut row = [tile(0, 0), tile(1600, 0), tile(3200, 0)];
    geometry::place(&mut row, 2, 3208, 217, 25);
    assert_eq!(row[2], tile(3200, 217));
    geometry::place(&mut row, 2, 3208, 17, 25);
    assert_eq!(row[2], tile(3200, 0));
    geometry::place(&mut row, 1, 1600, 120, 25);
    assert_eq!(row, [tile(0, 0), tile(1600, 120), tile(3200, 0)]);
    geometry::place(&mut row, 1, 200, 930, 25);
    assert_eq!(row, [tile(0, 0), tile(200, 900), tile(1600, 0)]);
    assert!(geometry::valid(&row));
    assert!(!geometry::valid(&[tile(0, 0), tile(1600, 900)]));
    assert!(!geometry::valid(&[tile(0, 0), tile(1599, 0)]));
    assert!(!geometry::valid(&[
        tile(0, 0),
        tile(1600, 0),
        tile(0, 2500),
        tile(1600, 2500)
    ]));
}

fn extended() -> State {
    let mut state: State = (99, vec![], vec![], Properties::new());
    for i in 0..2 {
        let spec = (format!("DP-{i}"), "Test".into(), "".into(), "".into());
        let modes = vec![
            (
                "native".into(),
                2400 + 300 * i,
                1350,
                60.,
                1.5,
                vec![1., 1.5],
                Properties::from([("is-current".into(), true.to_variant())]),
            ),
            (
                format!("shared-{i}"),
                1920,
                1080,
                60.,
                1.,
                vec![1.],
                Properties::new(),
            ),
        ];
        state.1.push((spec.clone(), modes, Properties::new()));
        state
            .2
            .push((1600 * i, 0, 1.5, 0, i == 0, vec![spec], Properties::new()));
    }
    state
}

#[test]
fn drag_normalizes_negative_coordinates_and_checks_screen_limits() {
    let mut state = extended();
    let mut layout = Layout::new(&state).unwrap();
    let mut rects = layout.rects(&state);
    geometry::place(&mut rects, 1, -1780, -235, 15);
    layout.position(&rects);
    let displays = layout.config(&state).unwrap().child_value(2);
    assert_eq!(displays.child_value(1).child_get::<i32>(0), 0);
    assert_eq!(displays.child_value(0).child_get::<i32>(1), 235);
    assert_eq!(displays.child_value(0).child_get::<i32>(0), 1800);
    state
        .3
        .insert("max-screen-size".into(), (3300, 2000).to_variant());
    assert!(layout.config(&state).is_none());
}

#[test]
fn mirrored_groups_use_shared_modes_and_can_be_split_again() {
    let mut state = extended();
    let layout = Layout::new(&state).unwrap();
    let mirrored = layout.mirror(&state).unwrap();
    let displays = mirrored.config(&state).unwrap().child_value(2);
    assert_eq!(displays.n_children(), 1);
    let screen = displays.child_value(0);
    assert_eq!(screen.child_get::<f64>(2), 1.);
    let outputs = screen.child_value(5);
    for i in 0..2 {
        assert_eq!(
            outputs.child_value(i).child_get::<String>(1),
            format!("shared-{i}")
        );
        let modes = &mut state.1[i].1;
        modes[0].6.clear();
        modes[1].6.insert("is-current".into(), true.to_variant());
    }
    let second = state.2.pop().unwrap();
    state.2[0].5.extend(second.5);
    state.2[0].2 = 1.;
    let restored = Layout::new(&state).unwrap();
    assert_eq!(restored, mirrored);
    assert!(restored.config(&state).is_none());
    let split = restored.extend(&state);
    assert_eq!(split.screens[1].x, 1920);
    assert!(split.config(&state).is_some());
    state
        .3
        .insert("supports-mirroring".into(), false.to_variant());
    assert!(split.mirror(&state).is_none());
}

#[test]
fn no_mirror_without_a_common_scale() {
    let mut state = extended();
    state.1[1].1[1].5 = vec![2.];
    assert!(Layout::new(&state).unwrap().mirror(&state).is_none());
}

#[test]
fn dragging_onto_the_other_display_swaps_unequal_screens() {
    let state = extended();
    let mut layout = Layout::new(&state).unwrap();
    let mut rects = layout.rects(&state);
    geometry::place(&mut rects, 0, 1700, 10, 32);
    layout.position(&rects);
    assert_eq!((layout.screens[0].x, layout.screens[1].x), (1800, 0));
    layout.line(&state, true, None);
    let mut rects = layout.rects(&state);
    geometry::place(&mut rects, 1, -100, 900, 32);
    layout.position(&rects);
    assert_eq!((layout.screens[0].y, layout.screens[1].y), (0, 900));
}

#[test]
fn resizing_a_staggered_desktop_preserves_the_offset() {
    let mut state = extended();
    state.2[1].1 = 218;
    let mut layout = Layout::new(&state).unwrap();
    layout.resize(&state, 0, 1.);
    assert_eq!((layout.screens[1].x, layout.screens[1].y), (2400, 218));
    assert!(layout.config(&state).is_some());
}

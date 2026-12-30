use super::geometry::{self, Rect};
use super::{Mode, State, active, global_options, name, output_options};
use gtk::{glib, prelude::*};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Output {
    pub monitor: usize,
    pub mode: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Screen {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: u32,
    pub outputs: Vec<Output>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layout {
    pub screens: Vec<Screen>,
    pub primary: usize,
}

pub(super) fn global_scale(state: &State) -> bool {
    state
        .3
        .get("global-scale-required")
        .and_then(|v| v.get::<bool>())
        == Some(true)
}

impl Output {
    pub fn mode<'a>(&self, state: &'a State) -> &'a Mode {
        &state.1[self.monitor].1[self.mode]
    }

    fn scales<'a>(&self, state: &'a State) -> &'a [f64] {
        &self.mode(state).5
    }
}

impl Screen {
    pub fn title(&self, state: &State) -> String {
        self.outputs
            .iter()
            .map(|o| {
                let (spec, _, props) = &state.1[o.monitor];
                format!("{} ({})", name(spec, props), spec.0)
            })
            .collect::<Vec<_>>()
            .join(" + ")
    }

    pub fn rect(&self, state: &State) -> Rect {
        let mode = self.outputs[0].mode(state);
        let physical = state.3.get("layout-mode").and_then(|v| v.get::<u32>()) == Some(2);
        let scale = if physical { 1. } else { self.scale };
        let mut w = (mode.1 as f64 / scale).round() as i32;
        let mut h = (mode.2 as f64 / scale).round() as i32;
        if self.transform % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        Rect {
            x: self.x,
            y: self.y,
            w,
            h,
        }
    }

    // Clones share a pixel size and scale, but each connector has its own
    // mode IDs and refresh rates. Prefer its active mode at that size.
    pub fn choices(&self, state: &State) -> Vec<Vec<Output>> {
        let first = &self.outputs[0];
        let mut choices = Vec::new();
        for (index, mode) in state.1[first.monitor].1.iter().enumerate() {
            if mode.1 <= 0 || mode.2 <= 0 {
                continue;
            }
            for &scale in mode.5.iter().filter(|s| **s > 0. && s.is_finite()) {
                let mut outputs = vec![Output {
                    monitor: first.monitor,
                    mode: index,
                }];
                for o in &self.outputs[1..] {
                    let modes = &state.1[o.monitor].1;
                    let best = modes
                        .iter()
                        .enumerate()
                        .filter(|(_, other)| {
                            (other.1, other.2) == (mode.1, mode.2) && other.5.contains(&scale)
                        })
                        .max_by_key(|(i, other)| {
                            (
                                *i == o.mode,
                                other.3 == mode.3,
                                (other.3 * 100.).round() as i32,
                            )
                        });
                    if let Some((mode, _)) = best {
                        outputs.push(Output {
                            monitor: o.monitor,
                            mode,
                        });
                    }
                }
                if outputs.len() == self.outputs.len() && !choices.contains(&outputs) {
                    choices.push(outputs);
                }
            }
        }
        choices
    }

    pub fn scales(&self, state: &State) -> Vec<f64> {
        self.outputs[0]
            .scales(state)
            .iter()
            .copied()
            .filter(|s| {
                *s > 0. && s.is_finite() && self.outputs.iter().all(|o| o.scales(state).contains(s))
            })
            .collect()
    }
}

impl Layout {
    pub fn new(state: &State) -> Option<Self> {
        let mut screens = Vec::new();
        let mut seen = Vec::new();
        for logical in &state.2 {
            let mut outputs = Vec::new();
            for spec in &logical.5 {
                let monitor = state.1.iter().position(|m| &m.0 == spec)?;
                if seen.contains(&monitor) {
                    return None;
                }
                seen.push(monitor);
                let mode = state.1[monitor].1.iter().position(active)?;
                outputs.push(Output { monitor, mode });
            }
            if outputs.is_empty() {
                return None;
            }
            let screen = Screen {
                x: logical.0,
                y: logical.1,
                scale: logical.2,
                transform: logical.3,
                outputs,
            };
            let first = screen.outputs[0].mode(state);
            if first.1 <= 0
                || first.2 <= 0
                || screen.outputs[1..].iter().any(|o| {
                    let mode = o.mode(state);
                    (mode.1, mode.2) != (first.1, first.2)
                })
                || !screen.scales(state).contains(&logical.2)
            {
                return None;
            }
            screens.push(screen);
        }
        let primary = state.2.iter().position(|l| l.4)?;
        Some(Self { screens, primary })
    }

    pub fn rects(&self, state: &State) -> Vec<Rect> {
        self.screens.iter().map(|s| s.rect(state)).collect()
    }

    pub fn position(&mut self, rects: &[Rect]) {
        let left = rects.iter().map(|r| r.x).min().unwrap();
        let top = rects.iter().map(|r| r.y).min().unwrap();
        for (screen, r) in self.screens.iter_mut().zip(rects) {
            screen.x = r.x - left;
            screen.y = r.y - top;
        }
    }

    pub fn order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.screens.len()).collect();
        order.sort_by_key(|&i| (self.screens[i].x, self.screens[i].y));
        order
    }

    pub fn line(&mut self, state: &State, vertical: bool, first: Option<usize>) {
        let mut order = self.order();
        if let Some(i) = first {
            order.retain(|&j| j != i);
            order.insert(0, i);
        }
        let (mut x, mut y) = (0, 0);
        for i in order {
            let s = &mut self.screens[i];
            (s.x, s.y) = (x, y);
            let r = s.rect(state);
            if vertical {
                y += r.h;
            } else {
                x += r.w;
            }
        }
    }

    pub fn resize(&mut self, state: &State, index: usize, scale: f64) {
        for (i, screen) in self.screens.iter_mut().enumerate() {
            if index == i || global_scale(state) {
                screen.scale = scale;
            }
        }
        let mut rects = self.rects(state);
        if !geometry::valid(&rects) {
            geometry::reflow(&mut rects, index, None);
            self.position(&rects);
        }
    }

    pub fn extend(&self, state: &State) -> Self {
        let mut screens = Vec::new();
        let mut primary = 0;
        for (i, screen) in self.screens.iter().enumerate() {
            if self.primary == i {
                primary = screens.len();
            }
            for output in &screen.outputs {
                screens.push(Screen {
                    outputs: vec![output.clone()],
                    ..screen.clone()
                });
            }
        }
        let mut extended = Self { screens, primary };
        extended.line(state, false, None);
        extended
    }

    pub fn mirror(&self, state: &State) -> Option<Self> {
        if state
            .3
            .get("supports-mirroring")
            .and_then(|v| v.get::<bool>())
            == Some(false)
        {
            return None;
        }
        let mut screen = self.screens[self.primary].clone();
        for (i, other) in self.screens.iter().enumerate() {
            if self.primary != i {
                screen.outputs.extend_from_slice(&other.outputs);
            }
        }
        (screen.x, screen.y) = (0, 0);
        screen.outputs = screen.choices(state).into_iter().max_by_key(|outputs| {
            let mode = outputs[0].mode(state);
            (
                i64::from(mode.1) * i64::from(mode.2),
                outputs[0] == screen.outputs[0],
                mode.3.round() as i32,
            )
        })?;
        let scales = screen.scales(state);
        if !scales.contains(&screen.scale) {
            screen.scale = *scales.first()?;
        }
        Some(Self {
            screens: vec![screen],
            primary: 0,
        })
    }

    pub fn config(&self, state: &State) -> Option<glib::Variant> {
        let rects = self.rects(state);
        if !geometry::valid(&rects) || *self == Self::new(state)? {
            return None;
        }
        if let Some((w, h)) = state
            .3
            .get("max-screen-size")
            .and_then(|v| v.get::<(i32, i32)>())
            && rects.iter().any(|r| r.right() > w || r.bottom() > h)
        {
            return None;
        }
        let mut displays = Vec::new();
        for (i, screen) in self.screens.iter().enumerate() {
            if !screen.scales(state).contains(&screen.scale)
                || (global_scale(state) && screen.scale != self.screens[0].scale)
            {
                return None;
            }
            let outputs = screen
                .outputs
                .iter()
                .map(|o| {
                    let (spec, modes, props) = &state.1[o.monitor];
                    (&spec.0, &modes[o.mode].0, output_options(props))
                })
                .collect::<Vec<_>>();
            displays.push((
                screen.x,
                screen.y,
                screen.scale,
                screen.transform,
                i == self.primary,
                outputs,
            ));
        }
        // Mutter checks the original serial, prompts, and reverts on timeout.
        Some((state.0, 2u32, displays, global_options(&state.3)).to_variant())
    }
}

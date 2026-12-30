use crate::model::{App, Sort};
use a5os_monitor::metrics::{Reading, bytes};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

const ACCENT: u8 = 215;
const DIM: u8 = 245;
const COLORS: [u8; 5] = [215, 79, 141, 75, 211];
const BARS: &[char] = &['·', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Default)]
pub struct History([VecDeque<f64>; 5]);

impl History {
    pub fn record(&mut self, data: &[Option<Reading>; 5]) {
        for (history, reading) in self.0.iter_mut().zip(data) {
            if let Some(r) = reading {
                if history.len() == 60 {
                    history.pop_front();
                }
                history.push_back(r.value);
            } else {
                history.clear();
            }
        }
    }

    fn graph(&self, i: usize, n: usize) -> String {
        let history = &self.0[i];
        let skip = history.len().saturating_sub(n);
        let max = if matches!(i, 2 | 3) {
            history.iter().skip(skip).copied().fold(1., f64::max)
        } else {
            100.
        };
        let mut s = " ".repeat(n.saturating_sub(history.len()));
        s.extend(history.iter().skip(skip).map(|v| bar(*v / max)));
        s
    }
}

fn bar(fraction: f64) -> char {
    BARS[(fraction.clamp(0., 1.) * 8.).ceil() as usize]
}

// Process names and pasted filters are untrusted terminal text. Count cells,
// not bytes, and never let escape sequences or bidi marks through.
fn fit(text: &str, width: usize, pad: bool) -> String {
    let mut left = width;
    let mut result = String::new();
    for c in text.chars() {
        let c = if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
            ' '
        } else {
            c
        };
        let Some(n) = left.checked_sub(c.width().unwrap_or(0)) else {
            break;
        };
        left = n;
        result.push(c);
    }
    if pad {
        result.push_str(&" ".repeat(left));
    }
    result
}

fn summary(i: usize, r: &Reading, w: usize) -> String {
    match i {
        0 => {
            let mut s = format!("{:>4}   {}", r.text, r.detail);
            if w >= 60 {
                let cores: String = r
                    .series
                    .iter()
                    .take(w.saturating_sub(32).min(48))
                    .map(|(_, v)| bar(*v / 100.))
                    .collect();
                s.push_str(&format!("   {cores}"));
            }
            s
        }
        1 => format!("{:>4}   {} / {}", r.detail, r.text, r.model),
        2 | 3 => {
            let (a, b) = if i == 2 { ("R", "W") } else { ("↓", "↑") };
            format!("{a} {:>11}   {b} {:>11}", r.stats[0].1, r.stats[1].1)
        }
        _ => {
            let vram = r
                .hardware
                .iter()
                .find(|(k, _)| *k == "VRAM in use")
                .map(|(_, v)| format!("   {v} VRAM"))
                .unwrap_or_default();
            format!("{:>4}   {}{vram}", r.text, r.detail)
        }
    }
}

fn footer(app: &App, w: usize) -> String {
    if let Some(t) = &app.confirm {
        return format!(
            " End PID {} ({})?  y yes · any other key cancels",
            t.pid, t.owner.name
        );
    }
    if app.editing.is_some() {
        return format!(" / {}▏   Enter apply   Esc cancel", app.filter);
    }
    if !app.message.is_empty() {
        return format!(" {}", app.message);
    }
    let pause = if app.paused { "resume" } else { "pause" };
    if app.view.parent.is_some() {
        format!(" Esc back   p {pause}   q quit   ·   CPU per core")
    } else if w < 65 {
        format!(" / find  ↵ threads  p {pause}  q quit")
    } else {
        format!(" / find  ↵ threads  c/m/i sort  p {pause}  g GPU  e end  q quit")
    }
}

pub struct Screen {
    pub width: usize,
    pub height: usize,
    pub color: bool,
    pub once: bool,
}

impl Screen {
    pub fn too_small(&self) -> bool {
        self.width < 39 || self.height < 10
    }

    pub fn lines(&self, app: &App, history: &History) -> (Vec<String>, usize) {
        let w = self.width;
        let h = self.height;
        if self.too_small() {
            return (vec![fit(" Resize to 39×10 · q quit", w, false)], 1);
        }
        let mut lines = Vec::new();
        let line = |lines: &mut Vec<String>, color: u8, s: &str| {
            let s = fit(s, w, false);
            lines.push(if self.color && color != 0 {
                format!("\x1b[38;5;{color}m{s}\x1b[0m")
            } else {
                s
            });
        };
        let readings = &app.data.readings;
        let status = if self.once {
            "Snapshot"
        } else if app.paused {
            "Paused"
        } else {
            "Live"
        };
        let uptime = readings[0]
            .as_ref()
            .and_then(|r| r.stats.iter().find(|(k, _)| *k == "Uptime"))
            .map(|(_, v)| format!("   Up {v}"))
            .unwrap_or_default();
        line(
            &mut lines,
            ACCENT,
            &format!(" A5OS   a5top   ·   {status}{uptime}"),
        );
        let n = if self.once {
            0
        } else {
            (w.saturating_sub(42) / 2).min(60)
        };
        for (i, name) in ["CPU", "RAM", "Disk", "Net", "GPU"].iter().enumerate() {
            if i == 4 && !app.view.gpu {
                break;
            }
            let value = readings[i].as_ref().map_or_else(
                || "   —".to_string(),
                |r| summary(i, r, w.saturating_sub(n)),
            );
            let chart = if n > 0 {
                format!("  {}", history.graph(i, n))
            } else {
                String::new()
            };
            line(
                &mut lines,
                COLORS[i],
                &format!(
                    " {name:<4}  {}{chart}",
                    fit(&value, w.saturating_sub(n + 9), n > 0)
                ),
            );
        }
        let count = app.rows.len();
        let threads = app.view.parent.is_some();
        let title = if let Some(parent) = &app.view.parent {
            format!(
                " Threads  {count}   ·   {}  {}",
                parent.pid, parent.owner.name
            )
        } else {
            let order = match app.sort {
                Sort::Cpu => "CPU ↓",
                Sort::Memory => "RSS ↓",
                Sort::Pid => "PID ↑",
            };
            let query = if app.filter.is_empty() {
                String::new()
            } else {
                format!("   / {}", app.filter)
            };
            format!(" Processes  {count}   ·   {order}{query}")
        };
        if h >= 16 {
            lines.push(String::new());
        }
        line(&mut lines, ACCENT, &title);
        let user = !threads && w >= 61;
        let name_w = w.saturating_sub(32 + if user { 12 } else { 0 }).min(40);
        let row = |selected: bool, id: &str, name: &str, owner: &str, cpu: &str, last: &str| {
            let mark = if selected { "›" } else { " " };
            let owner = if user {
                format!("  {}", fit(owner, 10, true))
            } else {
                String::new()
            };
            format!(
                "{mark}{id:>7}  {}{owner}  {cpu:>6}  {last:>11}",
                fit(name, name_w, true)
            )
        };
        let header = if threads {
            row(false, "TID", "Thread", "", "CPU", "State")
        } else {
            row(false, "PID", "Process", "Owner", "CPU", "RSS")
        };
        line(&mut lines, DIM, &header);
        let page = h
            .saturating_sub(lines.len() + usize::from(!self.once))
            .max(1);
        let start = app
            .cursor
            .saturating_sub(page / 2)
            .min(count.saturating_sub(page));
        if count == 0 {
            line(
                &mut lines,
                DIM,
                if app.filter.is_empty() || threads {
                    " Waiting for data…"
                } else {
                    " No matches · Esc clears the filter"
                },
            );
        }
        // SAFETY: getuid only reads the calling user ID.
        let uid = unsafe { libc::getuid() };
        for (position, &i) in app.rows.iter().enumerate().skip(start).take(page) {
            let selected = !self.once && position == app.cursor;
            let text = if threads {
                let [name, tid, state, cpu] = &app.data.threads[i];
                row(selected, tid, name, "", cpu, state)
            } else {
                let t = &app.data.tasks[i];
                let cpu = t.cpu.map_or_else(|| "—".into(), |v| format!("{v:.1}%"));
                let owner = if t.target.owner.uid == 0 {
                    "System".into()
                } else if t.target.owner.uid == uid {
                    "You".into()
                } else {
                    t.target.owner.uid.to_string()
                };
                row(
                    selected,
                    &t.target.pid.to_string(),
                    &t.target.owner.name,
                    &owner,
                    &cpu,
                    &bytes(t.rss as f64),
                )
            };
            line(&mut lines, if selected { ACCENT } else { 0 }, &text);
        }
        if !self.once {
            lines.resize(h - 1, String::new());
            line(
                &mut lines,
                if app.confirm.is_some() {
                    203
                } else {
                    COLORS[1]
                },
                &footer(app, w),
            );
        }
        (lines, page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_cannot_escape_or_overrun_columns() {
        assert_eq!(fit("起動a", 4, false), "起動");
        assert_eq!(fit("x\x1b[1m\n\u{202e}", 9, true), "x [1m    ");
    }
    #[test]
    fn history_stays_bounded() {
        let mut h = History::default();
        for _ in 0..100 {
            h.record(&std::array::from_fn(|_| {
                Some(Reading {
                    value: 50.,
                    text: String::new(),
                    detail: String::new(),
                    model: String::new(),
                    stats: vec![],
                    series: vec![],
                    hardware: vec![],
                })
            }));
        }
        assert_eq!(h.0[0].len(), 60);
        assert_eq!(h.graph(0, 3), "▄▄▄");
    }
}

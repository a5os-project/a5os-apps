use a5os_monitor::{
    metrics::{Reading, System},
    process::{self, Target, Task, Tasks, Threads},
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::io;

#[derive(Clone, Default, PartialEq)]
pub struct View {
    pub pid: Option<u32>,
    pub parent: Option<Target>,
    pub gpu: bool,
}

#[derive(Default)]
pub struct Sample {
    pub readings: [Option<Reading>; 5],
    pub tasks: Vec<Task>,
    pub threads: Vec<[String; 4]>,
}

#[derive(Default)]
pub struct Worker {
    system: System,
    tasks: Tasks,
    threads: Threads,
    parent: Option<Target>,
}

impl Worker {
    pub fn sample(&mut self, view: &View) -> io::Result<Sample> {
        if self.parent != view.parent {
            self.tasks = Tasks::default();
            self.threads = Threads::default();
            self.parent.clone_from(&view.parent);
        }
        let (readings, total) = self.system.sample(view.gpu);
        let mut sample = Sample {
            readings,
            ..Default::default()
        };
        if let Some(parent) = &view.parent {
            sample.threads = self.threads.sample(parent)?;
        } else {
            sample.tasks = self.tasks.sample(total, view.pid)?;
        }
        Ok(sample)
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Sort {
    #[default]
    Cpu,
    Memory,
    Pid,
}

#[derive(Default)]
pub struct App {
    pub view: View,
    pub data: Sample,
    pub sort: Sort,
    pub paused: bool,
    pub filter: String,
    pub editing: Option<String>,
    pub confirm: Option<Target>,
    pub message: String,
    pub rows: Vec<usize>,
    pub cursor: usize,
    follow: Option<Target>,
}

impl App {
    pub fn accept(&mut self, sample: Sample) {
        self.data = sample;
        self.reorder();
    }

    fn reorder(&mut self) {
        self.rows.clear();
        if self.view.parent.is_some() {
            self.rows.extend(0..self.data.threads.len());
        } else {
            let tasks = &self.data.tasks;
            let query = self.filter.trim().to_lowercase();
            let pid = query.parse::<u32>().ok();
            self.rows.extend((0..tasks.len()).filter(|&i| {
                let t = &tasks[i].target;
                query.is_empty()
                    || pid.map_or_else(
                        || t.owner.name.to_lowercase().contains(&query),
                        |p| t.pid == p,
                    )
            }));
            self.rows.sort_unstable_by(|&a, &b| {
                let (a, b) = (&tasks[a], &tasks[b]);
                match self.sort {
                    Sort::Cpu => b
                        .cpu
                        .partial_cmp(&a.cpu)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(b.rss.cmp(&a.rss)),
                    Sort::Memory => b.rss.cmp(&a.rss),
                    Sort::Pid => a.target.pid.cmp(&b.target.pid),
                }
                .then(a.target.pid.cmp(&b.target.pid))
            });
            if let Some(target) = &self.follow {
                if let Some(index) = self.rows.iter().position(|&i| tasks[i].target == *target) {
                    self.cursor = index;
                } else {
                    self.follow = None;
                }
            }
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    fn selected(&self) -> Option<&Target> {
        let i = *self.rows.get(self.cursor)?;
        self.data.tasks.get(i).map(|t| &t.target)
    }

    fn seek(&mut self, index: usize) {
        self.cursor = index.min(self.rows.len().saturating_sub(1));
        self.follow = self.selected().cloned();
    }

    pub fn update_scope(&mut self) {
        // Edit the full in-memory list. Narrow procfs reads only when the
        // query is committed, so typing digits never queues a scan per key.
        self.view.pid = if self.editing.is_none() {
            self.filter.trim().parse().ok()
        } else {
            None
        };
    }

    fn reset(&mut self) {
        self.update_scope();
        self.follow = None;
        self.cursor = 0;
        self.reorder();
    }

    pub fn paste(&mut self, text: &str) {
        if self.editing.is_some() {
            let room = 128usize.saturating_sub(self.filter.chars().count());
            self.filter
                .extend(text.chars().filter(|c| !c.is_control()).take(room));
            self.reset();
        }
    }

    pub fn back(&mut self) {
        self.follow = self.view.parent.take();
        self.cursor = 0;
        self.paused = false;
        self.data.threads.clear();
        self.rows.clear();
    }

    /// Return true only when the session should close.
    pub fn key(&mut self, key: KeyEvent, page: usize) -> bool {
        use KeyCode::*;
        self.message.clear();
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('c') {
            return true;
        }
        if let Some(target) = self.confirm.take() {
            if key.code == Char('y') && key.modifiers.is_empty() {
                self.message = match process::end(&target) {
                    Ok(()) => format!("Quit requested for PID {}", target.pid),
                    Err(e) => format!("Could not end PID {} · {e}", target.pid),
                };
            }
            return false;
        }
        if self.editing.is_some() {
            match key.code {
                Esc => self.filter = self.editing.take().unwrap(),
                Enter => self.editing = None,
                Backspace => {
                    self.filter.pop();
                }
                Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => self.filter.clear(),
                Char(c) if !c.is_control() && self.filter.chars().count() < 128 => {
                    self.filter.push(c)
                }
                _ => return false,
            }
            self.reset();
            return false;
        }
        let list = self.view.parent.is_none();
        match key.code {
            Char('q') => return true,
            Char('p') => self.paused = !self.paused,
            Char('g') => self.view.gpu = !self.view.gpu,
            Up | Char('k') => self.seek(self.cursor.saturating_sub(1)),
            Down | Char('j') => self.seek(self.cursor + 1),
            PageUp => self.seek(self.cursor.saturating_sub(page)),
            PageDown => self.seek(self.cursor + page),
            Home => {
                self.cursor = 0;
                self.follow = None;
            }
            End => self.seek(usize::MAX),
            Esc if !list => self.back(),
            Esc => {
                self.filter.clear();
                self.reset();
            }
            Char('/') if list => {
                self.editing = Some(std::mem::take(&mut self.filter));
                self.reset();
            }
            Char('c' | 'm' | 'i') if list => {
                self.sort = match key.code {
                    Char('m') => Sort::Memory,
                    Char('i') => Sort::Pid,
                    _ => Sort::Cpu,
                };
                self.reset();
            }
            Enter if list => {
                if let Some(target) = self.selected().cloned() {
                    self.view.parent = Some(target);
                    self.follow = None;
                    self.cursor = 0;
                    self.paused = false;
                    self.rows.clear();
                    self.data.tasks.clear();
                }
            }
            Char('e') if list => {
                self.confirm = self.selected().filter(|t| t.allowed()).cloned();
                if self.confirm.is_none() {
                    self.message = "Select another process you own".into();
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use process::OwnerName;

    fn task(pid: u32, start: u64, cpu: f64) -> Task {
        Task {
            target: Target {
                owner: OwnerName {
                    name: "test".into(),
                    uid: 1000,
                },
                pid,
                start,
            },
            rss: 0,
            cpu: Some(cpu),
        }
    }

    #[test]
    fn follow_identity_across_sort_and_release_on_pid_reuse() {
        let mut app = App::default();
        for (start, cpu) in [(1, 0.), (1, 10.), (2, 10.)] {
            app.accept(Sample {
                tasks: vec![task(10, start, cpu), task(100, 1, 5.)],
                ..Default::default()
            });
            if cpu == 0. {
                app.seek(1);
                assert_eq!(app.selected().unwrap().pid, 10);
            } else if start == 1 {
                assert_eq!(app.cursor, 0);
                assert_eq!(app.follow.as_ref(), app.selected());
            } else {
                assert!(app.follow.is_none());
            }
        }
    }

    #[test]
    fn exact_pid_filter_and_cancel_restore_selection_list() {
        let mut app = App {
            filter: "10".into(),
            ..Default::default()
        };
        app.accept(Sample {
            tasks: vec![task(10, 1, 0.), task(100, 1, 5.)],
            ..Default::default()
        });
        assert_eq!(app.rows, [0]);
        app.update_scope();
        assert_eq!(app.view.pid, Some(10));
        app.key(KeyCode::Char('/').into(), 5);
        assert_eq!(app.view.pid, None);
        app.paste("TEST\n");
        assert_eq!(app.rows, [1, 0]);
        app.key(KeyCode::Esc.into(), 5);
        assert_eq!(app.view.pid, Some(10));
        assert_eq!(app.rows, [0]);
    }
}

//! On-demand process controls. Only act on the confirmed, owned snapshot.
use crate::process::{self, Target};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};

fn check(target: &Target) -> io::Result<()> {
    if !target.allowed() || !target.is_current() {
        return Err(io::Error::other(
            "The process exited, changed identity or belongs to another account.",
        ));
    }
    Ok(())
}

fn mask(text: &str) -> io::Result<libc::cpu_set_t> {
    let bad = || io::Error::other("Enter logical processor numbers, such as 0,2-5.");
    let id = |s: &str| {
        s.trim()
            .parse::<usize>()
            .ok()
            .filter(|n| *n < libc::CPU_SETSIZE as usize)
            .ok_or_else(bad)
    };
    // SAFETY: An all-zero CPU set is the empty set. All indices are checked above.
    let mut set = unsafe { std::mem::zeroed() };
    for part in text.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (id(a)?, id(b)?);
        if a > b {
            return Err(bad());
        }
        for cpu in a..=b {
            unsafe { libc::CPU_SET(cpu, &mut set) }
        }
    }
    Ok(set)
}

#[derive(Clone)]
struct Settings {
    nice: i32,
    cpus: String,
    stopped: bool,
}

fn settings(target: &Target) -> io::Result<Settings> {
    check(target)?;
    let dir = Path::new("/proc").join(target.pid.to_string());
    let stat = fs::read_to_string(dir.join("stat"))?;
    let status = fs::read_to_string(dir.join("status"))?;
    let missing = || io::Error::other("Process information is unavailable.");
    let fields = stat.rsplit_once(')').ok_or_else(missing)?.1;
    let nice = fields
        .split_ascii_whitespace()
        .nth(16)
        .and_then(|v| v.parse().ok())
        .ok_or_else(missing)?;
    let cpus = status
        .lines()
        .find_map(|s| s.strip_prefix("Cpus_allowed_list:"))
        .ok_or_else(missing)?
        .trim()
        .to_owned();
    check(target)?;
    Ok(Settings {
        nice,
        cpus,
        stopped: fields.trim_start().starts_with('T'),
    })
}

fn schedule(target: &Target, nice: Option<i32>, cpus: Option<&str>) -> io::Result<()> {
    check(target)?;
    let set = cpus.map(mask).transpose()?;
    let tasks = Path::new("/proc").join(target.pid.to_string()).join("task");
    let mut updated = 0;
    for entry in fs::read_dir(tasks)? {
        let path = entry?.path();
        let Some(thread) = process::read(&path, 1) else {
            continue;
        };
        let tid = thread.target.pid;
        // Linux nice and affinity apply to individual threads. Check membership
        // and start time just before each numeric-TID syscall. No elevation.
        let current = || -> io::Result<()> {
            check(target)?;
            check(&thread.target)?;
            if process::read(&path, 1).is_none_or(|t| t.target != thread.target) {
                return Err(io::Error::other(
                    "The process's threads changed. Check the current settings.",
                ));
            }
            Ok(())
        };
        if let Some(set) = &set {
            current()?;
            // SAFETY: set is a valid initialized cpu_set_t of the given length.
            if unsafe { libc::sched_setaffinity(tid as i32, std::mem::size_of_val(set), set) } != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if let Some(value) = nice {
            current()?;
            // SAFETY: setpriority takes scalar arguments only.
            if unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, value) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        updated += 1;
    }
    if updated == 0 {
        return Err(io::Error::other("No threads are available."));
    }
    Ok(())
}

fn tree(root: &Target) -> io::Result<Vec<Target>> {
    check(root)?;
    let mut children = HashMap::<u32, Vec<Target>>::new();
    for entry in fs::read_dir("/proc")?.flatten() {
        if entry.file_name().to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        let path = entry.path();
        let Some(task) = process::read(&path, 1) else {
            continue;
        };
        if task.target.owner.uid != root.owner.uid {
            continue;
        }
        let parent = task.parent;
        children.entry(parent).or_default().push(task.target);
    }
    let mut result = vec![root.clone()];
    let mut seen = HashSet::from([root.pid]);
    let mut i = 0;
    while i < result.len() {
        let parent = &result[i];
        let start = parent.start;
        for child in children.remove(&parent.pid).unwrap_or_default() {
            if child.pid == std::process::id() {
                return Err(io::Error::other(
                    "This process tree contains System Monitor.",
                ));
            }
            if child.allowed() && child.start >= start && seen.insert(child.pid) {
                result.push(child);
            }
        }
        i += 1;
    }
    check(root)?;
    Ok(result)
}

enum Change {
    Tree(Vec<Target>),
    Pause(bool),
    Schedule(Option<i32>, Option<String>),
}
impl Change {
    fn apply(self, target: &Target) -> io::Result<()> {
        check(target)?;
        match self {
            Self::Tree(confirmed) => {
                let current = tree(target)?;
                let still_present = current
                    .iter()
                    .map(|t| (t.pid, t))
                    .collect::<HashMap<_, _>>();
                for task in confirmed.iter().rev() {
                    if still_present.get(&task.pid) == Some(&task) {
                        process::end(task)?;
                    }
                }
                Ok(())
            }
            Self::Pause(pause) => {
                process::signal(target, if pause { libc::SIGSTOP } else { libc::SIGCONT })
            }
            Self::Schedule(nice, cpus) => schedule(target, nice, cpus.as_deref()),
        }
    }
}

async fn confirm(dialog: &adw::Dialog, target: Target, change: Change) {
    let (verb, body) = match &change {
        Change::Tree(tasks) => (
            "End Process Tree",
            format!(
                "Ask {} owned processes to quit, including PID {}. Unsaved work may be lost.",
                tasks.len(),
                target.pid
            ),
        ),
        Change::Pause(true) => (
            "Suspend",
            "The app will stop responding until you resume it. Other apps may depend on it.".into(),
        ),
        Change::Pause(false) => ("Resume", "Allow this process to run again.".into()),
        Change::Schedule(nice, cpus) => (
            "Apply",
            format!(
                "Change all current threads of PID {}.{}{} Increasing priority again may require permission.",
                target.pid,
                nice.map_or_else(String::new, |v| format!(" Nice value {v}.")),
                cpus.as_ref()
                    .map_or_else(String::new, |v| format!(" Processors {v}."))
            ),
        ),
    };
    let ask = adw::AlertDialog::new(
        Some(&format!("{verb} · {}?", target.owner.name)),
        Some(&body),
    );
    ask.set_heading_use_markup(false);
    ask.set_body_use_markup(false);
    ask.add_responses(&[("cancel", "Cancel"), ("yes", verb)]);
    ask.set_default_response(Some("cancel"));
    ask.set_close_response("cancel");
    if matches!(change, Change::Tree(_) | Change::Pause(true)) {
        ask.set_response_appearance("yes", adw::ResponseAppearance::Destructive);
    }
    if ask.choose_future(Some(dialog)).await != "yes" || !dialog.is_mapped() {
        return;
    }
    dialog.set_sensitive(false);
    let result = gio::spawn_blocking(move || change.apply(&target))
        .await
        .unwrap();
    dialog.set_sensitive(true);
    match result {
        Ok(()) => {
            dialog.close();
        }
        Err(e) => a5os_ui::error_dialog(
            "Couldn’t complete change",
            &format!("{e}. Some threads or processes may already have changed."),
        )
        .present(Some(dialog)),
    }
}

pub fn show(window: &adw::ApplicationWindow, target: Target) {
    let dialog = adw::Dialog::builder()
        .title("Process Controls")
        .content_width(460)
        .build();
    let toolbar = adw::ToolbarView::new();
    let bar = adw::HeaderBar::new();
    bar.set_title_widget(Some(&adw::WindowTitle::new(
        "Process Controls",
        &format!("{} · PID {}", target.owner.name, target.pid),
    )));
    toolbar.add_top_bar(&bar);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
    page.add_css_class("a5os-page");
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(window));
    glib::spawn_future_local(async move {
        let proc = target.clone();
        let result = gio::spawn_blocking(move || settings(&proc)).await.unwrap();
        let config = match result {
            Ok(s) => s,
            Err(e) => {
                page.append(
                    &gtk::Label::builder()
                        .wrap(true)
                        .label(e.to_string())
                        .build(),
                );
                return;
            }
        };
        let group = adw::PreferencesGroup::builder().description("Values shown for the main thread. Changes apply to all current threads. Higher nice values lower priority.").build();
        let nice = adw::SpinRow::with_range(-20., 19., 1.);
        nice.set_title("Priority (nice)");
        nice.set_value(config.nice.into());
        group.add(&nice);
        let cpus = adw::EntryRow::builder()
            .title("CPU affinity")
            .text(&config.cpus)
            .build();
        cpus.set_max_length(1024);
        group.add(&cpus);
        page.append(&group);
        let apply = gtk::Button::with_label("Apply Changes");
        apply.add_css_class("suggested-action");
        apply.set_sensitive(false);
        let update = glib::clone!(
            #[weak]
            nice,
            #[weak]
            cpus,
            #[weak]
            apply,
            #[strong]
            config,
            move || {
                apply.set_sensitive(
                    nice.value() as i32 != config.nice || cpus.text().trim() != config.cpus,
                );
            }
        );
        nice.connect_value_notify(glib::clone!(
            #[strong]
            update,
            move |_| update()
        ));
        cpus.connect_changed(move |_| update());
        page.append(&apply);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_homogeneous(true);
        let pause = gtk::Button::with_label(if config.stopped { "Resume" } else { "Suspend" });
        let end = gtk::Button::with_label("End Process Tree…");
        end.add_css_class("destructive-action");
        row.append(&pause);
        row.append(&end);
        page.append(&row);
        for (i, button) in [apply, pause, end].iter().enumerate() {
            button.connect_clicked(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                nice,
                #[weak]
                cpus,
                #[strong]
                target,
                #[strong]
                config,
                move |_| {
                    let target = target.clone();
                    let priority = nice.value() as i32;
                    let list = cpus.text().trim().to_owned();
                    let config = config.clone();
                    glib::spawn_future_local(async move {
                        let change = match i {
                            0 => {
                                let nice = (priority != config.nice).then_some(priority);
                                let list = (list != config.cpus).then_some(list);
                                if nice.is_none() && list.is_none() {
                                    return;
                                }
                                if let Some(text) = list.as_ref()
                                    && let Err(e) = mask(text)
                                {
                                    a5os_ui::error_dialog("Check CPU affinity", &e.to_string())
                                        .present(Some(&dialog));
                                    return;
                                }
                                Change::Schedule(nice, list)
                            }
                            1 => Change::Pause(!config.stopped),
                            _ => {
                                let proc = target.clone();
                                dialog.set_sensitive(false);
                                let result =
                                    gio::spawn_blocking(move || tree(&proc)).await.unwrap();
                                dialog.set_sensitive(true);
                                if !dialog.is_mapped() {
                                    return;
                                }
                                match result {
                                    Ok(tasks) => Change::Tree(tasks),
                                    Err(e) => {
                                        a5os_ui::error_dialog(
                                            "Couldn’t read process tree",
                                            &e.to_string(),
                                        )
                                        .present(Some(&dialog));
                                        return;
                                    }
                                }
                            }
                        };
                        confirm(&dialog, target, change).await;
                    });
                }
            ));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn affinity_validates_cpu_indices_and_ranges() {
        for text in ["", "1-0", "0,", "-1", "1-2-3", "1024", "0-65535"] {
            assert!(mask(text).is_err(), "{text}");
        }
        let set = mask("0, 3-5").unwrap();
        // SAFETY: all indices below are within CPU_SETSIZE.
        unsafe {
            assert!(libc::CPU_ISSET(0, &set));
            assert!(!libc::CPU_ISSET(1, &set));
            assert!(libc::CPU_ISSET(4, &set));
        }
    }
    #[test]
    fn controls_only_affect_the_confirmed_test_child() {
        use std::{process::Command, thread, time::Duration};
        let mut child = Command::new("/bin/sleep").arg("8").spawn().unwrap();
        let path = Path::new("/proc").join(child.id().to_string());
        let target = process::read(&path, 1).unwrap().target;
        let old = settings(&target).unwrap();
        let mut stale = target.clone();
        stale.start += 1;
        assert!(schedule(&stale, Some(19), None).is_err());
        assert!(Change::Pause(true).apply(&stale).is_err());
        assert_eq!(settings(&target).unwrap().nice, old.nice);
        let cpu = old.cpus.split([',', '-']).next().unwrap();
        schedule(&target, Some(19), Some(cpu)).unwrap();
        let next = settings(&target).unwrap();
        assert_eq!(next.cpus, cpu);
        assert_eq!(next.nice, 19);
        for pause in [true, false] {
            Change::Pause(pause).apply(&target).unwrap();
            for _ in 0..50 {
                if settings(&target).unwrap().stopped == pause {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(settings(&target).unwrap().stopped, pause);
        }
        let snapshot = tree(&target).unwrap();
        assert_eq!(snapshot, std::slice::from_ref(&target));
        Change::Tree(snapshot).apply(&target).unwrap();
        assert!(!child.wait().unwrap().success());
        assert!(settings(&target).is_err());
    }
}

//! Query systemd only on demand. Never start, reload or authorize a unit to inspect it.
use super::{Entry, systemd};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
};

async fn unit_properties(bus: gio::BusType, path: &str, kind: &str) -> Option<glib::VariantDict> {
    let reply = gio::bus_get_future(bus)
        .await
        .ok()?
        .call_future(
            Some("org.freedesktop.systemd1"),
            path,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some(&(format!("org.freedesktop.systemd1.{kind}"),).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1500,
        )
        .await
        .ok()?;
    (reply.type_().as_str() == "(a{sv})")
        .then(|| glib::VariantDict::new(Some(&reply.child_value(0))))
}

fn launch_time(dict: &glib::VariantDict) -> Option<String> {
    let timestamp = |key| dict.lookup::<u64>(key).ok().flatten().filter(|v| *v != 0);
    let elapsed = timestamp("ActiveEnterTimestampMonotonic")?
        .checked_sub(timestamp("InactiveExitTimestampMonotonic")?)?;
    Some(match elapsed {
        0..=999 => "<1 ms".into(),
        1000..=999_999 => format!("{} ms", elapsed / 1000),
        _ => format!("{:.2} s", elapsed as f64 / 1e6),
    })
}

pub(super) async fn timings(entries: &[Entry]) -> Vec<(usize, String)> {
    let mut matched = Vec::new();
    if entries.is_empty() {
        return matched;
    }
    let bus = gio::BusType::Session;
    let Ok(result) = systemd(
        bus,
        "ListUnitsByPatterns",
        (Vec::<String>::new(), vec!["app-*@autostart.service"]).to_variant(),
    )
    .await
    else {
        return matched;
    };
    if result.type_().as_str() != "(a(ssssssouso))" {
        return matched;
    }
    for unit in result.child_value(0).iter().take(128) {
        let path = unit.child_value(6);
        let Some(dict) = unit_properties(bus, path.str().unwrap(), "Unit").await else {
            break;
        };
        let Some(source) = dict.lookup::<String>("SourcePath").ok().flatten() else {
            continue;
        };
        if let Some(index) = entries.iter().position(|e| e.path == Path::new(&source))
            && let Some(time) = launch_time(&dict)
        {
            matched.push((index, time));
        }
    }
    matched
}

fn result_text(result: &str) -> &str {
    match result {
        "success" => "The last operation succeeded.",
        "exit-code" => "The program returned a failure code.",
        "timeout" => "The service took too long to respond.",
        "signal" => "A signal terminated the service.",
        "core-dump" => "The service crashed and produced a core dump.",
        "oom-kill" => "The system ran out of memory and terminated the service.",
        "start-limit-hit" => "Too many starts failed in a short time.",
        "resources" => "The system couldn’t provide the required resources.",
        "watchdog" => "The service stopped responding to its watchdog.",
        _ => result,
    }
}

fn journal(bus: gio::BusType, id: &str) -> std::io::Result<String> {
    let mut cmd = Command::new("/usr/bin/journalctl");
    if bus == gio::BusType::Session {
        cmd.arg("--user");
    }
    let mut child = cmd
        .args([
            "--no-pager",
            "--boot",
            "--quiet",
            "--lines=25",
            "--output=short-iso",
        ])
        .arg(format!("--unit={id}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut data = Vec::new();
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(32768)
        .read_to_end(&mut data);
    let status = child.wait()?;
    result?;
    if data.is_empty() || (!status.success() && data.len() < 32768) {
        return Ok("No accessible journal entries for this boot.".into());
    }
    Ok(String::from_utf8_lossy(&data).trim().to_owned())
}

pub(super) fn show(parent: &gtk::Box, bus: gio::BusType, id: String, path: String) {
    let dialog = adw::Dialog::builder()
        .title(&id)
        .content_width(570)
        .content_height(460)
        .build();
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    page.add_css_class("a5os-page");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&page)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    bar.set_content(Some(&scroll));
    dialog.set_child(Some(&bar));
    dialog.present(Some(parent));
    let status = gtk::Label::builder()
        .label("Reading service details…")
        .wrap(true)
        .xalign(0.)
        .build();
    page.append(&status);
    glib::spawn_future_local(async move {
        let Some(unit) = unit_properties(bus, &path, "Unit").await else {
            status.set_label("Service details are no longer available.");
            return;
        };
        let service = unit_properties(bus, &path, "Service").await;
        let mut lines = vec![];
        if let Ok(Some(state)) = unit.lookup::<String>("ActiveState") {
            lines.push(format!("State · {state}"));
        }
        if let Some(service) = service
            && let Ok(Some(result)) = service.lookup::<String>("Result")
        {
            lines.push(result_text(&result).to_owned());
            if result == "exit-code"
                && let Ok(Some(code)) = service.lookup::<i32>("ExecMainStatus")
            {
                lines.push(format!("Exit code {code}"));
            }
        }
        if let Some(time) = launch_time(&unit) {
            lines.push(format!("Activation · {time}"));
        }
        status.set_label(&lines.join("\n"));
        for (key, title) in [
            ("Requires", "Required units"),
            ("Wants", "Optional units"),
            ("After", "Starts after"),
        ] {
            if let Ok(Some(deps)) = unit.lookup::<Vec<String>>(key)
                && !deps.is_empty()
            {
                let name = gtk::Label::builder()
                    .label(title)
                    .xalign(0.)
                    .css_classes(["a5os-section"])
                    .build();
                page.append(&name);
                page.append(
                    &gtk::Label::builder()
                        .label(deps.join(", "))
                        .wrap(true)
                        .wrap_mode(gtk::pango::WrapMode::WordChar)
                        .selectable(true)
                        .xalign(0.)
                        .build(),
                );
            }
        }
        let button = gtk::Button::with_label("Show Recent Logs");
        let logs = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .selectable(true)
            .xalign(0.)
            .css_classes(["monospace", "caption"])
            .build();
        page.append(&button);
        page.append(&logs);
        button.connect_clicked(glib::clone!(
            #[weak]
            logs,
            move |button| {
                button.set_visible(false);
                logs.set_label("Reading logs…");
                let id = id.clone();
                let logs = logs.clone();
                glib::spawn_future_local(async move {
                    let result = gio::spawn_blocking(move || journal(bus, &id))
                        .await
                        .unwrap();
                    logs.set_label(&result.unwrap_or_else(|e| e.to_string()));
                });
            }
        ));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_report_measured_activation_durations() {
        let dict = glib::VariantDict::new(None);
        assert!(launch_time(&dict).is_none());
        dict.insert("InactiveExitTimestampMonotonic", 100_000u64);
        dict.insert("ActiveEnterTimestampMonotonic", 50_000u64);
        assert!(launch_time(&dict).is_none());
        dict.insert("ActiveEnterTimestampMonotonic", 242_000u64);
        assert_eq!(launch_time(&dict).as_deref(), Some("142 ms"));
    }
}

use super::{Inbox, MoveJob, worker};
use crate::{feedback, transfer::folder_title};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

pub(super) enum Destination {
    Archive,
    Trash,
    Choose,
}

impl Inbox {
    fn editing(&self) -> bool {
        self.window.upgrade().is_none_or(|window| {
            window.visible_dialog().is_some()
                || gtk::prelude::GtkWindowExt::focus(&window)
                    .is_some_and(|w| w.is_ancestor(&self.search))
        })
    }

    pub(super) fn file(self: &Rc<Self>, destination: Destination) {
        if self.editing() || self.spinner.is_spinning() {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let current = self.current.borrow();
        let Some(mail) = current.as_ref() else { return };
        let Some(item) = self
            .focused()
            .and_then(|i| mail.page.items.get(i))
            .or_else(|| mail.opened.as_ref().map(|(i, _)| i))
        else {
            return;
        };
        let special = &mail.page.special;
        let (target, title) = match destination {
            Destination::Archive => (special.archive.clone(), "Choose an archive folder"),
            Destination::Trash => (special.trash.clone(), "Choose a trash folder"),
            Destination::Choose => (None, "Move to folder"),
        };
        let mut job = MoveJob {
            source: mail.folder.clone(),
            validity: mail.page.validity,
            uid: item.uid,
            destination: target.unwrap_or_default(),
        };
        if !job.destination.is_empty() {
            drop(current);
            self.move_message(job, false);
            return;
        }
        let choices = mail
            .page
            .folders
            .iter()
            .filter(|s| **s != mail.folder.name)
            .cloned()
            .collect::<Vec<_>>();
        if choices.is_empty() {
            self.alert("There’s no other writable folder listed. Create a folder in webmail and refresh Mail.");
            return;
        }
        let picker = crate::chooser("Destination folder");
        let labels = choices.iter().map(|s| folder_title(s)).collect::<Vec<_>>();
        let labels = labels.iter().map(String::as_str).collect::<Vec<_>>();
        picker.set_model(Some(&gtk::StringList::new(&labels)));
        picker.remove_css_class("flat");
        let dialog = adw::AlertDialog::new(Some(title), Some(item.header.title()));
        dialog.set_body_use_markup(false);
        dialog.set_extra_child(Some(&picker));
        dialog.add_responses(&[("cancel", "Cancel"), ("move", "Move")]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
        self.stop_sync();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&window)).await == "move"
                && let Some(inbox) = weak.upgrade()
                && let Some(chosen) = choices.get(picker.selected() as usize)
            {
                job.destination = chosen.clone();
                inbox.move_message(job, false);
            }
        });
    }

    pub(super) fn clear_undo(&self) {
        self.enable("undo", false);
        if let Some((_, toast)) = self.undo.take() {
            toast.dismiss();
        }
    }

    pub(super) fn undo_move(self: &Rc<Self>) {
        if self.editing() || self.spinner.is_spinning() {
            return;
        }
        let Some((job, toast)) = self.undo.take() else {
            return;
        };
        toast.dismiss();
        self.move_message(job, true);
    }

    fn move_message(self: &Rc<Self>, job: MoveJob, undoing: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        self.clear_undo();
        self.busy(true);
        let inbox = self.clone();
        glib::spawn_future_local(async move {
            let result = worker(move || Ok((job.execute()?, job))).await;
            match result {
                Err(msg) => {
                    inbox.busy(false);
                    inbox.alert(msg);
                }
                Ok((inverse, job)) => {
                    inbox.remove_moved(&job);
                    inbox.busy(false);
                    let name = folder_title(&job.destination);
                    let title = if undoing {
                        format!("Restored to {name}")
                    } else {
                        format!("Moved to {name}")
                    };
                    if !undoing
                        && let Some(reverse) = inverse
                        && let Some(overlay) = window.content().and_downcast::<adw::ToastOverlay>()
                    {
                        let toast = adw::Toast::builder()
                            .title(&title)
                            .use_markup(false)
                            .button_label("Undo")
                            .action_name("win.undo")
                            .timeout(8)
                            .build();
                        inbox.undo.replace(Some((reverse, toast.clone())));
                        inbox.enable("undo", true);
                        overlay.add_toast(toast);
                    } else {
                        feedback(&window, &title);
                    }
                    inbox.sync();
                }
            }
        });
    }

    fn remove_moved(&self, job: &MoveJob) {
        let mut current = self.current.borrow_mut();
        let Some(m) = current.as_mut() else { return };
        if m.folder.account != job.source.account
            || m.folder.name != job.source.name
            || m.page.validity != job.validity
        {
            return;
        }
        let remove = m.page.items.iter().position(|i| i.uid == job.uid);
        if let Some(pos) = remove {
            m.page.items.remove(pos);
            if let Some(row) = self.list.row_at_index(pos as i32) {
                self.list.remove(&row);
            }
        }
        if m.opened
            .as_ref()
            .is_some_and(|(item, _)| item.uid == job.uid)
        {
            m.opened.take();
            self.clear_reader(!m.page.items.is_empty());
        }
        let next = remove.map(|index| index.min(m.page.items.len().saturating_sub(1)));
        drop(current);
        if let Some(row) = next.and_then(|i| self.list.row_at_index(i as i32)) {
            row.grab_focus();
        }
    }
}

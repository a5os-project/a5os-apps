use super::{Account, Composer, Draft, Rc, Snapshot, action, glib, worker};
use adw::prelude::*;
use std::time::Duration;

pub(super) const SAVED: &str = "Saved on this device";

impl Drop for Composer {
    fn drop(&mut self) {
        self.cancel_save();
    }
}

impl Composer {
    pub(super) fn setup_drafts(self: &Rc<Self>, window: &adw::ApplicationWindow) {
        action(
            window,
            "save",
            &["<Ctrl>s"],
            glib::clone!(
                #[weak(rename_to=editor)]
                self,
                move || {
                    if !editor.busy.get()
                        && editor
                            .window
                            .upgrade()
                            .is_some_and(|w| w.visible_dialog().is_none())
                    {
                        editor.save(true);
                    }
                }
            ),
        );
        action(
            window,
            "discard",
            &[],
            glib::clone!(
                #[weak(rename_to=editor)]
                self,
                move || editor.confirm_close(true)
            ),
        );
        window.connect_close_request(glib::clone!(
            #[weak(rename_to=editor)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |w| {
                if editor.busy.get() || w.visible_dialog().is_some() {
                    return glib::Propagation::Stop;
                }
                if !editor.edited.get() {
                    return glib::Propagation::Proceed;
                }
                editor.confirm_close(false);
                glib::Propagation::Stop
            }
        ));
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        let (start, end) = self.text.bounds();
        Snapshot {
            sender: self
                .sender()
                .as_ref()
                .map(Account::identity)
                .or_else(|| self.preferred.borrow().clone()),
            draft: Draft {
                to: self.to.text().into(),
                cc: self.cc.text().into(),
                bcc: self.bcc.text().into(),
                subject: self.subject.text().into(),
                text: self.text.text(&start, &end, false).into(),
                reply_id: self.reply_id.clone(),
                references: self.references.clone(),
                files: self.files.borrow().clone(),
                original_recipients: self.original_recipients.clone(),
            },
        }
    }

    fn cancel_save(&self) {
        self.generation.set(self.generation.get() + 1);
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }

    pub(super) fn changed(self: &Rc<Self>) {
        self.cancel_save();
        self.edited.set(true);
        self.title.set_subtitle("Editing");
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(Duration::from_secs(1), move || {
            if let Some(editor) = weak.upgrade() {
                editor.timer.take();
                editor.save(false);
            }
        });
        self.timer.replace(Some(timer));
    }

    fn save(self: &Rc<Self>, manual: bool) {
        self.cancel_save();
        self.edited.set(true);
        let generation = self.generation.get();
        let save = self.writer.operation(Some(self.snapshot()));
        self.title.set_subtitle("Saving…");
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = worker(save).await;
            let Some(editor) = weak.upgrade().filter(|e| e.generation.get() == generation) else {
                return;
            };
            match result {
                Ok(()) => {
                    if manual {
                        editor.edited.set(false);
                    }
                    editor.title.set_subtitle(SAVED);
                }
                Err(msg) => {
                    editor.title.set_subtitle("Couldn’t save draft");
                    if let Some(window) = editor.window.upgrade() {
                        if manual && window.visible_dialog().is_none() {
                            a5os_ui::error_dialog("Couldn’t save draft", msg)
                                .present(Some(&window));
                        } else {
                            crate::feedback(&window, msg);
                        }
                    }
                }
            }
        });
    }

    fn confirm_close(self: &Rc<Self>, discard: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.busy.get() || window.visible_dialog().is_some() {
            return;
        }
        let dialog = if discard {
            a5os_ui::confirm_discard(
                "Discard this draft?",
                "The message and its saved attachments will be removed from this device.",
            )
        } else {
            let dialog = adw::AlertDialog::new(
                Some("Keep this draft?"),
                Some(
                    "You can finish it later in Local Drafts. Discard removes the saved copy too.",
                ),
            );
            dialog.add_responses(&[
                ("discard", "Discard"),
                ("cancel", "Cancel"),
                ("save", "Save & Close"),
            ]);
            dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
            dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("save"));
            dialog.set_close_response("cancel");
            dialog
        };
        let editor = self.clone();
        glib::spawn_future_local(async move {
            let response = dialog.choose_future(Some(&window)).await;
            if !matches!(response.as_str(), "save" | "discard") {
                return;
            }
            editor.cancel_save();
            editor.preparing(true);
            let save = response == "save";
            let operation = editor.writer.operation(save.then(|| editor.snapshot()));
            match worker(operation).await {
                Ok(()) => window.destroy(),
                Err(msg) => {
                    editor.preparing(false);
                    editor.title.set_subtitle(if save {
                        "Couldn’t save draft"
                    } else {
                        "Couldn’t discard draft"
                    });
                    a5os_ui::error_dialog("Draft still open", msg).present(Some(&window));
                }
            }
        });
    }

    pub(super) async fn sent(&self, window: &adw::ApplicationWindow) {
        self.cancel_save();
        self.title.set_subtitle("");
        if worker(self.writer.operation(None)).await.is_err() {
            self.spinner.stop();
            window.set_title(Some("Message sent"));
            a5os_ui::error_dialog(
                "Message sent, but the draft remains",
                "Don’t send it again. Check your data folder permissions, then discard the copy in Local Drafts.",
            ).choose_future(Some(window)).await;
        }
    }
}

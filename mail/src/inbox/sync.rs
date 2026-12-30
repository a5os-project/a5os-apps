use super::{Inbox, Page, Request, select_row, update_row, worker};
use adw::prelude::*;
use gtk::glib;
use std::{rc::Rc, time::Instant};

impl Inbox {
    pub(super) fn watch_mail(self: &Rc<Self>, window: &adw::ApplicationWindow) {
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_seconds_local(60, move || {
            let Some(inbox) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            inbox.sync();
            glib::ControlFlow::Continue
        });
        self.sync_timer.replace(Some(timer));
        window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to=inbox)]
            self,
            move |window| {
                if window.is_active() && inbox.last_sync.get().elapsed().as_secs() >= 30 {
                    inbox.sync();
                }
            }
        ));
    }

    pub(super) fn stop_sync(&self) {
        if let Some(request) = self.syncing.take() {
            request.cancel();
        }
    }

    // Keep the list interactive. A foreground read, flag change, move, page
    // turn or account change always cancels this request and ignores its result.
    pub(super) fn sync(self: &Rc<Self>) {
        if self.spinner.is_spinning()
            || self.syncing.borrow().is_some()
            || self
                .window
                .upgrade()
                .is_none_or(|w| w.visible_dialog().is_some())
        {
            return;
        }
        let Some((folder, offset, open)) = self.current.borrow().as_ref().map(|m| {
            (
                m.folder.clone(),
                m.page.offset,
                m.opened.as_ref().map(|(item, _)| item.clone()),
            )
        }) else {
            if self.stack.visible_child_name().as_deref() == Some("mail") {
                self.refresh();
            }
            return;
        };
        let request = Request::default();
        self.syncing.replace(Some(request.clone()));
        self.last_sync.set(Instant::now());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let check = request.clone();
            let result =
                worker(move || Ok((folder.sync(offset, open.as_ref(), &check)?, folder))).await;
            if request.cancelled() {
                return;
            }
            let Some(inbox) = weak.upgrade() else { return };
            inbox.syncing.take();
            match result {
                Ok((page, folder)) => {
                    if inbox.failed.borrow().is_none() {
                        inbox.banner.set_revealed(false);
                    }
                    if inbox
                        .current
                        .borrow()
                        .as_ref()
                        .is_some_and(|m| m.page == page)
                    {
                        return;
                    }
                    let focused = inbox.focused();
                    let pushed_off = page.off_page.as_ref().is_some_and(|open| {
                        inbox
                            .current
                            .borrow()
                            .as_ref()
                            .and_then(|m| m.page.items.get(focused?))
                            .is_some_and(|i| i.uid == open.uid)
                    });
                    inbox.populate(folder, page);
                    inbox.busy(false);
                    if pushed_off {
                        inbox.focus_message();
                    } else if let Some(index) = focused
                        && inbox.focused().is_none()
                        && let Some(row) = inbox.list.row_at_index(index as i32)
                    {
                        row.grab_focus();
                    }
                }
                Err(msg) if inbox.failed.borrow().is_none() => inbox.retry(msg),
                Err(_) => (),
            }
        });
    }

    // Both pages are ordered by descending UID. Reuse matching rows so
    // keyboard focus stays on the same message when new messages arrive.
    pub(super) fn reconcile(&self, before: Option<&Page>, after: &Page, open: Option<u32>) {
        if let Some(before) = before {
            for (index, item) in before.items.iter().enumerate().rev() {
                if !after.items.iter().any(|i| i.uid == item.uid)
                    && let Some(row) = self.list.row_at_index(index as i32)
                {
                    self.list.remove(&row);
                }
            }
        } else {
            self.list.remove_all();
        }
        for (index, item) in after.items.iter().enumerate() {
            let active = Some(item.uid) == open;
            if let Some(old) = before.and_then(|p| p.items.iter().find(|i| i.uid == item.uid))
                && let Some(row) = self.list.row_at_index(index as i32)
            {
                if old == item {
                    select_row(&row, active);
                } else {
                    update_row(&row, item, active);
                }
            } else {
                let row = gtk::ListBoxRow::new();
                update_row(&row, item, active);
                self.list.insert(&row, index as i32);
            }
        }
    }
}

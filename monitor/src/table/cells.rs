use super::*;
use gtk::pango;

pub(super) fn load_icons(table: &Rc<Table>) {
    glib::spawn_future_local(glib::clone!(
        #[weak]
        table,
        async move {
            let Ok(entries) = gio::spawn_blocking(|| {
                let mut entries = HashMap::new();
                for app in gio::AppInfo::all() {
                    let Some(icon) = app.icon().and_then(|i| i.to_string()) else {
                        continue;
                    };
                    if let Some(id) = app.id() {
                        entries
                            .insert(id.trim_end_matches(".desktop").to_lowercase(), icon.clone());
                    }
                    if app.should_show()
                        && let Some(name) = app
                            .executable()
                            .as_deref()
                            .and_then(|p| p.file_name())
                            .and_then(|n| n.to_str())
                    {
                        entries.entry(name.to_lowercase()).or_insert(icon);
                    }
                }
                entries
            })
            .await
            else {
                return;
            };
            table.icons.replace(
                entries
                    .into_iter()
                    .filter_map(|(name, icon)| Some((name, gio::Icon::for_string(&icon).ok()?)))
                    .collect(),
            );
            // The first sample may have arrived while GIO indexed the apps.
            for obj in table.store.iter::<glib::BoxedAnyObject>().flatten() {
                let slot = obj.borrow::<Slot>();
                for (key, render) in &slot.cells {
                    if *key == Name {
                        render(&slot.data);
                    }
                }
            }
        }
    ));
}

// ColumnView binds hundreds of rows for size estimation. Allocate the
// actual controls only in the viewport, and reuse them as it moves.
struct Content {
    widget: gtk::Widget,
    render: Render,
    item: Rc<glib::WeakRef<gtk::ListItem>>,
}

impl Content {
    fn new(key: Column, table: &Rc<Table>, window: &adw::ApplicationWindow) -> Self {
        let item = Rc::new(glib::WeakRef::new());
        let (widget, render) = match key {
            Name => name_cell(&item, table),
            Actions => actions(&item, window, table),
            _ => value_cell(key, table),
        };
        Self {
            widget,
            render,
            item,
        }
    }

    fn bind(&self, key: Column, item: &gtk::ListItem) {
        if let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() {
            let mut slot = obj.borrow_mut::<Slot>();
            (self.render)(&slot.data);
            slot.cells.push((key, self.render.clone()));
        }
    }
}

fn unbind(key: Column, item: &gtk::ListItem) {
    if let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() {
        obj.borrow_mut::<Slot>()
            .cells
            .retain(|(col, _)| *col != key);
    }
}

mod viewport {
    use super::*;
    use gtk::subclass::prelude::*;

    pub(super) struct Resources {
        pub key: Column,
        pub table: std::rc::Weak<Table>,
        pub window: glib::WeakRef<adw::ApplicationWindow>,
        pub pool: RefCell<Vec<Content>>,
    }

    #[derive(Default)]
    pub struct Host {
        pub(super) resources: std::cell::OnceCell<Rc<Resources>>,
        pub(super) item: glib::WeakRef<gtk::ListItem>,
        pub(super) content: RefCell<Option<Content>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Host {
        const NAME: &'static str = "A5MonitorCell";
        type Type = super::CellHost;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Host {
        fn dispose(&self) {
            self.recycle();
        }
    }

    impl WidgetImpl for Host {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if let Some(cell) = self.content.borrow().as_ref() {
                return cell.widget.measure(orientation, for_size);
            }
            // Match the icon button and heat bar heights in the stylesheets.
            let height = match (orientation, self.resources.get().unwrap().key) {
                (Horizontal, _) => 0,
                (_, Actions) => 34,
                (_, Name) => 22,
                _ => 26,
            };
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            // GTK initially maps the entire prefetch range, then only allocates
            // rows inside the viewport. Wait for this point before building.
            if self.content.borrow().is_none() {
                let resources = self.resources.get().unwrap();
                let (Some(item), Some(table), Some(window)) = (
                    self.item.upgrade(),
                    resources.table.upgrade(),
                    resources.window.upgrade(),
                ) else {
                    return;
                };
                let cell = resources
                    .pool
                    .borrow_mut()
                    .pop()
                    .unwrap_or_else(|| Content::new(resources.key, &table, &window));
                cell.item.set(Some(&item));
                cell.bind(resources.key, &item);
                cell.widget.set_parent(&*self.obj());
                self.content.replace(Some(cell));
            }
            if let Some(cell) = self.content.borrow().as_ref() {
                cell.widget.allocate(width, height, baseline, None);
            }
        }

        fn unmap(&self) {
            self.parent_unmap();
            // The stack may still snapshot the outgoing page during a
            // transition. Keep its visible rows intact until that is done.
            if self.content.borrow().is_none() {
                return;
            }
            glib::idle_add_local_once(glib::clone!(
                #[weak(rename_to = host)]
                self.obj(),
                move || {
                    if !host.is_mapped() {
                        host.imp().recycle();
                        host.queue_allocate();
                    }
                }
            ));
        }
    }

    impl Host {
        fn recycle(&self) {
            if let Some(cell) = self.content.take() {
                let resources = self.resources.get().unwrap();
                if let Some(item) = self.item.upgrade() {
                    unbind(resources.key, &item);
                }
                cell.item.set(None);
                cell.widget.unparent();
                resources.pool.borrow_mut().push(cell);
            }
        }
    }
}

glib::wrapper! {
    pub struct CellHost(ObjectSubclass<viewport::Host>)
    @extends gtk::Widget,
    @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

pub(super) fn factory(
    key: Column,
    table: &Rc<Table>,
    window: &adw::ApplicationWindow,
) -> gtk::SignalListItemFactory {
    use gtk::subclass::prelude::*;
    let factory = gtk::SignalListItemFactory::new();
    let resources = Rc::new(viewport::Resources {
        key,
        table: Rc::downgrade(table),
        window: window.downgrade(),
        pool: RefCell::default(),
    });
    factory.connect_setup(move |_, obj| {
        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
        let host: CellHost = glib::Object::new();
        host.imp().resources.get_or_init(|| resources.clone());
        host.imp().item.set(Some(item));
        item.set_child(Some(&host));
        item.connect_item_notify(move |item| {
            if let Some(cell) = host.imp().content.borrow().as_ref() {
                cell.bind(key, item);
            }
        });
    });
    factory.connect_unbind(move |_, obj| {
        unbind(key, obj.downcast_ref::<gtk::ListItem>().unwrap());
    });
    factory
}

fn name_cell(item: &Rc<glib::WeakRef<gtk::ListItem>>, table: &Rc<Table>) -> (gtk::Widget, Render) {
    let line = gtk::Box::new(Horizontal, 6);
    let arrow = gtk::Image::new();
    arrow.set_width_request(16);
    let icon = gtk::Image::builder().pixel_size(22).build();
    let name = gtk::Label::builder()
        .xalign(0.)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();
    line.append(&arrow);
    line.append(&icon);
    line.append(&name);
    let click = gtk::GestureClick::new();
    // A group expands on a single click. Keep the second press from
    // activating the row a second time via ColumnView's double-click.
    click.connect_pressed(glib::clone!(
        #[strong]
        item,
        #[weak]
        table,
        move |gesture, n, _, _| {
            if n == 2
                && let Some(item) = item.upgrade()
                && table
                    .row(item.position())
                    .is_some_and(|row| row.target.is_none())
            {
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        }
    ));
    click.connect_released(glib::clone!(
        #[strong]
        item,
        #[weak]
        table,
        move |_, n, _, _| {
            if n == 1
                && let Some(item) = item.upgrade()
                && let Some(row) = table.row(item.position())
                && row.target.is_none()
                && table.mode.get() != Mode::History
            {
                table.toggle(&row.owner);
            }
        }
    ));
    line.add_controller(click);
    (
        line.upcast(),
        Rc::new(glib::clone!(
            #[weak]
            table,
            move |data: &Item| {
                let row = &data.row;
                arrow.set_icon_name(if data.group {
                    Some(if data.expanded {
                        "pan-down-symbolic"
                    } else {
                        "pan-end-symbolic"
                    })
                } else {
                    None
                });
                arrow.set_margin_start(if data.child { 16 } else { 0 });
                if data.group {
                    name.add_css_class("group");
                } else {
                    name.remove_css_class("group");
                }
                name.set_label(&row.owner.name);
                name.set_tooltip_text(Some(&row.owner.name));
                if data.group && table.mode.get() == Mode::Users {
                    icon.set_icon_name(Some("avatar-default-symbolic"));
                } else if let Some(app) = table.icons.borrow().get(&row.owner.name.to_lowercase()) {
                    icon.set_from_gicon(app);
                } else {
                    icon.set_icon_name(Some(if row.owner.uid == 0 {
                        "preferences-system-symbolic"
                    } else {
                        "application-x-executable-symbolic"
                    }));
                }
            }
        )),
    )
}

fn value_cell(key: Column, table: &Rc<Table>) -> (gtk::Widget, Render) {
    let label = gtk::Label::builder()
        .xalign(if key == Owner { 0. } else { 1. })
        .ellipsize(pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();
    if matches!(key, Owner | Pid) {
        label.add_css_class("process-meta");
        return (
            label.clone().upcast(),
            Rc::new(move |data| {
                label.set_label(if key == Owner {
                    &data.row.user
                } else {
                    &data.row.id
                })
            }),
        );
    }
    let overlay = gtk::Overlay::new();
    let bar = gtk::ProgressBar::builder()
        .accessible_role(gtk::AccessibleRole::Presentation)
        .valign(gtk::Align::Center)
        .build();
    bar.set_css_classes(&[
        "heat",
        match key {
            Cpu => "cpu",
            Memory => "ram",
            Vram => "gpu",
            Read | Write => "disk",
            _ => "network",
        },
    ]);
    overlay.set_child(Some(&bar));
    label.set_margin_end(6);
    overlay.add_overlay(&label);
    (
        overlay.upcast(),
        Rc::new(glib::clone!(
            #[weak]
            table,
            move |data: &Item| {
                let value = key.value(&data.row);
                let peak = table.peaks.get()[key as usize - Cpu as usize];
                bar.set_fraction(if peak > 0. {
                    value.unwrap_or_default() / peak
                } else {
                    0.
                });
                match key {
                    Cpu => label.set_label(&data.row.cpu_text),
                    Memory => label.set_label(&data.row.memory),
                    Vram => label.set_label(
                        &value
                            .map(crate::metrics::bytes)
                            .unwrap_or_else(|| "—".into()),
                    ),
                    _ => {
                        if let Some(v) = value {
                            label.set_label(&format!("{}/s", crate::metrics::bytes(v)));
                        } else {
                            label.set_label("—");
                        }
                    }
                }
            }
        )),
    )
}

fn actions(
    item: &Rc<glib::WeakRef<gtk::ListItem>>,
    window: &adw::ApplicationWindow,
    table: &Rc<Table>,
) -> (gtk::Widget, Render) {
    let line = gtk::Box::new(Horizontal, 0);
    let threads = a5os_ui::button("view-list-bullet-symbolic", "View Threads");
    let end = a5os_ui::button("process-stop-symbolic", "End Process…");
    end.add_css_class("end-process");
    for (button, stop) in [(&threads, false), (&end, true)] {
        button.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[strong]
            item,
            #[weak]
            table,
            move |_| {
                if let Some(item) = item.upgrade()
                    && let Some(row) = table.row(item.position())
                    && let Some(target) = &row.target
                {
                    if !stop {
                        crate::threads::show(&window, target.clone());
                    } else if target.allowed() {
                        confirm(&window, target.clone());
                    }
                }
            }
        ));
        line.append(button);
    }
    (
        line.upcast(),
        Rc::new(move |data| {
            let row = &data.row;
            for (button, visible, action) in [
                (&threads, row.target.is_some(), "View threads for"),
                (
                    &end,
                    row.target.as_ref().is_some_and(Target::allowed),
                    "End",
                ),
            ] {
                button.set_sensitive(visible);
                button.set_can_target(visible);
                button.set_opacity(if visible { 1. } else { 0. });
                if visible && let Some(target) = &row.target {
                    button.update_property(&[Property::Label(&format!(
                        "{action} {}, PID {}",
                        target.owner.name, target.pid
                    ))]);
                }
            }
        }),
    )
}

//! Native transitions follow GTK's animation preference, including on remap.
use gtk::prelude::*;

pub fn crossfade() -> gtk::Stack {
    gtk::Stack::builder()
        .hhomogeneous(false)
        .vhomogeneous(false)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(110)
        .build()
}

/// A stack for pages built on demand. Retain the outgoing page only during
/// the transition so its service subscriptions and workers can go away.
pub fn page_stack() -> gtk::Stack {
    let stack = crossfade();
    stack.connect_transition_running_notify(prune);
    stack
}

fn prune(stack: &gtk::Stack) {
    if stack.is_transition_running() {
        return;
    }
    // New pages are always appended, even when a transition is interrupted.
    while let Some(old) = stack.first_child()
        && Some(&old) != stack.visible_child().as_ref()
    {
        stack.remove(&old);
    }
}

pub fn replace_page(stack: &gtk::Stack, page: &impl IsA<gtk::Widget>, animate: bool) {
    stack.add_child(page);
    let transition = if animate {
        gtk::StackTransitionType::Crossfade
    } else {
        gtk::StackTransitionType::None
    };
    stack.set_transition_type(transition);
    stack.set_visible_child(page);
    // There is no transition notification before mapping or with motion off.
    prune(stack);
}

pub fn revealer(
    child: &impl IsA<gtk::Widget>,
    transition: gtk::RevealerTransitionType,
) -> gtk::Revealer {
    let panel = gtk::Revealer::builder()
        .transition_type(transition)
        .transition_duration(120)
        .child(child)
        .build();
    // A closing revealer can still be mapped when the next key arrives.
    for property in ["can-focus", "can-target"] {
        panel
            .bind_property("reveal-child", &panel, property)
            .sync_create()
            .build();
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib;
    use std::time::Duration;

    #[test]
    #[ignore = "Requires an isolated display and private D-Bus session"]
    fn interrupted_pages_and_reduced_motion_release_old_widgets() {
        gtk::init().unwrap();
        let settings = gtk::Settings::default().unwrap();
        let stack = page_stack();
        let first = gtk::Button::with_label("First");
        stack.add_child(&first);
        let window = gtk::Window::builder().child(&stack).build();
        let panel = revealer(&gtk::Entry::new(), gtk::RevealerTransitionType::SlideDown);
        let context = glib::MainContext::default();
        settings.set_gtk_enable_animations(true);
        window.present();
        context.block_on(glib::timeout_future(Duration::from_millis(100)));
        for enabled in [true, false] {
            settings.set_gtk_enable_animations(enabled);
            panel.set_reveal_child(true);
            assert!(panel.can_focus() && panel.can_target());
            panel.set_reveal_child(false);
            assert!(!panel.can_focus() && !panel.can_target());

            for _ in 0..5 {
                replace_page(&stack, &gtk::Button::new(), true);
            }
            if enabled {
                context.block_on(glib::timeout_future(Duration::from_millis(300)));
            }
            assert!(!stack.is_transition_running());
            assert!(first.parent().is_none());
            assert_eq!(stack.pages().n_items(), 1);
            assert_eq!(stack.visible_child(), stack.first_child());
        }
        window.destroy();
    }
}

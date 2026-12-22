//! The macOS system menu bar.
//!
//! CPUI's `Ui::menu_bar` draws a menu inside the window; it cannot reach the
//! system menu at the top of the screen. winit does install a default main
//! menu on macOS, but its only top-level item has no title, so nothing shows
//! up there. We replace it with a real menu after the event loop starts, in
//! the app's first `update` pass.
//!
//! Menu clicks arrive on the main thread through Objective-C actions. They are
//! queued and wake the CPUI app, which consumes them in `App::update`, where
//! it is safe to open windows.

#[cfg(not(target_os = "macos"))]
use cpui::Waker;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Settings,
    About,
}

#[cfg(target_os = "macos")]
mod platform {
    use std::sync::{Mutex, OnceLock};

    use cpui::Waker;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol};
    use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
    use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::{MainThreadMarker, NSString, ns_string};

    use super::Action;

    static PENDING: Mutex<Vec<Action>> = Mutex::new(Vec::new());
    static WAKER: OnceLock<Waker> = OnceLock::new();

    declare_class!(
        struct MenuTarget;

        // SAFETY: NSObject has no subclassing requirements, the target is only
        // touched on the main thread, and it holds no ivars that need dropping.
        unsafe impl ClassType for MenuTarget {
            type Super = objc2::runtime::NSObject;
            type Mutability = mutability::MainThreadOnly;
            const NAME: &'static str = "ElkMenuTarget";
        }

        impl DeclaredClass for MenuTarget {
            type Ivars = ();
        }

        unsafe impl NSObjectProtocol for MenuTarget {}

        unsafe impl MenuTarget {
            #[method(settings:)]
            fn settings(&self, _sender: Option<&AnyObject>) {
                queue(Action::Settings);
            }

            #[method(about:)]
            fn about(&self, _sender: Option<&AnyObject>) {
                queue(Action::About);
            }
        }
    );

    impl MenuTarget {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = mtm.alloc().set_ivars(());
            // SAFETY: the allocated object is initialized with NSObject's init.
            unsafe { msg_send_id![super(this), init] }
        }
    }

    fn queue(action: Action) {
        if let Ok(mut pending) = PENDING.lock() {
            pending.push(action);
        }
        if let Some(waker) = WAKER.get() {
            waker.wake();
        }
    }

    /// Installs the menu, replacing the one winit put up at launch.
    pub fn install(waker: Waker) {
        let _ = WAKER.set(waker);
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let target = MenuTarget::new(mtm);

        let bar = NSMenu::new(mtm);
        let app_item = NSMenuItem::new(mtm);
        // Unlike winit's blank item, this title is what macOS shows in the bar.
        unsafe { app_item.setTitle(ns_string!("Elk")) };
        bar.addItem(&app_item);

        let app_menu = NSMenu::new(mtm);
        app_menu.addItem(&item(
            mtm,
            "About Elk",
            Some(sel!(about:)),
            None,
            None,
            Some(&target),
        ));
        app_menu.addItem(&item(
            mtm,
            "Settings…",
            Some(sel!(settings:)),
            Some(","),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            Some(&target),
        ));
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        let services_menu = NSMenu::new(mtm);
        let services = item(mtm, "Services", None, None, None, None);
        services.setSubmenu(Some(&services_menu));
        app_menu.addItem(&services);
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        app_menu.addItem(&item(
            mtm,
            "Hide Elk",
            Some(sel!(hide:)),
            Some("h"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        app_menu.addItem(&item(
            mtm,
            "Hide Others",
            Some(sel!(hideOtherApplications:)),
            Some("h"),
            Some(
                NSEventModifierFlags::NSEventModifierFlagCommand
                    | NSEventModifierFlags::NSEventModifierFlagOption,
            ),
            None,
        ));
        app_menu.addItem(&item(
            mtm,
            "Show All",
            Some(sel!(unhideAllApplications:)),
            None,
            None,
            None,
        ));
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        app_menu.addItem(&item(
            mtm,
            "Quit Elk",
            Some(sel!(terminate:)),
            Some("q"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        app_item.setSubmenu(Some(&app_menu));
        // SAFETY: the services menu belongs to this app on the main thread.
        unsafe { app.setServicesMenu(Some(&services_menu)) };

        let edit = NSMenu::new(mtm);
        edit.addItem(&item(
            mtm,
            "Undo",
            Some(sel!(undo:)),
            Some("z"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        edit.addItem(&item(
            mtm,
            "Redo",
            Some(sel!(redo:)),
            Some("z"),
            Some(
                NSEventModifierFlags::NSEventModifierFlagCommand
                    | NSEventModifierFlags::NSEventModifierFlagShift,
            ),
            None,
        ));
        edit.addItem(&NSMenuItem::separatorItem(mtm));
        edit.addItem(&item(
            mtm,
            "Cut",
            Some(sel!(cut:)),
            Some("x"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        edit.addItem(&item(
            mtm,
            "Copy",
            Some(sel!(copy:)),
            Some("c"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        edit.addItem(&item(
            mtm,
            "Paste",
            Some(sel!(paste:)),
            Some("v"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        edit.addItem(&item(
            mtm,
            "Select All",
            Some(sel!(selectAll:)),
            Some("a"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        let edit_item = NSMenuItem::new(mtm);
        unsafe { edit_item.setTitle(ns_string!("Edit")) };
        edit_item.setSubmenu(Some(&edit));
        bar.addItem(&edit_item);

        let window_menu = NSMenu::new(mtm);
        window_menu.addItem(&item(
            mtm,
            "Minimize",
            Some(sel!(performMiniaturize:)),
            Some("m"),
            Some(NSEventModifierFlags::NSEventModifierFlagCommand),
            None,
        ));
        window_menu.addItem(&item(
            mtm,
            "Zoom",
            Some(sel!(performZoom:)),
            None,
            None,
            None,
        ));
        window_menu.addItem(&NSMenuItem::separatorItem(mtm));
        window_menu.addItem(&item(
            mtm,
            "Bring All to Front",
            Some(sel!(arrangeInFront:)),
            None,
            None,
            None,
        ));
        let window_item = NSMenuItem::new(mtm);
        unsafe { window_item.setTitle(ns_string!("Window")) };
        window_item.setSubmenu(Some(&window_menu));
        bar.addItem(&window_item);

        app.setMainMenu(Some(&bar));
        // NSMenuItem does not retain its target. Keep it alive for the app's life.
        std::mem::forget(target);
        tracing::info!("macOS system menu installed");
    }

    fn item(
        mtm: MainThreadMarker,
        title: &str,
        action: Option<objc2::runtime::Sel>,
        key: Option<&str>,
        modifiers: Option<NSEventModifierFlags>,
        target: Option<&MenuTarget>,
    ) -> Retained<NSMenuItem> {
        let title = NSString::from_str(title);
        let key = NSString::from_str(key.unwrap_or(""));
        // SAFETY: both strings are live for the duration of the call.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &title, action, &key)
        };
        if let Some(modifiers) = modifiers {
            item.setKeyEquivalentModifierMask(modifiers);
        }
        if let Some(target) = target {
            // SAFETY: `target` stays alive as the menu's retained owner.
            unsafe { item.setTarget(Some(target.as_ref())) };
        }
        item
    }

    pub fn take_pending() -> Vec<Action> {
        PENDING
            .lock()
            .map_or_else(|_| Vec::new(), |mut pending| std::mem::take(&mut *pending))
    }
}

#[cfg(target_os = "macos")]
pub use platform::*;

#[cfg(not(target_os = "macos"))]
pub fn install(_waker: Waker) {}

#[cfg(not(target_os = "macos"))]
pub fn take_pending() -> Vec<Action> {
    Vec::new()
}

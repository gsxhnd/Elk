//! Native, behind-window blur underneath the sidebar's separately drawn tint.
//! AppKit exposes materials and their on/off state; it owns the blur radius.

use cpui::{Rect, Ui};
use elk_core::config::GlassMaterial;

#[cfg(target_os = "macos")]
mod platform {
    use super::{GlassMaterial, Rect, Ui};
    use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;

    /// Matches CoreGraphics' 64-bit CGRect.
    #[repr(C)]
    #[derive(Clone, Copy, PartialEq)]
    struct CGRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    // SAFETY: identical layout and encoding to CoreGraphics' CGRect.
    unsafe impl Encode for CGRect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]),
                Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]),
            ],
        );
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Effect {
        frame: CGRect,
        alpha: f64,
        radius: f64,
        material: GlassMaterial,
    }

    pub struct FrostedGlass {
        view: Option<Retained<AnyObject>>,
        applied: Option<Effect>,
    }

    impl FrostedGlass {
        pub fn new() -> Self {
            Self {
                view: None,
                applied: None,
            }
        }

        /// Follows the visible portion of the sidebar while it animates or resizes.
        pub fn apply(
            &mut self,
            ui: &Ui<'_>,
            backdrop: Option<(Rect, f32)>,
            material: GlassMaterial,
        ) {
            let Some((bounds, alpha)) = backdrop.filter(|_| material != GlassMaterial::Off) else {
                if self.applied.take().is_some()
                    && let Some(view) = &self.view
                {
                    // SAFETY: the retained AppKit view is manipulated on the main thread.
                    unsafe {
                        let _: () = msg_send![&**view, setHidden: true];
                    }
                }
                return;
            };
            let Ok(handle) = ui.window_handle() else {
                return;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return;
            };
            // SAFETY: CPUI's AppKit handle refers to the live NSView on this UI thread.
            // The retained backdrop is a sibling, below CPUI's view, so it does not
            // receive the sidebar's pointer events.
            unsafe {
                let root: *mut AnyObject = handle.ns_view.as_ptr().cast();
                let parent: *mut AnyObject = msg_send![root, superview];
                if parent.is_null() {
                    return;
                }
                let root_frame: CGRect = msg_send![root, frame];
                let flipped: bool = msg_send![parent, isFlipped];
                let zoom = ui.zoom();
                let y = if flipped {
                    root_frame.y + f64::from(bounds.y * zoom)
                } else {
                    root_frame.y + root_frame.h - f64::from(bounds.bottom() * zoom)
                };
                let effect = Effect {
                    frame: CGRect {
                        x: root_frame.x + f64::from(bounds.x * zoom),
                        y,
                        w: f64::from(bounds.w * zoom),
                        h: f64::from(bounds.h * zoom),
                    },
                    alpha: f64::from(alpha),
                    radius: f64::from(ui.theme().radius_lg * zoom),
                    material,
                };
                if self.view.is_none() {
                    let alloc: *mut AnyObject = msg_send![objc2::class!(NSVisualEffectView), alloc];
                    let view: *mut AnyObject = msg_send![alloc, initWithFrame: effect.frame];
                    self.view = Retained::from_raw(view);
                    let Some(view) = &self.view else { return };
                    let view = &**view;
                    let _: () = msg_send![view, setBlendingMode: 0isize]; // BehindWindow
                    let _: () = msg_send![view, setState: 1isize]; // Active
                    let _: () = msg_send![view, setWantsLayer: true];
                    let layer: *mut AnyObject = msg_send![view, layer];
                    let _: () = msg_send![layer, setMasksToBounds: true];
                    // Every corner, matching the pane the backdrop sits under.
                    let _: () = msg_send![layer, setMaskedCorners: 0b1111usize];
                }
                let Some(view) = &self.view else { return };
                let view = &**view;
                let mounted: *mut AnyObject = msg_send![view, superview];
                if mounted != parent {
                    let _: () =
                        msg_send![parent, addSubview: view, positioned: -1isize, relativeTo: root];
                    self.applied = None;
                }
                let previous = self.applied;
                if previous.is_none_or(|old| old.material != effect.material) {
                    let native = match material {
                        GlassMaterial::Sidebar => 7isize, // NSVisualEffectMaterialSidebar
                        GlassMaterial::UnderWindowBackground => 21isize, // UnderWindowBackground
                        GlassMaterial::Off => {
                            unreachable!("hidden backdrops do not select a material")
                        }
                    };
                    let _: () = msg_send![view, setMaterial: native];
                }
                if previous.is_none_or(|old| old.frame != effect.frame) {
                    let _: () = msg_send![view, setFrame: effect.frame];
                }
                if previous.is_none_or(|old| old.radius != effect.radius) {
                    let layer: *mut AnyObject = msg_send![view, layer];
                    let _: () = msg_send![layer, setCornerRadius: effect.radius];
                }
                if previous.is_none_or(|old| old.alpha != effect.alpha) {
                    let _: () = msg_send![view, setAlphaValue: effect.alpha];
                }
                if previous.is_none() {
                    let _: () = msg_send![view, setHidden: false];
                }
                self.applied = Some(effect);
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{GlassMaterial, Rect, Ui};

    pub struct FrostedGlass;

    impl FrostedGlass {
        pub fn new() -> Self {
            Self
        }

        pub fn apply(
            &mut self,
            _ui: &Ui<'_>,
            _backdrop: Option<(Rect, f32)>,
            _material: GlassMaterial,
        ) {
        }
    }
}

pub use platform::FrostedGlass;

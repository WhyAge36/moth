//! macOS window tweaks.
//!
//! Moth keeps a real titled window so macOS draws the rounded corners (with the
//! system's radius), the shadow and resizing. The title bar is made transparent
//! and hidden through iced's window settings; this hides the traffic lights.

use objc2_app_kit::{NSView, NSWindowButton};
use raw_window_handle::RawWindowHandle;

/// Returns how many buttons were hidden (3 when it worked).
pub fn hide_traffic_lights(window: &dyn iced::window::Window) -> usize {
    let Ok(handle) = window.window_handle() else {
        return 0;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return 0;
    };
    // SAFETY: winit hands out a valid NSView for the lifetime of the window,
    // and iced runs this callback on the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let Some(window) = view.window() else {
        return 0;
    };
    let mut hidden = 0;
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = window.standardWindowButton(kind) {
            button.setHidden(true);
            hidden += 1;
        }
    }
    hidden
}

//! Windows without a title bar.
//!
//! On macOS the window stays a real titled window, so the system draws the
//! rounded corners (with the system's radius), the shadow and resizing; the
//! title bar is transparent with the content drawn under it, and the
//! window buttons are hidden with [`hide_window_buttons`] once it opens.
//! Elsewhere the window has no decorations and the window manager draws
//! the frame. Either way the app drags the window itself (see
//! [`iced::window::drag`]), usually from its top row.

use iced::{Size, window};

/// Settings for a window of `size` (at least `min_size`). `app_id` is the
/// desktop entry's name on Linux, so the dock shows the app's icon.
pub fn settings(app_id: &str, size: Size, min_size: Size) -> window::Settings {
    let settings = window::Settings {
        size,
        min_size: Some(min_size),
        ..window::Settings::default()
    };
    #[cfg(target_os = "macos")]
    let settings = {
        let _ = app_id;
        window::Settings {
            platform_specific: window::settings::PlatformSpecific {
                title_hidden: true,
                titlebar_transparent: true,
                fullsize_content_view: true,
            },
            ..settings
        }
    };
    #[cfg(not(target_os = "macos"))]
    let settings = window::Settings {
        decorations: false,
        ..settings
    };
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd"))]
    let settings = window::Settings {
        platform_specific: window::settings::PlatformSpecific {
            application_id: app_id.into(),
            ..Default::default()
        },
        ..settings
    };
    settings
}

/// Hides the close, minimise and zoom buttons of a just opened window. The
/// task gives how many were hidden: 3 when it worked.
#[cfg(target_os = "macos")]
pub fn hide_window_buttons(id: window::Id) -> iced::Task<usize> {
    window::run(id, crate::macos::hide_traffic_lights)
}

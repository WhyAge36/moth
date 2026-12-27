//! The look every Moth app shares: near-black, quiet greys, one accent, and
//! windows without a title bar.
//!
//! - [`style`]: the palette, fonts and widget styles.
//! - [`window`]: window settings with no title bar, and on macOS hiding the
//!   window buttons once a window opens.
//! - [`widget`]: small pieces built on the style: hover hints, faded and
//!   clipped lines, tinted icons.
//! - [`toast`]: the floating confirmation pill.

#[cfg(target_os = "macos")]
mod macos;
pub mod style;
pub mod toast;
pub mod widget;
pub mod window;

/// Height of an app's top row: a title on the left, actions on the right.
/// It doubles as the area the window is dragged by.
pub const TOP_BAR: f32 = 32.0;

//! Moth's visual identity: near-black, quiet greys, one accent.

use iced::font::Weight;
use iced::widget::{button, container, rule, text_editor, text_input};
use iced::{Background, Border, Color, Font, Theme, color};

pub const WINDOW: Color = color!(0x0c0c0c);
pub const PANE: Color = color!(0x181818);
pub const HOVER: Color = color!(0x1f1f1f);
pub const SELECTED: Color = color!(0x262626);
pub const TEXT: Color = color!(0xededed);
pub const MUTED: Color = color!(0x8a8a8a);
pub const FAINT: Color = color!(0x4a4a4a);
pub const ACCENT: Color = color!(0x3ec6ff);
pub const ERROR: Color = color!(0xff6b6b);

pub const RADIUS: f32 = 12.0;
/// Background of the cards for further mail from the same sender.
pub const CARD: Color = color!(0x202020);

// SF Pro on macOS: Text for small sizes, Display for titles (20pt and up).
// Elsewhere the system default sans-serif.
#[cfg(target_os = "macos")]
pub const BODY: Font = Font::with_name("SF Pro Text");
#[cfg(target_os = "macos")]
const DISPLAY: Font = Font::with_name("SF Pro Display");
#[cfg(not(target_os = "macos"))]
pub const BODY: Font = Font::DEFAULT;
#[cfg(not(target_os = "macos"))]
const DISPLAY: Font = Font::DEFAULT;

pub const fn text(weight: Weight) -> Font {
    Font { weight, ..BODY }
}

pub const fn display(weight: Weight) -> Font {
    Font { weight, ..DISPLAY }
}

pub fn window(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(WINDOW.into()),
        text_color: Some(TEXT),
        ..container::Style::default()
    }
}

pub fn pane(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(PANE.into()),
        border: Border::default().rounded(RADIUS),
        ..container::Style::default()
    }
}

/// A borderless button that only shows a background on hover.
pub fn ghost(_theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: match status {
            button::Status::Hovered | button::Status::Pressed => Some(HOVER.into()),
            _ => None,
        },
        text_color: TEXT,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

/// A clickable attachment in the reader.
pub fn chip(_theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: Some(
            match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Color::from_rgb8(0x30, 0x30, 0x30)
                }
                _ => SELECTED,
            }
            .into(),
        ),
        text_color: TEXT,
        border: Border::default().rounded(10),
        ..button::Style::default()
    }
}

/// A row in the mail list.
pub fn list_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| button::Style {
        background: if selected {
            Some(SELECTED.into())
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => Some(HOVER.into()),
                _ => None,
            }
        },
        text_color: TEXT,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

pub fn card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(CARD.into()),
        border: Border::default().rounded(10),
        ..container::Style::default()
    }
}

pub fn search(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(WINDOW),
        border: Border {
            color: if matches!(status, text_input::Status::Focused { .. }) {
                FAINT
            } else {
                SELECTED
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        icon: MUTED,
        placeholder: FAINT,
        value: TEXT,
        selection: Color { a: 0.35, ..ACCENT },
    }
}

/// The one filled button: the accent colour, for Send.
pub fn primary(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Color { a: 0.85, ..ACCENT },
        button::Status::Disabled => Color { a: 0.4, ..ACCENT },
        button::Status::Active => ACCENT,
    };
    button::Style {
        background: Some(background.into()),
        text_color: WINDOW,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

/// A text field without its own box: the compose fields sit on the pane,
/// separated by thin lines.
pub fn bare_input(_theme: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: MUTED,
        placeholder: FAINT,
        value: TEXT,
        selection: Color { a: 0.35, ..ACCENT },
    }
}

pub fn bare_editor(_theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: FAINT,
        value: TEXT,
        selection: Color { a: 0.35, ..ACCENT },
    }
}

pub fn divider(_theme: &Theme) -> rule::Style {
    rule::Style {
        color: SELECTED,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

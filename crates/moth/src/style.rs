//! Moth's visual identity: near-black, quiet greys, one accent.

use iced::widget::{button, container, scrollable, text_input};
use iced::{Background, Border, Color, Theme, color};

pub const WINDOW: Color = color!(0x0c0c0c);
pub const PANE: Color = color!(0x181818);
pub const HOVER: Color = color!(0x1f1f1f);
pub const SELECTED: Color = color!(0x262626);
pub const TEXT: Color = color!(0xededed);
pub const MUTED: Color = color!(0x8a8a8a);
pub const FAINT: Color = color!(0x4a4a4a);
pub const ACCENT: Color = color!(0x3ec6ff);

pub const RADIUS: f32 = 12.0;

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

/// Thin scrollbar that is nearly invisible until used.
pub fn scroll(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    let active = !matches!(status, scrollable::Status::Active { .. });
    for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
        rail.background = None;
        rail.border = Border::default();
        rail.scroller.background = Background::Color(if active { FAINT } else { SELECTED });
        rail.scroller.border = Border::default().rounded(4);
    }
    style
}

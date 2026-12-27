//! The visual identity: near-black, quiet greys, one accent.

use iced::font::Weight;
use iced::widget::{button, container, rule, text_editor, text_input};
use iced::{Background, Border, Color, Font, Theme, color};

pub const RADIUS: f32 = 12.0;

/// The colours. The defaults are the apps' own near-black look; a theme
/// replaces any of them (see [`Palette::from_colours`]), and the shades in
/// between (hover, selection, cards) are mixed from the surface and text
/// colours so they fit whatever palette is chosen.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub window: Color,
    pub pane: Color,
    pub hover: Color,
    pub selected: Color,
    pub raised: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub error: Color,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            window: color!(0x0c0c0c),
            pane: color!(0x181818),
            hover: color!(0x1f1f1f),
            selected: color!(0x262626),
            raised: color!(0x303030),
            text: color!(0xededed),
            muted: color!(0x8a8a8a),
            faint: color!(0x4a4a4a),
            accent: color!(0x3ec6ff),
            error: color!(0xff6b6b),
        }
    }
}

/// A theme as set by the user: each colour as RGB, `None` to keep the
/// default.
#[derive(Debug, Clone, Copy, Default)]
pub struct Colours {
    /// Behind everything: sidebars and around the panels.
    pub background: Option<[u8; 3]>,
    /// The panels content is shown on.
    pub surface: Option<[u8; 3]>,
    pub text: Option<[u8; 3]>,
    /// Secondary text and icons.
    pub muted: Option<[u8; 3]>,
    /// The quietest text: dates, hints.
    pub faint: Option<[u8; 3]>,
    pub accent: Option<[u8; 3]>,
    pub error: Option<[u8; 3]>,
}

impl Palette {
    pub fn from_colours(colours: &Colours) -> Self {
        let default = Self::default();
        let colour = |value: Option<[u8; 3]>| value.map(|[r, g, b]| Color::from_rgb8(r, g, b));
        let window = colour(colours.background).unwrap_or(default.window);
        let pane = colour(colours.surface).unwrap_or(default.pane);
        let text = colour(colours.text).unwrap_or(default.text);
        // Keep the hand-tuned greys unless the base colours change.
        let themed =
            colours.background.is_some() || colours.surface.is_some() || colours.text.is_some();
        let shade = |amount, fallback| {
            if themed {
                mix(pane, text, amount)
            } else {
                fallback
            }
        };
        Self {
            window,
            pane,
            hover: shade(0.04, default.hover),
            selected: shade(0.075, default.selected),
            raised: shade(0.12, default.raised),
            text,
            muted: colour(colours.muted).unwrap_or_else(|| shade(0.5, default.muted)),
            faint: colour(colours.faint).unwrap_or_else(|| shade(0.2, default.faint)),
            accent: colour(colours.accent).unwrap_or(default.accent),
            error: colour(colours.error).unwrap_or(default.error),
        }
    }
}

/// `amount` of the way from `a` to `b`.
pub fn mix(a: Color, b: Color, amount: f32) -> Color {
    let t = amount.clamp(0.0, 1.0);
    Color::from_rgb(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}

static PALETTE: std::sync::OnceLock<Palette> = std::sync::OnceLock::new();

/// Sets the colours; done once at startup, before anything is drawn.
pub fn init(palette: Palette) {
    let _ = PALETTE.set(palette);
}

/// The colours in use.
pub fn palette() -> &'static Palette {
    PALETTE.get_or_init(Palette::default)
}

pub fn text_color() -> Color {
    palette().text
}
pub fn muted() -> Color {
    palette().muted
}
pub fn faint() -> Color {
    palette().faint
}
pub fn accent() -> Color {
    palette().accent
}
pub fn error() -> Color {
    palette().error
}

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
        background: Some(palette().window.into()),
        text_color: Some(palette().text),
        ..container::Style::default()
    }
}

pub fn pane(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(palette().pane.into()),
        border: Border::default().rounded(RADIUS),
        ..container::Style::default()
    }
}

/// A sheet that floats a little above the window: a soft shadow below it.
/// `lift` from 0 (flat) to 1 (the item in focus).
pub fn sheet(lift: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette().pane.into()),
        border: Border::default().rounded(RADIUS),
        // All around and soft, and at most 14 points wide, so a margin of
        // that much keeps it from being cut off.
        shadow: iced::Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.22 + 0.12 * lift),
            offset: iced::Vector::new(0.0, lift),
            blur_radius: 7.0 + 5.0 * lift,
        },
        ..container::Style::default()
    }
}

/// A borderless button that only shows a background on hover.
pub fn ghost(_theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: match status {
            button::Status::Hovered | button::Status::Pressed => Some(palette().hover.into()),
            _ => None,
        },
        text_color: palette().text,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

/// A small clickable item on a card, such as an attachment.
pub fn chip(_theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: Some(
            match status {
                button::Status::Hovered | button::Status::Pressed => palette().raised,
                _ => palette().selected,
            }
            .into(),
        ),
        text_color: palette().text,
        border: Border::default().rounded(10),
        ..button::Style::default()
    }
}

/// A row in a list.
pub fn list_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| button::Style {
        background: if selected {
            Some(palette().selected.into())
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => Some(palette().hover.into()),
                _ => None,
            }
        },
        text_color: palette().text,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

pub fn card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(palette().selected.into()),
        border: Border::default().rounded(10),
        ..container::Style::default()
    }
}

pub fn search(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(palette().window),
        border: Border {
            color: if matches!(status, text_input::Status::Focused { .. }) {
                Color {
                    a: 0.6,
                    ..palette().accent
                }
            } else {
                palette().selected
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        icon: palette().muted,
        placeholder: palette().muted,
        value: palette().text,
        selection: Color {
            a: 0.35,
            ..palette().accent
        },
    }
}

/// The one filled button: the accent colour, for the main action.
pub fn primary(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Color {
            a: 0.85,
            ..palette().accent
        },
        button::Status::Disabled => Color {
            a: 0.4,
            ..palette().accent
        },
        button::Status::Active => palette().accent,
    };
    button::Style {
        background: Some(background.into()),
        text_color: palette().window,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

/// A text field without its own box, for fields that sit on a pane
/// separated by thin lines.
pub fn bare_input(_theme: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: palette().muted,
        placeholder: palette().muted,
        value: palette().text,
        selection: Color {
            a: 0.35,
            ..palette().accent
        },
    }
}

pub fn bare_editor(_theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: palette().muted,
        value: palette().text,
        selection: Color {
            a: 0.35,
            ..palette().accent
        },
    }
}

pub fn divider(_theme: &Theme) -> rule::Style {
    rule::Style {
        color: palette().selected,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

//! Small pieces built on the style.

use std::time::Duration;

use iced::font::Weight;
use iced::widget::svg::{self, Handle, Svg};
use iced::widget::{Text, container, row, space, text, tooltip};
use iced::{Alignment, Color, Element, Length, Theme};

use crate::style;

/// How long the pointer rests on a control before its hint shows.
pub const HINT_DELAY: Duration = Duration::from_millis(800);

/// A small hint on a long hover: what the control does and its key, e.g.
/// "Reply  r". Same pill as the toast, so it belongs to the app.
pub fn hint<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    label: &'static str,
    key: Option<&'static str>,
    position: tooltip::Position,
) -> Element<'a, M> {
    let mut pill = row![text(label).size(12).color(style::text_color())]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some(key) = key {
        pill = pill.push(
            container(
                text(key)
                    .size(11)
                    .font(style::text(Weight::Semibold))
                    .color(style::muted()),
            )
            .padding([1, 5])
            .style(|_theme: &Theme| container::Style {
                border: iced::Border {
                    color: style::palette().selected,
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..container::Style::default()
            }),
        );
    }
    tooltip(
        content,
        container(pill)
            .padding([5, 10])
            .style(|_theme: &Theme| container::Style {
                background: Some(style::palette().raised.into()),
                border: iced::Border::default().rounded(8),
                shadow: iced::Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.3),
                    offset: iced::Vector::new(0.0, 2.0),
                    blur_radius: 8.0,
                },
                ..container::Style::default()
            }),
        position,
    )
    .gap(6)
    .delay(HINT_DELAY)
    .snap_within_viewport(true)
    .into()
}

/// How wide the fade at the end of a [`faded`] line is.
pub const FADE: f32 = 24.0;

/// A single line of text that takes the remaining width and, when too
/// long, fades out into `background` over its last [`FADE`] points.
pub fn faded<'a, M: 'a>(content: Text<'a>, background: Color) -> Element<'a, M> {
    let clear = Color {
        a: 0.0,
        ..background
    };
    let fade = container(space())
        .width(FADE)
        .height(Length::Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(iced::Background::Gradient(iced::Gradient::Linear(
                iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2))
                    .add_stop(0.0, clear)
                    .add_stop(1.0, background),
            ))),
            ..container::Style::default()
        });
    iced::widget::stack![
        container(content.wrapping(text::Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        container(fade)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End),
    ]
    .into()
}

/// A single line of text that takes the remaining width and is cut off at its
/// edge instead of wrapping.
pub fn one_line<'a, M: 'a>(content: Text<'a>) -> Element<'a, M> {
    container(content.wrapping(text::Wrapping::None))
        .width(Length::Fill)
        .clip(true)
        .into()
}

/// A stroke icon from SVG `bytes` (usually `include_bytes!`), `size` points
/// square, drawn in `color`.
pub fn icon(bytes: &'static [u8], size: f32, color: Color) -> Svg<'static> {
    Svg::new(Handle::from_memory(bytes))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_theme, _status| svg::Style { color: Some(color) })
}

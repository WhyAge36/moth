//! A confirmation such as "Moved to bin" that floats up, stays a moment and
//! fades away.

use std::time::Duration;

use iced::font::Weight;
use iced::widget::{container, rich_text, row, span, text};
use iced::{Alignment, Color, Element, Length, Theme};

use crate::style;

/// How long a toast stays, fade included; longer when it offers an action
/// (undo), so there is time to take it.
pub const TIME: Duration = Duration::from_millis(2600);
pub const HINT_TIME: Duration = Duration::from_millis(4000);

/// A confirmation, with an optional quiet hint such as "z to undo".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toast {
    pub text: &'static str,
    pub hint: Option<&'static str>,
}

impl Toast {
    pub fn plain(text: &'static str) -> Self {
        Self { text, hint: None }
    }

    /// `hint` starts with the key, which is drawn in the text colour: "z to
    /// undo".
    pub fn with_hint(text: &'static str, hint: &'static str) -> Self {
        Self {
            text,
            hint: Some(hint),
        }
    }

    pub fn duration(&self) -> Duration {
        if self.hint.is_some() { HINT_TIME } else { TIME }
    }

    /// The toast `elapsed` after it was shown, fading in and out, centred at
    /// the bottom of the space it is given (usually stacked over a pane).
    /// The app redraws while it shows and drops it after [`Self::duration`].
    pub fn view<'a, M: 'a>(&self, elapsed: Duration) -> Element<'a, M> {
        let t = elapsed.as_secs_f32();
        let total = self.duration().as_secs_f32();
        // Ease in over 0.18 s, hold, ease out over the last 0.45 s.
        let alpha = (t / 0.18).min(1.0).min(((total - t) / 0.45).max(0.0));
        let alpha = alpha * alpha * (3.0 - 2.0 * alpha);
        let fade = move |c: Color| Color {
            a: c.a * alpha,
            ..c
        };
        let mut pill = row![
            text(self.text)
                .size(13)
                .font(style::text(Weight::Semibold))
                .color(fade(style::text_color()))
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if let Some(hint) = self.hint {
            // "z to undo": the key in the text colour, the rest quiet.
            let (key, rest) = hint.split_once(' ').unwrap_or((hint, ""));
            let hint: Vec<text::Span<'_, ()>> = vec![
                span(key)
                    .font(style::text(Weight::Semibold))
                    .color(fade(style::text_color())),
                span(format!(" {rest}")).color(fade(style::muted())),
            ];
            pill = pill.push(rich_text(hint).size(12));
        }
        let pill = container(pill)
            .padding([9, 16])
            .style(move |_theme: &Theme| container::Style {
                background: Some(fade(style::palette().raised).into()),
                border: iced::Border::default().rounded(18),
                shadow: iced::Shadow {
                    color: fade(Color::from_rgba(0.0, 0.0, 0.0, 0.35)),
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
                ..container::Style::default()
            });
        // Rises a few points as it appears.
        let lift = 22.0 + 6.0 * alpha;
        container(pill)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(iced::Padding::new(0.0).bottom(lift))
            .into()
    }
}

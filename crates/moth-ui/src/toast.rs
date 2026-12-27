//! A confirmation such as "Moved to bin" that floats up, stays a moment and
//! fades away.

use std::borrow::Cow;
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub text: Cow<'static, str>,
    pub hint: Option<Cow<'static, str>>,
}

impl Toast {
    pub fn plain(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            text: text.into(),
            hint: None,
        }
    }

    /// `hint` starts with the key, which is drawn in the text colour: "z to
    /// undo".
    pub fn with_hint(
        text: impl Into<Cow<'static, str>>,
        hint: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            text: text.into(),
            hint: Some(hint.into()),
        }
    }

    pub fn duration(&self) -> Duration {
        if self.hint.is_some() { HINT_TIME } else { TIME }
    }

    /// The toast `elapsed` after it was shown, fading in and out, centred at
    /// the bottom of the space it is given (usually stacked over a pane).
    /// The app redraws while it shows and drops it after [`Self::duration`].
    pub fn view<'a, M: 'a>(&self, elapsed: Duration) -> Element<'a, M> {
        let alpha = self.alpha(elapsed);
        // Rises a few points as it appears.
        place(self.pill(alpha), 22.0 + 6.0 * alpha)
    }

    /// How shown the toast is `elapsed` after it appeared, 0 to 1: it eases
    /// in over 0.18 s, holds, and eases out over its last 0.45 s.
    pub fn alpha(&self, elapsed: Duration) -> f32 {
        let t = elapsed.as_secs_f32();
        let total = self.duration().as_secs_f32();
        let alpha = (t / 0.18).min(1.0).min(((total - t) / 0.45).max(0.0));
        alpha * alpha * (3.0 - 2.0 * alpha)
    }

    /// Just the pill, at `alpha`, for an app that places it itself. A pill
    /// held at 1 suits what waits on the app: progress, or a question
    /// waiting for a key.
    pub fn pill<'a, M: 'a>(&self, alpha: f32) -> Element<'a, M> {
        pill(&self.text, self.hint.as_deref(), alpha)
    }
}

/// Centred at the bottom, `lift` points up.
fn place<'a, M: 'a>(pill: Element<'a, M>, lift: f32) -> Element<'a, M> {
    container(pill)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(iced::Padding::new(0.0).bottom(lift))
        .into()
}

/// The pill at `alpha` (0 hidden, 1 shown).
fn pill<'a, M: 'a>(text_: &str, hint: Option<&str>, alpha: f32) -> Element<'a, M> {
    let fade = move |c: Color| Color {
        a: c.a * alpha,
        ..c
    };
    let mut pill = row![
        text(text_.to_owned())
            .size(13)
            .font(style::text(Weight::Semibold))
            .color(fade(style::text_color()))
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if let Some(hint) = hint {
        // "z to undo": the key in the text colour, the rest quiet.
        let (key, rest) = hint.split_once(' ').unwrap_or((hint, ""));
        let hint: Vec<text::Span<'a, ()>> = vec![
            span(key.to_owned())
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
    pill.into()
}

//! Long lists that stay fast: only the rows in view (and a few around them)
//! are built; the rest is empty space of the right height.
//!
//! Every row has the same height. The app keeps a [`Scroll`] for each list,
//! feeds it the scrollable's viewport from `on_scroll`, and builds the list
//! with [`rows`].

use std::ops::Range;

use iced::widget::{Column, container, scrollable, space};
use iced::{Element, Length};

/// Rows built beyond each edge of the view, so a quick scroll does not show
/// empty space before the next frame.
const OVERSCAN: usize = 8;

/// Height assumed before the list has been laid out once.
const UNKNOWN_HEIGHT: f32 = 2000.0;

/// Where a list is scrolled to and how tall its view is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scroll {
    pub offset: f32,
    pub height: Option<f32>,
}

impl Scroll {
    pub fn update(&mut self, viewport: &scrollable::Viewport) {
        self.offset = viewport.absolute_offset().y;
        self.height = Some(viewport.bounds().height);
    }

    /// The rows to build for a list of `count` rows, `row` points each.
    pub fn visible(&self, count: usize, row: f32) -> Range<usize> {
        let height = self.height.unwrap_or(UNKNOWN_HEIGHT);
        let first = (self.offset / row).floor().max(0.0) as usize;
        let last = ((self.offset + height) / row).ceil() as usize;
        first.saturating_sub(OVERSCAN).min(count)..(last + OVERSCAN).min(count)
    }

    /// The offset that shows row `index` while moving as little as possible.
    pub fn offset_showing(&self, index: usize, row: f32) -> f32 {
        let top = index as f32 * row;
        let bottom = top + row;
        if top < self.offset {
            top
        } else if let Some(height) = self.height
            && bottom > self.offset + height
        {
            (bottom - height).max(0.0)
        } else {
            self.offset
        }
    }
}

/// A column of `count` rows, `row` points each, building only those in
/// `scroll`'s view with `view`. Put it in a scrollable whose `on_scroll`
/// updates `scroll`.
pub fn rows<'a, M: 'a>(
    count: usize,
    row: f32,
    scroll: &Scroll,
    view: impl Fn(usize) -> Element<'a, M>,
) -> Column<'a, M> {
    let shown = scroll.visible(count, row);
    let above = shown.start as f32 * row;
    let below = (count - shown.end) as f32 * row;
    let mut column = Column::new().width(Length::Fill);
    if above > 0.0 {
        column = column.push(space().height(above));
    }
    for i in shown {
        column = column.push(container(view(i)).height(row).width(Length::Fill));
    }
    if below > 0.0 {
        column = column.push(space().height(below));
    }
    column
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_only_what_is_in_view() {
        let scroll = Scroll {
            offset: 1000.0,
            height: Some(500.0),
        };
        // Rows 50..75 are in view at 20 points each.
        assert_eq!(scroll.visible(10_000, 20.0), 42..83);
        assert_eq!(scroll.visible(60, 20.0), 42..60);
        assert_eq!(Scroll::default().visible(3, 20.0), 0..3);
    }

    #[test]
    fn scrolls_just_enough() {
        let scroll = Scroll {
            offset: 100.0,
            height: Some(200.0),
        };
        assert_eq!(scroll.offset_showing(2, 20.0), 40.0);
        assert_eq!(scroll.offset_showing(8, 20.0), 100.0);
        assert_eq!(scroll.offset_showing(20, 20.0), 220.0);
    }
}

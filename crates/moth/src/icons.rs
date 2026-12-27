//! Moth's icons: SF Symbols on macOS, its own stroke SVGs (embedded at
//! compile time, tinted at runtime) elsewhere.

use iced::Color;
use iced::Element;

#[derive(Debug, Clone, Copy)]
pub enum Icon {
    Inbox,
    Sent,
    Flag,
    Trash,
    Compose,
    Reply,
    ReplyAll,
    Forward,
    All,
    Attach,
    Close,
    Draft,
    Moth,
}

impl Icon {
    fn bytes(self) -> &'static [u8] {
        match self {
            Icon::Inbox => include_bytes!("icons/inbox.svg"),
            Icon::Sent => include_bytes!("icons/sent.svg"),
            Icon::Flag => include_bytes!("icons/flag.svg"),
            Icon::Trash => include_bytes!("icons/trash.svg"),
            Icon::Compose => include_bytes!("icons/compose.svg"),
            Icon::Reply => include_bytes!("icons/reply.svg"),
            Icon::ReplyAll => include_bytes!("icons/reply-all.svg"),
            Icon::Forward => include_bytes!("icons/forward.svg"),
            Icon::All => include_bytes!("icons/all.svg"),
            Icon::Attach => include_bytes!("icons/attach.svg"),
            Icon::Close => include_bytes!("icons/close.svg"),
            Icon::Draft => include_bytes!("icons/draft.svg"),
            Icon::Moth => include_bytes!("icons/moth.svg"),
        }
    }

    /// The SF Symbol shown instead on macOS; the app's own mark has none.
    fn symbol(self) -> Option<&'static str> {
        Some(match self {
            Icon::Inbox => "tray",
            Icon::Sent => "paperplane",
            Icon::Flag => "flag",
            Icon::Trash => "trash",
            Icon::Compose => "square.and.pencil",
            Icon::Reply => "arrowshape.turn.up.left",
            Icon::ReplyAll => "arrowshape.turn.up.left.2",
            Icon::Forward => "arrowshape.turn.up.right",
            Icon::All => "tray.2",
            Icon::Attach => "paperclip",
            Icon::Close => "xmark",
            Icon::Draft => "doc.text",
            Icon::Moth => return None,
        })
    }

    /// `size` points square in `color`: an SF Symbol on macOS, the SVG
    /// elsewhere.
    pub fn view<'a, M: 'a>(self, size: f32, color: Color) -> Element<'a, M> {
        match self.symbol() {
            Some(name) => dusk::symbol::icon(name, self.bytes(), size, color),
            None => dusk::widget::icon(self.bytes(), size, color).into(),
        }
    }
}

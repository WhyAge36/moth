//! Moth's stroke icons, embedded at compile time and tinted at runtime.

use iced::Color;
use iced::widget::svg::Svg;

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

    pub fn view(self, size: f32, color: Color) -> Svg<'static> {
        moth_ui::widget::icon(self.bytes(), size, color)
    }
}

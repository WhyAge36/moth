//! The mail model as the UI sees it.
//!
//! One list item per message: there are no conversation threads. Instead, the
//! reader shows the other messages from the same sender below the open one
//! (see [`from_same_sender`]).

/// Unix timestamp in seconds.
pub type Timestamp = i64;

/// The fixed set of folders Moth shows. There is no archive: mail stays in the
/// inbox until it is deleted, and delete moves it to the server's trash folder.
/// `Flagged` is a view over flagged mail rather than a folder on the server.
/// Drafts have no icon of their own: they are listed at the top of Sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Folder {
    #[default]
    Inbox,
    Sent,
    Flagged,
    Trash,
    Drafts,
}

impl Folder {
    pub const ALL: [Folder; 5] = [
        Folder::Inbox,
        Folder::Sent,
        Folder::Flagged,
        Folder::Trash,
        Folder::Drafts,
    ];
    /// The folders with an icon in the sidebar, in order.
    pub const SIDEBAR: [Folder; 4] = [Folder::Inbox, Folder::Sent, Folder::Flagged, Folder::Trash];
}

/// Which accounts a profile shows. The first profile is always `All`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Profile {
    All,
    Account(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId(pub u64);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

impl Address {
    /// What the list shows: the display name if there is one, else the address.
    pub fn display(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.email)
    }

    pub fn same_mailbox(&self, other: &Address) -> bool {
        self.email.eq_ignore_ascii_case(&other.email)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Message {
    pub id: MessageId,
    /// Name of the account (as in the config) this message belongs to.
    pub account: String,
    pub folder: Folder,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// Where replies should go, if the sender asked for somewhere else.
    pub reply_to: Vec<Address>,
    /// File names of the attachments.
    pub attachments: Vec<String>,
    /// The Message-ID header, without angle brackets.
    pub message_id: Option<String>,
    pub subject: String,
    pub date: Timestamp,
    /// Opened messages are marked as done (IMAP `\Seen`) but stay in the list.
    pub seen: bool,
    pub flagged: bool,
    pub body: String,
}

/// The other messages from `message`'s sender, newest first, across all folders
/// and accounts in `messages`. `message` itself is excluded.
pub fn from_same_sender<'a>(message: &Message, messages: &'a [Message]) -> Vec<&'a Message> {
    let mut found: Vec<&Message> = messages
        .iter()
        .filter(|m| m.id != message.id && m.from.same_mailbox(&message.from))
        .collect();
    found.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: u64, email: &str, date: Timestamp) -> Message {
        Message {
            id: MessageId(id),
            account: "a".into(),
            folder: Folder::Inbox,
            from: Address {
                name: None,
                email: email.into(),
            },
            message_id: None,
            subject: String::new(),
            date,
            seen: false,
            flagged: false,
            body: String::new(),
            ..Message::default()
        }
    }

    #[test]
    fn same_sender_newest_first_excluding_self() {
        let all = [
            msg(1, "z@x.ch", 100),
            msg(2, "other@x.ch", 200),
            msg(3, "Z@X.CH", 300),
            msg(4, "z@x.ch", 50),
        ];
        let ids: Vec<u64> = from_same_sender(&all[0], &all)
            .iter()
            .map(|m| m.id.0)
            .collect();
        assert_eq!(ids, [3, 4]);
    }

    #[test]
    fn display_falls_back_to_email() {
        let named = Address {
            name: Some("Zoe".into()),
            email: "z@x.ch".into(),
        };
        let empty = Address {
            name: Some(String::new()),
            email: "z@x.ch".into(),
        };
        assert_eq!(named.display(), "Zoe");
        assert_eq!(empty.display(), "z@x.ch");
    }
}

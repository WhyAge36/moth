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
/// Drafts have a folder of their own in the sidebar, after the bin.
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
    pub const SIDEBAR: [Folder; 5] = [
        Folder::Inbox,
        Folder::Sent,
        Folder::Flagged,
        Folder::Trash,
        Folder::Drafts,
    ];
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

/// Everyone you have mail with, best first: people you wrote to count
/// three times, people who wrote to you once; ties go to the more recent.
/// `me` are your own addresses, which are left out, as are automated senders.
pub fn contacts(messages: &[Message], me: &[&str]) -> Vec<Address> {
    use std::collections::HashMap;

    let mut seen: HashMap<String, (Address, u32, Timestamp)> = HashMap::new();
    let mut add = |address: &Address, weight: u32, date: Timestamp| {
        let key = address.email.to_lowercase();
        if key.is_empty() || me.iter().any(|m| m.eq_ignore_ascii_case(&key)) || automated(&key) {
            return;
        }
        let entry = seen
            .entry(key)
            .or_insert_with(|| (address.clone(), 0, date));
        entry.1 += weight;
        if date >= entry.2 {
            entry.2 = date;
            if address.name.is_some() {
                entry.0.name = address.name.clone();
            }
        }
    };
    for m in messages {
        if matches!(m.folder, Folder::Sent | Folder::Drafts) {
            for a in m.to.iter().chain(&m.cc) {
                add(a, 3, m.date);
            }
        } else if m.folder != Folder::Trash {
            add(&m.from, 1, m.date);
        }
    }
    let mut list: Vec<_> = seen.into_values().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    list.into_iter().map(|(address, _, _)| address).collect()
}

fn automated(email: &str) -> bool {
    let local = email.split('@').next().unwrap_or_default();
    [
        "noreply",
        "no-reply",
        "donotreply",
        "do-not-reply",
        "mailer-daemon",
        "postmaster",
        "bounce",
    ]
    .iter()
    .any(|p| local.contains(p))
}

/// Up to `limit` contacts matching what is being typed: the start of the
/// address, or the start of a word in the name. Case does not matter.
pub fn suggest<'a>(contacts: &'a [Address], typed: &str, limit: usize) -> Vec<&'a Address> {
    let typed = typed.trim().to_lowercase();
    if typed.chars().count() < 2 {
        return Vec::new();
    }
    contacts
        .iter()
        .filter(|c| {
            c.email.to_lowercase().starts_with(&typed)
                || c.name.as_deref().is_some_and(|n| {
                    let n = n.to_lowercase();
                    n.starts_with(&typed) || n.split_whitespace().any(|w| w.starts_with(&typed))
                })
        })
        .take(limit)
        .collect()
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
    fn contacts_rank_people_you_write_to_first() {
        let person = |name: &str, email: &str| Address {
            name: (!name.is_empty()).then(|| name.into()),
            email: email.into(),
        };
        let messages = [
            Message {
                folder: Folder::Inbox,
                from: person("Shop", "news@shop.ch"),
                date: 5,
                ..Message::default()
            },
            Message {
                folder: Folder::Inbox,
                from: person("Shop", "news@shop.ch"),
                date: 6,
                ..Message::default()
            },
            Message {
                folder: Folder::Inbox,
                from: person("", "noreply@bank.ch"),
                date: 7,
                ..Message::default()
            },
            Message {
                folder: Folder::Sent,
                to: vec![
                    person("Zoe Keller", "Zoe@example.ch"),
                    person("Me", "me@x.ch"),
                ],
                date: 1,
                ..Message::default()
            },
        ];
        let list = contacts(&messages, &["ME@x.ch"]);
        let emails: Vec<_> = list.iter().map(|a| a.email.as_str()).collect();
        assert_eq!(emails, ["Zoe@example.ch", "news@shop.ch"]);

        assert_eq!(suggest(&list, "kel", 5)[0].email, "Zoe@example.ch");
        assert_eq!(suggest(&list, "ZOE@", 5).len(), 1);
        assert_eq!(suggest(&list, "news", 5)[0].email, "news@shop.ch");
        assert!(
            suggest(&list, "z", 5).is_empty(),
            "one letter is too little"
        );
        assert!(
            suggest(&list, "eller", 5).is_empty(),
            "only word starts match"
        );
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

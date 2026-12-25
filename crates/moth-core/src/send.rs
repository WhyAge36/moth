//! Writing mail: drafts (new, reply, forward) and sending them over SMTP.
//!
//! After sending, a copy is saved to the account's sent folder over IMAP, as
//! iCloud and most providers do not do that for mail sent over SMTP.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use lettre::message::{Mailbox, Mailboxes, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::config::{Account, ConfigError, Security};
use crate::imap::{self, ImapError};
use crate::model::{Folder, Message};
use crate::sync::resolve_folders;

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("no recipient")]
    NoRecipient,
    #[error("invalid address \"{0}\"")]
    Address(String),
    #[error("invalid sender address for account \"{0}\"")]
    Sender(String),
    #[error("could not build the message: {0}")]
    Build(#[from] lettre::error::Error),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("sending failed: {0}")]
    Smtp(#[from] lettre::transport::smtp::Error),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// Name of the sending account, as in the config.
    pub account: String,
    /// Recipients as typed: addresses separated by commas or semicolons.
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub body: String,
    /// Message-ID (without angle brackets) of the mail being replied to.
    pub in_reply_to: Option<String>,
}

/// What happened after the mail itself was sent successfully.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// Why no copy could be saved to the sent folder, if it failed. The mail
    /// was still sent.
    pub copy_error: Option<String>,
}

impl Draft {
    pub fn new(account: &str) -> Self {
        Self {
            account: account.to_owned(),
            ..Self::default()
        }
    }

    pub fn reply(original: &Message, account: &str) -> Self {
        Self {
            account: account.to_owned(),
            to: mailbox_text(original),
            subject: prefixed("Re:", &original.subject),
            body: format!("\n\n{}\n{}", attribution(original), quote(&original.body)),
            in_reply_to: original.message_id.clone(),
            ..Self::default()
        }
    }

    pub fn forward(original: &Message, account: &str) -> Self {
        Self {
            account: account.to_owned(),
            subject: prefixed("Fwd:", &original.subject),
            body: format!(
                "\n\n---------- Forwarded message ----------\nFrom: {}\nDate: {}\nSubject: {}\n\n{}",
                mailbox_text(original),
                format_date(original.date),
                original.subject,
                original.body
            ),
            ..Self::default()
        }
    }

    /// Builds the RFC 5322 message.
    pub fn build(&self, account: &Account) -> Result<lettre::Message, SendError> {
        let to = parse_addresses(&self.to)?;
        if to.is_empty() {
            return Err(SendError::NoRecipient);
        }
        let from = Mailbox::new(
            account.real_name.clone(),
            account
                .address
                .parse()
                .map_err(|_| SendError::Sender(account.name.clone()))?,
        );
        let domain = account.address.rsplit('@').next().unwrap_or("localhost");

        let mut builder = lettre::Message::builder()
            .from(from)
            .subject(self.subject.trim())
            .date_now()
            .message_id(Some(new_message_id(domain)));
        for mailbox in to {
            builder = builder.to(mailbox);
        }
        for mailbox in parse_addresses(&self.cc)? {
            builder = builder.cc(mailbox);
        }
        if let Some(id) = &self.in_reply_to {
            let id = format!("<{}>", id.trim_matches(['<', '>']));
            builder = builder.in_reply_to(id.clone()).references(id);
        }
        Ok(builder
            .header(ContentType::TEXT_PLAIN)
            .body(self.body.clone())?)
    }
}

/// Sends `draft` from `account` and saves a copy to its sent folder.
pub async fn send(account: &Account, draft: &Draft) -> Result<Sent, SendError> {
    let message = draft.build(account)?;
    let server = &account.smtp;
    let builder = match server.security {
        Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&server.host)?,
        Security::Starttls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&server.host)?,
    };
    let transport = builder
        .port(server.port)
        .credentials(Credentials::new(
            account.login().to_owned(),
            account.password()?,
        ))
        .build();
    transport.send(message.clone()).await?;

    let copy_error = save_copy(account, &message.formatted())
        .await
        .err()
        .map(|e| e.to_string());
    Ok(Sent { copy_error })
}

async fn save_copy(account: &Account, raw: &[u8]) -> Result<(), ImapError> {
    let mut session = imap::connect(account).await?;
    let sent = resolve_folders(&mut session, account)
        .await
        .ok()
        .and_then(|folders| folders.into_iter().find(|(role, _)| *role == Folder::Sent))
        .map(|(_, name)| name)
        .unwrap_or_else(|| account.folders.sent.clone());
    let result = session.append(&sent, Some("(\\Seen)"), None, raw).await;
    session.logout().await.ok();
    result.map_err(ImapError::Imap)
}

/// Splits on commas and semicolons; accepts `a@b.c` and `Name <a@b.c>`.
pub fn parse_addresses(text: &str) -> Result<Vec<Mailbox>, SendError> {
    text.split([',', ';'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse::<Mailbox>()
                .map_err(|_| SendError::Address(part.to_owned()))
        })
        .collect()
}

fn mailbox_text(message: &Message) -> String {
    let mailboxes: Mailboxes = match (&message.from.name, message.from.email.parse()) {
        (name, Ok(email)) => Mailbox::new(name.clone(), email).into(),
        (_, Err(_)) => return message.from.email.clone(),
    };
    mailboxes.to_string()
}

fn prefixed(prefix: &str, subject: &str) -> String {
    let subject = subject.trim();
    let already = subject
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    if already {
        subject.to_owned()
    } else {
        format!("{prefix} {subject}")
    }
}

fn attribution(message: &Message) -> String {
    format!(
        "On {}, {} wrote:",
        format_date(message.date),
        message.from.display()
    )
}

fn quote(body: &str) -> String {
    body.lines()
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_date(seconds: i64) -> String {
    Timestamp::from_second(seconds)
        .map(|t| {
            t.to_zoned_datetime(TimeZone::system())
                .strftime("%-d %b %Y at %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn new_message_id(domain: &str) -> String {
    let now = Timestamp::now();
    format!(
        "<{}.{}.{}@{domain}>",
        now.as_second(),
        now.subsec_nanosecond(),
        std::process::id()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Folders, Server};
    use crate::model::{Address, MessageId};

    fn account() -> Account {
        let server = Server {
            host: "smtp.example.ch".into(),
            port: 587,
            security: Security::Starttls,
        };
        Account {
            name: "iCloud".into(),
            address: "me@example.ch".into(),
            real_name: Some("Me".into()),
            user_name: None,
            password_command: "echo pw".into(),
            imap: server.clone(),
            smtp: server,
            folders: Folders::default(),
        }
    }

    fn original() -> Message {
        Message {
            id: MessageId(1),
            account: "iCloud".into(),
            folder: Folder::Inbox,
            from: Address {
                name: Some("Zoe Keller".into()),
                email: "zoe@example.ch".into(),
            },
            message_id: Some("abc@example.ch".into()),
            subject: "Climbing?".into(),
            date: 1_798_102_800,
            seen: true,
            flagged: false,
            body: "Saturday?\n\nZoe".into(),
        }
    }

    #[test]
    fn reply_addresses_sender_and_quotes() {
        let draft = Draft::reply(&original(), "iCloud");
        assert_eq!(draft.to, "Zoe Keller <zoe@example.ch>");
        assert_eq!(draft.subject, "Re: Climbing?");
        assert!(
            draft
                .body
                .contains("Zoe Keller wrote:\n> Saturday?\n>\n> Zoe")
        );
        assert_eq!(draft.in_reply_to.as_deref(), Some("abc@example.ch"));

        let mut again = original();
        again.subject = "RE: Climbing?".into();
        assert_eq!(Draft::reply(&again, "iCloud").subject, "RE: Climbing?");
    }

    #[test]
    fn forward_has_no_recipient_and_keeps_body() {
        let draft = Draft::forward(&original(), "iCloud");
        assert!(draft.to.is_empty());
        assert_eq!(draft.subject, "Fwd: Climbing?");
        assert!(draft.body.contains("Subject: Climbing?\n\nSaturday?"));
        assert!(draft.in_reply_to.is_none());
    }

    #[test]
    fn builds_headers() {
        let mut draft = Draft::reply(&original(), "iCloud");
        draft.cc = "a@example.ch; B <b@example.ch>".into();
        let raw = String::from_utf8(draft.build(&account()).unwrap().formatted()).unwrap();
        assert!(raw.contains("From: Me <me@example.ch>"));
        assert!(raw.contains("To: \"Zoe Keller\" <zoe@example.ch>"));
        assert!(raw.contains("Cc: a@example.ch, B <b@example.ch>"));
        assert!(raw.contains("Subject: Re: Climbing?"));
        assert!(raw.contains("In-Reply-To: <abc@example.ch>"));
        assert!(raw.contains("References: <abc@example.ch>"));
        assert!(
            raw.contains("@example.ch>\r\n"),
            "message id uses sender domain"
        );
    }

    #[test]
    fn rejects_bad_or_missing_recipients() {
        let mut draft = Draft::new("iCloud");
        assert!(matches!(
            draft.build(&account()),
            Err(SendError::NoRecipient)
        ));
        draft.to = "not an address".into();
        assert!(matches!(
            draft.build(&account()),
            Err(SendError::Address(_))
        ));
    }
}

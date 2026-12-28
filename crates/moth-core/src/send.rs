//! Writing mail: drafts (new, reply, forward) and sending them over SMTP.
//!
//! After sending, a copy is saved to the account's sent folder over IMAP, as
//! iCloud and most providers do not do that for mail sent over SMTP.

use futures::TryStreamExt;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use lettre::message::{Mailbox, Mailboxes, MultiPart, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::config::{Account, ConfigError, Security};
use crate::imap::{self, ImapError};
use crate::model::{Address, Folder, Message};
use crate::store::ServerRef;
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
    #[error("sending timed out after {0} s; the mail may or may not have gone out")]
    Timeout(u64),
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
    pub attachments: Vec<Attachment>,
}

/// The largest file attached, in bytes: mail servers refuse more.
pub const MAX_ATTACHMENT: u64 = 50_000_000;

#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    /// MIME type, e.g. `application/pdf`.
    pub content_type: String,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("name", &self.name)
            .field("content_type", &self.content_type)
            .field("bytes", &self.data.len())
            .finish()
    }
}

impl Attachment {
    /// Reads a file; the content type is guessed from its extension.
    /// The file at `path`, read whole; files over [`MAX_ATTACHMENT`] are
    /// refused (no mail server takes them).
    pub fn from_path(path: &std::path::Path) -> std::io::Result<Self> {
        let size = std::fs::metadata(path)?.len();
        if size > MAX_ATTACHMENT {
            return Err(std::io::Error::other(format!(
                "too large to attach ({} MB; mail takes about {} MB at most)",
                size / 1_000_000,
                MAX_ATTACHMENT / 1_000_000
            )));
        }
        let data = std::fs::read(path)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".into());
        Ok(Self::new(name, data))
    }

    pub fn new(name: String, data: Vec<u8>) -> Self {
        let content_type = mime_guess::from_path(&name)
            .first_or_octet_stream()
            .essence_str()
            .to_owned();
        Self {
            name,
            content_type,
            data,
        }
    }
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

    /// A reply to the sender, or to the Reply-To address if there is one.
    /// Replying to mail you sent yourself goes to its recipients again.
    /// `me` is the sending account's address.
    pub fn reply(original: &Message, account: &str, me: &str) -> Self {
        Self {
            account: account.to_owned(),
            to: format_addresses(&reply_recipients(original, me)),
            subject: prefixed("Re:", &original.subject),
            body: format!("\n\n{}\n{}", attribution(original), quote(&original.body)),
            in_reply_to: original.message_id.clone(),
            ..Self::default()
        }
    }

    /// Like [`Draft::reply`], with everyone else from To and Cc in Cc, minus
    /// `me` and anyone already in To.
    pub fn reply_all(original: &Message, account: &str, me: &str) -> Self {
        let to = reply_recipients(original, me);
        let mut cc: Vec<Address> = Vec::new();
        for address in original.to.iter().chain(&original.cc) {
            let taken = address.email.eq_ignore_ascii_case(me)
                || to.iter().chain(&cc).any(|a| a.same_mailbox(address));
            if !taken {
                cc.push(address.clone());
            }
        }
        Self {
            cc: format_addresses(&cc),
            ..Self::reply(original, account, me)
        }
    }

    pub fn forward(original: &Message, account: &str) -> Self {
        Self {
            account: account.to_owned(),
            subject: prefixed("Fwd:", &original.subject),
            body: format!(
                "\n\n---------- Forwarded message ----------\nFrom: {}\nDate: {}\nSubject: {}\n\n{}",
                format_addresses(std::slice::from_ref(&original.from)),
                format_date(original.date),
                original.subject,
                original.body
            ),
            ..Self::default()
        }
    }

    /// Builds the RFC 5322 message for sending. All addresses must be valid
    /// and there must be a recipient.
    pub fn build(&self, account: &Account) -> Result<lettre::Message, SendError> {
        let to = parse_addresses(&self.to)?;
        if to.is_empty() {
            return Err(SendError::NoRecipient);
        }
        let mut builder = self.headers(account)?;
        for mailbox in to {
            builder = builder.to(mailbox);
        }
        for mailbox in parse_addresses(&self.cc)? {
            builder = builder.cc(mailbox);
        }
        self.with_body(builder)
    }

    /// Builds the message for saving as a draft: To and Cc are kept exactly
    /// as typed, even when incomplete, and may be empty.
    pub fn build_draft(&self, account: &Account) -> Result<lettre::Message, SendError> {
        let sender: lettre::Address = account
            .address
            .parse()
            .map_err(|_| SendError::Sender(account.name.clone()))?;
        let mut builder = self.headers(account)?;
        for (name, value) in [("To", &self.to), ("Cc", &self.cc)] {
            if !value.trim().is_empty() {
                builder = builder.raw_header(lettre::message::header::HeaderValue::new(
                    lettre::message::header::HeaderName::new_from_ascii_str(name),
                    value.trim().to_owned(),
                ));
            }
        }
        // A draft is never sent, but lettre wants an envelope.
        let envelope = lettre::address::Envelope::new(Some(sender.clone()), vec![sender])
            .map_err(|_| SendError::Sender(account.name.clone()))?;
        self.with_body(builder.envelope(envelope))
    }

    fn headers(&self, account: &Account) -> Result<lettre::message::MessageBuilder, SendError> {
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
        if let Some(id) = &self.in_reply_to {
            let id = format!("<{}>", id.trim_matches(['<', '>']));
            builder = builder.in_reply_to(id.clone()).references(id);
        }
        Ok(builder)
    }

    fn with_body(
        &self,
        builder: lettre::message::MessageBuilder,
    ) -> Result<lettre::Message, SendError> {
        let text =
            MultiPart::alternative_plain_html(self.body.clone(), markdown_to_html(&self.body));
        if self.attachments.is_empty() {
            return Ok(builder.multipart(text)?);
        }
        let mut mixed = MultiPart::mixed().multipart(text);
        for attachment in &self.attachments {
            let content_type = ContentType::parse(&attachment.content_type)
                .unwrap_or_else(|_| ContentType::parse("application/octet-stream").expect("valid"));
            mixed = mixed.singlepart(
                lettre::message::Attachment::new(attachment.name.clone())
                    .body(attachment.data.clone(), content_type),
            );
        }
        Ok(builder.multipart(mixed)?)
    }
}

/// The body is written as Markdown and sent both as typed (text/plain) and
/// rendered (text/html). Single line breaks stay line breaks, as people
/// expect in mail, and raw HTML is shown as text rather than passed through.
pub fn markdown_to_html(markdown: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, html};

    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(markdown, options).map(|event| match event {
        Event::SoftBreak => Event::HardBreak,
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        other => other,
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"></head>\
         <body style=\"font-family: -apple-system, system-ui, sans-serif; line-height: 1.5\">\n{body}</body></html>\n"
    )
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
        .timeout(Some(imap::CONNECT_TIMEOUT))
        .credentials(Credentials::new(
            account.login().to_owned(),
            account.password().await?,
        ))
        .build();
    let limit = imap::SEND_TIMEOUT;
    match tokio::time::timeout(limit, transport.send(message.clone())).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            if e.is_permanent() {
                // Perhaps a rejected login: read the password again next time.
                account.forget_password();
            }
            return Err(e.into());
        }
        Err(_) => return Err(SendError::Timeout(limit.as_secs())),
    }

    let copy_error = save_copy(account, &message.formatted())
        .await
        .err()
        .map(|e| e.to_string());
    Ok(Sent { copy_error })
}

async fn save_copy(account: &Account, raw: &[u8]) -> Result<(), ImapError> {
    imap::within(imap::DRAFT_TIMEOUT, "saving to Sent", async {
        let mut session = imap::connect(account).await?;
        let sent = resolve_folders(&mut session, account)
            .await
            .ok()
            .and_then(|folders| folders.into_iter().find(|(role, _)| *role == Folder::Sent))
            .map(|(_, name)| name)
            .unwrap_or_else(|| account.folders.sent.clone());
        let result = session.append(&sent, Some("(\\Seen)"), None, raw).await;
        imap::logout(session).await;
        result.map_err(ImapError::Imap)
    })
    .await
}

/// Downloads the whole of a stored message (sync keeps only the first part)
/// and returns its attachments, for forwarding.
pub async fn fetch_attachments(
    account: &Account,
    target: &ServerRef,
) -> Result<Vec<Attachment>, ImapError> {
    imap::within(imap::FETCH_TIMEOUT, "downloading", async {
        let mut session = imap::connect(account).await?;
        let result = fetch_whole(&mut session, target).await;
        imap::logout(session).await;
        Ok(result?.as_deref().map(attachments_of).unwrap_or_default())
    })
    .await
}

/// The whole raw message, or `None` if it is gone.
async fn fetch_whole(
    session: &mut imap::ImapSession,
    target: &ServerRef,
) -> Result<Option<Vec<u8>>, ImapError> {
    session.examine(&target.folder).await?;
    let fetches: Vec<_> = session
        .uid_fetch(target.uid.to_string(), "(UID BODY.PEEK[])")
        .await?
        .try_collect()
        .await?;
    Ok(fetches.iter().find_map(|f| f.body()).map(<[u8]>::to_vec))
}

/// The attachments of a raw message, decoded.
pub fn attachments_of(raw: &[u8]) -> Vec<Attachment> {
    let Some(message) = mail_parser::MessageParser::new().parse(raw) else {
        return Vec::new();
    };
    message
        .attachments()
        .map(|part| {
            let name = part.attachment_name().unwrap_or("attachment").to_owned();
            let content_type = part
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(sub) => format!("{}/{sub}", ct.ctype()),
                    None => ct.ctype().to_owned(),
                })
                .unwrap_or_else(|| "application/octet-stream".into());
            Attachment {
                name,
                content_type,
                data: part.decoded().into_owned(),
            }
        })
        .collect()
}

/// Splits on commas and semicolons outside quotes and angle brackets;
/// accepts `a@b.c`, `Name <a@b.c>` and `"Last, First" <a@b.c>`.
pub fn parse_addresses(text: &str) -> Result<Vec<Mailbox>, SendError> {
    split_addresses(text)
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse::<Mailbox>()
                .map_err(|_| SendError::Address(part.to_owned()))
        })
        .collect()
}

/// The separate addresses in a field: split at `,` and `;`, but not inside
/// a quoted display name or angle brackets.
fn split_addresses(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut angle = 0u32;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '<' if !quoted => angle += 1,
            '>' if !quoted => angle = angle.saturating_sub(1),
            ',' | ';' if !quoted && angle == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn reply_recipients(original: &Message, me: &str) -> Vec<Address> {
    if original.from.email.eq_ignore_ascii_case(me) && !original.to.is_empty() {
        return original.to.clone();
    }
    if original.reply_to.is_empty() {
        vec![original.from.clone()]
    } else {
        original.reply_to.clone()
    }
}

/// Addresses as they are typed into a field: `Name <a@b.c>, d@e.f`.
pub fn format_addresses(addresses: &[Address]) -> String {
    addresses
        .iter()
        .map(|a| match (&a.name, a.email.parse()) {
            (name, Ok(email)) => Mailboxes::from(Mailbox::new(name.clone(), email)).to_string(),
            (_, Err(_)) => a.email.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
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

/// A random UUID at the sender's domain, like other mail clients use.
fn new_message_id(domain: &str) -> String {
    format!("<{}@{domain}>", random_uuid())
}

/// A version 4 UUID, uppercase. Random enough for unique IDs, not for keys.
fn random_uuid() -> String {
    use std::hash::{BuildHasher, Hasher};

    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        // RandomState is seeded randomly per process; mix in time and a counter.
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(Timestamp::now().as_nanosecond() as u64);
        hasher.write_u64(COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        hasher.write_usize(i);
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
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
            ..Message::default()
        }
    }

    fn addr(name: &str, email: &str) -> Address {
        Address {
            name: (!name.is_empty()).then(|| name.into()),
            email: email.into(),
        }
    }

    #[test]
    fn reply_honours_reply_to() {
        let mut m = original();
        m.reply_to = vec![addr("", "list@example.ch")];
        assert_eq!(
            Draft::reply(&m, "iCloud", "me@example.ch").to,
            "list@example.ch"
        );
    }

    #[test]
    fn reply_to_own_mail_goes_to_its_recipients() {
        let mut m = original();
        m.from = addr("Me", "ME@example.ch");
        m.to = vec![addr("Zoe Keller", "zoe@example.ch")];
        let draft = Draft::reply(&m, "iCloud", "me@example.ch");
        assert_eq!(draft.to, "Zoe Keller <zoe@example.ch>");
    }

    #[test]
    fn reply_all_ccs_everyone_else_once() {
        let mut m = original();
        m.to = vec![addr("Me", "me@example.ch"), addr("Luca", "luca@example.ch")];
        m.cc = vec![
            addr("", "LUCA@example.ch"),
            addr("Zoe Keller", "zoe@example.ch"),
            addr("", "ana@example.ch"),
        ];
        let draft = Draft::reply_all(&m, "iCloud", "me@example.ch");
        assert_eq!(draft.to, "Zoe Keller <zoe@example.ch>");
        assert_eq!(draft.cc, "Luca <luca@example.ch>, ana@example.ch");
        assert_eq!(draft.subject, "Re: Climbing?");
    }

    #[test]
    fn reply_addresses_sender_and_quotes() {
        let draft = Draft::reply(&original(), "iCloud", "me@example.ch");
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
        assert_eq!(
            Draft::reply(&again, "iCloud", "me@example.ch").subject,
            "RE: Climbing?"
        );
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
        let mut draft = Draft::reply(&original(), "iCloud", "me@example.ch");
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
    fn markdown_becomes_html_with_line_breaks() {
        let html = markdown_to_html(
            "Hi **Zoe**,\nsee *you*\n\n- a\n- b\n\n> quoted\n\n<script>x</script>",
        );
        assert!(html.contains("Hi <strong>Zoe</strong>,<br />\nsee <em>you</em>"));
        assert!(html.contains("<li>a</li>"));
        assert!(html.contains("<blockquote>"));
        assert!(!html.contains("<script>"), "raw HTML is escaped");
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn sends_plain_and_html() {
        let mut draft = Draft::new("iCloud");
        draft.to = "zoe@example.ch".into();
        draft.body = "**bold**".into();
        let raw = String::from_utf8(draft.build(&account()).unwrap().formatted()).unwrap();
        assert!(raw.contains("multipart/alternative"));
        assert!(raw.contains("Content-Type: text/plain; charset=utf-8"));
        assert!(raw.contains("Content-Type: text/html; charset=utf-8"));
        assert!(raw.contains("**bold**"));
        assert!(raw.contains("<strong>bold</strong>"));
    }

    #[test]
    fn attachments_round_trip() {
        let mut draft = Draft::new("iCloud");
        draft.to = "zoe@example.ch".into();
        draft.body = "See attached.".into();
        let pdf = b"%PDF-1.4 not really".to_vec();
        draft.attachments = vec![
            Attachment::new("report.pdf".into(), pdf.clone()),
            Attachment::new("notes".into(), b"plain".to_vec()),
        ];
        assert_eq!(draft.attachments[0].content_type, "application/pdf");
        assert_eq!(
            draft.attachments[1].content_type,
            "application/octet-stream"
        );

        let raw = draft.build(&account()).unwrap().formatted();
        assert!(String::from_utf8_lossy(&raw).contains("multipart/mixed"));
        let back = attachments_of(&raw);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].name, "report.pdf");
        assert_eq!(back[0].content_type, "application/pdf");
        assert_eq!(back[0].data, pdf);
    }

    #[test]
    fn message_ids_are_uuids() {
        let a = new_message_id("icloud.com");
        let b = new_message_id("icloud.com");
        assert_ne!(a, b);
        let uuid = a
            .trim_matches(['<', '>'])
            .strip_suffix("@icloud.com")
            .unwrap();
        let groups: Vec<_> = uuid.split('-').map(str::len).collect();
        assert_eq!(groups, [8, 4, 4, 4, 12]);
        assert_eq!(&uuid[14..15], "4");
    }

    #[test]
    fn quoted_names_with_commas_stay_one_address() {
        let parsed =
            parse_addresses("\"Keller, Zoe\" <zoe@x.ch>; luca@x.ch, \"A \\\"B; C\\\"\" <a@x.ch>,")
                .unwrap();
        let emails: Vec<String> = parsed.iter().map(|m| m.email.to_string()).collect();
        assert_eq!(emails, ["zoe@x.ch", "luca@x.ch", "a@x.ch"]);
        assert_eq!(parsed[0].name.as_deref(), Some("Keller, Zoe"));

        // What format_addresses writes reads back the same.
        let zoe = Address {
            name: Some("Keller, Zoe".into()),
            email: "zoe@x.ch".into(),
        };
        let typed = format_addresses(&[zoe.clone(), zoe]);
        assert_eq!(parse_addresses(&typed).unwrap().len(), 2);

        let mut draft = Draft::new("iCloud");
        draft.to = "\"Keller, Zoe\" <zoe@x.ch>".into();
        assert!(draft.build(&account()).is_ok());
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

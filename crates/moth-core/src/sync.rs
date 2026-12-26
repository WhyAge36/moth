//! One-way sync of recent mail from the server into the store.
//!
//! This only reads from the server (EXAMINE and BODY.PEEK), so it never changes
//! flags or folders there. For each of inbox, sent and trash it:
//! 1. finds the messages from the last `recent_days` days,
//! 2. drops local messages that are gone from that set,
//! 3. downloads the new ones,
//! 4. refreshes seen/flagged for the ones it already had.

use std::collections::HashSet;

use async_imap::types::{Flag, NameAttribute};
use futures::TryStreamExt;
use jiff::{SignedDuration, Timestamp};
use mail_parser::MessageParser;

use crate::config::Account;
use crate::imap::{self, ImapError, ImapSession};
use crate::model::{Address, Folder};
use crate::store::{NewMessage, Store, StoreError};

/// Messages downloaded per FETCH command.
const FETCH_CHUNK: usize = 50;
/// Only the first part of each message is downloaded, so large attachments
/// are skipped. The text body comes first in practically all mail.
const BODY_LIMIT: u32 = 512 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Imap(#[from] ImapError),
    #[error("IMAP: {0}")]
    Protocol(#[from] async_imap::error::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
}

#[derive(Debug, Clone, Default)]
pub struct FolderReport {
    pub folder: Option<Folder>,
    pub server_name: String,
    pub fetched: usize,
    pub removed: usize,
    pub total: usize,
    /// Why the folder was skipped (it does not exist on the server, say).
    /// The other folders are still synced.
    pub skipped: Option<String>,
}

/// Syncs inbox, sent, trash and drafts. A folder the server refuses to open
/// is skipped and reported; the whole sync gives up after
/// [`imap::SYNC_TIMEOUT`].
pub async fn sync_account(
    account: &Account,
    store: &mut Store,
    recent_days: u32,
) -> Result<Vec<FolderReport>, SyncError> {
    imap::within(imap::SYNC_TIMEOUT, "sync", async {
        let mut session = imap::connect(account).await?;
        let result = sync_folders(&mut session, store, account, recent_days).await;
        imap::logout(session).await;
        result
    })
    .await
}

async fn sync_folders(
    session: &mut ImapSession,
    store: &mut Store,
    account: &Account,
    recent_days: u32,
) -> Result<Vec<FolderReport>, SyncError> {
    let folders = resolve_folders(session, account).await?;
    let since = since_date(recent_days);

    let mut reports = Vec::new();
    for (role, name) in folders {
        let report = match session.examine(&name).await {
            Ok(mailbox) => {
                sync_folder(session, store, account, role, &name, mailbox, &since).await?
            }
            // NO: the server is fine, but this folder cannot be opened
            // (it does not exist, usually). Anything else is a real error.
            Err(async_imap::error::Error::No(reason)) => FolderReport {
                folder: Some(role),
                server_name: name.clone(),
                skipped: Some(format!("folder \"{name}\" could not be opened: {reason}")),
                ..FolderReport::default()
            },
            Err(e) => return Err(e.into()),
        };
        reports.push(report);
    }
    Ok(reports)
}

/// The inbox to sync and watch: the configured name, else `INBOX`.
pub fn inbox_name(account: &Account) -> &str {
    let name = account.folders.inbox.trim();
    if name.is_empty() { "INBOX" } else { name }
}

/// Server folder names for inbox, sent and trash. Special-use attributes from
/// the server win over the config, which is the fallback.
pub(crate) async fn resolve_folders(
    session: &mut ImapSession,
    account: &Account,
) -> Result<Vec<(Folder, String)>, SyncError> {
    let names: Vec<_> = session
        .list(Some(""), Some("*"))
        .await?
        .try_collect()
        .await?;
    let find = |attribute: NameAttribute<'static>, fallback: &str| {
        names
            .iter()
            .find(|n| n.attributes().contains(&attribute))
            .map(|n| n.name().to_owned())
            .unwrap_or_else(|| fallback.to_owned())
    };
    Ok(vec![
        (Folder::Inbox, inbox_name(account).to_owned()),
        (
            Folder::Sent,
            find(NameAttribute::Sent, &account.folders.sent),
        ),
        (
            Folder::Trash,
            find(NameAttribute::Trash, &account.folders.trash),
        ),
        (
            Folder::Drafts,
            find(NameAttribute::Drafts, &account.folders.drafts),
        ),
    ])
}

async fn sync_folder(
    session: &mut ImapSession,
    store: &mut Store,
    account: &Account,
    role: Folder,
    name: &str,
    mailbox: async_imap::types::Mailbox,
    since: &str,
) -> Result<FolderReport, SyncError> {
    let folder_id = store.folder(&account.name, role, name, mailbox.uid_validity)?;

    let remote: HashSet<u32> = if mailbox.exists == 0 {
        HashSet::new()
    } else {
        session.uid_search(format!("SINCE {since}")).await?
    };
    let local: HashSet<u32> = store.uids(folder_id)?.into_iter().collect();

    let gone: Vec<u32> = local.difference(&remote).copied().collect();
    store.remove(folder_id, &gone)?;

    let mut new: Vec<u32> = remote.difference(&local).copied().collect();
    new.sort_unstable_by(|a, b| b.cmp(a)); // newest first
    for chunk in new.chunks(FETCH_CHUNK) {
        let query = format!("(UID FLAGS INTERNALDATE BODY.PEEK[]<0.{BODY_LIMIT}>)");
        let fetches: Vec<_> = session
            .uid_fetch(uid_set(chunk), query)
            .await?
            .try_collect()
            .await?;
        let messages: Vec<NewMessage> = fetches.iter().filter_map(to_new_message).collect();
        store.insert(folder_id, &messages)?;
    }

    let mut kept: Vec<u32> = local.intersection(&remote).copied().collect();
    kept.sort_unstable();
    for chunk in kept.chunks(500) {
        let fetches: Vec<_> = session
            .uid_fetch(uid_set(chunk), "(UID FLAGS)")
            .await?
            .try_collect()
            .await?;
        let flags: Vec<(u32, bool, bool)> = fetches
            .iter()
            .filter_map(|f| {
                let (seen, flagged) = flags(f);
                Some((f.uid?, seen, flagged))
            })
            .collect();
        store.set_flags(folder_id, &flags)?;
    }

    Ok(FolderReport {
        folder: Some(role),
        server_name: name.to_owned(),
        fetched: new.len(),
        removed: gone.len(),
        total: remote.len(),
        skipped: None,
    })
}

fn flags(fetch: &async_imap::types::Fetch) -> (bool, bool) {
    let mut seen = false;
    let mut flagged = false;
    for flag in fetch.flags() {
        match flag {
            Flag::Seen => seen = true,
            Flag::Flagged => flagged = true,
            _ => {}
        }
    }
    (seen, flagged)
}

fn to_new_message(fetch: &async_imap::types::Fetch) -> Option<NewMessage> {
    let uid = fetch.uid?;
    let raw = fetch.body()?;
    let (seen, flagged) = flags(fetch);
    let parsed = MessageParser::new().parse(raw);

    let from = parsed
        .as_ref()
        .map(|m| addresses(m.from()))
        .and_then(|list| list.into_iter().next())
        .unwrap_or_default();
    let list =
        |get: for<'a> fn(&'a mail_parser::Message<'a>) -> Option<mail_parser::AddressList<'a>>| {
            parsed
                .as_ref()
                .map(|m| addresses(get(m)))
                .unwrap_or_default()
        };
    let attachments = parsed
        .as_ref()
        .map(|m| {
            m.attachments()
                .filter_map(|part| part.attachment_name().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let date = parsed
        .as_ref()
        .and_then(|m| m.date())
        .map(|d| d.to_timestamp())
        .or_else(|| fetch.internal_date().map(|d| d.timestamp()))
        .unwrap_or_default();

    Some(NewMessage {
        uid,
        message_id: parsed
            .as_ref()
            .and_then(|m| m.message_id())
            .map(str::to_owned),
        from,
        to: list(|m| m.to()),
        cc: list(|m| m.cc()),
        reply_to: list(|m| m.reply_to()),
        attachments,
        subject: parsed
            .as_ref()
            .and_then(|m| m.subject())
            .unwrap_or_default()
            .to_owned(),
        date,
        seen,
        flagged,
        body: parsed.as_ref().map(body).unwrap_or_default(),
    })
}

/// The body as the reader shows it: the HTML part turned into light
/// Markdown when there is one (it keeps headings, emphasis and links that
/// the text part loses), else the text part.
fn body(message: &mail_parser::Message<'_>) -> String {
    let html = message
        .html_body()
        .next()
        .filter(|part| matches!(part.kind(), mail_parser::PartKind::Html))
        .and_then(|part| part.text().map(|t| t.into_owned()));
    if let Some(html) = html {
        let markdown = crate::html::to_markdown(&html);
        if !markdown.trim().is_empty() {
            return markdown;
        }
    }
    message
        .body_text(0)
        .map(|b| b.trim().to_owned())
        .unwrap_or_default()
}

fn addresses(list: Option<mail_parser::AddressList<'_>>) -> Vec<Address> {
    list.map(|list| {
        list.mailboxes()
            .filter_map(|mb| {
                Some(Address {
                    name: mb.name().map(str::to_owned),
                    email: mb.address()?.to_owned(),
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

fn uid_set(uids: &[u32]) -> String {
    uids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// IMAP SEARCH date (day granularity, e.g. "25-Sep-2026") `days` ago.
fn since_date(days: u32) -> String {
    let then = Timestamp::now() - SignedDuration::from_hours(24 * i64::from(days));
    then.strftime("%-d-%b-%Y").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_date_format() {
        let date = since_date(0);
        let parts: Vec<&str> = date.split('-').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts[0].parse::<u8>().is_ok());
        assert_eq!(parts[1].len(), 3);
        assert_eq!(parts[2].len(), 4);
    }

    #[test]
    fn inbox_is_the_configured_one_else_inbox() {
        let server = crate::config::Server {
            host: "h".into(),
            port: 993,
            security: crate::config::Security::Tls,
        };
        let mut account = Account {
            name: "a".into(),
            address: "a@b.c".into(),
            real_name: None,
            user_name: None,
            password_command: "true".into(),
            imap: server.clone(),
            smtp: server,
            folders: crate::config::Folders::default(),
        };
        assert_eq!(inbox_name(&account), "INBOX");
        account.folders.inbox = "Posteingang".into();
        assert_eq!(inbox_name(&account), "Posteingang");
        account.folders.inbox = " ".into();
        assert_eq!(inbox_name(&account), "INBOX");
    }

    #[test]
    fn uid_set_joins() {
        assert_eq!(uid_set(&[3, 1, 2]), "3,1,2");
    }
}

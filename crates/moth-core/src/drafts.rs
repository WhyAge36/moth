//! Drafts live in the account's drafts folder on the server, so they show up
//! on other devices too. Saving a changed draft replaces the old copy.

use std::path::{Path, PathBuf};

use futures::TryStreamExt;

use crate::config::Account;
use crate::imap::{self, ImapError, ImapSession};
use crate::model::Folder;
use crate::send::{Draft, SendError, attachments_of};
use crate::store::{ServerRef, Store, StoreError};
use crate::sync::resolve_folders;

#[derive(Debug, thiserror::Error)]
pub enum DraftError {
    #[error(transparent)]
    Imap(#[from] ImapError),
    #[error("IMAP: {0}")]
    Protocol(#[from] async_imap::error::Error),
    #[error(transparent)]
    Build(#[from] SendError),
    #[error("the draft is no longer on the server")]
    Gone,
    #[error("refusing to delete mail outside the drafts folder")]
    NotADraft,
}

/// Saves `draft` to the drafts folder and removes `replaces`, the copy it was
/// opened from, if any. Only a copy in the drafts folder is ever removed.
pub async fn save(
    account: &Account,
    draft: &Draft,
    replaces: Option<&ServerRef>,
) -> Result<(), DraftError> {
    let raw = draft.build_draft(account)?.formatted();
    imap::within(imap::DRAFT_TIMEOUT, "saving the draft", async {
        let mut session = imap::connect(account).await?;
        let result = async {
            let folder = drafts_folder(&mut session, account).await;
            session
                .append(&folder, Some("(\\Draft \\Seen)"), None, &raw)
                .await?;
            // The new copy is safe; a stale old one is better than removing
            // something that is not a draft.
            if let Some(old) = replaces.filter(|old| old.role == Folder::Drafts) {
                remove(&mut session, account, old).await?;
            }
            Ok(())
        }
        .await;
        imap::logout(session).await;
        result
    })
    .await
}

/// Deletes a draft for good (drafts do not go to the bin).
pub async fn discard(account: &Account, draft: &ServerRef) -> Result<(), DraftError> {
    if draft.role != Folder::Drafts {
        return Err(DraftError::NotADraft);
    }
    imap::within(imap::DRAFT_TIMEOUT, "deleting the draft", async {
        let mut session = imap::connect(account).await?;
        let result = remove(&mut session, account, draft).await;
        imap::logout(session).await;
        result
    })
    .await
}

/// Reads a saved draft back, with its attachments and reply reference.
pub async fn load(account: &Account, draft: &ServerRef) -> Result<Draft, DraftError> {
    imap::within(imap::DRAFT_TIMEOUT, "opening the draft", async {
        let mut session = imap::connect(account).await?;
        let result = async {
            session.examine(&draft.folder).await?;
            let fetches: Vec<_> = session
                .uid_fetch(draft.uid.to_string(), "(UID BODY.PEEK[])")
                .await?
                .try_collect()
                .await?;
            let raw = fetches
                .iter()
                .find_map(|f| f.body())
                .ok_or(DraftError::Gone)?;
            Ok(parse(&draft.account, raw))
        }
        .await;
        imap::logout(session).await;
        result
    })
    .await
}

/// Where drafts go that could not be saved to the server:
/// `unsaved-drafts` next to the store.
pub fn fallback_dir() -> Result<PathBuf, StoreError> {
    let store = Store::default_path()?;
    Ok(store
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join("unsaved-drafts"))
}

/// Writes a draft that could not be saved to the server to a local `.eml`
/// file in `dir`, attachments included, so it is not lost. Returns the path.
pub fn write_fallback(account: &Account, draft: &Draft, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    crate::store::private(dir, 0o700);
    let content = match draft.build_draft(account) {
        Ok(message) => message.formatted(),
        // Not even a draft can be built (a broken sender address): keep
        // the text at least.
        Err(_) => format!(
            "To: {}\nCc: {}\nSubject: {}\n\n{}\n",
            draft.to, draft.cc, draft.subject, draft.body
        )
        .into_bytes(),
    };
    let stamp = jiff::Timestamp::now()
        .strftime("%Y-%m-%d-%H%M%S")
        .to_string();
    let path = (1..)
        .map(|n| match n {
            1 => dir.join(format!("draft-{stamp}.eml")),
            n => dir.join(format!("draft-{stamp}-{n}.eml")),
        })
        .find(|p| !p.exists())
        .expect("some name is free");
    std::fs::write(&path, content)?;
    crate::store::private(&path, 0o600);
    Ok(path)
}

/// Turns a raw draft into a [`Draft`].
pub fn parse(account: &str, raw: &[u8]) -> Draft {
    let Some(message) = mail_parser::MessageParser::new().parse(raw) else {
        return Draft::new(account);
    };
    let list = |text: Option<mail_parser::AddressList<'_>>| {
        let addresses: Vec<_> = text
            .map(|list| {
                list.mailboxes()
                    .filter_map(|mb| {
                        Some(crate::model::Address {
                            name: mb.name().map(str::to_owned),
                            email: mb.address()?.to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        crate::send::format_addresses(&addresses)
    };
    Draft {
        account: account.to_owned(),
        to: list(message.to()),
        cc: list(message.cc()),
        subject: message.subject().unwrap_or_default().to_owned(),
        body: message
            .body_text(0)
            .map(|b| b.replace("\r\n", "\n").trim_end().to_owned())
            .unwrap_or_default(),
        in_reply_to: message
            .in_reply_to()
            .and_then(|ids| ids.get(0).map(str::to_owned)),
        attachments: attachments_of(raw),
    }
}

async fn drafts_folder(session: &mut ImapSession, account: &Account) -> String {
    role_folder(session, account, Folder::Drafts).await
}

async fn role_folder(session: &mut ImapSession, account: &Account, role: Folder) -> String {
    resolve_folders(session, account)
        .await
        .ok()
        .and_then(|f| f.into_iter().find(|(r, _)| *r == role))
        .map(|(_, name)| name)
        .unwrap_or_else(|| match role {
            Folder::Trash => account.folders.trash.clone(),
            _ => account.folders.drafts.clone(),
        })
}

/// How a draft can be removed, given the server's capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// Mark it deleted and expunge exactly its UID.
    UidExpunge,
    /// Move it to the bin: without UIDPLUS, expunging would also remove any
    /// other mail marked deleted in the folder.
    MoveToTrash,
    /// Neither is safe: leave the old copy.
    Keep,
}

fn removal(uidplus: bool, can_move: bool) -> Removal {
    match (uidplus, can_move) {
        (true, _) => Removal::UidExpunge,
        (false, true) => Removal::MoveToTrash,
        (false, false) => Removal::Keep,
    }
}

/// Removes one draft. Refuses anything outside the drafts folder, and
/// leaves the draft when its folder's UIDs changed or the server offers no
/// safe way to remove just this one message.
async fn remove(
    session: &mut ImapSession,
    account: &Account,
    target: &ServerRef,
) -> Result<(), DraftError> {
    if target.role != Folder::Drafts {
        return Err(DraftError::NotADraft);
    }
    let capabilities = session.capabilities().await?;
    let how = removal(
        capabilities.has_str("UIDPLUS"),
        capabilities.has_str("MOVE"),
    );
    if how == Removal::Keep {
        eprintln!(
            "moth: {}: the server has neither UIDPLUS nor MOVE; keeping the old draft",
            account.name
        );
        return Ok(());
    }
    let trash = match how {
        Removal::MoveToTrash => Some(role_folder(session, account, Folder::Trash).await),
        _ => None,
    };
    let mailbox = session.select(&target.folder).await?;
    if mailbox.uid_validity != target.uidvalidity {
        // The UIDs changed; better leave a stale draft than delete the wrong
        // message.
        return Ok(());
    }
    let uid = target.uid.to_string();
    match trash {
        Some(trash) => session.uid_mv(&uid, &trash).await?,
        None => {
            let _: Vec<_> = session
                .uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
                .await?
                .try_collect()
                .await?;
            let _: Vec<_> = session.uid_expunge(&uid).await?.try_collect().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Folders, Security, Server};
    use crate::send::Attachment;

    fn account() -> Account {
        let server = Server {
            host: "h".into(),
            port: 993,
            security: Security::Tls,
        };
        Account {
            name: "iCloud".into(),
            address: "me@example.ch".into(),
            real_name: None,
            user_name: None,
            password_command: "true".into(),
            imap: server.clone(),
            smtp: server,
            folders: Folders::default(),
        }
    }

    #[test]
    fn draft_round_trip() {
        let draft = Draft {
            account: "iCloud".into(),
            to: "Zoe Keller <zoe@example.ch>, luca@example.ch".into(),
            cc: String::new(),
            subject: "Re: Climbing?".into(),
            body: "Yes!\n\n**see you**".into(),
            in_reply_to: Some("abc@example.ch".into()),
            attachments: vec![Attachment::new("a.txt".into(), b"hi".to_vec())],
        };
        let raw = draft.build_draft(&account()).unwrap().formatted();
        assert_eq!(parse("iCloud", &raw), draft);
    }

    #[test]
    fn empty_and_half_typed_drafts_can_be_saved() {
        let mut draft = Draft::new("iCloud");
        assert!(draft.build_draft(&account()).is_ok());
        draft.to = "zoe@".into();
        let raw = String::from_utf8(draft.build_draft(&account()).unwrap().formatted()).unwrap();
        assert!(raw.contains("To: zoe@"));
        assert!(draft.build(&account()).is_err(), "but it cannot be sent");
    }

    #[test]
    fn removal_never_expunges_without_uidplus() {
        assert_eq!(removal(true, true), Removal::UidExpunge);
        assert_eq!(removal(true, false), Removal::UidExpunge);
        assert_eq!(removal(false, true), Removal::MoveToTrash);
        assert_eq!(removal(false, false), Removal::Keep);
    }

    #[tokio::test]
    async fn only_drafts_are_discarded() {
        let inbox_mail = ServerRef {
            account: "iCloud".into(),
            role: Folder::Inbox,
            folder: "INBOX".into(),
            uidvalidity: Some(1),
            uid: 7,
        };
        // Refused before any connection is made.
        assert!(matches!(
            discard(&account(), &inbox_mail).await,
            Err(DraftError::NotADraft)
        ));
    }

    #[test]
    fn unsaved_drafts_go_to_a_local_file() {
        let dir = std::env::temp_dir().join(format!("moth-fallback-{}", std::process::id()));
        let draft = Draft {
            to: "zoe@example.ch".into(),
            subject: "Climbing".into(),
            body: "Saturday?".into(),
            attachments: vec![Attachment::new("a.txt".into(), b"hi".to_vec())],
            ..Draft::new("iCloud")
        };
        let first = write_fallback(&account(), &draft, &dir).unwrap();
        let second = write_fallback(&account(), &draft, &dir).unwrap();
        assert_ne!(first, second, "nothing is overwritten");
        let raw = std::fs::read(&first).unwrap();
        let back = parse("iCloud", &raw);
        assert_eq!(back.subject, "Climbing");
        assert_eq!(back.attachments.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

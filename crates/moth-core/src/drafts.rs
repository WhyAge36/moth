//! Drafts live in the account's drafts folder on the server, so they show up
//! on other devices too. Saving a changed draft replaces the old copy.

use futures::TryStreamExt;

use crate::config::Account;
use crate::imap::{self, ImapError, ImapSession};
use crate::model::Folder;
use crate::send::{Draft, SendError, attachments_of};
use crate::store::ServerRef;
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
}

/// Saves `draft` to the drafts folder and removes `replaces`, the copy it was
/// opened from, if any.
pub async fn save(
    account: &Account,
    draft: &Draft,
    replaces: Option<&ServerRef>,
) -> Result<(), DraftError> {
    let raw = draft.build_draft(account)?.formatted();
    let mut session = imap::connect(account).await?;
    let result = async {
        let folder = drafts_folder(&mut session, account).await;
        session
            .append(&folder, Some("(\\Draft \\Seen)"), None, &raw)
            .await?;
        if let Some(old) = replaces {
            remove(&mut session, old).await?;
        }
        Ok(())
    }
    .await;
    session.logout().await.ok();
    result
}

/// Deletes a draft for good (drafts do not go to the bin).
pub async fn discard(account: &Account, draft: &ServerRef) -> Result<(), DraftError> {
    let mut session = imap::connect(account).await?;
    let result = remove(&mut session, draft).await;
    session.logout().await.ok();
    result
}

/// Reads a saved draft back, with its attachments and reply reference.
pub async fn load(account: &Account, draft: &ServerRef) -> Result<Draft, DraftError> {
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
    session.logout().await.ok();
    result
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
    resolve_folders(session, account)
        .await
        .ok()
        .and_then(|f| f.into_iter().find(|(role, _)| *role == Folder::Drafts))
        .map(|(_, name)| name)
        .unwrap_or_else(|| account.folders.drafts.clone())
}

/// Marks one message deleted and expunges exactly that UID.
async fn remove(session: &mut ImapSession, target: &ServerRef) -> Result<(), DraftError> {
    let mailbox = session.select(&target.folder).await?;
    if mailbox.uid_validity != target.uidvalidity {
        // The UIDs changed; better leave a stale draft than delete the wrong
        // message.
        return Ok(());
    }
    let uid = target.uid.to_string();
    let _: Vec<_> = session
        .uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
        .await?
        .try_collect()
        .await?;
    let _: Vec<_> = session.uid_expunge(&uid).await?.try_collect().await?;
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
}

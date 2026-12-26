//! Changes the user makes (read, flag, delete), sent to the server.
//!
//! The UI applies a change to the store first, so it shows at once, and then
//! sends it here. Several actions go out over one connection.

use async_imap::error::Error as ProtoError;
use futures::TryStreamExt;

use crate::config::Account;
use crate::imap::{self, ImapError, ImapSession};
use crate::model::Folder;
use crate::store::ServerRef;
use crate::sync::{SyncError, resolve_folders};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Seen(bool),
    Flagged(bool),
    /// Move to the server's trash folder. Does nothing for mail already in
    /// trash: the server decides when trash is emptied.
    Delete,
    /// Move mail out of trash back to this folder (undo of a delete).
    Restore(Folder),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub target: ServerRef,
    pub change: Change,
}

#[derive(Debug, thiserror::Error)]
pub enum ActionError {
    #[error(transparent)]
    Imap(#[from] ImapError),
    #[error("IMAP: {0}")]
    Protocol(#[from] ProtoError),
    #[error(transparent)]
    Sync(#[from] SyncError),
    #[error("folder \"{0}\" changed on the server (UIDVALIDITY); sync first")]
    Stale(String),
    #[error("the server supports neither MOVE nor UIDPLUS, so Moth cannot delete safely")]
    CannotDelete,
}

/// Sends `actions` (all for `account`) in order over one connection.
pub async fn apply(account: &Account, actions: &[Action]) -> Result<(), ActionError> {
    if actions.is_empty() {
        return Ok(());
    }
    imap::within(imap::ACTION_TIMEOUT, "sending changes", async {
        let mut session = imap::connect(account).await?;
        let result = apply_in(&mut session, account, actions).await;
        imap::logout(session).await;
        result
    })
    .await
}

async fn apply_in(
    session: &mut ImapSession,
    account: &Account,
    actions: &[Action],
) -> Result<(), ActionError> {
    let capabilities = session.capabilities().await?;
    let can_move = capabilities.has_str("MOVE");
    let can_uid_expunge = capabilities.has_str("UIDPLUS");

    let moves = actions
        .iter()
        .any(|a| matches!(a.change, Change::Delete | Change::Restore(_)));
    let folders = if moves {
        resolve_folders(session, account).await?
    } else {
        Vec::new()
    };
    let folder_name = |role: Folder| {
        folders
            .iter()
            .find(|(r, _)| *r == role)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| match role {
                Folder::Sent => account.folders.sent.clone(),
                Folder::Trash => account.folders.trash.clone(),
                Folder::Drafts => account.folders.drafts.clone(),
                Folder::Inbox | Folder::Flagged => account.folders.inbox.clone(),
            })
    };

    let mut selected: Option<&str> = None;
    for action in actions {
        let target = &action.target;
        // Deleting from trash and restoring outside it do nothing.
        match action.change {
            Change::Delete if target.role == Folder::Trash => continue,
            Change::Restore(_) if target.role != Folder::Trash => continue,
            _ => {}
        }
        if selected != Some(target.folder.as_str()) {
            let mailbox = session.select(&target.folder).await?;
            if mailbox.uid_validity != target.uidvalidity {
                return Err(ActionError::Stale(target.folder.clone()));
            }
            selected = Some(&target.folder);
        }
        let uid = target.uid.to_string();
        match action.change {
            Change::Seen(on) => store_flag(session, &uid, on, "\\Seen").await?,
            Change::Flagged(on) => store_flag(session, &uid, on, "\\Flagged").await?,
            Change::Delete | Change::Restore(_) => {
                let destination = match action.change {
                    Change::Restore(role) => folder_name(role),
                    _ => folder_name(Folder::Trash),
                };
                if can_move {
                    session.uid_mv(&uid, &destination).await?;
                } else if can_uid_expunge {
                    // COPY, mark deleted, then expunge exactly this UID. A plain
                    // EXPUNGE would also remove other mail marked \Deleted.
                    session.uid_copy(&uid, &destination).await?;
                    store_flag(session, &uid, true, "\\Deleted").await?;
                    let _: Vec<_> = session.uid_expunge(&uid).await?.try_collect().await?;
                } else {
                    return Err(ActionError::CannotDelete);
                }
            }
        }
    }
    Ok(())
}

async fn store_flag(
    session: &mut ImapSession,
    uid: &str,
    on: bool,
    flag: &str,
) -> Result<(), ProtoError> {
    let sign = if on { '+' } else { '-' };
    let _: Vec<_> = session
        .uid_store(uid, format!("{sign}FLAGS.SILENT ({flag})"))
        .await?
        .try_collect()
        .await?;
    Ok(())
}

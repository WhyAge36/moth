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
    let mut session = imap::connect(account).await?;
    let result = apply_in(&mut session, account, actions).await;
    session.logout().await.ok();
    result
}

async fn apply_in(
    session: &mut ImapSession,
    account: &Account,
    actions: &[Action],
) -> Result<(), ActionError> {
    let capabilities = session.capabilities().await?;
    let can_move = capabilities.has_str("MOVE");
    let can_uid_expunge = capabilities.has_str("UIDPLUS");

    let trash = if actions.iter().any(|a| a.change == Change::Delete) {
        resolve_folders(session, account)
            .await?
            .into_iter()
            .find(|(role, _)| *role == Folder::Trash)
            .map(|(_, name)| name)
    } else {
        None
    };

    let mut selected: Option<&str> = None;
    for action in actions {
        let target = &action.target;
        if target.role == Folder::Trash && action.change == Change::Delete {
            continue;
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
            Change::Delete => {
                let trash = trash.as_deref().unwrap_or(&account.folders.trash);
                if can_move {
                    session.uid_mv(&uid, trash).await?;
                } else if can_uid_expunge {
                    // COPY, mark deleted, then expunge exactly this UID. A plain
                    // EXPUNGE would also remove other mail marked \Deleted.
                    session.uid_copy(&uid, trash).await?;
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

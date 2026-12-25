//! End-to-end check of server actions on a mail this test creates itself.
//! Appends a test mail to INBOX, then marks read/unread, flags/unflags and
//! deletes it, checking the server after each step. The mail ends in trash.
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example actions-test`
use futures::TryStreamExt;
use moth_core::actions::{self, Action, Change};
use moth_core::store::Store;
use moth_core::{Config, imap, sync};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let account = &config.accounts[0];
    let subject = format!("Moth action test {}", jiff::Timestamp::now().as_second());

    let mut session = imap::connect(account).await.unwrap();
    let raw = format!(
        "From: Moth <{a}>\r\nTo: {a}\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <{id}@moth.test>\r\n\r\nCreated by Moth's actions test. Safe to delete.\r\n",
        a = account.address,
        date = jiff::Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000"),
        id = jiff::Timestamp::now().as_millisecond(),
    );
    session
        .append("INBOX", None, None, raw.as_bytes())
        .await
        .unwrap();
    session.logout().await.ok();
    println!("appended \"{subject}\"");

    // Sync into a throwaway store and find the test mail there.
    let mut store = Store::open_in_memory().unwrap();
    sync::sync_account(account, &mut store, 1).await.unwrap();
    let message = store
        .messages()
        .unwrap()
        .into_iter()
        .find(|m| m.subject == subject)
        .expect("test mail synced");
    let target = store.locate(message.id).unwrap().unwrap();
    println!("found as UID {} in {}", target.uid, target.folder);

    let flags = |uid: u32| {
        let account = account.clone();
        async move {
            let mut s = imap::connect(&account).await.unwrap();
            s.examine("INBOX").await.unwrap();
            let fetches: Vec<_> = s
                .uid_fetch(uid.to_string(), "(FLAGS)")
                .await
                .unwrap()
                .try_collect()
                .await
                .unwrap();
            s.logout().await.ok();
            fetches
                .first()
                .map(|f| f.flags().map(|fl| format!("{fl:?}")).collect::<Vec<_>>())
        }
    };

    let step = |change| Action {
        target: target.clone(),
        change,
    };
    for (label, changes) in [
        (
            "read + flagged",
            vec![Change::Seen(true), Change::Flagged(true)],
        ),
        (
            "unread + unflagged",
            vec![Change::Seen(false), Change::Flagged(false)],
        ),
    ] {
        let batch: Vec<_> = changes.into_iter().map(step).collect();
        actions::apply(account, &batch).await.unwrap();
        println!("{label}: server flags {:?}", flags(target.uid).await);
    }

    actions::apply(account, &[step(Change::Delete)])
        .await
        .unwrap();
    println!(
        "deleted: still in INBOX = {}",
        flags(target.uid).await.is_some()
    );

    let mut s = imap::connect(account).await.unwrap();
    s.examine("Deleted Messages").await.unwrap();
    let found = s
        .uid_search(format!("SUBJECT \"{subject}\""))
        .await
        .unwrap();
    s.logout().await.ok();
    println!("in Deleted Messages: {}", !found.is_empty());

    // Undo: find it in trash through sync, restore it, delete it again.
    sync::sync_account(account, &mut store, 1).await.unwrap();
    let in_trash = store
        .messages()
        .unwrap()
        .into_iter()
        .find(|m| m.subject == subject && m.folder == moth_core::model::Folder::Trash)
        .expect("synced in trash");
    let trashed = store.locate(in_trash.id).unwrap().unwrap();
    actions::apply(
        account,
        &[Action {
            target: trashed,
            change: Change::Restore(moth_core::model::Folder::Inbox),
        }],
    )
    .await
    .unwrap();
    sync::sync_account(account, &mut store, 1).await.unwrap();
    let back = store
        .messages()
        .unwrap()
        .into_iter()
        .find(|m| m.subject == subject)
        .expect("still there");
    println!("restored: now in {:?}", back.folder);
    assert_eq!(back.folder, moth_core::model::Folder::Inbox);
    let again = store.locate(back.id).unwrap().unwrap();
    actions::apply(
        account,
        &[Action {
            target: again,
            change: Change::Delete,
        }],
    )
    .await
    .unwrap();
    println!("deleted again (left in the bin)");
}

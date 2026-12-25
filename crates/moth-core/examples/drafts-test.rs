//! End-to-end check of drafts on a draft this test creates itself: save,
//! find it through sync, load it back, replace it with an edit, discard it.
//! Nothing is left behind.
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example drafts-test`
use moth_core::model::Folder;
use moth_core::send::{Attachment, Draft};
use moth_core::store::Store;
use moth_core::{Config, drafts, sync};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let account = &config.accounts[0];
    let subject = format!("Moth draft test {}", jiff::Timestamp::now().as_second());

    let draft = Draft {
        to: "half typed@".into(),
        subject: subject.clone(),
        body: "Created by Moth's drafts test.\n\n**Safe to delete.**".into(),
        attachments: vec![Attachment::new("note.txt".into(), b"hello".to_vec())],
        ..Draft::new(&account.name)
    };
    drafts::save(account, &draft, None).await.unwrap();
    println!("saved \"{subject}\"");

    let find = |store: &Store, subject: &str| {
        store
            .messages()
            .unwrap()
            .into_iter()
            .filter(|m| m.folder == Folder::Drafts && m.subject == subject)
            .collect::<Vec<_>>()
    };
    let mut store = Store::open_in_memory().unwrap();
    sync::sync_account(account, &mut store, 1).await.unwrap();
    let found = find(&store, &subject);
    assert_eq!(found.len(), 1, "one draft on the server");
    assert_eq!(found[0].attachments, ["note.txt"]);
    let target = store.locate(found[0].id).unwrap().unwrap();
    println!("found in {} as UID {}", target.folder, target.uid);

    let loaded = drafts::load(account, &target).await.unwrap();
    assert_eq!(loaded.to, draft.to);
    assert_eq!(loaded.body, draft.body);
    assert_eq!(loaded.attachments, draft.attachments);
    println!("loaded back unchanged");

    let edited = Draft {
        subject: format!("{subject} edited"),
        ..loaded
    };
    drafts::save(account, &edited, Some(&target)).await.unwrap();
    sync::sync_account(account, &mut store, 1).await.unwrap();
    assert!(find(&store, &subject).is_empty(), "old copy replaced");
    let found = find(&store, &edited.subject);
    assert_eq!(found.len(), 1);
    println!("replaced by the edit");

    let target = store.locate(found[0].id).unwrap().unwrap();
    drafts::discard(account, &target).await.unwrap();
    sync::sync_account(account, &mut store, 1).await.unwrap();
    assert!(find(&store, &edited.subject).is_empty(), "discarded");
    println!("discarded; nothing left");
}

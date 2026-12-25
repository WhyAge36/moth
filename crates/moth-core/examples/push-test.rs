//! End-to-end check of push: watches the inbox, appends a test mail from a
//! second connection and expects a wake within seconds. The test mail is then
//! removed again (only its own UID is expunged).
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example push-test`
use std::time::{Duration, Instant};

use futures::TryStreamExt;
use moth_core::push::{Wake, Watcher};
use moth_core::{Config, imap};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let account = config.accounts[0].clone();
    let subject = format!("Moth push test {}", jiff::Timestamp::now().as_second());

    let mut watcher = Watcher::new(account.clone());
    let waiting = tokio::spawn(async move {
        let wake = watcher.next(Duration::from_secs(90)).await;
        (wake, Instant::now())
    });
    // Give the watcher time to connect and enter IDLE.
    tokio::time::sleep(Duration::from_secs(8)).await;

    let mut session = imap::connect(&account).await.unwrap();
    let raw = format!(
        "From: Moth <{a}>\r\nTo: {a}\r\nSubject: {subject}\r\nDate: {date}\r\n\r\nCreated by Moth's push test. Removed right away.\r\n",
        a = account.address,
        date = jiff::Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000"),
    );
    let appended = Instant::now();
    session
        .append("INBOX", Some("(\\Seen)"), None, raw.as_bytes())
        .await
        .unwrap();
    println!("appended \"{subject}\"");

    let (wake, at) = waiting.await.unwrap();
    println!(
        "watcher woke: {wake:?} after {:.1}s",
        (at - appended).as_secs_f32()
    );

    session.select("INBOX").await.unwrap();
    let uids = session
        .uid_search(format!("SUBJECT \"{subject}\""))
        .await
        .unwrap();
    for uid in uids {
        let uid = uid.to_string();
        let _: Vec<_> = session
            .uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let _: Vec<_> = session
            .uid_expunge(&uid)
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        println!("removed UID {uid}");
    }
    session.logout().await.ok();
    assert_eq!(wake, Wake::Changed);
}

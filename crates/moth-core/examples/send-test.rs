//! Sends a test mail from the first account to its own address, then checks
//! that it arrived in INBOX and that a copy was saved to the sent folder.
//! With `MOTH_SEND_TO=address` it goes there instead (only Sent is checked).
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example send-test`
use moth_core::send::{self, Draft};
use moth_core::{Config, imap};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let account = &config.accounts[0];
    let subject = format!("Moth send test {}", jiff::Timestamp::now().as_second());
    let to = std::env::var("MOTH_SEND_TO").unwrap_or_else(|_| account.address.clone());
    let elsewhere = to != account.address;
    let draft = Draft {
        account: account.name.clone(),
        to: to.clone(),
        subject: subject.clone(),
        body: "Sent by Moth's send test. Safe to delete.\n\nGrüsse, Moth".into(),
        ..Draft::default()
    };
    let sent = send::send(account, &draft)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    println!(
        "sent \"{subject}\" to {to}; copy error: {:?}",
        sent.copy_error
    );

    let mut session = imap::connect(account).await.unwrap();
    let folders: &[&str] = if elsewhere {
        &["Sent Messages"]
    } else {
        &["Sent Messages", "INBOX"]
    };
    for &folder in folders {
        let mut found = false;
        for _ in 0..10 {
            session.examine(folder).await.unwrap();
            if !session
                .uid_search(format!("SUBJECT \"{subject}\""))
                .await
                .unwrap()
                .is_empty()
            {
                found = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
        println!("in {folder}: {found}");
    }
    session.logout().await.ok();
}

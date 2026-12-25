//! Sends a test mail from the first account to its own address, then checks
//! that it arrived in INBOX and that a copy was saved to the sent folder.
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example send-test`
use moth_core::send::{self, Draft};
use moth_core::{Config, imap};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let account = &config.accounts[0];
    let subject = format!("Moth send test {}", jiff::Timestamp::now().as_second());
    let draft = Draft {
        account: account.name.clone(),
        to: account.address.clone(),
        subject: subject.clone(),
        body: "Sent by Moth's send test. Safe to delete.\n\nGrüsse, Moth".into(),
        ..Draft::default()
    };
    let sent = send::send(account, &draft)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    println!(
        "sent \"{subject}\" to {}; copy error: {:?}",
        account.address, sent.copy_error
    );

    let mut session = imap::connect(account).await.unwrap();
    for folder in ["Sent Messages", "INBOX"] {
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

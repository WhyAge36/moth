//! Logs in to each configured account and lists its folders.
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example imap-probe`
use futures::TryStreamExt;

#[tokio::main]
async fn main() {
    let path = moth_core::Config::default_path().expect("config path");
    let config = moth_core::Config::load(&path).unwrap_or_else(|e| panic!("{e}"));
    for account in &config.accounts {
        println!("== {}", account.name);
        let mut session = match moth_core::imap::connect(account).await {
            Ok(s) => s,
            Err(e) => {
                println!("   {e}");
                continue;
            }
        };
        println!("   logged in");
        let caps = session.capabilities().await.expect("capabilities");
        let wanted = [
            "IDLE",
            "CONDSTORE",
            "QRESYNC",
            "MOVE",
            "UIDPLUS",
            "SPECIAL-USE",
            "ESEARCH",
        ];
        let have: Vec<&str> = wanted
            .iter()
            .copied()
            .filter(|c| caps.has_str(*c))
            .collect();
        println!("   capabilities: {}", have.join(" "));
        let names: Vec<_> = session
            .list(Some(""), Some("*"))
            .await
            .expect("list")
            .try_collect()
            .await
            .expect("list");
        for name in &names {
            println!("   folder {:?} {:?}", name.name(), name.attributes());
        }
        let inbox = session.examine("INBOX").await.expect("examine");
        println!(
            "   INBOX: {} messages, uidvalidity {:?}",
            inbox.exists, inbox.uid_validity
        );
        session.logout().await.ok();
    }
}

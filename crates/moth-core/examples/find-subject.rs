//! Lists the folders that contain mail with the given subject text.
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example find-subject -- <text>`
use futures::TryStreamExt;
use moth_core::{Config, imap};

#[tokio::main]
async fn main() {
    let text = std::env::args().nth(1).expect("subject text");
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let mut session = imap::connect(&config.accounts[0]).await.unwrap();
    let names: Vec<_> = session
        .list(Some(""), Some("*"))
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    for name in names
        .iter()
        .map(|n| n.name().to_owned())
        .collect::<Vec<_>>()
    {
        if session.examine(&name).await.is_err() {
            continue;
        }
        let hits = session
            .uid_search(format!("SUBJECT \"{text}\""))
            .await
            .unwrap();
        if !hits.is_empty() {
            println!("{name}: {} message(s)", hits.len());
        }
    }
    session.logout().await.ok();
}

//! Says for each subject given whether a bounce mentioning it is in INBOX.
//! For debugging delivery.
use futures::TryStreamExt;
use moth_core::{Config, imap};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let mut s = imap::connect(&config.accounts[0]).await.unwrap();
    s.examine("INBOX").await.unwrap();
    let uids = s.uid_search("FROM \"mailer-daemon\"").await.unwrap();
    let set: Vec<String> = uids.iter().map(u32::to_string).collect();
    let mut bodies = Vec::new();
    if !set.is_empty() {
        let fetches: Vec<_> = s
            .uid_fetch(set.join(","), "BODY.PEEK[]")
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        bodies = fetches
            .iter()
            .filter_map(|f| f.body().map(|b| String::from_utf8_lossy(b).into_owned()))
            .collect();
    }
    s.logout().await.ok();
    for subject in std::env::args().skip(1) {
        let bounced = bodies
            .iter()
            .any(|b| b.contains(&format!("Subject: {subject}\r\n")));
        println!(
            "{subject}: {}",
            if bounced { "BOUNCED" } else { "no bounce" }
        );
    }
}

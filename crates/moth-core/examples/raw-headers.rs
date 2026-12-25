//! Prints the headers of the newest mail in a folder whose subject contains
//! a text: `raw-headers <folder> <subject part>`. For debugging delivery.
use futures::TryStreamExt;
use moth_core::{Config, imap};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let mut s = imap::connect(&config.accounts[0]).await.unwrap();
    s.examine(&args[0]).await.unwrap();
    let mut uids: Vec<u32> = s
        .uid_search(format!("SUBJECT \"{}\"", args[1]))
        .await
        .unwrap()
        .into_iter()
        .collect();
    uids.sort();
    let uid = uids.last().expect("found");
    let f: Vec<_> = s
        .uid_fetch(uid.to_string(), "BODY.PEEK[]")
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let raw = String::from_utf8_lossy(f[0].body().unwrap());
    let full = args.get(2).is_some();
    let end = if full {
        raw.len()
    } else {
        raw.find("\r\n\r\n").unwrap_or(raw.len())
    };
    println!("{}", &raw[..end]);
}

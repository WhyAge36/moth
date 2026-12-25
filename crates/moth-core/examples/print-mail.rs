//! Prints the message Moth would send for a sample draft.
use moth_core::Config;
use moth_core::send::Draft;

fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let account = &config.accounts[0];
    let draft = Draft {
        account: account.name.clone(),
        to: "someone@example.ch".into(),
        subject: "Kurze Frage".into(),
        body: "Hoi\n\nKommt das bei dir an?\n\nLiebe Grüsse\nJonas".into(),
        ..Draft::default()
    };
    let raw = draft.build(account).unwrap().formatted();
    print!("{}", String::from_utf8_lossy(&raw));
}

//! Syncs every configured account once and prints what changed.
//! `MOTH_CONFIG=moth.local.toml cargo run -p moth-core --example sync`
use moth_core::{Config, store::Store, sync};

#[tokio::main]
async fn main() {
    let config = Config::load(&Config::default_path().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let path = Store::default_path().unwrap();
    let mut store = Store::open(&path).unwrap_or_else(|e| panic!("{e}"));
    println!("store: {}", path.display());
    for account in &config.accounts {
        let start = std::time::Instant::now();
        match sync::sync_account(account, &mut store, config.settings.recent_days).await {
            Ok(reports) => {
                for r in reports {
                    println!(
                        "{} / {}: {} in range, {} new, {} removed",
                        account.name, r.server_name, r.total, r.fetched, r.removed
                    );
                }
                println!("{}: done in {:.1?}", account.name, start.elapsed());
            }
            Err(e) => println!("{}: {e}", account.name),
        }
    }
}

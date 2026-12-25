//! Validates a Moth config: `cargo run -p moth-core --example check-config [path]`.
fn main() {
    let path = match std::env::args_os().nth(1) {
        Some(p) => p.into(),
        None => moth_core::Config::default_path().expect("no config path"),
    };
    match moth_core::Config::load(&path) {
        Ok(config) => {
            for a in &config.accounts {
                println!(
                    "{}: {} via {}:{} / {}:{}",
                    a.name,
                    a.login(),
                    a.imap.host,
                    a.imap.port,
                    a.smtp.host,
                    a.smtp.port
                );
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

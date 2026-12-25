//! Moth's UI-independent core: configuration, the mail model, IMAP access,
//! the local store and sync.

pub mod config;

pub use config::{Account, Config, ConfigError};

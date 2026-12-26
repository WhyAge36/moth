//! Moth's UI-independent core: configuration, the mail model, IMAP access,
//! the local store and sync.

pub mod actions;
pub mod config;
pub mod drafts;
pub mod html;
pub mod imap;
pub mod model;
pub mod push;
pub mod send;
pub mod store;
pub mod sync;

pub use config::{Account, Config, ConfigError};

//! Push: one IDLE connection per account on its inbox, so new mail shows up
//! within seconds instead of at the next start.

use std::time::Duration;

use async_imap::extensions::idle::IdleResponse;

use crate::config::Account;
use crate::imap::{self, ImapSession};

/// Why [`Watcher::next`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// The server reported a change in the inbox, or the connection was
    /// (re)established and changes may have been missed meanwhile.
    Changed,
    /// Nothing happened for the whole timeout. Worth a sync anyway: IDLE
    /// only watches the inbox, not Sent, Drafts or the bin.
    Timeout,
}

pub struct Watcher {
    account: Account,
    session: Option<ImapSession>,
    /// Consecutive failures, for the backoff.
    failures: u32,
    /// The server does not support IDLE: poll instead.
    polling: bool,
}

impl Watcher {
    pub fn new(account: Account) -> Self {
        Self {
            account,
            session: None,
            failures: 0,
            polling: false,
        }
    }

    /// Waits until the inbox changes or `timeout` passes. Errors are retried
    /// with a growing pause (5 s up to 5 min); this only returns once there is
    /// something to report. Servers drop IDLE after 29 minutes, so keep
    /// `timeout` below that.
    pub async fn next(&mut self, timeout: Duration) -> Wake {
        loop {
            if self.polling {
                tokio::time::sleep(timeout).await;
                return Wake::Timeout;
            }
            let fresh = self.session.is_none();
            match self.wait(timeout).await {
                Ok(_) if fresh && self.failures > 0 => {
                    // Back after an outage: whatever happened is unknown.
                    self.failures = 0;
                    return Wake::Changed;
                }
                Ok(wake) => {
                    self.failures = 0;
                    return wake;
                }
                Err(e) => {
                    self.session = None;
                    self.failures += 1;
                    let pause = backoff(self.failures);
                    eprintln!(
                        "moth: {}: push: {e}; retrying in {}s",
                        self.account.name,
                        pause.as_secs()
                    );
                    tokio::time::sleep(pause).await;
                }
            }
        }
    }

    async fn wait(&mut self, timeout: Duration) -> Result<Wake, String> {
        let session = match self.session.take() {
            Some(session) => session,
            None => {
                let mut session = imap::connect(&self.account)
                    .await
                    .map_err(|e| e.to_string())?;
                let caps = session.capabilities().await.map_err(|e| e.to_string())?;
                if !caps.has_str("IDLE") {
                    eprintln!("moth: {}: no IDLE, polling instead", self.account.name);
                    self.polling = true;
                    session.logout().await.ok();
                    return Ok(Wake::Timeout);
                }
                session
                    .examine(&self.account.folders.inbox)
                    .await
                    .map_err(|e| e.to_string())?;
                session
            }
        };

        let mut idle = session.idle();
        idle.init().await.map_err(|e| e.to_string())?;
        let response = {
            // Dropping `_stop` would end the wait at once, so it lives until
            // the wait is over.
            let (wait, _stop) = idle.wait_with_timeout(timeout);
            wait.await.map_err(|e| e.to_string())?
        };
        self.session = Some(idle.done().await.map_err(|e| e.to_string())?);
        Ok(match response {
            IdleResponse::NewData(_) => Wake::Changed,
            IdleResponse::Timeout | IdleResponse::ManualInterrupt => Wake::Timeout,
        })
    }
}

fn backoff(failures: u32) -> Duration {
    Duration::from_secs((5u64 << failures.saturating_sub(1).min(6)).min(300))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let secs: Vec<_> = (1..=9).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(secs, [5, 10, 20, 40, 80, 160, 300, 300, 300]);
    }
}

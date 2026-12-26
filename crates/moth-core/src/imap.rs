//! IMAP connection: TLS, greeting and login, and the time limits every
//! server operation runs under, so a dead connection cannot hang Moth.

use std::sync::Arc;
use std::time::Duration;

use async_imap::{Client, Session};
use tokio::net::{TcpSocket, TcpStream};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, pki_types::ServerName};

use crate::config::{Account, ConfigError, Security};

pub type ImapSession = Session<TlsStream<TcpStream>>;

#[derive(Debug, thiserror::Error)]
pub enum ImapError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("account \"{0}\": STARTTLS for IMAP is not supported yet, use port 993 with tls")]
    StarttlsUnsupported(String),
    #[error("invalid server name {0}")]
    ServerName(String),
    #[error("connection to {host}:{port} failed: {source}")]
    Connect {
        host: String,
        port: u16,
        source: std::io::Error,
    },
    #[error("server closed the connection before greeting")]
    NoGreeting,
    #[error("login failed for account \"{account}\" (tried {tried}): {source}")]
    Login {
        account: String,
        tried: String,
        source: async_imap::error::Error,
    },
    #[error(transparent)]
    Imap(#[from] async_imap::error::Error),
    #[error("{what} timed out after {seconds} s")]
    Timeout { what: &'static str, seconds: u64 },
}

fn tls_connector() -> TlsConnector {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

/// Login names to try, in order. Some providers (iCloud) document the part
/// before the `@` as the IMAP login, with the full address as a fallback.
fn login_candidates(account: &Account) -> Vec<String> {
    let mut names = vec![account.login().to_owned()];
    if account.user_name.is_none()
        && let Some((local, _)) = account.address.split_once('@')
    {
        names.push(local.to_owned());
    }
    names
}

/// How long connecting may take: TCP, TLS, the greeting and the login, per
/// login name tried. The password command has its own limit.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// A whole sync of one account, from connecting to logging out. The first
/// sync downloads `recent_days` of mail, so this is generous.
pub const SYNC_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// A batch of flag changes and moves.
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(60);
/// Saving, loading or discarding a draft (with its attachments).
pub const DRAFT_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// Downloading a whole message for its attachments.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// Sending a mail over SMTP, attachments included.
pub const SEND_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// How long logging out may take before the connection is just dropped.
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(5);
/// Idle connections are probed after this long, so a dead peer (a laptop
/// that slept, a NAT that forgot the connection) is noticed.
const KEEPALIVE: Duration = Duration::from_secs(60);

/// Connects over implicit TLS and logs in.
pub async fn connect(account: &Account) -> Result<ImapSession, ImapError> {
    let server = &account.imap;
    if server.security == Security::Starttls {
        return Err(ImapError::StarttlsUnsupported(account.name.clone()));
    }
    let password = account.password().await?;
    let names = login_candidates(account);

    let mut last_error = None;
    for name in &names {
        let attempt = async {
            let tcp = tcp_connect(&server.host, server.port)
                .await
                .map_err(|source| ImapError::Connect {
                    host: server.host.clone(),
                    port: server.port,
                    source,
                })?;
            let domain = ServerName::try_from(server.host.clone())
                .map_err(|_| ImapError::ServerName(server.host.clone()))?;
            let tls = tls_connector()
                .connect(domain, tcp)
                .await
                .map_err(|source| ImapError::Connect {
                    host: server.host.clone(),
                    port: server.port,
                    source,
                })?;

            let mut client = Client::new(tls);
            client
                .read_response()
                .await
                .map_err(async_imap::error::Error::Io)?
                .ok_or(ImapError::NoGreeting)?;
            Ok::<_, ImapError>(client.login(name, &password).await.map_err(|(e, _)| e))
        };
        match within(CONNECT_TIMEOUT, "connecting", attempt).await? {
            Ok(session) => return Ok(session),
            Err(error) => last_error = Some(error),
        }
    }
    // The password may have changed: read it again next time.
    account.forget_password();
    Err(ImapError::Login {
        account: account.name.clone(),
        tried: names.join(", "),
        source: last_error.expect("at least one login candidate"),
    })
}

/// A TCP connection with keepalive on, trying each address of `host`.
async fn tcp_connect(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let mut last_error = None;
    for address in tokio::net::lookup_host((host, port)).await? {
        let socket = if address.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        socket.set_keepalive(true)?;
        match socket.connect(address).await {
            Ok(stream) => {
                set_keepalive_time(&stream);
                return Ok(stream);
            }
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "no address for host")
    }))
}

/// Shortens the idle time before keepalive probes start (two hours by
/// default on most systems). Best effort.
fn set_keepalive_time(stream: &TcpStream) {
    let socket = socket2::SockRef::from(stream);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(KEEPALIVE)
        .with_interval(Duration::from_secs(15));
    socket.set_tcp_keepalive(&keepalive).ok();
}

/// Runs `operation`, giving up with [`ImapError::Timeout`] after `limit`.
pub async fn within<T, E: From<ImapError>>(
    limit: Duration,
    what: &'static str,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    tokio::time::timeout(limit, operation)
        .await
        .unwrap_or_else(|_| {
            Err(ImapError::Timeout {
                what,
                seconds: limit.as_secs(),
            }
            .into())
        })
}

/// Logs out, but does not wait long for a server that does not answer.
pub async fn logout(mut session: ImapSession) {
    tokio::time::timeout(LOGOUT_TIMEOUT, session.logout())
        .await
        .ok();
}

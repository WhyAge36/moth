//! IMAP connection: TLS, greeting and login.

use std::sync::Arc;

use async_imap::{Client, Session};
use tokio::net::TcpStream;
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

/// Connects over implicit TLS and logs in.
pub async fn connect(account: &Account) -> Result<ImapSession, ImapError> {
    let server = &account.imap;
    if server.security == Security::Starttls {
        return Err(ImapError::StarttlsUnsupported(account.name.clone()));
    }
    let password = account.password()?;
    let names = login_candidates(account);

    let mut last_error = None;
    for name in &names {
        let tcp = TcpStream::connect((server.host.as_str(), server.port))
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

        match client.login(name, &password).await {
            Ok(session) => return Ok(session),
            Err((error, _client)) => last_error = Some(error),
        }
    }
    Err(ImapError::Login {
        account: account.name.clone(),
        tried: names.join(", "),
        source: last_error.expect("at least one login candidate"),
    })
}

//! Account login and session persistence.
//!
//! Crunchyroll sessions start from the `etp_rt` cookie of a logged-in browser.
//! The token lives only in the operating-system credential store; the device
//! identity needed to renew it is stored separately in `session.json`.

#[cfg(test)]
mod tests;

use std::fs;

use crunchyroll_rs::Crunchyroll;
use crunchyroll_rs::auth::{DeviceIdentifier, SessionToken};
use crunchyroll_rs::error::ErrorKind;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::config::atomic_write;
use crate::error::{Error, Result};
use crate::paths::AppPaths;

const SCHEMA_VERSION: u32 = 2;
const KEYRING_SERVICE: &str = "dev.jokelbaf.crunchydl";
const KEYRING_ACCOUNT: &str = "default";

#[derive(Deserialize)]
struct SchemaVersion {
    schema_version: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionMetadata {
    schema_version: u32,
    device_id: String,
    device_type: String,
    device_name: Option<String>,
}

impl SessionMetadata {
    fn new() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            device_id: uuid::Uuid::new_v4().to_string(),
            // Matches the web client that `crunchyroll-rs` signs in as.
            device_type: "Chrome on Windows".to_string(),
            device_name: None,
        }
    }

    fn device(&self) -> DeviceIdentifier {
        DeviceIdentifier {
            device_id: self.device_id.clone(),
            device_type: self.device_type.clone(),
            device_name: self.device_name.clone(),
        }
    }
}

/// Sign in with the `etp_rt` cookie of a browser logged in to Crunchyroll.
pub(crate) async fn login(paths: &AppPaths, input: &str) -> Result<Crunchyroll> {
    let token = normalize_token(input).ok_or(Error::InvalidToken)?;
    let metadata = login_metadata(paths);
    let client = authenticate(token, &metadata, Error::LoginFailed).await?;
    persist_session(paths, &client, &metadata).await?;
    Ok(client)
}

pub(crate) async fn restore(paths: &AppPaths) -> Result<Crunchyroll> {
    let metadata = load_metadata(paths)?.ok_or(Error::NotLoggedIn)?;
    let token = read_secret().await?;
    let client = authenticate(&token, &metadata, Error::SessionExpired).await?;
    persist_session(paths, &client, &metadata).await?;
    Ok(client)
}

pub(crate) async fn logout(paths: &AppPaths) -> Result<bool> {
    let deleted_secret = tokio::task::spawn_blocking(|| {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|_| Error::CredentialStore)?;
        match entry.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(_) => Err(Error::CredentialStore),
        }
    })
    .await
    .map_err(|_| Error::CredentialStore)??;
    let deleted_metadata = match fs::remove_file(&paths.session) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            return Err(Error::Filesystem {
                operation: "remove session metadata",
                path: paths.session.clone(),
            });
        }
    };
    Ok(deleted_secret || deleted_metadata)
}

/// Accept a bare token or a copied `etp_rt=...;` cookie pair.
fn normalize_token(input: &str) -> Option<&str> {
    let token = input.trim().trim_end_matches(';').trim_matches('"');
    let token = token.strip_prefix("etp_rt=").unwrap_or(token);
    // The token is sent as a cookie value, so anything outside this set would
    // corrupt the header instead of being rejected by the server.
    let valid = !token.is_empty()
        && token
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b',' | b';' | b'\\'));
    valid.then_some(token)
}

/// Exchange a token for a client, returning `rejection` only when Crunchyroll
/// itself refused it. Network, rate-limit, and service failures say nothing
/// about the token and are reported unchanged.
async fn authenticate(
    token: &str,
    metadata: &SessionMetadata,
    rejection: Error,
) -> Result<Crunchyroll> {
    Crunchyroll::builder()
        .login_with_etp_rt(token, metadata.device())
        .await
        .map_err(|error| match error.kind() {
            ErrorKind::Authentication => rejection,
            ErrorKind::Request {
                status: Some(status),
            } if matches!(status.as_u16(), 400 | 401 | 403) => rejection,
            _ => error.into(),
        })
}

async fn persist_session(
    paths: &AppPaths,
    client: &Crunchyroll,
    metadata: &SessionMetadata,
) -> Result<()> {
    let token = match client.session_token().await {
        SessionToken::EtpRt(token) => Zeroizing::new(token),
        SessionToken::RefreshToken(_) | SessionToken::Anonymous => return Err(Error::LoginFailed),
    };
    write_secret(token).await?;
    save_metadata(paths, metadata)
}

async fn read_secret() -> Result<Zeroizing<String>> {
    tokio::task::spawn_blocking(|| {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|_| Error::CredentialStore)?;
        entry
            .get_password()
            .map(Zeroizing::new)
            .map_err(|error| match error {
                keyring::Error::NoEntry => Error::NotLoggedIn,
                _ => Error::CredentialStore,
            })
    })
    .await
    .map_err(|_| Error::CredentialStore)?
}

async fn write_secret(secret: Zeroizing<String>) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|_| Error::CredentialStore)?;
        entry
            .set_password(secret.as_str())
            .map_err(|_| Error::CredentialStore)
    })
    .await
    .map_err(|_| Error::CredentialStore)?
}

/// Reuse the previous device identity so the account's device list does not
/// grow with every login. A session that cannot be read never blocks a login.
fn login_metadata(paths: &AppPaths) -> SessionMetadata {
    load_metadata(paths)
        .ok()
        .flatten()
        .unwrap_or_else(SessionMetadata::new)
}

fn load_metadata(paths: &AppPaths) -> Result<Option<SessionMetadata>> {
    let bytes = match fs::read(&paths.session) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(Error::Filesystem {
                operation: "read session metadata",
                path: paths.session.clone(),
            });
        }
    };
    let invalid = |message: &str| Error::InvalidConfig {
        path: paths.session.clone(),
        message: message.to_string(),
    };
    let SchemaVersion { schema_version } = serde_json::from_slice(&bytes)
        .map_err(|_| invalid("invalid session metadata; log in again"))?;
    match schema_version {
        // Older sessions belong to the removed email and password login.
        0..SCHEMA_VERSION => Err(Error::SessionExpired),
        SCHEMA_VERSION => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| invalid("invalid session metadata; log in again")),
        _ => Err(invalid("unsupported session schema; log in again")),
    }
}

fn save_metadata(paths: &AppPaths, metadata: &SessionMetadata) -> Result<()> {
    let document = serde_json::to_vec_pretty(metadata).map_err(|_| Error::Filesystem {
        operation: "serialize session metadata",
        path: paths.session.clone(),
    })?;
    atomic_write(&paths.session, &document)
}

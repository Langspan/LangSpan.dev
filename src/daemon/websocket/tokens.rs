//! WebSocket client tokens (issue #653): stored as SHA-256 digests in
//! owner-only `websocket-clients.json` and re-read on each handshake.

use crate::dashboard::{random_token, same};
use crate::fs::local;
use crate::ids::sha256;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const FILE: &str = "websocket-clients.json";
const MAX_FILE_BYTES: u64 = 16 * 1024;
const MAX_CLIENTS: usize = 32;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clients {
    clients: BTreeMap<String, String>,
}

fn digest(token: &str) -> String {
    sha256::hex(&sha256::digest(token.as_bytes()))
}

impl Clients {
    pub(crate) fn read(state_dir: &Path) -> Result<Self, crate::Error> {
        let path = state_dir.join(FILE);
        match local::read_private(&path, MAX_FILE_BYTES)? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                crate::text::newer_record(&path, &e)
                    .unwrap_or_else(|| {
                        format!("{FILE} in {} does not read: {e}", state_dir.display())
                    })
                    .into()
            }),
            None => Ok(Self::default()),
        }
    }

    /// Constant-time check across all stored digests.
    pub(crate) fn admits(&self, token: &str) -> bool {
        let offered = digest(token);
        self.clients
            .values()
            .fold(false, |found, known| found | same(known, &offered))
    }

    fn write(&self, state_dir: &Path) -> Result<(), crate::Error> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        local::replace_private(state_dir, FILE, &bytes)
    }

    #[cfg(test)]
    pub(crate) fn with(name: &str, token: &str) -> (Self, String) {
        let mut clients = Self::default();
        clients.clients.insert(name.into(), digest(token));
        (clients, token.into())
    }
}

fn check_name(name: &str) -> Result<(), crate::Error> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(format!(
            "a client name has 1 to 64 ASCII letters, digits, dots, underscores or hyphens, not {name:?}"
        )
        .into());
    }
    Ok(())
}

/// Issues a new token for `name`, replacing any prior one; only its digest is stored.
pub fn issue_token(state_dir: &Path, name: &str) -> Result<String, crate::Error> {
    check_name(name)?;
    let mut clients = Clients::read(state_dir)?;
    if !clients.clients.contains_key(name) && clients.clients.len() >= MAX_CLIENTS {
        return Err(format!(
            "{MAX_CLIENTS} WebSocket clients have tokens already; revoke one with `langspan websocket revoke NAME`"
        )
        .into());
    }
    let token = random_token()?;
    clients.clients.insert(name.into(), digest(&token));
    clients.write(state_dir)?;
    Ok(token)
}

/// Revokes `name`'s token, returning whether one existed.
pub fn revoke_token(state_dir: &Path, name: &str) -> Result<bool, crate::Error> {
    check_name(name)?;
    let mut clients = Clients::read(state_dir)?;
    let had = clients.clients.remove(name).is_some();
    if had {
        clients.write(state_dir)?;
    }
    Ok(had)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real owner-only file: the mode and the replace are what is checked.
    #[test]
    fn a_token_is_stored_only_as_a_digest_owner_only_and_stops_working_when_revoked() {
        let dir = std::env::temp_dir().join(format!("ls-ws-tokens-{}", std::process::id()));
        local::private_directory(&dir).unwrap();
        let token = issue_token(&dir, "web").unwrap();
        assert_eq!(token.len(), 64);
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains(&token), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(Clients::read(&dir).unwrap().admits(&token));
        assert!(!Clients::read(&dir).unwrap().admits("guess"));
        let again = issue_token(&dir, "web").unwrap();
        assert!(!Clients::read(&dir).unwrap().admits(&token), "replaced");
        assert!(revoke_token(&dir, "web").unwrap());
        assert!(!Clients::read(&dir).unwrap().admits(&again));
        assert!(!revoke_token(&dir, "web").unwrap());
        assert!(issue_token(&dir, "a b").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_client_file_from_a_newer_build_is_refused_naming_the_file() {
        let dir = std::env::temp_dir().join(format!("ls-ws-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        local::replace_private(&dir, FILE, br#"{"clients":{},"from_the_future":1}"#).unwrap();
        let (shown, unknown) = (dir.join(FILE).display().to_string(), "from_the_future");
        assert_eq!(
            Clients::read(&dir).unwrap_err().to_string(),
            format!(
                "{shown} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {shown} aside"
            )
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

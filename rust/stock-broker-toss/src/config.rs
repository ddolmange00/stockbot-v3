//! The Toss credential loader: two keys from one dedicated env file, read by
//! explicit path (AGENTS.md §4 — no process environment, no `.env` search).
//!
//! The rules are `stock-broker-view`'s (`env.rs`), so the same file the
//! read-only process loads is the file the live venue loads (STAGE-BOUNDARIES
//! §9-5 allows the live execd the broker view's Toss key):
//!
//! * the file holds **exactly** `TOSS_CLIENT_ID` and `TOSS_CLIENT_SECRET`; any
//!   other key (a KIS key, a trading flag, an account number) refuses the boot,
//!   so this process never carries another credential by accident;
//! * it is a regular file, not a link, at most 64 KiB; on Unix its mode is
//!   `0600`;
//! * a value may be quoted (`"…"`/`'…'`, taken verbatim); an unquoted value
//!   loses a whitespace-introduced `#` comment; a later line of the same key
//!   wins (the broker view's reading);
//! * values are never printed: they live in [`SecretString`], and every error
//!   names the file, a line and a key, never a value.
//!
//! (The broker view keeps its own copy of this loader; moving it here is the
//! follow-up that moves the broker view onto this crate.)

use std::path::Path;

use crate::error::TossError;
use crate::secret::SecretString;

/// The client id key.
pub const KEY_CLIENT_ID: &str = "TOSS_CLIENT_ID";
/// The client secret key.
pub const KEY_CLIENT_SECRET: &str = "TOSS_CLIENT_SECRET";
/// The largest env file read.
pub const MAX_ENV_BYTES: u64 = 65_536;

/// The client credentials of the OAuth2 Client Credentials Grant.
#[derive(Clone, Debug)]
pub struct TossCredentials {
    client_id: SecretString,
    client_secret: SecretString,
}

fn config(reason: String) -> TossError {
    TossError::Config { reason }
}

fn read_private(path: &Path) -> Result<Vec<u8>, TossError> {
    let label = path.display().to_string();
    let meta =
        std::fs::symlink_metadata(path).map_err(|e| config(format!("{label}: {}", e.kind())))?;
    if meta.file_type().is_symlink() {
        return Err(config(format!("{label} must not be a symbolic link")));
    }
    if !meta.is_file() {
        return Err(config(format!("{label} must be a regular file")));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o777 != 0o600 {
            return Err(config(format!("{label} must have mode 0600")));
        }
    }
    if meta.len() > MAX_ENV_BYTES {
        return Err(config(format!("{label} exceeds {MAX_ENV_BYTES} bytes")));
    }
    let bytes = std::fs::read(path).map_err(|e| config(format!("{label}: {}", e.kind())))?;
    if bytes.len() as u64 > MAX_ENV_BYTES {
        return Err(config(format!("{label} exceeds {MAX_ENV_BYTES} bytes")));
    }
    Ok(bytes)
}

/// Surrounding quotes taken verbatim; an unquoted value's whitespace-introduced
/// `#` comment dropped.
fn parse_value(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim();
    if let Some(quote) = raw.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &raw[1..];
        let Some(close) = rest.find(quote) else {
            return Err("unmatched opening quote in value");
        };
        let suffix = &rest[close + 1..];
        let trimmed = suffix.trim();
        let comment =
            suffix.chars().next().is_some_and(char::is_whitespace) && trimmed.starts_with('#');
        if !trimmed.is_empty() && !comment {
            return Err("unexpected text after closing quote");
        }
        return Ok(rest[..close].to_string());
    }
    let bytes = raw.as_bytes();
    let mut cut = raw.len();
    for index in 1..bytes.len() {
        if bytes[index] == b'#' && bytes[index - 1].is_ascii_whitespace() {
            cut = index - 1;
            break;
        }
    }
    Ok(raw[..cut].trim().to_string())
}

impl TossCredentials {
    /// Loads the dedicated env file at `env_file` and nothing else.
    ///
    /// # Errors
    ///
    /// [`TossError::Config`] for an unreadable, linked, oversized or
    /// world-readable file, a malformed line, an unexpected or missing key or a
    /// blank value — by file, line and key, never by value.
    pub fn load(env_file: &Path) -> Result<TossCredentials, TossError> {
        let bytes = read_private(env_file)?;
        let label = env_file.display().to_string();
        let text = String::from_utf8(bytes).map_err(|_| config(format!("{label} is not UTF-8")))?;
        TossCredentials::from_env_text(&label, &text)
    }

    /// Parses env text (`label` names it in errors).
    ///
    /// # Errors
    ///
    /// As [`TossCredentials::load`], for the text.
    pub fn from_env_text(label: &str, text: &str) -> Result<TossCredentials, TossError> {
        let mut id = None;
        let mut secret = None;
        let mut unexpected = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let stripped = line.trim();
            if stripped.is_empty() || stripped.starts_with('#') {
                continue;
            }
            let Some((key, raw)) = stripped.split_once('=') else {
                return Err(config(format!("{label}:{}: missing '='", index + 1)));
            };
            let key = key.trim();
            if key.is_empty() {
                return Err(config(format!("{label}:{}: empty key", index + 1)));
            }
            let value =
                parse_value(raw).map_err(|e| config(format!("{label}:{}: {e}", index + 1)))?;
            match key {
                KEY_CLIENT_ID => id = Some(value),
                KEY_CLIENT_SECRET => secret = Some(value),
                other => unexpected.push(other.to_string()),
            }
        }
        if !unexpected.is_empty() {
            unexpected.sort();
            unexpected.dedup();
            return Err(config(format!(
                "{label}: unexpected keys in the dedicated Toss env: {unexpected:?}"
            )));
        }
        let client_id = id
            .and_then(|v| SecretString::new(v.trim()))
            .ok_or_else(|| {
                config(format!(
                    "{label}: {KEY_CLIENT_ID} is required and must not be blank"
                ))
            })?;
        let client_secret = secret
            .and_then(|v| SecretString::new(v.trim()))
            .ok_or_else(|| {
                config(format!(
                    "{label}: {KEY_CLIENT_SECRET} is required and must not be blank"
                ))
            })?;
        Ok(TossCredentials {
            client_id,
            client_secret,
        })
    }

    /// Credentials from values already held (a test, or a caller that loaded
    /// them through another explicit-path loader).
    pub const fn from_secrets(
        client_id: SecretString,
        client_secret: SecretString,
    ) -> TossCredentials {
        TossCredentials {
            client_id,
            client_secret,
        }
    }

    /// `client_id`.
    pub const fn client_id(&self) -> &SecretString {
        &self.client_id
    }

    /// `client_secret`.
    pub const fn client_secret(&self) -> &SecretString {
        &self.client_secret
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_the_two_toss_keys_and_no_value_in_an_error() {
        let ok = TossCredentials::from_env_text(
            "t",
            "# c\nTOSS_CLIENT_ID=abc\nTOSS_CLIENT_SECRET=\"s#1\"  # note\n",
        )
        .expect("ok");
        assert_eq!(ok.client_id().expose(), "abc");
        assert_eq!(ok.client_secret().expose(), "s#1");
        assert!(!format!("{ok:?}").contains("abc"));
        let refused = TossCredentials::from_env_text(
            "t",
            "TOSS_CLIENT_ID=a\nTOSS_CLIENT_SECRET=b\nKIS_APP_KEY=zzz\n",
        )
        .expect_err("foreign key")
        .to_string();
        assert!(
            refused.contains("KIS_APP_KEY") && !refused.contains("zzz"),
            "{refused}"
        );
        let missing = TossCredentials::from_env_text("t", "TOSS_CLIENT_ID=a\n")
            .expect_err("missing")
            .to_string();
        assert!(missing.contains("TOSS_CLIENT_SECRET"), "{missing}");
        assert!(
            TossCredentials::from_env_text("t", "TOSS_CLIENT_ID=\nTOSS_CLIENT_SECRET=b\n").is_err()
        );
        assert!(TossCredentials::from_env_text("t", "TOSS_CLIENT_ID\n").is_err());
        let unquoted =
            TossCredentials::from_env_text("t", "TOSS_CLIENT_ID=a #c\nTOSS_CLIENT_SECRET=b#c\n")
                .expect("comments");
        assert_eq!(unquoted.client_id().expose(), "a");
        assert_eq!(unquoted.client_secret().expose(), "b#c");
    }

    #[test]
    fn load_reads_only_the_named_regular_file() {
        let dir = std::env::temp_dir().join(format!("sbt-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("toss.env");
        std::fs::write(&path, "TOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
        }
        let loaded = TossCredentials::load(&path).expect("load");
        assert_eq!(loaded.client_id().expose(), "id");
        assert!(TossCredentials::load(&dir).is_err(), "a directory");
        assert!(TossCredentials::load(&dir.join("absent.env")).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}

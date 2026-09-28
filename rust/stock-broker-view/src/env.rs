//! The Toss credentials: two keys from one dedicated env file and the local
//! pseudonymisation salt, both read by explicit path
//! (`scripts/sync_toss_positions.py::load_process_config`).
//!
//! * The env file must hold **exactly** `TOSS_CLIENT_ID` and
//!   `TOSS_CLIENT_SECRET` — any other key (a KIS key, a trading flag, an
//!   account number) refuses the boot, so this process can never carry a
//!   trading credential by accident (AGENTS §4).
//! * Each file must be a regular file, not a link, at most 64 KiB (the salt
//!   4 KiB, at least 16 bytes after trimming); on Unix it must be `0600`.
//! * Values are never printed: [`Secret`] redacts itself in `Debug`, and every
//!   error names a file and a key, never a value.

use std::fmt;
use std::path::Path;

/// A credential value. `Debug` prints `<redacted>`.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    /// Wraps a value received at run time (the OAuth token).
    pub(crate) fn from_value(value: &str) -> Secret {
        Secret(value.to_string())
    }

    /// The value, for the one request that sends it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// The loaded credentials.
#[derive(Clone, Debug)]
pub struct Credentials {
    /// `TOSS_CLIENT_ID`.
    pub client_id: Secret,
    /// `TOSS_CLIENT_SECRET`.
    pub client_secret: Secret,
    /// The pseudonymisation salt (redacted too).
    pub salt: SaltBytes,
}

/// The salt bytes. `Debug` prints the length only.
#[derive(Clone)]
pub struct SaltBytes(Vec<u8>);

impl SaltBytes {
    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SaltBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<salt {} bytes>", self.0.len())
    }
}

const ALLOWED: [&str; 2] = ["TOSS_CLIENT_ID", "TOSS_CLIENT_SECRET"];

fn read_private(path: &Path, label: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{label}: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{label} must not be a symbolic link"));
    }
    if !meta.is_file() {
        return Err(format!("{label} must be a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // (The Python loader also compares the owner with `os.getuid()`; this
        // crate has no libc binding, so on Unix only the mode is checked.)
        if meta.mode() & 0o777 != 0o600 {
            return Err(format!("{label} must have mode 0600"));
        }
    }
    if meta.len() > max_bytes {
        return Err(format!("{label} exceeds {max_bytes} bytes"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{label}: {e}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("{label} exceeds {max_bytes} bytes"));
    }
    Ok(bytes)
}

/// `_parse_env_value`: surrounding quotes taken verbatim, an unquoted value's
/// whitespace-introduced `#` comment dropped.
fn parse_value(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if let Some(quote) = raw.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &raw[1..];
        let Some(close) = rest.find(quote) else {
            return Err("unmatched opening quote in value".to_string());
        };
        let suffix = &rest[close + 1..];
        let trimmed = suffix.trim();
        let comment =
            suffix.chars().next().is_some_and(char::is_whitespace) && trimmed.starts_with('#');
        if !trimmed.is_empty() && !comment {
            return Err("unexpected text after closing quote".to_string());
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

/// `parse_env_text` restricted to the two Toss keys.
///
/// # Errors
///
/// A malformed line, an unexpected key, or a missing one — named by key and
/// line, never by value.
pub fn parse_toss_env(source: &str, text: &str) -> Result<(Secret, Secret), String> {
    let mut id = None;
    let mut secret = None;
    let mut unexpected = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let stripped = line.trim();
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        let Some((key, raw)) = stripped.split_once('=') else {
            return Err(format!("{source}:{}: missing '='", index + 1));
        };
        let key = key.trim();
        if key.is_empty() {
            return Err(format!("{source}:{}: empty key", index + 1));
        }
        let value = parse_value(raw).map_err(|e| format!("{source}:{}: {e}", index + 1))?;
        match key {
            "TOSS_CLIENT_ID" => id = Some(value),
            "TOSS_CLIENT_SECRET" => secret = Some(value),
            other => unexpected.push(other.to_string()),
        }
    }
    if !unexpected.is_empty() {
        unexpected.sort();
        unexpected.dedup();
        return Err(format!(
            "unexpected env keys in dedicated Toss env: {unexpected:?}"
        ));
    }
    let missing: Vec<&str> = ALLOWED
        .iter()
        .copied()
        .filter(|key| match *key {
            "TOSS_CLIENT_ID" => id.is_none(),
            _ => secret.is_none(),
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "missing required env keys in dedicated Toss env: {missing:?}"
        ));
    }
    let id = id.unwrap_or_default().trim().to_string();
    let secret = secret.unwrap_or_default().trim().to_string();
    if id.is_empty() || secret.is_empty() {
        return Err("Toss client credentials must be non-empty".to_string());
    }
    Ok((Secret(id), Secret(secret)))
}

/// Loads the credentials and the salt.
///
/// # Errors
///
/// Any refusal above, by file and key.
pub fn load(env_file: &Path, salt_file: &Path) -> Result<Credentials, String> {
    let env_bytes = read_private(env_file, "Toss env file", 65_536)?;
    let salt_bytes = read_private(salt_file, "Toss salt file", 4_096)?;
    let text = String::from_utf8(env_bytes)
        .map_err(|_| format!("Toss env file is not UTF-8: {}", env_file.display()))?;
    let (client_id, client_secret) = parse_toss_env(&env_file.display().to_string(), &text)?;
    let salt = trim_ascii_space(&salt_bytes).to_vec();
    if salt.len() < 16 {
        return Err("local salt must contain at least 16 bytes".to_string());
    }
    Ok(Credentials {
        client_id,
        client_secret,
        salt: SaltBytes(salt),
    })
}

/// `bytes.strip()`: ASCII whitespace at both ends.
fn trim_ascii_space(bytes: &[u8]) -> &[u8] {
    let is_space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = bytes
        .iter()
        .position(|b| !is_space(b))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !is_space(b))
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_toss_keys_are_accepted() {
        let (id, secret) =
            parse_toss_env("t", "# c\nTOSS_CLIENT_ID=abc\nTOSS_CLIENT_SECRET=\"s#1\"\n").unwrap();
        assert_eq!((id.expose(), secret.expose()), ("abc", "s#1"));
        assert_eq!(format!("{id:?}"), "<redacted>");
        let refused = parse_toss_env(
            "t",
            "TOSS_CLIENT_ID=a\nTOSS_CLIENT_SECRET=b\nKIS_APP_KEY=zzz\n",
        )
        .unwrap_err();
        assert!(refused.contains("KIS_APP_KEY") && !refused.contains("zzz"));
        assert!(
            parse_toss_env("t", "TOSS_CLIENT_ID=a\n")
                .unwrap_err()
                .contains("TOSS_CLIENT_SECRET")
        );
        assert_eq!(trim_ascii_space(b"  salt \n"), b"salt");
    }
}

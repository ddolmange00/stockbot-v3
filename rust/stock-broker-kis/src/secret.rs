//! A string that must never reach a log, an error or a summary.
//!
//! Same discipline as `stock-stream`'s `config::SecretString` (copied, not
//! shared: that crate belongs to another owner and holds no account): `Debug`
//! prints `<redacted>`, there is no `Display`, no `Serialize`, no `PartialEq`,
//! and the one accessor is named [`SecretString::expose`] so every call site
//! that lets a secret out is visible in review.

use std::fmt;

/// A non-blank secret.
#[derive(Clone)]
pub struct SecretString(String);

impl SecretString {
    /// Wraps a secret; `None` for a blank one (a blank credential is a
    /// misconfiguration, never a value).
    pub fn new(value: impl Into<String>) -> Option<SecretString> {
        let value = value.into();
        if value.trim().is_empty() {
            return None;
        }
        Some(SecretString(value))
    }

    /// The secret itself. Every call site is a place it can escape.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether two secrets hold the same bytes, without exposing either.
    pub fn same_as(&self, other: &SecretString) -> bool {
        self.0 == other.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_value_and_blank_is_refused() {
        let secret = SecretString::new("PSabc123-very-secret").expect("non-blank");
        let rendered = format!("{secret:?} {:?}", Some(&secret));
        assert!(!rendered.contains("PSabc123"));
        assert!(rendered.contains("<redacted>"));
        assert!(SecretString::new("   ").is_none());
        assert!(SecretString::new("").is_none());
    }
}

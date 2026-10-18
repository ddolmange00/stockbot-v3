//! The producer API keys of the desk's market-data axes (`--producer-env-file`, lead 6e
//! 2026-10-14): exactly [`PRODUCER_KEYS`] are read from the file the Python desk job reads
//! (`producer_settings`) — every other line, trading and account names included, is dropped
//! before its value is parsed ([`EnvFile::read_only`]). No value is printed: [`ProducerKeys`]
//! shows names only, and an axis without its key says which name is missing.

use std::fmt;
use std::path::Path;

use stock_stream::config::EnvFile;

/// The only names this process reads from the producer env file.
///
/// `FRED_API_KEY` is not one (2026-10-18): the FRED API terms forbid storing what it serves, and
/// the US brief no longer calls it (`us_market_brief`, module doc).
pub const PRODUCER_KEYS: [&str; 3] = ["NAVER_CLIENT_ID", "NAVER_CLIENT_SECRET", "FINNHUB_API_KEY"];

/// The producer keys of one run (a blank value is no key, as `settings.get(...) or None`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProducerKeys {
    values: [Option<String>; PRODUCER_KEYS.len()],
    /// Why there are none at all (`--producer-env-file` not given, unreadable).
    pub missing: Option<String>,
}

impl fmt::Debug for ProducerKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let present: Vec<&str> = PRODUCER_KEYS
            .iter()
            .zip(&self.values)
            .filter(|(_, value)| value.is_some())
            .map(|(name, _)| *name)
            .collect();
        f.debug_struct("ProducerKeys")
            .field("present", &present)
            .field("missing", &self.missing)
            .finish()
    }
}

impl ProducerKeys {
    /// No keys, and why.
    pub fn absent(why: impl Into<String>) -> ProducerKeys {
        ProducerKeys {
            values: Default::default(),
            missing: Some(why.into()),
        }
    }

    /// The keys of `path` (only [`PRODUCER_KEYS`]); an unreadable file is no keys with its
    /// reason (the error's code — never a line of the file).
    pub fn read(path: &Path) -> ProducerKeys {
        match EnvFile::read_only(path, &PRODUCER_KEYS) {
            Ok(env) => ProducerKeys::from_env(&env),
            Err(error) => {
                ProducerKeys::absent(format!("producer env file unreadable ({})", error.code()))
            }
        }
    }

    fn from_env(env: &EnvFile) -> ProducerKeys {
        let mut values: [Option<String>; PRODUCER_KEYS.len()] = Default::default();
        for (slot, name) in values.iter_mut().zip(PRODUCER_KEYS) {
            *slot = env
                .get(name)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
        }
        ProducerKeys {
            values,
            missing: None,
        }
    }

    /// The value of one of [`PRODUCER_KEYS`]; `None` for a missing or blank key (or a name not
    /// in the list — no other name is ever held).
    pub fn get(&self, name: &str) -> Option<&str> {
        PRODUCER_KEYS
            .iter()
            .position(|known| *known == name)
            .and_then(|at| self.values[at].as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the four names are held: a file that also carries trading and account names yields
    /// the producer keys, and no other value appears in the keys, their `Debug` or a lookup.
    #[test]
    fn only_the_three_producer_names_are_read() {
        let dir = std::env::temp_dir().join(format!(
            "stock-host-producer-keys-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("producer.env");
        std::fs::write(
            &path,
            "# producer\nKIS_APP_KEY=trading-app-key-value\nKIS_ACCOUNT_NO=12345678-01\n\
             NAVER_CLIENT_ID=naver-id-value\nNAVER_CLIENT_SECRET='naver secret value'\n\
             export DART_API_KEY=dart-key-value # comment\nFINNHUB_API_KEY=\n\
             FRED_API_KEY=fred-key-value\n\
             KIS_APP_SECRET=\"trading-secret-value\"\nthis line is not a pair\n",
        )
        .expect("env file");
        let keys = ProducerKeys::read(&path);
        assert_eq!(keys.get("NAVER_CLIENT_ID"), Some("naver-id-value"));
        assert_eq!(keys.get("NAVER_CLIENT_SECRET"), Some("naver secret value"));
        assert_eq!(
            keys.get("DART_API_KEY"),
            None,
            "kr_earnings reads the lake: DART is no producer key of this process"
        );
        assert_eq!(keys.get("FINNHUB_API_KEY"), None, "blank = no key");
        assert_eq!(
            keys.get("FRED_API_KEY"),
            None,
            "the US brief no longer calls FRED: its key is never held"
        );
        assert_eq!(
            keys.get("KIS_APP_KEY"),
            None,
            "a name outside the list is never held"
        );
        let env = EnvFile::read_only(&path, &PRODUCER_KEYS).expect("read");
        assert_eq!(
            env.keys(),
            ["FINNHUB_API_KEY", "NAVER_CLIENT_ID", "NAVER_CLIENT_SECRET"]
        );
        let shown = format!("{keys:?} {env:?}");
        for secret in [
            "trading-app-key-value",
            "12345678-01",
            "trading-secret-value",
            "naver-id-value",
            "naver secret value",
            "dart-key-value",
            "fred-key-value",
        ] {
            assert!(!shown.contains(secret), "{secret} leaked into {shown}");
        }
        assert!(
            ProducerKeys::read(&dir.join("absent.env"))
                .missing
                .is_some()
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}

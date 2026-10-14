//! Credentials, endpoints and the boot guard.
//!
//! # Secret discipline
//!
//! [`SecretString`] is the only container for an app key, an app secret or an
//! approval key. Its `Debug` prints `<redacted>`, it has no `Display`, no
//! `Serialize` and no `PartialEq`, and the single accessor is named
//! [`SecretString::expose`] so a call site that leaks one is visible in review.
//! Nothing in this crate formats a secret into an error, a log line or a
//! snapshot.
//!
//! # Two credential namespaces
//!
//! `KIS_QUOTE_*` is read **first**. It is the quote-split namespace of
//! `.claude/rules/security.md` P2-6: an account-less, quote-only second app key
//! that `stockbot/shared/kis/config.py::KisQuoteOnlyConfig` already builds from
//! the same four variables. Reading it lets the collector share `env/trade.env`
//! with the trade runner without ever touching the runner's own credential, and
//! the rules are that file's, verbatim: once `KIS_QUOTE_APP_KEY` is set,
//! `KIS_QUOTE_APP_SECRET`, `KIS_QUOTE_ENV` and a matching `KIS_QUOTE_BASE_URL`
//! are all required (a half-configured split is an operator error, not a
//! fallback), and any account or trading variable **inside that namespace** is
//! a boot refusal.
//!
//! Only when `KIS_QUOTE_APP_KEY` is absent does the loader fall back to the
//! main `KIS_*` namespace, and there the guard is stricter still: any account
//! variable anywhere in the file, a truthy `ENABLE_TRADING` or a non-blank
//! `CONFIRM_LIVE_TRADING` refuses the boot, because that file belongs to an
//! order-capable process.
//!
//! # Boot guard
//!
//! Same env/URL consistency as
//! `stockbot/shared/utils/env_loader.py::TraderEnvGuard` (`KIS_ENV` is `paper`
//! or `prod`; the base URL must match it) plus the `KisQuoteOnlyConfig`
//! principle: [`StreamCredentials`] has **no account field at all**, so even a
//! bypassed guard could not place an order with it.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use chrono::{NaiveDate, TimeZone};
use stock_data::calendar::session::{SessionHours, market_tz};
use stock_domain::market::MarketId;

use crate::error::StreamError;

/// KIS production REST host (canonical form).
pub const KIS_PROD_REST: &str = "https://openapi.koreainvestment.com:9443";
/// KIS paper REST host (canonical form).
pub const KIS_PAPER_REST: &str = "https://openapivts.koreainvestment.com:29443";
/// KIS production realtime websocket endpoint.
pub const KIS_PROD_WS: &str = "ws://ops.koreainvestment.com:21000";
/// KIS paper realtime websocket endpoint.
pub const KIS_PAPER_WS: &str = "ws://ops.koreainvestment.com:31000";

/// Accepted spellings of the production REST host, mirroring
/// `env_loader.KIS_PROD_URLS`.
const PROD_REST_URLS: [&str; 2] = [KIS_PROD_REST, "https://openapi.koreainvestment.com"];
/// Accepted spellings of the paper REST host, mirroring
/// `env_loader.KIS_PAPER_URLS`.
const PAPER_REST_URLS: [&str; 2] = [KIS_PAPER_REST, "https://openapivts.koreainvestment.com"];

/// Suffixes that make a process order-capable, or that only exist because one
/// is. Matched case-insensitively **and as a suffix**, so `enable_trading` and
/// `V3_ENABLE_TRADING` trip the same guard as `ENABLE_TRADING`.
const ORDER_CAPABLE_SUFFIXES: [&str; 2] = ["ENABLE_TRADING", "CONFIRM_LIVE_TRADING"];

/// Prefix of the quote-split namespace (`.claude/rules/security.md` P2-6).
const QUOTE_PREFIX: &str = "KIS_QUOTE_";

/// Variables that would make the quote credential tradable. Same list as
/// `stockbot/shared/kis/config.py`, including the raw KIS spellings.
const QUOTE_FORBIDDEN: [&str; 5] = [
    "KIS_QUOTE_ACCOUNT_NO",
    "KIS_QUOTE_ACCOUNT_PD",
    "KIS_QUOTE_ENABLE_TRADING",
    "KIS_QUOTE_CANO",
    "KIS_QUOTE_ACNT_PRDT_CD",
];

/// Prefix of the second quote-only key (SB-42, owner decision e 2026-10-12,
/// lead 46): both KIS keys of the owner's account are quote and data only, and
/// the second one gives the collector a second websocket and a second REST
/// budget. Account-less like [`QUOTE_PREFIX`], guarded the same way, never a
/// fallback for the first.
const QUOTE2_PREFIX: &str = "KIS_QUOTE_2_";

/// [`QUOTE_FORBIDDEN`] for the second key.
const QUOTE2_FORBIDDEN: [&str; 5] = [
    "KIS_QUOTE_2_ACCOUNT_NO",
    "KIS_QUOTE_2_ACCOUNT_PD",
    "KIS_QUOTE_2_ENABLE_TRADING",
    "KIS_QUOTE_2_CANO",
    "KIS_QUOTE_2_ACNT_PRDT_CD",
];

/// Recognised true tokens, matching `env_loader.Settings.get_bool`.
fn is_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_uppercase().as_str(),
        "1" | "TRUE" | "YES" | "ON"
    )
}

/// Substring that marks an account-bearing env key (`KIS_ACCOUNT_NO`,
/// `KIS_QUOTE_ACCOUNT_NO`, `ACCOUNT_PRODUCT_CODE`, ...). Matched as a substring
/// rather than a fixed list so a renamed account variable still trips the guard.
const ACCOUNT_KEY_MARKER: &str = "ACCOUNT";

/// A string whose content must never reach a log, an error or a snapshot.
#[derive(Clone)]
pub struct SecretString(String);

impl SecretString {
    /// Wraps a secret, refusing a blank one: an empty credential is a
    /// misconfiguration that would otherwise fail much later, at the provider.
    pub fn new(value: impl Into<String>) -> Result<SecretString, StreamError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(StreamError::Config {
                field: "secret",
                reason: "must not be blank".to_string(),
            });
        }
        Ok(SecretString(value))
    }

    /// The secret itself. Every call site is a place a credential can escape;
    /// there are exactly three in this crate (the approval POST body and the
    /// subscribe payload builder).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

/// Which KIS environment the process talks to.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum KisEnv {
    /// Paper (모의투자).
    Paper,
    /// Production. Read-only here: this crate has no order path.
    Prod,
}

impl KisEnv {
    /// Parses `paper` / `prod`, case-insensitively. Anything else is refused
    /// rather than defaulted — a typo must not silently select production.
    pub fn parse(raw: &str) -> Result<KisEnv, StreamError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "PAPER" => Ok(KisEnv::Paper),
            "PROD" => Ok(KisEnv::Prod),
            other => Err(StreamError::BootRefused {
                reason: format!("KIS_ENV must be 'paper' or 'prod', got {other:?}"),
            }),
        }
    }

    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            KisEnv::Paper => "paper",
            KisEnv::Prod => "prod",
        }
    }

    /// REST host the approval exchange runs against.
    pub const fn rest_base(self) -> &'static str {
        match self {
            KisEnv::Paper => KIS_PAPER_REST,
            KisEnv::Prod => KIS_PROD_REST,
        }
    }

    /// Realtime websocket endpoint.
    pub const fn ws_url(self) -> &'static str {
        match self {
            KisEnv::Paper => KIS_PAPER_WS,
            KisEnv::Prod => KIS_PROD_WS,
        }
    }

    /// Refuses a `KIS_BASE_URL` that belongs to the other environment.
    ///
    /// A paper env pointed at the production host (or the reverse) is the
    /// configuration that sends paper intent to a live account, so it fails the
    /// boot instead of being corrected.
    pub fn check_base_url(self, base_url: &str) -> Result<(), StreamError> {
        let trimmed = base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Ok(());
        }
        let is_prod = PROD_REST_URLS.contains(&trimmed);
        let is_paper = PAPER_REST_URLS.contains(&trimmed);
        if !is_prod && !is_paper {
            return Err(StreamError::BootRefused {
                reason: format!(
                    "KIS_BASE_URL {trimmed:?} is neither a KIS paper nor a KIS prod host"
                ),
            });
        }
        match self {
            KisEnv::Prod if !is_prod => Err(StreamError::BootRefused {
                reason: format!("KIS_ENV=prod but KIS_BASE_URL looks like paper: {trimmed:?}"),
            }),
            KisEnv::Paper if !is_paper => Err(StreamError::BootRefused {
                reason: format!("KIS_ENV=paper but KIS_BASE_URL looks like prod: {trimmed:?}"),
            }),
            _ => Ok(()),
        }
    }
}

/// A parsed env file: keys and values, with the path kept for error messages.
///
/// Values are held verbatim and are never logged. The parser follows the same
/// conventions as `stockbot/shared/utils/env_loader.py`: `KEY=VALUE`, `#`
/// comment lines, a whitespace-introduced inline comment on unquoted values,
/// and matching surrounding quotes taken verbatim.
pub struct EnvFile {
    path: String,
    entries: BTreeMap<String, String>,
}

/// Keys only. An env file holds app secrets, so a derived `Debug` would put
/// every one of them into the first `{:?}` a caller writes.
impl fmt::Debug for EnvFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvFile")
            .field("path", &self.path)
            .field("keys", &self.entries.keys().collect::<Vec<_>>())
            .field("values", &"<redacted>")
            .finish()
    }
}

impl EnvFile {
    /// Reads and parses a file.
    pub fn read(path: &Path) -> Result<EnvFile, StreamError> {
        let text = std::fs::read_to_string(path).map_err(|err| StreamError::Io {
            path: path.display().to_string(),
            kind: err.kind().to_string(),
        })?;
        EnvFile::parse(&path.display().to_string(), &text)
    }

    /// Parses already-read text. Split out so the golden tests never touch a
    /// real env file.
    pub fn parse(path: &str, text: &str) -> Result<EnvFile, StreamError> {
        let mut entries = BTreeMap::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let Some((key, value)) = line.split_once('=') else {
                return Err(StreamError::EnvFile {
                    path: path.to_string(),
                    line: line_no,
                    reason: "expected KEY=VALUE".to_string(),
                });
            };
            let key = key.trim().to_string();
            if key.is_empty() {
                return Err(StreamError::EnvFile {
                    path: path.to_string(),
                    line: line_no,
                    reason: "blank key".to_string(),
                });
            }
            let value = parse_value(value).map_err(|reason| StreamError::EnvFile {
                path: path.to_string(),
                line: line_no,
                reason,
            })?;
            entries.insert(key, value);
        }
        Ok(EnvFile {
            path: path.to_string(),
            entries,
        })
    }

    /// Reads a file keeping only the keys in `allow`. Every other line is dropped before its
    /// value is parsed, so no other name's value is held — a producer process that needs a few
    /// non-trading keys of a file that also holds trading and account names (the desk's
    /// market-data axes, `stock_host::desk_collect`). A malformed line is refused as by
    /// [`EnvFile::read`] only when its key is allowed; any other line is never looked at past its
    /// key.
    ///
    /// # Errors
    ///
    /// The file cannot be read; an allowed key's line is malformed.
    pub fn read_only(path: &Path, allow: &[&str]) -> Result<EnvFile, StreamError> {
        use std::io::BufRead;
        let shown = path.display().to_string();
        let io = |err: std::io::Error| StreamError::Io {
            path: shown.clone(),
            kind: err.kind().to_string(),
        };
        let file = std::fs::File::open(path).map_err(io)?;
        let mut entries = BTreeMap::new();
        for (index, line) in std::io::BufReader::new(file).lines().enumerate() {
            let raw_line = line.map_err(io)?;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if !allow.contains(&key) {
                continue;
            }
            let value = parse_value(value).map_err(|reason| StreamError::EnvFile {
                path: shown.clone(),
                line: index + 1,
                reason,
            })?;
            entries.insert(key.to_string(), value);
        }
        Ok(EnvFile {
            path: shown,
            entries,
        })
    }

    /// Path this file came from.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Value of a key, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    /// Keys, sorted. Values are deliberately not exposed in bulk.
    pub fn keys(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    fn require(&self, key: &str) -> Result<&str, StreamError> {
        match self.get(key) {
            Some(value) if !value.trim().is_empty() => Ok(value),
            _ => Err(StreamError::EnvMissing {
                path: self.path.clone(),
                key: key.to_string(),
            }),
        }
    }
}

/// Parses the right-hand side of a `KEY=VALUE` line.
fn parse_value(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if let Some(quote) = raw.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &raw[quote.len_utf8()..];
        let Some(close) = rest.find(quote) else {
            return Err("unmatched opening quote in value".to_string());
        };
        let suffix = &rest[close + quote.len_utf8()..];
        let trimmed_suffix = suffix.trim();
        let comment_follows = suffix.chars().next().is_some_and(char::is_whitespace)
            && trimmed_suffix.starts_with('#');
        if !trimmed_suffix.is_empty() && !comment_follows {
            return Err("unexpected text after closing quote".to_string());
        }
        return Ok(rest[..close].to_string());
    }
    // An inline comment on an unquoted value is whitespace followed by `#`; a
    // `#` with no preceding whitespace stays, because secrets may contain one.
    let mut cut = raw.len();
    let bytes = raw.as_bytes();
    for index in 1..bytes.len() {
        if bytes[index] == b'#' && bytes[index - 1].is_ascii_whitespace() {
            cut = index - 1;
            break;
        }
    }
    Ok(raw[..cut].trim().to_string())
}

/// Which env namespace a credential was read from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CredentialNamespace {
    /// `KIS_QUOTE_*` — the account-less quote-split key (P2-6).
    Quote,
    /// `KIS_*` — the main key, only when no quote split is configured.
    Main,
    /// `KIS_QUOTE_2_*` — the second account-less quote key (SB-42).
    Quote2,
}

impl CredentialNamespace {
    /// Contract string for logs.
    pub const fn code(self) -> &'static str {
        match self {
            CredentialNamespace::Quote => "KIS_QUOTE_*",
            CredentialNamespace::Main => "KIS_*",
            CredentialNamespace::Quote2 => "KIS_QUOTE_2_*",
        }
    }
}

/// The credentials this process may hold: an environment and one read-only
/// app key pair. **There is no account field**, so a balance query or an order
/// is not expressible with this type.
#[derive(Debug)]
pub struct StreamCredentials {
    namespace: CredentialNamespace,
    env: KisEnv,
    app_key: SecretString,
    app_secret: SecretString,
    rest_base: String,
    ws_url: String,
}

impl StreamCredentials {
    /// Applies the boot guard and extracts the credentials.
    ///
    /// `KIS_QUOTE_*` wins when it is configured; see the module docs for why the
    /// two namespaces are guarded differently.
    pub fn from_env_file(file: &EnvFile) -> Result<StreamCredentials, StreamError> {
        match file.get("KIS_QUOTE_APP_KEY") {
            Some(value) if !value.trim().is_empty() => {
                StreamCredentials::from_quote_namespace(file)
            }
            _ => StreamCredentials::from_main_namespace(file),
        }
    }

    /// Which namespace the credential came from.
    pub const fn namespace(&self) -> CredentialNamespace {
        self.namespace
    }

    /// Every credential the collector holds: the first ([`Self::from_env_file`])
    /// and, when `KIS_QUOTE_2_*` is configured, the second (SB-42). The second
    /// is guarded as the first quote key is — the four variables all required,
    /// no account or trading variable in its namespace — and it is refused when
    /// it is the first one's app key again: two sockets on one key would contend
    /// for one subscription allowance.
    pub fn all_from_env_file(file: &EnvFile) -> Result<Vec<StreamCredentials>, StreamError> {
        let first = StreamCredentials::from_env_file(file)?;
        let Some(second) = StreamCredentials::second_from_env_file(file)? else {
            return Ok(vec![first]);
        };
        if second.app_key.expose() == first.app_key.expose() {
            return Err(StreamError::BootRefused {
                reason: format!(
                    "{QUOTE2_PREFIX}APP_KEY is the {} key again; the second key must be another \
                     app key",
                    first.namespace.code()
                ),
            });
        }
        if second.env != first.env {
            return Err(StreamError::BootRefused {
                reason: format!(
                    "{QUOTE2_PREFIX}ENV={} but the first key is {}: one collector, one environment",
                    second.env.code(),
                    first.env.code()
                ),
            });
        }
        Ok(vec![first, second])
    }

    /// The second quote key, `None` when its namespace holds nothing.
    fn second_from_env_file(file: &EnvFile) -> Result<Option<StreamCredentials>, StreamError> {
        let in_namespace: Vec<&str> = file
            .keys()
            .into_iter()
            .filter(|key| key.to_ascii_uppercase().starts_with(QUOTE2_PREFIX))
            .collect();
        if in_namespace.is_empty() {
            return Ok(None);
        }
        for forbidden in QUOTE2_FORBIDDEN {
            if file.get(forbidden).is_some() {
                return Err(StreamError::BootRefused {
                    reason: format!(
                        "the {QUOTE2_PREFIX}* namespace is quote-only; {forbidden} must not be set"
                    ),
                });
            }
        }
        let strays: Vec<&str> = in_namespace
            .iter()
            .copied()
            .filter(|key| {
                let upper = key.to_ascii_uppercase();
                upper.contains(ACCOUNT_KEY_MARKER)
                    || ORDER_CAPABLE_SUFFIXES
                        .iter()
                        .any(|suffix| upper.ends_with(suffix))
            })
            .collect();
        if !strays.is_empty() {
            return Err(StreamError::BootRefused {
                reason: format!(
                    "the {QUOTE2_PREFIX}* namespace is quote-only and must hold no account or \
                     trading variable: {}",
                    strays.join(", ")
                ),
            });
        }
        // A namespace with any variable is a configured key: a half one is an
        // operator error, never a quiet single-key run.
        let env = KisEnv::parse(file.require("KIS_QUOTE_2_ENV")?)?;
        let base_url = file.require("KIS_QUOTE_2_BASE_URL")?;
        env.check_base_url(base_url)?;
        let app_key = SecretString::new(file.require("KIS_QUOTE_2_APP_KEY")?)?;
        let app_secret = SecretString::new(file.require("KIS_QUOTE_2_APP_SECRET")?)?;
        Ok(Some(StreamCredentials {
            namespace: CredentialNamespace::Quote2,
            env,
            app_key,
            app_secret,
            rest_base: env.rest_base().to_string(),
            ws_url: env.ws_url().to_string(),
        }))
    }

    fn from_quote_namespace(file: &EnvFile) -> Result<StreamCredentials, StreamError> {
        for forbidden in QUOTE_FORBIDDEN {
            if file.get(forbidden).is_some() {
                return Err(StreamError::BootRefused {
                    reason: format!(
                        "the {QUOTE_PREFIX}* namespace is quote-only; {forbidden} must not be set"
                    ),
                });
            }
        }
        // Belt and braces for a renamed account variable inside the namespace.
        let strays: Vec<&str> = file
            .keys()
            .into_iter()
            .filter(|key| {
                let upper = key.to_ascii_uppercase();
                upper.starts_with(QUOTE_PREFIX)
                    && (upper.contains(ACCOUNT_KEY_MARKER)
                        || ORDER_CAPABLE_SUFFIXES
                            .iter()
                            .any(|suffix| upper.ends_with(suffix)))
            })
            .collect();
        if !strays.is_empty() {
            return Err(StreamError::BootRefused {
                reason: format!(
                    "the {QUOTE_PREFIX}* namespace is quote-only and must hold no account or \
                     trading variable: {}",
                    strays.join(", ")
                ),
            });
        }

        let env = KisEnv::parse(file.require("KIS_QUOTE_ENV")?)?;
        // Required here, unlike the main namespace: a half-configured split is
        // an operator error worth a loud boot failure (config.py, P2-6).
        let base_url = file.require("KIS_QUOTE_BASE_URL")?;
        env.check_base_url(base_url)?;
        let app_key = SecretString::new(file.require("KIS_QUOTE_APP_KEY")?)?;
        let app_secret = SecretString::new(file.require("KIS_QUOTE_APP_SECRET")?)?;

        Ok(StreamCredentials {
            namespace: CredentialNamespace::Quote,
            env,
            app_key,
            app_secret,
            rest_base: env.rest_base().to_string(),
            ws_url: env.ws_url().to_string(),
        })
    }

    fn from_main_namespace(file: &EnvFile) -> Result<StreamCredentials, StreamError> {
        let accounts: Vec<&str> = file
            .keys()
            .into_iter()
            .filter(|key| key.to_ascii_uppercase().contains(ACCOUNT_KEY_MARKER))
            .collect();
        if !accounts.is_empty() {
            return Err(StreamError::BootRefused {
                reason: format!(
                    "the HOT stream is order-incapable and must hold no account variable: {}. \
                     Point it at the {QUOTE_PREFIX}* quote-split namespace instead",
                    accounts.join(", ")
                ),
            });
        }
        for key in file.keys() {
            let upper = key.to_ascii_uppercase();
            let Some(value) = file.get(key) else {
                continue;
            };
            if upper.ends_with("ENABLE_TRADING") && is_truthy(value) {
                return Err(StreamError::BootRefused {
                    reason: format!("{key} is true; the HOT stream never orders"),
                });
            }
            if upper.ends_with("CONFIRM_LIVE_TRADING") && !value.trim().is_empty() {
                return Err(StreamError::BootRefused {
                    reason: format!("{key} is set; the HOT stream never orders"),
                });
            }
        }

        let env = KisEnv::parse(file.require("KIS_ENV")?)?;
        if let Some(base_url) = file.get("KIS_BASE_URL") {
            env.check_base_url(base_url)?;
        }
        let app_key = SecretString::new(file.require("KIS_APP_KEY")?)?;
        let app_secret = SecretString::new(file.require("KIS_APP_SECRET")?)?;

        Ok(StreamCredentials {
            namespace: CredentialNamespace::Main,
            env,
            app_key,
            app_secret,
            rest_base: env.rest_base().to_string(),
            ws_url: env.ws_url().to_string(),
        })
    }

    /// Environment in force.
    pub const fn env(&self) -> KisEnv {
        self.env
    }

    /// App key.
    pub const fn app_key(&self) -> &SecretString {
        &self.app_key
    }

    /// App secret.
    pub const fn app_secret(&self) -> &SecretString {
        &self.app_secret
    }

    /// REST host for the approval exchange.
    pub fn rest_base(&self) -> &str {
        &self.rest_base
    }

    /// Realtime websocket endpoint.
    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }
}

/// The trading session the stream is bound to for one run.
///
/// A KIS realtime frame carries `HHMMSS` and nothing else, so every instant in
/// the pipeline is composed against this record. It is resolved once, at the
/// process edge, and then passed by value: the kernels never look up a calendar
/// or read a clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    market: MarketId,
    date_iso: String,
    midnight_ns: i64,
    is_trading_day: bool,
    early_close: bool,
    hours: SessionHours,
}

impl SessionSpec {
    /// Resolves `date_iso` (`YYYY-MM-DD`) to exchange-local midnight.
    ///
    /// The offset is resolved by `chrono-tz` for that date, so a DST boundary is
    /// data, not a branch. An ambiguous or non-existent local midnight (no
    /// exchange has one today, but a zone rule change could create one) is
    /// refused rather than guessed.
    pub fn resolve(
        market: MarketId,
        date_iso: &str,
        is_trading_day: bool,
        early_close: bool,
    ) -> Result<SessionSpec, StreamError> {
        let date =
            NaiveDate::parse_from_str(date_iso, "%Y-%m-%d").map_err(|_| StreamError::Config {
                field: "session date",
                reason: format!("{date_iso:?} is not YYYY-MM-DD"),
            })?;
        let naive_midnight = date.and_hms_opt(0, 0, 0).ok_or(StreamError::Config {
            field: "session date",
            reason: "midnight does not exist on that date".to_string(),
        })?;
        let local = market_tz(market)
            .from_local_datetime(&naive_midnight)
            .single()
            .ok_or_else(|| StreamError::Config {
                field: "session date",
                reason: format!(
                    "local midnight on {date_iso} is ambiguous or absent in the venue zone"
                ),
            })?;
        let midnight_ns = local
            .timestamp_nanos_opt()
            .ok_or_else(|| StreamError::Config {
                field: "session date",
                reason: format!("{date_iso} is outside the representable nanosecond range"),
            })?;
        Ok(SessionSpec {
            market,
            date_iso: date_iso.to_string(),
            midnight_ns,
            is_trading_day,
            early_close,
            hours: SessionHours::standard(market, early_close),
        })
    }

    /// Binds the validated dated hours from the calendar that selected this session.
    pub fn with_session_hours(mut self, hours: SessionHours) -> Result<Self, StreamError> {
        hours.validate().map_err(|error| StreamError::Config {
            field: "session hours",
            reason: error.to_string(),
        })?;
        self.hours = hours;
        Ok(self)
    }

    /// Calendar boundaries used by aggregation and REST backfill alike.
    pub const fn hours(&self) -> SessionHours {
        self.hours
    }

    /// Market the session belongs to.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// `YYYY-MM-DD` of the session; also the `date=` partition segment.
    pub fn date_iso(&self) -> &str {
        &self.date_iso
    }

    /// Epoch-ns of `00:00:00` exchange-local on the session date.
    pub const fn midnight_ns(&self) -> i64 {
        self.midnight_ns
    }

    /// Was the exchange open on this date?
    pub const fn is_trading_day(&self) -> bool {
        self.is_trading_day
    }

    /// Does the regular session end early?
    pub const fn early_close(&self) -> bool {
        self.early_close
    }
}

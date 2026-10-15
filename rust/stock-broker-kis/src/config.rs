//! The paper credential loader and its boot guard.
//!
//! # One file, named explicitly
//!
//! [`PaperCredentials::load`] reads the path it is given and nothing else —
//! no process environment, no `.env` search (AGENTS.md §4). The template is
//! `env/kis-paper.env.example`; the operator copies it to `env/kis-paper.env`.
//!
//! # The guard
//!
//! The file may hold exactly the `KIS_PAPER_*` keys of [`ALLOWED_KEYS`]. The
//! boot is refused, naming the key but never its value, when the file holds
//!
//! * a key of another KIS namespace — `KIS_APP_*` (the trade runner's key),
//!   `KIS_QUOTE_*` (the quote-split key), `KIS_ACCOUNT*` (a trading account);
//! * another broker's key — `TOSS_*` (the Toss live credential, whose own file
//!   the live execd reads; 8th audit part B);
//! * a live-trading lock or switch anywhere in a key — `ENABLE_TRADING`,
//!   `CONFIRM_LIVE_TRADING`, `LIMITED_LIVE` (matched as substrings,
//!   case-insensitively, so a prefixed or renamed variant trips too): this
//!   process has its own switch, [`SubmitMode`], and must never share a file
//!   with the live locks;
//! * any other `KIS_*` key — `KIS_ENV`, `KIS_BASE_URL`, a typo of an allowed
//!   key: the host is a code constant, so a URL key is a config error, not a
//!   choice;
//! * the same key twice;
//! * a blank required value, or `KIS_PAPER_ENV` other than `paper`.
//!
//! Other keys outside the `KIS_` prefix are ignored. `KIS_PAPER_HTS_ID` is
//! optional: absent **or blank** both mean "no execution-notice
//! subscription", because the committed template carries it blank.
//!
//! # The submit switch is not here (SB-38)
//!
//! Whether an order may leave the process is the deployment's
//! (`deploy.toml` `[[paper]] submit`, default `false`, owner decision
//! 2026-10-13): the loader always yields [`SubmitMode::WouldSubmitOnly`], and
//! the process that opens the account applies the declaration
//! ([`PaperCredentials::with_deployment_submit`]). `KIS_PAPER_SUBMIT` is still
//! an allowed key, so an older file keeps loading, but its value is ignored —
//! [`PaperCredentials::env_submit_key_stated`] says it was there, for a
//! warning.
//!
//! Note the deliberate overlap with `stock-stream`'s guard
//! (`rust/stock-stream/src/config.rs` `ACCOUNT_KEY_MARKER`): the paper account
//! keys carry `ACCOUNT` so a quote-only process refuses this file. Here the
//! account rule is the prefix `KIS_ACCOUNT`, so the paper keys themselves pass.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use crate::error::KisError;
use crate::secret::SecretString;

/// Paper app key.
pub const KEY_APP_KEY: &str = "KIS_PAPER_APP_KEY";
/// Paper app secret.
pub const KEY_APP_SECRET: &str = "KIS_PAPER_APP_SECRET";
/// 종합계좌번호 앞 8자리 (`CANO`).
pub const KEY_ACCOUNT_NO: &str = "KIS_PAPER_ACCOUNT_NO";
/// 계좌상품코드 뒤 2자리 (`ACNT_PRDT_CD`).
pub const KEY_ACCOUNT_PRODUCT_CODE: &str = "KIS_PAPER_ACCOUNT_PRODUCT_CODE";
/// HTS id — the execution-notice subscription key. Optional.
pub const KEY_HTS_ID: &str = "KIS_PAPER_HTS_ID";
/// Must be `paper`.
pub const KEY_ENV: &str = "KIS_PAPER_ENV";
/// The retired submit switch (SB-38): allowed, never required, its value
/// ignored — `deploy.toml` `[[paper]] submit` decides.
pub const KEY_SUBMIT: &str = "KIS_PAPER_SUBMIT";

/// Every key this loader accepts.
pub const ALLOWED_KEYS: [&str; 7] = [
    KEY_APP_KEY,
    KEY_APP_SECRET,
    KEY_ACCOUNT_NO,
    KEY_ACCOUNT_PRODUCT_CODE,
    KEY_HTS_ID,
    KEY_ENV,
    KEY_SUBMIT,
];

/// Prefixes of other KIS credential namespaces.
const FOREIGN_PREFIXES: [&str; 3] = ["KIS_APP_", "KIS_QUOTE_", "KIS_ACCOUNT"];

/// Prefixes of other brokers' credential namespaces (8th audit part B, LOW): the
/// Toss live keys (`TOSS_CLIENT_ID`, `TOSS_CLIENT_SECRET`, `stock-broker-toss`) are
/// real-money trading keys and live in their own `[[live]]` env file; a paper file
/// that holds any `TOSS_*` key is refused. Toss is the one other broker this tree
/// has a client for.
const FOREIGN_BROKER_PREFIXES: [&str; 1] = ["TOSS_"];

/// Live-trading locks and switches, matched anywhere in a key.
const LIVE_MARKERS: [&str; 3] = ["ENABLE_TRADING", "CONFIRM_LIVE_TRADING", "LIMITED_LIVE"];

/// Prefix every recognised key lives under.
const KIS_PREFIX: &str = "KIS_";

/// The parsed lines of an env file. Values are never logged or rendered.
struct EnvLines {
    path: String,
    entries: BTreeMap<String, String>,
}

impl EnvLines {
    /// `KEY=VALUE`, `#` comment lines, `export ` prefixes, matching quotes and
    /// whitespace-introduced inline comments on unquoted values — the
    /// conventions of `stockbot/shared/utils/env_loader.py`, as
    /// `stock-stream`'s parser carries them. A repeated key is refused.
    fn parse(path: &str, text: &str) -> Result<EnvLines, KisError> {
        let mut entries = BTreeMap::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let fail = |reason: &str| KisError::EnvFile {
                path: path.to_string(),
                line: line_no,
                reason: reason.to_string(),
            };
            let Some((key, value)) = line.split_once('=') else {
                return Err(fail("expected KEY=VALUE"));
            };
            let key = key.trim().to_string();
            if key.is_empty() {
                return Err(fail("blank key"));
            }
            let value = parse_value(value).map_err(fail)?;
            if entries.contains_key(&key) {
                return Err(KisError::BootRefused {
                    reason: format!("{key} appears more than once in {path}"),
                });
            }
            entries.insert(key, value);
        }
        Ok(EnvLines {
            path: path.to_string(),
            entries,
        })
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    fn require(&self, key: &'static str) -> Result<&str, KisError> {
        match self.get(key) {
            Some(value) if !value.trim().is_empty() => Ok(value.trim()),
            _ => Err(KisError::EnvMissing {
                path: self.path.clone(),
                key,
            }),
        }
    }

    fn invalid(&self, key: &'static str, reason: &'static str) -> KisError {
        KisError::EnvInvalid {
            path: self.path.clone(),
            key,
            reason,
        }
    }
}

/// The right-hand side of a `KEY=VALUE` line.
fn parse_value(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim();
    if let Some(quote) = raw.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &raw[quote.len_utf8()..];
        let Some(close) = rest.find(quote) else {
            return Err("unmatched opening quote in value");
        };
        let suffix = &rest[close + quote.len_utf8()..];
        let trimmed_suffix = suffix.trim();
        let comment_follows = suffix.chars().next().is_some_and(char::is_whitespace)
            && trimmed_suffix.starts_with('#');
        if !trimmed_suffix.is_empty() && !comment_follows {
            return Err("unexpected text after closing quote");
        }
        return Ok(rest[..close].to_string());
    }
    // A `#` with no whitespace before it stays: a secret may contain one.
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

/// Applies the key rules of the module doc. Every offending key is named.
fn guard_keys(lines: &EnvLines) -> Result<(), KisError> {
    let mut refused: Vec<String> = Vec::new();
    for key in lines.entries.keys() {
        let upper = key.to_ascii_uppercase();
        if let Some(marker) = LIVE_MARKERS.iter().find(|marker| upper.contains(*marker)) {
            refused.push(format!("{key} (live-trading lock {marker})"));
        } else if let Some(prefix) = FOREIGN_PREFIXES
            .iter()
            .find(|prefix| upper.starts_with(*prefix))
        {
            refused.push(format!("{key} (foreign namespace {prefix}*)"));
        } else if let Some(prefix) = FOREIGN_BROKER_PREFIXES
            .iter()
            .find(|prefix| upper.starts_with(*prefix))
        {
            refused.push(format!("{key} (another broker's keys {prefix}*)"));
        } else if upper.starts_with(KIS_PREFIX) && !ALLOWED_KEYS.contains(&key.as_str()) {
            refused.push(format!("{key} (unknown KIS_* key)"));
        }
    }
    if refused.is_empty() {
        return Ok(());
    }
    Err(KisError::BootRefused {
        reason: format!(
            "{} holds keys this process must not load: {}",
            lines.path,
            refused.join(", ")
        ),
    })
}

/// The paper account: `CANO` (8 digits, a secret) and `ACNT_PRDT_CD`.
#[derive(Clone)]
pub struct PaperAccount {
    cano: SecretString,
    product_code: String,
}

impl PaperAccount {
    /// Builds an account from its two parts, checking their shape.
    ///
    /// # Errors
    ///
    /// [`KisError::InvalidRequest`] for a `CANO` that is not 8 ASCII digits or a
    /// product code that is not 2.
    pub fn new(cano: &str, product_code: &str) -> Result<PaperAccount, KisError> {
        if !is_digits(cano, 8) {
            return Err(KisError::InvalidRequest {
                field: "CANO",
                reason: "must be exactly 8 ASCII digits".to_string(),
            });
        }
        if !is_digits(product_code, 2) {
            return Err(KisError::InvalidRequest {
                field: "ACNT_PRDT_CD",
                reason: "must be exactly 2 ASCII digits".to_string(),
            });
        }
        Ok(PaperAccount {
            cano: SecretString::new(cano).ok_or(KisError::InvalidRequest {
                field: "CANO",
                reason: "must not be blank".to_string(),
            })?,
            product_code: product_code.to_string(),
        })
    }

    /// `CANO`. A secret: it goes into a request and nowhere else.
    pub fn cano(&self) -> &SecretString {
        &self.cano
    }

    /// `ACNT_PRDT_CD`.
    pub fn product_code(&self) -> &str {
        &self.product_code
    }
}

impl fmt::Debug for PaperAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PaperAccount")
            .field("cano", &"<redacted>")
            .field("product_code", &self.product_code)
            .finish()
    }
}

fn is_digits(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_digit())
}

/// Whether an order may leave this process at all — the deployment's
/// declaration (`[[paper]] submit`, SB-38), applied by
/// [`PaperCredentials::with_deployment_submit`].
///
/// Independent of the live locks (`ENABLE_TRADING`, `CONFIRM_LIVE_TRADING`),
/// which this loader refuses to see.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SubmitMode {
    /// `0` — build and record the would-submit payload, send nothing.
    WouldSubmitOnly,
    /// `1` — send to the paper account.
    Submit,
}

/// Everything the paper client needs, all of it from one file.
#[derive(Clone)]
pub struct PaperCredentials {
    app_key: SecretString,
    app_secret: SecretString,
    account: PaperAccount,
    hts_id: Option<SecretString>,
    submit: SubmitMode,
    /// The file stated `KIS_PAPER_SUBMIT` (ignored, SB-38).
    env_submit_key_stated: bool,
}

impl fmt::Debug for PaperCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PaperCredentials")
            .field("app_key", &self.app_key)
            .field("app_secret", &self.app_secret)
            .field("account", &self.account)
            .field("hts_id", &self.hts_id.as_ref().map(|_| "<redacted>"))
            .field("submit", &self.submit)
            .finish()
    }
}

impl PaperCredentials {
    /// Reads `env_path` and applies the guard (module doc).
    ///
    /// # Errors
    ///
    /// [`KisError::EnvIo`] when the file cannot be read, and every refusal of
    /// [`PaperCredentials::from_env_text`].
    pub fn load(env_path: &Path) -> Result<PaperCredentials, KisError> {
        let label = env_path.display().to_string();
        let text = std::fs::read_to_string(env_path).map_err(|err| KisError::EnvIo {
            path: label.clone(),
            kind: err.kind().to_string(),
        })?;
        PaperCredentials::from_env_text(&label, &text)
    }

    /// The guard and the extraction over already-read text; `label` names the
    /// file in errors. Split out so the tests never touch a real env file.
    ///
    /// # Errors
    ///
    /// [`KisError::EnvFile`] for a malformed line, [`KisError::BootRefused`] for
    /// a forbidden or repeated key or a non-paper environment,
    /// [`KisError::EnvMissing`] for a blank or absent required key and
    /// [`KisError::EnvInvalid`] for a value outside its shape.
    pub fn from_env_text(label: &str, text: &str) -> Result<PaperCredentials, KisError> {
        let lines = EnvLines::parse(label, text)?;
        guard_keys(&lines)?;

        let env = lines.require(KEY_ENV)?;
        if !env.eq_ignore_ascii_case("paper") {
            return Err(KisError::BootRefused {
                reason: format!("{KEY_ENV} must be 'paper' in {label}"),
            });
        }
        let secret = |key: &'static str| -> Result<SecretString, KisError> {
            SecretString::new(lines.require(key)?).ok_or(KisError::EnvMissing {
                path: label.to_string(),
                key,
            })
        };
        let app_key = secret(KEY_APP_KEY)?;
        let app_secret = secret(KEY_APP_SECRET)?;
        let cano = lines.require(KEY_ACCOUNT_NO)?;
        if !is_digits(cano, 8) {
            return Err(lines.invalid(KEY_ACCOUNT_NO, "must be exactly 8 ASCII digits"));
        }
        let product = lines.require(KEY_ACCOUNT_PRODUCT_CODE)?;
        if !is_digits(product, 2) {
            return Err(lines.invalid(KEY_ACCOUNT_PRODUCT_CODE, "must be exactly 2 ASCII digits"));
        }
        let account = PaperAccount::new(cano, product)?;
        // SB-38: the switch is the deployment's; a stated key is ignored.
        let env_submit_key_stated = lines.get(KEY_SUBMIT).is_some();
        let hts_id = match lines.get(KEY_HTS_ID).map(str::trim) {
            None | Some("") => None,
            Some(value) => {
                if value.chars().any(char::is_whitespace) {
                    return Err(lines.invalid(KEY_HTS_ID, "must not contain whitespace"));
                }
                SecretString::new(value)
            }
        };
        Ok(PaperCredentials {
            app_key,
            app_secret,
            account,
            hts_id,
            submit: SubmitMode::WouldSubmitOnly,
            env_submit_key_stated,
        })
    }

    /// The paper app key.
    pub fn app_key(&self) -> &SecretString {
        &self.app_key
    }

    /// The paper app secret.
    pub fn app_secret(&self) -> &SecretString {
        &self.app_secret
    }

    /// The paper account.
    pub fn account(&self) -> &PaperAccount {
        &self.account
    }

    /// The HTS id, when configured — the notice subscription key.
    pub fn hts_id(&self) -> Option<&SecretString> {
        self.hts_id.as_ref()
    }

    /// Whether orders may be sent: [`SubmitMode::WouldSubmitOnly`] as loaded,
    /// until [`PaperCredentials::with_deployment_submit`] applies the
    /// deployment's declaration.
    pub const fn submit(&self) -> SubmitMode {
        self.submit
    }

    /// The same credentials under the deployment's `[[paper]] submit`
    /// (SB-38): `true` lets orders leave, `false` keeps would-submit only.
    #[must_use]
    pub fn with_deployment_submit(mut self, submit: bool) -> PaperCredentials {
        self.submit = if submit {
            SubmitMode::Submit
        } else {
            SubmitMode::WouldSubmitOnly
        };
        self
    }

    /// The file stated `KIS_PAPER_SUBMIT`, whose value is ignored (SB-38):
    /// the opener warns that the deployment decides.
    pub const fn env_submit_key_stated(&self) -> bool {
        self.env_submit_key_stated
    }

    /// The same credentials allowed to send, whatever `KIS_PAPER_SUBMIT` says
    /// — the one-name paper test's authority (`stock-host`
    /// `execution::paper_one_name`, 대표님 2026-10-13 via lead 46): that tool
    /// sends only after its operator passed `--confirm-paper-one-name-test` on
    /// its command line, while the file keeps `KIS_PAPER_SUBMIT=0` for execd.
    ///
    /// Everything else is the file's, through the same guard
    /// ([`PaperCredentials::load`]): no other KIS namespace, no live lock, the
    /// paper host. Only a build with the order sender (feature `order`) has
    /// this; nothing else may call it — `stock-host`'s
    /// `tests/paper_one_name_boundary.rs` pins the one caller.
    #[cfg(feature = "order")]
    #[must_use]
    pub fn with_cli_submit(mut self) -> PaperCredentials {
        self.submit = SubmitMode::Submit;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "\
# paper
KIS_PAPER_APP_KEY=PSkeyvalue0123
KIS_PAPER_APP_SECRET=secret/with#hash==
KIS_PAPER_ACCOUNT_NO=50123456
KIS_PAPER_ACCOUNT_PRODUCT_CODE=01
KIS_PAPER_HTS_ID=myhts01
KIS_PAPER_ENV=paper
KIS_PAPER_SUBMIT=0
UNRELATED_SETTING=whatever
";

    fn load(text: &str) -> Result<PaperCredentials, KisError> {
        PaperCredentials::from_env_text("test.env", text)
    }

    fn refused_reason(text: &str) -> String {
        match load(text) {
            Err(KisError::BootRefused { reason }) => reason,
            other => panic!("expected BootRefused, got {other:?}"),
        }
    }

    #[test]
    fn a_complete_paper_file_loads_and_never_renders_a_secret() {
        let creds = load(GOOD).expect("loads");
        assert_eq!(creds.app_key().expose(), "PSkeyvalue0123");
        assert_eq!(creds.app_secret().expose(), "secret/with#hash==");
        assert_eq!(creds.account().cano().expose(), "50123456");
        assert_eq!(creds.account().product_code(), "01");
        assert_eq!(creds.hts_id().map(SecretString::expose), Some("myhts01"));
        assert_eq!(creds.submit(), SubmitMode::WouldSubmitOnly);
        let rendered = format!("{creds:?}");
        for secret in ["PSkeyvalue0123", "secret/with", "50123456", "myhts01"] {
            assert!(!rendered.contains(secret), "{secret} leaked: {rendered}");
        }
    }

    /// SB-38: the env file's switch is read as present, never as a value; the
    /// deployment's declaration alone opens sending.
    #[test]
    fn the_deployment_not_the_env_file_decides_submission() {
        for stated in [
            "KIS_PAPER_SUBMIT=1",
            "KIS_PAPER_SUBMIT=true",
            "KIS_PAPER_SUBMIT=0",
        ] {
            let creds = load(&GOOD.replace("KIS_PAPER_SUBMIT=0", stated)).expect("loads");
            assert_eq!(creds.submit(), SubmitMode::WouldSubmitOnly, "{stated}");
            assert!(creds.env_submit_key_stated());
            assert_eq!(
                creds.clone().with_deployment_submit(true).submit(),
                SubmitMode::Submit
            );
            assert_eq!(
                creds.with_deployment_submit(false).submit(),
                SubmitMode::WouldSubmitOnly
            );
        }
        let absent = load(&GOOD.replace("KIS_PAPER_SUBMIT=0\n", "")).expect("loads");
        assert!(!absent.env_submit_key_stated());
        assert_eq!(absent.submit(), SubmitMode::WouldSubmitOnly);
    }

    #[test]
    fn a_blank_or_absent_hts_id() {
        let text = GOOD.replace("KIS_PAPER_HTS_ID=myhts01", "KIS_PAPER_HTS_ID=");
        let creds = load(&text).expect("loads");
        assert!(creds.hts_id().is_none());
        let absent = GOOD.replace("KIS_PAPER_HTS_ID=myhts01\n", "");
        assert!(load(&absent).expect("loads").hts_id().is_none());
    }

    /// Every foreign namespace and every live lock refuses the boot, and the
    /// reason names the key without its value.
    #[test]
    fn foreign_and_live_keys_refuse_the_boot() {
        let cases = [
            "KIS_APP_KEY=prodkeyvalue",
            "KIS_APP_SECRET=prodsecretvalue",
            "KIS_QUOTE_APP_KEY=quotekeyvalue",
            "KIS_QUOTE_ENV=prod",
            "KIS_ACCOUNT_NO=99999999",
            "KIS_ACCOUNT_PD=01",
            "ENABLE_TRADING=0",
            "V3_ENABLE_TRADING=false",
            "CONFIRM_LIVE_TRADING=",
            "confirm_live_trading=yes",
            "KIS_PAPER_ENABLE_TRADING=1",
            "LIMITED_LIVE=1",
            "STOCKBOT_LIMITED_LIVE_MAX=3",
            "KIS_ENV=paper",
            "KIS_BASE_URL=https://openapivts.koreainvestment.com:29443",
            "KIS_PAPER_BASE_URL=https://openapi.koreainvestment.com:9443",
            "KIS_PAPER_APPKEY=typo",
            "kis_paper_app_key=lowercase",
            // 8th audit part B: another broker's trading keys.
            "TOSS_CLIENT_ID=tossclientvalue",
            "TOSS_CLIENT_SECRET=tosssecretvalue",
            "toss_client_secret=lowercasesecret",
        ];
        for line in cases {
            let (key, value) = line.split_once('=').expect("case");
            let reason = refused_reason(&format!("{GOOD}{line}\n"));
            assert!(reason.contains(key), "{line}: {reason}");
            if value.len() > 3 {
                assert!(!reason.contains(value), "{line}: value leaked: {reason}");
            }
        }
    }

    #[test]
    fn env_other_than_paper_is_refused() {
        for env in ["prod", "real", "demo", "vps", "paper2"] {
            let text = GOOD.replace("KIS_PAPER_ENV=paper", &format!("KIS_PAPER_ENV={env}"));
            assert!(refused_reason(&text).contains(KEY_ENV), "{env}");
        }
    }

    #[test]
    fn blank_or_absent_required_values_are_refused() {
        for key in [
            KEY_APP_KEY,
            KEY_APP_SECRET,
            KEY_ACCOUNT_NO,
            KEY_ACCOUNT_PRODUCT_CODE,
            KEY_ENV,
        ] {
            let blank: String = GOOD
                .lines()
                .map(|line| {
                    if line.starts_with(&format!("{key}=")) {
                        format!("{key}=   ")
                    } else {
                        line.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            match load(&blank) {
                Err(KisError::EnvMissing { key: missing, .. }) => assert_eq!(missing, key),
                other => panic!("{key} blank: {other:?}"),
            }
            let absent: String = GOOD
                .lines()
                .filter(|line| !line.starts_with(&format!("{key}=")))
                .collect::<Vec<_>>()
                .join("\n");
            match load(&absent) {
                Err(KisError::EnvMissing { key: missing, .. }) => assert_eq!(missing, key),
                other => panic!("{key} absent: {other:?}"),
            }
        }
    }

    #[test]
    fn malformed_values_are_refused_without_echo() {
        let cases = [
            (
                "KIS_PAPER_ACCOUNT_NO=50123456",
                "KIS_PAPER_ACCOUNT_NO=5012345",
            ),
            (
                "KIS_PAPER_ACCOUNT_NO=50123456",
                "KIS_PAPER_ACCOUNT_NO=5012345601",
            ),
            (
                "KIS_PAPER_ACCOUNT_NO=50123456",
                "KIS_PAPER_ACCOUNT_NO=5012345a",
            ),
            (
                "KIS_PAPER_ACCOUNT_PRODUCT_CODE=01",
                "KIS_PAPER_ACCOUNT_PRODUCT_CODE=1",
            ),
            (
                "KIS_PAPER_ACCOUNT_PRODUCT_CODE=01",
                "KIS_PAPER_ACCOUNT_PRODUCT_CODE=0a",
            ),
            ("KIS_PAPER_HTS_ID=myhts01", "KIS_PAPER_HTS_ID=\"my hts\""),
        ];
        for (from, to) in cases {
            match load(&GOOD.replace(from, to)) {
                Err(err @ KisError::EnvInvalid { .. }) => {
                    let value = to.split_once('=').expect("case").1;
                    assert!(!err.to_string().contains(value), "{to}: {err}");
                }
                other => panic!("{to}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_repeated_key_or_a_malformed_line_is_refused() {
        let repeated = format!("{GOOD}KIS_PAPER_SUBMIT=1\n");
        assert!(refused_reason(&repeated).contains(KEY_SUBMIT));
        let malformed = format!("{GOOD}JUST_A_WORD\n");
        assert!(matches!(
            load(&malformed),
            Err(KisError::EnvFile { line: 10, .. })
        ));
    }

    /// The committed template names only allowed keys (its blank values are
    /// what refuses it), so the template and this loader cannot drift apart.
    #[test]
    fn the_committed_template_passes_the_key_guard_and_fails_on_blanks() {
        let template = include_str!("../../../env/kis-paper.env.example");
        let lines = EnvLines::parse("kis-paper.env.example", template).expect("parses");
        guard_keys(&lines).expect("template keys are all allowed");
        for key in ALLOWED_KEYS {
            assert!(lines.get(key).is_some(), "template lacks {key}");
        }
        assert!(matches!(
            PaperCredentials::from_env_text("kis-paper.env.example", template),
            Err(KisError::EnvMissing { .. })
        ));
    }

    #[test]
    fn load_reads_only_the_named_path() {
        let missing = Path::new("this/path/does/not/exist/kis-paper.env");
        assert!(matches!(
            PaperCredentials::load(missing),
            Err(KisError::EnvIo { .. })
        ));
    }

    #[cfg(feature = "order")]
    #[test]
    fn cli_submit_opens_sending_and_keeps_everything_else() {
        let creds = load(GOOD).expect("loads");
        assert_eq!(creds.submit(), SubmitMode::WouldSubmitOnly);
        let opened = creds.with_cli_submit();
        assert_eq!(opened.submit(), SubmitMode::Submit);
        assert!(opened.hts_id().is_some());
        // The guard still runs first: a file with the trade runner's key never
        // becomes credentials to open.
        let foreign = format!("{GOOD}KIS_APP_KEY=x\n");
        assert!(load(&foreign).is_err());
    }
}

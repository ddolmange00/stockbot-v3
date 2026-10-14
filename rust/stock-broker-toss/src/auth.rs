//! The access token: the OAuth2 request and reply, and the **one** token every
//! process using a client id shares — the cache file, its issuance lock and the
//! refresh algorithm ([`TokenStore`]; the async driver is `client::obtain_token`,
//! feature `net`).
//!
//! # Toss's rules (`#/paths/~1oauth2~1token/post`)
//!
//! * `POST /oauth2/token`, `application/x-www-form-urlencoded`
//!   `grant_type=client_credentials&client_id=…&client_secret=…`; no
//!   `Authorization` header. Rate Limits Group `AUTH`.
//! * The reply is the OAuth2 standard, not the API envelope:
//!   `{access_token, token_type: "Bearer", expires_in}` (seconds; example
//!   86400). A refusal is `{error, error_description}` with `error` one of
//!   `invalid_request`, `invalid_client`, … (`OAuth2ErrorResponse`) — keyed on
//!   `error`, never on `code`; a 429 is the API envelope.
//! * No refresh token: on expiry, issue again.
//! * **One valid token per client: an issuance immediately revokes the
//!   previous token** (`401 token-revoked` thereafter). Every process holding
//!   the client id — the live execd and `stock-broker-view` (lead decision
//!   2026-10-14: one client, one token) — therefore uses one token, through
//!   one file.
//!
//! # The shared token (cache file + issuance lock)
//!
//! * Cache: `<dir>/toss_token.<fp16>.json`, `fp16` = the first 16 hex of
//!   `sha256("<client_id>:<client_secret>")` — no file name reveals a key (the
//!   KIS token cache's naming). Body `{fingerprint, access_token,
//!   expires_at_iso, issued_at_iso}`; `expires_at_iso` is Toss's stated expiry.
//!   The directory is explicit — every process of the client id points at the
//!   same one ([`TOKEN_CACHE_REL`] under the repository root by default).
//! * Lock: `<dir>/toss_token.<fp16>.json.lock` ([`lock_path`]) — empty, never
//!   read, never deleted, held with an exclusive OS lock (`File::try_lock`:
//!   `LockFileEx` on Windows, released by the kernel when the holder dies). A
//!   separate file because a Windows lock is mandatory: locking the cache
//!   itself would stop every reader (the stockctl lock's reasoning).
//! * Writes: under the lock only, to a sibling `….json.tmp-<pid>` renamed over
//!   the cache (an atomic replace on one volume). On Windows a rename fails
//!   while any reader has the target open, so readers open, read and close at
//!   once (`std::fs::read`) and the writer retries the rename
//!   [`RENAME_ATTEMPTS`] times. A file that does not parse, belongs to another
//!   fingerprint, or lacks a field is **absent** — never a token.
//!
//! The algorithm ([`TokenStore`] steps, driven by `client::obtain_token`):
//!
//! 1. **Current**: the held token while `now < expires_at − 30 s`
//!    ([`REFRESH_MARGIN`]) and it is not the one Toss just rejected; else the
//!    cache file's token by the same two tests — adopted without issuing.
//! 2. **Lock**: otherwise wait for the issuance lock, polling every
//!    [`LOCK_POLL`] up to [`LOCK_TIMEOUT`]. Contention is waited out; a lock
//!    that cannot be taken in time, or a lock file that cannot be opened, is an
//!    error — a process **never issues without the lock**.
//! 3. **Re-read** under the lock: step 1 again — another process may have
//!    issued while this one waited; if so, adopt it and release.
//! 4. **Cooldown**: at most one issuance per [`ISSUE_COOLDOWN`] per process
//!    (`[U]`, not a Toss rule) — a fault can never become an issuance loop
//!    that revokes every other holder.
//! 5. **Issue** (one `POST /oauth2/token`, the issuer's own retry policy),
//!    still under the lock.
//! 6. **Write** the cache (temp + rename) and hold the token; **release**.
//!
//! After a `401` `expired-token` / `token-revoked` / `invalid-token` the caller
//! marks the token rejected ([`TokenStore::reject`]) and asks again: step 1
//! then takes the file's token only if it differs from the rejected one and is
//! unexpired (another process refreshed), else steps 2–6 issue one.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use sha2::Digest;

use crate::error::TossError;
use crate::secret::SecretString;

/// `POST /oauth2/token`.
pub const TOKEN_PATH: &str = "/oauth2/token";
/// Re-issue this long before the stated expiry (the broker view's 30 s skew).
pub const REFRESH_MARGIN: Duration = Duration::from_secs(30);
/// At most one issuance per this long per process (module doc, `[U]`).
pub const ISSUE_COOLDOWN: Duration = Duration::from_secs(10);
/// How long a process waits for another's issuance lock before it gives up
/// (and does not issue): longer than one issuance (a 10 s request timeout).
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(15);
/// How often a waiting process tries the issuance lock again.
pub const LOCK_POLL: Duration = Duration::from_millis(100);
/// Rename attempts of a cache write (50 ms × attempt between them, ≈ 2.2 s in
/// all) — a Windows rename fails while a reader has the cache open.
pub const RENAME_ATTEMPTS: u64 = 10;
/// The shared cache directory under the repository root: the default of every
/// process of the client id (`stock-broker-view` and the live execd).
pub const TOKEN_CACHE_REL: &str = "data/state/toss_token";

const NS_PER_SEC: i64 = 1_000_000_000;

fn duration_ns(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX)
}

/// `application/x-www-form-urlencoded` of one value: unreserved bytes kept,
/// space as `+`, everything else `%XX` (the broker view's `form_encode`).
pub fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'*' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// The token request body. Holds the client secret: send it, never log it.
pub fn token_request_body(client_id: &SecretString, client_secret: &SecretString) -> SecretString {
    let body = format!(
        "grant_type=client_credentials&client_id={}&client_secret={}",
        form_encode(client_id.expose()),
        form_encode(client_secret.expose())
    );
    // Non-blank by construction (the grant type is always there).
    SecretString::new(body).unwrap_or_else(|| unreachable!("the body is never blank"))
}

/// First 16 hex of `sha256("<client_id>:<client_secret>")`.
pub fn fingerprint(client_id: &SecretString, client_secret: &SecretString) -> String {
    fingerprint_of(client_id.expose(), client_secret.expose())
}

/// [`fingerprint`] of values held in another secret type (the broker view's).
pub fn fingerprint_of(client_id: &str, client_secret: &str) -> String {
    let digest = sha2::Sha256::digest(format!("{client_id}:{client_secret}"));
    hex::encode(digest)[..16].to_string()
}

/// The cache file of a client.
pub fn cache_path(dir: &Path, fingerprint: &str) -> PathBuf {
    dir.join(format!("toss_token.{fingerprint}.json"))
}

/// A held token.
#[derive(Clone, Debug)]
pub struct AccessToken {
    /// The bearer value.
    pub value: SecretString,
    /// Toss's stated expiry, wall-clock ns.
    pub expires_at_ns: i64,
    /// When it was issued (by whichever process), wall-clock ns.
    pub issued_at_ns: Option<i64>,
}

impl AccessToken {
    /// Whether the token may still be used at `now_ns` ([`REFRESH_MARGIN`]).
    pub fn usable_at(&self, now_ns: i64) -> bool {
        now_ns
            < self
                .expires_at_ns
                .saturating_sub(duration_ns(REFRESH_MARGIN))
    }
}

/// Whether a new issuance is allowed at `now_ns` given this process's last.
///
/// # Errors
///
/// [`TossError::TokenCooldown`] within [`ISSUE_COOLDOWN`] of `last_issued_ns`.
pub fn check_issue_allowed(last_issued_ns: Option<i64>, now_ns: i64) -> Result<(), TossError> {
    check_issue_allowed_within(last_issued_ns, now_ns, ISSUE_COOLDOWN)
}

/// [`check_issue_allowed`] with another cooldown.
///
/// # Errors
///
/// [`TossError::TokenCooldown`] within `cooldown` of `last_issued_ns`.
pub fn check_issue_allowed_within(
    last_issued_ns: Option<i64>,
    now_ns: i64,
    cooldown: Duration,
) -> Result<(), TossError> {
    let Some(last) = last_issued_ns else {
        return Ok(());
    };
    let ready_at = last.saturating_add(duration_ns(cooldown));
    if now_ns >= ready_at {
        return Ok(());
    }
    let remaining_ms = (ready_at - now_ns).div_euclid(1_000_000);
    Err(TossError::TokenCooldown {
        retry_after_ms: u64::try_from(remaining_ms.max(1)).unwrap_or(u64::MAX),
    })
}

/// Reads the `/oauth2/token` reply (a 429 is read by the caller, with its
/// headers, as [`TossError::RateLimited`]).
///
/// # Errors
///
/// [`TossError::Auth`] for a refusal (the OAuth `error` code only — never
/// `error_description`, never the body) or a 200 without a usable token.
pub fn parse_issue_response(
    http_status: u16,
    body: &[u8],
    now_ns: i64,
) -> Result<AccessToken, TossError> {
    let data: Option<Value> = serde_json::from_slice(body).ok();
    let field = |name: &str| data.as_ref().and_then(|d| d.get(name));
    if http_status != 200 {
        return Err(TossError::Auth {
            http_status,
            error: field("error")
                .and_then(Value::as_str)
                .map(crate::error::bounded_msg),
        });
    }
    let malformed = |reason: &str| TossError::Auth {
        http_status,
        error: Some(reason.to_string()),
    };
    let token = field("access_token")
        .and_then(Value::as_str)
        .and_then(SecretString::new)
        .ok_or_else(|| malformed("malformed-response: no access_token"))?;
    match field("token_type").and_then(Value::as_str) {
        Some(kind) if kind.eq_ignore_ascii_case("Bearer") => {}
        _ => return Err(malformed("malformed-response: token_type is not Bearer")),
    }
    let expires_in = field("expires_in")
        .and_then(Value::as_i64)
        .filter(|secs| *secs > 0)
        .ok_or_else(|| malformed("malformed-response: no positive expires_in"))?;
    Ok(AccessToken {
        value: token,
        expires_at_ns: now_ns.saturating_add(expires_in.saturating_mul(NS_PER_SEC)),
        issued_at_ns: Some(now_ns),
    })
}

fn iso(ns: i64) -> Option<String> {
    let secs = ns.div_euclid(NS_PER_SEC);
    let nanos = u32::try_from(ns.rem_euclid(NS_PER_SEC)).ok()?;
    let at: DateTime<Utc> = DateTime::from_timestamp(secs, nanos)?;
    Some(at.to_rfc3339_opts(SecondsFormat::Micros, false))
}

fn parse_iso(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw)
        .ok()?
        .timestamp_nanos_opt()
}

/// The cache document of `token`.
///
/// # Errors
///
/// [`TossError::TokenCache`] for an instant outside the calendar.
pub fn cache_document(fingerprint: &str, token: &AccessToken) -> Result<String, TossError> {
    let bad = || TossError::TokenCache {
        path: "-".to_string(),
        reason: "token instant out of range".to_string(),
    };
    let mut document = serde_json::json!({
        "fingerprint": fingerprint,
        "access_token": token.value.expose(),
        "expires_at_iso": iso(token.expires_at_ns).ok_or_else(bad)?,
    });
    if let Some(issued) = token.issued_at_ns {
        document["issued_at_iso"] = Value::String(iso(issued).ok_or_else(bad)?);
    }
    Ok(document.to_string())
}

/// What a cache file says, if it belongs to `fingerprint` and parses. A token
/// no longer usable is still returned (its `issued_at_ns` is a fact).
pub fn parse_cache_document(fingerprint: &str, bytes: &[u8]) -> Option<AccessToken> {
    let data: Value = serde_json::from_slice(bytes).ok()?;
    if data.get("fingerprint")?.as_str()? != fingerprint {
        return None;
    }
    let value = SecretString::new(data.get("access_token")?.as_str()?)?;
    let expires_at_ns = parse_iso(data.get("expires_at_iso")?.as_str()?)?;
    let issued_at_ns = data
        .get("issued_at_iso")
        .and_then(Value::as_str)
        .and_then(parse_iso);
    Some(AccessToken {
        value,
        expires_at_ns,
        issued_at_ns,
    })
}

/// Reads the cache file; `None` when absent, unreadable, foreign or corrupt.
pub fn read_cache(path: &Path, fingerprint: &str) -> Option<AccessToken> {
    let bytes = std::fs::read(path).ok()?;
    parse_cache_document(fingerprint, &bytes)
}

/// Writes the cache file atomically: a sibling temp file renamed over it.
///
/// # Errors
///
/// [`TossError::TokenCache`] naming the I/O error kind.
pub fn write_cache(path: &Path, fingerprint: &str, token: &AccessToken) -> Result<(), TossError> {
    let fail = |reason: String| TossError::TokenCache {
        path: path.display().to_string(),
        reason,
    };
    let document = cache_document(fingerprint, token)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| fail(format!("mkdir: {}", e.kind())))?;
    }
    let staging = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&staging, document.as_bytes())
        .map_err(|e| fail(format!("write: {}", e.kind())))?;
    let mut last = None;
    for attempt in 0..RENAME_ATTEMPTS {
        match std::fs::rename(&staging, path) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last = Some(error.kind());
                std::thread::sleep(Duration::from_millis(50 * (attempt + 1)));
            }
        }
    }
    let _ = std::fs::remove_file(&staging);
    Err(fail(format!(
        "rename: {}",
        last.map_or_else(|| "unknown".to_string(), |k| k.to_string())
    )))
}

/// `toss_token.<fp16>.json.lock` beside the cache (module doc).
pub fn lock_path(cache: &Path) -> PathBuf {
    cache.with_extension("json.lock")
}

/// The exclusive issuance lock, held while this value lives (the OS releases
/// it when the file closes — on drop, or when the process dies).
#[derive(Debug)]
pub struct IssuanceLock {
    file: Option<File>,
}

impl IssuanceLock {
    /// The lock of a store without a cache file: one process, nothing to
    /// exclude.
    pub const fn unshared() -> IssuanceLock {
        IssuanceLock { file: None }
    }

    /// Whether this holds an OS lock.
    pub const fn is_shared(&self) -> bool {
        self.file.is_some()
    }
}

/// One non-blocking attempt at the issuance lock of `cache`: `Ok(Some(_))`
/// held, `Ok(None)` held by another handle (wait and try again).
///
/// # Errors
///
/// [`TossError::TokenCache`] when the lock file cannot be created, opened or
/// locked for another reason than contention — the caller must not issue.
pub fn try_issuance_lock(cache: &Path) -> Result<Option<IssuanceLock>, TossError> {
    let path = lock_path(cache);
    let fail = |reason: String| TossError::TokenCache {
        path: path.display().to_string(),
        reason,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| fail(format!("mkdir: {}", e.kind())))?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| fail(format!("open lock: {}", e.kind())))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(IssuanceLock { file: Some(file) })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(fail(format!("lock: {}", error.kind()))),
    }
}

/// Where a token came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    /// Already held by this process.
    Held,
    /// Read from the cache file (another process, or an earlier run, issued).
    Cache,
    /// Issued by this process, under the lock.
    Issued,
}

/// What the store did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct TokenStats {
    /// Tokens this process issued.
    pub issued: u64,
    /// Tokens adopted from the cache file.
    pub from_cache: u64,
    /// Cache writes that failed (the token stayed in memory; the other
    /// processes keep the old one until a 401 makes one of them issue).
    pub cache_write_failures: u64,
}

/// The shared token of one client id (module doc): the held token, the cache
/// file, the rejected value and the cooldown. Pure but for the cache file and
/// the lock file; the waiting and the issuance HTTP are the caller's.
#[derive(Debug)]
pub struct TokenStore {
    fingerprint: String,
    cache: Option<PathBuf>,
    held: Option<AccessToken>,
    rejected: Option<SecretString>,
    last_issued_ns: Option<i64>,
    cooldown: Duration,
    stats: TokenStats,
}

impl TokenStore {
    /// A store for the client of `fingerprint`; `cache_dir` holds the shared
    /// cache, `None` keeps the token in this process only (then no other
    /// process may use the client id).
    pub fn new(fingerprint: String, cache_dir: Option<&Path>) -> TokenStore {
        TokenStore {
            cache: cache_dir.map(|dir| cache_path(dir, &fingerprint)),
            fingerprint,
            held: None,
            rejected: None,
            last_issued_ns: None,
            cooldown: ISSUE_COOLDOWN,
            stats: TokenStats::default(),
        }
    }

    /// Replaces the issuance cooldown ([`ISSUE_COOLDOWN`]).
    pub fn set_cooldown(&mut self, cooldown: Duration) {
        self.cooldown = cooldown;
    }

    /// The cache file, when one is configured.
    pub fn cache_path(&self) -> Option<&Path> {
        self.cache.as_deref()
    }

    /// The counters so far.
    pub const fn stats(&self) -> TokenStats {
        self.stats
    }

    /// The held token's stated expiry, wall-clock ns.
    pub fn held_expires_at_ns(&self) -> Option<i64> {
        self.held.as_ref().map(|token| token.expires_at_ns)
    }

    fn is_rejected(&self, value: &SecretString) -> bool {
        self.rejected
            .as_ref()
            .is_some_and(|rejected| rejected.same_as(value))
    }

    /// Steps 1 and 3: the held token while usable and not rejected, else the
    /// cache file's by the same tests (adopted). `None`: a token must be
    /// issued, under the lock.
    pub fn current(&mut self, now_ns: i64) -> Option<(SecretString, TokenSource)> {
        if let Some(held) = &self.held
            && held.usable_at(now_ns)
            && !self.is_rejected(&held.value)
        {
            return Some((held.value.clone(), TokenSource::Held));
        }
        let cached = read_cache(self.cache.as_deref()?, &self.fingerprint)?;
        if !cached.usable_at(now_ns) || self.is_rejected(&cached.value) {
            return None;
        }
        let value = cached.value.clone();
        self.held = Some(cached);
        self.stats.from_cache += 1;
        Some((value, TokenSource::Cache))
    }

    /// Step 4: the cooldown. `Ok` starts the issuance (the cooldown runs from
    /// this instant, whatever the issuance answers).
    ///
    /// # Errors
    ///
    /// [`TossError::TokenCooldown`] within the cooldown of this process's
    /// last issuance.
    pub fn begin_issue(&mut self, _lock: &IssuanceLock, now_ns: i64) -> Result<(), TossError> {
        check_issue_allowed_within(self.last_issued_ns, now_ns, self.cooldown)?;
        self.last_issued_ns = Some(now_ns);
        Ok(())
    }

    /// Step 6: holds a token issued under `_lock` and writes it to the cache
    /// file. A write that fails is counted; the token is still held.
    pub fn store_issued(&mut self, _lock: &IssuanceLock, token: AccessToken) -> SecretString {
        if let Some(path) = &self.cache
            && write_cache(path, &self.fingerprint, &token).is_err()
        {
            self.stats.cache_write_failures += 1;
        }
        self.stats.issued += 1;
        let value = token.value.clone();
        self.held = Some(token);
        self.rejected = None;
        value
    }

    /// After Toss refused `used` (a 401 token code): never use it again; the
    /// next [`TokenStore::current`] reads the file for another.
    pub fn reject(&mut self, used: &SecretString) {
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.value.same_as(used))
        {
            self.held = None;
        }
        self.rejected = Some(used.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_790_000_000 * NS_PER_SEC;

    fn secret(v: &str) -> SecretString {
        SecretString::new(v).expect("secret")
    }

    #[test]
    fn the_request_body_is_the_form_and_the_fingerprint_hides_the_key() {
        let body = token_request_body(&secret("tsck_live_id"), &secret("s_x+y/="));
        assert_eq!(
            body.expose(),
            "grant_type=client_credentials&client_id=tsck_live_id&client_secret=s_x%2By%2F%3D"
        );
        assert!(format!("{body:?}").contains("redacted"));
        let fp = fingerprint(&secret("k"), &secret("s"));
        assert_eq!(fp, &hex::encode(sha2::Sha256::digest(b"k:s"))[..16]);
        assert_eq!(
            cache_path(Path::new("state"), &fp),
            Path::new("state").join(format!("toss_token.{fp}.json"))
        );
        assert_eq!(form_encode("a b+c/="), "a+b%2Bc%2F%3D");
    }

    #[test]
    fn the_spec_reply_and_the_oauth_refusals() {
        // #/paths/~1oauth2~1token/post/responses/200/content/application~1json/example
        let ok = br#"{"access_token":"eyJraWQiOiIyMDI2LTA0LTAxLWtleSIsImFsZyI6IlJTMjU2In0.eyJzdWIiOiJjXzAxSFhZWiJ9...","token_type":"Bearer","expires_in":86400}"#;
        let token = parse_issue_response(200, ok, NOW).expect("token");
        assert_eq!(token.expires_at_ns, NOW + 86_400 * NS_PER_SEC);
        assert_eq!(token.issued_at_ns, Some(NOW));
        assert!(token.usable_at(NOW + 86_369 * NS_PER_SEC));
        assert!(!token.usable_at(NOW + 86_370 * NS_PER_SEC), "30 s margin");
        // .../responses/401/content/application~1json/example
        let refused = parse_issue_response(
            401,
            br#"{"error":"invalid_client","error_description":"Client authentication failed."}"#,
            NOW,
        )
        .expect_err("refused");
        let text = refused.to_string();
        assert!(
            text.contains("401") && text.contains("invalid_client"),
            "{text}"
        );
        assert!(!text.contains("authentication failed"), "{text}");
        for bad in [
            &br#"{"access_token":"","token_type":"Bearer","expires_in":10}"#[..],
            &br#"{"access_token":"t","token_type":"MAC","expires_in":10}"#[..],
            &br#"{"access_token":"t","token_type":"Bearer","expires_in":0}"#[..],
            &br#"{"access_token":"t","token_type":"Bearer"}"#[..],
            &b"not json"[..],
        ] {
            assert!(matches!(
                parse_issue_response(200, bad, NOW),
                Err(TossError::Auth {
                    http_status: 200,
                    ..
                })
            ));
        }
    }

    #[test]
    fn the_cooldown_is_per_process() {
        check_issue_allowed(None, NOW).expect("never issued");
        check_issue_allowed(Some(NOW - 10 * NS_PER_SEC), NOW).expect("ten seconds ago");
        match check_issue_allowed(Some(NOW - 4 * NS_PER_SEC), NOW) {
            Err(TossError::TokenCooldown { retry_after_ms }) => assert_eq!(retry_after_ms, 6_000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_cache_round_trips_and_refuses_a_foreign_file() {
        let dir = std::env::temp_dir().join(format!("sbt-token-{}", std::process::id()));
        let fp = "0123456789abcdef";
        let path = cache_path(&dir, fp);
        let token = AccessToken {
            value: secret("bearer-value"),
            expires_at_ns: NOW + 3_600 * NS_PER_SEC,
            issued_at_ns: Some(NOW),
        };
        write_cache(&path, fp, &token).expect("written");
        let back = read_cache(&path, fp).expect("read");
        assert!(back.value.same_as(&token.value));
        assert_eq!(back.expires_at_ns, token.expires_at_ns);
        assert_eq!(back.issued_at_ns, Some(NOW));
        assert!(read_cache(&path, "fedcba9876543210").is_none());
        let newer = AccessToken {
            value: secret("bearer-2"),
            ..token
        };
        write_cache(&path, fp, &newer).expect("replaced");
        assert_eq!(
            read_cache(&path, fp).expect("read").value.expose(),
            "bearer-2"
        );
        let leftovers = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert!(parse_cache_document(fp, b"{not json").is_none());
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let path = std::env::temp_dir().join(format!("sbt-store-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("dir");
            Dir(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const FP: &str = "0123456789abcdef";

    fn token(value: &str, expires_at_ns: i64) -> AccessToken {
        AccessToken {
            value: secret(value),
            expires_at_ns,
            issued_at_ns: Some(NOW),
        }
    }

    #[test]
    fn the_file_is_the_source_stale_and_refreshed_by_another() {
        let dir = Dir::new("source");
        let mut store = TokenStore::new(FP.to_string(), Some(dir.0.as_path()));
        let cache = store.cache_path().expect("cache").to_path_buf();
        assert_eq!(cache, dir.0.join(format!("toss_token.{FP}.json")));
        assert_eq!(
            lock_path(&cache),
            dir.0.join(format!("toss_token.{FP}.json.lock"))
        );
        assert!(store.current(NOW).is_none(), "no file: issue");

        // Another process wrote a token: adopted without issuing.
        write_cache(&cache, FP, &token("tok-other", NOW + 3_600 * NS_PER_SEC)).expect("write");
        let (value, source) = store.current(NOW).expect("adopted");
        assert_eq!((value.expose(), source), ("tok-other", TokenSource::Cache));
        let (_, source) = store.current(NOW).expect("held");
        assert_eq!(source, TokenSource::Held);

        // Toss rejects it and the file still holds it: stale, issue.
        store.reject(&secret("tok-other"));
        assert!(
            store.current(NOW).is_none(),
            "the rejected value is never taken back"
        );

        // Another process refreshed: a different, unexpired token is adopted.
        write_cache(&cache, FP, &token("tok-fresh", NOW + 3_600 * NS_PER_SEC)).expect("write");
        let (value, source) = store.current(NOW).expect("refreshed by another");
        assert_eq!((value.expose(), source), ("tok-fresh", TokenSource::Cache));
        assert_eq!(store.stats().from_cache, 2);
        assert_eq!(store.stats().issued, 0);
    }

    #[test]
    fn the_expiry_skew_makes_a_nearly_expired_token_stale() {
        let dir = Dir::new("skew");
        let mut store = TokenStore::new(FP.to_string(), Some(dir.0.as_path()));
        let cache = store.cache_path().expect("cache").to_path_buf();
        write_cache(&cache, FP, &token("tok-late", NOW + 20 * NS_PER_SEC)).expect("write");
        assert!(store.current(NOW).is_none(), "20 s left < the 30 s margin");
        write_cache(&cache, FP, &token("tok-ok", NOW + 31 * NS_PER_SEC)).expect("write");
        assert!(store.current(NOW).is_some(), "31 s left");
        assert!(
            store.current(NOW + NS_PER_SEC).is_none(),
            "the held one ages too"
        );
    }

    #[test]
    fn a_corrupt_partial_or_foreign_file_is_absent_never_a_token() {
        let dir = Dir::new("corrupt");
        let mut store = TokenStore::new(FP.to_string(), Some(dir.0.as_path()));
        let cache = store.cache_path().expect("cache").to_path_buf();
        let fresh = iso(NOW + 3_600 * NS_PER_SEC).expect("iso");
        for bad in [
            String::new(),
            "{not json".to_string(),
            format!(r#"{{"fingerprint":"{FP}","access_token":"tok","expires_at_iso":"#),
            format!(
                r#"{{"fingerprint":"fedcba9876543210","access_token":"tok","expires_at_iso":"{fresh}"}}"#
            ),
            format!(r#"{{"fingerprint":"{FP}","access_token":"","expires_at_iso":"{fresh}"}}"#),
            format!(r#"{{"fingerprint":"{FP}","access_token":"tok","expires_at_iso":"tomorrow"}}"#),
            format!(r#"{{"fingerprint":"{FP}","expires_at_iso":"{fresh}"}}"#),
        ] {
            std::fs::write(&cache, bad.as_bytes()).expect("write");
            assert!(store.current(NOW).is_none(), "{bad:?}");
        }
        // A leftover staging file beside a missing cache is not read either.
        std::fs::remove_file(&cache).expect("remove");
        std::fs::write(
            cache.with_extension("json.tmp-1"),
            format!(r#"{{"fingerprint":"{FP}","access_token":"tok","expires_at_iso":"{fresh}"}}"#),
        )
        .expect("staging");
        assert!(store.current(NOW).is_none());
        // Issuing under the lock overwrites whatever was there.
        let lock = try_issuance_lock(&cache).expect("lock").expect("free");
        assert!(lock.is_shared());
        store.begin_issue(&lock, NOW).expect("no cooldown yet");
        let value = store.store_issued(&lock, token("tok-new", NOW + 3_600 * NS_PER_SEC));
        drop(lock);
        assert_eq!(value.expose(), "tok-new");
        assert_eq!(
            read_cache(&cache, FP).expect("written").value.expose(),
            "tok-new"
        );
        assert_eq!(store.stats().issued, 1);
    }

    #[test]
    fn the_issuance_lock_is_exclusive_and_released_on_drop() {
        let dir = Dir::new("lock");
        let cache = cache_path(&dir.0, FP);
        let first = try_issuance_lock(&cache).expect("open").expect("free");
        // A second handle — another process, or another thread here — waits.
        assert!(
            try_issuance_lock(&cache).expect("open").is_none(),
            "contended"
        );
        drop(first);
        assert!(
            try_issuance_lock(&cache).expect("open").is_some(),
            "released"
        );
        // The lock file is empty and stays (never deleted).
        assert_eq!(
            std::fs::metadata(lock_path(&cache))
                .expect("lock file")
                .len(),
            0
        );
        assert!(!IssuanceLock::unshared().is_shared());
    }

    #[test]
    fn the_cooldown_runs_from_the_issuance() {
        let mut store = TokenStore::new(FP.to_string(), None);
        let lock = IssuanceLock::unshared();
        store.begin_issue(&lock, NOW).expect("first");
        assert!(matches!(
            store.begin_issue(&lock, NOW + 9 * NS_PER_SEC),
            Err(TossError::TokenCooldown { .. })
        ));
        store
            .begin_issue(&lock, NOW + 10 * NS_PER_SEC)
            .expect("after ten seconds");
        store.set_cooldown(Duration::ZERO);
        store
            .begin_issue(&lock, NOW + 10 * NS_PER_SEC)
            .expect("no cooldown");
        assert_eq!(
            fingerprint_of("k", "s"),
            fingerprint(&secret("k"), &secret("s"))
        );
    }
}

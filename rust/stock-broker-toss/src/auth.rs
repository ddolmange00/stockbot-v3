//! The access token: the OAuth2 request, its reply, the cache file and the
//! issuance rules. Pure except [`read_cache`] / [`write_cache`] (one file each).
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
//!   previous token** (`401 token-revoked` thereafter). Two processes holding
//!   the same client credentials therefore must share one token, or each
//!   issuance knocks the other out. This crate shares it through the cache
//!   file: before issuing — and after a `401` that rejects the held token — it
//!   reads the file first, and it takes a token from the file only when it is
//!   not the one just rejected. Every process using the same client id must
//!   point at the same cache directory. (`stock-broker-view` still holds its
//!   token in memory: running it and the live venue on one client id makes
//!   them revoke each other until it adopts this cache.)
//! * [`ISSUE_COOLDOWN`] — `[U]`, not a Toss rule: at most one issuance per
//!   ten seconds per process, so a fault can never become an issuance loop
//!   that revokes every other holder over and over.
//!
//! # The cache file
//!
//! `<dir>/toss_token.<fp16>.json`, `fp16` = the first 16 hex of
//! `sha256("<client_id>:<client_secret>")` — no file name reveals a key (the
//! KIS token cache's naming). Body `{fingerprint, access_token, expires_at_iso,
//! issued_at_iso}`; `expires_at_iso` is Toss's stated expiry, readers apply
//! [`REFRESH_MARGIN`]. Written to a sibling temp file and renamed over the
//! target (atomic replace on the same volume).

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
    let digest = sha2::Sha256::digest(format!("{}:{}", client_id.expose(), client_secret.expose()));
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
    for attempt in 0..3_u64 {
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
}

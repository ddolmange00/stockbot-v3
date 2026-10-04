//! The access token: issuance reply, cache file, refresh and cooldown rules.
//!
//! Pure except [`read_cache`] / [`write_cache`] (one file each).
//!
//! # KIS's rules
//!
//! * `POST /oauth2/tokenP` with `grant_type`, `appkey`, `appsecret`
//!   (`examples_llm/kis_auth.py:195-218`); the reply carries `access_token` and
//!   `access_token_token_expired` `"%Y-%m-%d %H:%M:%S"` (`:221-224`, parsed
//!   `:71`) — KST wall time — and, in practice, `expires_in` seconds
//!   (`rust/stock-stream/src/rest.rs` reads it).
//! * Valid one day; a request within six hours returns the same token; **every
//!   issuance sends the account holder a 알림톡** (`kis_auth.py:68, :192`).
//! * At most one issuance per minute per app key — `EGW00133`
//!   (`stockbot/shared/kis/auth.py:6`, `stockbot/shared/kis/transport.py:30-34`;
//!   portal notice b9136772 as relayed by lead, not fetched here).
//!   [`ISSUE_COOLDOWN`] enforces it locally, across processes through the
//!   cache's `issued_at_iso`.
//!
//! # The cache file
//!
//! `<dir>/kis_token.paper.<fp16>.json`, `fp16` = first 16 hex of
//! `sha256("<app_key>:<app_secret>")` — the naming of the shared Python/Rust
//! quote-token cache (`rust/stock-stream/src/rest.rs` `token_cache_path`), so
//! one directory can hold both without collision and no file name reveals a
//! key. Body `{fingerprint, access_token, expires_at_iso, issued_at_iso}`.
//! `expires_at_iso` is KIS's stated expiry, not a use-until; readers apply
//! their own margin ([`REFRESH_MARGIN`] here). Written to a sibling temp file
//! and renamed over the target (atomic replace on the same volume).

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use serde_json::Value;
use sha2::Digest;

use crate::error::KisError;
use crate::secret::SecretString;

/// Re-issue this long before the stated expiry.
pub const REFRESH_MARGIN: Duration = Duration::from_secs(30);
/// One issuance per minute per app key (`EGW00133`).
pub const ISSUE_COOLDOWN: Duration = Duration::from_secs(60);
/// Lifetime assumed when the reply states neither `expires_in` nor
/// `access_token_token_expired`: one day (`kis_auth.py:192`).
pub const DEFAULT_LIFETIME: Duration = Duration::from_secs(86_400);

/// `msg_cd` of a too-frequent issuance.
pub const MSG_ISSUE_TOO_FREQUENT: &str = "EGW00133";

const NS_PER_SEC: i64 = 1_000_000_000;

/// First 16 hex of `sha256("<key>:<secret>")`.
pub fn fingerprint(app_key: &SecretString, app_secret: &SecretString) -> String {
    let digest = sha2::Sha256::digest(format!("{}:{}", app_key.expose(), app_secret.expose()));
    hex::encode(digest)[..16].to_string()
}

/// The cache file of a paper key.
pub fn cache_path(dir: &Path, fingerprint: &str) -> PathBuf {
    dir.join(format!("kis_token.paper.{fingerprint}.json"))
}

/// A held token.
#[derive(Clone, Debug)]
pub struct AccessToken {
    /// The bearer value.
    pub value: SecretString,
    /// KIS's stated expiry, wall-clock ns.
    pub expires_at_ns: i64,
    /// When it was issued (by whichever process), wall-clock ns; `None` when
    /// a cache written by another program did not say.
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

fn duration_ns(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX)
}

/// Whether a new issuance is allowed at `now_ns` given the last one; `Err`
/// carries the remaining wait.
///
/// # Errors
///
/// [`KisError::TokenCooldown`] within [`ISSUE_COOLDOWN`] of `last_issued_ns`.
pub fn check_issue_allowed(last_issued_ns: Option<i64>, now_ns: i64) -> Result<(), KisError> {
    let Some(last) = last_issued_ns else {
        return Ok(());
    };
    let ready_at = last.saturating_add(duration_ns(ISSUE_COOLDOWN));
    if now_ns >= ready_at {
        return Ok(());
    }
    let remaining_ms = (ready_at - now_ns).div_euclid(1_000_000);
    Err(KisError::TokenCooldown {
        retry_after_ms: u64::try_from(remaining_ms.max(1)).unwrap_or(u64::MAX),
    })
}

/// `"YYYY-MM-DD HH:MM:SS"` KST → wall-clock ns.
fn parse_kst_expiry(raw: &str) -> Option<i64> {
    let naive = NaiveDateTime::parse_from_str(raw.trim(), "%Y-%m-%d %H:%M:%S").ok()?;
    let local = chrono_tz::Asia::Seoul
        .from_local_datetime(&naive)
        .single()?;
    local.timestamp_nanos_opt()
}

/// Reads the `/oauth2/tokenP` reply.
///
/// Which key an issuance refusal names its code under is `[U]` (no captured
/// refusal exists in the repository): both `error_code` (OAuth style) and
/// `msg_cd` (the API envelope) are read.
///
/// The expiry is the earlier of `now + expires_in` and
/// `access_token_token_expired`, whichever are present; neither present is
/// [`DEFAULT_LIFETIME`].
///
/// # Errors
///
/// [`KisError::TokenCooldown`] on `EGW00133` (with the full minute — KIS does
/// not say how much is left) and [`KisError::Token`] for any other non-200 or a
/// reply without a token — naming the HTTP status and `msg_cd`, never the body.
pub fn parse_issue_response(
    http_status: u16,
    body: &[u8],
    now_ns: i64,
) -> Result<AccessToken, KisError> {
    let data: Option<Value> = serde_json::from_slice(body).ok();
    let field = |name: &str| data.as_ref().and_then(|d| d.get(name));
    let error_code = field("error_code")
        .or_else(|| field("msg_cd"))
        .and_then(Value::as_str)
        .unwrap_or("-");
    if error_code == MSG_ISSUE_TOO_FREQUENT {
        return Err(KisError::TokenCooldown {
            retry_after_ms: u64::try_from(ISSUE_COOLDOWN.as_millis()).unwrap_or(u64::MAX),
        });
    }
    let token = field("access_token")
        .and_then(Value::as_str)
        .and_then(SecretString::new);
    let (200, Some(token)) = (http_status, token) else {
        return Err(KisError::Token {
            reason: format!("issuance refused: HTTP {http_status} code={error_code}"),
        });
    };
    let by_lifetime = field("expires_in")
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        })
        .filter(|secs| *secs > 0)
        .map(|secs| now_ns.saturating_add(secs.saturating_mul(NS_PER_SEC)));
    let by_stamp = field("access_token_token_expired")
        .and_then(Value::as_str)
        .and_then(parse_kst_expiry);
    let expires_at_ns = match (by_lifetime, by_stamp) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => now_ns.saturating_add(duration_ns(DEFAULT_LIFETIME)),
    };
    Ok(AccessToken {
        value: token,
        expires_at_ns,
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

/// The cache document for `token`.
///
/// # Errors
///
/// [`KisError::Token`] for an instant outside the calendar.
pub fn cache_document(fingerprint: &str, token: &AccessToken) -> Result<String, KisError> {
    let bad = || KisError::Token {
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

/// What a cache file says, if it belongs to `fingerprint` and parses.
/// A token that is no longer usable is still returned: its `issued_at_ns`
/// feeds the cooldown.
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
/// [`KisError::TokenCache`] naming the I/O error kind.
pub fn write_cache(path: &Path, fingerprint: &str, token: &AccessToken) -> Result<(), KisError> {
    let fail = |reason: String| KisError::TokenCache {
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
    fn fingerprint_and_path_follow_the_shared_cache_naming() {
        let fp = fingerprint(&secret("k"), &secret("s"));
        assert_eq!(fp, &hex::encode(sha2::Sha256::digest(b"k:s"))[..16]);
        assert_eq!(
            cache_path(Path::new("state"), &fp),
            Path::new("state").join(format!("kis_token.paper.{fp}.json"))
        );
    }

    #[test]
    fn issuance_reply_takes_the_earlier_expiry_and_never_echoes_the_body() {
        let body = br#"{"access_token":"eyJ0eXAi.secret","token_type":"Bearer","expires_in":86400,"access_token_token_expired":"2026-09-23 23:00:00"}"#;
        let token = parse_issue_response(200, body, NOW).expect("token");
        assert_eq!(token.value.expose(), "eyJ0eXAi.secret");
        // 2026-09-23 23:00:00 KST = 14:00:00 UTC.
        let stamp = Utc
            .with_ymd_and_hms(2026, 9, 23, 14, 0, 0)
            .single()
            .expect("utc")
            .timestamp_nanos_opt()
            .expect("ns");
        assert_eq!(token.expires_at_ns, stamp.min(NOW + 86_400 * NS_PER_SEC));
        assert_eq!(token.issued_at_ns, Some(NOW));

        let only_lifetime =
            parse_issue_response(200, br#"{"access_token":"t","expires_in":"3600"}"#, NOW)
                .expect("token");
        assert_eq!(only_lifetime.expires_at_ns, NOW + 3600 * NS_PER_SEC);
        let neither = parse_issue_response(200, br#"{"access_token":"t"}"#, NOW).expect("token");
        assert_eq!(neither.expires_at_ns, NOW + 86_400 * NS_PER_SEC);

        let refused = parse_issue_response(
            403,
            br#"{"error_description":"secret-ish text","error_code":"TESTERR1"}"#,
            NOW,
        )
        .expect_err("refused");
        let text = refused.to_string();
        assert!(text.contains("403") && text.contains("TESTERR1"), "{text}");
        assert!(!text.contains("secret-ish"), "{text}");
        assert!(parse_issue_response(200, br#"{"access_token":""}"#, NOW).is_err());
    }

    #[test]
    fn egw00133_is_a_cooldown() {
        for reply in [
            &br#"{"error_description":"x","error_code":"EGW00133"}"#[..],
            &br#"{"rt_cd":"1","msg1":"x","msg_cd":"EGW00133"}"#[..],
        ] {
            assert!(matches!(
                parse_issue_response(403, reply, NOW),
                Err(KisError::TokenCooldown {
                    retry_after_ms: 60_000
                })
            ));
        }
    }

    #[test]
    fn refresh_margin_and_cooldown() {
        let token = AccessToken {
            value: secret("t"),
            expires_at_ns: NOW + 100 * NS_PER_SEC,
            issued_at_ns: Some(NOW),
        };
        assert!(token.usable_at(NOW + 69 * NS_PER_SEC));
        assert!(!token.usable_at(NOW + 70 * NS_PER_SEC), "30 s margin");
        check_issue_allowed(None, NOW).expect("never issued");
        check_issue_allowed(Some(NOW - 60 * NS_PER_SEC), NOW).expect("a minute ago");
        match check_issue_allowed(Some(NOW - 45 * NS_PER_SEC), NOW) {
            Err(KisError::TokenCooldown { retry_after_ms }) => assert_eq!(retry_after_ms, 15_000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cache_round_trips_and_refuses_a_foreign_file() {
        let dir = std::env::temp_dir().join(format!("sbk-token-{}", std::process::id()));
        let fp = "0123456789abcdef";
        let path = cache_path(&dir, fp);
        let token = AccessToken {
            value: secret("bearer-value"),
            expires_at_ns: NOW + 3600 * NS_PER_SEC,
            issued_at_ns: Some(NOW),
        };
        write_cache(&path, fp, &token).expect("written");
        let back = read_cache(&path, fp).expect("read");
        assert!(back.value.same_as(&token.value));
        assert_eq!(back.expires_at_ns, token.expires_at_ns);
        assert_eq!(back.issued_at_ns, Some(NOW));
        assert!(read_cache(&path, "fedcba9876543210").is_none());
        // A second write replaces the first in place.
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
        // A cache written by the stock-stream/Python format (no issued_at) reads.
        let legacy = format!(
            r#"{{"fingerprint":"{fp}","access_token":"x","expires_at_iso":"2026-09-23T14:00:00+00:00"}}"#
        );
        let parsed = parse_cache_document(fp, legacy.as_bytes()).expect("legacy");
        assert_eq!(parsed.issued_at_ns, None);
        assert!(parse_cache_document(fp, b"{not json").is_none());
    }
}

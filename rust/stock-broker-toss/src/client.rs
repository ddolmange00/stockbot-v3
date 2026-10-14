//! The Toss client (feature `net`): the token, the rate buckets, the request
//! record and the read `GET` with its retry rule. The typed reads are
//! `crate::read`; the writes are `crate::order` (feature `order-submit`).
//!
//! * Every request URL passes [`crate::host::check_rest_url`] immediately
//!   before it is sent.
//! * Every call waits its turn in its Rate Limits Group's bucket
//!   ([`crate::pacing::Pacer`]), fed by every answer's rate headers.
//! * Every request is recorded `(operation, method, path)` — never a query, a
//!   header or a body — so a read-only process can assert it sent no write
//!   ([`TossClient::writes_sent`]).
//! * The token is shared through the cache file ([`crate::auth`] module doc):
//!   a 401 that rejects it makes the next call re-read the file before
//!   issuing, and the rejected value is never taken back from the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::auth::{self, AccessToken};
use crate::config::TossCredentials;
use crate::endpoint::{Method, Operation, RateGroup};
use crate::error::{TossError, decode_result, error_from_response};
use crate::pacing::{CallKind, Decision, Observed, Pacer, RateHeaders, Spacing, decide};
use crate::secret::SecretString;
use crate::transport::Transport;
use crate::{host, wall_clock_ns};

/// The account header.
pub const ACCOUNT_HEADER: &str = "X-Tossinvest-Account";

/// What the client did, for a probe or a health line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ClientStats {
    /// Requests sent (token exchanges and retries included).
    pub requests: u64,
    /// Read retries taken.
    pub retries: u64,
    /// 429 answers received.
    pub rate_limited: u64,
    /// Tokens this process issued.
    pub tokens_issued: u64,
    /// Tokens taken from the cache file.
    pub tokens_from_cache: u64,
    /// Cache writes that failed (the token stayed in memory).
    pub token_cache_write_failures: u64,
    /// Write requests sent (`order-submit` only).
    pub writes_sent: u64,
}

/// One request as sent: the operation and the path, nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestRecord {
    /// The operation.
    pub operation: Operation,
    /// The method.
    pub method: &'static str,
    /// The path, ids filled, without the query.
    pub path: String,
}

/// `k=v&…`, every byte outside `[A-Za-z0-9-._~]` percent-encoded (the
/// encoder of `stock-broker-kis`; reqwest's `query` feature is not enabled in
/// the workspace).
pub fn encode_query(params: &[(&str, String)]) -> String {
    fn encode(text: &str, out: &mut String) {
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                out.push(char::from(byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    let mut out = String::new();
    for (index, (key, value)) in params.iter().enumerate() {
        if index > 0 {
            out.push('&');
        }
        encode(key, &mut out);
        out.push('=');
        encode(value, &mut out);
    }
    out
}

/// The headers of an API request: the bearer token and, when the operation
/// is an account's, `X-Tossinvest-Account`.
pub fn request_headers(
    token: &SecretString,
    account_seq: Option<i64>,
) -> Vec<(&'static str, String)> {
    let mut headers = vec![("Authorization", format!("Bearer {}", token.expose()))];
    if let Some(seq) = account_seq {
        headers.push((ACCOUNT_HEADER, seq.to_string()));
    }
    headers
}

/// The Toss client (module doc).
pub struct TossClient<T: Transport> {
    pub(crate) transport: T,
    credentials: TossCredentials,
    fingerprint: String,
    cache: Option<PathBuf>,
    token: Option<AccessToken>,
    rejected: Option<SecretString>,
    last_issued_ns: Option<i64>,
    issue_cooldown: Duration,
    pub(crate) pacer: Pacer,
    requests: Vec<RequestRecord>,
    pub(crate) stats: ClientStats,
}

impl<T: Transport> std::fmt::Debug for TossClient<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TossClient")
            .field("token_cache", &self.cache.is_some())
            .field("token_held", &self.token.is_some())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl<T: Transport> TossClient<T> {
    /// A client over `transport`. `token_cache_dir` holds the shared token
    /// file ([`crate::auth`]); `None` keeps the token in memory — and then no
    /// other process may use the same client id.
    pub fn new(
        transport: T,
        credentials: TossCredentials,
        token_cache_dir: Option<&Path>,
    ) -> TossClient<T> {
        let fingerprint = auth::fingerprint(credentials.client_id(), credentials.client_secret());
        TossClient {
            transport,
            cache: token_cache_dir.map(|dir| auth::cache_path(dir, &fingerprint)),
            fingerprint,
            credentials,
            token: None,
            rejected: None,
            last_issued_ns: None,
            issue_cooldown: auth::ISSUE_COOLDOWN,
            pacer: Pacer::new(Spacing::PRIOR),
            requests: Vec::new(),
            stats: ClientStats::default(),
        }
    }

    /// Replaces the spacing of groups whose headers have not been seen.
    #[must_use]
    pub fn with_spacing(mut self, spacing: Spacing) -> TossClient<T> {
        self.pacer = Pacer::new(spacing);
        self
    }

    /// Replaces the per-process issuance cooldown ([`auth::ISSUE_COOLDOWN`]).
    #[must_use]
    pub fn with_issue_cooldown(mut self, cooldown: Duration) -> TossClient<T> {
        self.issue_cooldown = cooldown;
        self
    }

    /// The counters so far.
    pub const fn stats(&self) -> ClientStats {
        self.stats
    }

    /// Every request sent since the last [`TossClient::clear_requests`].
    pub fn requests(&self) -> &[RequestRecord] {
        &self.requests
    }

    /// Clears the request record (the token stays).
    pub fn clear_requests(&mut self) {
        self.requests.clear();
    }

    /// How many recorded requests were writes — 0 in any build without
    /// `order-submit`, and the assertion a read-only process makes.
    pub fn writes_sent(&self) -> usize {
        self.requests
            .iter()
            .filter(|record| record.operation.is_write())
            .count()
    }

    /// The last rate headers seen per group.
    pub const fn rate_headers(&self) -> &BTreeMap<RateGroup, RateHeaders> {
        self.pacer.last_headers()
    }

    /// The token cache file, when one is configured.
    pub fn token_cache_path(&self) -> Option<&Path> {
        self.cache.as_deref()
    }

    pub(crate) fn url(path: &str) -> String {
        format!("{}{path}", host::REST_BASE)
    }

    pub(crate) fn record(&mut self, operation: Operation, path: &str) {
        self.stats.requests += 1;
        self.requests.push(RequestRecord {
            operation,
            method: operation.method().as_str(),
            path: path.to_string(),
        });
    }

    pub(crate) async fn pace(&mut self, group: RateGroup) {
        let wait = self.pacer.reserve(group, Instant::now());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    fn is_rejected(&self, value: &SecretString) -> bool {
        self.rejected
            .as_ref()
            .is_some_and(|rejected| rejected.same_as(value))
    }

    /// Forgets `used` after Toss refused it, so the next call takes another
    /// (from the cache file when another process issued one, else a new
    /// issuance) — never the same value back.
    pub(crate) fn reject_token(&mut self, used: &SecretString) {
        if self
            .token
            .as_ref()
            .is_some_and(|held| held.value.same_as(used))
        {
            self.token = None;
        }
        self.rejected = Some(used.clone());
    }

    /// The token to call with: the held one while usable, else the cache
    /// file's, else a new issuance — refused locally inside
    /// the issuance cooldown. Also what the realtime handshake sends.
    ///
    /// # Errors
    ///
    /// [`TossError::Clock`], [`TossError::TokenCooldown`],
    /// [`TossError::HostNotToss`], [`TossError::Transport`],
    /// [`TossError::RateLimited`], [`TossError::Auth`].
    pub async fn access_token(&mut self) -> Result<SecretString, TossError> {
        let now = wall_clock_ns()?;
        if let Some(held) = &self.token
            && held.usable_at(now)
            && !self.is_rejected(&held.value)
        {
            return Ok(held.value.clone());
        }
        if let Some(path) = &self.cache
            && let Some(cached) = auth::read_cache(path, &self.fingerprint)
            && cached.usable_at(now)
            && !self.is_rejected(&cached.value)
        {
            let value = cached.value.clone();
            self.token = Some(cached);
            self.stats.tokens_from_cache += 1;
            return Ok(value);
        }
        auth::check_issue_allowed_within(self.last_issued_ns, now, self.issue_cooldown)?;
        let op = Operation::IssueOAuth2Token;
        let url = Self::url(auth::TOKEN_PATH);
        host::check_rest_url(&url)?;
        self.pace(op.group()).await;
        self.record(op, auth::TOKEN_PATH);
        self.last_issued_ns = Some(now);
        let body = auth::token_request_body(
            self.credentials.client_id(),
            self.credentials.client_secret(),
        );
        let response = self
            .transport
            .post_form(&url, body.expose().to_string())
            .await
            .map_err(|stage| TossError::Transport { op, stage })?;
        let rate = response.rate_headers();
        self.pacer
            .observe(op.group(), Instant::now(), &rate, response.status);
        if response.status == 429 {
            self.stats.rate_limited += 1;
            return Err(error_from_response(
                op,
                429,
                &rate,
                response.header("x-request-id"),
                &response.body,
            ));
        }
        let issued = auth::parse_issue_response(response.status, &response.body, now)?;
        if let Some(path) = &self.cache
            && auth::write_cache(path, &self.fingerprint, &issued).is_err()
        {
            self.stats.token_cache_write_failures += 1;
        }
        self.stats.tokens_issued += 1;
        let value = issued.value.clone();
        self.token = Some(issued);
        self.rejected = None;
        Ok(value)
    }

    /// One read: `GET path?query`, decoded from the `{"result": …}` envelope,
    /// with the read retry rule ([`crate::pacing::decide`]).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the token or the call, after the retries the rule
    /// allows; [`TossError::Redirected`] for a 3xx (never followed);
    /// [`TossError::Decode`] for a body off the documented shape.
    pub async fn get_result<R: DeserializeOwned>(
        &mut self,
        op: Operation,
        path: &str,
        account_seq: Option<i64>,
        query: &[(&str, String)],
    ) -> Result<R, TossError> {
        if op.method() != Method::Get {
            return Err(TossError::InvalidRequest {
                field: "operation",
                reason: format!("{op} is not a read"),
            });
        }
        let url = if query.is_empty() {
            Self::url(path)
        } else {
            format!("{}?{}", Self::url(path), encode_query(query))
        };
        host::check_rest_url(&url)?;
        let mut attempt: u32 = 0;
        let mut refreshed = false;
        loop {
            let token = self.access_token().await?;
            let headers = request_headers(&token, account_seq);
            self.pace(op.group()).await;
            self.record(op, path);
            let sent = self.transport.get(&url, &headers).await;
            let (observed, error) = match sent {
                Err(stage) => (Observed::Transport, TossError::Transport { op, stage }),
                Ok(response) => {
                    let rate = response.rate_headers();
                    self.pacer
                        .observe(op.group(), Instant::now(), &rate, response.status);
                    match response.status {
                        200..=299 => return decode_result(op, &response.body),
                        300..=399 => {
                            return Err(TossError::Redirected {
                                op,
                                http_status: response.status,
                            });
                        }
                        status => {
                            let error = error_from_response(
                                op,
                                status,
                                &rate,
                                response.header("x-request-id"),
                                &response.body,
                            );
                            let observed = if status == 429 {
                                self.stats.rate_limited += 1;
                                Observed::RateLimited
                            } else if error.is_token_rejected() {
                                Observed::TokenRejected
                            } else if status >= 500 {
                                Observed::ServerError
                            } else {
                                Observed::Refused
                            };
                            (observed, error)
                        }
                    }
                }
            };
            match decide(CallKind::Read, observed, attempt, refreshed) {
                Decision::Stop => {
                    if matches!(observed, Observed::TokenRejected) {
                        self.reject_token(&token);
                    }
                    return Err(error);
                }
                Decision::RetryAfter(wait) => {
                    self.stats.retries += 1;
                    if !wait.is_zero() {
                        tokio::time::sleep(wait).await;
                    }
                }
                Decision::RefreshTokenAndRetry => {
                    self.stats.retries += 1;
                    refreshed = true;
                    self.reject_token(&token);
                }
            }
            attempt += 1;
        }
    }

    /// [`TossClient::get_result`] without a model: the raw `result`.
    ///
    /// # Errors
    ///
    /// As [`TossClient::get_result`].
    pub async fn get_value(
        &mut self,
        op: Operation,
        path: &str,
        account_seq: Option<i64>,
        query: &[(&str, String)],
    ) -> Result<Value, TossError> {
        self.get_result::<Value>(op, path, account_seq, query).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_headers() {
        assert_eq!(
            encode_query(&[
                ("status", "OPEN".to_string()),
                ("symbols", "005930,000660".to_string())
            ]),
            "status=OPEN&symbols=005930%2C000660"
        );
        let token = SecretString::new("tok").expect("token");
        assert_eq!(
            request_headers(&token, Some(3)),
            vec![
                ("Authorization", "Bearer tok".to_string()),
                ("X-Tossinvest-Account", "3".to_string())
            ]
        );
        assert_eq!(request_headers(&token, None).len(), 1);
    }
}

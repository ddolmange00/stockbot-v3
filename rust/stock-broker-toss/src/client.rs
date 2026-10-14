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
//! * The token is the client id's one shared token ([`crate::auth`] module
//!   doc): [`obtain_token`] runs the algorithm — held, else the cache file,
//!   else the issuance lock, a re-read, the cooldown, one issuance and the
//!   cache write — for this client and for any other ([`TokenIssuer`]:
//!   `stock-broker-view` drives the same function with its own issuance
//!   request). A 401 that rejects the token makes the next call re-read the
//!   file before issuing; the rejected value is never taken back.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::auth::{self, AccessToken, IssuanceLock, TokenSource, TokenStore};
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

/// Waits for the issuance lock of `store`'s cache file, polling every
/// [`auth::LOCK_POLL`], at most `timeout` — contention is waited out, never
/// skipped. A store without a cache file needs no lock.
///
/// # Errors
///
/// [`TossError::TokenLockBusy`] after `timeout`; [`TossError::TokenCache`]
/// when the lock file cannot be opened or locked. Either way: do not issue.
pub async fn acquire_issuance_lock(
    store: &TokenStore,
    timeout: Duration,
) -> Result<IssuanceLock, TossError> {
    let Some(cache) = store.cache_path() else {
        return Ok(IssuanceLock::unshared());
    };
    let started = tokio::time::Instant::now();
    loop {
        if let Some(lock) = auth::try_issuance_lock(cache)? {
            return Ok(lock);
        }
        let waited = started.elapsed();
        if waited >= timeout {
            return Err(TossError::TokenLockBusy {
                waited_ms: u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
            });
        }
        tokio::time::sleep(auth::LOCK_POLL.min(timeout - waited)).await;
    }
}

/// The one issuance request of a token holder: called by [`obtain_token`]
/// only under the issuance lock, after the cooldown. The issuer owns its
/// request record, its pacing and its retry policy; it states the token's
/// expiry from its own clock read after the answer.
#[allow(async_fn_in_trait)]
pub trait TokenIssuer {
    /// The issuer's failure.
    type Error;
    /// Sends the issuance.
    async fn issue(&mut self) -> Result<AccessToken, Self::Error>;
}

/// Why [`obtain_token`] gave no token.
#[derive(Debug)]
pub enum TokenError<E> {
    /// The store: the clock, the lock (busy or unusable), the cooldown.
    /// Nothing was issued.
    Store(TossError),
    /// The issuer's request failed.
    Issue(E),
}

/// The shared token algorithm ([`crate::auth`] module doc, steps 1–6): the
/// held or cached token; else the lock, a re-read, the cooldown, one
/// issuance through `issuer`, the cache write, the release.
///
/// # Errors
///
/// [`TokenError::Store`] or [`TokenError::Issue`].
pub async fn obtain_token<I: TokenIssuer>(
    store: &mut TokenStore,
    issuer: &mut I,
    lock_timeout: Duration,
) -> Result<(SecretString, TokenSource), TokenError<I::Error>> {
    let now = wall_clock_ns().map_err(TokenError::Store)?;
    if let Some(found) = store.current(now) {
        return Ok(found);
    }
    let lock = acquire_issuance_lock(store, lock_timeout)
        .await
        .map_err(TokenError::Store)?;
    // Another process may have issued while this one waited.
    let now = wall_clock_ns().map_err(TokenError::Store)?;
    if let Some(found) = store.current(now) {
        return Ok(found);
    }
    store.begin_issue(&lock, now).map_err(TokenError::Store)?;
    let issued = issuer.issue().await.map_err(TokenError::Issue)?;
    let value = store.store_issued(&lock, issued);
    drop(lock);
    Ok((value, TokenSource::Issued))
}

/// This client's issuer: one `POST /oauth2/token` (paced in `AUTH`,
/// recorded), never retried; a 429 is [`TossError::RateLimited`].
struct ClientIssuer<'a, T: Transport> {
    transport: &'a T,
    credentials: &'a TossCredentials,
    pacer: &'a mut Pacer,
    requests: &'a mut Vec<RequestRecord>,
    stats: &'a mut ClientStats,
}

impl<T: Transport> TokenIssuer for ClientIssuer<'_, T> {
    type Error = TossError;

    async fn issue(&mut self) -> Result<AccessToken, TossError> {
        let op = Operation::IssueOAuth2Token;
        let url = format!("{}{}", host::REST_BASE, auth::TOKEN_PATH);
        host::check_rest_url(&url)?;
        let wait = self.pacer.reserve(op.group(), Instant::now());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        self.stats.requests += 1;
        self.requests.push(RequestRecord {
            operation: op,
            method: op.method().as_str(),
            path: auth::TOKEN_PATH.to_string(),
        });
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
        auth::parse_issue_response(response.status, &response.body, wall_clock_ns()?)
    }
}

/// The Toss client (module doc).
pub struct TossClient<T: Transport> {
    pub(crate) transport: T,
    credentials: TossCredentials,
    tokens: TokenStore,
    lock_timeout: Duration,
    pub(crate) pacer: Pacer,
    requests: Vec<RequestRecord>,
    pub(crate) stats: ClientStats,
}

impl<T: Transport> std::fmt::Debug for TossClient<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TossClient")
            .field("token_cache", &self.tokens.cache_path().is_some())
            .field("token_held", &self.tokens.held_expires_at_ns().is_some())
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
            tokens: TokenStore::new(fingerprint, token_cache_dir),
            lock_timeout: auth::LOCK_TIMEOUT,
            credentials,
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
        self.tokens.set_cooldown(cooldown);
        self
    }

    /// Replaces the wait for another process's issuance lock
    /// ([`auth::LOCK_TIMEOUT`]).
    #[must_use]
    pub fn with_lock_timeout(mut self, timeout: Duration) -> TossClient<T> {
        self.lock_timeout = timeout;
        self
    }

    /// The counters so far (the token counters are the shared store's).
    pub fn stats(&self) -> ClientStats {
        let tokens = self.tokens.stats();
        ClientStats {
            tokens_issued: tokens.issued,
            tokens_from_cache: tokens.from_cache,
            token_cache_write_failures: tokens.cache_write_failures,
            ..self.stats
        }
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
        self.tokens.cache_path()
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

    /// Forgets `used` after Toss refused it ([`TokenStore::reject`]): the
    /// next call takes the cache file's token when another process refreshed,
    /// else issues — never the same value back.
    pub(crate) fn reject_token(&mut self, used: &SecretString) {
        self.tokens.reject(used);
    }

    /// The token to call with — [`obtain_token`] with this client's issuer.
    /// Also what the realtime handshake sends.
    ///
    /// # Errors
    ///
    /// [`TossError::Clock`], [`TossError::TokenLockBusy`],
    /// [`TossError::TokenCache`], [`TossError::TokenCooldown`],
    /// [`TossError::HostNotToss`], [`TossError::Transport`],
    /// [`TossError::RateLimited`], [`TossError::Auth`].
    pub async fn access_token(&mut self) -> Result<SecretString, TossError> {
        let mut issuer = ClientIssuer {
            transport: &self.transport,
            credentials: &self.credentials,
            pacer: &mut self.pacer,
            requests: &mut self.requests,
            stats: &mut self.stats,
        };
        match obtain_token(&mut self.tokens, &mut issuer, self.lock_timeout).await {
            Ok((token, _)) => Ok(token),
            Err(TokenError::Store(error) | TokenError::Issue(error)) => Err(error),
        }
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

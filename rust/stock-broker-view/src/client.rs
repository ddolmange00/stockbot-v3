//! The Toss Securities read client — `GET` on eight paths and the OAuth2
//! client-credentials `POST`, nothing else
//! (`stockbot/integrations/toss/read_only_client.py`, then the order window's
//! limits, lead 2026-10-14).
//!
//! Order creation, modification and cancellation are **structurally absent**:
//! the only request builders are [`TossPath`]'s eight variants (all `GET`) and
//! the token request. `GET /api/v1/orders` is order *history*; the account's
//! sellable quantity, commissions and a symbol's price limits are reads of what
//! an order would meet, never an order. Every request is recorded (method,
//! path) for the attempt receipt, and [`unauthorized_calls`] re-checks that
//! record against the allowlist before anything is committed
//! (`precommit_guard`); `POST /api/v1/orders` is never on it.
//!
//! Throttling and retries are the Python transport's, per the spec's Rate
//! Limits Group ([`TossPath::group`], `stock_broker_toss::endpoint`: buying
//! power, sellable quantity and commissions share `ORDER_INFO`'s bucket, a
//! price limit is `MARKET_DATA`): a documented minimum interval per group
//! (`ACCOUNT` 1 s, the others 0.2 s) tightened by `X-RateLimit-*`,
//! `Retry-After` on 429 (at most 30 s), one token refresh on a rejected token,
//! and two retries of a timeout or network failure with a 1 s, 2 s backoff.
//!
//! # What comes from `stock-broker-toss`
//!
//! Lead decision 2026-10-14: one Toss client id, one token — Toss keeps one
//! valid token per client and an issuance revokes the previous one, so this
//! process and the live execd must not hold two.
//!
//! * **The token** is `stock-broker-toss`'s shared token: the
//!   [`TokenStore`] (cache file `toss_token.<fp16>.json` + issuance lock
//!   `….json.lock` under the directory of [`TossClient::with_token_cache_dir`])
//!   driven by `stock_broker_toss::client::obtain_token`, the function the live
//!   venue calls. This client's issuer keeps the Python issuance request: a 429
//!   retried twice after `Retry-After` (at most 30 s), every attempt recorded
//!   `("POST", "/oauth2/token")`, `token_type` exactly `Bearer` and an integer
//!   `expires_in` > 0, a refusal as `TossAuthError` with the OAuth `error`. The
//!   token is used until 30 s before its stated expiry, as before.
//! * **The transport boundary** — [`Transport`], [`HttpResponse`],
//!   [`HttpFailure`] — is the crate's; [`ReqwestTransport`] stays this
//!   crate's client (an optional user agent for the USD/KRW read, redirects
//!   followed as before) and names its failures so the Python classes survive
//!   ([`TossError::failure_kind`]).
//! * [`form_encode`] and [`BASE_URL`].
//!
//! Two differences from the Python client, both required by the shared token:
//!
//! * a 401 `token-revoked` or `invalid-token` takes a fresh token exactly as
//!   `expired-token` did (one refresh per call): `token-revoked` is how another
//!   holder's issuance shows, and the fresh token is the file's when that
//!   holder wrote one;
//! * a refusal of the token store — the issuance lock held by another process
//!   past 15 s, the 10 s issuance cooldown, an unusable lock or cache file, the
//!   clock — is [`TossError::Token`] (`TossTokenError`): nothing was issued.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use stock_broker_toss::auth::{self, AccessToken, TokenStore};
use stock_broker_toss::client::{TokenError, TokenIssuer, obtain_token};
use stock_broker_toss::endpoint::{Operation, RateGroup};
use stock_broker_toss::error::codes::TOKEN_REJECTED;
use stock_broker_toss::model::{
    Commission, ExchangeRateResponse, PriceLimitResponse, SellableQuantityResponse,
};
use stock_broker_toss::secret::SecretString;
use stock_broker_toss::value::TossDecimal;
use tokio::time::Instant;

use crate::env::Secret;

pub use stock_broker_toss::auth::form_encode;
pub use stock_broker_toss::error::HttpFailure;
pub use stock_broker_toss::transport::{HttpResponse, Transport};

/// Production base URL (`stock_broker_toss::host::REST_BASE`).
pub const BASE_URL: &str = stock_broker_toss::host::REST_BASE;
const TOKEN_PATH: &str = auth::TOKEN_PATH;
const MAX_RETRIES: u32 = 2;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

/// The eight readable paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TossPath {
    /// `GET /api/v1/accounts` (no account header).
    Accounts,
    /// `GET /api/v1/holdings`.
    Holdings,
    /// `GET /api/v1/buying-power?currency=KRW|USD`.
    BuyingPower,
    /// `GET /api/v1/orders?status=OPEN|CLOSED` — history only.
    Orders,
    /// `GET /api/v1/sellable-quantity?symbol=` — what a sell of a held symbol may be.
    SellableQuantity,
    /// `GET /api/v1/commissions` — the account's commission rates.
    Commissions,
    /// `GET /api/v1/price-limits?symbol=` (no account header) — a symbol's daily limits.
    PriceLimits,
    /// `GET /api/v1/exchange-rate?baseCurrency=USD&quoteCurrency=KRW` (no account header) —
    /// the broker's 1-minute display rate, for the capital snapshot's USD.
    ExchangeRate,
}

impl TossPath {
    /// Every readable path — the allowlist ([`unauthorized_calls`]).
    pub const ALL: [TossPath; 8] = [
        TossPath::Accounts,
        TossPath::Holdings,
        TossPath::BuyingPower,
        TossPath::Orders,
        TossPath::SellableQuantity,
        TossPath::Commissions,
        TossPath::PriceLimits,
        TossPath::ExchangeRate,
    ];

    /// The spec's operation (`stock_broker_toss::endpoint`): its path and its
    /// rate group are the spec's own.
    pub const fn operation(self) -> Operation {
        match self {
            TossPath::Accounts => Operation::GetAccounts,
            TossPath::Holdings => Operation::GetHoldings,
            TossPath::BuyingPower => Operation::GetBuyingPower,
            TossPath::Orders => Operation::GetOrders,
            TossPath::SellableQuantity => Operation::GetSellableQuantity,
            TossPath::Commissions => Operation::GetCommissions,
            TossPath::PriceLimits => Operation::GetPriceLimit,
            TossPath::ExchangeRate => Operation::GetExchangeRate,
        }
    }

    /// The path.
    pub const fn path(self) -> &'static str {
        self.operation().path_template()
    }

    /// The Rate Limits Group the spec puts it in — the pacing bucket.
    pub const fn group(self) -> RateGroup {
        self.operation().group()
    }

    const fn documented_interval(self) -> Duration {
        match self.group() {
            RateGroup::Account => Duration::from_secs(1),
            _ => Duration::from_millis(200),
        }
    }
}

/// `_unauthorized_call_count(requests)`: calls outside the fixed contract —
/// any method but `GET` on the [`TossPath::ALL`] paths, any other path, a token
/// request that is not a `POST`.
pub fn unauthorized_calls(requests: &[(String, String)]) -> usize {
    requests
        .iter()
        .filter(|(method, path)| {
            if path == TOKEN_PATH {
                method != "POST"
            } else {
                !TossPath::ALL.iter().any(|read| read.path() == path) || method != "GET"
            }
        })
        .count()
}

/// The `result` of a `200` read as the spec's schema, or `malformed-response`.
fn result_of<R: serde::de::DeserializeOwned>(payload: &Value) -> Result<R, TossError> {
    payload
        .get("result")
        .cloned()
        .and_then(|result| serde_json::from_value(result).ok())
        .ok_or_else(malformed)
}

/// The body as JSON, when it is.
fn json(response: &HttpResponse) -> Option<Value> {
    serde_json::from_slice(&response.body).ok()
}

/// `reqwest` over rustls, one connection pool for the process.
#[derive(Clone, Debug)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

/// The failure of a request as [`TossError::failure_kind`] names it: a
/// timeout — while connecting too — is `Timeout`/`ConnectTimeout`
/// (`TimeoutException`), anything else a network failure (`NetworkError`),
/// exactly the `is_timeout()` split of the Python port.
fn failure(error: &reqwest::Error, reading_body: bool) -> HttpFailure {
    if reading_body {
        if error.is_timeout() {
            HttpFailure::Timeout
        } else {
            HttpFailure::ReadBody
        }
    } else {
        stock_broker_toss::transport::send_failure(error)
    }
}

impl ReqwestTransport {
    /// A client with a total `timeout` per request.
    ///
    /// # Errors
    ///
    /// The TLS stack could not be built.
    pub fn new(timeout: Duration, user_agent: Option<&str>) -> Result<ReqwestTransport, String> {
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .pool_max_idle_per_host(2);
        if let Some(agent) = user_agent {
            builder = builder.user_agent(agent.to_string());
        }
        Ok(ReqwestTransport {
            client: builder.build().map_err(|e| e.to_string())?,
        })
    }

    async fn finish(
        result: reqwest::Result<reqwest::Response>,
    ) -> Result<HttpResponse, HttpFailure> {
        let response = result.map_err(|error| failure(&error, false))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                Some((
                    name.as_str().to_ascii_lowercase(),
                    value.to_str().ok()?.to_string(),
                ))
            })
            .collect();
        let body = response
            .bytes()
            .await
            .map_err(|error| failure(&error, true))?;
        Ok(HttpResponse {
            status,
            headers,
            body: body.to_vec(),
        })
    }
}

impl Transport for ReqwestTransport {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        let mut request = self.client.get(url);
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        Self::finish(request.send().await).await
    }

    async fn post_form(&self, url: &str, body: String) -> Result<HttpResponse, HttpFailure> {
        let request = self
            .client
            .post(url)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body);
        Self::finish(request.send().await).await
    }
}

/// A Toss failure, redacted: status and code, never a body or a credential.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TossError {
    /// `TossApiError`.
    #[error("Toss API failed: http={http_status} code={} request_id={}", code.as_deref().unwrap_or("UNKNOWN"), request_id.as_deref().unwrap_or("UNKNOWN"))]
    Api {
        /// HTTP status.
        http_status: u16,
        /// `error.code`.
        code: Option<String>,
        /// `error.requestId` / `X-Request-Id`.
        request_id: Option<String>,
    },
    /// `TossAuthError`.
    #[error("Toss OAuth failed: http={http_status} error={}", error.as_deref().unwrap_or("UNKNOWN"))]
    Auth {
        /// HTTP status.
        http_status: u16,
        /// `error`.
        error: Option<String>,
    },
    /// No response.
    #[error("Toss transport: {0:?}")]
    Transport(HttpFailure),
    /// The shared token store refused before anything was issued (module
    /// doc): `token-lock-busy`, `token-issuance-cooldown`, `token-cache`,
    /// `clock`.
    #[error("Toss token store: {code}")]
    Token {
        /// The refusal, fixed words.
        code: String,
    },
}

impl TossError {
    /// The Python exception class the attempt receipt names
    /// (`TossTokenError` for a store refusal, which Python could not have).
    pub const fn failure_kind(&self) -> &'static str {
        match self {
            TossError::Api { .. } => "TossApiError",
            TossError::Auth { .. } => "TossAuthError",
            TossError::Transport(HttpFailure::Timeout | HttpFailure::ConnectTimeout) => {
                "TimeoutException"
            }
            TossError::Transport(_) => "NetworkError",
            TossError::Token { .. } => "TossTokenError",
        }
    }

    /// `http_status`, when there was a response.
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            TossError::Api { http_status, .. } | TossError::Auth { http_status, .. } => {
                Some(*http_status)
            }
            TossError::Transport(_) | TossError::Token { .. } => None,
        }
    }

    /// `code` / `error` / the store's refusal.
    pub fn error_code(&self) -> Option<String> {
        match self {
            TossError::Api { code, .. } => code.clone(),
            TossError::Auth { error, .. } => error.clone(),
            TossError::Transport(_) => None,
            TossError::Token { code } => Some(code.clone()),
        }
    }
}

/// The word a token-store refusal is recorded under.
fn store_refusal(error: &stock_broker_toss::TossError) -> &'static str {
    match error {
        stock_broker_toss::TossError::TokenLockBusy { .. } => "token-lock-busy",
        stock_broker_toss::TossError::TokenCooldown { .. } => "token-issuance-cooldown",
        stock_broker_toss::TossError::TokenCache { .. } => "token-cache",
        stock_broker_toss::TossError::Clock => "clock",
        _ => "token-store",
    }
}

fn malformed() -> TossError {
    TossError::Api {
        http_status: 200,
        code: Some("malformed-response".to_string()),
        request_id: None,
    }
}

fn malformed_token() -> TossError {
    TossError::Auth {
        http_status: 200,
        error: Some("malformed-response".into()),
    }
}

/// This client's issuance request (module doc): the Python token exchange,
/// called by `obtain_token` only under the shared issuance lock.
struct ViewIssuer<'a, T: Transport> {
    transport: &'a T,
    url: String,
    client_id: &'a Secret,
    client_secret: &'a Secret,
    requests: &'a mut Vec<(String, String)>,
}

impl<T: Transport> TokenIssuer for ViewIssuer<'_, T> {
    type Error = TossError;

    async fn issue(&mut self) -> Result<AccessToken, TossError> {
        let body = format!(
            "grant_type=client_credentials&client_id={}&client_secret={}",
            form_encode(self.client_id.expose()),
            form_encode(self.client_secret.expose())
        );
        for attempt in 0..=MAX_RETRIES {
            self.requests.push(("POST".into(), TOKEN_PATH.into()));
            let response = self
                .transport
                .post_form(&self.url, body.clone())
                .await
                .map_err(TossError::Transport)?;
            if response.status == 200 {
                let payload = json(&response).ok_or_else(malformed_token)?;
                let token = payload.get("access_token").and_then(Value::as_str);
                let kind = payload.get("token_type").and_then(Value::as_str);
                let expires_in = payload
                    .get("expires_in")
                    .filter(|v| v.is_i64() || v.is_u64())
                    .and_then(Value::as_i64);
                return match (token, kind, expires_in) {
                    (Some(token), Some("Bearer"), Some(expires_in))
                        if !token.is_empty() && expires_in > 0 =>
                    {
                        let value = SecretString::new(token).ok_or_else(malformed_token)?;
                        // The expiry is stated from the answer's instant, as
                        // the Python client held it (`now + expires_in`, used
                        // until 30 s before).
                        let now =
                            stock_broker_toss::wall_clock_ns().map_err(|_| TossError::Token {
                                code: "clock".to_string(),
                            })?;
                        Ok(AccessToken {
                            value,
                            expires_at_ns: now
                                .saturating_add(expires_in.saturating_mul(1_000_000_000)),
                            issued_at_ns: Some(now),
                        })
                    }
                    _ => Err(malformed_token()),
                };
            }
            if response.status == 429 && attempt < MAX_RETRIES {
                let wait = retry_after(&response, attempt);
                tokio::time::sleep(wait.min(MAX_RETRY_AFTER)).await;
                continue;
            }
            let error = json(&response)
                .and_then(|p| p.get("error").and_then(Value::as_str).map(str::to_string));
            return Err(TossError::Auth {
                http_status: response.status,
                error,
            });
        }
        Err(TossError::Auth {
            http_status: 0,
            error: Some("retry state".into()),
        })
    }
}

/// The read client.
pub struct TossClient<T: Transport> {
    transport: T,
    base_url: String,
    client_id: Secret,
    client_secret: Secret,
    tokens: TokenStore,
    lock_timeout: Duration,
    /// When the next call of each Rate Limits Group may go.
    next_allowed: HashMap<RateGroup, Instant>,
    /// Every request made, `(method, path)`, in order.
    pub requests: Vec<(String, String)>,
    /// The last rate headers seen per path.
    pub rate_limits: BTreeMap<String, BTreeMap<String, String>>,
}

impl<T: Transport> TossClient<T> {
    /// A client over `transport`. The token is held in this process only
    /// until [`TossClient::with_token_cache_dir`] names the shared cache.
    pub fn new(transport: T, base_url: &str, client_id: Secret, client_secret: Secret) -> Self {
        let fingerprint = auth::fingerprint_of(client_id.expose(), client_secret.expose());
        TossClient {
            transport,
            base_url: base_url.trim_end_matches('/').to_string(),
            client_id,
            client_secret,
            tokens: TokenStore::new(fingerprint, None),
            lock_timeout: auth::LOCK_TIMEOUT,
            next_allowed: HashMap::new(),
            requests: Vec::new(),
            rate_limits: BTreeMap::new(),
        }
    }

    /// Shares the client id's one token through `dir` — the directory every
    /// process of the client id uses (`stock_broker_toss::auth::TOKEN_CACHE_REL`
    /// under the repository root in production).
    #[must_use]
    pub fn with_token_cache_dir(mut self, dir: &Path) -> Self {
        let fingerprint =
            auth::fingerprint_of(self.client_id.expose(), self.client_secret.expose());
        self.tokens = TokenStore::new(fingerprint, Some(dir));
        self
    }

    /// Replaces the wait for another process's issuance lock
    /// (`stock_broker_toss::auth::LOCK_TIMEOUT`).
    #[must_use]
    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// The shared token cache file, when one is configured.
    pub fn token_cache_path(&self) -> Option<&Path> {
        self.tokens.cache_path()
    }

    /// Clears the per-cycle request record (the token stays cached).
    pub fn begin_cycle(&mut self) {
        self.requests.clear();
        self.rate_limits.clear();
    }

    /// The token to call with: the shared algorithm with this client's
    /// issuer (module doc).
    async fn token(&mut self) -> Result<SecretString, TossError> {
        let mut issuer = ViewIssuer {
            transport: &self.transport,
            url: format!("{}{TOKEN_PATH}", self.base_url),
            client_id: &self.client_id,
            client_secret: &self.client_secret,
            requests: &mut self.requests,
        };
        match obtain_token(&mut self.tokens, &mut issuer, self.lock_timeout).await {
            Ok((token, _)) => Ok(token),
            Err(TokenError::Issue(error)) => Err(error),
            Err(TokenError::Store(error)) => Err(TossError::Token {
                code: store_refusal(&error).to_string(),
            }),
        }
    }

    fn note_rate_headers(&mut self, path: TossPath, response: &HttpResponse) {
        let seen: BTreeMap<String, String> = [
            "X-RateLimit-Limit",
            "X-RateLimit-Remaining",
            "X-RateLimit-Reset",
            "Retry-After",
        ]
        .into_iter()
        .filter_map(|name| Some((name.to_string(), response.header(name)?.to_string())))
        .collect();
        if !seen.is_empty() {
            self.rate_limits.insert(path.path().to_string(), seen);
        }
        let limit: f64 = response
            .header("X-RateLimit-Limit")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0.0);
        let mut delay = if limit > 0.0 {
            Duration::from_secs_f64(1.0 / limit)
        } else {
            path.documented_interval()
        };
        let remaining: Option<i64> = response
            .header("X-RateLimit-Remaining")
            .and_then(|v| v.trim().parse().ok());
        let reset: Option<f64> = response
            .header("X-RateLimit-Reset")
            .and_then(|v| v.trim().parse().ok());
        if let (Some(0), Some(reset)) = (remaining, reset)
            && reset >= 0.0
            && reset.is_finite()
        {
            delay = delay.max(Duration::from_secs_f64(reset.min(3600.0)));
        }
        self.next_allowed
            .insert(path.group(), Instant::now() + delay.min(MAX_RETRY_AFTER));
    }

    async fn get(
        &mut self,
        path: TossPath,
        account_seq: Option<i64>,
        query: &[(&str, String)],
    ) -> Result<Value, TossError> {
        if let Some(at) = self.next_allowed.get(&path.group()) {
            tokio::time::sleep_until(*at).await;
        }
        let mut url = format!("{}{}", self.base_url, path.path());
        if !query.is_empty() {
            let pairs: Vec<String> = query
                .iter()
                .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
                .collect();
            url.push('?');
            url.push_str(&pairs.join("&"));
        }
        // True for the attempt right after a token refresh: a second
        // rejection then is final (the Python `force_refresh`).
        let mut just_refreshed = false;
        for attempt in 0..=MAX_RETRIES {
            let token = self.token().await?;
            let mut headers = vec![("Authorization", format!("Bearer {}", token.expose()))];
            if let Some(seq) = account_seq {
                headers.push(("X-Tossinvest-Account", seq.to_string()));
            }
            self.next_allowed
                .insert(path.group(), Instant::now() + path.documented_interval());
            self.requests.push(("GET".into(), path.path().into()));
            let response = match self.transport.get(&url, &headers).await {
                Ok(response) => response,
                Err(failure) => {
                    if attempt >= MAX_RETRIES {
                        return Err(TossError::Transport(failure));
                    }
                    tokio::time::sleep(Duration::from_secs(1 << attempt).min(MAX_RETRY_AFTER))
                        .await;
                    just_refreshed = false;
                    continue;
                }
            };
            self.note_rate_headers(path, &response);
            if response.status == 200 {
                return match json(&response) {
                    Some(payload @ Value::Object(_)) => Ok(payload),
                    _ => Err(malformed()),
                };
            }
            let (code, request_id) = error_fields(&response);
            if response.status == 401
                && code
                    .as_deref()
                    .is_some_and(|code| TOKEN_REJECTED.contains(&code))
                && !just_refreshed
            {
                self.tokens.reject(&token);
                just_refreshed = true;
                continue;
            }
            if response.status == 429 && attempt < MAX_RETRIES {
                tokio::time::sleep(retry_after(&response, attempt).min(MAX_RETRY_AFTER)).await;
                just_refreshed = false;
                continue;
            }
            return Err(TossError::Api {
                http_status: response.status,
                code,
                request_id,
            });
        }
        Err(TossError::Api {
            http_status: 0,
            code: Some("retry state".into()),
            request_id: None,
        })
    }

    /// `GET /api/v1/accounts`.
    ///
    /// # Errors
    ///
    /// [`TossError`].
    pub async fn accounts(&mut self) -> Result<Value, TossError> {
        self.get(TossPath::Accounts, None, &[]).await
    }

    /// `GET /api/v1/holdings`.
    ///
    /// # Errors
    ///
    /// [`TossError`].
    pub async fn holdings(&mut self, account_seq: i64) -> Result<Value, TossError> {
        self.get(TossPath::Holdings, Some(account_seq), &[]).await
    }

    /// `GET /api/v1/buying-power` for `KRW` or `USD` → `cashBuyingPower`.
    ///
    /// # Errors
    ///
    /// [`TossError`]; a response without the string is `malformed-response`.
    pub async fn buying_power(&mut self, account_seq: i64, usd: bool) -> Result<String, TossError> {
        let currency = if usd { "USD" } else { "KRW" };
        let payload = self
            .get(
                TossPath::BuyingPower,
                Some(account_seq),
                &[("currency", currency.to_string())],
            )
            .await?;
        crate::snapshot::parse_buying_power(&payload).map_err(|_| malformed())
    }

    /// `GET /api/v1/orders?status=…&limit=100[&cursor=…]` — history.
    ///
    /// # Errors
    ///
    /// [`TossError`].
    pub async fn list_orders(
        &mut self,
        account_seq: i64,
        closed: bool,
        cursor: Option<&str>,
    ) -> Result<Value, TossError> {
        let mut query = vec![
            ("status", if closed { "CLOSED" } else { "OPEN" }.to_string()),
            ("limit", "100".to_string()),
        ];
        if let Some(cursor) = cursor {
            query.push(("cursor", cursor.to_string()));
        }
        self.get(TossPath::Orders, Some(account_seq), &query).await
    }

    /// `GET /api/v1/sellable-quantity?symbol=` → how much of `symbol` the
    /// account may sell now (US may be fractional).
    ///
    /// # Errors
    ///
    /// [`TossError`]; a response off the schema is `malformed-response`.
    pub async fn sellable_quantity(
        &mut self,
        account_seq: i64,
        symbol: &str,
    ) -> Result<TossDecimal, TossError> {
        let payload = self
            .get(
                TossPath::SellableQuantity,
                Some(account_seq),
                &[("symbol", symbol.to_string())],
            )
            .await?;
        result_of::<SellableQuantityResponse>(&payload).map(|r| r.sellable_quantity)
    }

    /// `GET /api/v1/commissions` → the account's commission rates per market.
    ///
    /// # Errors
    ///
    /// [`TossError`]; a response off the schema is `malformed-response`.
    pub async fn commissions(&mut self, account_seq: i64) -> Result<Vec<Commission>, TossError> {
        let payload = self
            .get(TossPath::Commissions, Some(account_seq), &[])
            .await?;
        result_of(&payload)
    }

    /// `GET /api/v1/price-limits?symbol=` → the symbol's upper and lower limit
    /// (`null` where the market has none — US).
    ///
    /// # Errors
    ///
    /// [`TossError`]; a response off the schema is `malformed-response`.
    pub async fn price_limit(&mut self, symbol: &str) -> Result<PriceLimitResponse, TossError> {
        let payload = self
            .get(
                TossPath::PriceLimits,
                None,
                &[("symbol", symbol.to_string())],
            )
            .await?;
        result_of(&payload)
    }

    /// `GET /api/v1/exchange-rate?baseCurrency=USD&quoteCurrency=KRW` → the broker's USD/KRW
    /// display rate now (`validFrom`–`validUntil`, about a minute).
    ///
    /// # Errors
    ///
    /// [`TossError`]; a response off the schema is `malformed-response`.
    pub async fn usd_krw(&mut self) -> Result<ExchangeRateResponse, TossError> {
        let payload = self
            .get(
                TossPath::ExchangeRate,
                None,
                &[
                    ("baseCurrency", "USD".to_string()),
                    ("quoteCurrency", "KRW".to_string()),
                ],
            )
            .await?;
        result_of(&payload)
    }
}

fn retry_after(response: &HttpResponse, attempt: u32) -> Duration {
    match response
        .header("Retry-After")
        .and_then(|v| v.trim().parse::<f64>().ok())
    {
        Some(seconds) if seconds.is_finite() => Duration::from_secs_f64(seconds.clamp(0.0, 3600.0)),
        _ => Duration::from_secs(1 << attempt),
    }
}

fn error_fields(response: &HttpResponse) -> (Option<String>, Option<String>) {
    let header = response.header("X-Request-Id").map(str::to_string);
    let Some(error) =
        json(response).and_then(|p| p.get("error").filter(|e| e.is_object()).cloned())
    else {
        return (None, header);
    };
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .map(str::to_string);
    let request_id = error
        .get("requestId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(header);
    (code, request_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_counts_everything_outside_the_contract() {
        let ok = vec![
            ("POST".to_string(), "/oauth2/token".to_string()),
            ("GET".to_string(), "/api/v1/orders".to_string()),
            ("GET".to_string(), "/api/v1/sellable-quantity".to_string()),
            ("GET".to_string(), "/api/v1/commissions".to_string()),
            ("GET".to_string(), "/api/v1/price-limits".to_string()),
        ];
        assert_eq!(unauthorized_calls(&ok), 0);
        // An order is never on the allowlist, whatever else was added to it.
        let bad = vec![
            ("POST".to_string(), "/api/v1/orders".to_string()),
            ("GET".to_string(), "/api/v1/orders/abc".to_string()),
            ("GET".to_string(), "/oauth2/token".to_string()),
            ("POST".to_string(), "/api/v1/orders/abc/cancel".to_string()),
            ("POST".to_string(), "/api/v1/sellable-quantity".to_string()),
            ("GET".to_string(), "/api/v1/conditional-orders".to_string()),
        ];
        assert_eq!(unauthorized_calls(&bad), 6);
        assert_eq!(form_encode("a b+c/="), "a+b%2Bc%2F%3D");
    }

    /// The paths and their buckets are the spec's: buying power, sellable
    /// quantity and commissions share `ORDER_INFO`, a price limit is
    /// `MARKET_DATA`, accounts alone wait a second.
    #[test]
    fn the_paths_and_their_rate_groups_are_the_specs() {
        let paths: Vec<&str> = TossPath::ALL.iter().map(|p| p.path()).collect();
        assert_eq!(
            paths,
            [
                "/api/v1/accounts",
                "/api/v1/holdings",
                "/api/v1/buying-power",
                "/api/v1/orders",
                "/api/v1/sellable-quantity",
                "/api/v1/commissions",
                "/api/v1/price-limits",
                "/api/v1/exchange-rate",
            ]
        );
        for path in TossPath::ALL {
            assert_eq!(path.operation().method().as_str(), "GET", "{path:?}");
        }
        assert_eq!(TossPath::BuyingPower.group(), RateGroup::OrderInfo);
        assert_eq!(TossPath::SellableQuantity.group(), RateGroup::OrderInfo);
        assert_eq!(TossPath::Commissions.group(), RateGroup::OrderInfo);
        assert_eq!(TossPath::PriceLimits.group(), RateGroup::MarketData);
        assert_eq!(TossPath::ExchangeRate.group(), RateGroup::MarketInfo);
        assert_eq!(
            TossPath::Accounts.documented_interval(),
            Duration::from_secs(1)
        );
        assert_eq!(
            TossPath::PriceLimits.documented_interval(),
            Duration::from_millis(200)
        );
        let payload = serde_json::json!({"result": {"sellableQuantity": "5.5"}});
        let read: SellableQuantityResponse = result_of(&payload).expect("the spec's example");
        assert_eq!(read.sellable_quantity.to_string(), "5.5");
        assert!(result_of::<SellableQuantityResponse>(&serde_json::json!({"result": {}})).is_err());
    }

    #[test]
    fn failure_names_are_the_python_classes() {
        let kind = |failure| TossError::Transport(failure).failure_kind();
        assert_eq!(kind(HttpFailure::Timeout), "TimeoutException");
        assert_eq!(kind(HttpFailure::ConnectTimeout), "TimeoutException");
        assert_eq!(kind(HttpFailure::Connect), "NetworkError");
        assert_eq!(kind(HttpFailure::Send), "NetworkError");
        assert_eq!(kind(HttpFailure::ReadBody), "NetworkError");
        let store = TossError::Token {
            code: store_refusal(&stock_broker_toss::TossError::TokenLockBusy { waited_ms: 1 })
                .to_string(),
        };
        assert_eq!(store.failure_kind(), "TossTokenError");
        assert_eq!(store.error_code().as_deref(), Some("token-lock-busy"));
        assert_eq!(store.http_status(), None);
        assert_eq!(
            store_refusal(&stock_broker_toss::TossError::TokenCooldown { retry_after_ms: 1 }),
            "token-issuance-cooldown"
        );
        assert_eq!(BASE_URL, "https://openapi.tossinvest.com");
        assert_eq!(TOKEN_PATH, "/oauth2/token");
    }
}

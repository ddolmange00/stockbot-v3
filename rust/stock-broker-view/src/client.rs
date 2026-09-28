//! The Toss Securities read client — `GET` on four account paths and the
//! OAuth2 client-credentials `POST`, nothing else
//! (`stockbot/integrations/toss/read_only_client.py`).
//!
//! Order creation, modification and cancellation are **structurally absent**:
//! the only request builders are [`TossPath`]'s four variants (all `GET`) and
//! the token request. `GET /api/v1/orders` is order *history*. Every request is
//! recorded (method, path) for the attempt receipt, and
//! [`unauthorized_calls`] re-checks that record against the allowlist before
//! anything is committed (`precommit_guard`).
//!
//! Throttling and retries are the Python transport's: a documented minimum
//! interval per path (accounts 1 s, the others 0.2 s) tightened by
//! `X-RateLimit-*`, `Retry-After` on 429 (at most 30 s), one token refresh on
//! `401 expired-token`, and two retries of a timeout or network failure with a
//! 1 s, 2 s backoff. The token lives in memory only, until 30 s before it
//! expires — the same cache rule.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use crate::env::Secret;

/// Production base URL.
pub const BASE_URL: &str = "https://openapi.tossinvest.com";
const TOKEN_PATH: &str = "/oauth2/token";
const MAX_RETRIES: u32 = 2;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);
const EXPIRY_SKEW_S: u64 = 30;

/// The four readable paths.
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
}

impl TossPath {
    /// The path.
    pub const fn path(self) -> &'static str {
        match self {
            TossPath::Accounts => "/api/v1/accounts",
            TossPath::Holdings => "/api/v1/holdings",
            TossPath::BuyingPower => "/api/v1/buying-power",
            TossPath::Orders => "/api/v1/orders",
        }
    }

    const fn documented_interval(self) -> Duration {
        match self {
            TossPath::Accounts => Duration::from_secs(1),
            _ => Duration::from_millis(200),
        }
    }
}

/// `_unauthorized_call_count(requests)`: calls outside the fixed contract.
pub fn unauthorized_calls(requests: &[(String, String)]) -> usize {
    const READ: [&str; 4] = [
        "/api/v1/accounts",
        "/api/v1/holdings",
        "/api/v1/buying-power",
        "/api/v1/orders",
    ];
    requests
        .iter()
        .filter(|(method, path)| {
            if path == TOKEN_PATH {
                method != "POST"
            } else {
                !READ.contains(&path.as_str()) || method != "GET"
            }
        })
        .count()
}

/// A response, reduced to what the client reads.
#[derive(Clone, Debug, Default)]
pub struct HttpResponse {
    /// Status code.
    pub status: u16,
    /// Headers, names lower-cased.
    pub headers: HashMap<String, String>,
    /// Body.
    pub body: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

/// A transport failure (no response).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpFailure {
    /// The request timed out (`httpx.TimeoutException`).
    Timeout,
    /// Connect / read failure (`httpx.NetworkError`).
    Network,
}

/// The HTTP boundary, so tests can answer without a socket.
#[allow(async_fn_in_trait)]
pub trait Transport {
    /// `GET url` with `headers`.
    async fn get(&self, url: &str, headers: &[(&str, String)])
    -> Result<HttpResponse, HttpFailure>;
    /// `POST url` with a form body.
    async fn post_form(&self, url: &str, body: String) -> Result<HttpResponse, HttpFailure>;
}

/// `reqwest` over rustls, one connection pool for the process.
#[derive(Clone, Debug)]
pub struct ReqwestTransport {
    client: reqwest::Client,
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
        let response = result.map_err(|error| {
            if error.is_timeout() {
                HttpFailure::Timeout
            } else {
                HttpFailure::Network
            }
        })?;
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
        let body = response.bytes().await.map_err(|error| {
            if error.is_timeout() {
                HttpFailure::Timeout
            } else {
                HttpFailure::Network
            }
        })?;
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

/// `application/x-www-form-urlencoded` of one value.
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
}

impl TossError {
    /// The Python exception class the attempt receipt names.
    pub const fn failure_kind(&self) -> &'static str {
        match self {
            TossError::Api { .. } => "TossApiError",
            TossError::Auth { .. } => "TossAuthError",
            TossError::Transport(HttpFailure::Timeout) => "TimeoutException",
            TossError::Transport(HttpFailure::Network) => "NetworkError",
        }
    }

    /// `http_status`, when there was a response.
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            TossError::Api { http_status, .. } | TossError::Auth { http_status, .. } => {
                Some(*http_status)
            }
            TossError::Transport(_) => None,
        }
    }

    /// `code` / `error`.
    pub fn error_code(&self) -> Option<String> {
        match self {
            TossError::Api { code, .. } => code.clone(),
            TossError::Auth { error, .. } => error.clone(),
            TossError::Transport(_) => None,
        }
    }
}

fn malformed() -> TossError {
    TossError::Api {
        http_status: 200,
        code: Some("malformed-response".to_string()),
        request_id: None,
    }
}

/// The read client.
pub struct TossClient<T: Transport> {
    transport: T,
    base_url: String,
    client_id: Secret,
    client_secret: Secret,
    token: Option<(Secret, Instant)>,
    next_allowed: HashMap<TossPath, Instant>,
    /// Every request made, `(method, path)`, in order.
    pub requests: Vec<(String, String)>,
    /// The last rate headers seen per path.
    pub rate_limits: BTreeMap<String, BTreeMap<String, String>>,
}

impl<T: Transport> TossClient<T> {
    /// A client over `transport`.
    pub fn new(transport: T, base_url: &str, client_id: Secret, client_secret: Secret) -> Self {
        TossClient {
            transport,
            base_url: base_url.trim_end_matches('/').to_string(),
            client_id,
            client_secret,
            token: None,
            next_allowed: HashMap::new(),
            requests: Vec::new(),
            rate_limits: BTreeMap::new(),
        }
    }

    /// Clears the per-cycle request record (the token stays cached).
    pub fn begin_cycle(&mut self) {
        self.requests.clear();
        self.rate_limits.clear();
    }

    async fn token(&mut self, force_refresh: bool) -> Result<String, TossError> {
        if !force_refresh
            && let Some((token, expires)) = &self.token
            && Instant::now() < *expires
        {
            return Ok(token.expose().to_string());
        }
        let body = format!(
            "grant_type=client_credentials&client_id={}&client_secret={}",
            form_encode(self.client_id.expose()),
            form_encode(self.client_secret.expose())
        );
        for attempt in 0..=MAX_RETRIES {
            self.requests.push(("POST".into(), TOKEN_PATH.into()));
            let response = self
                .transport
                .post_form(&format!("{}{TOKEN_PATH}", self.base_url), body.clone())
                .await
                .map_err(TossError::Transport)?;
            if response.status == 200 {
                let payload = response.json().ok_or(TossError::Auth {
                    http_status: 200,
                    error: Some("malformed-response".into()),
                })?;
                let token = payload.get("access_token").and_then(Value::as_str);
                let kind = payload.get("token_type").and_then(Value::as_str);
                let expires_in = payload
                    .get("expires_in")
                    .filter(|v| v.is_i64() || v.is_u64())
                    .and_then(Value::as_i64);
                match (token, kind, expires_in) {
                    (Some(token), Some("Bearer"), Some(expires_in))
                        if !token.is_empty() && expires_in > 0 =>
                    {
                        let life = u64::try_from(expires_in)
                            .unwrap_or(0)
                            .saturating_sub(EXPIRY_SKEW_S);
                        self.token = Some((
                            Secret::from_value(token),
                            Instant::now() + Duration::from_secs(life),
                        ));
                        return Ok(token.to_string());
                    }
                    _ => {
                        return Err(TossError::Auth {
                            http_status: 200,
                            error: Some("malformed-response".into()),
                        });
                    }
                }
            }
            if response.status == 429 && attempt < MAX_RETRIES {
                let wait = retry_after(&response, attempt);
                tokio::time::sleep(wait.min(MAX_RETRY_AFTER)).await;
                continue;
            }
            let error = response
                .json()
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
            .insert(path, Instant::now() + delay.min(MAX_RETRY_AFTER));
    }

    async fn get(
        &mut self,
        path: TossPath,
        account_seq: Option<i64>,
        query: &[(&str, String)],
    ) -> Result<Value, TossError> {
        if let Some(at) = self.next_allowed.get(&path) {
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
        let mut force_refresh = false;
        for attempt in 0..=MAX_RETRIES {
            let token = self.token(force_refresh).await?;
            let mut headers = vec![("Authorization", format!("Bearer {token}"))];
            if let Some(seq) = account_seq {
                headers.push(("X-Tossinvest-Account", seq.to_string()));
            }
            self.next_allowed
                .insert(path, Instant::now() + path.documented_interval());
            self.requests.push(("GET".into(), path.path().into()));
            let response = match self.transport.get(&url, &headers).await {
                Ok(response) => response,
                Err(failure) => {
                    if attempt >= MAX_RETRIES {
                        return Err(TossError::Transport(failure));
                    }
                    tokio::time::sleep(Duration::from_secs(1 << attempt).min(MAX_RETRY_AFTER))
                        .await;
                    force_refresh = false;
                    continue;
                }
            };
            self.note_rate_headers(path, &response);
            if response.status == 200 {
                return match response.json() {
                    Some(payload @ Value::Object(_)) => Ok(payload),
                    _ => Err(malformed()),
                };
            }
            let (code, request_id) = error_fields(&response);
            if response.status == 401 && code.as_deref() == Some("expired-token") && !force_refresh
            {
                force_refresh = true;
                continue;
            }
            if response.status == 429 && attempt < MAX_RETRIES {
                tokio::time::sleep(retry_after(&response, attempt).min(MAX_RETRY_AFTER)).await;
                force_refresh = false;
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
    let Some(error) = response
        .json()
        .and_then(|p| p.get("error").filter(|e| e.is_object()).cloned())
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
        ];
        assert_eq!(unauthorized_calls(&ok), 0);
        let bad = vec![
            ("POST".to_string(), "/api/v1/orders".to_string()),
            ("GET".to_string(), "/api/v1/orders/abc".to_string()),
            ("GET".to_string(), "/oauth2/token".to_string()),
        ];
        assert_eq!(unauthorized_calls(&bad), 3);
        assert_eq!(form_encode("a b+c/="), "a+b%2Bc%2F%3D");
    }
}

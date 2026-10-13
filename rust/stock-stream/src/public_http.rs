//! Keyless public JSON over HTTPS: the desk's market axes (Yahoo chart, Binance and Bybit
//! public market data, Hyperliquid's info endpoint — `stock_host::desk_collect`).
//!
//! No credential is ever sent: a call carries only its URL, its query and, for a POST, its JSON
//! body. One client (one connection pool) serves a run. A failure is a [`PublicHttpError`] whose
//! [`PublicHttpError::kind`] names the failure as the Python desk axes name the `httpx`
//! exception they caught (`type(exc).__name__` in their blank reasons), so a reason reads the
//! same whichever process collected it.

use std::time::Duration;

use serde_json::Value;

use crate::error::StreamError;

/// Why a public call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicHttpError {
    /// The `httpx` exception name the Python axes would have caught: `ConnectTimeout`,
    /// `ReadTimeout`, `ConnectError`, `HTTPStatusError`, `JSONDecodeError`, `RequestError`.
    pub kind: &'static str,
    /// What happened, without the URL's query.
    pub detail: String,
}

impl std::fmt::Display for PublicHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.detail)
    }
}

impl PublicHttpError {
    /// The exception name (module doc).
    pub fn kind(&self) -> &'static str {
        self.kind
    }
}

fn transport(error: reqwest::Error) -> PublicHttpError {
    let kind = if error.is_timeout() {
        if error.is_connect() {
            "ConnectTimeout"
        } else {
            "ReadTimeout"
        }
    } else if error.is_connect() {
        "ConnectError"
    } else {
        "RequestError"
    };
    PublicHttpError {
        kind,
        detail: error.without_url().to_string(),
    }
}

/// The client of one run.
#[derive(Clone, Debug)]
pub struct PublicHttp {
    client: reqwest::Client,
}

impl PublicHttp {
    /// A client sending `user_agent` (Yahoo answers a browser-like agent; the Python axes send
    /// `Mozilla/5.0`).
    ///
    /// # Errors
    ///
    /// The TLS stack cannot be set up.
    pub fn new(user_agent: &str) -> Result<PublicHttp, StreamError> {
        let client = reqwest::Client::builder()
            .user_agent(user_agent)
            .build()
            .map_err(|error| StreamError::Config {
                field: "public_http",
                reason: error.without_url().to_string(),
            })?;
        Ok(PublicHttp { client })
    }

    /// `GET url?params` within `timeout`: the JSON body of a 2xx answer.
    ///
    /// # Errors
    ///
    /// A transport failure, a non-2xx status (`HTTPStatusError`), a body that is not JSON.
    pub async fn get_json(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Value, PublicHttpError> {
        let url = if params.is_empty() {
            url.to_owned()
        } else {
            format!("{url}?{}", crate::rest::query(params))
        };
        let sent = self.client.get(&url).timeout(timeout).send().await;
        Self::answer(sent).await
    }

    /// `POST url` with the JSON `body` within `timeout`: the JSON body of a 2xx answer.
    ///
    /// # Errors
    ///
    /// As [`PublicHttp::get_json`].
    pub async fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, PublicHttpError> {
        let sent = self
            .client
            .post(url)
            .timeout(timeout)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await;
        Self::answer(sent).await
    }

    async fn answer(
        sent: Result<reqwest::Response, reqwest::Error>,
    ) -> Result<Value, PublicHttpError> {
        let response = sent.map_err(transport)?;
        let status = response.status();
        if !status.is_success() {
            return Err(PublicHttpError {
                kind: "HTTPStatusError",
                detail: format!("status {}", status.as_u16()),
            });
        }
        let bytes = response.bytes().await.map_err(transport)?;
        serde_json::from_slice(&bytes).map_err(|error| PublicHttpError {
            kind: "JSONDecodeError",
            detail: error.to_string(),
        })
    }
}

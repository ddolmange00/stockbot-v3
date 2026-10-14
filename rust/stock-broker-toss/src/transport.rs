//! The HTTP boundary (feature `net`): a trait so tests answer without a
//! socket, and its `reqwest` implementation.
//!
//! [`Transport`] has the shape of `stock-broker-view`'s `client::Transport`
//! (`get` with headers, `post_form`), so moving the broker view onto this
//! crate is a re-export. The write methods are a separate trait,
//! [`WriteTransport`], compiled only with `order-submit`: a read-only build
//! has no way to issue a `POST` with a JSON body or a `DELETE`.
//!
//! Failures are classified, never rendered: a `reqwest` error prints its URL,
//! so only [`HttpFailure`]'s fixed stage leaves this module.

use std::collections::HashMap;
use std::time::Duration;

use crate::error::{HttpFailure, TossError};
use crate::pacing::RateHeaders;

/// A response, reduced to what the client reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpResponse {
    /// Status code.
    pub status: u16,
    /// Headers, names lower-cased.
    pub headers: HashMap<String, String>,
    /// Body.
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// A header by case-insensitive name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// The four rate headers.
    pub fn rate_headers(&self) -> RateHeaders {
        RateHeaders::from_lookup(|name| self.header(name))
    }
}

/// The read side of the HTTP boundary.
#[allow(async_fn_in_trait)]
pub trait Transport {
    /// `GET url` with `headers`.
    async fn get(&self, url: &str, headers: &[(&str, String)])
    -> Result<HttpResponse, HttpFailure>;
    /// `POST url` with a form body (the token exchange only).
    async fn post_form(&self, url: &str, body: String) -> Result<HttpResponse, HttpFailure>;
}

/// The write side (feature `order-submit`).
#[cfg(feature = "order-submit")]
#[allow(async_fn_in_trait)]
pub trait WriteTransport: Transport {
    /// `POST url` with `headers` and a JSON body.
    async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: String,
    ) -> Result<HttpResponse, HttpFailure>;
    /// `DELETE url` with `headers`.
    async fn delete(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure>;
}

/// `reqwest` over rustls; redirects are never followed (a token or an order
/// body goes to the URL it was built for or nowhere).
#[derive(Clone, Debug)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

/// How a `reqwest` send failure is named: whether the connection opened
/// (nothing is sent before it does) and whether it timed out. A connect
/// timeout is both, so `is_connect` is asked first.
pub fn send_failure(error: &reqwest::Error) -> HttpFailure {
    if error.is_connect() {
        if error.is_timeout() {
            HttpFailure::ConnectTimeout
        } else {
            HttpFailure::Connect
        }
    } else if error.is_timeout() {
        HttpFailure::Timeout
    } else {
        HttpFailure::Send
    }
}

impl ReqwestTransport {
    /// A client with a total `timeout` per request.
    ///
    /// # Errors
    ///
    /// [`TossError::Config`] when the TLS stack cannot be built.
    pub fn new(timeout: Duration) -> Result<ReqwestTransport, TossError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(2)
            .build()
            .map_err(|_| TossError::Config {
                reason: "the HTTP client could not be built".to_string(),
            })?;
        Ok(ReqwestTransport { client })
    }

    async fn finish(sent: reqwest::Result<reqwest::Response>) -> Result<HttpResponse, HttpFailure> {
        let response = sent.map_err(|error| send_failure(&error))?;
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
                HttpFailure::ReadBody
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
            request = request.header(*name, value.as_str());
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

#[cfg(feature = "order-submit")]
impl WriteTransport for ReqwestTransport {
    async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: String,
    ) -> Result<HttpResponse, HttpFailure> {
        let mut request = self
            .client
            .post(url)
            .header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(*name, value.as_str());
        }
        Self::finish(request.body(body).send().await).await
    }

    async fn delete(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        let mut request = self.client.delete(url);
        for (name, value) in headers {
            request = request.header(*name, value.as_str());
        }
        Self::finish(request.send().await).await
    }
}

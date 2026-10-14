//! The Toss hosts — code constants, never configuration.
//!
//! `openapi.json` names one server (`servers[0].url`) and `asyncapi.json` one
//! (`servers.production`): there is no sandbox. Every REST URL this crate
//! builds is checked against [`REST_BASE`] immediately before it is sent, so
//! the bearer token, the client secret and an order body go to Toss or nowhere.

use crate::error::TossError;

/// `https://openapi.tossinvest.com` (`openapi.json` `servers[0].url`).
pub const REST_BASE: &str = "https://openapi.tossinvest.com";

/// `wss://openapi-ws.tossinvest.com/ws/v1` (`asyncapi.json`
/// `servers.production`).
pub const WS_URL: &str = "wss://openapi-ws.tossinvest.com/ws/v1";

/// The same endpoint as an `https` URL: the websocket handshake is an
/// HTTP/1.1 `GET` with `Upgrade: websocket`, sent through the HTTPS client
/// ([`crate::realtime`]).
pub const WS_HANDSHAKE_URL: &str = "https://openapi-ws.tossinvest.com/ws/v1";

/// `scheme://authority` of `url`, without path, query or user info.
fn authority(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    format!("{scheme}://{host}")
}

/// Refuses any URL that is not on the REST host.
///
/// # Errors
///
/// [`TossError::HostNotToss`] naming only the scheme and authority.
pub fn check_rest_url(url: &str) -> Result<(), TossError> {
    let base_with_slash = format!("{REST_BASE}/");
    if url.starts_with(&base_with_slash) {
        return Ok(());
    }
    Err(TossError::HostNotToss {
        authority: authority(url),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rest_host_passes_and_the_refusal_names_no_path() {
        check_rest_url("https://openapi.tossinvest.com/api/v1/orders").expect("rest");
        for bad in [
            "https://openapi.tossinvest.com.evil.test/api/v1/orders",
            "http://openapi.tossinvest.com/api/v1/orders",
            "https://openapi.tossinvest.com",
            "https://user@evil.test/api/v1/orders?token=x",
            "https://openapi-ws.tossinvest.com/ws/v1",
        ] {
            let error = check_rest_url(bad).expect_err(bad);
            let text = error.to_string();
            assert!(!text.contains("/api/") && !text.contains("token"), "{text}");
        }
        assert_eq!(
            authority("https://user@evil.test/api?q=1"),
            "https://evil.test"
        );
    }
}

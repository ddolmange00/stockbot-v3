//! The KIS paper hosts, fixed in code, and the check every request passes.
//!
//! Hosts: official `examples_llm/kis_auth.py` (koreainvestment/open-trading-api
//! @277ec0eb7a9b7f63b6807829286c80f36649dad2) names the paper domain
//! `https://openapivts.koreainvestment.com:29443` (:126) against the real
//! `https://openapi.koreainvestment.com:9443` (:124); the websocket bases are
//! the same ones `rust/stock-stream/src/config.rs` already runs against
//! (`KIS_PAPER_WS` `:31000`, `KIS_PROD_WS` `:21000`).
//!
//! The check compares scheme, host and port exactly. A URL with user info, an
//! unknown scheme, a different port, the production host or anything else is
//! [`KisError::HostNotPaper`] — an error the caller handles, never a panic.

use crate::error::KisError;

/// Paper REST base.
pub const PAPER_REST_BASE: &str = "https://openapivts.koreainvestment.com:29443";
/// Paper realtime websocket base.
pub const PAPER_WS_BASE: &str = "ws://ops.koreainvestment.com:31000";
/// Path the official websocket client appends to the base:
/// `KISWebSocket(api_url="/tryitout")` (`chk_ccnl_notice.py:91`) joined as
/// `f"{my_url_ws}{api_url}"` (`kis_auth.py:713`). `stock-stream` connects to
/// the bare base on `:21000`; whether `:31000` accepts both is `[U]` until the
/// probe connects — it reports the URL it used.
pub const NOTICE_WS_PATH: &str = "/tryitout";

const PAPER_REST: Authority<'static> = Authority {
    scheme: "https",
    host: "openapivts.koreainvestment.com",
    port: 29443,
};
const PAPER_WS: Authority<'static> = Authority {
    scheme: "ws",
    host: "ops.koreainvestment.com",
    port: 31000,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Authority<'a> {
    scheme: &'a str,
    host: &'a str,
    port: u16,
}

impl Authority<'_> {
    fn render(&self) -> String {
        format!("{}://{}:{}", self.scheme, self.host, self.port)
    }
}

/// `scheme://host[:port]` of a URL, the port defaulted by scheme. `None` for
/// anything unparseable or carrying user info. The host is lowercased; the
/// scheme is compared lowercased.
fn authority(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()?),
        None => {
            let port = match scheme.as_str() {
                "https" | "wss" => 443,
                "http" | "ws" => 80,
                _ => return None,
            };
            (authority, port)
        }
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host.to_ascii_lowercase(), port))
}

fn check(url: &str, expected: Authority<'_>, channel: &'static str) -> Result<(), KisError> {
    let refused = |rendered: String| KisError::HostNotPaper {
        channel,
        authority: rendered,
    };
    let Some((scheme, host, port)) = authority(url) else {
        return Err(refused("<unparseable>".to_string()));
    };
    let seen = Authority {
        scheme: &scheme,
        host: &host,
        port,
    };
    if seen == expected {
        Ok(())
    } else {
        Err(refused(seen.render()))
    }
}

/// Refuses a REST URL that is not on the paper host.
///
/// # Errors
///
/// [`KisError::HostNotPaper`] naming the refused `scheme://host:port`.
pub fn check_paper_rest_url(url: &str) -> Result<(), KisError> {
    check(url, PAPER_REST, "rest")
}

/// Refuses a websocket URL that is not on the paper realtime host.
///
/// # Errors
///
/// [`KisError::HostNotPaper`] naming the refused `scheme://host:port`.
pub fn check_paper_ws_url(url: &str) -> Result<(), KisError> {
    check(url, PAPER_WS, "websocket")
}

/// The paper notice websocket URL.
pub fn paper_notice_ws_url() -> String {
    format!("{PAPER_WS_BASE}{NOTICE_WS_PATH}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_pass_their_own_check() {
        check_paper_rest_url(PAPER_REST_BASE).expect("base");
        check_paper_rest_url(&format!(
            "{PAPER_REST_BASE}/uapi/domestic-stock/v1/trading/inquire-balance?CANO=1"
        ))
        .expect("with path and query");
        check_paper_rest_url("HTTPS://OPENAPIVTS.koreainvestment.com:29443/oauth2/tokenP")
            .expect("case-insensitive host and scheme");
        check_paper_ws_url(PAPER_WS_BASE).expect("ws base");
        check_paper_ws_url(&paper_notice_ws_url()).expect("ws path");
    }

    #[test]
    fn production_and_lookalike_hosts_are_errors_not_panics() {
        let refused_rest = [
            "https://openapi.koreainvestment.com:9443/uapi/domestic-stock/v1/trading/order-cash",
            "https://openapi.koreainvestment.com/oauth2/tokenP",
            "https://openapivts.koreainvestment.com/oauth2/tokenP",
            "https://openapivts.koreainvestment.com:9443/x",
            "http://openapivts.koreainvestment.com:29443/x",
            "https://openapivts.koreainvestment.com.evil.example:29443/x",
            "https://user:pw@openapivts.koreainvestment.com:29443/x",
            "https://127.0.0.1:29443/x",
            "openapivts.koreainvestment.com:29443/x",
            "",
        ];
        for url in refused_rest {
            match check_paper_rest_url(url) {
                Err(KisError::HostNotPaper { channel, authority }) => {
                    assert_eq!(channel, "rest");
                    assert!(!authority.contains('/') || authority.contains("://"));
                    assert!(!authority.contains("pw"), "{authority}");
                }
                other => panic!("{url}: {other:?}"),
            }
        }
        let prod = check_paper_rest_url("https://openapi.koreainvestment.com:9443/x?CANO=123")
            .expect_err("prod");
        assert_eq!(
            prod.to_string(),
            "refused: https://openapi.koreainvestment.com:9443 is not the KIS paper rest host"
        );
        for url in [
            "ws://ops.koreainvestment.com:21000",
            "ws://ops.koreainvestment.com:21000/tryitout",
            "wss://ops.koreainvestment.com:31000",
            "ws://ops.koreainvestment.com",
            PAPER_REST_BASE,
        ] {
            assert!(
                matches!(
                    check_paper_ws_url(url),
                    Err(KisError::HostNotPaper {
                        channel: "websocket",
                        ..
                    })
                ),
                "{url}"
            );
        }
    }
}

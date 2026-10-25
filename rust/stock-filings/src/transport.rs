//! A request that got no HTTP answer, as text: what kind of failure (timeout, connect, TLS, body,
//! redirect, request) and the error chain — so a job log says why, not only that it failed
//! (2026-10-19/20: every OpenDART call failed `*_TRANSPORT` for two days and the logs held only the
//! counts — the cause, a TLS handshake rustls could not complete, was found by hand).
//!
//! The counted failure codes stay as they are (`DISCLOSURE_DART_*_TRANSPORT`, the reason
//! registry's); the text goes to stderr — the data jobs keep a step's stderr in the job log — each
//! distinct line once per process, at most [`PRINTED`] lines (a run of thousands of identical
//! failures prints one).
//!
//! The URL never reaches the text: an OpenDART request carries the key in its query
//! (`crtfc_key=`), and `reqwest::Error`'s `Display` names the URL — [`describe`] drops it
//! (`without_url`) and blanks any `crtfc_key=` value left in the chain.

use std::collections::HashSet;
use std::error::Error as _;
use std::sync::{LazyLock, Mutex, PoisonError};

/// Distinct failure lines printed per process at most.
pub const PRINTED: usize = 64;

static SEEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// The kind of a failure: `timeout`, `tls` (a connect failure whose chain names the handshake,
/// TLS, SSL, a certificate, an alert or Schannel/SSPI), `connect`, `body` (the answer's body
/// could not be read or decoded), `redirect`, `request`, else `other`.
pub fn kind(error: &reqwest::Error, chain: &str) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        let lower = chain.to_ascii_lowercase();
        let tls = [
            "tls",
            "ssl",
            "handshake",
            "certificate",
            "alert",
            "schannel",
            "sspi",
        ]
        .iter()
        .any(|word| lower.contains(word));
        if tls { "tls" } else { "connect" }
    } else if error.is_body() || error.is_decode() {
        "body"
    } else if error.is_redirect() {
        "redirect"
    } else if error.is_request() {
        "request"
    } else {
        "other"
    }
}

/// `text` with every `crtfc_key=` value blanked (up to the next `&`, quote, space or end).
pub fn redact(text: &str) -> String {
    const NAME: &str = "crtfc_key=";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(NAME) {
        let value = at + NAME.len();
        out.push_str(&rest[..value]);
        out.push_str("***");
        let end = rest[value..]
            .find(|c: char| c == '&' || c == '"' || c == '\'' || c.is_whitespace())
            .map_or(rest.len(), |n| value + n);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The failure's kind ([`kind`]) and its chain — the error without its URL, then each source,
/// joined by `: ` (repeats dropped), the key blanked ([`redact`]).
pub fn describe(error: reqwest::Error) -> (&'static str, String) {
    let error = error.without_url();
    let mut parts: Vec<String> = vec![error.to_string()];
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !parts.iter().any(|held| held.contains(&text)) {
            parts.push(text);
        }
        source = cause.source();
    }
    let chain = redact(&parts.join(": "));
    (kind(&error, &chain), chain)
}

/// The `User-Agent` of every OpenDART call. OpenDART answers a request that carries no
/// `User-Agent` with `302 Location: /error1.html`, and answers that page the same way, so a
/// client without one never gets past the loop — reqwest sends none unless told. That was every
/// Rust DART job's `kind=redirect: too many redirects` from 10-20 (once the TLS handshake worked)
/// to 10-25; measured 10-25 with curl: no `User-Agent` = 12 hops of 302, any value = 200.
pub const DART_USER_AGENT: &str = concat!("stock-filings/", env!("CARGO_PKG_VERSION"));

/// Redirects followed before a chain is refused (reqwest's own default).
pub const REDIRECT_LIMIT: usize = 10;

/// reqwest's default redirect rule, except that the refusal says what the chain was: how many
/// hops, the last answer's status and where it pointed (host and path only — a DART URL carries
/// the key in its query), so the job log names a redirect loop's target instead of only
/// "too many redirects".
pub fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let hops = attempt.previous().len();
        if hops > REDIRECT_LIMIT {
            let to = attempt.url();
            let target = format!(
                "{}{}{}",
                to.host_str().unwrap_or("?"),
                to.port().map(|port| format!(":{port}")).unwrap_or_default(),
                to.path()
            );
            let why = format!(
                "redirect loop: {hops} requests, last answer {} to {}",
                attempt.status(),
                redact(&target)
            );
            attempt.error(why)
        } else {
            attempt.follow()
        }
    })
}

/// The HTTP client of every OpenDART call: the OS TLS (Windows schannel), not rustls.
/// opendart.fss.or.kr accepts only TLS 1.2 with RSA key exchange (AES128-GCM-SHA256 /
/// AES256-GCM-SHA384; every ECDHE suite and TLS 1.3 refused — measured with openssl s_client
/// 2026-10-20), which rustls does not implement: before this every Rust DART call failed
/// `*_TRANSPORT` (10-19 and 10-20, every subcommand). It names itself ([`DART_USER_AGENT`]):
/// without a `User-Agent` OpenDART redirects every request into its error page's own redirect
/// loop (10-20..10-25 every call `kind=redirect: too many redirects`), and a loop that still
/// happens is logged with its hop count, last status and target ([`redirect_policy`]).
///
/// Here, not in the binary, so the crate's tests run the very client the jobs use
/// (`dart_filings` tests: a server that loops a request without a `User-Agent`).
///
/// # Errors
///
/// The client could not be built (the TLS backend).
pub fn dart_client(timeout: std::time::Duration) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .tls_backend_native()
        .user_agent(DART_USER_AGENT)
        .redirect(redirect_policy())
        .build()
}

/// The failure line of `code`: `<code> kind=<kind>: <chain>`.
pub fn line(code: &str, error: reqwest::Error) -> String {
    let (kind, chain) = describe(error);
    format!("{code} kind={kind}: {chain}")
}

/// Prints `code`'s failure line ([`line`]) to stderr unless the same line was printed already or
/// [`PRINTED`] distinct lines were.
pub fn log(code: &str, error: reqwest::Error) {
    let text = line(code, error);
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.len() < PRINTED && seen.insert(text.clone()) {
        eprintln!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use std::io::{Read, Write};

    use super::{DART_USER_AGENT, describe, line, redact, redirect_policy};

    /// A server whose every answer is `302 Location: /error1.html?crtfc_key=SECRET`, as
    /// OpenDART answers a request without a `User-Agent`; returns its port. The thread serves
    /// `answers` connections, then ends.
    fn redirect_loop_server(answers: usize) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(answers) {
                let Ok(mut stream) = stream else { return };
                let mut request = Vec::new();
                let mut buf = [0_u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: /error1.html?crtfc_key=SECRET\r\n\
                      Content-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        port
    }

    /// A redirect loop is refused with its length, last status and target — host and path,
    /// never the query that carries the key.
    #[test]
    fn a_redirect_loop_names_its_hops_status_and_target() {
        let port = redirect_loop_server(32);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(DART_USER_AGENT)
            .redirect(redirect_policy())
            .build()
            .expect("client");
        let url = format!("http://127.0.0.1:{port}/api/list.json?crtfc_key=SECRET");
        let error = runtime()
            .block_on(async { client.get(&url).send().await })
            .expect_err("the loop never ends");
        let text = line("DISCLOSURE_DART_STATEMENTS_TRANSPORT", error);
        assert!(
            text.starts_with("DISCLOSURE_DART_STATEMENTS_TRANSPORT kind=redirect: "),
            "{text}"
        );
        assert!(text.contains("redirect loop: 11 requests"), "{text}");
        assert!(text.contains("302 Found"), "{text}");
        assert!(
            text.contains(&format!("127.0.0.1:{port}/error1.html")),
            "{text}"
        );
        assert!(!text.contains("SECRET"), "{text}");
    }

    /// The agent names this crate and its version.
    #[test]
    fn the_dart_agent_is_named() {
        assert!(DART_USER_AGENT.starts_with("stock-filings/"));
        assert!(DART_USER_AGENT.len() > "stock-filings/".len());
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
    }

    /// The key's value is blanked wherever it appears; the rest stays.
    #[test]
    fn the_key_is_blanked() {
        assert_eq!(
            redact("GET https://x/api?crtfc_key=abc123&rcept_no=1 failed"),
            "GET https://x/api?crtfc_key=***&rcept_no=1 failed"
        );
        assert_eq!(redact("crtfc_key=abc"), "crtfc_key=***");
        assert_eq!(redact("no key here"), "no key here");
    }

    /// A refused connection (a local port nothing listens on) is `connect`, and neither the URL
    /// nor the key reaches the line.
    #[test]
    fn a_refused_connection_is_connect_without_the_url() {
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            listener.local_addr().expect("addr").port()
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("client");
        let url = format!("http://127.0.0.1:{port}/api/list.json?crtfc_key=SECRETKEY");
        let error = runtime()
            .block_on(async { client.get(&url).send().await })
            .expect_err("nothing listens");
        let text = line("DISCLOSURE_DART_STATEMENTS_TRANSPORT", error);
        assert!(
            text.starts_with("DISCLOSURE_DART_STATEMENTS_TRANSPORT kind=connect: "),
            "{text}"
        );
        assert!(
            !text.contains("SECRETKEY") && !text.contains("list.json"),
            "{text}"
        );
    }

    /// A server that accepts and never answers is `timeout`.
    #[test]
    fn an_unanswered_request_is_a_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let hold = std::thread::spawn(move || {
            let held = listener.accept();
            std::thread::sleep(Duration::from_secs(2));
            drop(held);
        });
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(300))
            .build()
            .expect("client");
        let url = format!("http://127.0.0.1:{port}/");
        let error = runtime()
            .block_on(async { client.get(&url).send().await })
            .expect_err("no answer");
        let (kind, chain) = describe(error);
        assert_eq!(kind, "timeout", "{chain}");
        hold.join().expect("holder");
    }
}

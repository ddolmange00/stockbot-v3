//! KIS 모의투자(paper) broker client: KR cash orders and US (overseas) limit
//! orders, account queries and the execution-notice websocket, for the paper
//! accounts only — one account per market ([`market::PaperMarket`]), each with
//! its own app key, env file and client.
//!
//! # What this crate is allowed to reach
//!
//! The KIS **paper** hosts and nothing else. The REST and websocket bases are
//! code constants ([`host::PAPER_REST_BASE`], [`host::PAPER_WS_BASE`]); there is
//! no configuration key that names a host, and every request URL is checked
//! against the paper host immediately before it is sent
//! ([`host::check_paper_rest_url`]). The production host is an error, not a
//! panic. Production support is deliberately absent: it will get its own
//! namespace and type, never a flag on this one.
//!
//! # Credentials
//!
//! [`config::PaperCredentials::load`] reads one explicitly named env file — no
//! implicit `.env` search — and refuses to boot on any key of another
//! namespace (`KIS_APP_*`, `KIS_QUOTE_*`, `KIS_ACCOUNT*`), any live-trading lock
//! (`*ENABLE_TRADING`, `*CONFIRM_LIVE_TRADING`, `*LIMITED_LIVE`), any unknown
//! `KIS_*` key, a blank value or `KIS_PAPER_ENV != paper`. Secrets (app key and
//! secret, account number, HTS id, tokens, the notice AES key) live in
//! [`secret::SecretString`], whose `Debug` is redacted and which has no
//! `Display`.
//!
//! # Layers
//!
//! | layer | feature | modules |
//! |---|---|---|
//! | pure kernel | none | [`config`], [`host`], [`tr`], [`order`], [`inquiry`], [`token`], [`pacing`], [`notice`] |
//! | HTTP + websocket, read-only | `net` | `net` |
//! | order POSTs | `order` | `net::order` |
//!
//! An order POST is **never retried** by this crate: a transport failure after
//! the request left is [`order::OrderOutcome::AmbiguousSubmit`], and the caller
//! records UNKNOWN and reconciles (balance, daily orders, the notice channel).

pub mod config;
pub mod error;
pub mod host;
pub mod inquiry;
pub mod market;
pub mod notice;
pub mod order;
pub mod pacing;
pub mod secret;
pub mod token;
pub mod tr;
pub mod value;

#[cfg(feature = "net")]
pub mod net;

pub use error::KisError;

/// Wall-clock nanoseconds since the Unix epoch.
///
/// The one clock read of the crate. Token expiry and the cache's issuance
/// instant are wall-clock facts (they are shared through a file); pacing uses
/// the monotonic clock instead.
///
/// # Errors
///
/// [`KisError::Clock`] for a clock before 1970 or beyond `i64` nanoseconds.
pub fn wall_clock_ns() -> Result<i64, KisError> {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| KisError::Clock)?;
    i64::try_from(since_epoch.as_nanos()).map_err(|_| KisError::Clock)
}

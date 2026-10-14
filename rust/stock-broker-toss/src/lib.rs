//! 토스증권 Open API client: the **live** venue's broker side — reads,
//! order writes (feature `order-submit`) and the `realtime-order` websocket.
//!
//! Owner directive 2026-10-14 14:5x (STAGE-BOUNDARIES §9): live auto-trading
//! on the Toss account is wired so that one ON switch per account — the
//! `LIVE_ENABLE` approval event, the owner's — enables it. This crate is the
//! client only: whether anything is sent is execd's (approval evidence,
//! preflight, kill); this crate validates, sends once and classifies.
//!
//! # Source
//!
//! `docs/research/2026-10-14-toss-openapi/` — `openapi.json` (OpenAPI 3.1.0,
//! `info.version` **1.2.24**, the truth), `asyncapi.json` (1.2.2) and
//! `SOURCE.md`. Every model, path, rate group and error code here is read off
//! those files; `tests/fixtures/*.json` are their examples, each with its JSON
//! pointer (`tests/fixtures/make_fixtures.py` regenerates them).
//!
//! # The facts kept (`SOURCE.md`)
//!
//! * Orders: `POST /api/v1/orders` · `POST /api/v1/orders/{orderId}/modify` ·
//!   `POST /api/v1/orders/{orderId}/cancel`, Rate Limits Group `ORDER`;
//!   answers 400 · 401 · **409** · **422** · 429 · 500 ([`error`]).
//! * Account: header `X-Tossinvest-Account` = `accountSeq` of
//!   `GET /api/v1/accounts` (int64) — no account number is ever sent, stored
//!   or printed ([`model::Account`]).
//! * Idempotency: `clientOrderId` ≤ 36 of `[A-Za-z0-9_-]`, valid **10
//!   minutes**, after which the same value is a new order; the create answer
//!   echoes it, the order history (`Order`) does not carry it
//!   ([`reconcile`]).
//! * Modify and cancel issue a **new** `orderId`; a conditional modify a new
//!   `conditionalOrderId`.
//! * Quantity: a positive integer, a fraction (≤ 6 places) only on a US
//!   `MARKET` `SELL`; `orderAmount` US `MARKET` only; `timeInForce` `DAY`
//!   (default) / `CLS` (US `LIMIT` = LOC) / `OPG` (KR); a tick-size refusal is
//!   400 with the correct tick in `data`; 1억원 or more needs
//!   `confirmHighValueOrder` ([`request`]).
//! * Conditional orders: `POST /api/v1/conditional-orders` SINGLE / OCO / OTO,
//!   `triggerPrice` · `orderPrice`, expiry at most a year (the broker-side stop
//!   backup).
//! * Rate limits: per group, token bucket, headers `X-RateLimit-Limit` ·
//!   `-Remaining` · `-Reset` · `Retry-After`; no fixed numbers in the document
//!   ([`pacing`], [`endpoint`]).
//! * Realtime: `wss://openapi-ws.tossinvest.com/ws/v1`, channel
//!   `realtime-order` (`personal:order`) — lossless within a connection only
//!   ([`realtime`]).
//! * One valid access token per client id: an issuance revokes the previous
//!   token — so every process of the client id (the live execd,
//!   `stock-broker-view`) shares one token through one cache file and one
//!   issuance lock ([`auth`] module doc: the algorithm).
//!
//! # Layers
//!
//! | layer | feature | modules |
//! |---|---|---|
//! | pure kernel | none | [`config`], [`secret`], [`host`], [`endpoint`], [`value`], [`model`], [`error`], [`auth`], [`pacing`], [`request`], [`reconcile`], [`realtime`] |
//! | HTTP + websocket, read-only | `net` | `transport`, `client`, `read`, `realtime::session` |
//! | order writes | `order-submit` | `order`, `transport::WriteTransport` |
//!
//! stock-host's execd turns `order-submit` on through its own feature
//! (`toss-live-order = ["stock-broker-toss/order-submit"]`, STAGE-BOUNDARIES
//! §9-4) in the execd build only; every other build — and the broker view,
//! which links `net` alone for the shared token — has no code that can send a
//! write ([`ORDER_SUBMIT_COMPILED`]).
//!
//! # Deliberately absent
//!
//! * **No automatic resend of a write.** Not on a timeout, not on a 5xx, not
//!   on a 429, not inside the idempotency window: the caller decides, with
//!   [`error::TossError::submit_fate`] and [`reconcile::resend_is_idempotent`].
//!   Past the window there is no resend at all — only the order history
//!   ([`reconcile::match_order`]); "no order found" never means "safe to
//!   resend".
//! * No order code without `order-submit`, and no write path in the read
//!   transport trait.
//! * No configurable host, no sandbox, no `confirmHighValueOrder` default, no
//!   account number anywhere, no float for a price or a quantity.
//! * No service thread: execd's adapter owns the runtime and the queue (the
//!   KIS paper venue's `net::service` is the pattern).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod auth;
pub mod config;
pub mod endpoint;
pub mod error;
pub mod host;
pub mod model;
pub mod pacing;
pub mod realtime;
pub mod reconcile;
pub mod request;
pub mod secret;
pub mod value;

#[cfg(feature = "net")]
pub mod client;
#[cfg(feature = "order-submit")]
pub mod order;
#[cfg(feature = "net")]
pub mod read;
#[cfg(feature = "net")]
pub mod transport;

pub use error::{SubmitFate, TossError};

/// `true` in the build that carries the order sender (feature
/// `order-submit`), `false` in every other.
pub const ORDER_SUBMIT_COMPILED: bool = cfg!(feature = "order-submit");

/// Wall-clock nanoseconds since the Unix epoch — the crate's one clock read
/// (token expiry is a wall-clock fact shared through a file; pacing uses the
/// monotonic clock).
///
/// # Errors
///
/// [`TossError::Clock`] for a clock before 1970 or beyond `i64` nanoseconds.
pub fn wall_clock_ns() -> Result<i64, TossError> {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| TossError::Clock)?;
    i64::try_from(since_epoch.as_nanos()).map_err(|_| TossError::Clock)
}

#[cfg(test)]
mod feature_gate {
    #[test]
    fn the_order_sender_exists_only_with_its_feature() {
        assert_eq!(super::ORDER_SUBMIT_COMPILED, cfg!(feature = "order-submit"));
        #[cfg(feature = "order-submit")]
        {
            // Names the sender: this block compiles only in the order build.
            let _ = std::mem::size_of::<
                crate::order::TossOrderSender<'static, crate::transport::ReqwestTransport>,
            >();
        }
        #[cfg(all(feature = "net", not(feature = "order-submit")))]
        {
            // The read build's client records no write: there is no write path.
            assert!(!crate::endpoint::Operation::GetOrders.is_write());
        }
    }
}

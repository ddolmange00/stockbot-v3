//! `stock-stream` — the KIS realtime websocket runtime (S8 E-4a).
//!
//! The workspace's first async, network-touching crate. Everything below it is
//! a pure kernel; this crate is the only place a socket, a credential or a
//! wall clock exists, and it adds **no market semantics of its own**.
//!
//! # Assembly
//!
//! | this crate | reused kernel | what the kernel decides |
//! |---|---|---|
//! | [`auth`] | — | (approval exchange, this crate only) |
//! | [`session`] | — | (socket, subscribe diff, reconnect ladder) |
//! | [`pipeline`] | [`stock_provider::kis::frame`] | what a realtime line says |
//! | [`pipeline`] | [`stock_provider::quote`] | normal / locked / crossed / one-sided / empty / stale |
//! | [`pipeline`] | [`stock_provider::aggregate`] | which second closed, revised, or never had a feed |
//! | [`pipeline`] | [`stock_provider::kis::frame`] | KRX and overseas prints become bars; NXT is observed only |
//! | [`pipeline`] | [`stock_feed::dedup`] | is this record a retransmit |
//! | [`pipeline`] | [`stock_feed::sequence`] | is the stream sequenced, gapped or stale |
//! | [`pipeline`] | [`stock_lake`] | what is committed in a partition |
//! | [`quotes`] | [`stock_provider::quote`] · [`stock_lake`] | (end-of-second book rows, this crate) |
//! | [`hot`] | [`stock_feed::alloc`] | which instruments may hold a scarce subscription |
//! | [`hot_demand`] | [`stock_feed::alloc`] | (the runtime's HOT demand document, read here, written by `stock-host`) |
//! | [`vi`] | [`stock_lake`] | (the polled KRX VI state of the runner's KR instruments, `vi_state.v2`) |
//! | [`open_auction`] | [`stock_lake`] | (the tape's KRX opening-call expected price of the KR lots and working orders before the open, `open_auction`) |
//! | [`nxt`] | [`stock_lake`] | (the REST tape's KR NXT pre-/after-market minutes of the lots and working orders, `bars_nxt`) |
//! | [`held_lane`] | [`tape`], [`stock_lake`] | (the extended-session minutes of the lots and working orders of a market whose window is not open: `bars_rest_ext`, `bars_nxt`) |
//! | [`schedule`] | [`stock_data::calendar`] | which market session is live, in its own zone |
//! | [`live`] | [`stock_data::calendar`] · [`tape`] | (the desk's live view: `ui_demand.v1` in, `live_view.v2` cache out) |
//! | [`collector`] | all of the above | (the supervised multi-market, multi-day run) |
//! | [`config`] | [`stock_domain`] · [`stock_data::calendar`] | identity, market, session zone |
//!
//! # Data flow
//!
//! ```text
//!   Demand[] ─▶ hot::HotSet ─▶ watch<Vec<Subscription>> ─▶ session::KisWsSession
//!                                                              │ bounded mpsc
//!                                                              ▼
//!                                             pipeline::Pipeline ─▶ CommitUnit
//!                                                     │                  │
//!                                            latest book (memory)   LakeWriter
//!                                                     │                  ▼
//!                              (--quotes) QuoteCommitUnit   lake/canonical/bars/market=KR/tf=S1/…
//!                                                     │
//!                                           quotes::QuoteWriter
//!                                                     ▼
//!                                  lake/canonical/quotes/market=KR/tf=S1/…
//! ```
//!
//! # Invariants
//!
//! * **No order capability.** [`config::StreamCredentials`] has no account
//!   field and the boot guard refuses an env file that carries one, so the
//!   process cannot place, amend or cancel anything.
//! * **No secret in a log, an error or a snapshot.** See [`config::SecretString`]
//!   and the note at the top of [`error`].
//! * **No unbounded channel.** The session event channel is bounded and full
//!   means wait, never drop (`IMP-CODE-RULES` §8).
//! * **No clock inside a kernel.** Every instant enters as an explicit
//!   `now_ns`, so a replay of the same frames produces the same bars.
//! * **A generation is a snapshot.** [`pipeline::LakeWriter`] and
//!   [`quotes::QuoteWriter`] hold the session's rows per partition and rewrite
//!   the whole set, so a commit adds rows instead of replacing them and a
//!   restart continues instead of truncating.
//! * **No `unwrap`/`expect` outside tests.**

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod auth;
pub mod collector;
pub mod commit_lane;
pub mod config;
pub mod coverage;
pub mod credit_balance;
pub mod error;
pub mod facts;
pub mod flow;
pub mod held_lane;
pub mod hot;
pub mod hot_demand;
pub mod investor_intraday;
pub mod lake_gc;
pub mod large_prints;
pub mod live;
pub mod nxt;
pub mod open_auction;
pub mod overseas_index;
pub mod pipeline;
pub mod placement;
pub mod public_http;
pub mod quotes;
pub mod ranks;
pub mod rest;
pub mod rest_coverage;
pub mod retired_gc;
pub mod schedule;
pub mod sector_index;
pub mod session;
pub mod tape;
pub mod vi;

pub use error::StreamError;

/// First 8 hex characters of the SHA-256 of `bytes`.
///
/// The redaction primitive of this crate. A provider string — a control
/// acknowledgement message, a frame payload — may contain anything the provider
/// chose to echo back, including credential material, so it is never logged.
/// The digest is enough to say "this is the same payload as the one three lines
/// up" and not enough to recover a single byte of it.
pub fn short_digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(bytes);
    hex::encode(&digest[..4])
}

/// Reads the wall clock as epoch nanoseconds.
///
/// The **only** wall-clock read in the crate: every `now_ns` in a kernel or a
/// bar timestamp comes from here, through an argument, which is what makes live
/// and replay the same code path. ([`session`] additionally uses tokio's
/// monotonic timers for delays and timeouts — those measure elapsed time and
/// never name an instant, so they cannot reach a bar.) A pre-1970 clock is
/// refused rather than wrapped into a negative instant.
pub fn wall_clock_ns() -> Result<i64, StreamError> {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| StreamError::Config {
            field: "system clock",
            reason: "is set before 1970-01-01".to_string(),
        })?;
    i64::try_from(since_epoch.as_nanos()).map_err(|_| StreamError::Config {
        field: "system clock",
        reason: "is outside the representable nanosecond range".to_string(),
    })
}

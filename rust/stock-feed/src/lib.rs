//! `stock-feed` — STOCKBOT V3 live-feed **pure kernels** (S8 E-2).
//!
//! Three deterministic state machines sit between a market data source and the
//! rest of the engine:
//!
//! | module | question it answers | source of truth |
//! |---|---|---|
//! | [`alloc`] | which instruments may hold a scarce HOT subscription right now | `plan/S8.md` §E (IN-0065) |
//! | [`dedup`] | has this event already been seen, or is it a later revision | `plan/DAT.md` (IN-0053) |
//! | [`sequence`] | is the delta stream contiguous, gapped, resyncing or stale | `plan/DAT.md` (IN-0022) |
//!
//! Everything here is `input -> output`: no socket, no task runtime, no clock
//! read. Every instant arrives as an explicit `now_ns` argument, so live and
//! replay drive the identical code with identical results. The KIS websocket
//! session, its framing and its parsing are **not** in this crate — they are
//! S8 E-3.
//!
//! Contract carried over from `stock-domain`:
//!
//! * instrument identity is [`stock_domain::instrument::InstrumentId`], never a
//!   display ticker;
//! * capability health uses the six terms of `STRATEGY.md` §9
//!   ([`stock_domain::quality::Quality`]); a lost subscription is reported as
//!   `DEGRADED`, never hidden behind a last-known price;
//! * failures are [`error::FeedError`], never a default value.

#![forbid(unsafe_code)]

/// Declares a contract enum: stable `code()` string, `Display`, `from_code()`,
/// and `ALL` in declaration order, with serde round-tripping through `code()`.
///
/// Declaration order is contract order: the derived `Ord` is what the allocator
/// sorts priorities by, so variants are written most-important first.
macro_rules! feed_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $code:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(
            Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
            ::serde::Serialize, ::serde::Deserialize
        )]
        pub enum $name {
            $(
                $(#[$vmeta])*
                #[serde(rename = $code)]
                $variant
            ),+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: [$name; [$($code),+].len()] = [ $( $name::$variant ),+ ];

            /// Stable contract string shared by logs, snapshots and surfaces.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }

            /// Parses a contract string. Unknown input is an error, never a default.
            pub fn from_code(code: &str) -> ::core::result::Result<Self, $crate::error::FeedError> {
                match code {
                    $( $code => Ok($name::$variant), )+
                    other => Err($crate::error::FeedError::UnknownCode(other.to_string())),
                }
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.code())
            }
        }
    };
}

feed_enum! {
    /// How instrument ids are spelled in a snapshot or a lake generation.
    ///
    /// The canonical-id migration (S8 E-5b, `stock-symbol`) makes both
    /// spellings readable at once: a partition written before the cutover holds
    /// raw provider symbols, one written after holds opaque
    /// `^(KR|US)-[0-9]{9}$` ids. The two are **not** interchangeable — the same
    /// string means a different security — so every artefact that carries ids
    /// says which scheme it holds, and restoring a snapshot under the other one
    /// is refused rather than reinterpreted (GPT-PROPOSAL-0003 §2-4:
    /// *"snapshots containing old raw-symbol ids need explicit version
    /// migration/rejection, not silent reinterpretation"*).
    ///
    /// The codes are lower case because they are also the value half of the
    /// `id-scheme:<code>` lineage entry a lake generation records
    /// (`stock_symbol::id_scheme_marker`).
    pub enum IdScheme {
        /// Provider symbols, as every producer writes today.
        Raw => "raw",
        /// Opaque permanent ids minted by the symbol master.
        Canonical => "canonical",
    }
}

impl Default for IdScheme {
    /// [`IdScheme::Raw`] — what every producer writes until the cutover.
    fn default() -> IdScheme {
        IdScheme::Raw
    }
}

pub mod alloc;
pub mod dedup;
pub mod error;
pub mod sequence;

/// Advances a monotonic instant cursor, refusing a backwards clock.
///
/// The three kernels all measure elapsed time (cooldown, TTL, staleness), so a
/// `now_ns` earlier than one already observed is a broken clock, not a late
/// event. Equal instants are legal: a batch may be evaluated at one instant.
pub(crate) fn advance_clock(cursor: &mut Option<i64>, now_ns: i64) -> Result<(), error::FeedError> {
    match *cursor {
        Some(previous) if now_ns < previous => Err(error::FeedError::ClockWentBackward {
            now_ns,
            previous_ns: previous,
        }),
        _ => {
            *cursor = Some(now_ns);
            Ok(())
        }
    }
}

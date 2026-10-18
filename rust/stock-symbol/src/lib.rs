//! `stock-symbol` — the revisioned symbol master (S8 E-5b).
//!
//! # The question this crate owns
//!
//! **Which security is this ticker, at this instant?** — and its reverse,
//! **which ticker did this security print under?** Both answers change over
//! time, and the id must not: `STRATEGY.md` §2 already says strategy consumes a
//! *permanent* `instrument_id` and keeps `venue_symbol` history, and IN-0018
//! already requires symbol-master changes, listings, delistings and venue moves
//! to be revisioned events. This crate is that ledger.
//!
//! ```text
//!   ListingEvent[]  ──▶ SymbolMaster ──▶ Resolver
//!   (append-only)        (derived           (provider, venue?, symbol, at_ns)
//!        │                indexes)                     │
//!        │                                             ├─ Resolved(id, window)
//!        ▼                                             ├─ Ambiguous([id, ...])
//!  symbol_master.v1 ──▶ stock-lake generation          └─ Unknown
//!  lake/canonical/symbol_master/market=KR/period=2026
//! ```
//!
//! # Four rules
//!
//! * **The id is opaque and permanent.** [`id::CanonicalId`] is
//!   `^(KR|US)-[0-9]{9}$`; the namespace is not a venue and not a routing hint.
//!   KRX and NXT share one id, a rename keeps it, a reused ticker gets a new one.
//! * **Only the master mints.** [`master::SymbolMaster::mint`] is the single
//!   producer; the counter is per market, monotonic, and never re-issues a
//!   number the ledger has seen. A parser that meets an unknown symbol gets
//!   [`resolver::Resolution::Unknown`] and writes nothing.
//! * **Nothing is edited.** A correction is a new event with `supersedes`; a
//!   delist closes a window; a relist opens another one under the same id.
//! * **No clock, no socket.** Every instant arrives as an argument, so a replay
//!   of the same events rebuilds the identical master.
//!
//! # What this crate does *not* do in this slice
//!
//! It does not tighten `stock_domain::instrument::InstrumentId`, and it does not
//! cut any producer over to canonical ids. The adapters
//! (`stock-stream::pipeline`, `stock-migrate`, `python/stockbot_io`) take a
//! resolver as an **option** and keep the raw-symbol path as the default; the
//! two id schemes are tagged (`id-scheme:raw` / `id-scheme:canonical`) so one
//! generation never mixes them.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

/// Declares a contract enum: stable `code()` string, `Display`, `from_code()`,
/// `ALL` in declaration order, and serde that round-trips through `code()`.
///
/// The same shape as `stock_domain`'s `code_enum!` and `stock_feed`'s
/// `feed_enum!`. It is repeated rather than shared because exporting a macro
/// would make every crate that uses it depend on the exporter's error type, and
/// the error type is exactly what differs.
macro_rules! symbol_enum {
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

            /// Stable contract string shared by the ledger, Parquet and reports.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }

            /// Parses a contract string. Unknown input is an error, never a default.
            pub fn from_code(code: &str)
                -> ::core::result::Result<Self, $crate::error::SymbolError>
            {
                match code {
                    $( $code => Ok($name::$variant), )+
                    other => Err($crate::error::SymbolError::field(
                        stringify!($name),
                        format!("{other:?} is not a known code"),
                    )),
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

pub mod arrow_io;
pub mod class;
pub mod error;
pub mod event;
pub mod id;
pub mod master;
pub mod resolver;
pub mod state;
pub mod venue;

pub use class::{CLASS_NAMESPACE, InstrumentClass};
pub use error::SymbolError;
pub use event::{Alias, EventKind, ListingEvent, ListingEventWire, NewListingEvent, RecordKind};
pub use id::CanonicalId;
pub use master::{Listing, Mint, SymbolMaster};
pub use resolver::{Resolution, ResolveQuery, Resolver};
pub use state::{Evidence, KnownListings, ListingState, Successor, Window};
pub use venue::{IssuerScheme, SecurityScheme, Venue};

/// Prefix of the lineage entry that says how a generation spells its ids.
///
/// The lake keeps both generations readable during the migration, so every
/// generation states its spelling in `source_revisions`
/// (`id-scheme:raw` / `id-scheme:canonical`). Without it a reader cannot tell a
/// raw-symbol partition from a canonical one, and the two must never be mixed
/// inside one generation (GPT-PROPOSAL-0003 §1 *"the cutover from current
/// raw-symbol ids must be one explicit data-generation migration"*).
///
/// The scheme vocabulary itself is `stock_feed::IdScheme`: the snapshots that
/// have to refuse a foreign scheme live in that crate, and it is a pure kernel
/// with no lake dependency.
pub const ID_SCHEME_MARKER_PREFIX: &str = "id-scheme:";

/// The lineage marker a generation written under `scheme` carries.
pub fn id_scheme_marker(scheme: &str) -> String {
    format!("{ID_SCHEME_MARKER_PREFIX}{scheme}")
}

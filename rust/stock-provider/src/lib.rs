//! `stock-provider` — STOCKBOT V3 provider-plane **pure kernels** (S8 E-3).
//!
//! Four deterministic modules sit between a market-data provider and the rest
//! of the engine:
//!
//! | module | question it answers | source of truth |
//! |---|---|---|
//! | [`kis::frame`] | what exactly did this KIS realtime line say | `plan/S8.md` §E, GPT-PROPOSAL-0001 §5 |
//! | [`quote`] | is this book normal, locked, crossed, one-sided or stale | `plan/DAT.md` (IN-0056), `plan/impl/IMP-50-DATA.md` §12 |
//! | [`aggregate`] | which bars closed, which were revised, which never had a feed | `plan/impl/IMP-50-DATA.md` §8·§9 |
//! | [`orchestrator`] | which provider may be called, and what is each capability worth right now | `plan/DAT.md` (IN-0046·IN-0091), GPT-PROPOSAL-0001 §4 |
//!
//! Everything here is `input -> output`: no socket, no task runtime, no clock
//! read, no environment read. Every instant arrives as an explicit `now_ns`
//! argument, so live and replay drive the identical code with identical
//! results. The KIS websocket session itself — connect, subscribe, reconnect
//! backoff — is **not** in this crate; it is S8 E-4 (`stock-runtime`).
//!
//! Contract carried over from `stock-domain`:
//!
//! * prices, sizes and money are [`stock_domain::numeric::Fixed`] integer ticks,
//!   never `f64`;
//! * instrument identity is [`stock_domain::instrument::InstrumentId`], never a
//!   display ticker;
//! * capability health uses the six canonical terms of `STRATEGY.md` §9
//!   ([`stock_domain::quality::Quality`]); the two runtime transients
//!   ([`orchestrator::RuntimeTransient`]) are a separate axis and never
//!   overwrite one of the six;
//! * point-in-time clocks are [`stock_domain::time::Pit4`];
//! * every failure is an [`error::ProviderError`], never a substituted default.

#![forbid(unsafe_code)]

/// Declares a contract enum: stable `code()` string, `Display`, `from_code()`,
/// and `ALL` in declaration order, with serde round-tripping through `code()`.
///
/// Mirrors `code_enum!` in `stock-domain` (that macro is crate-private there,
/// so it cannot be imported). Declaration order is contract order.
macro_rules! provider_enum {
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

            /// Stable contract string shared by config, logs and tests.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }

            /// Parses a contract string. Unknown input is an error, never a default.
            pub fn from_code(code: &str) -> ::core::result::Result<Self, $crate::error::ProviderError> {
                match code {
                    $( $code => Ok($name::$variant), )+
                    other => Err($crate::error::ProviderError::UnknownCode(other.to_string())),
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

pub mod aggregate;
pub mod error;
pub mod kis;
pub mod orchestrator;
pub mod quote;

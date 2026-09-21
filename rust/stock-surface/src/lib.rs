//! `stock-surface` — pure human-loop kernel (S8 F, ladder 60).
//!
//! The part of `plan/impl/IMP-60-HUMAN-OPS.md` that can be stated without a
//! socket, a database or a clock:
//!
//! * [`command`] — the §3 [`HumanCommand`] and its durable intake order
//!   (expired → stale → persist `RECEIVED` → evaluate → final), where "stale"
//!   reads the command's class: a protection command is waived through a
//!   revision that moved and the waiver is recorded as a [`StaleObserved`]
//!   (IN-0037), everything else is refused. Plus the §4
//!   five-axis evidence a risk-increasing command needs, and
//!   [`CommandLedger`], the append-only book where the same `command_id`
//!   resent by a double click or a reconnect returns the first judgement and
//!   adds no row.
//! * [`card`] — the §5 human read model. Every axis that can go stale says so
//!   ([`CardAxis`]); an absent axis stays absent instead of being rendered as
//!   a zero, and [`HumanCard::completeness`] names the ones that are.
//! * [`ledger`] — `STRATEGY.md` §14's Human Decision Ledger: what the human
//!   did and what the brain wanted at the same moment, with
//!   [`HumanDecisionEvent::divergence`] **derived** from the two rather than
//!   asserted by whoever wrote the row.
//!
//! # Purity
//!
//! No clock, no filesystem, no network, no `f64` (`IMP-CODE-RULES` §3/§4/§12).
//! Every "now" is an explicit `now_ns: i64` argument, so an expiry check is a
//! function of its inputs and a golden can pin it. Prices and quantities are
//! [`stock_domain::numeric::Fixed`] integer ticks.
//!
//! # Authentication is not a string
//!
//! `IMP-60` 금지 is explicit: *"UI string issued_by를 인증으로 사용"*. The actor
//! on a [`HumanCommand`] is therefore a claim, never a credential. Authority
//! comes from [`ActorAuth`], which carries a verified principal and the method
//! that verified it, and [`CommandLedger::dispatch`] refuses evidence whose
//! authenticated actor is not the actor the command claims. No command of any
//! risk class dispatches without one.
//!
//! # Vocabulary
//!
//! [`stock_domain::human::HumanCommandState`] is the lifecycle — it is reused
//! verbatim, not redeclared, and its four codes are the ones
//! `stock-domain/migrations/human.sql` accepts.
//! [`stock_domain::quality::Quality`] is the absence vocabulary,
//! [`stock_domain::execution::OrderState`] the broker order state on a card,
//! and [`stock_domain::instrument::InstrumentId`] the instrument identity in
//! the decision ledger.
//!
//! Source of truth: `plan/impl/IMP-60-HUMAN-OPS.md` §3–§5, `STRATEGY.md` §14
//! (Human Decision Ledger), `plan/MEA.md` MEA-13, `plan/OPS.md` (IN-0037,
//! IN-0093 local authority boundary).

#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// Declares a contract enum with a stable `code()` string, `Display`,
/// `from_code()`, `ALL` in declaration order and serde through `code()`.
///
/// `stock-domain` has the same macro but keeps it crate-private, so it cannot
/// be reused from here; this is a local copy, not a second vocabulary. Every
/// enum it declares below is this crate's own — no `stock-domain` enum is
/// redeclared.
macro_rules! code_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $code:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(
            Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord,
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

            /// Stable contract string shared by schema, storage and the UI.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }

            /// Parses a contract string. Unknown input is an error, never a default.
            ///
            /// # Errors
            ///
            /// [`crate::error::SurfaceError::UnknownCode`] for anything else.
            pub fn from_code(code: &str)
                -> ::core::result::Result<Self, $crate::error::SurfaceError>
            {
                match code {
                    $( $code => Ok($name::$variant), )+
                    other => Err($crate::error::SurfaceError::UnknownCode(
                        other.to_string(),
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

/// Declares a validated string identifier: non-blank, `as_str`, `Display`, and
/// serde in both directions through the constructor, so a blank id cannot
/// arrive from a stored row any more than from a call site.
macro_rules! surface_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        #[derive(
            Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord,
            serde::Serialize, serde::Deserialize
        )]
        #[serde(into = "String", try_from = "String")]
        pub struct $name(String);

        impl $name {
            #[doc = concat!("Rejects a blank `", $field, "`.")]
            ///
            /// # Errors
            ///
            /// [`crate::error::SurfaceError::InvalidField`] for an empty or
            /// whitespace-only value.
            pub fn new(
                value: impl Into<String>,
            ) -> Result<$name, $crate::error::SurfaceError> {
                let value = value.into();
                if value.trim().is_empty() {
                    return Err($crate::error::SurfaceError::invalid_field(
                        $field,
                        "must not be blank",
                    ));
                }
                Ok($name(value))
            }

            /// The validated value.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = $crate::error::SurfaceError;

            fn try_from(value: String) -> Result<$name, $crate::error::SurfaceError> {
                $name::new(value)
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

pub mod card;
pub mod command;
pub mod error;
pub mod ledger;
pub mod trade_review;

pub use card::{
    Absence, AgeNs, AsOf, BrokerOrderStates, BrokerOrderView, CapabilityFreshness,
    CapabilityReport, CapitalDenial, CapitalDenials, CardAxis, CardField, Completeness,
    DecisionReason, FeedSeq, HumanCard, HumanCardDraft, PackageRef, ProtectionCoverage,
    ReadModelStamp, ReleaseBundleId, ScenarioRef, StateSnapshot, WhyNot, WhyNotEntry,
};
pub use command::{
    ActorAuth, ActorId, ApprovalEvent, ApprovalId, AuthMethod, CommandEntry, CommandId,
    CommandLedger, CommandOutcome, CommandRecord, EntityId, EntityKind, EntityRef, ExplicitConfirm,
    HumanCommand, HumanCommandKind, HumanPayload, IntakeVerdict, NeutralCommand, PayloadValue,
    RejectReason, Rejection, RiskApproval, RiskClass, RiskIncreasing, RiskReducing, StaleObserved,
    StaleStage, StateRefresh, authorize,
};
pub use error::SurfaceError;
pub use ledger::{
    AccountId, BrainIntent, EventId, HumanAction, HumanDecisionEvent, HumanDecisionRow,
    RiskDirection, divergence,
};

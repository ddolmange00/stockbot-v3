//! Broker error classification and what to do next (`IMP-40` §12).
//!
//! The decision is a pure function of `(class, state, attempts, policy)`, so
//! "when may execution retry?" is answerable from one table instead of from the
//! call sites that happen to catch each error.
//!
//! Two rules dominate it:
//!
//! * **A retry is only safe while nothing has been sent.** Once the order has
//!   an order id, a transport failure says nothing about whether the broker
//!   holds the order, so the answer is
//!   [`BrokerAction::Reconcile`], never a second submit.
//! * **[`BrokerErrorClass::AmbiguousSubmit`] never retries at all**, in any
//!   state. `IMP-40` §12: "reconcile first, never blind retry", and `IMP-40`
//!   Acceptance counts blind retries out of `UnknownRecovery` as zero.

use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
pub use stock_domain::execution::BrokerErrorTaxonomyIdentity;
use stock_domain::execution::OrderState;

use crate::error::ExecutionError;

/// Semantic version of the closed classes and next-action policy (IN-0058).
/// Bump on semantic changes, including ones outside the boundary projection
/// used by [`current_broker_error_taxonomy_identity`], and review its golden.
pub const BROKER_ERROR_TAXONOMY_VERSION: u32 = 1;

/// Identity of this kernel's classes and policy, computed from their behavior.
///
/// SHA-256 domain `stock-execution.broker-error-taxonomy.v1\0`; each field
/// is prefixed by its big-endian u64 byte length. In order: semantic version
/// (u32), class/state counts (u64), then declaration-order class/state codes
/// and policy results. Strings are UTF-8; numeric values are big-endian.
/// Budgets are 0, 1, 2, 3, u32::MAX; validation is INVALID or VALID + stored
/// budget. For valid budgets, attempts are 0, 1, max-1, max, max+1, u32::MAX
/// (saturating at the endpoints, retaining duplicates). Each result encodes
/// RETRY + after_attempt, RECONCILE, TERMINAL + state code, or ESCALATE.
///
/// This covers all closed classes/states and today's retry branches. It is
/// a drift guard, not proof over every u32 input: new policy branches must
/// extend the projection and bump [`BROKER_ERROR_TAXONOMY_VERSION`].
///
/// # Errors
///
/// [`DomainError::InvalidField`] if the rendered identity does not parse as a
/// canonical `broker-error.v<N>:sha256:<hex>` — the same validator every
/// stored identity passes through, so this function carries no unwrap
/// (`IMP-CODE-RULES` §10).
pub fn current_broker_error_taxonomy_identity() -> Result<BrokerErrorTaxonomyIdentity, DomainError>
{
    let mut hash = Sha256::new();
    hash.update(b"stock-execution.broker-error-taxonomy.v1\0");
    let mut field = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    };
    field(&BROKER_ERROR_TAXONOMY_VERSION.to_be_bytes());
    field(&(BrokerErrorClass::ALL.len() as u64).to_be_bytes());
    field(&(OrderState::ALL.len() as u64).to_be_bytes());
    for class in BrokerErrorClass::ALL {
        field(class.code().as_bytes());
        for state in OrderState::ALL {
            field(state.code().as_bytes());
            for max in [0, 1, 2, 3, u32::MAX] {
                field(&max.to_be_bytes());
                let Ok(policy) = RetryPolicy::new(max) else {
                    field(b"INVALID");
                    continue;
                };
                field(b"VALID");
                field(&policy.max_attempts().to_be_bytes());
                for attempts in [
                    0,
                    1,
                    max.saturating_sub(1),
                    max,
                    max.saturating_add(1),
                    u32::MAX,
                ] {
                    field(&attempts.to_be_bytes());
                    match next_action(class, state, attempts, &policy) {
                        BrokerAction::Retry { after_attempt } => {
                            field(b"RETRY");
                            field(&after_attempt.to_be_bytes());
                        }
                        BrokerAction::Reconcile => field(b"RECONCILE"),
                        BrokerAction::Terminal(terminal) => {
                            field(b"TERMINAL");
                            field(terminal.code().as_bytes());
                        }
                        BrokerAction::Escalate => field(b"ESCALATE"),
                    }
                }
            }
        }
    }
    BrokerErrorTaxonomyIdentity::new(format!(
        "broker-error.v{BROKER_ERROR_TAXONOMY_VERSION}:sha256:{}",
        hex::encode(hash.finalize())
    ))
}

/// What the broker's refusal actually was (`IMP-40` §12).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum BrokerErrorClass {
    /// Socket, DNS, TLS or 5xx — the request may or may not have arrived.
    #[serde(rename = "RETRYABLE_TRANSPORT")]
    RetryableTransport,
    /// The broker throttled us. Same ambiguity as transport, plus a wait.
    #[serde(rename = "RATE_LIMIT")]
    RateLimit,
    /// The broker understood the order and refuses it. Resending it unchanged
    /// produces the same refusal.
    #[serde(rename = "PERMANENT_REJECT")]
    PermanentReject,
    /// Credentials or approval failed. No order exists and none will until a
    /// human fixes the credential.
    #[serde(rename = "AUTH")]
    Auth,
    /// The venue is closed, halted or otherwise not accepting this order.
    #[serde(rename = "MARKET_STATE")]
    MarketState,
    /// The submit may have landed. This is the dangerous one.
    #[serde(rename = "AMBIGUOUS_SUBMIT")]
    AmbiguousSubmit,
}

impl BrokerErrorClass {
    /// Every variant, in declaration order.
    pub const ALL: [BrokerErrorClass; 6] = [
        BrokerErrorClass::RetryableTransport,
        BrokerErrorClass::RateLimit,
        BrokerErrorClass::PermanentReject,
        BrokerErrorClass::Auth,
        BrokerErrorClass::MarketState,
        BrokerErrorClass::AmbiguousSubmit,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            BrokerErrorClass::RetryableTransport => "RETRYABLE_TRANSPORT",
            BrokerErrorClass::RateLimit => "RATE_LIMIT",
            BrokerErrorClass::PermanentReject => "PERMANENT_REJECT",
            BrokerErrorClass::Auth => "AUTH",
            BrokerErrorClass::MarketState => "MARKET_STATE",
            BrokerErrorClass::AmbiguousSubmit => "AMBIGUOUS_SUBMIT",
        }
    }
}

impl core::fmt::Display for BrokerErrorClass {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// How many attempts a pre-submit failure gets.
///
/// A struct rather than a bare `u32` so the bound arrives validated and a
/// zero — which would mean "never even try once" — cannot be passed by
/// accident.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "RetryPolicyWire")]
pub struct RetryPolicy {
    max_attempts: u32,
}

/// Untrusted on-the-wire shape of [`RetryPolicy`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RetryPolicyWire {
    max_attempts: u32,
}

impl TryFrom<RetryPolicyWire> for RetryPolicy {
    type Error = ExecutionError;

    fn try_from(wire: RetryPolicyWire) -> Result<Self, Self::Error> {
        RetryPolicy::new(wire.max_attempts)
    }
}

impl RetryPolicy {
    /// Rejects `max_attempts == 0`.
    pub fn new(max_attempts: u32) -> Result<RetryPolicy, ExecutionError> {
        if max_attempts == 0 {
            return Err(ExecutionError::invalid_field(
                "retry_policy.max_attempts",
                "must be at least 1",
            ));
        }
        Ok(RetryPolicy { max_attempts })
    }

    /// Attempts allowed before the failure is escalated.
    pub const fn max_attempts(self) -> u32 {
        self.max_attempts
    }
}

/// What execution does with the failure.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BrokerAction {
    /// Send again. Only ever returned when nothing has reached the broker yet.
    Retry {
        /// Attempts already made when this answer was computed.
        after_attempt: u32,
    },
    /// Establish broker truth before anything else.
    Reconcile,
    /// The order is dead in this state; record it.
    Terminal(OrderState),
    /// A human decides. No order is created or destroyed by this answer.
    Escalate,
}

/// The `(class, state)` table `IMP-40` §12 asks for.
///
/// `attempts` is the number of attempts already made under this
/// [`crate::idempotency::IdempotencyKey`].
///
/// | class | `PREFLIGHT` | working (`SUBMITTED`..`PENDING_CANCEL`, `UNKNOWN_RECOVERY`) | `INTENT` | terminal |
/// |---|---|---|---|---|
/// | `RETRYABLE_TRANSPORT` | `Retry` while `attempts < max`, else `Escalate` | `Reconcile` | `Reconcile` | `Escalate` |
/// | `RATE_LIMIT` | same as above | `Reconcile` | `Reconcile` | `Escalate` |
/// | `PERMANENT_REJECT` | `Terminal(REJECTED)` | `Terminal(REJECTED)` where the table allows it, else `Reconcile` | `Terminal(REJECTED)` | `Escalate` |
/// | `AUTH` | `Escalate` | `Escalate` | `Escalate` | `Escalate` |
/// | `MARKET_STATE` | `Escalate` | `Escalate` | `Escalate` | `Escalate` |
/// | `AMBIGUOUS_SUBMIT` | `Reconcile` | `Reconcile` | `Reconcile` | `Escalate` |
///
/// Two rows deserve their reason spelled out:
///
/// * `PERMANENT_REJECT` on a `PARTIAL` or `PENDING_CANCEL` order is
///   [`BrokerAction::Reconcile`], not a rejection: shares have already filled,
///   so "the broker rejected it" and "the broker filled 40 of it" cannot both
///   be true, and [`OrderState::can_transition`] has no `PARTIAL -> REJECTED`
///   edge to record it with.
/// * A broker error about an order that is already `FILLED`/`CANCELLED`/
///   `REJECTED` is a divergence between two things that should agree, so it
///   goes to a human rather than reopening a sealed order.
pub const fn next_action(
    class: BrokerErrorClass,
    state: OrderState,
    attempts: u32,
    policy: &RetryPolicy,
) -> BrokerAction {
    if state.is_terminal() {
        return BrokerAction::Escalate;
    }
    match class {
        BrokerErrorClass::Auth | BrokerErrorClass::MarketState => BrokerAction::Escalate,
        BrokerErrorClass::AmbiguousSubmit => BrokerAction::Reconcile,
        BrokerErrorClass::PermanentReject => {
            if state.can_transition(OrderState::Rejected) {
                BrokerAction::Terminal(OrderState::Rejected)
            } else {
                BrokerAction::Reconcile
            }
        }
        BrokerErrorClass::RetryableTransport | BrokerErrorClass::RateLimit => {
            // Only PREFLIGHT is provably un-sent. Anything later may be resting
            // at the broker, and a second submit would be a duplicate order.
            if !matches!(state, OrderState::Preflight) {
                BrokerAction::Reconcile
            } else if attempts < policy.max_attempts {
                BrokerAction::Retry {
                    after_attempt: attempts,
                }
            } else {
                BrokerAction::Escalate
            }
        }
    }
}

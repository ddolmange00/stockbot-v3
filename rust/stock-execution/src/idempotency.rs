//! Stable idempotency key for a broker submission (`IMP-40` §9,
//! `IMP-CODE-RULES` §7).
//!
//! ```text
//! idempotency_key = sha256(account_id || instrument_id || intent_id || intent_revision)
//! ```
//!
//! # Framing
//!
//! `||` is not concatenation. `stock-domain` already fixes the project's
//! hash-input framing — `<utf8 byte length>:<value>` per variable value, one
//! `key=` prefix per field, newline separated ([`stock_domain::package`]'s
//! `framed`, used by `package_hash` and `decision_semantic_fingerprint.v1`) —
//! and the same rule is used here so that an account id containing `:` or a
//! newline cannot impersonate the next field. That helper is `pub(crate)` in
//! `stock-domain`, so the rule is re-implemented in `framed` rather than
//! called; the byte sequence it produces is identical, and
//! `golden_order_fsm::idempotency_framing_matches_stock_domain_rule` pins the
//! shape against a literal.
//!
//! The key must survive a process restart, so nothing that varies per run —
//! no clock, no pid, no random nonce — is an input. Two runtimes that produce
//! the same intent at the same revision produce the same key, which is what
//! makes "send it again" safe to refuse.

use sha2::{Digest, Sha256};
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Qty;
use stock_position::OrderId;

use crate::error::ExecutionError;
use crate::order::OrderRecord;

/// Version tag that leads the hash input. Changing the framing changes this
/// string, so two rules can never collide on the same digest.
pub const IDEMPOTENCY_RULE_ID: &str = "idempotency_key.v1";

/// Lower-case sha256 hex of the framed `(account, instrument, intent,
/// revision)` tuple.
///
/// Fields are private and serde routes through [`IdempotencyKey::parse`], so a
/// truncated or upper-case digest cannot arrive from a struct literal or a
/// JSON document.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// Derives the key from the four inputs `IMP-CODE-RULES` §7 names.
    ///
    /// A blank `account_id` or `intent_id` is refused: a key derived from a
    /// blank field is a key shared with every other blank-field intent.
    pub fn derive(
        account_id: &str,
        instrument_id: &InstrumentId,
        intent_id: &str,
        intent_revision: u32,
    ) -> Result<IdempotencyKey, ExecutionError> {
        if account_id.trim().is_empty() {
            return Err(ExecutionError::invalid_field(
                "idempotency.account_id",
                "must not be blank",
            ));
        }
        if intent_id.trim().is_empty() {
            return Err(ExecutionError::invalid_field(
                "idempotency.intent_id",
                "must not be blank",
            ));
        }

        let mut buf = String::new();
        buf.push_str(IDEMPOTENCY_RULE_ID);
        buf.push('\n');
        buf.push_str("account_id=");
        framed(&mut buf, account_id);
        buf.push('\n');
        buf.push_str("instrument_id=");
        framed(&mut buf, instrument_id.as_str());
        buf.push('\n');
        buf.push_str("intent_id=");
        framed(&mut buf, intent_id);
        buf.push('\n');
        buf.push_str("intent_revision=");
        framed(&mut buf, &intent_revision.to_string());
        buf.push('\n');

        Ok(IdempotencyKey(hex::encode(Sha256::digest(buf.as_bytes()))))
    }

    /// Accepts a previously derived key, refusing anything that is not 64
    /// lower-case hex characters — the same shape
    /// `stock-domain`'s `required_sha256_hex` enforces on a package hash.
    pub fn parse(value: impl Into<String>) -> Result<IdempotencyKey, ExecutionError> {
        let value = value.into();
        let looks_right = value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !looks_right {
            return Err(ExecutionError::invalid_field(
                "idempotency_key",
                "must be 64 lower-case hex characters",
            ));
        }
        Ok(IdempotencyKey(value))
    }

    /// The validated digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for IdempotencyKey {
    type Error = ExecutionError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        IdempotencyKey::parse(value)
    }
}

impl<'de> serde::Deserialize<'de> for IdempotencyKey {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(de)?;
        IdempotencyKey::parse(raw).map_err(serde::de::Error::custom)
    }
}

impl core::fmt::Display for IdempotencyKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Appends `<utf8 byte length>:<value>` — the framing that keeps a value
/// containing a separator from impersonating the next field. Byte-for-byte the
/// rule `stock_domain::package`'s `framed` applies (see the module docs for why
/// it is re-implemented rather than called).
fn framed(buf: &mut String, value: &str) {
    buf.push_str(&value.len().to_string());
    buf.push(':');
    buf.push_str(value);
}

/// What to do when the same [`IdempotencyKey`] is presented again
/// (`IMP-CODE-RULES` §7).
///
/// There is no "just send it again" answer. The table is fail-closed: anything
/// that is not a settled outcome goes to [`IdempotencyDisposition::Reconcile`],
/// because the cost of a second live order is unbounded and the cost of one
/// reconcile round-trip is a few hundred milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdempotencyDisposition {
    /// The side effect already ran to a settled outcome. Return that outcome;
    /// do not contact the broker.
    Replay {
        /// Broker order id, when the order ever reached the broker.
        order_id: Option<OrderId>,
        /// Settled state (`FILLED` or `CANCELLED`).
        state: OrderState,
        /// How much of it filled.
        cumulative_filled: Qty,
    },
    /// An attempt exists whose broker fate is in progress or unknown. Establish
    /// broker truth first; never blind-retry.
    Reconcile,
    /// The previous attempt ended in a terminal *failure*. Retrying the same
    /// key would re-derive the same rejected order, so the runtime must bump
    /// `intent_revision` (which derives a new key) to try again.
    NewRevisionRequired,
    /// No attempt under this key. Proceed.
    Fresh,
}

impl IdempotencyDisposition {
    /// Classifies a stored record found under the same key.
    ///
    /// | stored state | disposition | why |
    /// |---|---|---|
    /// | (none) | `Fresh` | nothing ran |
    /// | `FILLED`, `CANCELLED` | `Replay` | settled outcome exists |
    /// | `REJECTED` | `NewRevisionRequired` | terminal failure, §7 "명시 새 revision" |
    /// | `INTENT`, `PREFLIGHT`, `SUBMITTED`, `ACK`, `PARTIAL`, `PENDING_CANCEL`, `UNKNOWN_RECOVERY` | `Reconcile` | in progress or unknown |
    ///
    /// `INTENT`/`PREFLIGHT` land in `Reconcile` rather than `Fresh` on purpose:
    /// a stored record proves a previous attempt existed, and this process
    /// cannot prove from local state alone that it never reached the wire.
    pub fn for_replay(existing: Option<&OrderRecord>) -> IdempotencyDisposition {
        let Some(record) = existing else {
            return IdempotencyDisposition::Fresh;
        };
        match record.state() {
            OrderState::Filled | OrderState::Cancelled => IdempotencyDisposition::Replay {
                order_id: record.order_id().cloned(),
                state: record.state(),
                cumulative_filled: record.cumulative_filled(),
            },
            OrderState::Rejected => IdempotencyDisposition::NewRevisionRequired,
            OrderState::Intent
            | OrderState::Preflight
            | OrderState::Submitted
            | OrderState::Ack
            | OrderState::Partial
            | OrderState::PendingCancel
            | OrderState::UnknownRecovery => IdempotencyDisposition::Reconcile,
        }
    }
}

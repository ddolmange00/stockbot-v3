//! One definition of fill identity, shared by every ledger that dedups fills
//! (IN-0053).
//!
//! A broker fill is identified by its [`FillId`] **and** by what it says: the
//! side, the quantity, the price, the fee, the order it belongs to and what
//! remains after it. IN-0053 ("Event Deduplication Ledger") puts it as a
//! stable identity plus a revision, and is explicit that a late revision is
//! *not* a duplicate. A ledger that keeps a bare set of ids cannot tell the
//! two apart: a broker that resends `F-1` as `qty 60 @ 110.00` after `F-1` was
//! applied as `qty 40 @ 100.00` is answered "duplicate", the contradiction is
//! discarded, and nothing asks the broker who was right
//! (`GPT-AUTO-CHECK-0005` P0, `GPT-AUTO-CHECK-0008` P1-2).
//!
//! # The rule
//!
//! | incoming vs stored | verdict | what the caller does |
//! |---|---|---|
//! | id unknown | [`FillVerdict::New`] | apply it |
//! | id known, every stated fact equal | [`FillVerdict::ExactDuplicate`] | quiet no-op |
//! | id known, any stated fact different | [`FillVerdict::Conflict`] | reconcile; move nothing |
//!
//! A conflict never moves quantity, cost or a reservation: the two statements
//! cannot both be true, so neither is adopted until broker truth is
//! re-established (`STRATEGY.md` §11 replay invariants, `plan/LIVE.md`
//! LIVE-5/LIVE-12).
//!
//! # Why this crate owns the definition
//!
//! [`FillId`], [`OrderId`] and [`Side`] are declared here, and a fill's facts
//! are made of them; the position ledger and the execution ledgers
//! (`stock_execution::order`, `stock_execution::attribution`,
//! `stock_execution::lot`) all consume this module, the execution crate
//! re-exporting it unchanged as `stock_execution::fill`. There is exactly one
//! definition of "the same fill", so no boundary can launder a contradiction
//! another boundary would catch.
//!
//! # Axes a producer does not state
//!
//! Not every producer states every axis. A broker order event carries a fee
//! but no order attribution — its ledger belongs to one order already — while
//! a position event carries the order id and the remainder but no fee. Absent
//! axes are [`None`], and the comparison rule is literal:
//!
//! * `None` vs `None` — equal, the axis was never stated by either.
//! * `Some` vs `Some` — compared by value.
//! * `None` vs `Some` (either way) — a **difference**. An axis stated once and
//!   omitted on the restatement is a changed statement, not a shortened one.
//!
//! Every row of one ledger comes from one producer, so the third case means a
//! message took a path its predecessor did not — which is exactly the kind of
//! contradiction this module refuses to file as a duplicate.

use std::collections::BTreeMap;

use stock_domain::numeric::{Money, Price, Qty};

use crate::intent::Side;
use crate::state::{FillId, OrderId};

/// Every field name [`FillVerdict::Conflict`] can report, in comparison order.
///
/// Pinned as a constant so a golden and a log line name the same six strings.
pub const FILL_FACT_FIELDS: [&str; 6] = ["side", "qty", "price", "fee", "order_id", "remaining"];

/// What a broker states about one execution.
///
/// Fields are private and the only ways in are [`FillFacts::stated`] and its
/// fee-bearing shorthand [`FillFacts::new`], so a zero quantity, a fractional
/// share, a non-positive price, a negative fee or a fractional remainder
/// cannot enter a ledger from a struct literal or a restart replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillFacts {
    side: Side,
    qty: Qty,
    price: Price,
    fee: Option<Money>,
    order_id: Option<OrderId>,
    remaining: Option<Qty>,
}

/// Why a [`FillFacts`] constructor refused.
///
/// Deliberately not a [`crate::error::PositionError`]: the ledgers that build
/// `FillFacts` report through different error types, and each maps these
/// causes onto its own vocabulary, so none gains a foreign error variant.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FillFactsError {
    /// The quantity was not a whole number of shares.
    QtyScale,
    /// The quantity was zero or negative.
    QtyNotPositive,
    /// The price was zero or negative.
    PriceNotPositive,
    /// The fee was negative.
    NegativeFee,
    /// The stated remainder was not a whole number of shares.
    RemainingScale,
    /// The stated remainder was negative.
    RemainingNegative,
}

impl FillFactsError {
    /// The refused rule, in the words a stored document is judged by.
    ///
    /// Carried into [`FillLedgerError::Facts`]'s message so a restart refusal
    /// names the invariant rather than only the row.
    pub const fn reason(self) -> &'static str {
        match self {
            FillFactsError::QtyScale | FillFactsError::QtyNotPositive => {
                "qty must be a positive whole number of shares"
            }
            FillFactsError::PriceNotPositive => "price must be greater than zero",
            FillFactsError::NegativeFee => "fee must not be negative",
            FillFactsError::RemainingScale | FillFactsError::RemainingNegative => {
                "remaining must be a non-negative whole number of shares"
            }
        }
    }
}

impl FillFacts {
    /// The one construction path.
    ///
    /// `fee`, `order_id` and `remaining` are the axes a producer may not
    /// state; see the module documentation for how [`None`] compares.
    pub fn stated(
        side: Side,
        qty: Qty,
        price: Price,
        fee: Option<Money>,
        order_id: Option<OrderId>,
        remaining: Option<Qty>,
    ) -> Result<FillFacts, FillFactsError> {
        if qty.scale() != 0 {
            return Err(FillFactsError::QtyScale);
        }
        if qty.raw() <= 0 {
            return Err(FillFactsError::QtyNotPositive);
        }
        if price.raw() <= 0 {
            return Err(FillFactsError::PriceNotPositive);
        }
        if fee.is_some_and(|fee| fee.raw() < 0) {
            return Err(FillFactsError::NegativeFee);
        }
        if remaining.is_some_and(|rest| rest.scale() != 0) {
            return Err(FillFactsError::RemainingScale);
        }
        if remaining.is_some_and(|rest| rest.raw() < 0) {
            return Err(FillFactsError::RemainingNegative);
        }
        Ok(FillFacts {
            side,
            qty,
            price,
            fee,
            order_id,
            remaining,
        })
    }

    /// A fill stated by a broker order event: the fee is known, the order is
    /// the ledger's own and the remainder is the order record's, so neither is
    /// restated here.
    pub fn new(
        side: Side,
        qty: Qty,
        price: Price,
        fee: Money,
    ) -> Result<FillFacts, FillFactsError> {
        FillFacts::stated(side, qty, price, Some(fee), None, None)
    }

    /// Side as executed.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Whole shares executed.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Execution price.
    pub const fn price(&self) -> Price {
        self.price
    }

    /// Fee charged on this execution, when the producer stated one.
    pub const fn fee(&self) -> Option<Money> {
        self.fee
    }

    /// Broker order this fill was attributed to, when the producer stated one.
    pub fn order_id(&self) -> Option<&OrderId> {
        self.order_id.as_ref()
    }

    /// Shares still working after this fill, when the producer stated it.
    pub const fn remaining(&self) -> Option<Qty> {
        self.remaining
    }

    /// Names every field on which `self` (stored) and `incoming` disagree, in
    /// [`FILL_FACT_FIELDS`] order.
    ///
    /// Comparison is literal, `(raw, scale)` included: a price restated on a
    /// different scale is a different price, not the same number rewritten
    /// ([`stock_domain::numeric::Fixed`] equality).
    fn differences(&self, incoming: &FillFacts) -> Vec<&'static str> {
        let mut differs = Vec::new();
        if self.side != incoming.side {
            differs.push(FILL_FACT_FIELDS[0]);
        }
        if self.qty != incoming.qty {
            differs.push(FILL_FACT_FIELDS[1]);
        }
        if self.price != incoming.price {
            differs.push(FILL_FACT_FIELDS[2]);
        }
        if self.fee != incoming.fee {
            differs.push(FILL_FACT_FIELDS[3]);
        }
        if self.order_id != incoming.order_id {
            differs.push(FILL_FACT_FIELDS[4]);
        }
        if self.remaining != incoming.remaining {
            differs.push(FILL_FACT_FIELDS[5]);
        }
        differs
    }
}

/// What a [`FillLedger`] says about an incoming fill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FillVerdict {
    /// This `fill_id` has never been applied.
    New,
    /// This `fill_id` was applied and says exactly the same thing. The caller
    /// keeps its existing result and moves nothing — a restart that re-reads
    /// the same broker tape must land on the same numbers.
    ExactDuplicate,
    /// This `fill_id` was applied and now says something else. Not a
    /// duplicate and not a success: the caller must establish broker truth
    /// before either statement is believed.
    ///
    /// The two statements are boxed: a verdict is returned on every fill and
    /// the overwhelmingly common ones carry nothing, so the rare
    /// contradiction pays for its own payload
    /// (`clippy::large_enum_variant`).
    Conflict {
        /// What the ledger already holds for this id.
        stored: Box<FillFacts>,
        /// What arrived.
        incoming: Box<FillFacts>,
        /// Fields that disagree, in [`FILL_FACT_FIELDS`] order; never empty.
        differs: Vec<&'static str>,
    },
}

/// Why a [`FillLedger`] refused a write or a restored document.
///
/// Neutral for the same reason [`FillFactsError`] is: each consuming crate
/// maps it onto its own error vocabulary.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FillLedgerError {
    /// A stored row carried a blank fill id.
    #[error("fill_ledger.fill_id must not be blank")]
    BlankFillId,

    /// One persisted ledger repeated a fill id, so "have I applied this fill"
    /// has two answers.
    #[error("duplicate fill id: {0}")]
    DuplicateFill(String),

    /// A stored row's facts were outside their own invariants.
    #[error("fill_ledger row is invalid: {}", .0.reason())]
    Facts(FillFactsError),

    /// The same `fill_id` was recorded twice stating different things.
    #[error("conflicting fill {fill_id}: {} differ from the fill already applied", .differs.join(", "))]
    Conflict {
        /// Fill id both statements claim.
        fill_id: String,
        /// Fields that disagree, in [`FILL_FACT_FIELDS`] order.
        differs: Vec<&'static str>,
    },

    /// `Σ qty` left the `i64` range. Refused rather than wrapped.
    #[error("arithmetic overflow in {0}")]
    Overflow(&'static str),
}

impl From<FillFactsError> for FillLedgerError {
    fn from(err: FillFactsError) -> FillLedgerError {
        FillLedgerError::Facts(err)
    }
}

/// The applied fills of one ledger, by id, with the facts each one stated.
///
/// A `BTreeMap` rather than a `Vec`: the key is unique by construction, and
/// iteration is in id order, so a serialized ledger is byte-stable across a
/// restart.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "FillLedgerWire", into = "FillLedgerWire")]
pub struct FillLedger {
    applied: BTreeMap<FillId, FillFacts>,
}

/// Untrusted on-the-wire shape of [`FillLedger`]: a list of flat rows.
///
/// A list rather than a JSON object because a duplicated key in an object is
/// resolved silently by the parser, and a ledger that silently drops a row is
/// the defect this module is about. `TryFrom` refuses the duplicate instead.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
struct FillLedgerWire(Vec<FillRowWire>);

/// One row of [`FillLedgerWire`]. Ids arrive as plain strings so that a blank
/// one is refused by this module's own error rather than by the id type's.
///
/// The three optional axes are omitted when unstated, so a ledger whose
/// producer states only the original four writes the document it always wrote.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FillRowWire {
    fill_id: String,
    side: Side,
    qty: Qty,
    price: Price,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fee: Option<Money>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remaining: Option<Qty>,
}

impl From<FillLedger> for FillLedgerWire {
    fn from(ledger: FillLedger) -> FillLedgerWire {
        FillLedgerWire(
            ledger
                .applied
                .into_iter()
                .map(|(fill_id, facts)| FillRowWire {
                    fill_id: fill_id.to_string(),
                    side: facts.side,
                    qty: facts.qty,
                    price: facts.price,
                    fee: facts.fee,
                    order_id: facts.order_id.map(|id| id.to_string()),
                    remaining: facts.remaining,
                })
                .collect(),
        )
    }
}

impl TryFrom<FillLedgerWire> for FillLedger {
    type Error = FillLedgerError;

    fn try_from(wire: FillLedgerWire) -> Result<FillLedger, FillLedgerError> {
        let mut ledger = FillLedger::new();
        for row in wire.0 {
            let fill_id = FillId::new(&row.fill_id).map_err(|_| FillLedgerError::BlankFillId)?;
            let order_id = match row.order_id {
                None => None,
                Some(id) => Some(OrderId::new(&id).map_err(|_| FillLedgerError::BlankFillId)?),
            };
            let facts = FillFacts::stated(
                row.side,
                row.qty,
                row.price,
                row.fee,
                order_id,
                row.remaining,
            )?;
            if ledger.applied.contains_key(&fill_id) {
                return Err(FillLedgerError::DuplicateFill(fill_id.to_string()));
            }
            ledger.applied.insert(fill_id, facts);
        }
        Ok(ledger)
    }
}

impl FillLedger {
    /// An empty ledger.
    pub fn new() -> FillLedger {
        FillLedger {
            applied: BTreeMap::new(),
        }
    }

    /// Judges an incoming fill against what is already applied.
    ///
    /// Pure: a [`FillVerdict::Conflict`] changes nothing here, it only tells
    /// the caller that the two statements cannot both be true.
    pub fn check(&self, fill_id: &FillId, incoming: &FillFacts) -> FillVerdict {
        let Some(stored) = self.applied.get(fill_id) else {
            return FillVerdict::New;
        };
        let differs = stored.differences(incoming);
        if differs.is_empty() {
            FillVerdict::ExactDuplicate
        } else {
            FillVerdict::Conflict {
                stored: Box::new(stored.clone()),
                incoming: Box::new(incoming.clone()),
                differs,
            }
        }
    }

    /// Records an applied fill.
    ///
    /// Re-recording the identical facts is a no-op; re-recording different
    /// facts under the same id is [`FillLedgerError::Conflict`], so the ledger
    /// cannot be overwritten by the message it just refused.
    pub fn record(&mut self, fill_id: FillId, facts: FillFacts) -> Result<(), FillLedgerError> {
        match self.check(&fill_id, &facts) {
            FillVerdict::New => {
                self.applied.insert(fill_id, facts);
                Ok(())
            }
            FillVerdict::ExactDuplicate => Ok(()),
            FillVerdict::Conflict { differs, .. } => Err(FillLedgerError::Conflict {
                fill_id: fill_id.to_string(),
                differs,
            }),
        }
    }

    /// Facts stored for a fill id, if it was applied.
    pub fn get(&self, fill_id: &FillId) -> Option<&FillFacts> {
        self.applied.get(fill_id)
    }

    /// Whether this fill id was applied.
    pub fn contains(&self, fill_id: &FillId) -> bool {
        self.applied.contains_key(fill_id)
    }

    /// How many distinct fills were applied.
    pub fn len(&self) -> usize {
        self.applied.len()
    }

    /// Whether no fill was applied.
    pub fn is_empty(&self) -> bool {
        self.applied.is_empty()
    }

    /// Applied fill ids, in id order.
    pub fn ids(&self) -> impl Iterator<Item = &FillId> {
        self.applied.keys()
    }

    /// `Σ qty` over every applied fill, in whole shares.
    ///
    /// The number an order ledger checks its own `cumulative_filled` against.
    pub fn total_qty_raw(&self) -> Result<i64, FillLedgerError> {
        let mut total: i64 = 0;
        for facts in self.applied.values() {
            total = total
                .checked_add(facts.qty.raw())
                .ok_or(FillLedgerError::Overflow("fill_ledger.total_qty"))?;
        }
        Ok(total)
    }
}

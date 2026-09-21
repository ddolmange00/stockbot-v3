//! One definition of fill identity, shared by both ledgers (IN-0053).
//!
//! A broker fill is identified by its `fill_id` **and** by what it says: the
//! side, the quantity, the price and the fee. IN-0053 ("Event Deduplication
//! Ledger") puts it as a stable identity plus a revision, and is explicit that
//! a late revision is *not* a duplicate. Before this module the two ledgers
//! that dedup fills — [`crate::order::OrderRecord`] and
//! [`crate::attribution::FillAllocator`] — each kept a bare set of ids, so a
//! broker that resent `F-1` as `qty 60 @ 110.00` after `F-1` had been applied
//! as `qty 40 @ 100.00` was answered `DUPLICATE_FILL_IGNORED`: the
//! contradiction was discarded and nothing asked the broker who was right
//! (`GPT-AUTO-CHECK-0005` P0, `plan/S8.md` D③ residual).
//!
//! # The rule
//!
//! | incoming vs stored | verdict | what the caller does |
//! |---|---|---|
//! | id unknown | [`FillVerdict::New`] | apply it |
//! | id known, every fact equal | [`FillVerdict::ExactDuplicate`] | quiet no-op |
//! | id known, any fact different | [`FillVerdict::Conflict`] | reconcile; move nothing |
//!
//! A conflict never moves quantity, cost or a reservation: the two statements
//! cannot both be true, so neither is adopted until broker truth is
//! re-established (`STRATEGY.md` §11 replay invariants, `plan/LIVE.md`
//! LIVE-5/LIVE-12).
//!
//! # Why the facts carry a side
//!
//! An order's side is fixed by its intent, so
//! [`crate::order::OrderEvent::Fill`] cannot carry a different one — but the
//! *stored* ledger can, if a persisted record was tampered with or written by
//! another writer, and [`crate::attribution::BrokerFill`] carries the side the
//! broker stated. Keeping the side inside [`FillFacts`] is what lets both
//! ledgers ask the identical question; two definitions of "duplicate" is the
//! defect this module exists to remove.
//!
//! [`BrokerFill::from_fill_event`](crate::attribution::BrokerFill::from_fill_event) is the path that makes the
//! two see the same facts: it copies `fill_id`/`qty`/`price`/`fee` out of the
//! order event and adds the order's side, so the `FillFacts` the attribution
//! ledger compares are field-for-field the ones the order ledger compared.

use std::collections::BTreeMap;

use stock_domain::numeric::{Money, Price, Qty};
use stock_position::{FillId, Side};

use crate::error::ExecutionError;

/// Every field name [`FillVerdict::Conflict`] can report, in comparison order.
///
/// Pinned as a constant so a golden and a log line name the same four strings.
pub const FILL_FACT_FIELDS: [&str; 4] = ["side", "qty", "price", "fee"];

/// What a broker states about one execution.
///
/// Fields are private and the only way in is [`FillFacts::new`], so a zero
/// quantity, a fractional share, a non-positive price or a negative fee cannot
/// enter a ledger from a struct literal or a restart replay.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FillFacts {
    side: Side,
    qty: Qty,
    price: Price,
    fee: Money,
}

/// Why [`FillFacts::new`] refused.
///
/// Deliberately not an [`ExecutionError`]: the two ledgers that build
/// `FillFacts` report through different error types, and each maps these four
/// causes onto its own vocabulary, so neither gains a foreign error variant.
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
}

impl From<FillFactsError> for ExecutionError {
    fn from(err: FillFactsError) -> ExecutionError {
        match err {
            FillFactsError::QtyScale => ExecutionError::ScaleMismatch("fill.qty"),
            FillFactsError::QtyNotPositive => {
                ExecutionError::invalid_field("fill.qty", "must be greater than zero")
            }
            FillFactsError::PriceNotPositive => {
                ExecutionError::invalid_field("fill.price", "must be greater than zero")
            }
            FillFactsError::NegativeFee => {
                ExecutionError::invalid_field("fill.fee", "must not be negative")
            }
        }
    }
}

impl FillFacts {
    /// The one construction path.
    pub fn new(
        side: Side,
        qty: Qty,
        price: Price,
        fee: Money,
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
        if fee.raw() < 0 {
            return Err(FillFactsError::NegativeFee);
        }
        Ok(FillFacts {
            side,
            qty,
            price,
            fee,
        })
    }

    /// Side as executed.
    pub const fn side(self) -> Side {
        self.side
    }

    /// Whole shares executed.
    pub const fn qty(self) -> Qty {
        self.qty
    }

    /// Execution price.
    pub const fn price(self) -> Price {
        self.price
    }

    /// Fee charged on this execution.
    pub const fn fee(self) -> Money {
        self.fee
    }

    /// Names every field on which `self` (stored) and `incoming` disagree, in
    /// [`FILL_FACT_FIELDS`] order.
    ///
    /// Comparison is literal, `(raw, scale)` included: a price restated on a
    /// different scale is a different price, not the same number rewritten
    /// ([`stock_domain::numeric::Fixed`] equality).
    fn differences(self, incoming: FillFacts) -> Vec<&'static str> {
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
    Conflict {
        /// What the ledger already holds for this id.
        stored: FillFacts,
        /// What arrived.
        incoming: FillFacts,
        /// Fields that disagree, in [`FILL_FACT_FIELDS`] order; never empty.
        differs: Vec<&'static str>,
    },
}

/// The applied fills of one order, by id, with the facts each one stated.
///
/// Replaces the bare `Vec<FillId>` both ledgers used to carry. A `BTreeMap`
/// rather than a `Vec`: the key is unique by construction, and iteration is in
/// id order, so a serialized ledger is byte-stable across a restart.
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

/// One row of [`FillLedgerWire`]. Ids arrive as plain strings because
/// [`FillId`] is serialize-only; they are rebuilt through its constructor.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FillRowWire {
    fill_id: String,
    side: Side,
    qty: Qty,
    price: Price,
    fee: Money,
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
                })
                .collect(),
        )
    }
}

impl TryFrom<FillLedgerWire> for FillLedger {
    type Error = ExecutionError;

    fn try_from(wire: FillLedgerWire) -> Result<FillLedger, ExecutionError> {
        let mut ledger = FillLedger::new();
        for row in wire.0 {
            let fill_id = FillId::new(&row.fill_id).map_err(|_| {
                ExecutionError::invalid_field("fill_ledger.fill_id", "must not be blank")
            })?;
            let facts = FillFacts::new(row.side, row.qty, row.price, row.fee)?;
            if ledger.applied.contains_key(&fill_id) {
                return Err(ExecutionError::DuplicateFill(fill_id.to_string()));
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
    pub fn check(&self, fill_id: &FillId, incoming: FillFacts) -> FillVerdict {
        let Some(stored) = self.applied.get(fill_id) else {
            return FillVerdict::New;
        };
        let differs = stored.differences(incoming);
        if differs.is_empty() {
            FillVerdict::ExactDuplicate
        } else {
            FillVerdict::Conflict {
                stored: *stored,
                incoming,
                differs,
            }
        }
    }

    /// Records an applied fill.
    ///
    /// Re-recording the identical facts is a no-op; re-recording different
    /// facts under the same id is [`ExecutionError::FillConflict`], so the
    /// ledger cannot be overwritten by the message it just refused.
    pub fn record(&mut self, fill_id: FillId, facts: FillFacts) -> Result<(), ExecutionError> {
        match self.check(&fill_id, facts) {
            FillVerdict::New => {
                self.applied.insert(fill_id, facts);
                Ok(())
            }
            FillVerdict::ExactDuplicate => Ok(()),
            FillVerdict::Conflict { differs, .. } => Err(ExecutionError::FillConflict {
                fill_id: fill_id.to_string(),
                differs,
            }),
        }
    }

    /// Facts stored for a fill id, if it was applied.
    pub fn get(&self, fill_id: &FillId) -> Option<FillFacts> {
        self.applied.get(fill_id).copied()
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
    pub fn total_qty_raw(&self) -> Result<i64, ExecutionError> {
        let mut total: i64 = 0;
        for facts in self.applied.values() {
            total = total
                .checked_add(facts.qty.raw())
                .ok_or(ExecutionError::Overflow("fill_ledger.total_qty"))?;
        }
        Ok(total)
    }
}

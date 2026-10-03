//! Layer 1 — the raw corporate event, as a resolver input, and the clock that
//! decides when it may be read.
//!
//! A [`RawAction`] is one committed `corporate_actions.v1` `RAW_EVENT` row
//! (`stock_domain::canonical`), typed. Two instants of the row are kept apart on
//! purpose (IN-0027 *effective ≠ knowable*):
//!
//! * **effective** — `ex_date`: the first session that trades on the new basis;
//! * **knowable** — [`Knowable`]: when the source made it public
//!   (`available_at_ns` or the next session after `available_date`), plus our own
//!   receipt `ingested_at_ns` for [`ReplayMode::Delivery`].
//!
//! A replay at `decision_at` reads an action only once it is knowable; its
//! ex-date being earlier does not make it known earlier.

use serde::{Deserialize, Serialize};
use stock_domain::canonical::{
    AvailabilityPolicy, CorporateActionKind, CorporateActionRecordKind, CorporateActionRow,
};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;

use crate::adjust::ratio::Ratio;
use crate::error::KernelError;

/// When a source made a row public.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Knowable {
    /// An exact instant (UTC ns).
    At(i64),
    /// A date only: usable from the first session after this market date
    /// (`AvailabilityPolicy::NEXT_SESSION`).
    NextSessionAfter(i32),
}

impl Knowable {
    /// A sort key that orders the two forms on one axis (a date-only row sorts
    /// at the start of its day; only *ordering* uses this, never a PIT check).
    pub fn order_key(self) -> i64 {
        const DAY_NS: i64 = 86_400_000_000_000;
        match self {
            Knowable::At(ns) => ns,
            Knowable::NextSessionAfter(day) => i64::from(day).saturating_mul(DAY_NS),
        }
    }
}

/// The two replay clocks of `STRATEGY.md` §3-6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReplayMode {
    /// `IDEAL_PIT_REPLAY` — a row counts from the source's own public instant.
    IdealPit,
    /// `DELIVERY_REPLAY` — a row counts from when we actually received it too.
    Delivery,
}

/// The instant a view is taken at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AsOf {
    /// Decision instant, UTC ns.
    pub at_ns: i64,
    /// The market date of `at_ns` (the session date the decision belongs to).
    /// A `NEXT_SESSION` row of date `d` is readable when `market_date > d`.
    pub market_date: i32,
    /// Which clock.
    pub mode: ReplayMode,
}

impl AsOf {
    /// Everything the ledger holds, regardless of when it became known — used
    /// only to *undo* an adjustment a provider already baked into stored
    /// prices, never to apply one (see `view`).
    pub const LEDGER: AsOf = AsOf {
        at_ns: i64::MAX,
        market_date: i32::MAX,
        mode: ReplayMode::IdealPit,
    };

    /// Whether a row with this availability and receipt is readable now.
    pub fn knows(&self, knowable: Knowable, ingested_at_ns: i64) -> bool {
        let public = match knowable {
            Knowable::At(ns) => ns <= self.at_ns,
            Knowable::NextSessionAfter(day) => self.market_date > day,
        };
        match self.mode {
            ReplayMode::IdealPit => public,
            ReplayMode::Delivery => public && ingested_at_ns <= self.at_ns,
        }
    }
}

/// A cash amount in exact ticks.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cash {
    /// Value in units of `10^-scale`.
    pub raw: i64,
    /// Decimal places.
    pub scale: u8,
    /// ISO-4217 code.
    pub currency: String,
}

/// One layer-1 row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawAction {
    /// Immutable row id.
    pub action_row_id: String,
    /// The source's logical action id.
    pub action_id: String,
    /// Canonical instrument id (`KR-…` / `US-…`).
    pub instrument_id: String,
    /// Canonical kind.
    pub kind: CorporateActionKind,
    /// First session on the new basis, if the source stated it.
    pub ex_date: Option<i32>,
    /// Record date, if stated.
    pub record_date: Option<i32>,
    /// The kind's ratio (meaning fixed per kind in `CorporateActionKind`).
    pub ratio: Option<Ratio>,
    /// Cash term (a rights issue price, a dividend amount).
    pub cash: Option<Cash>,
    /// When the source made it public.
    pub knowable: Knowable,
    /// Our receipt.
    pub ingested_at_ns: i64,
    /// Provider id.
    pub source_id: String,
    /// Upstream revision token.
    pub source_revision: String,
    /// Row revision.
    pub revision: u32,
    /// Row this one corrects.
    pub supersedes: Option<String>,
    /// Row quality.
    pub quality: Quality,
}

impl RawAction {
    /// The typed layer-1 view of a committed row; `None` for a layer-2
    /// `ADJUSTMENT_FACTOR` row (factors are this module's output, not its input).
    ///
    /// The row has already passed `validate_corporate_action_row` when it came
    /// out of `visit_corporate_action_rows`; the checks here only refuse what
    /// that validation would also refuse.
    pub fn from_row(row: &CorporateActionRow<'_>) -> Result<Option<RawAction>, KernelError> {
        let record_kind = CorporateActionRecordKind::from_code(row.record_kind)?;
        if record_kind != CorporateActionRecordKind::RawEvent {
            return Ok(None);
        }
        let kind = CorporateActionKind::from_code(row.action_kind)?;
        let quality = Quality::from_code(row.quality)?;
        let policy = AvailabilityPolicy::from_code(row.availability_policy)?;
        let knowable = match (row.available_at_ns, row.available_date, policy) {
            (Some(ns), _, AvailabilityPolicy::Exact) => Knowable::At(ns),
            (None, Some(day), AvailabilityPolicy::NextSession) => Knowable::NextSessionAfter(day),
            _ => {
                return Err(KernelError::InvalidParameter {
                    name: "availability",
                    reason: format!(
                        "{}: availability_policy {} does not match its columns",
                        row.action_row_id, row.availability_policy
                    ),
                });
            }
        };
        let ratio = match (row.ratio_num, row.ratio_den) {
            (Some(num), Some(den)) => Some(Ratio::new(i128::from(num), i128::from(den))?),
            _ => None,
        };
        let cash = match (row.cash_amount_raw, row.cash_amount_scale, row.currency) {
            (Some(raw), Some(scale), Some(currency)) => Some(Cash {
                raw,
                scale,
                currency: currency.to_string(),
            }),
            _ => None,
        };
        Ok(Some(RawAction {
            action_row_id: row.action_row_id.to_string(),
            action_id: row.action_id.to_string(),
            instrument_id: row.instrument_id.to_string(),
            kind,
            ex_date: row.ex_date,
            record_date: row.record_date,
            ratio,
            cash,
            knowable,
            ingested_at_ns: row.ingested_at_ns,
            source_id: row.source_id.to_string(),
            source_revision: row.source_revision.to_string(),
            revision: row.revision,
            supersedes: row.supersedes.map(str::to_string),
            quality,
        }))
    }

    /// The market of the instrument (`KR-…` / `US-…`).
    pub fn market(&self) -> Result<MarketId, KernelError> {
        let code = self
            .instrument_id
            .split_once('-')
            .map(|(market, _)| market)
            .unwrap_or_default();
        Ok(MarketId::from_code(code)?)
    }

    /// The date the row is placed by: the ex-date, else the record date.
    pub fn anchor(&self) -> Option<i32> {
        self.ex_date.or(self.record_date)
    }
}

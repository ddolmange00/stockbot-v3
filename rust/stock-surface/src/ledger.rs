//! The Human Decision Ledger (`STRATEGY.md` §14, `plan/MEA.md` MEA-13).
//!
//! `STRATEGY.md` §14: *"봇 포지션을 사람이 바꾸면 Brain 판단으로 위장하지 않고
//! `BRAIN=HOLD, HUMAN=SELL` 처럼 둘 다 남겨 `HUMAN_BRAIN_DIVERGENCE` 를
//! 만든다."* Both sides of that sentence are fields on
//! [`HumanDecisionEvent`], and the third —
//! [`HumanDecisionEvent::divergence`] — is **derived from them** by
//! [`divergence`], never taken from the writer. A row that states a flag
//! contradicting its own two actions is
//! [`SurfaceError::DivergenceMismatch`], because a believed flag is a flag
//! that can be set to zero to make an override disappear from the cohort.
//!
//! # Shape
//!
//! [`HumanDecisionRow`] is the `human_decision_events` table in
//! `stock-domain/migrations/human.sql`, column for column, and is the only
//! shape [`HumanDecisionEvent`] serialises to or from — quantities and prices
//! as the `*_raw` / `*_scale` integer pairs the table stores, never a float.
//!
//! # Decision quality, not outcome quality
//!
//! MEA-13 splits the two, and this type is the decision half: what the human
//! did, what the brain wanted, and the context snapshot as of that moment.
//! There is deliberately no realised P&L, no "was it right" verdict and no
//! outcome label here — those are measured later against this row, and
//! carrying them alongside would let a rewritten outcome edit what was
//! recorded as the decision.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Fixed, Price, Qty};

use crate::error::{SurfaceError, non_blank, positive_ns};

surface_id!(
    /// Identity of one ledger row.
    EventId,
    "human_decision_event.event_id"
);
surface_id!(
    /// Account the decision touched.
    AccountId,
    "human_decision_event.account_id"
);

code_enum! {
    /// What the human did.
    ///
    /// Exactly the five codes the `human_decision_events.human_action` CHECK
    /// constraint accepts (`stock-domain/migrations/human.sql`).
    pub enum HumanAction {
        /// Opened or added to a position by buying.
        Buy => "BUY",
        /// Sold out of a position.
        Sell => "SELL",
        /// Added to an existing position.
        Add => "ADD",
        /// Trimmed an existing position.
        Reduce => "REDUCE",
        /// Overrode the brain in a way the four above do not describe.
        Override => "OVERRIDE",
    }
}

code_enum! {
    /// What the brain wanted at the same moment.
    ///
    /// The column is free text in SQL; this is the closed vocabulary the
    /// runtime writes into it, and it must be closed for
    /// [`divergence`] to be derivable at all. [`BrainIntent::Hold`] is the
    /// `BRAIN=HOLD` of `STRATEGY.md` §14.
    pub enum BrainIntent {
        /// Change nothing.
        Hold => "HOLD",
        /// Buy.
        Buy => "BUY",
        /// Sell.
        Sell => "SELL",
        /// Add to the position.
        Add => "ADD",
        /// Trim the position.
        Reduce => "REDUCE",
    }
}

code_enum! {
    /// Which way an action moves exposure.
    pub enum RiskDirection {
        /// More exposure.
        Increase => "INCREASE",
        /// Less exposure.
        Decrease => "DECREASE",
        /// None either way.
        Flat => "FLAT",
    }
}

impl HumanAction {
    /// Which way this action moved exposure.
    ///
    /// `OVERRIDE` has no direction on purpose: it is the code for "the human
    /// went around the brain in some other way", so there is nothing to
    /// compare and [`divergence`] treats it as divergent rather than guessing.
    pub const fn direction(self) -> Option<RiskDirection> {
        match self {
            HumanAction::Buy | HumanAction::Add => Some(RiskDirection::Increase),
            HumanAction::Sell | HumanAction::Reduce => Some(RiskDirection::Decrease),
            HumanAction::Override => None,
        }
    }
}

impl BrainIntent {
    /// Which way this intent would have moved exposure.
    pub const fn direction(self) -> RiskDirection {
        match self {
            BrainIntent::Buy | BrainIntent::Add => RiskDirection::Increase,
            BrainIntent::Sell | BrainIntent::Reduce => RiskDirection::Decrease,
            BrainIntent::Hold => RiskDirection::Flat,
        }
    }
}

/// Whether human and brain disagreed (`STRATEGY.md` §14
/// `HUMAN_BRAIN_DIVERGENCE`).
///
/// Disagreement is about *direction*: a human `BUY` against a brain `ADD` is
/// the same side of the book and is not a divergence, while `BRAIN=HOLD,
/// HUMAN=SELL` is. [`HumanAction::Override`] has no direction, and an
/// override is by definition the human going around the brain, so it is
/// always divergent.
pub const fn divergence(human_action: HumanAction, brain_intent: BrainIntent) -> bool {
    match human_action.direction() {
        None => true,
        Some(direction) => !matches!(
            (direction, brain_intent.direction()),
            (RiskDirection::Increase, RiskDirection::Increase)
                | (RiskDirection::Decrease, RiskDirection::Decrease)
                | (RiskDirection::Flat, RiskDirection::Flat)
        ),
    }
}

/// One `human_decision_events` row, column for column.
///
/// This is the wire and storage shape. Execution code uses
/// [`HumanDecisionEvent`], which is this row after every column has been
/// validated and the derived `divergence` checked against it
/// (`IMP-CODE-RULES` §1).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanDecisionRow {
    /// `event_id`.
    pub event_id: String,
    /// `account_id`.
    pub account_id: String,
    /// `instrument_id`.
    pub instrument_id: String,
    /// `human_action`.
    pub human_action: HumanAction,
    /// `brain_intent`.
    pub brain_intent: BrainIntent,
    /// `divergence`, stored as 0/1 exactly as the CHECK constraint requires.
    pub divergence: u8,
    /// `qty_raw`.
    pub qty_raw: Option<i64>,
    /// `qty_scale`.
    pub qty_scale: Option<i64>,
    /// `price_raw`.
    pub price_raw: Option<i64>,
    /// `price_scale`.
    pub price_scale: Option<i64>,
    /// `scenario_id`.
    pub scenario_id: Option<String>,
    /// `scenario_revision`.
    pub scenario_revision: Option<i64>,
    /// `brain_context_json` — candidate/scenario/position/market snapshot.
    pub brain_context_json: String,
    /// `note`.
    pub note: Option<String>,
    /// `occurred_at_ns`.
    pub occurred_at_ns: i64,
    /// `ingested_at_ns`.
    pub ingested_at_ns: i64,
}

/// A human decision recorded beside what the brain wanted (`STRATEGY.md` §14).
///
/// Fields are private and both serde directions go through
/// [`HumanDecisionEvent::from_row`], so no path — call site, socket or stored
/// row — can produce an event whose `divergence` was chosen rather than
/// derived.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "HumanDecisionRow", try_from = "HumanDecisionRow")]
pub struct HumanDecisionEvent {
    event_id: EventId,
    account_id: AccountId,
    instrument_id: InstrumentId,
    human_action: HumanAction,
    brain_intent: BrainIntent,
    divergence: bool,
    qty: Option<Qty>,
    price: Option<Price>,
    scenario_id: Option<String>,
    scenario_revision: Option<u32>,
    brain_context_json: String,
    note: Option<String>,
    occurred_at_ns: i64,
    ingested_at_ns: i64,
}

impl TryFrom<HumanDecisionRow> for HumanDecisionEvent {
    type Error = SurfaceError;

    fn try_from(row: HumanDecisionRow) -> Result<HumanDecisionEvent, SurfaceError> {
        HumanDecisionEvent::from_row(row)
    }
}

impl From<HumanDecisionEvent> for HumanDecisionRow {
    fn from(event: HumanDecisionEvent) -> HumanDecisionRow {
        HumanDecisionRow {
            event_id: event.event_id.to_string(),
            account_id: event.account_id.to_string(),
            instrument_id: event.instrument_id.to_string(),
            human_action: event.human_action,
            brain_intent: event.brain_intent,
            divergence: u8::from(event.divergence),
            qty_raw: event.qty.map(Fixed::raw),
            qty_scale: event.qty.map(|qty| i64::from(qty.scale())),
            price_raw: event.price.map(Fixed::raw),
            price_scale: event.price.map(|price| i64::from(price.scale())),
            scenario_id: event.scenario_id,
            scenario_revision: event.scenario_revision.map(i64::from),
            brain_context_json: event.brain_context_json,
            note: event.note,
            occurred_at_ns: event.occurred_at_ns,
            ingested_at_ns: event.ingested_at_ns,
        }
    }
}

/// Rebuilds a `Fixed` from the `*_raw` / `*_scale` column pair.
///
/// Half a pair is malformed, not "absent": a quantity whose scale was written
/// without its raw value would be read as a quantity of nothing.
fn fixed_pair(
    field: &str,
    raw: Option<i64>,
    scale: Option<i64>,
) -> Result<Option<Fixed>, SurfaceError> {
    match (raw, scale) {
        (None, None) => Ok(None),
        (Some(raw), Some(scale)) => {
            let scale = u8::try_from(scale).map_err(|_| {
                SurfaceError::invalid_field(&format!("{field}_scale"), "must be within 0..=18")
            })?;
            if raw <= 0 {
                return Err(SurfaceError::invalid_field(
                    &format!("{field}_raw"),
                    "must be greater than zero",
                ));
            }
            Ok(Some(Fixed::new(raw, scale)?))
        }
        (Some(_), None) => Err(SurfaceError::MissingField(format!(
            "human_decision_event.{field}_scale"
        ))),
        (None, Some(_)) => Err(SurfaceError::MissingField(format!(
            "human_decision_event.{field}_raw"
        ))),
    }
}

impl HumanDecisionEvent {
    /// Validates one stored/wire row into an event.
    ///
    /// # Errors
    ///
    /// * [`SurfaceError::DivergenceMismatch`] — the row's flag is not what
    ///   [`divergence`] derives from its own two actions.
    /// * [`SurfaceError::InvalidField`] — a blank id or context, a
    ///   non-positive timestamp or quantity, a `divergence` outside `0/1`, a
    ///   revision outside `u32`, or an `ingested_at_ns` before
    ///   `occurred_at_ns` (a row cannot reach the ledger before it happened).
    /// * [`SurfaceError::MissingField`] — half a `raw`/`scale` pair, or a
    ///   scenario revision without its id.
    pub fn from_row(row: HumanDecisionRow) -> Result<HumanDecisionEvent, SurfaceError> {
        let derived = divergence(row.human_action, row.brain_intent);
        let stated = match row.divergence {
            0 => false,
            1 => true,
            _ => {
                return Err(SurfaceError::invalid_field(
                    "human_decision_event.divergence",
                    "must be 0 or 1",
                ));
            }
        };
        if stated != derived {
            return Err(SurfaceError::DivergenceMismatch { stated, derived });
        }

        let occurred_at_ns =
            positive_ns("human_decision_event.occurred_at_ns", row.occurred_at_ns)?;
        let ingested_at_ns =
            positive_ns("human_decision_event.ingested_at_ns", row.ingested_at_ns)?;
        if ingested_at_ns < occurred_at_ns {
            return Err(SurfaceError::invalid_field(
                "human_decision_event.ingested_at_ns",
                "must not be before occurred_at_ns",
            ));
        }

        let scenario_revision = match (&row.scenario_id, row.scenario_revision) {
            (None, None) => None,
            (Some(_), None) => None,
            (None, Some(_)) => {
                return Err(SurfaceError::MissingField(
                    "human_decision_event.scenario_id".to_string(),
                ));
            }
            (Some(_), Some(revision)) => Some(u32::try_from(revision).map_err(|_| {
                SurfaceError::invalid_field(
                    "human_decision_event.scenario_revision",
                    "must fit in u32",
                )
            })?),
        };
        let scenario_id = row
            .scenario_id
            .map(|id| non_blank("human_decision_event.scenario_id", id))
            .transpose()?;

        Ok(HumanDecisionEvent {
            event_id: EventId::new(row.event_id)?,
            account_id: AccountId::new(row.account_id)?,
            instrument_id: InstrumentId::new(row.instrument_id)?,
            human_action: row.human_action,
            brain_intent: row.brain_intent,
            divergence: derived,
            qty: fixed_pair("human_decision_event.qty", row.qty_raw, row.qty_scale)?,
            price: fixed_pair("human_decision_event.price", row.price_raw, row.price_scale)?,
            scenario_id,
            scenario_revision,
            brain_context_json: non_blank(
                "human_decision_event.brain_context_json",
                row.brain_context_json,
            )?,
            note: row
                .note
                .map(|note| non_blank("human_decision_event.note", note))
                .transpose()?,
            occurred_at_ns,
            ingested_at_ns,
        })
    }

    /// The row this event stores as.
    pub fn to_row(&self) -> HumanDecisionRow {
        HumanDecisionRow::from(self.clone())
    }

    /// Row identity.
    pub const fn event_id(&self) -> &EventId {
        &self.event_id
    }

    /// Account touched.
    pub const fn account_id(&self) -> &AccountId {
        &self.account_id
    }

    /// Instrument touched.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// What the human did.
    pub const fn human_action(&self) -> HumanAction {
        self.human_action
    }

    /// What the brain wanted at the same moment.
    pub const fn brain_intent(&self) -> BrainIntent {
        self.brain_intent
    }

    /// Whether the two disagreed — derived, not stated.
    pub const fn divergence(&self) -> bool {
        self.divergence
    }

    /// Quantity, when the decision named one.
    pub const fn qty(&self) -> Option<Qty> {
        self.qty
    }

    /// Price, when the decision named one.
    pub const fn price(&self) -> Option<Price> {
        self.price
    }

    /// Scenario the decision belonged to.
    pub fn scenario_id(&self) -> Option<&str> {
        self.scenario_id.as_deref()
    }

    /// Immutable revision of that scenario.
    pub const fn scenario_revision(&self) -> Option<u32> {
        self.scenario_revision
    }

    /// The brain's context snapshot as of the decision.
    pub fn brain_context_json(&self) -> &str {
        &self.brain_context_json
    }

    /// Operator note.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// When the human acted.
    pub const fn occurred_at_ns(&self) -> i64 {
        self.occurred_at_ns
    }

    /// When the system learned about it.
    pub const fn ingested_at_ns(&self) -> i64 {
        self.ingested_at_ns
    }
}

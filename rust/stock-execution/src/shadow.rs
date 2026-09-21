//! Shadow result schema and old-vs-new divergence (`IMP-80-SHADOW.md` §12–§13,
//! ladder 80).
//!
//! Two facts live here, and nothing else:
//!
//! 1. [`ShadowTradeResult`] — what one simulated order *became*, in the twelve
//!    fields `IMP-80` §13 names. It is derived from a
//!    [`FillOutcome`] by
//!    [`ShadowTradeResult::from_outcome`] with integer arithmetic only, and it
//!    answers [`ShadowTradeResult::promotion_eligible`] with `false` on the
//!    [`Arm::Ideal`] arm, because "ideal P&L을 live promotion 기준으로 사용" is
//!    the first entry on the `IMP-80` 금지 list and a doc comment is not a gate.
//! 2. [`ShadowDivergence`] — whether the legacy Python engine and the Rust
//!    engine reached the same decision on the same input tape, on the four axes
//!    `IMP-80` §12 lists, and [`DivergenceLedger`], which holds the one
//!    acceptance `plan/S8.md` §G states: *divergence 0 또는 사유 설명 100%*,
//!    i.e. [`DivergenceLedger::unexplained`] is empty — [`shadow_acceptance`]
//!    is that sentence as a call. The ledger survives a restart as a
//!    [`DivergenceLedgerRecord`] and comes back through
//!    [`DivergenceLedger::restore`], which replays `record` and `explain`
//!    rather than deserializing the books, so a stored acceptance was checked
//!    by the same code that checked the live one.
//!
//! Everything is pure: no clock, no filesystem, no network, no `f64` anywhere
//! near money (`IMP-CODE-RULES.md` §3, §4, §12). Every instant read below is a
//! datum on the tape or on a fill.
//!
//! # What is deliberately not here
//!
//! A reason is never *inferred*. [`classify_divergence`] reports the axes that
//! differ and stops; only [`DivergenceLedger::explain`] — a caller who typed
//! the reason and a note — attaches one of the four `IMP-80` §12 codes. A
//! divergence nobody explained stays in [`DivergenceLedger::unexplained`],
//! which is exactly what makes the acceptance falsifiable.
//!
//! Calibration (`IMP-80` §8) and the would-submit payload (§10) are other
//! modules' business; neither is read here.

use std::collections::BTreeMap;

use stock_domain::error::DomainError;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_position::Side;
use thiserror::Error;

use crate::fill_model::{
    Arm, FillIntent, FillModelError, FillOutcome, MarketPath, MarketPoint, PrecisionTier,
    require_positive_price,
};

// ───────────────────────────────────────────────────────────── vocabulary

/// Declares a contract enum with a stable `code()`, `Display`, `ALL` in
/// declaration order, and a `from_code` parser for the wire.
///
/// `crate::fill_model` keeps its own copy of a similar macro and states why:
/// this is another copy of the *macro*, not of any enum. The addition here is
/// `from_code`, which the wire shapes below need and which the fill-model enums
/// do not have.
macro_rules! shadow_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $code:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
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

            /// Stable contract string shared by logs, goldens and reports.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }

            /// The variant `code` names.
            ///
            /// # Errors
            ///
            /// [`ShadowError::InvalidField`] when no variant carries that code.
            pub fn from_code(field: &str, code: &str) -> Result<$name, ShadowError> {
                for candidate in $name::ALL {
                    if candidate.code() == code {
                        return Ok(candidate);
                    }
                }
                Err(ShadowError::invalid_field(
                    field,
                    format!("unknown {} code {code:?}", stringify!($name)),
                ))
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.code())
            }
        }
    };
}

shadow_enum! {
    /// Which engine produced a [`DecisionSide`].
    ///
    /// It is on the side, not implied by an argument position, so that
    /// comparing two Rust runs — and reporting the result as parity — cannot
    /// happen by transposing two variables (`IMP-CODE-RULES.md` §11
    /// duplicate/race case).
    pub enum Engine {
        /// The `stockbot/` Python runner being replaced.
        Legacy => "LEGACY_PYTHON",
        /// The Rust runtime replacing it.
        Rust => "RUST",
    }
}

shadow_enum! {
    /// One axis `IMP-80` §12 compares the two engines on.
    ///
    /// Reported in this declaration order, always, so two runs of the same
    /// comparison produce the same document.
    pub enum DivergenceAxis {
        /// The decision hash differs: the two engines decided differently.
        DecisionHash => "DECISION_HASH",
        /// The intent hash differs: same decision, different order.
        IntentHash => "INTENT_HASH",
        /// The `why_not` code sequence differs (`STRATEGY.md` §11 no-trade
        /// counterfactual). Order is part of the fact: a reordering is a
        /// divergence to be explained, not a match.
        WhyNot => "WHY_NOT",
        /// The position pin differs on at least one of its eight axes
        /// ([`PositionPin::differences`]).
        PackagePin => "PACKAGE_PIN",
    }
}

shadow_enum! {
    /// Why a divergence is acceptable — the four codes `IMP-80` §12 allows.
    ///
    /// Never inferred. A caller registers one through
    /// [`DivergenceLedger::explain`] with a note, or the divergence stays
    /// unexplained.
    pub enum DivergenceReason {
        /// The two engines read the same fact through different adapters and
        /// the difference is the adapter's, not the strategy's.
        ExpectedAdapterDiff => "EXPECTED_ADAPTER_DIFF",
        /// The legacy engine is wrong and the Rust engine reproduces the spec.
        KnownLegacyBug => "KNOWN_LEGACY_BUG",
        /// The Rust engine is wrong. Recorded, not silenced.
        RustBug => "RUST_BUG",
        /// The two engines are each consistent with a different reading of the
        /// spec; the spec has to decide before either is called correct.
        SpecConflict => "SPEC_CONFLICT",
    }
}

// ───────────────────────────────────────────────────────────── errors

/// Every way this module refuses.
///
/// There is no variant that means "carried on with a default": a shadow result
/// that cannot be derived exactly is not produced at all, and a divergence
/// whose reason nobody registered is not given one (`IMP-CODE-RULES.md` §10).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ShadowError {
    /// A field failed its own validation.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// Two fixed-point values that must share a scale did not.
    #[error("scale mismatch: {0}")]
    MixedScale(&'static str),

    /// Integer arithmetic left range. Refused rather than wrapped.
    #[error("arithmetic overflow in {0}")]
    Overflow(&'static str),

    /// A quantity, price or money invariant of `IMP-80` §13 was broken.
    #[error("shadow result invariant violated: {0}")]
    Conservation(&'static str),

    /// The two sides were produced from different input tapes, so there is
    /// nothing to compare (`IMP-80` §12 "same input tape").
    #[error("sides describe different input tapes: legacy {legacy:?}, rust {rust:?}")]
    TapeMismatch {
        /// Tape the legacy side names.
        legacy: String,
        /// Tape the Rust side names.
        rust: String,
    },

    /// The two sides describe different decisions on the same tape.
    #[error("sides describe different decisions: legacy {legacy:?}, rust {rust:?}")]
    DecisionMismatch {
        /// Decision the legacy side names.
        legacy: String,
        /// Decision the Rust side names.
        rust: String,
    },

    /// A side declared the wrong engine for the argument it was passed as.
    #[error("expected a {expected} side, got {found}")]
    EngineMismatch {
        /// Engine the argument position requires.
        expected: Engine,
        /// Engine the side declared.
        found: Engine,
    },

    /// A reason was registered for a comparison the ledger never recorded.
    #[error("no divergence recorded for tape {tape_id:?} decision {decision_id:?}")]
    UnknownDivergence {
        /// Tape named by the registration.
        tape_id: String,
        /// Decision named by the registration.
        decision_id: String,
    },

    /// A reason was registered for a comparison that found no difference.
    #[error("tape {tape_id:?} decision {decision_id:?} is IDENTICAL; nothing to explain")]
    NotDivergent {
        /// Tape named by the registration.
        tape_id: String,
        /// Decision named by the registration.
        decision_id: String,
    },

    /// A second, different reason was registered for the same comparison.
    #[error("tape {tape_id:?} decision {decision_id:?} already carries reason {existing}")]
    AlreadyExplained {
        /// Tape named by the registration.
        tape_id: String,
        /// Decision named by the registration.
        decision_id: String,
        /// Reason already on the ledger.
        existing: DivergenceReason,
    },

    /// The same comparison was recorded twice with different details.
    #[error("tape {tape_id:?} decision {decision_id:?} was already recorded with other details")]
    ContradictoryRecord {
        /// Tape named by the record.
        tape_id: String,
        /// Decision named by the record.
        decision_id: String,
    },

    /// A `stock-domain` contract refused the value.
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// A fill-model contract refused the value.
    #[error(transparent)]
    FillModel(#[from] FillModelError),
}

impl ShadowError {
    /// Builds a [`ShadowError::InvalidField`] without two `to_string()` calls
    /// at the site.
    pub fn invalid_field(field: &str, reason: impl Into<String>) -> ShadowError {
        ShadowError::InvalidField {
            field: field.to_string(),
            reason: reason.into(),
        }
    }
}

/// Refuses a blank identifier, returning the value unchanged otherwise.
fn required_text(field: &str, value: impl Into<String>) -> Result<String, ShadowError> {
    let value = value.into();
    if value.trim().is_empty() {
        return Err(ShadowError::invalid_field(field, "must not be blank"));
    }
    Ok(value)
}

// ───────────────────────────────────────────────────── the result schema

/// The two model versions a shadow result is stamped with (`IMP-80` §13).
///
/// They travel together because they are always produced together and a result
/// with one of them missing is not attributable to a build: `STRATEGY.md` §11
/// makes the fill model and the cost model two of the seven version axes a
/// trial is keyed by.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ModelVersions {
    fill_model_version: String,
    cost_model_version: String,
}

impl ModelVersions {
    /// Builds a pair, refusing a blank version.
    ///
    /// # Errors
    ///
    /// [`ShadowError::InvalidField`] for a blank version.
    pub fn new(
        fill_model_version: impl Into<String>,
        cost_model_version: impl Into<String>,
    ) -> Result<ModelVersions, ShadowError> {
        Ok(ModelVersions {
            fill_model_version: required_text(
                "shadow_result.fill_model_version",
                fill_model_version,
            )?,
            cost_model_version: required_text(
                "shadow_result.cost_model_version",
                cost_model_version,
            )?,
        })
    }

    /// Version of the fill model that produced the outcome.
    pub fn fill_model_version(&self) -> &str {
        &self.fill_model_version
    }

    /// Version of the cost model the fees were charged at.
    pub fn cost_model_version(&self) -> &str {
        &self.cost_model_version
    }
}

/// What one simulated order became (`IMP-80` §13).
///
/// # Invariants
///
/// Enforced by [`ShadowTradeResult::new`], which is the only way in — including
/// from the wire:
///
/// | rule | why |
/// |---|---|
/// | ids and both versions non-blank | an unattributable result cannot be compared to any build (`STRATEGY.md` §11 trial registry) |
/// | `filled_qty >= 0`, whole shares | quantity is an integer count, not a rate |
/// | `filled_qty == 0` ⇒ `avg_fill` is `None`, and `fees`, `pnl`, `mfe`, `mae` are zero | there is no price at which nothing traded, and no excursion on a position that was never opened |
/// | `filled_qty > 0` ⇒ `avg_fill` is `Some` and positive | the converse of the same fact |
/// | `fees >= 0` | a simulated fill is never paid a rebate by this module |
/// | `mfe >= 0 >= mae` | sign convention below |
/// | `fees`, `pnl`, `mfe`, `mae` share one scale | four money fields at three scales cannot be added by a consumer |
/// | `evidence_refs` non-empty, each non-blank | `IMP-80` §13 lists them; a result nobody can trace back to a tape is not evidence |
///
/// # Sign convention
///
/// `mfe` is the **maximum favourable excursion**: the largest mark-to-market
/// gain reached after the fill, and therefore `>= 0`. `mae` is the **maximum
/// adverse excursion**: the largest loss, carried as a **negative** number, and
/// therefore `<= 0`. Both are gross of fees — an excursion is a price fact —
/// and both are zero when the tape carries no mark after the fill, which is the
/// honest reading of "no evidence either way", not a claim that the price never
/// moved.
///
/// `pnl` is mark-to-market against the **last** mark after the fill, net of
/// fees. It is not a realized P&L: a result whose tape ends at the fill reports
/// `-fees`, which is exactly what is known at that point.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ShadowTradeResultWire")]
pub struct ShadowTradeResult {
    /// Decision this order came from.
    decision_id: String,
    /// Intent this result prices.
    intent_id: String,
    /// Which of the three simulations produced it.
    arm: Arm,
    /// Fill-model build.
    fill_model_version: String,
    /// Cost-model build.
    cost_model_version: String,
    /// Shares filled, whole, `>= 0`.
    filled_qty: Qty,
    /// Quantity-weighted mean fill price, absent on a zero fill.
    avg_fill: Option<Price>,
    /// Commission, tax and per-share fees, summed over the fills.
    fees: Money,
    /// Mark-to-market against the last post-fill mark, net of fees.
    pnl: Money,
    /// Maximum favourable excursion, `>= 0`.
    mfe: Money,
    /// Maximum adverse excursion, `<= 0`.
    mae: Money,
    /// Precision of the evidence the outcome rests on (`IMP-80` §5).
    precision_tier: PrecisionTier,
    /// Tape, fixture and run ids this result can be traced back to.
    evidence_refs: Vec<String>,
}

/// Untrusted on-the-wire shape of [`ShadowTradeResult`]; only reachable through
/// `TryFrom`.
///
/// `arm` and `precision_tier` travel as their contract strings because the
/// fill-model enums are serialize-only; [`Arm`] and [`PrecisionTier`] are
/// rebuilt from those strings by the two `from_code` helpers below, so the
/// codes have exactly one definition (the fill model's).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShadowTradeResultWire {
    decision_id: String,
    intent_id: String,
    arm: String,
    fill_model_version: String,
    cost_model_version: String,
    filled_qty: Qty,
    avg_fill: Option<Price>,
    fees: Money,
    pnl: Money,
    mfe: Money,
    mae: Money,
    precision_tier: String,
    evidence_refs: Vec<String>,
}

/// The [`Arm`] `code` names, without a second copy of the codes.
fn arm_from_code(field: &str, code: &str) -> Result<Arm, ShadowError> {
    for candidate in Arm::ALL {
        if candidate.code() == code {
            return Ok(candidate);
        }
    }
    Err(ShadowError::invalid_field(
        field,
        format!("unknown arm code {code:?}"),
    ))
}

/// The [`PrecisionTier`] `code` names, without a second copy of the codes.
fn precision_from_code(field: &str, code: &str) -> Result<PrecisionTier, ShadowError> {
    for candidate in PrecisionTier::ALL {
        if candidate.code() == code {
            return Ok(candidate);
        }
    }
    Err(ShadowError::invalid_field(
        field,
        format!("unknown precision tier code {code:?}"),
    ))
}

impl TryFrom<ShadowTradeResultWire> for ShadowTradeResult {
    type Error = ShadowError;

    fn try_from(wire: ShadowTradeResultWire) -> Result<Self, Self::Error> {
        ShadowTradeResult::new(
            wire.decision_id,
            wire.intent_id,
            arm_from_code("shadow_result.arm", &wire.arm)?,
            &ModelVersions::new(wire.fill_model_version, wire.cost_model_version)?,
            wire.filled_qty,
            wire.avg_fill,
            wire.fees,
            wire.pnl,
            wire.mfe,
            wire.mae,
            precision_from_code("shadow_result.precision_tier", &wire.precision_tier)?,
            wire.evidence_refs,
        )
    }
}

impl ShadowTradeResult {
    /// Builds a result and enforces every invariant listed on the type.
    ///
    /// The twelve parameters are the twelve `IMP-80` §13 fields; grouping them
    /// into helper structs would only move the same checks somewhere a wire
    /// document could skip.
    ///
    /// # Errors
    ///
    /// [`ShadowError::InvalidField`] for a blank id, version or evidence ref
    /// and for an empty `evidence_refs`; [`ShadowError::MixedScale`] for a
    /// fractional quantity or four money fields that disagree on scale;
    /// [`ShadowError::Conservation`] for a negative quantity, a negative fee, a
    /// zero fill that still carries a price, fee, P&L or excursion, a non-zero
    /// fill with no price, `mfe < 0` / `mae > 0`, or `pnl + fees` outside
    /// `[mae, mfe]`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        decision_id: impl Into<String>,
        intent_id: impl Into<String>,
        arm: Arm,
        versions: &ModelVersions,
        filled_qty: Qty,
        avg_fill: Option<Price>,
        fees: Money,
        pnl: Money,
        mfe: Money,
        mae: Money,
        precision_tier: PrecisionTier,
        evidence_refs: Vec<String>,
    ) -> Result<ShadowTradeResult, ShadowError> {
        let decision_id = required_text("shadow_result.decision_id", decision_id)?;
        let intent_id = required_text("shadow_result.intent_id", intent_id)?;

        if evidence_refs.is_empty() {
            return Err(ShadowError::invalid_field(
                "shadow_result.evidence_refs",
                "must carry at least one reference",
            ));
        }
        for reference in &evidence_refs {
            required_text("shadow_result.evidence_refs[]", reference.clone())?;
        }

        if filled_qty.scale() != 0 {
            return Err(ShadowError::MixedScale("shadow_result.filled_qty"));
        }
        if filled_qty.raw() < 0 {
            return Err(ShadowError::Conservation("filled_qty must not be negative"));
        }

        let money_scale = fees.scale();
        for (field, value) in [
            ("shadow_result.pnl", pnl),
            ("shadow_result.mfe", mfe),
            ("shadow_result.mae", mae),
        ] {
            if value.scale() != money_scale {
                return Err(ShadowError::MixedScale(field));
            }
        }

        if fees.raw() < 0 {
            return Err(ShadowError::Conservation("fees must not be negative"));
        }
        if mfe.raw() < 0 {
            return Err(ShadowError::Conservation(
                "mfe is a favourable excursion and must not be negative",
            ));
        }
        if mae.raw() > 0 {
            return Err(ShadowError::Conservation(
                "mae is an adverse excursion and must not be positive",
            ));
        }
        // `pnl` is the last mark-to-market less fees, and that last mark is
        // one of the excursions the extremes were taken over, so `pnl + fees`
        // can only lie in `[mae, mfe]`. A document outside that band was not
        // produced by [`ShadowTradeResult::from_outcome`].
        let gross = pnl
            .raw()
            .checked_add(fees.raw())
            .ok_or(ShadowError::Overflow("shadow_result.pnl"))?;
        if gross < mae.raw() || gross > mfe.raw() {
            return Err(ShadowError::Conservation(
                "pnl + fees is the last mark-to-market and must lie within [mae, mfe]",
            ));
        }

        if filled_qty.raw() == 0 {
            if avg_fill.is_some() {
                return Err(ShadowError::Conservation(
                    "a zero fill has no average price",
                ));
            }
            for (message, value) in [
                ("a zero fill pays no fee", fees),
                ("a zero fill has no P&L", pnl),
                ("a zero fill has no favourable excursion", mfe),
                ("a zero fill has no adverse excursion", mae),
            ] {
                if value.raw() != 0 {
                    return Err(ShadowError::Conservation(message));
                }
            }
        } else {
            match avg_fill {
                None => {
                    return Err(ShadowError::Conservation(
                        "a non-zero fill must carry an average price",
                    ));
                }
                Some(price) => require_positive_price("shadow_result.avg_fill", price)?,
            }
        }

        Ok(ShadowTradeResult {
            decision_id,
            intent_id,
            arm,
            fill_model_version: versions.fill_model_version().to_string(),
            cost_model_version: versions.cost_model_version().to_string(),
            filled_qty,
            avg_fill,
            fees,
            pnl,
            mfe,
            mae,
            precision_tier,
            evidence_refs,
        })
    }

    /// Derives a result from a [`FillOutcome`] and the tape it was priced on.
    ///
    /// `intent` supplies the side, which a [`FillOutcome`] does not carry and
    /// which every number below depends on, and the ordered quantity, which is
    /// cross-checked against the filled one.
    ///
    /// # The arithmetic
    ///
    /// All of it is integer, at the scales the inputs already carry
    /// (`IMP-CODE-RULES.md` §3). Write `notional = Σ price_i x qty_i` over the
    /// outcome's fills, `filled = Σ qty_i`, `fees = Σ fee_i`, and let the money
    /// scale be `max(price_scale, fee_scale)` — widening is exact, so nothing
    /// is rounded on the way to a common scale.
    ///
    /// - `avg_fill = notional / filled`, rounded **against** the side: a buy
    ///   rounds up and a sell rounds down, so the reported average is never
    ///   more flattering than the fills were. Money never reads it: `pnl`,
    ///   `mfe` and `mae` are all computed from `notional` itself, so a rounded
    ///   average cannot leak into a P&L.
    /// - A **mark** is taken from each tape point strictly after the **first**
    ///   fill: the quote mid when the point has a book (floored on a half
    ///   tick, the same way for both sides), else the print, else the auction
    ///   price. A point with no price contributes nothing. Suspended and
    ///   closed points still mark: an excursion is a measurement, not a fill.
    /// - Excursions are taken over the **order lifetime**, not only after the
    ///   last fill: at each mark the inventory is the quantity filled **before
    ///   that instant** — the point a fill executed against is consumed by the
    ///   fill and does not mark it — so the shares a partial fill already holds
    ///   are exposed to every later mark up to and past the next fill
    ///   (GPT-AUTO-CHECK-8c-0012 P1-3). Each mark gives
    ///   `excursion = mark x filled_so_far - notional_so_far` for a buy and the
    ///   negation for a sell.
    /// - `mfe = max(0, max excursion)`, `mae = min(0, min excursion)`,
    ///   `pnl = last excursion - fees`, all widened to the money scale. The
    ///   last excursion is at the last priced mark, whatever inventory it saw.
    ///
    /// # Errors
    ///
    /// [`ShadowError::MixedScale`] when the fills disagree on price or fee
    /// scale or a priced tape point states its mark at another scale than the
    /// fills, [`ShadowError::Overflow`] when any product or sum leaves range,
    /// [`ShadowError::Conservation`] when the outcome filled more than the
    /// intent ordered, and whatever [`ShadowTradeResult::new`] refuses.
    pub fn from_outcome(
        outcome: &FillOutcome,
        intent: &FillIntent,
        decision_id: &str,
        intent_id: &str,
        versions: &ModelVersions,
        mark_path: &MarketPath,
        evidence_refs: Vec<String>,
    ) -> Result<ShadowTradeResult, ShadowError> {
        let filled_qty = outcome.filled();
        if filled_qty.raw() > intent.qty().raw() || filled_qty.scale() != intent.qty().scale() {
            return Err(ShadowError::Conservation(
                "outcome filled more than the intent ordered",
            ));
        }

        let mut notional: i128 = 0;
        let mut fees_raw: i128 = 0;
        let mut price_scale: Option<u8> = None;
        let mut fee_scale: Option<u8> = None;
        for fill in outcome.fills() {
            match price_scale {
                None => price_scale = Some(fill.price().scale()),
                Some(seen) if seen != fill.price().scale() => {
                    return Err(ShadowError::MixedScale("shadow_result.fill.price"));
                }
                Some(_) => {}
            }
            match fee_scale {
                None => fee_scale = Some(fill.fee().scale()),
                Some(seen) if seen != fill.fee().scale() => {
                    return Err(ShadowError::MixedScale("shadow_result.fill.fee"));
                }
                Some(_) => {}
            }
            notional = i128::from(fill.price().raw())
                .checked_mul(i128::from(fill.qty().raw()))
                .and_then(|term| notional.checked_add(term))
                .ok_or(ShadowError::Overflow("shadow_result.notional"))?;
            fees_raw = fees_raw
                .checked_add(i128::from(fill.fee().raw()))
                .ok_or(ShadowError::Overflow("shadow_result.fees"))?;
        }

        // A zero fill has no scale of its own; the tape's is the only honest
        // one to state the four zeroes at.
        let price_scale = price_scale
            .or_else(|| mark_path.price_scale())
            .unwrap_or_default();
        let fee_scale = fee_scale.unwrap_or(price_scale);
        let money_scale = price_scale.max(fee_scale);

        let fees = Money::new(
            i64::try_from(fees_raw).map_err(|_| ShadowError::Overflow("shadow_result.fees"))?,
            fee_scale,
        )?
        .normalize_to(money_scale)?;

        let filled_raw = filled_qty.raw();
        let avg_fill = if filled_raw == 0 {
            None
        } else {
            let divisor = i128::from(filled_raw);
            let raw = match intent.side() {
                Side::Buy => (notional + divisor - 1).div_euclid(divisor),
                Side::Sell => notional.div_euclid(divisor),
            };
            Some(Price::new(
                i64::try_from(raw).map_err(|_| ShadowError::Overflow("shadow_result.avg_fill"))?,
                price_scale,
            )?)
        };

        let mut best: i128 = 0;
        let mut worst: i128 = 0;
        let mut last: i128 = 0;
        if filled_raw > 0 {
            // Fills in instant order, so inventory can be walked alongside the
            // tape. A stable sort keeps same-instant fills in outcome order.
            let mut fills: Vec<_> = outcome.fills().iter().collect();
            fills.sort_by_key(|fill| fill.at_ns());
            let mut next_fill = 0;
            let mut held_raw: i128 = 0;
            let mut held_notional: i128 = 0;
            for point in mark_path.points() {
                // Every fill strictly before this instant is inventory here;
                // a fill at this instant executed against this very point.
                while let Some(fill) = fills.get(next_fill) {
                    if fill.at_ns() >= point.at_ns() {
                        break;
                    }
                    held_raw += i128::from(fill.qty().raw());
                    held_notional = i128::from(fill.price().raw())
                        .checked_mul(i128::from(fill.qty().raw()))
                        .and_then(|term| held_notional.checked_add(term))
                        .ok_or(ShadowError::Overflow("shadow_result.notional"))?;
                    next_fill += 1;
                }
                if held_raw == 0 {
                    continue;
                }
                let Some(mark) = mark_of(*point)? else {
                    continue;
                };
                // A mark at another scale than the fills is not "the same
                // number at another precision" — `10000@2` against `100@0`
                // would read as a 9,900 gain. Refused, never rescaled.
                if mark.scale() != price_scale {
                    return Err(ShadowError::MixedScale("shadow_result.mark_path.price"));
                }
                let marked = i128::from(mark.raw())
                    .checked_mul(held_raw)
                    .ok_or(ShadowError::Overflow("shadow_result.mark_value"))?;
                let excursion = match intent.side() {
                    Side::Buy => marked.checked_sub(held_notional),
                    Side::Sell => held_notional.checked_sub(marked),
                }
                .ok_or(ShadowError::Overflow("shadow_result.excursion"))?;
                best = best.max(excursion);
                worst = worst.min(excursion);
                last = excursion;
            }
        }

        let mfe = money_at(best, price_scale, money_scale, "shadow_result.mfe")?;
        let mae = money_at(worst, price_scale, money_scale, "shadow_result.mae")?;
        let gross = money_at(last, price_scale, money_scale, "shadow_result.pnl")?;
        let pnl = Money::new(
            gross
                .raw()
                .checked_sub(fees.raw())
                .ok_or(ShadowError::Overflow("shadow_result.pnl"))?,
            money_scale,
        )?;

        ShadowTradeResult::new(
            decision_id,
            intent_id,
            outcome.arm(),
            versions,
            filled_qty,
            avg_fill,
            fees,
            pnl,
            mfe,
            mae,
            outcome.precision(),
            evidence_refs,
        )
    }

    /// Decision this order came from.
    pub fn decision_id(&self) -> &str {
        &self.decision_id
    }

    /// Intent this result prices.
    pub fn intent_id(&self) -> &str {
        &self.intent_id
    }

    /// Which of the three simulations produced it.
    pub const fn arm(&self) -> Arm {
        self.arm
    }

    /// Fill-model build that produced the outcome.
    pub fn fill_model_version(&self) -> &str {
        &self.fill_model_version
    }

    /// Cost-model build the fees were charged at.
    pub fn cost_model_version(&self) -> &str {
        &self.cost_model_version
    }

    /// Shares filled.
    pub const fn filled_qty(&self) -> Qty {
        self.filled_qty
    }

    /// Quantity-weighted mean fill price; [`None`] on a zero fill.
    pub const fn avg_fill(&self) -> Option<Price> {
        self.avg_fill
    }

    /// Commission, tax and per-share fees over every fill.
    pub const fn fees(&self) -> Money {
        self.fees
    }

    /// Mark-to-market against the last post-fill mark, net of fees.
    pub const fn pnl(&self) -> Money {
        self.pnl
    }

    /// Maximum favourable excursion, `>= 0`.
    pub const fn mfe(&self) -> Money {
        self.mfe
    }

    /// Maximum adverse excursion, `<= 0`.
    pub const fn mae(&self) -> Money {
        self.mae
    }

    /// Precision of the evidence behind the outcome.
    pub const fn precision_tier(&self) -> PrecisionTier {
        self.precision_tier
    }

    /// Tape, fixture and run ids this result traces back to.
    pub fn evidence_refs(&self) -> &[String] {
        &self.evidence_refs
    }

    /// Whether this result may be read as evidence for live promotion.
    ///
    /// `false` on [`Arm::Ideal`]: `IMP-80` §9 makes the promotion headline the
    /// realistic and stressed arms, and the §금지 list names "ideal P&L을 live
    /// promotion 기준으로 사용" outright. Stating it as a method makes the ban
    /// something a consumer can be written against and a golden can assert,
    /// instead of a sentence in a document.
    ///
    /// It is a **necessary condition, not a sufficient one**, and checking it
    /// alone is not a promotion decision (`GPT-AUTO-CHECK-0017`): `IMP-80` §8
    /// calibration and the `PLAN.md` §6 LIVE gates are separate, and neither is
    /// evaluated here. The gate that *is* stated in this module is
    /// [`shadow_acceptance`], which reads the divergence ledger; a realistic
    /// arm result can be `promotion_eligible` while the two engines disagree on
    /// decisions nobody has explained, and that run fails `plan/S8.md` §G.
    pub const fn promotion_eligible(&self) -> bool {
        !matches!(self.arm, Arm::Ideal)
    }
}

/// Re-expresses `raw`, stated at `from_scale`, as money at `to_scale`.
///
/// `to_scale >= from_scale` always holds at the one call site (it is the max of
/// the two input scales), so the widening is exact and nothing is rounded.
fn money_at(
    raw: i128,
    from_scale: u8,
    to_scale: u8,
    field: &'static str,
) -> Result<Money, ShadowError> {
    let narrow = i64::try_from(raw).map_err(|_| ShadowError::Overflow(field))?;
    Ok(Money::new(narrow, from_scale)?.normalize_to(to_scale)?)
}

/// The mark a tape point states, or [`None`] when it carries no price.
///
/// Mid of the book when the point has one, else the print, else the auction
/// price — the same precedence [`MarketPoint::precision_tier`] ranks. A mid
/// that falls between two ticks floors, identically for a long and a short, so
/// neither excursion is biased against the other.
///
/// # Errors
///
/// [`ShadowError::Overflow`] when the mid leaves `i64`, and
/// [`ShadowError::Domain`] when the rebuilt price leaves the scale contract.
/// A missing price is [`None`]; it is never a zero.
fn mark_of(point: MarketPoint) -> Result<Option<Price>, ShadowError> {
    if let Some(quote) = point.quote() {
        let sum = i128::from(quote.bid().raw())
            .checked_add(i128::from(quote.ask().raw()))
            .ok_or(ShadowError::Overflow("mark.mid"))?;
        let mid =
            i64::try_from(sum.div_euclid(2)).map_err(|_| ShadowError::Overflow("mark.mid"))?;
        return Ok(Some(Price::new(mid, quote.ask().scale())?));
    }
    if let Some(trade) = point.trade() {
        return Ok(Some(trade.price()));
    }
    Ok(point.auction_price())
}

// ───────────────────────────────────────────────────────── divergence

/// One engine's decision on one tape, on the four axes `IMP-80` §12 compares.
///
/// Fields are private and [`DecisionSide::new`] is the only way in, including
/// from the wire: a side with a blank tape id is a side that cannot be matched
/// to its counterpart, and a comparison across two tapes is the one mistake
/// that makes a parity report meaningless.
///
/// The hashes are carried as text and checked only for blankness. This module
/// compares digests; it does not mint them, and pinning a shape here would
/// decide for the legacy engine what its digest may look like.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DecisionSideWire")]
pub struct DecisionSide {
    /// Which engine produced this side.
    engine: Engine,
    /// Input tape both engines were replayed against.
    tape_id: String,
    /// Decision under comparison.
    decision_id: String,
    /// Hash of the decision the engine reached.
    decision_hash: String,
    /// Hash of the order intent the decision produced.
    intent_hash: String,
    /// Deterministic `why_not` codes, in the order the engine emitted them.
    why_not: Vec<String>,
    /// Package pin the decision was made under.
    package_pin: PositionPin,
}

/// Untrusted on-the-wire shape of [`DecisionSide`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionSideWire {
    engine: Engine,
    tape_id: String,
    decision_id: String,
    decision_hash: String,
    intent_hash: String,
    why_not: Vec<String>,
    package_pin: PositionPin,
}

impl TryFrom<DecisionSideWire> for DecisionSide {
    type Error = ShadowError;

    fn try_from(wire: DecisionSideWire) -> Result<Self, Self::Error> {
        DecisionSide::new(
            wire.engine,
            wire.tape_id,
            wire.decision_id,
            wire.decision_hash,
            wire.intent_hash,
            wire.why_not,
            wire.package_pin,
        )
    }
}

impl DecisionSide {
    /// Builds a side, refusing a blank id, hash or `why_not` code.
    ///
    /// An empty `why_not` list is legal and means the decision proceeded;
    /// a list with a blank entry is not, because an unnamed refusal reason is
    /// the free text `STRATEGY.md` §11 bans from this field.
    ///
    /// # Errors
    ///
    /// [`ShadowError::InvalidField`] for a blank tape id, decision id, hash or
    /// `why_not` entry.
    pub fn new(
        engine: Engine,
        tape_id: impl Into<String>,
        decision_id: impl Into<String>,
        decision_hash: impl Into<String>,
        intent_hash: impl Into<String>,
        why_not: Vec<String>,
        package_pin: PositionPin,
    ) -> Result<DecisionSide, ShadowError> {
        for code in &why_not {
            required_text("decision_side.why_not[]", code.clone())?;
        }
        Ok(DecisionSide {
            engine,
            tape_id: required_text("decision_side.tape_id", tape_id)?,
            decision_id: required_text("decision_side.decision_id", decision_id)?,
            decision_hash: required_text("decision_side.decision_hash", decision_hash)?,
            intent_hash: required_text("decision_side.intent_hash", intent_hash)?,
            why_not,
            package_pin,
        })
    }

    /// Which engine produced this side.
    pub const fn engine(&self) -> Engine {
        self.engine
    }

    /// Input tape this side was replayed against.
    pub fn tape_id(&self) -> &str {
        &self.tape_id
    }

    /// Decision under comparison.
    pub fn decision_id(&self) -> &str {
        &self.decision_id
    }

    /// Hash of the decision the engine reached.
    pub fn decision_hash(&self) -> &str {
        &self.decision_hash
    }

    /// Hash of the order intent the decision produced.
    pub fn intent_hash(&self) -> &str {
        &self.intent_hash
    }

    /// `why_not` codes, in the order the engine emitted them.
    pub fn why_not(&self) -> &[String] {
        &self.why_not
    }

    /// Package pin the decision was made under.
    pub const fn package_pin(&self) -> &PositionPin {
        &self.package_pin
    }
}

/// What a comparison concluded.
///
/// A [`DivergenceVerdict::Divergent`] carries `reason: None` everywhere except
/// as returned by [`DivergenceLedger::verdict_for`], which fills in the reason a
/// caller registered. Nothing infers one.
///
/// The `Divergent` variant is `#[non_exhaustive]`, so it can only be built by
/// this module — from a [`ShadowDivergence`] that has at least one axis — and
/// the wire goes through the same check: a `DIVERGENT` with no axes is a
/// contradiction, not a value.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    rename_all = "SCREAMING_SNAKE_CASE",
    try_from = "DivergenceVerdictWire"
)]
pub enum DivergenceVerdict {
    /// Both engines agree on all four axes.
    Identical,
    /// The engines differ on the axes named.
    #[non_exhaustive]
    Divergent {
        /// Axes that differ, in [`DivergenceAxis::ALL`] order; never empty.
        axes: Vec<DivergenceAxis>,
        /// Registered reason, when one was registered.
        reason: Option<DivergenceReason>,
    },
}

/// Untrusted on-the-wire shape of [`DivergenceVerdict`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
enum DivergenceVerdictWire {
    Identical,
    Divergent {
        axes: Vec<DivergenceAxis>,
        reason: Option<DivergenceReason>,
    },
}

impl TryFrom<DivergenceVerdictWire> for DivergenceVerdict {
    type Error = ShadowError;

    fn try_from(wire: DivergenceVerdictWire) -> Result<Self, Self::Error> {
        match wire {
            DivergenceVerdictWire::Identical => Ok(DivergenceVerdict::Identical),
            DivergenceVerdictWire::Divergent { axes, reason } => {
                if axes.is_empty() {
                    return Err(ShadowError::invalid_field(
                        "verdict.axes",
                        "a DIVERGENT verdict names at least one axis",
                    ));
                }
                check_axis_order("verdict.axes", &axes)?;
                Ok(DivergenceVerdict::Divergent { axes, reason })
            }
        }
    }
}

impl DivergenceVerdict {
    /// Whether the two engines differed.
    pub const fn is_divergent(&self) -> bool {
        matches!(self, DivergenceVerdict::Divergent { .. })
    }

    /// Axes that differ; empty for [`DivergenceVerdict::Identical`].
    pub fn axes(&self) -> &[DivergenceAxis] {
        match self {
            DivergenceVerdict::Identical => &[],
            DivergenceVerdict::Divergent { axes, .. } => axes,
        }
    }

    /// The registered reason, when the verdict is divergent and one was
    /// registered.
    pub const fn reason(&self) -> Option<DivergenceReason> {
        match self {
            DivergenceVerdict::Identical => None,
            DivergenceVerdict::Divergent { reason, .. } => *reason,
        }
    }
}

/// Refuses an axis list that is not in [`DivergenceAxis::ALL`] order or
/// repeats an axis.
///
/// The ordering rule is enforced rather than sorted into place: a document
/// that lists the axes in another order was produced by something that does
/// not share this contract, and silently reordering it would hide that.
fn check_axis_order(field: &str, axes: &[DivergenceAxis]) -> Result<(), ShadowError> {
    let mut previous: Option<usize> = None;
    for axis in axes {
        let rank = DivergenceAxis::ALL
            .iter()
            .position(|candidate| candidate == axis)
            .ok_or_else(|| ShadowError::invalid_field(field, format!("unknown axis {axis}")))?;
        if previous.is_some_and(|seen| seen >= rank) {
            return Err(ShadowError::invalid_field(
                field,
                "must be in declaration order and carry each axis at most once",
            ));
        }
        previous = Some(rank);
    }
    Ok(())
}

/// What differed on one axis: the two engines' values, not just the axis name.
///
/// A ledger that kept only the axis would treat "the pins differ on
/// `package_version`" and "the pins differ on `management_owner_strategy`" as
/// one fact, and a reason registered for the first would silently cover the
/// second. The values are what a caller explains, so they are what the record
/// carries and what [`DivergenceLedger::record`] compares.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum AxisDetail {
    /// The decision digests, verbatim.
    DecisionHash {
        /// Legacy engine's digest.
        legacy: String,
        /// Rust engine's digest.
        rust: String,
    },
    /// The intent digests, verbatim.
    IntentHash {
        /// Legacy engine's digest.
        legacy: String,
        /// Rust engine's digest.
        rust: String,
    },
    /// The two `why_not` sequences, in emission order.
    WhyNot {
        /// Legacy engine's codes.
        legacy: Vec<String>,
        /// Rust engine's codes.
        rust: Vec<String>,
    },
    /// The pin fields that differ ([`PositionPin::differences`] names).
    PackagePin {
        /// Field names, in the order the pin declares them.
        fields: Vec<String>,
    },
}

impl AxisDetail {
    /// The axis this detail is about.
    pub const fn axis(&self) -> DivergenceAxis {
        match self {
            AxisDetail::DecisionHash { .. } => DivergenceAxis::DecisionHash,
            AxisDetail::IntentHash { .. } => DivergenceAxis::IntentHash,
            AxisDetail::WhyNot { .. } => DivergenceAxis::WhyNot,
            AxisDetail::PackagePin { .. } => DivergenceAxis::PackagePin,
        }
    }

    /// A detail must describe a difference: equal sides, a blank digest, a
    /// blank code or an empty pin field list is not one.
    fn check(&self) -> Result<(), ShadowError> {
        match self {
            AxisDetail::DecisionHash { legacy, rust } | AxisDetail::IntentHash { legacy, rust } => {
                required_text("divergence.details[].legacy", legacy.clone())?;
                required_text("divergence.details[].rust", rust.clone())?;
                if legacy == rust {
                    return Err(ShadowError::invalid_field(
                        "divergence.details[]",
                        "the two digests are equal; that axis did not diverge",
                    ));
                }
            }
            AxisDetail::WhyNot { legacy, rust } => {
                for code in legacy.iter().chain(rust.iter()) {
                    required_text("divergence.details[].why_not[]", code.clone())?;
                }
                if legacy == rust {
                    return Err(ShadowError::invalid_field(
                        "divergence.details[]",
                        "the two why_not sequences are equal; that axis did not diverge",
                    ));
                }
            }
            AxisDetail::PackagePin { fields } => {
                if fields.is_empty() {
                    return Err(ShadowError::invalid_field(
                        "divergence.details[]",
                        "a pin divergence names at least one field",
                    ));
                }
                for field in fields {
                    required_text("divergence.details[].fields[]", field.clone())?;
                }
            }
        }
        Ok(())
    }
}

/// One recorded comparison of the same decision on the two engines.
///
/// It keeps the identity of the comparison and, per differing axis, the two
/// values that differed ([`AxisDetail`]) — not the two whole sides: the sides
/// are the caller's inputs, and copying them here would give a report a second
/// place to disagree with the ledger about what was compared. The details are
/// the fact a reason is registered against, so a later comparison that differs
/// on the same axis for another reason is another fact
/// ([`DivergenceLedger::record`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ShadowDivergenceWire")]
pub struct ShadowDivergence {
    /// Input tape both sides were replayed against.
    tape_id: String,
    /// Decision that was compared.
    decision_id: String,
    /// What differed, one entry per axis in [`DivergenceAxis::ALL`] order;
    /// empty means the two engines agreed.
    details: Vec<AxisDetail>,
}

/// Untrusted on-the-wire shape of [`ShadowDivergence`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShadowDivergenceWire {
    tape_id: String,
    decision_id: String,
    details: Vec<AxisDetail>,
}

impl TryFrom<ShadowDivergenceWire> for ShadowDivergence {
    type Error = ShadowError;

    fn try_from(wire: ShadowDivergenceWire) -> Result<Self, Self::Error> {
        ShadowDivergence::new(wire.tape_id, wire.decision_id, wire.details)
    }
}

impl ShadowDivergence {
    /// Builds a record, refusing a blank id, a detail list whose axes are not
    /// in [`DivergenceAxis::ALL`] order or repeat an axis, and a detail that
    /// does not describe a difference.
    ///
    /// # Errors
    ///
    /// [`ShadowError::InvalidField`] for a blank tape or decision id, a
    /// repeated or out-of-order axis, or a detail whose two sides are equal.
    pub fn new(
        tape_id: impl Into<String>,
        decision_id: impl Into<String>,
        details: Vec<AxisDetail>,
    ) -> Result<ShadowDivergence, ShadowError> {
        let axes: Vec<DivergenceAxis> = details.iter().map(AxisDetail::axis).collect();
        check_axis_order("divergence.details", &axes)?;
        for detail in &details {
            detail.check()?;
        }
        Ok(ShadowDivergence {
            tape_id: required_text("divergence.tape_id", tape_id)?,
            decision_id: required_text("divergence.decision_id", decision_id)?,
            details,
        })
    }

    /// Input tape both sides were replayed against.
    pub fn tape_id(&self) -> &str {
        &self.tape_id
    }

    /// Decision that was compared.
    pub fn decision_id(&self) -> &str {
        &self.decision_id
    }

    /// Axes that differed, in declaration order; empty means the engines
    /// agreed.
    pub fn axes(&self) -> Vec<DivergenceAxis> {
        self.details.iter().map(AxisDetail::axis).collect()
    }

    /// What differed on each axis.
    pub fn details(&self) -> &[AxisDetail] {
        &self.details
    }

    /// The verdict, with no reason attached.
    ///
    /// [`DivergenceLedger::verdict_for`] is the call that attaches one.
    pub fn verdict(&self) -> DivergenceVerdict {
        self.verdict_with(None)
    }

    /// The verdict, with `reason` attached when this record is divergent.
    fn verdict_with(&self, reason: Option<DivergenceReason>) -> DivergenceVerdict {
        if self.details.is_empty() {
            DivergenceVerdict::Identical
        } else {
            DivergenceVerdict::Divergent {
                axes: self.axes(),
                reason,
            }
        }
    }
}

/// Compares one decision on the two engines (`IMP-80` §12).
///
/// Refuses before it compares:
///
/// - a `legacy` side that does not declare [`Engine::Legacy`], or a `rust` side
///   that does not declare [`Engine::Rust`] — otherwise two Rust runs could be
///   reported as parity;
/// - two sides from different tapes, which §12 requires to be the same;
/// - two sides naming different decisions.
///
/// Each axis is compared literally. `why_not` is compared as a **sequence**:
/// the order is part of the deterministic code list `STRATEGY.md` §11 defines,
/// so a reordering is a divergence to be explained, not a match. The pin is
/// compared through [`PositionPin::differences`], so an axis added to the pin
/// cannot silently drop out of this comparison.
///
/// # Errors
///
/// [`ShadowError::EngineMismatch`], [`ShadowError::TapeMismatch`] or
/// [`ShadowError::DecisionMismatch`] for the three refusals above.
pub fn classify_divergence(
    legacy: &DecisionSide,
    rust: &DecisionSide,
) -> Result<ShadowDivergence, ShadowError> {
    for (expected, side) in [(Engine::Legacy, legacy), (Engine::Rust, rust)] {
        if side.engine() != expected {
            return Err(ShadowError::EngineMismatch {
                expected,
                found: side.engine(),
            });
        }
    }
    if legacy.tape_id() != rust.tape_id() {
        return Err(ShadowError::TapeMismatch {
            legacy: legacy.tape_id().to_string(),
            rust: rust.tape_id().to_string(),
        });
    }
    if legacy.decision_id() != rust.decision_id() {
        return Err(ShadowError::DecisionMismatch {
            legacy: legacy.decision_id().to_string(),
            rust: rust.decision_id().to_string(),
        });
    }

    let mut details = Vec::with_capacity(DivergenceAxis::ALL.len());
    if legacy.decision_hash() != rust.decision_hash() {
        details.push(AxisDetail::DecisionHash {
            legacy: legacy.decision_hash().to_string(),
            rust: rust.decision_hash().to_string(),
        });
    }
    if legacy.intent_hash() != rust.intent_hash() {
        details.push(AxisDetail::IntentHash {
            legacy: legacy.intent_hash().to_string(),
            rust: rust.intent_hash().to_string(),
        });
    }
    if legacy.why_not() != rust.why_not() {
        details.push(AxisDetail::WhyNot {
            legacy: legacy.why_not().to_vec(),
            rust: rust.why_not().to_vec(),
        });
    }
    let pin_fields = legacy.package_pin().differences(rust.package_pin());
    if !pin_fields.is_empty() {
        details.push(AxisDetail::PackagePin {
            fields: pin_fields.into_iter().map(str::to_string).collect(),
        });
    }

    ShadowDivergence::new(legacy.tape_id(), legacy.decision_id(), details)
}

/// A registered reason for one divergence.
///
/// Serialize-only on purpose: the one way to create it is
/// [`DivergenceLedger::explain`], which refuses a blank note and a reason for a
/// comparison that is not divergent. A `Deserialize` would be a second door
/// into the ledger that skips both checks.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DivergenceExplanation {
    /// One of the four `IMP-80` §12 codes.
    reason: DivergenceReason,
    /// What the caller established, in their own words.
    note: String,
}

impl DivergenceExplanation {
    /// The registered reason.
    pub const fn reason(&self) -> DivergenceReason {
        self.reason
    }

    /// The note the caller registered with it.
    pub fn note(&self) -> &str {
        &self.note
    }
}

/// The divergence book for one old-vs-new run.
///
/// `plan/S8.md` §G states the acceptance as *divergence 0 또는 사유 설명 100%*.
/// That is exactly [`DivergenceLedger::unexplained`] being empty: every
/// comparison either found no difference or carries a reason a caller
/// registered by hand.
///
/// Records and explanations are keyed by `(tape_id, decision_id)` and held in a
/// [`BTreeMap`], so every listing this ledger produces is in the same order for
/// the same content — a report that reorders itself between runs cannot be
/// diffed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DivergenceLedger {
    entries: BTreeMap<(String, String), ShadowDivergence>,
    explanations: BTreeMap<(String, String), DivergenceExplanation>,
}

impl DivergenceLedger {
    /// An empty ledger.
    pub fn new() -> DivergenceLedger {
        DivergenceLedger::default()
    }

    /// Files a comparison.
    ///
    /// Recording the same comparison twice with the same details is idempotent
    /// — a replay that re-derives an identical fact is not an error
    /// (`IMP-CODE-RULES.md` §7). Recording it with **different** details is
    /// refused, even when the axes are the same: a pin that now differs on
    /// another field is another divergence, and the reason registered for the
    /// first must not cover it. Two contradictory answers about one decision
    /// cannot both stand, and picking one silently is how a parity report
    /// starts lying.
    ///
    /// # Errors
    ///
    /// [`ShadowError::ContradictoryRecord`] when the same `(tape, decision)` was
    /// already recorded with different details.
    pub fn record(&mut self, divergence: ShadowDivergence) -> Result<(), ShadowError> {
        let key = (
            divergence.tape_id().to_string(),
            divergence.decision_id().to_string(),
        );
        match self.entries.get(&key) {
            Some(existing) if *existing != divergence => Err(ShadowError::ContradictoryRecord {
                tape_id: key.0,
                decision_id: key.1,
            }),
            Some(_) => Ok(()),
            None => {
                self.entries.insert(key, divergence);
                Ok(())
            }
        }
    }

    /// Registers the reason a divergence is acceptable.
    ///
    /// Registering the same `(reason, note)` twice is idempotent; registering a
    /// different one is refused, so a divergence cannot quietly change its
    /// story.
    ///
    /// # Errors
    ///
    /// [`ShadowError::InvalidField`] for a blank id or note;
    /// [`ShadowError::UnknownDivergence`] when nothing was recorded for that
    /// `(tape, decision)`; [`ShadowError::NotDivergent`] when the record found
    /// no difference; [`ShadowError::AlreadyExplained`] when a different reason
    /// or note is already registered.
    pub fn explain(
        &mut self,
        tape_id: &str,
        decision_id: &str,
        reason: DivergenceReason,
        note: impl Into<String>,
    ) -> Result<(), ShadowError> {
        let key = (
            required_text("explain.tape_id", tape_id)?,
            required_text("explain.decision_id", decision_id)?,
        );
        let note = required_text("explain.note", note)?;

        let Some(entry) = self.entries.get(&key) else {
            return Err(ShadowError::UnknownDivergence {
                tape_id: key.0,
                decision_id: key.1,
            });
        };
        if entry.details().is_empty() {
            return Err(ShadowError::NotDivergent {
                tape_id: key.0,
                decision_id: key.1,
            });
        }
        if let Some(existing) = self.explanations.get(&key) {
            if existing.reason() != reason || existing.note() != note {
                return Err(ShadowError::AlreadyExplained {
                    tape_id: key.0,
                    decision_id: key.1,
                    existing: existing.reason(),
                });
            }
            return Ok(());
        }
        self.explanations
            .insert(key, DivergenceExplanation { reason, note });
        Ok(())
    }

    /// Every comparison filed, in `(tape_id, decision_id)` order.
    pub fn records(&self) -> impl Iterator<Item = &ShadowDivergence> {
        self.entries.values()
    }

    /// The divergent comparisons that carry no registered reason.
    ///
    /// The `plan/S8.md` §G acceptance is this being empty. It reads the
    /// explanation book on every call rather than caching a count, so a
    /// divergence recorded after its reason was registered is still counted.
    pub fn unexplained(&self) -> Vec<&ShadowDivergence> {
        self.entries
            .iter()
            .filter(|(key, entry)| {
                !entry.details().is_empty() && !self.explanations.contains_key(*key)
            })
            .map(|(_, entry)| entry)
            .collect()
    }

    /// The reason registered for one comparison, if any.
    pub fn explanation(&self, tape_id: &str, decision_id: &str) -> Option<&DivergenceExplanation> {
        self.explanations
            .get(&(tape_id.to_string(), decision_id.to_string()))
    }

    /// The verdict for one comparison, with any registered reason attached.
    ///
    /// [`None`] when nothing was recorded for that `(tape, decision)` — absence
    /// of a record is not agreement.
    pub fn verdict_for(&self, tape_id: &str, decision_id: &str) -> Option<DivergenceVerdict> {
        let key = (tape_id.to_string(), decision_id.to_string());
        let entry = self.entries.get(&key)?;
        Some(
            entry.verdict_with(
                self.explanations
                    .get(&key)
                    .map(DivergenceExplanation::reason),
            ),
        )
    }

    /// The durable document of this ledger (`DIVERGENCE_LEDGER_RULE_ID`).
    ///
    /// Both lists are emitted in `(tape_id, decision_id)` order, because both
    /// books are [`BTreeMap`]s: the same ledger produces the same bytes, so a
    /// document written before a restart can be diffed against one written
    /// after it.
    ///
    /// This is the only serialization direction. [`DivergenceLedger::restore`]
    /// is the only way back, and it re-runs the two registrations rather than
    /// deserializing the maps, so a document cannot install a state the
    /// live API refuses.
    pub fn record_document(&self) -> DivergenceLedgerRecord {
        DivergenceLedgerRecord {
            rule_id: DIVERGENCE_LEDGER_RULE_ID.to_string(),
            entries: self.entries.values().cloned().collect(),
            explanations: self
                .explanations
                .iter()
                .map(|((tape_id, decision_id), explanation)| ExplanationRow {
                    tape_id: tape_id.clone(),
                    decision_id: decision_id.clone(),
                    reason: explanation.reason,
                    note: explanation.note.clone(),
                })
                .collect(),
        }
    }

    /// Rebuilds a ledger from a document by **replaying it**.
    ///
    /// Every entry goes back through [`DivergenceLedger::record`] and every row
    /// through [`DivergenceLedger::explain`], in the order the document lists
    /// them. There is no other door: [`DivergenceLedger`] has no
    /// `Deserialize`, and [`DivergenceExplanation`] does not have one either,
    /// so a restored ledger has passed exactly the checks a live one passed.
    /// A stored acceptance is therefore evidence — restoring a book whose
    /// divergences lost their reasons on the way to disk is a refusal, not a
    /// quiet pass.
    ///
    /// It is all-or-nothing: the ledger is built locally and only returned once
    /// the whole document has been replayed, so a refused document leaves no
    /// half-restored book anywhere.
    ///
    /// # Errors
    ///
    /// [`ShadowError::InvalidField`] when `rule_id` is not
    /// [`DIVERGENCE_LEDGER_RULE_ID`] — a document written under another rule is
    /// not read as this one (`GPT-AUTO-CHECK-8c-0013`) — or when a row carries
    /// a blank id or note; [`ShadowError::ContradictoryRecord`] when two
    /// entries state different details for one `(tape, decision)`;
    /// [`ShadowError::UnknownDivergence`] for a row whose comparison the
    /// document never filed; [`ShadowError::NotDivergent`] for a row on an
    /// entry that found no difference; [`ShadowError::AlreadyExplained`] when
    /// two rows give one comparison different stories.
    pub fn restore(record: &DivergenceLedgerRecord) -> Result<DivergenceLedger, ShadowError> {
        if record.rule_id != DIVERGENCE_LEDGER_RULE_ID {
            return Err(ShadowError::invalid_field(
                "divergence_ledger.rule_id",
                format!(
                    "expected {DIVERGENCE_LEDGER_RULE_ID:?}, got {:?}",
                    record.rule_id
                ),
            ));
        }
        let mut ledger = DivergenceLedger::new();
        for entry in &record.entries {
            ledger.record(entry.clone())?;
        }
        for row in &record.explanations {
            ledger.explain(&row.tape_id, &row.decision_id, row.reason, row.note.clone())?;
        }
        Ok(ledger)
    }
}

/// The rule a [`DivergenceLedgerRecord`] is written and read under.
///
/// A stored document states it, and [`DivergenceLedger::restore`] refuses any
/// other value rather than guessing that an older or newer shape means the same
/// thing (`GPT-AUTO-CHECK-8c-0013`: a persisted identity travels with its rule
/// id, and an implicit version reading is banned).
pub const DIVERGENCE_LEDGER_RULE_ID: &str = "divergence_ledger.v1";

/// One registered reason, keyed by the comparison it belongs to.
///
/// [`DivergenceExplanation`] deliberately has no `Deserialize` and no key; this
/// row is the wire form, and it is inert — owning one proves nothing, because
/// [`DivergenceLedger::restore`] hands it to [`DivergenceLedger::explain`],
/// which is where the blank note, the orphan and the identical-entry refusals
/// live.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplanationRow {
    /// Tape of the comparison this reason is registered for.
    tape_id: String,
    /// Decision of that comparison.
    decision_id: String,
    /// One of the four `IMP-80` §12 codes.
    reason: DivergenceReason,
    /// What the caller established, in their own words.
    note: String,
}

impl ExplanationRow {
    /// Tape of the comparison this reason is registered for.
    pub fn tape_id(&self) -> &str {
        &self.tape_id
    }

    /// Decision of that comparison.
    pub fn decision_id(&self) -> &str {
        &self.decision_id
    }

    /// The registered reason.
    pub const fn reason(&self) -> DivergenceReason {
        self.reason
    }

    /// The note registered with it.
    pub fn note(&self) -> &str {
        &self.note
    }
}

/// The durable shape of a [`DivergenceLedger`] (`IMP-80` §12 persistence).
///
/// It is the ledger's two books plus the rule they are written under, and
/// nothing derived: the unexplained list is recomputed by
/// [`DivergenceLedger::unexplained`] after a restore, so a document cannot
/// claim an acceptance its own contents contradict.
///
/// Unknown fields are refused on every level of the document, here and in
/// [`ShadowDivergence`], so a field this build does not understand is a refusal
/// rather than a silently dropped fact.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DivergenceLedgerRecord {
    /// Always [`DIVERGENCE_LEDGER_RULE_ID`] on a document this build wrote.
    rule_id: String,
    /// Every comparison filed, including the identical ones.
    entries: Vec<ShadowDivergence>,
    /// Every registered reason, keyed by its comparison.
    explanations: Vec<ExplanationRow>,
}

impl DivergenceLedgerRecord {
    /// The rule this document declares.
    pub fn rule_id(&self) -> &str {
        &self.rule_id
    }

    /// Every comparison the document files.
    pub fn entries(&self) -> &[ShadowDivergence] {
        &self.entries
    }

    /// Every reason the document registers.
    pub fn explanations(&self) -> &[ExplanationRow] {
        &self.explanations
    }
}

/// The `plan/S8.md` §G acceptance, as one call: *divergence 0 또는 사유 설명
/// 100%*.
///
/// [`Ok`] when every divergent comparison in `ledger` carries a registered
/// reason; otherwise the divergences that do not, so a report can name them
/// instead of stating a count.
///
/// This is the gate a shadow run is judged by, and it is **not**
/// [`ShadowTradeResult::promotion_eligible`]: that method answers a question
/// about one result's arm and knows nothing about the parity book. A consumer
/// that checks the arm alone can pass while the two engines disagree on
/// decisions nobody has explained.
///
/// # Errors
///
/// The unexplained divergences, in `(tape_id, decision_id)` order, when there
/// is at least one.
pub fn shadow_acceptance(ledger: &DivergenceLedger) -> Result<(), Vec<&ShadowDivergence>> {
    let unexplained = ledger.unexplained();
    if unexplained.is_empty() {
        Ok(())
    } else {
        Err(unexplained)
    }
}

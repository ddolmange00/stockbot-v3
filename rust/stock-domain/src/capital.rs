//! Capital: authoring policy vs runtime request (`STRATEGY.md` §3-5, IN-0012 P0-3).
//!
//! A `strategy.toml` declares **how** to size — which risk budget, which tranche
//! ladder, which loss definition. It cannot declare the loss *amount*, because
//! that depends on the entry price, the invalidation geometry, the quantity and
//! the account state, all of which exist only per scenario instance. So:
//!
//! * [`CapitalPolicy`] — authoring / IR. Typed references only, no money.
//! * [`CapitalRequest`] — runtime instance, bound to a scenario revision, with a
//!   [`CapitalRequestBody`] that carries concrete amounts.
//!
//! `RISK_BASED` still cannot exist without a loss definition, and `TARGET_WEIGHT`
//! still carries no R-unit fields: an ACCUMULATE plan with `price_stop: NONE`
//! must not be forced to invent a stop just to be sized.

use crate::error::DomainError;
use crate::numeric::{Money, Qty};
use crate::scenario::Horizon;

fn require_ref(field: &str, value: &str) -> Result<String, DomainError> {
    if value.trim().is_empty() {
        return Err(DomainError::MissingField(field.to_string()));
    }
    Ok(value.to_string())
}

// --------------------------------------------------------------- authoring

/// How a strategy package declares sizing. References only — never an amount.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", deny_unknown_fields, try_from = "CapitalPolicyWire")]
pub enum CapitalPolicy {
    /// Size from a risk budget and a loss definition resolved at runtime.
    #[serde(rename = "RISK_BASED")]
    RiskBased {
        /// Reference into the risk-budget policy library.
        risk_budget_policy_ref: String,
        /// Reference into the tranche/ladder policy library.
        tranche_policy_ref: String,
        /// Reference to the loss definition (structure, formula) to apply.
        loss_definition_ref: String,
    },
    /// Accumulate toward a portfolio weight.
    #[serde(rename = "TARGET_WEIGHT")]
    TargetWeight {
        /// Target weight in basis points of account NAV.
        target_weight_bps: u32,
        /// Reference into the accumulation plan library.
        accumulation_plan_ref: String,
    },
    /// Deploy a fixed notional defined by policy.
    #[serde(rename = "FIXED_NOTIONAL")]
    FixedNotional {
        /// Reference into the notional policy library.
        notional_policy_ref: String,
    },
}

/// Untrusted shape of [`CapitalPolicy`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum CapitalPolicyWire {
    #[serde(rename = "RISK_BASED")]
    RiskBased {
        risk_budget_policy_ref: String,
        tranche_policy_ref: String,
        loss_definition_ref: String,
    },
    #[serde(rename = "TARGET_WEIGHT")]
    TargetWeight {
        target_weight_bps: u32,
        accumulation_plan_ref: String,
    },
    #[serde(rename = "FIXED_NOTIONAL")]
    FixedNotional { notional_policy_ref: String },
}

impl TryFrom<CapitalPolicyWire> for CapitalPolicy {
    type Error = DomainError;

    fn try_from(wire: CapitalPolicyWire) -> Result<Self, Self::Error> {
        match wire {
            CapitalPolicyWire::RiskBased {
                risk_budget_policy_ref,
                tranche_policy_ref,
                loss_definition_ref,
            } => CapitalPolicy::risk_based(
                &risk_budget_policy_ref,
                &tranche_policy_ref,
                &loss_definition_ref,
            ),
            CapitalPolicyWire::TargetWeight {
                target_weight_bps,
                accumulation_plan_ref,
            } => CapitalPolicy::target_weight(target_weight_bps, &accumulation_plan_ref),
            CapitalPolicyWire::FixedNotional {
                notional_policy_ref,
            } => CapitalPolicy::fixed_notional(&notional_policy_ref),
        }
    }
}

impl CapitalPolicy {
    /// A blank reference is [`DomainError::MissingField`]: an unresolved policy
    /// reference must fail to compile rather than resolve to a default later.
    pub fn risk_based(
        risk_budget_policy_ref: &str,
        tranche_policy_ref: &str,
        loss_definition_ref: &str,
    ) -> Result<CapitalPolicy, DomainError> {
        Ok(CapitalPolicy::RiskBased {
            risk_budget_policy_ref: require_ref(
                "capital_policy.risk_budget_policy_ref",
                risk_budget_policy_ref,
            )?,
            tranche_policy_ref: require_ref(
                "capital_policy.tranche_policy_ref",
                tranche_policy_ref,
            )?,
            loss_definition_ref: require_ref(
                "capital_policy.loss_definition_ref",
                loss_definition_ref,
            )?,
        })
    }

    /// Accumulation toward `target_weight_bps`.
    pub fn target_weight(
        target_weight_bps: u32,
        accumulation_plan_ref: &str,
    ) -> Result<CapitalPolicy, DomainError> {
        Ok(CapitalPolicy::TargetWeight {
            target_weight_bps,
            accumulation_plan_ref: require_ref(
                "capital_policy.accumulation_plan_ref",
                accumulation_plan_ref,
            )?,
        })
    }

    /// Fixed notional defined by policy.
    pub fn fixed_notional(notional_policy_ref: &str) -> Result<CapitalPolicy, DomainError> {
        Ok(CapitalPolicy::FixedNotional {
            notional_policy_ref: require_ref(
                "capital_policy.notional_policy_ref",
                notional_policy_ref,
            )?,
        })
    }

    /// Contract string for the union tag.
    pub const fn kind_code(&self) -> &'static str {
        match self {
            CapitalPolicy::RiskBased { .. } => "RISK_BASED",
            CapitalPolicy::TargetWeight { .. } => "TARGET_WEIGHT",
            CapitalPolicy::FixedNotional { .. } => "FIXED_NOTIONAL",
        }
    }
}

// ----------------------------------------------------------------- runtime

/// The concrete amounts a runtime instance asks the account Capital Brain for.
///
/// Every path into a value goes through [`CapitalRequestBody::validate`]:
/// the constructor, `serde` (via [`CapitalRequestBodyWire`]) and
/// [`CapitalRequest::new`]. A body that reaches storage or IPC therefore
/// satisfies the same invariants as one built in process (IN-0012 P0-3,
/// IN-0023, GPT-AUTO-CHECK-0001).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", deny_unknown_fields, try_from = "CapitalRequestBodyWire")]
pub enum CapitalRequestBody {
    /// Size from the money lost at invalidation (1R budget).
    #[serde(rename = "RISK_BASED")]
    RiskBased {
        /// Money lost if the invalidation triggers. Mandatory.
        loss_at_invalidation: Money,
        /// How many tranches the plan declares up front.
        planned_tranches: u8,
    },
    /// Progress toward a portfolio weight.
    #[serde(rename = "TARGET_WEIGHT")]
    TargetWeight {
        /// Target weight in basis points of account NAV.
        target_weight_bps: u32,
        /// Accumulation plan this instance follows.
        accumulation_plan: String,
        /// Basis points still to acquire.
        remaining_bps: u32,
        /// Quantity already working but not yet filled.
        pending_qty: Qty,
    },
    /// Fixed notional amount.
    #[serde(rename = "FIXED_NOTIONAL")]
    FixedNotional {
        /// Notional to deploy.
        notional: Money,
    },
}

/// Untrusted shape of [`CapitalRequestBody`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum CapitalRequestBodyWire {
    #[serde(rename = "RISK_BASED")]
    RiskBased {
        loss_at_invalidation: Money,
        planned_tranches: u8,
    },
    #[serde(rename = "TARGET_WEIGHT")]
    TargetWeight {
        target_weight_bps: u32,
        accumulation_plan: String,
        remaining_bps: u32,
        pending_qty: Qty,
    },
    #[serde(rename = "FIXED_NOTIONAL")]
    FixedNotional { notional: Money },
}

impl TryFrom<CapitalRequestBodyWire> for CapitalRequestBody {
    type Error = DomainError;

    fn try_from(wire: CapitalRequestBodyWire) -> Result<Self, Self::Error> {
        let body = match wire {
            CapitalRequestBodyWire::RiskBased {
                loss_at_invalidation,
                planned_tranches,
            } => CapitalRequestBody::RiskBased {
                loss_at_invalidation,
                planned_tranches,
            },
            CapitalRequestBodyWire::TargetWeight {
                target_weight_bps,
                accumulation_plan,
                remaining_bps,
                pending_qty,
            } => CapitalRequestBody::TargetWeight {
                target_weight_bps,
                accumulation_plan,
                remaining_bps,
                pending_qty,
            },
            CapitalRequestBodyWire::FixedNotional { notional } => {
                CapitalRequestBody::FixedNotional { notional }
            }
        };
        body.validate()?;
        Ok(body)
    }
}

fn positive_money(field: &str, amount: Money) -> Result<(), DomainError> {
    if amount.raw() <= 0 {
        return Err(DomainError::InvalidField {
            field: field.to_string(),
            reason: "must be positive".to_string(),
        });
    }
    Ok(())
}

impl CapitalRequestBody {
    /// Checks the per-mode invariants. Called by every constructor path.
    ///
    /// * `RISK_BASED`: `planned_tranches >= 1` ([`DomainError::InvalidTranches`])
    ///   and `loss_at_invalidation > 0` — it is the 1R denominator, so zero or
    ///   negative would size to infinity or credit the account.
    /// * `TARGET_WEIGHT`: non-blank `accumulation_plan`, `remaining_bps <=
    ///   target_weight_bps`, `pending_qty >= 0`.
    /// * `FIXED_NOTIONAL`: `notional > 0`.
    pub fn validate(&self) -> Result<(), DomainError> {
        match self {
            CapitalRequestBody::RiskBased {
                loss_at_invalidation,
                planned_tranches,
            } => {
                if *planned_tranches == 0 {
                    return Err(DomainError::InvalidTranches);
                }
                positive_money(
                    "capital_request.body.loss_at_invalidation",
                    *loss_at_invalidation,
                )
            }
            CapitalRequestBody::TargetWeight {
                target_weight_bps,
                accumulation_plan,
                remaining_bps,
                pending_qty,
            } => {
                require_ref("capital_request.body.accumulation_plan", accumulation_plan)?;
                if remaining_bps > target_weight_bps {
                    return Err(DomainError::InvalidField {
                        field: "capital_request.body.remaining_bps".to_string(),
                        reason: "must not exceed target_weight_bps".to_string(),
                    });
                }
                non_negative_money("capital_request.body.pending_qty", *pending_qty).map(|_| ())
            }
            CapitalRequestBody::FixedNotional { notional } => {
                positive_money("capital_request.body.notional", *notional)
            }
        }
    }

    /// Builds a `RISK_BASED` body.
    ///
    /// `None` is [`DomainError::MissingLossDefinition`]: a risk-based size with
    /// no loss definition has no denominator, so it must fail rather than
    /// default to "zero risk". `planned_tranches == 0` is
    /// [`DomainError::InvalidTranches`]: a plan that can never place a tranche
    /// is a declaration error, not a zero-size position.
    pub fn risk_based(
        loss_at_invalidation: Option<Money>,
        planned_tranches: u8,
    ) -> Result<CapitalRequestBody, DomainError> {
        let loss_at_invalidation =
            loss_at_invalidation.ok_or(DomainError::MissingLossDefinition)?;
        let body = CapitalRequestBody::RiskBased {
            loss_at_invalidation,
            planned_tranches,
        };
        body.validate()?;
        Ok(body)
    }

    /// Contract string for the union tag.
    pub const fn kind_code(&self) -> &'static str {
        match self {
            CapitalRequestBody::RiskBased { .. } => "RISK_BASED",
            CapitalRequestBody::TargetWeight { .. } => "TARGET_WEIGHT",
            CapitalRequestBody::FixedNotional { .. } => "FIXED_NOTIONAL",
        }
    }
}

/// One runtime capital request, pinned to the judgement that produced it.
///
/// `STRATEGY.md:140` lists what the request declares: sizing mode, planned
/// tranches, invalidation, loss-at-invalidation, horizon, capital occupancy and
/// exposure. Mode / tranches / loss live in [`CapitalRequestBody`]; horizon,
/// occupancy and exposure are common to every mode and live here. The
/// invalidation itself is **not** copied — `scenario_id` + `scenario_revision`
/// name an immutable revision that already owns the invalidation clauses, and a
/// second copy could disagree with it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CapitalRequestWire")]
pub struct CapitalRequest {
    /// Scenario this request belongs to.
    pub scenario_id: String,
    /// Immutable revision of that scenario. Together with `scenario_id` this is
    /// the invalidation reference.
    pub scenario_revision: u32,
    /// How long the capital is expected to be occupied.
    pub horizon: Horizon,
    /// Capital occupancy being asked for.
    pub requested_capital: Money,
    /// Market exposure the position would carry.
    pub exposure_notional: Money,
    /// Concrete amounts for the chosen sizing mode.
    pub body: CapitalRequestBody,
}

/// Untrusted shape of [`CapitalRequest`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CapitalRequestWire {
    scenario_id: String,
    scenario_revision: u32,
    horizon: Horizon,
    requested_capital: Money,
    exposure_notional: Money,
    body: CapitalRequestBody,
}

impl TryFrom<CapitalRequestWire> for CapitalRequest {
    type Error = DomainError;

    fn try_from(wire: CapitalRequestWire) -> Result<Self, Self::Error> {
        CapitalRequest::new(
            wire.scenario_id,
            wire.scenario_revision,
            wire.horizon,
            wire.requested_capital,
            wire.exposure_notional,
            wire.body,
        )
    }
}

fn non_negative_money(field: &str, amount: Money) -> Result<Money, DomainError> {
    if amount.raw() < 0 {
        return Err(DomainError::InvalidField {
            field: field.to_string(),
            reason: "must not be negative".to_string(),
        });
    }
    Ok(amount)
}

impl CapitalRequest {
    /// Builds a request bound to a scenario revision.
    ///
    /// Occupancy and exposure may be zero (a starter tranche that only reserves)
    /// but never negative — a negative occupancy would credit the account.
    pub fn new(
        scenario_id: String,
        scenario_revision: u32,
        horizon: Horizon,
        requested_capital: Money,
        exposure_notional: Money,
        body: CapitalRequestBody,
    ) -> Result<CapitalRequest, DomainError> {
        body.validate()?;
        Ok(CapitalRequest {
            scenario_id: require_ref("capital_request.scenario_id", &scenario_id)?,
            scenario_revision,
            horizon,
            requested_capital: non_negative_money(
                "capital_request.requested_capital",
                requested_capital,
            )?,
            exposure_notional: non_negative_money(
                "capital_request.exposure_notional",
                exposure_notional,
            )?,
            body,
        })
    }

    /// Contract string for the body's union tag.
    pub const fn kind_code(&self) -> &'static str {
        self.body.kind_code()
    }
}

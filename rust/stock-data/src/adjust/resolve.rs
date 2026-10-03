//! Layer 2 — from the raw rows a view may read to one price factor per action.
//!
//! Resolution runs **at view time, for one `as_of`** ([`resolve_actions`]), so
//! a factor exists in a past view only if the rows it is built from were
//! knowable then. The steps, each deterministic:
//!
//! 1. **Visible** — rows whose [`Knowable`](super::action::Knowable) the
//!    [`AsOf`] admits (`ReplayMode` decides whether our receipt counts too).
//! 2. **Corrections** — a visible row that a visible row `supersedes` is gone.
//! 3. **Same action** — rows of one instrument and kind family whose anchor
//!    dates (ex-date, else record date) lie within
//!    [`ResolveConfig::match_window_days`] of the cluster's first anchor are one
//!    action. A row without any date joins the only cluster of its family, or
//!    stays unplaced.
//! 4. **Within a source, newest wins** — a later filing of the same source is a
//!    correction (DART `[기재정정]`, a changed KSD row), not a second opinion:
//!    the latest by (public instant, revision, receipt, row id) is kept.
//! 5. **Across sources, field by field** — every field is taken from whichever
//!    sources state it. Two sources that both state a field must agree: dates
//!    exactly, cash exactly, ratios within [`ResolveConfig::equivalence_ppm`] of
//!    each other's price factor (IMP-50 §15 *EquivalentWithinTolerance*; the
//!    statement of the lexicographically first source is used then, a tie-break
//!    among equivalent values, not an authority). Anything else is
//!    [`FactorStatus::Conflicted`] and **no factor is produced** — no winner is
//!    picked (IMP-50 §15 *MaterialConflict*, `UNKNOWN-PROVIDER-AUTHORITY-KR-CA`).
//! 6. **Factor by kind** — see [`FactorStatus`] and `price_factor` below.
//!
//! The price factor multiplies prices **before** `ex_date` onto the basis that
//! trades from `ex_date` on. The holder's quantity entitlement is not computed
//! here at all: that number is the account layer's (layer 4), and a type that
//! carried it next to the price factor would invite applying both to one thing.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;

use crate::adjust::action::{AsOf, RawAction};
use crate::adjust::ratio::Ratio;
use crate::error::KernelError;

/// Version of the resolution rule (bump on any change of a step above).
pub const RESOLVE_RULE: &str = "ca-resolve.2026-10-03.1";

/// Resolution parameters — priors fixed by [`RESOLVE_RULE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveConfig {
    /// Anchor dates this close are one action (calendar days).
    pub match_window_days: i32,
    /// Two price factors this close (parts per million) are equivalent. 1 %:
    /// a KR bonus issue stated per share (0.5) and by issued count (treasury
    /// shares get none) differ by about the treasury fraction.
    pub equivalence_ppm: u128,
}

impl Default for ResolveConfig {
    fn default() -> Self {
        ResolveConfig {
            match_window_days: 20,
            equivalence_ppm: 10_000,
        }
    }
}

/// What resolution concluded for one action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FactorStatus {
    /// Two or more sources, no field in disagreement. `within_tolerance` =
    /// their ratios were equivalent but not identical.
    Agreed {
        /// The ratios differed inside the tolerance.
        within_tolerance: bool,
    },
    /// One source.
    SingleSource,
    /// Sources disagree on these fields; no factor.
    Conflicted {
        /// Field names (`ex_date`, `record_date`, `ratio`, `cash`, `quality`).
        fields: Vec<String>,
    },
    /// A term the factor needs is absent; no factor.
    Missing {
        /// What is absent.
        reason: String,
    },
    /// The kind has a price effect this build does not compute; no factor.
    Unsupported {
        /// Why.
        reason: String,
    },
    /// The kind moves no price series of this instrument.
    NotApplicable {
        /// Why.
        reason: String,
    },
}

impl FactorStatus {
    /// Stable code.
    pub fn code(&self) -> &'static str {
        match self {
            FactorStatus::Agreed { .. } => "AGREED",
            FactorStatus::SingleSource => "SINGLE_SOURCE",
            FactorStatus::Conflicted { .. } => "CONFLICTED",
            FactorStatus::Missing { .. } => "MISSING",
            FactorStatus::Unsupported { .. } => "UNSUPPORTED",
            FactorStatus::NotApplicable { .. } => "NOT_APPLICABLE",
        }
    }

    /// Whether a factor was produced.
    pub fn has_factor(&self) -> bool {
        matches!(
            self,
            FactorStatus::Agreed { .. } | FactorStatus::SingleSource
        )
    }

    /// Whether the action changes the price basis without a factor to undo it
    /// — a cut in any series that spans its ex-date.
    pub fn breaks_basis(&self) -> bool {
        matches!(
            self,
            FactorStatus::Conflicted { .. }
                | FactorStatus::Missing { .. }
                | FactorStatus::Unsupported { .. }
        )
    }
}

/// The last raw-basis close before an ex-date (a rights factor's input).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CumClose {
    /// Session date of the bar.
    pub date: i32,
    /// Close, raw ticks.
    pub raw: i64,
    /// Decimal places.
    pub scale: u8,
}

/// One action after resolution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedAction {
    /// Canonical instrument id.
    pub instrument_id: String,
    /// Kind (for the split family, the direction the ratio states).
    pub kind: CorporateActionKind,
    /// First session on the new basis.
    pub ex_date: Option<i32>,
    /// `ex_date` was derived from the record date (KR 권리락 rule: the session
    /// before the record date), not stated by a source.
    pub ex_date_derived: bool,
    /// Record date, if stated.
    pub record_date: Option<i32>,
    /// Multiplier for prices before `ex_date`.
    pub price_factor: Option<Ratio>,
    /// Outcome.
    pub status: FactorStatus,
    /// Distinct sources that contributed, sorted.
    pub sources: Vec<String>,
    /// Contributing rows `(action_row_id, revision)`, sorted.
    pub rows: Vec<(String, u32)>,
    /// The close a rights factor was computed from.
    pub cum_close: Option<CumClose>,
}

impl ResolvedAction {
    /// The date the action is placed by in a view: its ex-date, else its
    /// record date.
    pub fn anchor(&self) -> Option<i32> {
        self.ex_date.or(self.record_date)
    }
}

/// Kind family: a source may call one par-value change a split and another a
/// reverse split by mistake; the ratio says which. Every other kind is its own
/// family.
fn family(kind: CorporateActionKind) -> &'static str {
    match kind {
        CorporateActionKind::Split | CorporateActionKind::ReverseSplit => "SPLIT_FAMILY",
        other => other.code(),
    }
}

fn currency_of(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    }
}

/// Newest-first ordering key inside one source.
fn newness(row: &RawAction) -> (i64, u32, i64, &str) {
    (
        row.knowable.order_key(),
        row.revision,
        row.ingested_at_ns,
        row.action_row_id.as_str(),
    )
}

/// The largest session strictly before `day`, when the calendar is known to
/// reach `day` (otherwise an unseen later session could be the answer).
pub fn previous_session(sessions: &[i32], day: i32) -> Option<i32> {
    if sessions.last().is_none_or(|last| *last < day) {
        return None;
    }
    let index = sessions.partition_point(|s| *s < day);
    index.checked_sub(1).map(|i| sessions[i])
}

/// Resolves every action of `rows` that `as_of` can read.
///
/// `sessions` = sorted market dates (the KR ex-date derivation needs the
/// session before a record date); `cum_close(ex_date)` = the last raw-basis
/// close strictly before `ex_date`, for rights factors. Output order:
/// instrument, anchor date, kind code.
pub fn resolve_actions(
    rows: &[RawAction],
    as_of: &AsOf,
    sessions: &[i32],
    cum_close: &dyn Fn(&str, i32) -> Option<CumClose>,
    config: &ResolveConfig,
) -> Result<Vec<ResolvedAction>, KernelError> {
    let visible: Vec<&RawAction> = rows
        .iter()
        .filter(|row| as_of.knows(row.knowable, row.ingested_at_ns))
        .collect();
    let superseded: BTreeSet<&str> = visible
        .iter()
        .filter_map(|row| row.supersedes.as_deref())
        .collect();
    let mut buckets: BTreeMap<(&str, &'static str), Vec<&RawAction>> = BTreeMap::new();
    for row in visible {
        if superseded.contains(row.action_row_id.as_str()) {
            continue;
        }
        buckets
            .entry((row.instrument_id.as_str(), family(row.kind)))
            .or_default()
            .push(row);
    }

    let mut out = Vec::new();
    for rows in buckets.into_values() {
        for cluster in clusters(rows, config.match_window_days) {
            out.push(merge(&cluster, sessions, cum_close, config)?);
        }
    }
    out.sort_by(|a, b| {
        (a.instrument_id.as_str(), a.anchor(), a.kind.code()).cmp(&(
            b.instrument_id.as_str(),
            b.anchor(),
            b.kind.code(),
        ))
    });
    Ok(out)
}

/// Step 3: one bucket → clusters of one action each.
fn clusters(rows: Vec<&RawAction>, window: i32) -> Vec<Vec<&RawAction>> {
    let (mut dated, undated): (Vec<&RawAction>, Vec<&RawAction>) =
        rows.into_iter().partition(|row| row.anchor().is_some());
    dated.sort_by(|a, b| (a.anchor(), newness(a)).cmp(&(b.anchor(), newness(b))));
    let mut out: Vec<(i32, Vec<&RawAction>)> = Vec::new();
    for row in dated {
        let anchor = row.anchor().unwrap_or(i32::MIN);
        match out.last_mut() {
            Some((first, members)) if anchor - *first <= window => members.push(row),
            _ => out.push((anchor, vec![row])),
        }
    }
    let mut out: Vec<Vec<&RawAction>> = out.into_iter().map(|(_, members)| members).collect();
    if !undated.is_empty() {
        if out.len() == 1 {
            out[0].extend(undated);
        } else {
            // No date and no single action to belong to: kept as its own
            // (unplaceable) action so it is reported, never dropped.
            out.push(undated);
        }
    }
    out
}

/// Step 4 + 5 + 6 for one cluster.
fn merge(
    cluster: &[&RawAction],
    sessions: &[i32],
    cum_close: &dyn Fn(&str, i32) -> Option<CumClose>,
    config: &ResolveConfig,
) -> Result<ResolvedAction, KernelError> {
    // Step 4: newest per source.
    let mut by_source: BTreeMap<&str, &RawAction> = BTreeMap::new();
    for row in cluster {
        let keep = by_source
            .get(row.source_id.as_str())
            .is_none_or(|held| newness(row) > newness(held));
        if keep {
            by_source.insert(row.source_id.as_str(), row);
        }
    }
    let members: Vec<&RawAction> = by_source.values().copied().collect();
    let first = members[0];
    let instrument_id = first.instrument_id.clone();
    let market = first.market()?;

    // Step 5: field by field.
    let mut conflicts: Vec<String> = Vec::new();
    let ex_date = agree(
        members.iter().filter_map(|row| row.ex_date),
        "ex_date",
        &mut conflicts,
    );
    let record_date = agree(
        members.iter().filter_map(|row| row.record_date),
        "record_date",
        &mut conflicts,
    );
    let mut ratio: Option<Ratio> = None;
    let mut within_tolerance = false;
    for row in &members {
        let Some(stated) = row.ratio else { continue };
        match ratio {
            None => ratio = Some(stated),
            Some(held) => {
                let ppm = held.rel_diff_ppm(stated)?;
                if ppm > config.equivalence_ppm {
                    push_once(&mut conflicts, "ratio");
                } else if ppm > 0 {
                    within_tolerance = true;
                }
            }
        }
    }
    let mut cash: Option<(i128, u8, &str)> = None;
    for row in &members {
        let Some(stated) = &row.cash else { continue };
        match cash {
            None => {
                cash = Some((
                    i128::from(stated.raw),
                    stated.scale,
                    stated.currency.as_str(),
                ))
            }
            Some((raw, scale, currency)) => {
                let top = scale.max(stated.scale);
                let a = raw * 10i128.pow(u32::from(top - scale));
                let b = i128::from(stated.raw) * 10i128.pow(u32::from(top - stated.scale));
                if a != b || currency != stated.currency {
                    push_once(&mut conflicts, "cash");
                }
            }
        }
    }
    if members.iter().any(|row| row.quality == Quality::Conflicted) {
        push_once(&mut conflicts, "quality");
    }

    let mut kind = first.kind;
    if family(kind) == "SPLIT_FAMILY"
        && let Some(stated) = ratio
    {
        kind = if stated.num() >= stated.den() {
            CorporateActionKind::Split
        } else {
            CorporateActionKind::ReverseSplit
        };
    }

    // The KR ex-rights day is the session before the record date (T+2).
    let mut ex_date_derived = false;
    let ex_date = match ex_date {
        Some(day) => Some(day),
        None if market == MarketId::Kr
            && matches!(
                kind,
                CorporateActionKind::BonusIssue | CorporateActionKind::Rights
            ) =>
        {
            let derived = record_date.and_then(|day| previous_session(sessions, day));
            ex_date_derived = derived.is_some();
            derived
        }
        None => None,
    };

    let mut sources: Vec<String> = members.iter().map(|row| row.source_id.clone()).collect();
    sources.sort();
    sources.dedup();
    let mut contributing: Vec<(String, u32)> = members
        .iter()
        .map(|row| (row.action_row_id.clone(), row.revision))
        .collect();
    contributing.sort();

    // Step 6.
    let mut cum = None;
    let (price_factor, status) = match kind {
        CorporateActionKind::Dividend => (
            None,
            FactorStatus::NotApplicable {
                reason: "the price basis is capital-adjusted only: a cash distribution is a \
                         price move on it, not a re-basing (a dividend factor policy is not \
                         frozen — UNKNOWN-DIVIDEND-FACTOR-POLICY)"
                    .to_string(),
            },
        ),
        CorporateActionKind::Merger => (
            None,
            FactorStatus::NotApplicable {
                reason: "a merger converts the absorbed company's shares (account layer, \
                         delisting exit valuation); it re-bases no surviving price series"
                    .to_string(),
            },
        ),
        CorporateActionKind::Rename => (
            None,
            FactorStatus::NotApplicable {
                reason: "a name change moves no price".to_string(),
            },
        ),
        CorporateActionKind::Delist => (
            None,
            FactorStatus::NotApplicable {
                reason: "a delisting ends the series; its exit valuation is the account \
                         layer's"
                    .to_string(),
            },
        ),
        _ if !conflicts.is_empty() => (
            None,
            FactorStatus::Conflicted {
                fields: conflicts.clone(),
            },
        ),
        _ if ex_date.is_none() => (
            None,
            FactorStatus::Missing {
                reason: if record_date.is_some() {
                    "no ex-date stated, and the session before the record date is not on \
                     the calendar"
                        .to_string()
                } else {
                    "no effective date stated".to_string()
                },
            },
        ),
        CorporateActionKind::Split
        | CorporateActionKind::ReverseSplit
        | CorporateActionKind::BonusIssue
        | CorporateActionKind::CapitalReduction => match ratio {
            Some(stated) => (Some(stated.recip()), ok_status(&sources, within_tolerance)),
            None => (
                None,
                FactorStatus::Missing {
                    reason: "issuer share ratio not stated".to_string(),
                },
            ),
        },
        CorporateActionKind::Spinoff => match ratio {
            Some(stated) => (Some(stated), ok_status(&sources, within_tolerance)),
            None => (
                None,
                FactorStatus::Unsupported {
                    reason: "retained-value ratio (분할비율) not stated — the re-listing \
                             reference price cannot be reconstructed"
                        .to_string(),
                },
            ),
        },
        CorporateActionKind::Rights => {
            let ex = ex_date.unwrap_or(i32::MIN);
            match (ratio, cash, cum_close(&instrument_id, ex)) {
                (Some(stated), Some((price, price_scale, currency)), Some(close))
                    if currency == currency_of(market) && stated.num() > stated.den() =>
                {
                    cum = Some(close);
                    (
                        Some(rights_factor(stated, price, price_scale, close)?),
                        ok_status(&sources, within_tolerance),
                    )
                }
                (None, _, _) => (
                    None,
                    FactorStatus::Missing {
                        reason: "rights issue share ratio not stated".to_string(),
                    },
                ),
                (_, None, _) => (
                    None,
                    FactorStatus::Missing {
                        reason: "rights issue price not stated".to_string(),
                    },
                ),
                (_, _, None) => (
                    None,
                    FactorStatus::Missing {
                        reason: "no raw-basis close before the ex-date".to_string(),
                    },
                ),
                _ => (
                    None,
                    FactorStatus::Missing {
                        reason: "rights terms are not a share-adding issue in the market \
                                 currency"
                            .to_string(),
                    },
                ),
            }
        }
    };

    Ok(ResolvedAction {
        instrument_id,
        kind,
        ex_date,
        ex_date_derived,
        record_date,
        price_factor,
        status,
        sources,
        rows: contributing,
        cum_close: cum,
    })
}

fn ok_status(sources: &[String], within_tolerance: bool) -> FactorStatus {
    if sources.len() > 1 {
        FactorStatus::Agreed { within_tolerance }
    } else {
        FactorStatus::SingleSource
    }
}

fn push_once(conflicts: &mut Vec<String>, field: &str) {
    if !conflicts.iter().any(|known| known == field) {
        conflicts.push(field.to_string());
    }
}

/// The one value every stating source gives, or a conflict on `field`.
fn agree(
    values: impl Iterator<Item = i32>,
    field: &str,
    conflicts: &mut Vec<String>,
) -> Option<i32> {
    let distinct: BTreeSet<i32> = values.collect();
    if distinct.len() > 1 {
        push_once(conflicts, field);
    }
    distinct.first().copied()
}

/// Theoretical ex-rights price over the cum close (KRX 권리락 기준가):
/// `(C·N + P·n) / (C·(N + n))` with `ratio = (N + n) / N`, i.e.
/// `(C·den + P·(num − den)) / (C·num)`.
fn rights_factor(
    ratio: Ratio,
    price_raw: i128,
    price_scale: u8,
    close: CumClose,
) -> Result<Ratio, KernelError> {
    let top = price_scale.max(close.scale);
    let p = price_raw
        .checked_mul(10i128.pow(u32::from(top - price_scale)))
        .ok_or(KernelError::Overflow)?;
    let c = i128::from(close.raw)
        .checked_mul(10i128.pow(u32::from(top - close.scale)))
        .ok_or(KernelError::Overflow)?;
    let numerator = c
        .checked_mul(ratio.den())
        .and_then(|v| {
            p.checked_mul(ratio.num() - ratio.den())
                .and_then(|w| v.checked_add(w))
        })
        .ok_or(KernelError::Overflow)?;
    let denominator = c.checked_mul(ratio.num()).ok_or(KernelError::Overflow)?;
    Ratio::new(numerator, denominator)
}

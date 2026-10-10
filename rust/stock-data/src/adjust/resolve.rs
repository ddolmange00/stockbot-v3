//! Layer 2 — from the raw rows a view may read to one price factor per action.
//!
//! Resolution runs **at view time, for one `as_of`** ([`resolve_actions`]), so
//! a factor exists in a past view only if the rows it is built from were
//! knowable then. The steps, each deterministic:
//!
//! 1. **Visible** — rows whose [`Knowable`](super::action::Knowable) the
//!    [`AsOf`] admits (`ReplayMode` decides whether our receipt counts too).
//! 2. **Corrections** — a visible row that a visible row `supersedes` is gone.
//!    **A fact-check holds its event** (owner 2026-10-10: a fact-checked
//!    statement, with its filing or notice, is not reverted by a provider): a
//!    visible `fact_check` row ([`FACT_CHECK_SOURCE`]) sets aside every visible
//!    row of another source that restates the same event — same instrument,
//!    an anchor (ex-date or record date) within
//!    [`ResolveConfig::match_window_days`] of the fact-check's or of the row it
//!    corrected, and either (a) the fact-check's own kind family, whatever
//!    terms it states (the fact-check is that event's authority — a re-issue
//!    there would otherwise make the action `Conflicted`, no factor), or (b)
//!    the family of the row it corrected with that row's terms (the same
//!    mis-typed statement re-issued under a new id: Massive's DD `SPLIT
//!    239/100` beside the fact-checked `SPINOFF` would otherwise stack a
//!    second factor). A cash distribution is held only with the same amount
//!    (two real dividends can fall within the window). The rows set aside are
//!    listed on the fact-check's action ([`ResolvedAction::held`]).
//! 3. **Same action** — rows of one instrument and kind family whose anchor
//!    dates (ex-date, else record date) lie within
//!    [`ResolveConfig::match_window_days`] of the cluster's first anchor are one
//!    action, and so are rows stating the same record date (a KR re-listing
//!    comes weeks after its record date: a row received before the list date
//!    was out is anchored by the record date, a later one by the ex-date).
//!    **Two events of one family within the window** (WIMI 2025: a 2:1 split on
//!    04-03 and a 1:20 consolidation on 04-14, both stated by Massive and by
//!    Tiingo): a cluster in which one source states two different ex-dates with
//!    ratios that are not equivalent is split into one action per (ex-date, ratio)
//!    — the other sources' rows join the action whose ex-date and ratio they state.
//!    A source restating one event under another ex-date with the **same** ratio (a
//!    re-issue under a new id) stays one action, conflicted on the ex-date as
//!    before ([`split_distinct_events`]).
//!    A row without any date (DART 유상증자결정 states neither an
//!    ex-date nor a record date) joins the one cluster whose anchors lie within
//!    [`ResolveConfig::undated_window_days`] of the day the row became public;
//!    with no such cluster, or more than one, it stays its own unplaced action
//!    (never attached by guess). US only: a stock-dividend cluster and a
//!    split-family cluster stating a common ex-date with no source in common
//!    are one action (one distribution, typed differently by two sources).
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
//!    A record-date disagreement is material only when the ex-date has to be
//!    derived from the record date; when a source states the ex-date the
//!    factor does not use the record date, and the disagreement is kept in
//!    [`ResolvedAction::immaterial`] instead (a KR reduction: DART 감자기준일
//!    can be a Saturday where KSD names the session before).
//! 6. **Factor by kind** — see [`FactorStatus`] and `price_factor` below.
//!    Arithmetic on the stated terms that leaves the exact range is
//!    [`FactorStatus::OutOfRange`] (no factor), never an error for the series.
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

use crate::adjust::action::{AsOf, Knowable, RawAction};
use crate::adjust::ratio::Ratio;
use crate::error::KernelError;

/// Version of the resolution rule (bump on any change of a step above).
///
/// `2026-10-04.1`: step 6's out-of-range arithmetic is a status
/// (`OUT_OF_RANGE`), not an error for the whole series (DAT-13d).
/// `2026-10-04.2`: step 3 — a US stock-dividend cluster and a US split-family
/// cluster that state a common ex-date and share no source are one action (a
/// source that states only a split factor meets one that types the event a
/// stock dividend; see `join_us_share_distributions`).
/// `2026-10-11.3`: step 2 — a fact-check holds its event: a row of another
/// source restating it (a provider's re-issue under a new id) is set aside,
/// never a second factor and never a conflict that drops the fact-checked one.
/// `2026-10-11.4`: step 3 — two events of one family within the window that one
/// source states with different ex-dates and non-equivalent ratios are two
/// actions ([`split_distinct_events`]).
pub const RESOLVE_RULE: &str = "ca-resolve.2026-10-11.4";

/// The source id of a fact-checked statement (`commit_fact_check_actions`:
/// a filing or exchange notice behind every row).
pub const FACT_CHECK_SOURCE: &str = "fact_check";

/// Resolution parameters — priors fixed by [`RESOLVE_RULE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveConfig {
    /// Anchor dates this close are one action (calendar days).
    pub match_window_days: i32,
    /// Two price factors this close (parts per million) are equivalent. 1 %:
    /// a KR bonus issue stated per share (0.5) and by issued count (treasury
    /// shares get none) differ by about the treasury fraction.
    pub equivalence_ppm: u128,
    /// An undated row joins the one cluster whose anchors lie within this
    /// many calendar days of the day it became public (step 3). 120: a KR
    /// rights issue's last DART correction (the only filing DS005 details)
    /// came 29–52 days after the KSD record date for 80 % of the 157 KSD/DART
    /// pairs of the 2026-10-03 lake, and no row had two candidates.
    pub undated_window_days: i32,
}

impl Default for ResolveConfig {
    fn default() -> Self {
        ResolveConfig {
            match_window_days: 20,
            equivalence_ppm: 10_000,
            undated_window_days: 120,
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
    /// The stated terms give a factor (or a comparison of two statements)
    /// outside what exact fixed-point arithmetic holds
    /// (`KernelError::FactorOutOfRange`); no factor — never a clamped one.
    OutOfRange {
        /// The arithmetic that left the range.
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
            FactorStatus::OutOfRange { .. } => "OUT_OF_RANGE",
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
                | FactorStatus::OutOfRange { .. }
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
    /// Fields the sources disagree on that the factor does not use (a record
    /// date when an ex-date is stated) — reported, not blocking.
    pub immaterial: Vec<String>,
    /// Rows of other sources a fact-check of this action set aside (step 2),
    /// `(action_row_id, revision)`, sorted — empty for every other action.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<(String, u32)>,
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

/// Step 3, US only: one share distribution stated as a stock dividend by one
/// source and as a split by another is one action. Tiingo states only a
/// `splitFactor` (it cannot say "stock dividend"); Massive types the same
/// event `stock_dividend` (DFDV 11:10, 2025-10-23); a forward split is often
/// declared "in the form of a stock dividend". Both kinds' price factor is the
/// ratio's reciprocal, so applying both would apply it twice — one action
/// compares them instead (AGREED / CONFLICTED).
///
/// Joined only when a bonus-issue cluster and a split-family cluster of the
/// same US instrument **state a common ex-date** and **share no source**: a
/// source that types two rows differently says they are two events (Massive:
/// a 1:35 reverse split and an 1139:1000 stock dividend 18 days apart, US
/// lake 2026-10-04), and joining them would let "newest within a source"
/// drop one. KR keeps a bonus issue (무상증자) apart from a par-value change
/// (액면분할): there they are different events.
fn join_us_share_distributions(mut clusters: Vec<Vec<&RawAction>>) -> Vec<Vec<&RawAction>> {
    let mut index = 0;
    while index < clusters.len() {
        let cluster = &clusters[index];
        let first = cluster[0];
        let bonus = first.instrument_id.starts_with("US-")
            && cluster
                .iter()
                .all(|row| row.kind == CorporateActionKind::BonusIssue);
        if !bonus {
            index += 1;
            continue;
        }
        let dates: BTreeSet<i32> = cluster.iter().filter_map(|row| row.ex_date).collect();
        let sources: BTreeSet<&str> = cluster.iter().map(|row| row.source_id.as_str()).collect();
        let partner = clusters.iter().position(|other| {
            other[0].instrument_id == first.instrument_id
                && other.iter().all(|row| family(row.kind) == "SPLIT_FAMILY")
                && other
                    .iter()
                    .any(|row| row.ex_date.is_some_and(|day| dates.contains(&day)))
                && other
                    .iter()
                    .all(|row| !sources.contains(row.source_id.as_str()))
        });
        match partner {
            Some(found) => {
                let moved = clusters.remove(index);
                let target = if found > index { found - 1 } else { found };
                clusters[target].extend(moved);
                // `index` now holds the next cluster.
            }
            None => index += 1,
        }
    }
    clusters
}

/// Step 2, second half: what one fact-check row holds (module doc).
struct Hold<'a> {
    fact_check: &'a RawAction,
    /// The row it corrected (`supersedes`), when that row is in the ledger.
    corrected: Option<&'a RawAction>,
}

impl Hold<'_> {
    /// Whether `row` restates the held event.
    fn holds(&self, row: &RawAction, window: i32) -> bool {
        let checked = self.fact_check;
        if row.source_id == FACT_CHECK_SOURCE || row.instrument_id != checked.instrument_id {
            return false;
        }
        let dates = |r: &RawAction| [r.ex_date, r.record_date];
        let mut anchors: Vec<i32> = dates(checked).into_iter().flatten().collect();
        if let Some(corrected) = self.corrected {
            anchors.extend(dates(corrected).into_iter().flatten());
        }
        let near = dates(row)
            .into_iter()
            .flatten()
            .any(|day| anchors.iter().any(|anchor| (day - anchor).abs() <= window));
        if !near {
            return false;
        }
        let same_cash = |held: &RawAction| match (&row.cash, &held.cash) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        // (a) The fact-check's own family: its authority, whatever the terms —
        // a cash distribution only with the same amount.
        let own = family(row.kind) == family(checked.kind)
            && (row.kind != CorporateActionKind::Dividend || same_cash(checked));
        // (b) The corrected row's family, restating its terms.
        let restated = self.corrected.is_some_and(|corrected| {
            family(row.kind) == family(corrected.kind)
                && row.ratio == corrected.ratio
                && same_cash(corrected)
        });
        own || restated
    }
}

/// The holds of the visible, not superseded fact-check rows of `live`;
/// `rows` = the whole ledger (a corrected row's terms are a fact whatever
/// the instant).
fn fact_check_holds<'a>(live: &[&'a RawAction], rows: &'a [RawAction]) -> Vec<Hold<'a>> {
    live.iter()
        .filter(|row| row.source_id == FACT_CHECK_SOURCE)
        .map(|fact_check| Hold {
            fact_check,
            corrected: fact_check
                .supersedes
                .as_deref()
                .and_then(|id| rows.iter().find(|row| row.action_row_id == id)),
        })
        .collect()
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
    let live: Vec<&RawAction> = visible
        .into_iter()
        .filter(|row| !superseded.contains(row.action_row_id.as_str()))
        .collect();
    let holds = fact_check_holds(&live, rows);
    // Fact-check row id → the rows it set aside.
    let mut held: BTreeMap<&str, Vec<(String, u32)>> = BTreeMap::new();
    let mut buckets: BTreeMap<(&str, &'static str), Vec<&RawAction>> = BTreeMap::new();
    for row in live {
        if let Some(hold) = holds
            .iter()
            .find(|hold| hold.holds(row, config.match_window_days))
        {
            held.entry(hold.fact_check.action_row_id.as_str())
                .or_default()
                .push((row.action_row_id.clone(), row.revision));
            continue;
        }
        buckets
            .entry((row.instrument_id.as_str(), family(row.kind)))
            .or_default()
            .push(row);
    }

    let mut all = Vec::new();
    for rows in buckets.into_values() {
        all.extend(clusters(rows, config));
    }
    let mut out = Vec::new();
    for cluster in join_us_share_distributions(all) {
        let mut action = merge(&cluster, sessions, cum_close, config)?;
        for member in &cluster {
            if let Some(rows) = held.remove(member.action_row_id.as_str()) {
                action.held.extend(rows);
            }
        }
        action.held.sort();
        out.push(action);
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

/// The day a row became public (an exact instant read as its UTC day — only
/// the step-3 placement window uses it, never a PIT check).
fn public_day(row: &RawAction) -> i32 {
    const DAY_NS: i64 = 86_400_000_000_000;
    match row.knowable {
        Knowable::At(ns) => i32::try_from(ns.div_euclid(DAY_NS)).unwrap_or(i32::MAX),
        Knowable::NextSessionAfter(day) => day,
    }
}

/// Step 3: one bucket → clusters of one action each.
fn clusters<'a>(rows: Vec<&'a RawAction>, config: &ResolveConfig) -> Vec<Vec<&'a RawAction>> {
    let (mut dated, undated): (Vec<&RawAction>, Vec<&RawAction>) =
        rows.into_iter().partition(|row| row.anchor().is_some());
    dated.sort_by(|a, b| (a.anchor(), newness(a)).cmp(&(b.anchor(), newness(b))));
    // (first anchor, last anchor, members)
    let mut out: Vec<(i32, i32, Vec<&RawAction>)> = Vec::new();
    for row in dated {
        let anchor = row.anchor().unwrap_or(i32::MIN);
        // One record date is one action, however far apart the anchors are: a
        // row whose ex-date was not out yet is anchored by its record date, a
        // later row of the same action by its ex-date (a KR re-listing comes
        // weeks after the record date).
        let same_record = row.record_date.and_then(|record| {
            out.iter().rposition(|(_, _, members)| {
                members
                    .iter()
                    .any(|member| member.record_date == Some(record))
            })
        });
        if let Some(index) = same_record {
            let (_, last, members) = &mut out[index];
            *last = (*last).max(anchor);
            members.push(row);
            continue;
        }
        match out.last_mut() {
            Some((first, last, members)) if anchor - *first <= config.match_window_days => {
                *last = (*last).max(anchor);
                members.push(row);
            }
            _ => out.push((anchor, anchor, vec![row])),
        }
    }
    let mut unplaceable: Vec<&RawAction> = Vec::new();
    for row in undated {
        let day = public_day(row);
        let near: Vec<usize> = out
            .iter()
            .enumerate()
            .filter(|(_, (first, last, _))| {
                first.saturating_sub(config.undated_window_days) <= day
                    && day <= last.saturating_add(config.undated_window_days)
            })
            .map(|(index, _)| index)
            .collect();
        match near.as_slice() {
            [only] => out[*only].2.push(row),
            // No date and no single action to belong to: kept as its own
            // (unplaceable) action so it is reported, never dropped.
            _ => unplaceable.push(row),
        }
    }
    let mut out: Vec<Vec<&RawAction>> = out
        .into_iter()
        .flat_map(|(_, _, members)| split_distinct_events(members, config))
        .collect();
    // Each its own action: two unplaceable rows are not known to be one.
    out.extend(unplaceable.into_iter().map(|row| vec![row]));
    out
}

/// Step 3, two events in one window (module doc): when one source states two different
/// ex-dates with ratios that are not equivalent ([`ResolveConfig::equivalence_ppm`]),
/// the cluster is one action per distinct (ex-date, ratio) that source states, and
/// every other row joins the one whose ex-date it states and whose ratio is
/// equivalent to its own (a row that matches none stays with the first, where the
/// disagreement is reported as before). Otherwise the cluster is returned whole.
fn split_distinct_events<'a>(
    members: Vec<&'a RawAction>,
    config: &ResolveConfig,
) -> Vec<Vec<&'a RawAction>> {
    let equivalent = |a: &RawAction, b: &RawAction| match (a.ratio, b.ratio) {
        (Some(x), Some(y)) => x
            .rel_diff_ppm(y)
            .is_ok_and(|ppm| ppm <= config.equivalence_ppm),
        (None, None) => true,
        _ => false,
    };
    // The events one source states: its rows' distinct (ex-date, ratio) pairs.
    let mut events: Vec<&RawAction> = Vec::new();
    let mut by_source: BTreeMap<&str, Vec<&RawAction>> = BTreeMap::new();
    for row in &members {
        by_source
            .entry(row.source_id.as_str())
            .or_default()
            .push(row);
    }
    let two_events = by_source.values().any(|rows| {
        rows.iter().enumerate().any(|(i, a)| {
            rows[i + 1..].iter().any(|b| {
                a.ex_date.is_some()
                    && b.ex_date.is_some()
                    && a.ex_date != b.ex_date
                    && !equivalent(a, b)
            })
        })
    });
    if !two_events {
        return vec![members];
    }
    for rows in by_source.values() {
        for row in rows {
            if row.ex_date.is_some()
                && !events
                    .iter()
                    .any(|event| event.ex_date == row.ex_date && equivalent(event, row))
            {
                events.push(row);
            }
        }
    }
    events.sort_by_key(|event| event.ex_date);
    let mut out: Vec<Vec<&RawAction>> = vec![Vec::new(); events.len()];
    for row in members {
        let at = events
            .iter()
            .position(|event| event.ex_date == row.ex_date && equivalent(event, row))
            .unwrap_or(0);
        out[at].push(row);
    }
    out.retain(|cluster| !cluster.is_empty());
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
    let mut record_conflict: Vec<String> = Vec::new();
    let record_date = agree(
        members.iter().filter_map(|row| row.record_date),
        "record_date",
        &mut record_conflict,
    );
    // Arithmetic on stated terms that left the exact range: no factor
    // (`FactorStatus::OutOfRange`), never an error for the whole series.
    let mut out_of_range: Option<String> = None;
    let mut ratio: Option<Ratio> = None;
    let mut within_tolerance = false;
    for row in &members {
        let Some(stated) = row.ratio else { continue };
        match ratio {
            None => ratio = Some(stated),
            Some(held) => match held.rel_diff_ppm(stated) {
                Ok(ppm) if ppm > config.equivalence_ppm => push_once(&mut conflicts, "ratio"),
                Ok(ppm) => within_tolerance |= ppm > 0,
                Err(error) => {
                    out_of_range.get_or_insert(format!("ratio {held} vs {stated}: {error}"));
                }
            },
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
                let at_top = |value: i128, from: u8| {
                    10i128
                        .checked_pow(u32::from(top - from))
                        .and_then(|lift| value.checked_mul(lift))
                };
                match (
                    at_top(raw, scale),
                    at_top(i128::from(stated.raw), stated.scale),
                ) {
                    (Some(a), Some(b)) => {
                        if a != b || currency != stated.currency {
                            push_once(&mut conflicts, "cash");
                        }
                    }
                    _ => {
                        out_of_range.get_or_insert(format!(
                            "cash {raw}e-{scale} vs {}e-{}: not comparable in i128",
                            stated.raw, stated.scale
                        ));
                    }
                }
            }
        }
    }
    if members.iter().any(|row| row.quality == Quality::Conflicted) {
        push_once(&mut conflicts, "quality");
    }

    let mut kind = first.kind;
    if members.iter().any(|row| family(row.kind) == "SPLIT_FAMILY")
        && let Some(stated) = ratio
    {
        // A US source that says "stock dividend" names the share-adding
        // distribution more precisely than one that can only say "split"
        // (a cluster joined by `join_us_share_distributions`).
        let stock_dividend = members
            .iter()
            .any(|row| row.kind == CorporateActionKind::BonusIssue);
        kind = if stock_dividend && stated.num() > stated.den() {
            CorporateActionKind::BonusIssue
        } else if stated.num() >= stated.den() {
            CorporateActionKind::Split
        } else {
            CorporateActionKind::ReverseSplit
        };
    }

    // A record date matters to the factor only when it places the ex-date.
    let mut immaterial: Vec<String> = Vec::new();
    if ex_date.is_some() {
        immaterial = record_conflict;
    } else {
        for field in record_conflict {
            push_once(&mut conflicts, &field);
        }
    }

    // The KR ex-rights day is the session before the record date (T+2).
    let mut ex_date_derived = false;
    let derives_ex_date = market == MarketId::Kr
        && matches!(
            kind,
            CorporateActionKind::BonusIssue | CorporateActionKind::Rights
        );
    let ex_date = match ex_date {
        Some(day) => Some(day),
        None if derives_ex_date => {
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
        _ if out_of_range.is_some() => (
            None,
            FactorStatus::OutOfRange {
                reason: out_of_range.clone().unwrap_or_default(),
            },
        ),
        _ if ex_date.is_none() => (
            None,
            FactorStatus::Missing {
                reason: if record_date.is_none() {
                    "no effective date stated".to_string()
                } else if derives_ex_date {
                    "no ex-date stated, and the session before the record date is not on \
                     the calendar"
                        .to_string()
                } else {
                    "no ex-date stated (a record date does not place this kind's ex-date)"
                        .to_string()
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
                    match rights_factor(stated, price, price_scale, close) {
                        Ok(factor) => (Some(factor), ok_status(&sources, within_tolerance)),
                        Err(error) => (
                            None,
                            FactorStatus::OutOfRange {
                                reason: format!("rights factor: {error}"),
                            },
                        ),
                    }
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
                        reason: "no raw-basis close on the session before the ex-date".to_string(),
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
        immaterial,
        held: Vec::new(),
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
    let lift = |value: i128, from: u8| {
        10i128
            .checked_pow(u32::from(top - from))
            .and_then(|scale| value.checked_mul(scale))
            .ok_or(KernelError::Overflow)
    };
    let p = lift(price_raw, price_scale)?;
    let c = lift(i128::from(close.raw), close.scale)?;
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

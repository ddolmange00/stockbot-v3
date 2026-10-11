//! The capital actions execd reconciles a broker holding against (`plan/LIVE.md`
//! LIVE-12, lead 2026-10-11): read from the canonical lake's `corporate_actions` ledger —
//! the committed row the runtime applied to its lots, never a message from it (IMP-50:
//! a fact both processes need comes from the lake, so a replay reproduces it).
//!
//! The ledger is re-read only when its committed generations move
//! (`stock_analysis::price_basis::ledger_key`), and resolved per instrument as of the
//! reconcile instant (point in time: a row counts from its `available_at`). An action
//! counts once its ex-date has begun (market-local midnight); its share factor is the
//! reciprocal of the price factor the resolver gives. A ledger that cannot be read is no
//! action — the pair then diverges on a split and stays fail-closed, as before.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::TimeZone;
use stock_analysis::price_basis::{self, Ledger, LedgerKey};
use stock_data::adjust::{ResolveConfig, resolve_actions};
use stock_data::calendar::market_tz;
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;
use stock_execution::corporate::ShareAction;
use stock_position::QtyFactor;

/// One action as execd counts it and the runner applies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownAction {
    /// The action's identity across sources and revisions: the permanent id, the
    /// ex-date and `SHARE` — a second source confirming the same event is the same
    /// action, never a second re-base.
    pub identity: String,
    /// The newest revision among the contributing rows: a correction is a later one.
    pub revision: u32,
    /// The contributing ledger rows `(action_row_id, revision)` — evidence for a
    /// divergence that only says the broker has not re-based yet.
    pub rows: Vec<(String, u32)>,
    /// The ex-date (`YYYY-MM-DD`).
    pub ex_date: String,
    /// The boundary and factor the shared rule reads.
    pub share: ShareAction,
    /// The share factor the ledger stated for the same ex-date before its latest
    /// contributing row became knowable, when it differs — a revision the runtime may
    /// have applied already; a broker holding that matches it is a skew, named as one.
    pub prior: Option<QtyFactor>,
}

/// An action of a share-moving kind whose ex-date (or, without one, record date) has
/// begun but which gives no factor (conflicted, missing, unsupported, out of range):
/// adds stay blocked while the runner holds the instrument (LIVE-12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnresolvedAction {
    /// As [`KnownAction::identity`] (the record date when no ex-date is stated).
    pub identity: String,
    /// The ex-date, or the record date (`YYYY-MM-DD`).
    pub date: String,
    /// That date's market-local midnight, ns: a lot opened since is not reached.
    pub boundary_ns: i64,
    /// `CODE: reason` of the resolver's status.
    pub status: String,
    /// The contributing ledger rows.
    pub rows: Vec<(String, u32)>,
}

/// The share actions of one instrument as of an instant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareActions {
    /// With a factor, ex-date begun, oldest first.
    pub known: Vec<KnownAction>,
    /// Without one.
    pub unresolved: Vec<UnresolvedAction>,
}

/// The kinds that move a holder's share count: what both processes apply.
const SHARE_KINDS: [CorporateActionKind; 4] = [
    CorporateActionKind::Split,
    CorporateActionKind::ReverseSplit,
    CorporateActionKind::BonusIssue,
    CorporateActionKind::CapitalReduction,
];

/// The ledger per market, as last read.
#[derive(Default)]
pub(crate) struct ShareActionBook {
    root: PathBuf,
    held: BTreeMap<&'static str, (LedgerKey, Ledger)>,
}

impl ShareActionBook {
    /// A book over the canonical lake at `root` (the deployment's lake root's
    /// `canonical`, the runner's `PriceBasisBook` root).
    pub(crate) fn from_lake(root: PathBuf) -> ShareActionBook {
        ShareActionBook {
            root,
            held: BTreeMap::new(),
        }
    }

    /// The share actions of `instrument` (the id execd and the runtime key it by, the
    /// ledger's ticker) whose ex-date has begun at `now_ns`, oldest first.
    pub(crate) fn actions(
        &mut self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Result<Vec<KnownAction>, String> {
        let key = price_basis::ledger_key(&self.root, market).map_err(|e| e.to_string())?;
        let stale = self
            .held
            .get(market.code())
            .is_none_or(|(held, _)| *held != key);
        if stale {
            let ledger = price_basis::load_ledger(&self.root, market).map_err(|e| e.to_string())?;
            self.held.insert(market.code(), (key, ledger));
        }
        let (_, ledger) = &self.held[market.code()];
        known_actions(ledger, market, instrument, now_ns)
    }
}

/// The share actions of `instrument` in `ledger` whose ex-date has begun at `now_ns`,
/// oldest first ([`ShareActionBook::actions`] over a ledger already read).
pub fn known_actions(
    ledger: &Ledger,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Result<Vec<KnownAction>, String> {
    Ok(share_actions(ledger, market, instrument, now_ns)?.known)
}

/// The share actions of `instrument` in `ledger` as of `now_ns`: the ones with a
/// factor whose ex-date has begun, and the ones without whose date has.
pub fn share_actions(
    ledger: &Ledger,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Result<ShareActions, String> {
    let Some((_, rows)) = ledger.for_ticker(instrument, now_ns) else {
        return Ok(ShareActions::default());
    };
    let mut out = share_actions_of(rows, market, now_ns, now_ns)?;
    for action in &mut out.known {
        let latest = rows
            .iter()
            .filter(|row| {
                action
                    .rows
                    .iter()
                    .any(|(id, revision)| *id == row.action_row_id && *revision == row.revision)
            })
            .map(|row| price_basis::knowable_from(row, market))
            .max();
        let Some(latest) = latest else {
            continue;
        };
        action.prior = share_actions_of(rows, market, latest.saturating_sub(1), now_ns)?
            .known
            .into_iter()
            .find(|earlier| earlier.ex_date == action.ex_date)
            .map(|earlier| earlier.share.factor)
            .filter(|factor| *factor != action.share.factor);
    }
    Ok(out)
}

/// The market-local midnight of `day` (`Date32`) — the instant its session's date begins.
pub fn midnight_of(market: MarketId, day: i32) -> Option<(chrono::NaiveDate, i64)> {
    let date = stock_analysis::time::date_of(day)?;
    let at = date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| market_tz(market).from_local_datetime(&naive).earliest())
        .and_then(|local| local.timestamp_nanos_opt())?;
    Some((date, at))
}

/// The share actions `rows` resolve to as known at `known_ns`, whose date has begun at
/// `now_ns`.
fn share_actions_of(
    rows: &[stock_data::adjust::RawAction],
    market: MarketId,
    known_ns: i64,
    now_ns: i64,
) -> Result<ShareActions, String> {
    let resolved = resolve_actions(
        rows,
        &price_basis::as_of(market, known_ns),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .map_err(|e| e.to_string())?;
    let mut out = ShareActions::default();
    for action in resolved {
        if !SHARE_KINDS.contains(&action.kind) {
            continue;
        }
        if !action.status.has_factor() {
            if !action.status.breaks_basis() {
                continue;
            }
            let Some((date, midnight)) = action.anchor().and_then(|day| midnight_of(market, day))
            else {
                continue;
            };
            if midnight <= now_ns {
                out.unresolved.push(UnresolvedAction {
                    identity: format!("{}:{date}:SHARE", action.instrument_id),
                    date: date.to_string(),
                    boundary_ns: midnight,
                    status: format!("{}: {:?}", action.status.code(), action.status),
                    rows: action.rows.clone(),
                });
            }
            continue;
        }
        let (Some(price), Some(ex)) = (action.price_factor, action.ex_date) else {
            continue;
        };
        let Some((date, midnight)) = midnight_of(market, ex) else {
            continue;
        };
        if midnight > now_ns {
            continue;
        }
        // Shares move by the reciprocal of the price factor.
        let (num, den) = (
            i64::try_from(price.den()).map_err(|_| "share factor out of range".to_string())?,
            i64::try_from(price.num()).map_err(|_| "share factor out of range".to_string())?,
        );
        out.known.push(KnownAction {
            identity: format!("{}:{date}:SHARE", action.instrument_id),
            revision: action
                .rows
                .iter()
                .map(|(_, revision)| *revision)
                .max()
                .unwrap_or(0),
            rows: action.rows.clone(),
            ex_date: date.to_string(),
            share: ShareAction {
                boundary_ns: midnight,
                factor: QtyFactor::new(num, den).map_err(|e| e.to_string())?,
            },
            prior: None,
        });
    }
    out.known.sort_by_key(|action| action.share.boundary_ns);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::adjust::{Knowable, Ratio, RawAction};
    use stock_domain::quality::Quality;

    fn row(kind: CorporateActionKind, ex: &str, ratio: (i128, i128), known_ns: i64) -> RawAction {
        RawAction {
            action_row_id: format!("fixture:{ex}:r0"),
            action_id: format!("fixture:{ex}"),
            instrument_id: "KR-000000001".into(),
            kind,
            ex_date: Some(stock_domain::canonical::date32_from_iso(ex).unwrap()),
            record_date: None,
            ratio: Some(Ratio::new(ratio.0, ratio.1).unwrap()),
            cash: None,
            knowable: Knowable::At(known_ns),
            ingested_at_ns: known_ns,
            source_id: "kis_ksd".into(),
            source_revision: "kis_ksd:fixture".into(),
            revision: 0,
            supersedes: None,
            quality: Quality::Healthy,
        }
    }

    fn ledger(rows: Vec<RawAction>) -> Ledger {
        Ledger::from_parts(
            rows,
            vec![("005930".into(), "KR-000000001".into(), 0, None)],
        )
    }

    const DAY: i64 = 86_400_000_000_000;

    /// A 2:1 split counts from its ex-date's KST midnight with the share factor 2/1, and
    /// only once its row is knowable; a split ex tomorrow does not count yet; a dividend
    /// never does.
    #[test]
    fn a_knowable_split_whose_ex_date_began_counts_with_its_share_factor() {
        let ex = "2026-10-12";
        let midnight =
            stock_analysis::time::date_of(stock_domain::canonical::date32_from_iso(ex).unwrap())
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .and_then(|n| market_tz(MarketId::Kr).from_local_datetime(&n).earliest())
                .and_then(|l| l.timestamp_nanos_opt())
                .unwrap();
        let book = ledger(vec![row(
            CorporateActionKind::Split,
            ex,
            (2, 1),
            midnight - DAY,
        )]);
        let found = known_actions(&book, MarketId::Kr, "005930", midnight + 1).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].share.boundary_ns, midnight);
        assert_eq!(found[0].share.factor, QtyFactor::new(2, 1).unwrap());
        assert_eq!(found[0].ex_date, ex);
        assert!(
            known_actions(&book, MarketId::Kr, "005930", midnight - 1)
                .unwrap()
                .is_empty()
        );
        let unknown = ledger(vec![row(
            CorporateActionKind::Split,
            ex,
            (2, 1),
            midnight + DAY,
        )]);
        assert!(
            known_actions(&unknown, MarketId::Kr, "005930", midnight + 1)
                .unwrap()
                .is_empty()
        );
        assert!(
            known_actions(&book, MarketId::Kr, "000660", midnight + 1)
                .unwrap()
                .is_empty()
        );
        assert_eq!(found[0].prior, None, "never revised");
    }

    /// A correction known after the ex-date (2:1 → 3:1) counts on its new factor and
    /// names the factor stated before it — the skew a broker or runtime still on 2:1
    /// shows; before the correction is knowable, 2:1 counts with no prior.
    #[test]
    fn a_corrected_factor_names_the_factor_stated_before_it() {
        let ex = "2026-10-12";
        let midnight =
            stock_analysis::time::date_of(stock_domain::canonical::date32_from_iso(ex).unwrap())
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .and_then(|n| market_tz(MarketId::Kr).from_local_datetime(&n).earliest())
                .and_then(|l| l.timestamp_nanos_opt())
                .unwrap();
        let first = row(CorporateActionKind::Split, ex, (2, 1), midnight - DAY);
        let mut corrected = row(CorporateActionKind::Split, ex, (3, 1), midnight + DAY);
        corrected.action_row_id = format!("fixture:{ex}:r1");
        corrected.revision = 1;
        corrected.supersedes = Some(first.action_row_id.clone());
        let book = ledger(vec![first, corrected]);
        let after = known_actions(&book, MarketId::Kr, "005930", midnight + 2 * DAY).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].share.factor, QtyFactor::new(3, 1).unwrap());
        assert_eq!(after[0].prior, Some(QtyFactor::new(2, 1).unwrap()));
        let before = known_actions(&book, MarketId::Kr, "005930", midnight + 1).unwrap();
        assert_eq!(before[0].share.factor, QtyFactor::new(2, 1).unwrap());
        assert_eq!(before[0].prior, None);
    }
}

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
//!
//! When the account's holding takes the action is its venue's ([`AccountSettlement`],
//! readiness follow-up ⑥): a Shadow account's at the ex-date's midnight; a 2026 KIS paper
//! contest account's split, reverse split or capital reduction at the midnight of the
//! last open day before it, on the venue market's calendar — the action counts from
//! there and its fills split there. A live (Toss) account's at the ex-date's midnight, as
//! the Shadow book's, until its venue's is observed (`STAGE-BOUNDARIES.md` §9: the live
//! execd reads the same ledger). The runtime's lot book re-bases at the ex-date on every
//! venue; only the holding execd expects of the broker moves.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{NaiveDate, TimeZone};
use stock_analysis::price_basis::{self, Ledger, LedgerKey};
use stock_data::adjust::{ResolveConfig, resolve_actions};
use stock_data::calendar::{MarketCalendar, market_tz};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;
use stock_execution::corporate::{CaSettlementProfile, QuantitySettlement, ShareAction};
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
    /// The boundary and factor the shared rule reads — the boundary on the account's
    /// settlement ([`share_actions_settled`]).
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

/// How one account's holding takes the share actions, when not at their ex-dates: its
/// venue's profile, and the calendar a prior-session settlement counts open days on.
#[derive(Clone)]
pub struct AccountSettlement {
    /// The venue's profile (`kis_venue::contest_settlement` for a paper account).
    pub profile: CaSettlementProfile,
    /// The venue market's calendar (`ShadowConfig::market_calendar`), the one its
    /// orders are gated by.
    pub calendar: Arc<dyn MarketCalendar + Send + Sync>,
}

/// Why the share actions of an instrument cannot be stated.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShareActionsError {
    /// The ledger cannot be read, or its rows resolved.
    #[error("{0}")]
    Ledger(String),
    /// A prior-session settlement whose session the venue's calendar cannot name:
    /// whether the action has begun is unknown.
    #[error("{0}")]
    Unplaced(String),
}

/// The ledger per market, as last read, and the accounts whose holding takes the share
/// actions on another profile than the Shadow book's.
#[derive(Default)]
pub(crate) struct ShareActionBook {
    root: PathBuf,
    held: BTreeMap<&'static str, (LedgerKey, Ledger)>,
    settlements: BTreeMap<String, AccountSettlement>,
}

impl ShareActionBook {
    /// A book over the canonical lake at `root` (the deployment's lake root's
    /// `canonical`, the runner's `PriceBasisBook` root); the accounts of `settlements`
    /// on their profiles, every other account on the Shadow book's.
    pub(crate) fn from_lake(
        root: PathBuf,
        settlements: BTreeMap<String, AccountSettlement>,
    ) -> ShareActionBook {
        ShareActionBook {
            root,
            held: BTreeMap::new(),
            settlements,
        }
    }

    /// `account`'s profile, when it is not the Shadow book's.
    pub(crate) fn profile(&self, account: &str) -> Option<CaSettlementProfile> {
        self.settlements
            .get(account)
            .map(|settlement| settlement.profile)
    }

    /// The share actions of `instrument` (the id execd and the runtime key it by, the
    /// ledger's ticker) that `account`'s holding has taken at `now_ns`, oldest first.
    pub(crate) fn actions(
        &mut self,
        account: &str,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Result<Vec<KnownAction>, ShareActionsError> {
        self.load(market)?;
        let (_, ledger) = &self.held[market.code()];
        Ok(share_actions_settled(
            ledger,
            market,
            instrument,
            now_ns,
            self.settlements.get(account),
        )?
        .known)
    }

    /// The share actions of `instrument` that `account`'s holding has begun at `now_ns`
    /// — with a factor or without one — as `(identity, boundary_ns)`, oldest first: what
    /// the live venue holds its lots' applied rebases against before a backup stop
    /// stands across one (8th audit part B, `toss_venue::LedgerAction`).
    pub(crate) fn begun(
        &mut self,
        account: &str,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Result<Vec<(String, i64)>, ShareActionsError> {
        self.load(market)?;
        let (_, ledger) = &self.held[market.code()];
        let actions = share_actions_settled(
            ledger,
            market,
            instrument,
            now_ns,
            self.settlements.get(account),
        )?;
        let mut begun: Vec<(String, i64)> = actions
            .known
            .into_iter()
            .map(|action| (action.identity, action.share.boundary_ns))
            .chain(
                actions
                    .unresolved
                    .into_iter()
                    .map(|action| (action.identity, action.boundary_ns)),
            )
            .collect();
        begun.sort_by_key(|(_, boundary)| *boundary);
        Ok(begun)
    }

    /// Reads `market`'s ledger again when its committed generations moved.
    fn load(&mut self, market: MarketId) -> Result<(), ShareActionsError> {
        let key = price_basis::ledger_key(&self.root, market)
            .map_err(|e| ShareActionsError::Ledger(e.to_string()))?;
        let stale = self
            .held
            .get(market.code())
            .is_none_or(|(held, _)| *held != key);
        if stale {
            let ledger = price_basis::load_ledger(&self.root, market)
                .map_err(|e| ShareActionsError::Ledger(e.to_string()))?;
            self.held.insert(market.code(), (key, ledger));
        }
        Ok(())
    }
}

/// The share actions of `instrument` in `ledger` whose ex-date has begun at `now_ns`,
/// oldest first ([`ShareActionBook::actions`] over a ledger already read, for a
/// Shadow account).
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
    share_actions_settled(ledger, market, instrument, now_ns, None).map_err(|e| e.to_string())
}

/// [`share_actions`] for an account whose holding takes them on `settlement` (`None` =
/// the Shadow book's, at the ex-date): a known action counts from, and splits the fills
/// at, the instant its profile names. The ones without a factor keep their date.
pub fn share_actions_settled(
    ledger: &Ledger,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
    settlement: Option<&AccountSettlement>,
) -> Result<ShareActions, ShareActionsError> {
    let Some((_, rows)) = ledger.for_ticker(instrument, now_ns) else {
        return Ok(ShareActions::default());
    };
    let mut out = share_actions_of(rows, market, now_ns, now_ns, settlement)?;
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
        // The same settlement: the earlier statement is matched by ex-date, on the same
        // boundary rule.
        action.prior =
            share_actions_of(rows, market, latest.saturating_sub(1), now_ns, settlement)?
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
    Some((date, midnight_at(market, date)?))
}

/// The market-local midnight of `date`, ns.
fn midnight_at(market: MarketId, date: NaiveDate) -> Option<i64> {
    date.and_hms_opt(0, 0, 0)
        .and_then(|naive| market_tz(market).from_local_datetime(&naive).earliest())
        .and_then(|local| local.timestamp_nanos_opt())
}

/// How far back a prior-session settlement looks for the last open day — the longest
/// KRX closure (설·추석 joined to a weekend) several times over.
const PRIOR_SESSION_WALK_DAYS: u32 = 31;

/// Where a prior-session settlement falls, as seen at an instant.
enum Settles {
    /// At this instant, ns.
    At(i64),
    /// After the instant's own date: not begun yet.
    NotYet,
}

/// When a prior-session venue's holding takes an action ex `ex` (whose market-local
/// midnight is `ex_midnight`), as seen at `now_ns`: the midnight of the last open day
/// before it on `calendar`. A day the calendar has no verdict on (the deployed table
/// covers a range) stops the walk back, and then:
///
/// - the ex-date has begun and the calendar knows today: the unknown day lies before the
///   table's range, so before every session the account can have traded in (its orders
///   are gated by the same table), and the days from it to the ex-date are closed — no
///   fill lies between the true instant and the ex-date's midnight, which stands for it;
/// - an open day lies after today and before the ex-date: the last one is no earlier,
///   so the action has not begun;
/// - otherwise whether it has begun is unknown — [`ShareActionsError::Unplaced`].
fn prior_session(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    ex: NaiveDate,
    ex_midnight: i64,
    now_ns: i64,
) -> Result<Settles, ShareActionsError> {
    let mut day = ex;
    for _ in 0..PRIOR_SESSION_WALK_DAYS {
        let Some(before) = day.pred_opt() else {
            break;
        };
        day = before;
        match calendar.is_open_day(day) {
            Some(true) => {
                return midnight_at(market, day).map(Settles::At).ok_or_else(|| {
                    ShareActionsError::Ledger(format!("the midnight of {day} is out of range"))
                });
            }
            Some(false) => {}
            None => {
                let today = market_tz(market).timestamp_nanos(now_ns).date_naive();
                if calendar.is_open_day(today).is_some() {
                    if ex_midnight <= now_ns {
                        return Ok(Settles::At(ex_midnight));
                    }
                    let mut next = today;
                    while let Some(after) = next.succ_opt().filter(|after| *after < ex) {
                        match calendar.is_open_day(after) {
                            Some(true) => return Ok(Settles::NotYet),
                            Some(false) => next = after,
                            None => break,
                        }
                    }
                }
                return Err(ShareActionsError::Unplaced(format!(
                    "the {} calendar has no verdict on {day}, so the session before the ex-date {ex} — when the venue settles the action — is not known at {today}",
                    market.code()
                )));
            }
        }
    }
    Err(ShareActionsError::Unplaced(format!(
        "no open day in the {PRIOR_SESSION_WALK_DAYS} days before the ex-date {ex} on the {} calendar",
        market.code()
    )))
}

/// The share actions `rows` resolve to as known at `known_ns`, whose date has begun at
/// `now_ns` — for a known one, the instant `settlement` names (`None` = the ex-date's
/// midnight).
fn share_actions_of(
    rows: &[stock_data::adjust::RawAction],
    market: MarketId,
    known_ns: i64,
    now_ns: i64,
    settlement: Option<&AccountSettlement>,
) -> Result<ShareActions, ShareActionsError> {
    let resolved = resolve_actions(
        rows,
        &price_basis::as_of(market, known_ns),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .map_err(|e| ShareActionsError::Ledger(e.to_string()))?;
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
        let boundary = match settlement {
            Some(settlement)
                if settlement.profile.quantity_settles(action.kind)
                    == QuantitySettlement::PriorSession =>
            {
                match prior_session(settlement.calendar.as_ref(), market, date, midnight, now_ns)? {
                    Settles::At(at) => at,
                    Settles::NotYet => continue,
                }
            }
            _ => midnight,
        };
        if boundary > now_ns {
            continue;
        }
        // Shares move by the reciprocal of the price factor. A share factor the lot's arithmetic
        // cannot state exactly (a term past `QTY_FACTOR_TERM_LIMIT` or `i64`) is no factor here:
        // the action is unresolved, as one the ledger states no factor for — the broker's holding
        // decides it for a lot it reaches (`manage::corporate_step`, adds held meanwhile), a lot
        // opened since is not reached, and a baseline window over it is none (review E-X2). It no
        // longer refuses every action of the instrument (10-27..29: US OUT's 2024-11-15 bonus
        // issue 10409165303/10000000000 refused the runner's corporate actions read on every tick,
        // and with it OUT's RVOL and time-of-day baselines, for a lot opened two years after it).
        let factor = match (i64::try_from(price.den()), i64::try_from(price.num())) {
            (Ok(num), Ok(den)) => QtyFactor::new(num, den).map_err(|e| e.to_string()),
            _ => Err("a term past i64".to_string()),
        };
        let factor = match factor {
            Ok(factor) => factor,
            Err(why) => {
                out.unresolved.push(UnresolvedAction {
                    identity: format!("{}:{date}:SHARE", action.instrument_id),
                    date: date.to_string(),
                    boundary_ns: boundary,
                    status: format!(
                        "SHARE_FACTOR_UNREPRESENTABLE: shares {}:{} per share — {why}",
                        price.den(),
                        price.num()
                    ),
                    rows: action.rows.clone(),
                });
                continue;
            }
        };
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
                boundary_ns: boundary,
                factor,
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

    /// A share factor past the lot arithmetic's term limit (10-27..29: US OUT's 2024-11-15
    /// bonus issue 10409165303/10000000000) is an unresolved action of its date, not a refusal
    /// of every action of the instrument: the split beside it stays known with its factor.
    #[test]
    fn an_unrepresentable_share_factor_is_unresolved_not_a_refused_read() {
        let bonus_ex = "2024-11-15";
        let split_ex = "2026-10-12";
        let known_at = kst_midnight(bonus_ex) - DAY;
        let book = ledger(vec![
            row(
                CorporateActionKind::BonusIssue,
                bonus_ex,
                (10_409_165_303, 10_000_000_000),
                known_at,
            ),
            row(CorporateActionKind::Split, split_ex, (2, 1), known_at),
        ]);
        let now = kst_midnight(split_ex) + 1;
        let read = share_actions(&book, MarketId::Kr, "005930", now).expect("read, not refused");
        assert_eq!(read.known.len(), 1, "{read:?}");
        assert_eq!(read.known[0].ex_date, split_ex);
        assert_eq!(read.known[0].share.factor, QtyFactor::new(2, 1).unwrap());
        assert_eq!(read.unresolved.len(), 1, "{read:?}");
        let bonus = &read.unresolved[0];
        assert_eq!(bonus.date, bonus_ex);
        assert_eq!(bonus.boundary_ns, kst_midnight(bonus_ex));
        assert!(
            bonus.status.starts_with("SHARE_FACTOR_UNREPRESENTABLE: "),
            "{}",
            bonus.status
        );
    }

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

    // ── settlement profiles (readiness follow-up ⑥) ──────────────────────────────

    const HOUR: i64 = 3_600_000_000_000;

    /// The KST midnight of `iso`.
    fn kst_midnight(iso: &str) -> i64 {
        midnight_at(
            MarketId::Kr,
            NaiveDate::parse_from_str(iso, "%Y-%m-%d").unwrap(),
        )
        .unwrap()
    }

    /// A paper contest account on a KR table open on the weekdays of `from..=to`
    /// (2023-11 has no KR holiday).
    fn paper(from: &str, to: &str) -> AccountSettlement {
        let (from, to) = (
            NaiveDate::parse_from_str(from, "%Y-%m-%d").unwrap(),
            NaiveDate::parse_from_str(to, "%Y-%m-%d").unwrap(),
        );
        let open = from
            .iter_days()
            .take_while(|day| *day <= to)
            .filter(|day| {
                !matches!(
                    chrono::Datelike::weekday(day),
                    chrono::Weekday::Sat | chrono::Weekday::Sun
                )
            })
            .collect();
        AccountSettlement {
            profile: CaSettlementProfile::KisPaperContest2026,
            calendar: Arc::new(
                stock_data::calendar::TradingDaySet::kr(open, (from, to), "fixture").unwrap(),
            ),
        }
    }

    /// A 2:1 split ex Monday 2023-11-20: a paper contest account takes it from Friday's
    /// midnight — the last open day before it, across the weekend, so not ex − 1 day —
    /// and its fills split there; a Shadow account at its ex-date's midnight. The factor
    /// and ex-date are the same.
    #[test]
    fn a_paper_contest_split_counts_from_the_session_before_its_ex_date() {
        let book = ledger(vec![row(
            CorporateActionKind::Split,
            "2023-11-20",
            (2, 1),
            kst_midnight("2023-11-01"),
        )]);
        let paper = paper("2023-11-01", "2023-11-30");
        let settled = |now_ns| {
            share_actions_settled(&book, MarketId::Kr, "005930", now_ns, Some(&paper))
                .unwrap()
                .known
        };
        let friday = kst_midnight("2023-11-17");
        let saturday = kst_midnight("2023-11-18") + 7 * HOUR;
        let found = settled(saturday);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].share.boundary_ns, friday);
        assert_eq!(found[0].share.factor, QtyFactor::new(2, 1).unwrap());
        assert_eq!(found[0].ex_date, "2023-11-20");
        assert_eq!(settled(friday).len(), 1, "from Friday's midnight on");
        assert!(settled(friday - 1).is_empty(), "not before it");
        assert!(
            known_actions(&book, MarketId::Kr, "005930", saturday)
                .unwrap()
                .is_empty(),
            "the Shadow book waits for the ex-date"
        );
        let monday = kst_midnight("2023-11-20");
        let shadow = known_actions(&book, MarketId::Kr, "005930", monday).unwrap();
        assert_eq!(shadow[0].share.boundary_ns, monday);
        assert_eq!(settled(monday)[0].share.boundary_ns, friday);
    }

    /// A day the venue's calendar has no verdict on stops the walk back (the table runs
    /// 2023-11-06..=11-30 here). An ex-date on the table's first day, seen inside the
    /// table: the ex-date's midnight stands for the unknown session — nothing the account
    /// traded lies before it. An ex-date past the table, seen while an open day still lies
    /// before it: not begun, no error. Seen on the table's last day, or after it: unknown —
    /// `Unplaced`, never a guess.
    #[test]
    fn a_settlement_past_the_calendar_is_moot_not_yet_or_unplaced() {
        let paper = paper("2023-11-06", "2023-11-30");
        let first = ledger(vec![row(
            CorporateActionKind::Split,
            "2023-11-06",
            (2, 1),
            kst_midnight("2023-11-01"),
        )]);
        let found = share_actions_settled(
            &first,
            MarketId::Kr,
            "005930",
            kst_midnight("2023-11-15"),
            Some(&paper),
        )
        .unwrap()
        .known;
        assert_eq!(found[0].share.boundary_ns, kst_midnight("2023-11-06"));

        let beyond = ledger(vec![row(
            CorporateActionKind::ReverseSplit,
            "2023-12-04",
            (1, 5),
            kst_midnight("2023-11-01"),
        )]);
        let at =
            |now_ns| share_actions_settled(&beyond, MarketId::Kr, "005930", now_ns, Some(&paper));
        assert!(at(kst_midnight("2023-11-15")).unwrap().known.is_empty());
        for now_ns in [
            kst_midnight("2023-11-30") + 12 * HOUR,
            kst_midnight("2023-12-01") + 12 * HOUR,
        ] {
            assert!(
                matches!(at(now_ns), Err(ShareActionsError::Unplaced(_))),
                "{:?}",
                at(now_ns)
            );
        }
        assert!(
            known_actions(&beyond, MarketId::Kr, "005930", kst_midnight("2023-11-30"))
                .unwrap()
                .is_empty(),
            "a Shadow account needs no calendar"
        );
    }

    /// The paper contest the build defines settles on its profile; another does not
    /// exist (`shadow_config` refuses it).
    #[test]
    fn the_contest_names_its_settlement_profile() {
        use crate::execution::kis_venue::{HANTOO_MTB_2026, contest_settlement};
        assert_eq!(
            contest_settlement(HANTOO_MTB_2026.contest_id),
            Some(CaSettlementProfile::KisPaperContest2026)
        );
        assert_eq!(contest_settlement("another_contest"), None);
    }
}

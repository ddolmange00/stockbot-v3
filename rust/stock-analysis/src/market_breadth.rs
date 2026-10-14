//! KR market breadth over the lake — the replacement of the per-date JSON ledger
//! (`data/state/market_ohlcv_history/KR_<date>.json`) as the input of the desk's market
//! internals (`krx_breadth_provider.build_breadth_from_cache`, retired 2026-10-04).
//!
//! | input | from |
//! |---|---|
//! | bars | the canonical lake's KR `D1` ([`stock_data::bars_ingest::panel`] — one value per bar, the highest revision known at the reading instant) |
//! | price basis | each lane's corporate-action view as of the reading instant ([`crate::price_basis::view`], DAT-13): back-adjusted where a factor is knowable, cut where nothing explains a break — a break being a close no KRX session on that date can produce ([`stock_data::price_limit`]: ±15 % before 2015-06-15, ±30 % since) |
//! | board membership | the reference rows (`instrument_reference`, analysis lake): the board of the latest `kis_sector_master` row as of the membership date — the source `stock-analysis compute` reads the board from |
//! | market cap | the latest `krx_openapi_daily` row (KRX `MKTCAP`) as of the session, else the latest `kis_value_master` row — the order `compute` reads caps in |
//!
//! What each output is:
//!
//! * per board, the multi-session internals ([`stock_data::breadth`]): every member of the
//!   board is fed (a member with no bar that session is `absent_at_session`, as before) and
//!   its series is judged by **its own view's cuts** ([`stock_data::breadth::cut_jump`]) — a
//!   window crossing a cut is dropped from that axis only;
//! * KR-wide, the one-session snapshot of the members with a bar that session
//!   ([`stock_data::market_breadth::compute_market_breadth`]: open vs close, top-10 cap
//!   share, the four-level label);
//! * per board, the cap Herfindahl index of those members.
//!
//! What changed against the JSON path (stated, not hidden): the old reader dropped a symbol
//! **entirely** — from A/D, every window, the snapshot and the HHI — when its last 253 closes
//! held one move beyond a fixed ±31 %; here a split the ledger explains is adjusted away, and
//! an unexplained cut only removes the windows that cross it. Board membership is the
//! reference rows' and no longer the value-master file's.
//!
//! No label beyond the kernel's, no rank, no gate. Pure over its inputs: the lake is read by
//! the caller ([`PanelBasis::load`] reads the corporate-action ledger and lineage).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use chrono::NaiveDate;
use chrono_tz::Tz;
use stock_data::adjust::{AsOf, BarBasis};
use stock_data::bar::{Bar, to_f64};
use stock_data::bars_ingest::panel::{DailyPanel, PanelBar, rescale};
use stock_data::breadth::{
    BreadthInternalsAccumulator, BreadthInternalsParams, BreadthInternalsSnapshot, CaJump,
    cut_jump, kr_limit_jump,
};
use stock_data::market_breadth::{
    BreadthMember, MarketBreadthParams, MarketBreadthSnapshot, compute_market_breadth,
    concentration_hhi,
};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;

use crate::error::{Result, invalid};
use crate::price_basis::{self, BasisCache, BasisLineage, Ledger};
use crate::staging::ReferenceRow;
use crate::time::{date_of, date32, session_date};

/// Version of the reading rules of this module (inputs, membership, cap order, guard).
pub const KR_BREADTH_RULE: &str = "kr-breadth.2026-10-04.1";
/// The boards measured.
pub const KR_BOARDS: [&str; 2] = ["KOSPI", "KOSDAQ"];
/// The reference source the board is read from (`compute` reads KR boards from it only).
pub const BOARD_SOURCE: &str = "kis_sector_master";
/// Cap sources, first that holds a cap wins (`compute`'s order).
pub const CAP_SOURCES: [&str; 2] = ["krx_openapi_daily", "kis_value_master"];

/// The corporate-action basis of one market's panel read (`crate::price_basis` inputs).
#[derive(Clone, Debug)]
pub struct PanelBasis {
    /// The market.
    pub market: MarketId,
    /// Layer-1 rows keyed by the lanes' tickers.
    pub ledger: Arc<Ledger>,
    /// Migration lineage of the partitions read (only when the ledger has rows).
    pub lineage: BasisLineage,
    /// The panel's session dates (only when the ledger has rows).
    pub sessions: Vec<i32>,
    /// The reading instant on the `DELIVERY` clock.
    pub as_of: AsOf,
}

impl PanelBasis {
    /// No ledger: every lane is its stored series (cut only at a price break).
    pub fn none(market: MarketId, now_ns: i64) -> PanelBasis {
        PanelBasis {
            market,
            ledger: Arc::new(Ledger::default()),
            lineage: BasisLineage::default(),
            sessions: Vec::new(),
            as_of: price_basis::as_of(market, now_ns),
        }
    }

    /// The basis of `panel` (read from the `bars` partitions `partitions`, each at its
    /// generation) at `now_ns`, from the canonical lake `root`.
    pub fn load(
        root: &Path,
        market: MarketId,
        partitions: &[(String, u64)],
        panel: &DailyPanel,
        now_ns: i64,
    ) -> Result<PanelBasis> {
        let ledger = BasisCache::global().ledger(root, market)?;
        let mut basis = PanelBasis {
            market,
            ledger,
            lineage: BasisLineage::default(),
            sessions: Vec::new(),
            as_of: price_basis::as_of(market, now_ns),
        };
        if !basis.ledger.is_empty() {
            basis.lineage = BasisCache::global().lineage(root, partitions)?;
            let days: Vec<Vec<i32>> = panel
                .bars
                .values()
                .map(|lane| lane.iter().map(|b| date32(b.day)).collect())
                .collect();
            basis.sessions = price_basis::observed_sessions(days.iter().map(Vec::as_slice));
        }
        Ok(basis)
    }
}

/// One lane read through its view.
#[derive(Clone, Debug, Default)]
pub struct LaneView {
    /// `(session, bar)` on the view's basis, oldest first.
    pub bars: Vec<(NaiveDate, Bar)>,
    /// Index into the panel's `sources` of each bar's stored row, parallel to `bars`.
    pub sources: Vec<usize>,
    /// Sessions whose bar follows a cut (the series is discontinuous right before it).
    pub cuts: BTreeSet<NaiveDate>,
    /// Sessions whose bar follows a US break the view flags pending — no factor explains it,
    /// no fact-checked verdict covers it yet; the series is **continuous** there (owner
    /// 2026-10-10, `stock_data::adjust::view` "Remaining breaks").
    pub pending: BTreeSet<NaiveDate>,
    /// The view's factor revision when it applied a factor.
    pub factor_revision: Option<String>,
    /// Stored rows the kernel `Bar` refused (inverted, negative volume) — not read.
    pub invalid: usize,
}

/// The view of one lane of `panel` (`sources` = the panel's source ids).
pub fn view_lane(
    id: &str,
    lane: &[PanelBar],
    sources: &[String],
    basis: &PanelBasis,
    tz: Tz,
) -> Result<LaneView> {
    let mut out = LaneView::default();
    let scale = lane.iter().map(|b| b.price_scale).max().unwrap_or(0);
    let mut bars: Vec<Bar> = Vec::with_capacity(lane.len());
    let mut kept: Vec<&PanelBar> = Vec::with_capacity(lane.len());
    for bar in lane {
        let at = |ticks: i64| -> Option<Fixed> {
            Fixed::new(rescale(ticks, bar.price_scale, scale)?, scale).ok()
        };
        let built = match (at(bar.open), at(bar.high), at(bar.low), at(bar.close)) {
            (Some(o), Some(h), Some(l), Some(c)) => Bar::with_turnover(
                bar.ts_ns,
                o,
                h,
                l,
                c,
                bar.volume,
                bar.turnover
                    .and_then(|t| rescale(t, bar.price_scale, scale)),
            )
            .ok(),
            _ => None,
        };
        match built {
            Some(b) => {
                bars.push(b);
                kept.push(bar);
            }
            None => out.invalid += 1,
        }
    }
    if bars.is_empty() {
        return Ok(out);
    }
    let days: Vec<i32> = kept.iter().map(|b| date32(b.day)).collect();
    let with_rows = bars
        .last()
        .is_some_and(|last| basis.ledger.for_ticker(id, last.ts_ns()).is_some());
    let bar_basis: Option<Vec<BarBasis>> = with_rows.then(|| {
        let names: Vec<&str> = kept
            .iter()
            .map(|b| sources.get(b.source).map_or("", String::as_str))
            .collect();
        let received: Vec<i32> = kept
            .iter()
            .zip(&days)
            .map(|(b, day)| session_date(tz, b.pit_available_at_ns).map_or(*day, date32))
            .collect();
        basis.lineage.basis_received(&days, &names, &received)
    });
    let view = price_basis::view(
        id,
        basis.market,
        &bars,
        &days,
        bar_basis.as_deref(),
        &basis.ledger,
        &basis.sessions,
        &basis.as_of,
    )
    .map_err(|error| invalid(format!("{id}: {error}")))?;
    out.factor_revision = (!view.applied.is_empty()).then(|| view.factor_revision.clone());
    for cut in &view.cuts {
        if let Some(day) = view.bars.get(cut.index).and_then(|b| date_of(b.date)) {
            out.cuts.insert(day);
        }
    }
    for flag in &view.flags {
        if flag.reason == stock_data::adjust::FlagReason::PendingVerification
            && let Some(day) = view.bars.get(flag.index).and_then(|b| date_of(b.date))
        {
            out.pending.insert(day);
        }
    }
    if view.bars.len() != kept.len() {
        return Err(invalid(format!(
            "{id}: the view holds {} bars for {} stored",
            view.bars.len(),
            kept.len()
        )));
    }
    for (adjusted, stored) in view.bars.iter().zip(&kept) {
        let day = date_of(adjusted.date)
            .ok_or_else(|| invalid(format!("{id}: Date32 {} is no date", adjusted.date)))?;
        out.bars.push((day, adjusted.bar));
        out.sources.push(stored.source);
    }
    Ok(out)
}

/// Board membership and caps of one session, from the reference rows.
#[derive(Clone, Debug, Default)]
pub struct Membership {
    /// Board → its members (raw tickers).
    pub boards: BTreeMap<String, BTreeSet<String>>,
    /// Instrument → `(cap, source, as-of Date32)` — every instrument a cap source names as of the
    /// cap date, member of a measured board or not.
    pub caps: HashMap<String, (f64, String, i32)>,
    /// Reference rows read.
    pub rows_read: usize,
    /// Rows of [`BOARD_SOURCE`] as of the membership date, by board text (also the boards
    /// not measured — `KONEX`, an empty board).
    pub board_texts: BTreeMap<String, usize>,
    /// The as-of dates the board was read from (oldest, newest).
    pub board_as_of: Option<(i32, i32)>,
}

impl Membership {
    /// Every member, sorted.
    pub fn members(&self) -> BTreeSet<&str> {
        self.boards.values().flatten().map(String::as_str).collect()
    }
}

/// The latest row of `source` per instrument with `as_of_date <= at` (then the highest
/// revision).
fn latest_by_instrument<'a>(
    rows: &'a [ReferenceRow],
    source: &str,
    at: i32,
) -> HashMap<&'a str, &'a ReferenceRow> {
    let mut out: HashMap<&str, &ReferenceRow> = HashMap::new();
    for row in rows {
        if row.source_id != source || row.as_of_date > at {
            continue;
        }
        let replace = out
            .get(row.instrument_id.as_str())
            .is_none_or(|held| (row.as_of_date, row.revision) > (held.as_of_date, held.revision));
        if replace {
            out.insert(row.instrument_id.as_str(), row);
        }
    }
    out
}

/// Membership as of `membership_at` (board) and caps as of `cap_at` (both `Date32`; a
/// point-in-time reader passes the session for both).
pub fn kr_membership(rows: &[ReferenceRow], membership_at: i32, cap_at: i32) -> Membership {
    let mut out = Membership {
        rows_read: rows.len(),
        ..Membership::default()
    };
    let boards = latest_by_instrument(rows, BOARD_SOURCE, membership_at);
    for (id, row) in &boards {
        let text = row.text("board").unwrap_or("").trim().to_ascii_uppercase();
        *out.board_texts.entry(text.clone()).or_insert(0) += 1;
        out.board_as_of = Some(match out.board_as_of {
            None => (row.as_of_date, row.as_of_date),
            Some((lo, hi)) => (lo.min(row.as_of_date), hi.max(row.as_of_date)),
        });
        if KR_BOARDS.contains(&text.as_str()) {
            out.boards
                .entry(text)
                .or_default()
                .insert((*id).to_string());
        }
    }
    let by_source: Vec<(&str, HashMap<&str, &ReferenceRow>)> = CAP_SOURCES
        .iter()
        .map(|source| (*source, latest_by_instrument(rows, source, cap_at)))
        .collect();
    // Every instrument a cap source names, member or not (a reader of one day's caps — the KR daily
    // reader's official cross-section — needs them without a board).
    let named: BTreeSet<&str> = by_source
        .iter()
        .flat_map(|(_, latest)| latest.keys().copied())
        .collect();
    for member in named {
        for (source, latest) in &by_source {
            if let Some(row) = latest.get(member)
                && let Some(cap) = row.number("market_cap")
                && cap.is_finite()
                && cap > 0.0
            {
                out.caps.insert(
                    member.to_string(),
                    (cap, (*source).to_string(), row.as_of_date),
                );
                break;
            }
        }
    }
    out
}

/// Parameters of one reading.
#[derive(Clone, Debug, Default)]
pub struct KrBreadthParams {
    /// The internals' windows and floors.
    pub internals: BreadthInternalsParams,
    /// The snapshot's thresholds.
    pub market: MarketBreadthParams,
}

/// One session's KR breadth.
#[derive(Clone, Debug)]
pub struct KrBreadth {
    /// The judged session.
    pub session: NaiveDate,
    /// Board → its internals (`None` = fewer than `min_members` traded).
    pub boards: BTreeMap<String, Option<BreadthInternalsSnapshot>>,
    /// The KR-wide one-session snapshot.
    pub market: Option<MarketBreadthSnapshot>,
    /// Board → cap Herfindahl index of its members with a bar that session.
    pub hhi: BTreeMap<String, Option<f64>>,
    /// Members fed (every member of a measured board).
    pub symbols_scanned: usize,
    /// Members with a bar on the session.
    pub symbols_with_anchor_bar: usize,
    /// Of those, members with a usable cap.
    pub caps_used: usize,
    /// Board → its members with a bar that session and a usable cap (the HHI's sample).
    pub caps_used_by_board: BTreeMap<String, usize>,
    /// Members whose view has at least one cut inside the axis.
    pub lanes_cut: usize,
    /// Members whose view applied a factor.
    pub lanes_adjusted: usize,
    /// Stored rows the kernel refused.
    pub invalid_bars: usize,
}

/// The breadth of `sessions` (ascending, the judged session last) over `panel`.
pub fn kr_breadth(
    panel: &DailyPanel,
    basis: &PanelBasis,
    sessions: &[NaiveDate],
    membership: &Membership,
    params: &KrBreadthParams,
) -> Result<KrBreadth> {
    let Some(&anchor) = sessions.last() else {
        return Err(invalid("sessions 가 비었다"));
    };
    let tz = chrono_tz::Asia::Seoul;
    let market_guard: CaJump<'_> = &kr_limit_jump;
    let mut out = KrBreadth {
        session: anchor,
        boards: BTreeMap::new(),
        market: None,
        hhi: BTreeMap::new(),
        symbols_scanned: 0,
        symbols_with_anchor_bar: 0,
        caps_used: 0,
        caps_used_by_board: BTreeMap::new(),
        lanes_cut: 0,
        lanes_adjusted: 0,
        invalid_bars: 0,
    };
    let mut members: Vec<BreadthMember> = Vec::new();
    let first = sessions.first().copied().unwrap_or(anchor);
    for board in KR_BOARDS {
        let mut accumulator = BreadthInternalsAccumulator::new(
            sessions,
            params.internals.clone(),
            Some(market_guard),
        )
        .map_err(|error| invalid(error.to_string()))?;
        let mut caps: Vec<f64> = Vec::new();
        let empty = BTreeSet::new();
        for symbol in membership.boards.get(board).unwrap_or(&empty) {
            out.symbols_scanned += 1;
            let lane = panel.bars.get(symbol).map_or(&[][..], Vec::as_slice);
            let view = view_lane(symbol, lane, &panel.sources, basis, tz)?;
            out.invalid_bars += view.invalid;
            if view.factor_revision.is_some() {
                out.lanes_adjusted += 1;
            }
            if view.cuts.iter().any(|day| *day > first && *day <= anchor) {
                out.lanes_cut += 1;
            }
            let cuts = &view.cuts;
            let guard = move |series: &[(NaiveDate, f64)]| cut_jump(cuts, series);
            accumulator
                .add_guarded(symbol, &view.bars, Some(&guard))
                .map_err(|error| invalid(format!("{symbol}: {error}")))?;
            let Some((_, bar)) = view.bars.iter().rev().find(|(day, _)| *day == anchor) else {
                continue;
            };
            out.symbols_with_anchor_bar += 1;
            let cap = membership.caps.get(symbol).map_or(f64::NAN, |c| c.0);
            if cap.is_finite() && cap > 0.0 {
                out.caps_used += 1;
                *out.caps_used_by_board.entry(board.to_string()).or_insert(0) += 1;
            }
            members.push(BreadthMember {
                open: to_f64(bar.open()),
                close: to_f64(bar.close()),
                market_cap: cap,
            });
            caps.push(cap);
        }
        out.boards.insert(board.to_string(), accumulator.snapshot());
        out.hhi.insert(board.to_string(), concentration_hhi(&caps));
    }
    out.market = compute_market_breadth(&members, &params.market);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};

    fn row(
        id: &str,
        source: &str,
        as_of: i32,
        board: Option<&str>,
        cap: Option<f64>,
    ) -> ReferenceRow {
        let mut texts = vec![None; REFERENCE_TEXT_COLUMNS.len()];
        texts[5] = board.map(str::to_string);
        let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
        numbers[1] = cap;
        ReferenceRow {
            instrument_id: id.into(),
            market: "KR".into(),
            as_of_date: as_of,
            source_id: source.into(),
            source_revision: format!("{source}:{as_of}"),
            texts,
            numbers,
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: None,
            ingested_at_ns: 0,
            quality: "HEALTHY".into(),
            revision: 0,
        }
    }

    #[test]
    fn board_and_cap_are_read_as_of_their_dates() {
        assert_eq!(REFERENCE_TEXT_COLUMNS[5], "board");
        assert_eq!(REFERENCE_NUMBER_COLUMNS[1], "market_cap");
        let rows = vec![
            row("A", BOARD_SOURCE, 100, Some("KOSPI"), None),
            row("A", BOARD_SOURCE, 110, Some("KOSDAQ"), None), // after the membership date
            row("B", BOARD_SOURCE, 90, Some("kosdaq"), None),
            row("C", BOARD_SOURCE, 90, Some("KONEX"), None),
            row("A", "krx_openapi_daily", 105, None, Some(7.0)),
            row("A", "kis_value_master", 105, None, Some(9.0)),
            row("B", "krx_openapi_daily", 120, None, Some(3.0)), // after the session
            row("B", "kis_value_master", 80, None, Some(4.0)),
        ];
        let m = kr_membership(&rows, 105, 105);
        assert_eq!(m.boards["KOSPI"], BTreeSet::from(["A".to_string()]));
        assert_eq!(m.boards["KOSDAQ"], BTreeSet::from(["B".to_string()]));
        assert!(!m.members().contains("C"));
        assert_eq!(m.board_texts["KONEX"], 1);
        assert_eq!(m.caps["A"].0, 7.0);
        assert_eq!(m.caps["A"].1, "krx_openapi_daily");
        assert_eq!(m.caps["B"], (4.0, "kis_value_master".to_string(), 80));
        assert!(kr_membership(&rows, 50, 50).members().is_empty());
    }
}

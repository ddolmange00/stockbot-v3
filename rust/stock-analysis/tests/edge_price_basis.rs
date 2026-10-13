//! The DAT-13 consumer switch of the MEA-16 edge (`stock_analysis::price_basis`,
//! `stock_analysis::edge::{instrument_edge_view, run_market_with}`):
//!
//! * **golden, empty ledger** — the view path gives, instrument by instrument, exactly what the
//!   pre-switch path gave (the stored bars cut by `series_segments`): the same events with the
//!   same dates, segments and cuts, for KR and US break rules, splits and calendar gaps; a run
//!   on no ledger is the run on an empty basis. Since `price-policy.2026-10-10.6` a US price
//!   break nothing explains is flagged pending, not cut (owner 2026-10-10): the US reference
//!   is the stored bars cut at calendar gaps only;
//! * **a knowable factor joins a split** — the split instrument of the market fixture is one
//!   continuous series once a SPLIT row is knowable at the run's instant, its events read
//!   across the ex-date, and the run names the factor revision for the lineage; before the row
//!   is knowable (PIT) the series is cut exactly as without a ledger;
//! * **a basis nobody can state is never adjusted** — rows reach the lane but no bar basis is
//!   given: the lane is cut, not adjusted.

use std::collections::HashSet;

use stock_analysis::bars::{BarsLoad, RawBar};
use stock_analysis::edge::{
    DatedEvent, InstrumentEdge, MarketBasis, instrument_edge, run_market, run_market_with,
};
use stock_analysis::price_basis::{self, BasisLineage, Ledger};
use stock_data::adjust::{AsOf, Knowable, Ratio, RawAction, ReplayMode};
use stock_data::bar::Bar;
use stock_data::edge::events::{CensorReason, EdgeEvent, segment_events};
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, Segment, series_segments};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

const DAY_NS: i64 = 86_400_000_000_000;
/// 2024-01-01 as days since 1970-01-01.
const START: i64 = 19_723;
const SPLIT_AT: usize = 300;

/// A pseudo-random daily walk (LCG) of `n` weekdays, labels at 00:00 UTC of the session date.
/// `split_at` halves every price from that bar on (a 2:1 split); `gap_at` skips 30 calendar
/// days before that bar (a halt).
fn walk(n: usize, seed: u64, split_at: Option<usize>, gap_at: Option<usize>) -> Vec<RawBar> {
    let mut state = seed;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as i64
    };
    let mut close = 20_000i64;
    let mut out = Vec::with_capacity(n);
    let mut day = START;
    for i in 0..n {
        if gap_at == Some(i) {
            day += 30;
        }
        while (day + 3).rem_euclid(7) >= 5 {
            day += 1;
        }
        let open = close;
        close = (close + next() % 401 - 200).max(2_000);
        let high = open.max(close) + next() % 150;
        let low = (open.min(close) - next() % 150).max(1);
        let f = if split_at.is_some_and(|s| i >= s) {
            2
        } else {
            1
        };
        out.push(RawBar {
            ts_ns: day * DAY_NS,
            open: open / f,
            high: high / f,
            low: low / f,
            close: close / f,
            volume: 1 + next() % 10_000,
            official_value: None,
            available_ns: day * DAY_NS + DAY_NS / 2,
            revision: 1,
            scale: 0,
            source: 0,
        });
        day += 1;
    }
    out
}

fn kernel(raw: &[RawBar]) -> (Vec<Bar>, Vec<i32>) {
    let p = |v: i64| Price::new(v, 0).expect("price");
    raw.iter()
        .map(|b| {
            (
                Bar::new(
                    b.ts_ns,
                    p(b.open),
                    p(b.high),
                    p(b.low),
                    p(b.close),
                    b.volume,
                )
                .expect("bar"),
                i32::try_from(b.ts_ns / DAY_NS).expect("date32"),
            )
        })
        .unzip()
}

/// The stored series' segments under the reference rule: KR = `series_segments`; US = cut at
/// calendar gaps only (a US price break is flagged, not cut — owner 2026-10-10).
fn reference_segments(bars: &[Bar], kr: bool) -> Vec<Segment> {
    if kr {
        return series_segments(bars, kr, DEFAULT_GAP_DAYS);
    }
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..bars.len() {
        if bars[i].ts_ns() - bars[i - 1].ts_ns() > DEFAULT_GAP_DAYS * DAY_NS {
            out.push(Segment {
                start,
                end: i,
                tail: CensorReason::CalendarGap,
            });
            start = i;
        }
    }
    if !bars.is_empty() {
        out.push(Segment {
            start,
            end: bars.len(),
            tail: CensorReason::SeriesEnd,
        });
    }
    out
}

/// The pre-switch `instrument_edge` (MEA-16, cc82c895): the stored bars cut by
/// [`reference_segments`], each segment's events shifted to the whole series.
fn reference_edge(bars: &[Bar], days: &[i32], kr: bool) -> InstrumentEdge {
    let segments = reference_segments(bars, kr);
    let mut out = InstrumentEdge {
        sessions: days.to_vec(),
        segments: u32::try_from(segments.len()).expect("segments"),
        ..InstrumentEdge::default()
    };
    for (n, seg) in segments.iter().enumerate() {
        if n > 0 {
            out.cuts.push((days[seg.start], segments[n - 1].tail));
        }
        let found = segment_events(&bars[seg.start..seg.end], seg.tail, None).expect("events");
        for e in found.events {
            let shift = |i: usize| i + seg.start;
            let event = EdgeEvent {
                anchor_confirmed_idx: shift(e.anchor_confirmed_idx),
                idx: shift(e.idx),
                label_from: shift(e.label_from),
                window_end: shift(e.window_end),
                resolved_idx: e.resolved_idx.map(shift),
                ..e
            };
            out.events.push(DatedEvent {
                event,
                segment: u32::try_from(n).expect("segment"),
                day: days[event.idx],
                anchor_day: days[event.anchor_confirmed_idx],
                resolved_day: event.resolved_idx.map(|r| days[r]),
                ts_ns: bars[event.idx].ts_ns(),
            });
        }
    }
    out
}

fn same(left: &InstrumentEdge, right: &InstrumentEdge) {
    assert_eq!(left.events, right.events);
    assert_eq!(left.sessions, right.sessions);
    assert_eq!(left.segments, right.segments);
    assert_eq!(left.cuts, right.cuts);
}

#[test]
fn empty_ledger_view_is_the_pre_switch_edge_bit_for_bit() {
    let cases = [
        ("plain", walk(520, 11, None, None)),
        ("split", walk(520, 22, Some(SPLIT_AT), None)),
        ("gap", walk(520, 33, None, Some(200))),
        ("split+gap", walk(520, 44, Some(400), Some(120))),
    ];
    let mut cut_cases = 0;
    for (name, raw) in &cases {
        let (bars, days) = kernel(raw);
        for kr in [true, false] {
            let old = reference_edge(&bars, &days, kr);
            let new = instrument_edge(&bars, &days, kr, None).expect("edge");
            same(&new, &old);
            assert!(!old.events.is_empty(), "{name}: the fixture has events");
            cut_cases += usize::from(old.segments > 1);
        }
    }
    assert!(cut_cases >= 4, "the fixtures exercise cuts ({cut_cases})");

    // The market run on no ledger is the run on an empty basis.
    let bars = market();
    let exclude: HashSet<&str> = ["KOSPI"].into_iter().collect();
    let plain = run_market("KR", &bars, &exclude, 2, None).expect("run");
    let based = run_market_with(
        "KR",
        &bars,
        &exclude,
        2,
        None,
        &MarketBasis::none(MarketId::Kr),
    )
    .expect("run");
    assert_eq!(plain.instruments.len(), based.instruments.len());
    for ((a, ea), (b, eb)) in plain.instruments.iter().zip(&based.instruments) {
        assert_eq!(a, b);
        same(ea, eb);
        let (bars, days) = kernel(&bars.series[a]);
        same(ea, &reference_edge(&bars, &days, true));
    }
    assert!(plain.price_basis.is_empty() && based.price_basis.is_empty());
    assert_eq!(price_basis::lineage_line(&plain.price_basis), None);
}

fn market() -> BarsLoad {
    let mut bars = BarsLoad::default();
    for (id, seed, split) in [
        ("000100", 11, None),
        ("000200", 22, Some(SPLIT_AT)),
        ("KOSPI", 44, None),
    ] {
        bars.series
            .insert(id.to_string(), walk(520, seed, split, None));
    }
    bars.sources = vec!["krx_openapi".to_string()];
    bars
}

/// A 2:1 split of the canonical id the ticker `000200` printed as, ex on the split bar,
/// public (and received) at `known_ns`.
fn split_row(ex: i32, known_ns: i64) -> RawAction {
    RawAction {
        action_row_id: "dart:split:000200:r0".into(),
        action_id: "dart:split:000200".into(),
        instrument_id: "KR-000000200".into(),
        kind: CorporateActionKind::Split,
        ex_date: Some(ex),
        record_date: None,
        ratio: Some(Ratio::new(2, 1).expect("ratio")),
        cash: None,
        knowable: Knowable::At(known_ns),
        ingested_at_ns: known_ns,
        source_id: "dart_ds005".into(),
        source_revision: "dart_ds005:fixture".into(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    }
}

fn basis_at(bars: &BarsLoad, ledger: Ledger, at_ns: i64) -> MarketBasis {
    let dates: Vec<Vec<i32>> = bars
        .series
        .values()
        .map(|lane| {
            lane.iter()
                .map(|b| i32::try_from(b.ts_ns / DAY_NS).expect("date"))
                .collect()
        })
        .collect();
    MarketBasis {
        market: MarketId::Kr,
        ledger,
        lineage: BasisLineage::of([]),
        sessions: price_basis::observed_sessions(dates.iter().map(Vec::as_slice)),
        as_of: AsOf {
            at_ns,
            market_date: i32::try_from(at_ns / DAY_NS).expect("date"),
            mode: ReplayMode::Delivery,
        },
    }
}

#[test]
fn a_knowable_split_factor_joins_the_series_and_names_its_revision() {
    let bars = market();
    let exclude: HashSet<&str> = ["KOSPI"].into_iter().collect();
    let lane = &bars.series["000200"];
    let ex = i32::try_from(lane[SPLIT_AT].ts_ns / DAY_NS).expect("ex");
    let known = lane[SPLIT_AT - 5].ts_ns;
    let ledger = Ledger::from_parts(
        vec![split_row(ex, known)],
        vec![("000200".into(), "KR-000000200".into(), 0, None)],
    );
    assert_eq!(ledger.tickers().into_iter().collect::<Vec<_>>(), ["000200"]);
    let last = lane[lane.len() - 1].ts_ns;

    // Without a ledger: two segments, cut at the split bar.
    let plain = run_market("KR", &bars, &exclude, 1, None).expect("run");
    let (_, cut) = plain
        .instruments
        .iter()
        .find(|(id, _)| id == "000200")
        .expect("split instrument");
    assert_eq!(cut.segments, 2);
    assert_eq!(cut.cuts, vec![(ex, CensorReason::PriceBreak)]);

    // The row is knowable at the run: one series, events across the ex-date.
    let run = run_market_with(
        "KR",
        &bars,
        &exclude,
        1,
        None,
        &basis_at(&bars, ledger.clone(), last + DAY_NS),
    )
    .expect("run");
    let (_, joined) = run
        .instruments
        .iter()
        .find(|(id, _)| id == "000200")
        .expect("split instrument");
    assert_eq!(joined.segments, 1, "{:?}", joined.cuts);
    assert!(joined.cuts.is_empty());
    assert!(
        joined
            .events
            .iter()
            .any(|d| d.event.idx < SPLIT_AT && d.event.window_end >= SPLIT_AT),
        "an event before the ex-date is labelled across it"
    );
    assert!(
        joined
            .events
            .iter()
            .all(|d| d.event.censor != Some(CensorReason::PriceBreak))
    );
    // The other instrument is untouched, and the lineage names the factor.
    let other = |run: &stock_analysis::edge::MarketRun| {
        run.instruments
            .iter()
            .find(|(id, _)| id == "000100")
            .map(|(_, e)| e.events.clone())
    };
    assert_eq!(other(&run), other(&plain));
    assert_eq!(
        run.price_basis.keys().collect::<Vec<_>>(),
        vec![&"000200".to_string()]
    );
    let line = price_basis::lineage_line(&run.price_basis).expect("lineage");
    assert!(line.starts_with("price-basis:price-policy."), "{line}");

    // PIT: as of before the row is knowable, the series is cut as without a ledger.
    let early = run_market_with(
        "KR",
        &bars,
        &exclude,
        1,
        None,
        &basis_at(&bars, ledger, known - 1),
    )
    .expect("run");
    let (_, still_cut) = early
        .instruments
        .iter()
        .find(|(id, _)| id == "000200")
        .expect("split instrument");
    same(still_cut, cut);
    assert!(early.price_basis.is_empty());
}

#[test]
fn rows_without_a_stated_bar_basis_cut_rather_than_adjust() {
    let raw = walk(120, 22, Some(60), None);
    let (bars, days) = kernel(&raw);
    let ledger = Ledger::from_parts(
        vec![split_row(days[60], 0)],
        vec![("000200".into(), "KR-000000200".into(), 0, None)],
    );
    let as_of = AsOf {
        at_ns: raw[119].ts_ns + DAY_NS,
        market_date: days[119] + 1,
        mode: ReplayMode::Delivery,
    };
    let view = price_basis::view(
        "000200",
        MarketId::Kr,
        &bars,
        &days,
        None,
        &ledger,
        &days,
        &as_of,
    )
    .expect("view");
    assert!(view.applied.is_empty() || view.cuts.len() >= bars.len() - 1);
    assert!(view.segments(DEFAULT_GAP_DAYS).len() >= bars.len() - 1);
    // Stated raw: the same rows join the series.
    let raw_basis = BasisLineage::of([]).basis(&days, &vec!["krx_openapi"; days.len()]);
    let joined = price_basis::view(
        "000200",
        MarketId::Kr,
        &bars,
        &days,
        Some(&raw_basis),
        &ledger,
        &days,
        &as_of,
    )
    .expect("view");
    assert_eq!(joined.segments(DEFAULT_GAP_DAYS).len(), 1);
    assert_eq!(joined.applied, vec![0]);
    // A ticker no window names reads raw whatever the rows.
    let other = price_basis::view(
        "000999",
        MarketId::Kr,
        &bars,
        &days,
        None,
        &ledger,
        &days,
        &as_of,
    )
    .expect("view");
    assert_eq!(other.kernel_bars(), bars);
    assert_eq!(
        other.segments(DEFAULT_GAP_DAYS),
        series_segments(&bars, true, DEFAULT_GAP_DAYS)
    );
}

struct TempRoot(std::path::PathBuf);

impl TempRoot {
    fn new(tag: &str) -> TempRoot {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-pb-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempRoot(path)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The ledger read from a canonical lake: the `corporate_actions` rows of the market and the
/// symbol master's ticker windows of the ids they name; a lake with no `corporate_actions`
/// dataset is an empty ledger (no master read — none committed here).
#[test]
fn the_ledger_reads_the_lake_rows_through_the_symbol_master() {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let lake = TempRoot::new("ledger");
    let root = lake.0.as_path();
    assert!(
        price_basis::read_corporate_actions(root, MarketId::Kr)
            .expect("no dataset")
            .is_empty()
    );
    assert!(
        price_basis::load_ledger(root, MarketId::Kr)
            .expect("empty")
            .is_empty()
    );

    // The symbol master: one KR id listed on KRX as 000200 from 2024-01-01.
    let from_ns = START * DAY_NS;
    let mut master = SymbolMaster::new();
    let id = master
        .mint(MarketId::Kr, "fixture", "fixture-rev")
        .expect("mint");
    let event = ListingEvent::new(NewListingEvent {
        event_id: "krx-000200".into(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: "000200".into(),
        },
        valid_from_ns: from_ns,
        valid_to_ns: None,
        source_id: "symbol-master-fixture".into(),
        source_revision: "universe-1".into(),
        occurred_at_ns: from_ns,
        available_at_ns: from_ns,
        ingested_at_ns: from_ns,
        supersedes: None,
    })
    .expect("listing");
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Kr,
        period: "2024",
        events: &[event],
        writer_id: "edge-price-basis",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("symbol master committed");

    // One RAW_EVENT row of that id.
    let ex = i32::try_from(START + 400).expect("date");
    let row = CorporateActionRow {
        action_row_id: "dart_ds005:fixture:SPLIT:r0",
        action_id: "dart_ds005:fixture",
        record_kind: "RAW_EVENT",
        instrument_id: id.as_str(),
        action_kind: "SPLIT",
        ex_date: Some(ex),
        record_date: None,
        pay_date: None,
        ratio_num: Some(2),
        ratio_den: Some(1),
        cash_amount_raw: None,
        cash_amount_scale: None,
        currency: None,
        announced_at_ns: None,
        effective_at_ns: None,
        available_at_ns: Some(from_ns),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: from_ns,
        factor_price_num: None,
        factor_price_den: None,
        factor_qty_num: None,
        factor_qty_den: None,
        factor_policy_version: None,
        derived_from_action_id: None,
        source_id: "dart_ds005",
        source_revision: "dart_ds005:fixture:0",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    let batch = corporate_actions_batch(&[row]).expect("batch");
    commit_partition(&CommitRequest {
        root,
        dataset: "corporate_actions",
        partition: "market=KR/period=2025",
        batches: &[batch],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "edge-price-basis",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("corporate actions committed");

    let rows = price_basis::read_corporate_actions(root, MarketId::Kr).expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, CorporateActionKind::Split);
    assert!(
        price_basis::read_corporate_actions(root, MarketId::Us)
            .expect("none")
            .is_empty()
    );
    let ledger = price_basis::load_ledger(root, MarketId::Kr).expect("ledger");
    assert_eq!(ledger.row_count(), 1);
    assert!(ledger.unmapped.is_empty());
    assert_eq!(ledger.tickers().into_iter().collect::<Vec<_>>(), ["000200"]);
    let (found, found_rows) = ledger
        .for_ticker("000200", (START + 500) * DAY_NS)
        .expect("the lane's id");
    assert_eq!(found, id.as_str());
    assert_eq!(found_rows, rows.as_slice());
    assert!(
        ledger.for_ticker("000200", from_ns - 1).is_none(),
        "before the window"
    );
    assert!(ledger.for_ticker("000100", from_ns).is_none());
}

/// SB-14 (lead 97, 2026-10-12): an instrument's own history starts at its last knowable
/// `IDENTITY_CHANGE` — the bars before it are another security's, so neither their events nor
/// their sessions are counted — while a `DATA_ERROR` on the new security's bars still only
/// splits that history, and what is left is the edge of a lane that starts there. One rule for
/// the lake's edge job and the chart's `self` (`instrument_edge_view`).
#[test]
fn an_identity_change_starts_the_instruments_own_history() {
    use stock_analysis::edge::{instrument_edge_view, own_history_from};
    use stock_data::adjust::{BreakVerdict, BreakVerdictKind};

    // A US lane of 260 sessions whose prices halve from bar 200 on (a break nothing explains).
    let raw = walk(260, 23, Some(200), None);
    let (bars, days) = kernel(&raw);
    let at = price_basis::as_of(MarketId::Us, bars[bars.len() - 1].ts_ns() + DAY_NS);
    let id = "US-000000123";
    let verdict = |index: usize, kind: BreakVerdictKind| BreakVerdict {
        verdict_id: format!("US:{id}:{index}"),
        instrument_id: id.to_string(),
        ticker: "ABVX".to_string(),
        session_date: days[index],
        kind,
        available_at_ns: 0,
        ingested_at_ns: 0,
        revision: 0,
    };
    let verdicts = vec![
        verdict(80, BreakVerdictKind::IdentityChange),
        verdict(200, BreakVerdictKind::DataError),
    ];
    let ledger = |verdicts: Vec<BreakVerdict>| {
        Ledger::from_parts(
            Vec::new(),
            vec![("ABVX".to_string(), id.to_string(), 0, None)],
        )
        .with_verdicts(verdicts)
    };
    let view_of = |bars: &[Bar], days: &[i32], ledger: &Ledger| {
        price_basis::view("ABVX", MarketId::Us, bars, days, None, ledger, &[], &at).expect("view")
    };

    // No verdict: the whole lane, one segment (the US break is flagged, not cut).
    let plain = view_of(&bars, &days, &ledger(Vec::new()));
    assert_eq!(own_history_from(&plain), 0);
    let edge = instrument_edge_view(&plain, &days, None).expect("edge");
    assert_eq!(edge.sessions, days);
    assert_eq!(edge.segments, 1);

    // The identity change at bar 80 and the break at 200 found a data error.
    let checked = view_of(&bars, &days, &ledger(verdicts.clone()));
    assert_eq!(checked.cuts.len(), 2, "{:?}", checked.cuts);
    assert_eq!(own_history_from(&checked), 80);
    let edge = instrument_edge_view(&checked, &days, None).expect("edge");
    assert_eq!(edge.sessions, days[80..]);
    assert_eq!(
        edge.segments, 2,
        "the data error splits the new security's history"
    );
    assert_eq!(edge.cuts, vec![(days[200], CensorReason::PriceBreak)]);
    assert!(
        edge.events
            .iter()
            .all(|e| e.event.idx >= 80 && e.segment < 2)
    );

    // The edge of a lane that starts at the identity change, its indices on the whole lane.
    let tail = view_of(&bars[80..], &days[80..], &ledger(verdicts));
    let tail = instrument_edge_view(&tail, &days[80..], None).expect("edge");
    let shift = |i: usize| i + 80;
    let shifted = InstrumentEdge {
        events: tail
            .events
            .iter()
            .map(|d| DatedEvent {
                event: EdgeEvent {
                    anchor_confirmed_idx: shift(d.event.anchor_confirmed_idx),
                    idx: shift(d.event.idx),
                    label_from: shift(d.event.label_from),
                    window_end: shift(d.event.window_end),
                    resolved_idx: d.event.resolved_idx.map(shift),
                    ..d.event
                },
                ..*d
            })
            .collect(),
        ..tail
    };
    same(&edge, &shifted);
}

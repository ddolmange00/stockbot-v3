//! Golden: the tiered tape (`stock_stream::tape`) against a scripted quote
//! API — no socket, no credential, no KIS endpoint.
//!
//! What is pinned: a first contact pages back to the open and writes the
//! day's complete minutes in order (the forming minute never, a no-trade
//! minute never, the domestic turnover chain from the cumulative value); a
//! live lane's next poll writes only the new minutes and a changed recent one
//! as its next revision; at an `M15` boundary the instrument the socket does
//! not carry gets a REST book before its minutes and the one it carries does
//! not; the US tape keeps the regular session at scale 4, the 16:00:00 close
//! minute (13:00:00 on an early close) included, and rates a bar by its
//! turnover check alone (2026-10-05; until then every US bar was
//! `DEGRADED`); the rows land in `bars_rest`, not `bars`, and a restarted
//! writer continues the partition; the extended sessions' minutes (US pre-
//! and after-market, KR after-market) land in `bars_rest_ext` and never in
//! `bars_rest`, the KR after-market's first minute chaining its turnover
//! across the close, an extended cycle spending at most
//! `EXT_CALLS_PER_MINUTE` calls, the lots and working orders first every
//! cycle, the rest resuming where it stopped, a lot's US first contact paged
//! back to the pre-market's open, an answer without an extended minute
//! counted; the collector's tiers count every demand as socket, REST or
//! unfed; and what a live lane received past its bars (`bars_rest_coverage`,
//! a zero-volume tail only) rides in the same batch as its bars, never past
//! the page's complete minutes, committed after them — received through the
//! later of the newest bar and the coverage, a restarted writer continuing.

mod common;

use std::collections::VecDeque;

use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, NO_URGENCY};
use stock_provider::quote::QuoteQualityKind;
use stock_stream::collector::{
    DemandLine, TapeWriters, commit_tape_batch, tape_targets, tier_view,
};
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::hot::{BookFeed, HotConfig, HotSet, UsVenue};
use stock_stream::pipeline::{BARS_DATASET, BarRow, LakeWriter, read_committed_bars_in};
use stock_stream::rest::RestStats;
use stock_stream::rest_coverage::{
    RestCoverageWriter, read_committed_rest_coverage, received_through, rows_as_of,
};
use stock_stream::tape::{
    AFTER_CLOSE_NS, BACKFILL_RESERVE, EXT_CALLS_PER_MINUTE, KR_BOOK_TR, KR_MAX_PAGES, KR_MINUTE_TR,
    LaneState, QuoteApi, TAIL_WINDOW, TAPE_DATASET, TAPE_SOURCE_ID, Tape, TapeBatch, TapeTarget,
    TapeView, US_MINUTE_TR, merge_views, parse_kr_book, parse_us_minutes, tape_key_of,
    targets_of_key,
};
use tokio::sync::mpsc;

const SECOND: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * SECOND;

/// A scripted quote API: answers in order, checks each TR, and advances its
/// clock 100 ms a call from a stated instant.
struct Scripted {
    answers: VecDeque<(&'static str, Value)>,
    now: i64,
    calls: Vec<(String, Vec<(String, String)>)>,
}

impl Scripted {
    fn new(now: i64) -> Scripted {
        Scripted {
            answers: VecDeque::new(),
            now,
            calls: Vec::new(),
        }
    }

    fn answer(&mut self, tr: &'static str, body: Value) {
        self.answers.push_back((tr, body));
    }

    fn trs(&self) -> Vec<&str> {
        self.calls.iter().map(|(tr, _)| tr.as_str()).collect()
    }

    fn param(&self, call: usize, key: &str) -> String {
        self.calls[call]
            .1
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    }
}

impl QuoteApi for Scripted {
    fn get(
        &mut self,
        _path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        self.calls.push((
            tr_id.to_string(),
            params
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ));
        self.now += SECOND / 10;
        let answer = match self.answers.pop_front() {
            Some((tr, body)) if tr == tr_id => Ok(body),
            Some((tr, _)) => Err(StreamError::Rest {
                reason: format!("scripted {tr}, called {tr_id}"),
            }),
            None => Err(StreamError::Rest {
                reason: format!("no answer scripted for {tr_id}"),
            }),
        };
        std::future::ready(answer)
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        Ok(self.now)
    }

    fn stats(&self) -> RestStats {
        RestStats {
            calls: self.calls.len() as u64,
            ..RestStats::default()
        }
    }
}

fn kr_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session")
}

fn us_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Us, "2026-09-28", true, false).expect("session")
}

/// Local `HH:MM:SS` of the session as Unix ns.
fn at(session: &SessionSpec, h: i64, m: i64, s: i64) -> i64 {
    session.midnight_ns() + ((h * 60 + m) * 60 + s) * SECOND
}

/// One KR chart row: `(label, open, high, low, close, volume, cumulative value)`.
fn kr_row(label: &str, ohlc: [i64; 4], volume: i64, cumulative: i64) -> Value {
    json!({
        "stck_bsop_date": "20260928",
        "stck_cntg_hour": label,
        "stck_oprc": ohlc[0].to_string(),
        "stck_hgpr": ohlc[1].to_string(),
        "stck_lwpr": ohlc[2].to_string(),
        "stck_prpr": ohlc[3].to_string(),
        "cntg_vol": volume.to_string(),
        "acml_tr_pbmn": cumulative.to_string(),
    })
}

fn page(mut rows: Vec<Value>) -> Value {
    rows.reverse(); // newest first, as KIS answers
    json!({"rt_cd": "0", "msg_cd": "MCA00000", "output2": rows})
}

fn target(id: &str, ws_held: bool) -> TapeTarget {
    TapeTarget {
        instrument_id: id.to_string(),
        us_venue: None,
        ws_held,
        book_due: true,
        held_due: false,
        exit_due: false,
        pre_open_due: false,
    }
}

async fn run_cycle(
    tape: &mut Tape,
    api: &mut Scripted,
    targets: &[TapeTarget],
    boundary: bool,
) -> Vec<TapeBatch> {
    let (sink, mut rows) = mpsc::channel(64);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(50);
    tape.cycle(api, targets, boundary, deadline, &sink)
        .await
        .expect("cycle");
    drop(sink);
    let mut out = Vec::new();
    while let Some(batch) = rows.recv().await {
        out.push(batch);
    }
    out
}

fn bars(batches: &[TapeBatch]) -> Vec<BarRow> {
    let mut out: Vec<BarRow> = batches
        .iter()
        .flat_map(|batch| batch.bars.iter().flat_map(|unit| unit.rows.clone()))
        .collect();
    out.sort_by_key(|row| (row.instrument_id.clone(), row.ts_ns, row.revision));
    out
}

/// The extended-session bars of `batches` (`bars_rest_ext`).
fn ext_bars(batches: &[TapeBatch]) -> Vec<BarRow> {
    let mut out: Vec<BarRow> = batches
        .iter()
        .flat_map(|batch| batch.ext_bars.iter().flat_map(|unit| unit.rows.clone()))
        .collect();
    out.sort_by_key(|row| (row.instrument_id.clone(), row.ts_ns, row.revision));
    out
}

/// `(label minute offset from 09:00, revision, quality, turnover)`.
fn shape(session: &SessionSpec, rows: &[BarRow]) -> Vec<(i64, u32, String, Option<i64>)> {
    rows.iter()
        .map(|row| {
            (
                (row.ts_ns - at(session, 9, 0, 0)) / MINUTE,
                row.revision,
                row.quality.clone(),
                row.turnover,
            )
        })
        .collect()
}

#[tokio::test]
async fn kr_first_contact_pages_to_the_open_then_polls_only_the_new_minutes() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, true);
    let rest = target("000070", false);
    let socket = target("005930", true);

    // 09:05:02: 09:00..09:04 complete, 09:05 forming. One short page each:
    // it reaches the open.
    let minutes_a = vec![
        kr_row("090000", [1000, 1002, 999, 1000], 100, 100_000),
        // No trade: no bar, but the chain carries it.
        kr_row("090100", [1000, 1000, 1000, 1000], 0, 100_000),
        kr_row("090200", [1005, 1012, 1005, 1010], 50, 150_500),
        // 10,000 over 10 shares is 1,000, below the bar's low 1,005: not this
        // minute's value — turnover absent, DEGRADED.
        kr_row("090300", [1006, 1010, 1005, 1008], 10, 160_500),
        kr_row("090400", [1008, 1012, 1006, 1010], 20, 180_700),
        kr_row("090500", [1010, 1011, 1009, 1011], 3, 183_733),
    ];
    let mut api = Scripted::new(at(&session, 9, 5, 2));
    api.answer(KR_MINUTE_TR, page(minutes_a.clone()));
    api.answer(KR_MINUTE_TR, page(minutes_a));
    let first = run_cycle(&mut tape, &mut api, &[rest.clone(), socket.clone()], false).await;
    assert_eq!(
        api.trs(),
        [KR_MINUTE_TR, KR_MINUTE_TR],
        "no book off the boundary"
    );
    assert_eq!(
        api.param(0, "FID_INPUT_HOUR_1"),
        "090502",
        "anchored at the fetch"
    );
    assert_eq!(tape.lane_state("000070"), Some(LaneState::Live));
    let written = bars(&first);
    let rest_rows: Vec<BarRow> = written
        .iter()
        .filter(|row| row.instrument_id == "000070")
        .cloned()
        .collect();
    assert_eq!(
        shape(&session, &rest_rows),
        [
            (0, 0, "HEALTHY".to_string(), Some(100_000)),
            (2, 0, "HEALTHY".to_string(), Some(50_500)),
            (3, 0, "DEGRADED".to_string(), None),
            (4, 0, "HEALTHY".to_string(), Some(20_200)),
        ]
    );
    let row = &rest_rows[0];
    assert_eq!(
        (row.source_id.as_str(), row.price_scale, row.market.as_str()),
        (TAPE_SOURCE_ID, 0, "KR")
    );
    assert_eq!(
        row.pit_available_at_ns,
        row.ingested_at_ns.expect("receipt")
    );
    assert!(
        row.pit_available_at_ns > row.ts_ns + MINUTE,
        "known after its minute ended"
    );
    for unit in first.iter().flat_map(|batch| batch.bars.iter()) {
        assert!(
            unit.partition
                .starts_with("market=KR/tf=M1/date=2026-09-28/bucket=")
        );
        assert!(
            unit.source_revisions
                .iter()
                .any(|r| r.starts_with("kis-rest:FHKST03010200:"))
        );
    }

    // 09:15:02, an M15 boundary: 09:04 was revised, 09:05..09:14 closed.
    let mut minutes_b = vec![
        kr_row("090400", [1008, 1012, 1006, 1010], 25, 185_750),
        kr_row("090500", [1010, 1011, 1009, 1011], 5, 190_800),
    ];
    let mut cumulative = 190_800;
    for minute in 6..=15 {
        cumulative += 10_100;
        minutes_b.push(kr_row(
            &format!("09{minute:02}00"),
            [1010, 1011, 1009, 1010],
            10,
            cumulative,
        ));
    }
    let book = json!({"rt_cd": "0", "output1": {
        "askp1": "1011", "bidp1": "1010", "askp_rsqn1": "30", "bidp_rsqn1": "40",
        "aspr_acpt_hour": "091501"
    }});
    let mut api = Scripted::new(at(&session, 9, 15, 2));
    api.answer(KR_BOOK_TR, book);
    api.answer(KR_MINUTE_TR, page(minutes_b.clone()));
    api.answer(KR_MINUTE_TR, page(minutes_b));
    let second = run_cycle(&mut tape, &mut api, &[rest, socket], true).await;
    assert_eq!(
        api.trs(),
        [KR_BOOK_TR, KR_MINUTE_TR, KR_MINUTE_TR],
        "the REST tier's book before its minutes; none for the socket's"
    );
    let rest_rows: Vec<BarRow> = bars(&second)
        .into_iter()
        .filter(|row| row.instrument_id == "000070")
        .collect();
    let minutes: Vec<(i64, u32)> = shape(&session, &rest_rows)
        .into_iter()
        .map(|(minute, revision, _, _)| (minute, revision))
        .collect();
    assert_eq!(
        minutes[0],
        (4, 1),
        "the changed minute is its next revision"
    );
    assert_eq!(minutes[1..].first(), Some(&(5, 0)));
    assert_eq!(minutes.last(), Some(&(14, 0)), "09:15 is still forming");
    assert_eq!(rest_rows[0].turnover, Some(25_250));

    let quotes: Vec<_> = second
        .iter()
        .flat_map(|batch| batch.quotes.iter().flat_map(|unit| unit.rows.clone()))
        .collect();
    assert_eq!(quotes.len(), 1);
    let quote = &quotes[0];
    assert_eq!(quote.instrument_id, "000070");
    assert_eq!(quote.quality, QuoteQualityKind::Normal);
    assert_eq!((quote.bid_price, quote.ask_price), (Some(1010), Some(1011)));
    assert_eq!(
        quote.occurred_at_ns,
        at(&session, 9, 15, 1),
        "the book's own change"
    );
    assert!(quote.pit_available_at_ns >= at(&session, 9, 15, 2));
    assert_eq!(quote.source_id, TAPE_SOURCE_ID);
    // Only level one is published here: no depth sums (quotes.v2).
    assert_eq!((quote.bid_depth, quote.ask_depth), (None, None));
}

/// A first contact at 12:30 pages the whole morning back to the open (eight
/// pages of 30) and writes it in order in one commit: 210 minutes, the
/// forming 12:30 excluded.
#[tokio::test]
async fn a_midday_first_contact_pages_back_to_the_open_and_writes_in_order() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let row = |minute: i64| {
        let label = format!("{:02}{:02}00", 9 + minute / 60, minute % 60);
        kr_row(&label, [1000, 1000, 1000, 1000], 1, 1_000 * (minute + 1))
    };
    let mut api = Scripted::new(at(&session, 12, 30, 2));
    for index in 0..7 {
        let from = 181 - 30 * index;
        api.answer(KR_MINUTE_TR, page((from..from + 30).map(row).collect()));
    }
    // The last page holds the open alone: short, the day starts here.
    api.answer(KR_MINUTE_TR, page(vec![row(0)]));
    let written = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    assert_eq!(api.calls.len(), 8);
    assert_eq!(
        api.param(1, "FID_INPUT_HOUR_1"),
        "120000",
        "the next page is one minute below"
    );
    assert_eq!(tape.lane_state("000070"), Some(LaneState::Live));
    let rows = bars(&written);
    assert_eq!(rows.len(), 210, "09:00..12:29");
    assert_eq!(
        rows.first().map(|row| row.ts_ns),
        Some(at(&session, 9, 0, 0))
    );
    assert!(
        rows.windows(2).all(|pair| pair[0].ts_ns < pair[1].ts_ns),
        "in order"
    );
    assert!(
        rows.iter()
            .all(|row| row.quality == "HEALTHY" && row.turnover == Some(1_000))
    );
}

/// A live lane away longer than the page cap (14 KR pages; US 6 x 120
/// minutes) did not page back to the newest minute it held: it writes no bar
/// and states no coverage, pages on toward the open from the page it reached,
/// and writes only once the minutes between are held — a bar proves every
/// minute before it (`bars_rest_coverage`), so a newer bar past a gap would
/// claim minutes nobody received.
#[tokio::test]
async fn a_live_lane_past_the_page_cap_pages_back_before_it_writes() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let row = |minute: i64| {
        let label = format!("{:02}{:02}00", 9 + minute / 60, minute % 60);
        kr_row(&label, [1000, 1000, 1000, 1000], 1, 1_000 * (minute + 1))
    };

    // 09:03:02 — a short page reaching the open: live, 09:00..09:02 written
    // (09:03 forming).
    let mut api = Scripted::new(at(&session, 9, 3, 2));
    api.answer(KR_MINUTE_TR, page((0..=3).map(row).collect()));
    let first = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    assert_eq!(tape.lane_state("000070"), Some(LaneState::Live));
    assert_eq!(bars(&first).len(), 3);

    // 14:20:02 — away since then: each of the 14 pages ends above 09:02, the
    // newest minute held, so 09:03..13:49 were not received.
    let mut api = Scripted::new(at(&session, 14, 20, 2));
    for _ in 0..KR_MAX_PAGES {
        api.answer(KR_MINUTE_TR, page((290..320).map(row).collect()));
    }
    let away = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    assert_eq!(api.calls.len(), KR_MAX_PAGES);
    assert_eq!(tape.lane_state("000070"), Some(LaneState::Backfilling));
    assert!(bars(&away).is_empty(), "no bar past the gap");
    assert!(
        away.iter().all(|batch| batch.coverage.is_empty()),
        "no coverage past the gap"
    );
    // Its mark says so (the collector's health row, `lane_cause`): received from the open
    // through 09:03, paged back to 13:50, and no "seen" minute — the rows it holds past the gap
    // say nothing of the minutes between.
    let mark = tape.view().lanes[0].clone();
    assert_eq!(
        (
            mark.gap_after_ns,
            mark.paged_back_to_ns,
            mark.last_seen_end_ns
        ),
        (
            Some(at(&session, 9, 3, 0)),
            Some(at(&session, 13, 50, 0)),
            None
        )
    );

    // 14:21:02 — it resumes one minute below the page it reached and pages to
    // the open (here one page down to 09:00): live again, 09:03..14:20 written
    // in order, the gap included.
    let mut api = Scripted::new(at(&session, 14, 21, 2));
    api.answer(KR_MINUTE_TR, page((0..=321).map(row).collect()));
    let back = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    assert_eq!(
        api.param(0, "FID_INPUT_HOUR_1"),
        "134900",
        "below the page it reached"
    );
    assert_eq!(tape.lane_state("000070"), Some(LaneState::Live));
    let rows = bars(&back);
    assert_eq!(
        rows.first().map(|row| row.ts_ns),
        Some(at(&session, 9, 3, 0))
    );
    assert_eq!(rows.len(), 318, "09:03..14:20");
    let mark = tape.view().lanes[0].clone();
    assert_eq!(
        (
            mark.gap_after_ns,
            mark.paged_back_to_ns,
            mark.last_seen_end_ns
        ),
        (None, None, Some(at(&session, 14, 21, 0)))
    );
    assert!(
        rows.windows(2)
            .all(|pair| pair[1].ts_ns - pair[0].ts_ns == MINUTE)
    );
}

#[tokio::test]
async fn us_keeps_the_regular_session_at_scale_four_and_healthy() {
    let session = us_session();
    let row = |label: &str, price: &str, volume: &str| {
        json!({"xymd": "20260928", "xhms": label, "kymd": "20260928", "khms": "000000",
               "open": price, "high": price, "low": price, "last": price,
               "evol": volume, "eamt": "1852.3"})
    };
    let mut rows = vec![
        json!({"xymd": "20260926", "xhms": "155900", "open": "1", "high": "1",
                                "low": "1", "last": "1", "evol": "1", "eamt": "1"}),
    ];
    for minute in 28..=36 {
        rows.push(row(&format!("09{minute:02}00"), "185.23", "10"));
    }
    rows.reverse();
    let body = json!({"rt_cd": "0", "output2": rows});
    let (parsed, held, earliest) = parse_us_minutes(&body, &session);
    assert_eq!(held, 10);
    assert_eq!(earliest.as_deref(), Some("20260926155900"));
    assert_eq!(parsed.len(), 9, "the other day's row is not the session's");

    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 9, 36, 2));
    api.answer(US_MINUTE_TR, body);
    let written = run_cycle(
        &mut tape,
        &mut api,
        &[TapeTarget {
            instrument_id: "AAPL".to_string(),
            us_venue: Some(UsVenue::Nas),
            ws_held: false,
            book_due: true,
            held_due: false,
            exit_due: false,
            pre_open_due: false,
        }],
        false,
    )
    .await;
    assert_eq!(api.param(0, "EXCD"), "NAS");
    assert_eq!(
        (api.param(0, "NEXT"), api.param(0, "KEYB")),
        (String::new(), String::new())
    );
    let rows = bars(&written);
    let starts: Vec<i64> = rows
        .iter()
        .map(|row| (row.ts_ns - at(&session, 9, 30, 0)) / MINUTE)
        .collect();
    assert_eq!(
        starts,
        [0, 1, 2, 3, 4, 5],
        "09:30..09:35; pre-market and forming out"
    );
    // 1,852.3 for 10 shares = 185.23, inside the bar: the turnover is kept and
    // the bar HEALTHY — the websocket's and the minute history's rule.
    assert!(
        rows.iter()
            .all(|row| row.quality == "HEALTHY" && row.price_scale == 4)
    );
    assert_eq!(
        (rows[0].close, rows[0].turnover),
        (1_852_300, Some(18_523_000))
    );
}

/// One US chart row of `date` (`YYYYMMDD`): `(label, price, volume, eamt)`.
fn us_row(date: &str, label: &str, price: &str, volume: &str, eamt: &str) -> Value {
    json!({"xymd": date, "xhms": label, "kymd": date, "khms": "000000",
           "open": price, "high": price, "low": price, "last": price,
           "evol": volume, "eamt": eamt})
}

/// A first contact at `now` over one page holding the day before's last row
/// (so the page reaches the open) and `rows` of the session; the bars written.
async fn us_first_contact(session: &SessionSpec, now: i64, rows: Vec<Value>) -> Vec<BarRow> {
    let mut page_rows = vec![us_row("20200101", "155900", "1", "1", "1")];
    page_rows.extend(rows);
    page_rows.reverse();
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(now);
    api.answer(US_MINUTE_TR, json!({"rt_cd": "0", "output2": page_rows}));
    let written = run_cycle(
        &mut tape,
        &mut api,
        &[TapeTarget {
            instrument_id: "AAPL".to_string(),
            us_venue: Some(UsVenue::Nas),
            ws_held: false,
            book_due: true,
            held_due: false,
            exit_due: false,
            pre_open_due: false,
        }],
        false,
    )
    .await;
    bars(&written)
}

/// The shape of the 2026-10-05 raw probe (AAPL NAS 2026-10-02): the 16:00:00
/// row — the closing cross, 7,981,514 shares against 501,129 the minute
/// before — is the regular session's last minute and is written once it has
/// settled (the 16:01:02 poll, inside the after-close polling tail); 16:01 and
/// later are the after-market and never reach `bars_rest`.
#[tokio::test]
async fn us_writes_the_closing_cross_minute_and_nothing_after_it() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let rows = vec![
        us_row("20261002", "155900", "257.2000", "501129", "128890378.8"),
        us_row("20261002", "160000", "257.2000", "7981514", "2052845400.8"),
        us_row("20261002", "160100", "257.2000", "1313", "337703.6"),
        us_row("20261002", "160200", "257.2000", "900", "231480"),
    ];
    // At 16:01:02 the 16:00 minute has settled; the 16:01 one is still forming.
    let early = us_first_contact(&session, at(&session, 16, 1, 2), rows.clone()).await;
    assert_eq!(
        early.iter().map(|row| row.ts_ns).collect::<Vec<_>>(),
        [at(&session, 15, 59, 0), at(&session, 16, 0, 0)]
    );
    // Two minutes later 16:01 and 16:02 are complete — and after the close.
    let late = us_first_contact(&session, at(&session, 16, 3, 2), rows).await;
    let starts = |rows: &[BarRow]| rows.iter().map(|row| row.ts_ns).collect::<Vec<_>>();
    assert_eq!(starts(&late), starts(&early));
    assert!(late.iter().all(|row| row.quality == "HEALTHY"));
    let cross = &late[1];
    assert_eq!(cross.volume, 7_981_514);
    assert_eq!(cross.quality, "HEALTHY");
    assert_eq!(cross.turnover, Some(20_528_454_008_000));
    assert!(
        at(&session, 16, 1, 2) <= session.midnight_ns() + 16 * 3_600 * SECOND + AFTER_CLOSE_NS,
        "the poll that writes the close minute lies inside the after-close tail"
    );
}

/// A class share is asked for as KIS spells it (`SYMB` `BRK/B`) and written
/// under the instrument (`BRK.B`).
#[tokio::test]
async fn a_us_class_share_is_asked_for_as_kis_spells_it_and_written_as_the_instrument() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let mut page_rows = vec![
        us_row("20200101", "155900", "1", "1", "1"),
        us_row("20261002", "155900", "502.6500", "1000", "502650"),
    ];
    page_rows.reverse();
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 16, 1, 2));
    api.answer(US_MINUTE_TR, json!({"rt_cd": "0", "output2": page_rows}));
    let target = TapeTarget {
        instrument_id: "BRK.B".to_string(),
        us_venue: Some(UsVenue::Nys),
        ws_held: false,
        book_due: true,
        held_due: false,
        exit_due: false,
        pre_open_due: false,
    };
    let written = run_cycle(&mut tape, &mut api, &[target], false).await;
    assert_eq!(api.param(0, "SYMB"), "BRK/B");
    assert_eq!(api.param(0, "EXCD"), "NYS");
    let rows = bars(&written);
    assert!(!rows.is_empty(), "the minute is written");
    assert!(
        rows.iter().all(|row| row.instrument_id == "BRK.B"),
        "{rows:?}"
    );
}

fn us_target(id: &str) -> TapeTarget {
    TapeTarget {
        instrument_id: id.to_string(),
        us_venue: Some(UsVenue::Nas),
        ws_held: false,
        book_due: true,
        held_due: false,
        exit_due: false,
        pre_open_due: false,
    }
}

/// One US page at `now` over `rows` (the day before's last row first, so the
/// page reaches before the open): the tape after its cycle and what it wrote.
async fn us_contact(session: &SessionSpec, now: i64, rows: Vec<Value>) -> (Tape, Vec<TapeBatch>) {
    let mut page_rows = vec![us_row("20200101", "155900", "1", "1", "1")];
    page_rows.extend(rows);
    page_rows.reverse();
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(now);
    api.answer(US_MINUTE_TR, json!({"rt_cd": "0", "output2": page_rows}));
    let written = run_cycle(&mut tape, &mut api, &[us_target("AAPL")], false).await;
    (tape, written)
}

/// The after-market's minutes of the probe's day go to `bars_rest_ext` — at
/// scale 4, `kis-rest`, rated by the same turnover check — and the regular
/// tape is what it was: 15:59 and the 16:00:00 closing cross, nothing after.
#[tokio::test]
async fn us_after_market_minutes_go_to_bars_rest_ext_never_to_bars_rest() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let rows = vec![
        us_row("20261002", "155900", "257.2000", "501129", "128890378.8"),
        us_row("20261002", "160000", "257.2000", "7981514", "2052845400.8"),
        us_row("20261002", "160100", "257.2000", "1313", "337703.6"),
        us_row("20261002", "160200", "257.2000", "900", "1"),
    ];
    let (tape, written) = us_contact(&session, at(&session, 16, 3, 2), rows).await;
    let starts = |rows: &[BarRow]| rows.iter().map(|row| row.ts_ns).collect::<Vec<_>>();
    assert_eq!(
        starts(&bars(&written)),
        [at(&session, 15, 59, 0), at(&session, 16, 0, 0)]
    );
    let ext = ext_bars(&written);
    assert_eq!(
        starts(&ext),
        [at(&session, 16, 1, 0), at(&session, 16, 2, 0)]
    );
    assert!(
        ext.iter()
            .all(|row| row.source_id == TAPE_SOURCE_ID && row.price_scale == 4)
    );
    assert_eq!(
        ext.iter()
            .map(|row| row.quality.as_str())
            .collect::<Vec<_>>(),
        ["HEALTHY", "DEGRADED"],
        "the same turnover check: 16:02's eamt is not its value"
    );
    assert_eq!(tape.view().ext_bars, 2);
    assert_eq!(tape.view().bars, 2);
    assert_eq!(tape.view().phase, Some("AFTER"));
    assert_eq!(tape.view().ext_calls, 1);
    assert_eq!(tape.view().ext_empty_answers, 0);
}

/// A first contact in the pre-market: its first page already reaches before
/// the open, so the lane is live after it and writes the page's complete
/// pre-market minutes to `bars_rest_ext` — none to `bars_rest`.
#[tokio::test]
async fn a_us_pre_market_first_contact_goes_live_on_one_page() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let rows = vec![
        us_row("20261002", "070900", "250.0000", "100", "25000"),
        us_row("20261002", "071000", "250.0000", "200", "50000"),
        us_row("20261002", "071100", "250.0000", "300", "75000"),
    ];
    let (tape, written) = us_contact(&session, at(&session, 7, 12, 2), rows).await;
    assert_eq!(tape.lane_state("AAPL"), Some(LaneState::Live));
    assert!(bars(&written).is_empty());
    assert_eq!(
        ext_bars(&written)
            .iter()
            .map(|row| (row.ts_ns, row.volume, row.quality.as_str()))
            .collect::<Vec<_>>(),
        [
            (at(&session, 7, 9, 0), 100, "HEALTHY"),
            (at(&session, 7, 10, 0), 200, "HEALTHY"),
            (at(&session, 7, 11, 0), 300, "HEALTHY"),
        ]
    );
    assert_eq!(tape.view().phase, Some("PRE"));
}

/// A lot's or a working order's first contact (`held_due`) in the pre-market
/// pages back to the pre-market's open (04:00 ET) — the extended-session
/// stop reads those minutes — where another target goes live on its first
/// page.
#[tokio::test]
async fn a_us_lots_first_contact_pages_back_to_the_pre_market_open() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let first_page = || {
        json!({"rt_cd": "0", "output2": [
            us_row("20261002", "071100", "250.0000", "300", "75000"),
            us_row("20261002", "071000", "250.0000", "200", "50000"),
        ]})
    };
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 7, 12, 2));
    api.answer(US_MINUTE_TR, first_page());
    api.answer(
        US_MINUTE_TR,
        json!({"rt_cd": "0", "output2": [
            us_row("20261002", "040100", "249.0000", "20", "4980"),
            us_row("20261002", "040000", "249.0000", "10", "2490"),
            us_row("20261001", "195900", "248.0000", "1", "248"),
        ]}),
    );
    let lot = TapeTarget {
        held_due: true,
        ..us_target("LOT")
    };
    let written = run_cycle(&mut tape, &mut api, &[lot], false).await;
    assert_eq!(api.calls.len(), 2, "the lot pages on past the regular open");
    assert_eq!(api.param(1, "NEXT"), "1");
    assert_eq!(tape.lane_state("LOT"), Some(LaneState::Live));
    assert_eq!(
        ext_bars(&written)
            .iter()
            .map(|row| row.ts_ns)
            .collect::<Vec<_>>(),
        [
            at(&session, 4, 0, 0),
            at(&session, 4, 1, 0),
            at(&session, 7, 10, 0),
            at(&session, 7, 11, 0),
        ]
    );
    // Another target: live on the same first page, nothing paged for.
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 7, 12, 2));
    api.answer(US_MINUTE_TR, first_page());
    run_cycle(&mut tape, &mut api, &[us_target("AAPL")], false).await;
    assert_eq!(api.calls.len(), 1);
    assert_eq!(tape.lane_state("AAPL"), Some(LaneState::Live));
}

/// An extended poll whose answer holds no extended-session minute is counted
/// (an empty after-market is "no minutes", not an error).
#[tokio::test]
async fn an_extended_answer_without_extended_minutes_is_counted() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let rows = vec![
        us_row("20261002", "155800", "257.2000", "10", "2572"),
        us_row("20261002", "155900", "257.2000", "10", "2572"),
    ];
    let (tape, written) = us_contact(&session, at(&session, 16, 10, 2), rows).await;
    assert!(ext_bars(&written).is_empty());
    assert_eq!(bars(&written).len(), 2);
    assert_eq!(tape.view().ext_empty_answers, 1);
}

/// An extended cycle spends at most `EXT_CALLS_PER_MINUTE` calls and the next
/// one starts at the first target it did not reach, so every target is polled
/// over successive minutes.
#[tokio::test]
async fn an_extended_cycle_stops_at_the_call_cap_and_the_next_resumes() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let cap = usize::try_from(EXT_CALLS_PER_MINUTE).expect("cap");
    let targets: Vec<TapeTarget> = (0..cap + 2)
        .map(|i| us_target(&format!("T{i:03}")))
        .collect();
    let page = || {
        json!({"rt_cd": "0", "output2": [
            us_row("20261002", "160100", "10.0000", "1", "10"),
            us_row("20200101", "155900", "1", "1", "1"),
        ]})
    };
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 16, 10, 2));
    for _ in 0..cap {
        api.answer(US_MINUTE_TR, page());
    }
    run_cycle(&mut tape, &mut api, &targets, false).await;
    assert_eq!(api.calls.len(), cap, "the cycle stops at the cap");
    assert_eq!(tape.view().ext_capped_cycles, 1);
    assert_eq!(tape.view().ext_calls, EXT_CALLS_PER_MINUTE);
    assert_eq!(api.param(cap - 1, "SYMB"), format!("T{:03}", cap - 1));
    // The next minute starts where this one stopped.
    api.calls.clear();
    api.answer(US_MINUTE_TR, page());
    api.answer(US_MINUTE_TR, page());
    api.now = at(&session, 16, 11, 2);
    let mut answered = vec![api.answers.len()];
    let (sink, mut rows) = mpsc::channel(64);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(50);
    // Two answers scripted: the third call fails (an instrument's failure,
    // recorded) — only the first two calls matter here.
    let _ = tape.cycle(&mut api, &targets, false, deadline, &sink).await;
    drop(sink);
    while rows.recv().await.is_some() {}
    answered.push(api.answers.len());
    assert_eq!(answered, [2, 0]);
    assert_eq!(api.param(0, "SYMB"), format!("T{cap:03}"));
    assert_eq!(api.param(1, "SYMB"), format!("T{:03}", cap + 1));
}

/// The lots and working orders (`held_due`) are polled first in every
/// extended cycle, whatever the cursor — the extended-session stop reads
/// their minutes — and the other targets resume where the last capped cycle
/// stopped.
#[tokio::test]
async fn an_extended_cycle_polls_the_lots_first_every_cycle() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-10-02", true, false).expect("session");
    let cap = usize::try_from(EXT_CALLS_PER_MINUTE).expect("cap");
    let mut targets: Vec<TapeTarget> = (0..=cap).map(|i| us_target(&format!("T{i:03}"))).collect();
    targets.push(TapeTarget {
        held_due: true,
        ..us_target("LOT")
    });
    let page = || {
        json!({"rt_cd": "0", "output2": [
            us_row("20261002", "160100", "10.0000", "1", "10"),
            us_row("20200101", "155900", "1", "1", "1"),
        ]})
    };
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 16, 10, 2));
    for _ in 0..cap {
        api.answer(US_MINUTE_TR, page());
    }
    run_cycle(&mut tape, &mut api, &targets, false).await;
    assert_eq!(api.calls.len(), cap, "the cycle stops at the cap");
    assert_eq!(
        api.param(0, "SYMB"),
        "LOT",
        "the lot first, though listed last"
    );
    assert_eq!(api.param(cap - 1, "SYMB"), format!("T{:03}", cap - 2));
    assert_eq!(tape.view().ext_capped_cycles, 1);
    // The next minute: the lot again, then the others from where this one stopped.
    api.calls.clear();
    for _ in 0..cap {
        api.answer(US_MINUTE_TR, page());
    }
    api.now = at(&session, 16, 11, 2);
    run_cycle(&mut tape, &mut api, &targets, false).await;
    assert_eq!(api.param(0, "SYMB"), "LOT");
    assert_eq!(api.param(1, "SYMB"), format!("T{:03}", cap - 1));
    assert_eq!(api.param(2, "SYMB"), format!("T{cap:03}"));
    assert_eq!(api.param(3, "SYMB"), "T000");
    assert_eq!(tape.view().ext_capped_cycles, 2);
}

/// The KR after-market from division `J`, in the shape the backfill read it
/// (`kis_minute.py`; lead 2026-10-02: J answers 18:00–19:59 for
/// `FHKST03010230`) — the live TR `FHKST03010200`'s own answer is pending
/// the 2026-10-05 18:30 probe. The minutes after 15:30 go to `bars_rest_ext`;
/// the first one chains its turnover to 15:30 across the close (the
/// backfill's label-order chain), the next to its neighbour; the regular
/// tape keeps 09:00 and the 15:30 closing auction.
#[tokio::test]
async fn kr_after_market_minutes_chain_across_the_close_into_bars_rest_ext() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 16, 3, 2));
    // A short page: the day's history ends in it, so the first contact is live.
    api.answer(
        KR_MINUTE_TR,
        page(vec![
            kr_row("090000", [100, 100, 100, 100], 10, 1_000),
            kr_row("153000", [100, 100, 100, 100], 100, 11_000),
            kr_row("160000", [100, 100, 100, 100], 5, 11_500),
            kr_row("160100", [100, 100, 100, 100], 4, 11_900),
        ]),
    );
    let written = run_cycle(&mut tape, &mut api, &[target("005930", false)], false).await;
    let regular = bars(&written);
    assert_eq!(
        regular.iter().map(|row| row.ts_ns).collect::<Vec<_>>(),
        [at(&session, 9, 0, 0), at(&session, 15, 30, 0)]
    );
    let ext = ext_bars(&written);
    assert_eq!(
        ext.iter()
            .map(|row| (row.ts_ns, row.turnover, row.quality.as_str()))
            .collect::<Vec<_>>(),
        [
            (at(&session, 16, 0, 0), Some(500), "HEALTHY"),
            (at(&session, 16, 1, 0), Some(400), "HEALTHY"),
        ]
    );
    assert_eq!(tape.view().phase, Some("AFTER"));
}

/// On an early-close day (2026-11-27) the close minute is 13:00:00: in, and
/// 13:01 out.
#[tokio::test]
async fn us_early_close_keeps_the_13_00_minute() {
    let session = SessionSpec::resolve(MarketId::Us, "2026-11-27", true, true).expect("session");
    let rows = vec![
        us_row("20261127", "125900", "100.0000", "10", "1000"),
        us_row("20261127", "130000", "100.0000", "5000", "500000"),
        us_row("20261127", "130100", "100.0000", "7", "700"),
    ];
    let written = us_first_contact(&session, at(&session, 13, 3, 2), rows).await;
    assert_eq!(
        written.iter().map(|row| row.ts_ns).collect::<Vec<_>>(),
        [at(&session, 12, 59, 0), at(&session, 13, 0, 0)]
    );
}

/// A US minute whose `eamt` cannot be its value (average price outside the
/// bar beyond its whole dollar) contradicts the prices: `DEGRADED`, its value
/// written as answered so a reader tells it from a missing one (lead 46
/// 2026-10-13 — `stock_data::volume_basis::trusted_turnover` takes none of it).
#[tokio::test]
async fn us_turnover_outside_the_bar_is_kept_and_degraded() {
    let session = us_session();
    let rows = vec![
        us_row("20260928", "093000", "185.2300", "10", "1852.3"),
        us_row("20260928", "093100", "185.2300", "10", "9999.9"),
    ];
    let written = us_first_contact(&session, at(&session, 9, 32, 2), rows).await;
    let shape: Vec<(String, Option<i64>)> = written
        .iter()
        .map(|row| (row.quality.clone(), row.turnover))
        .collect();
    assert_eq!(
        shape,
        [
            ("HEALTHY".to_string(), Some(18_523_000)),
            ("DEGRADED".to_string(), Some(99_999_000))
        ]
    );
}

/// KIS's US `eamt` is whole dollars (lead 46 2026-10-13, the 10-12 session: 36 % of the US
/// minutes `DEGRADED`, 96.6 % of them flat): a flat 12.3456 × 7 = 86.4192 USD minute stated as
/// `86` keeps its turnover and is `HEALTHY`; two dollars off is not rounding (`DEGRADED`, kept as
/// answered); a minute without `eamt` has sound prices — `HEALTHY` with no turnover — and the
/// view counts it apart.
#[tokio::test]
async fn a_flat_us_minute_with_whole_dollar_turnover_is_healthy() {
    let session = us_session();
    let rows = || {
        vec![
            us_row("20260928", "093000", "12.3456", "7", "86"),
            us_row("20260928", "093100", "12.3456", "7", "84"),
            us_row("20260928", "093200", "12.3456", "7", ""),
        ]
    };
    let (tape, _) = us_contact(&session, at(&session, 9, 33, 2), rows()).await;
    assert_eq!(
        (
            tape.view().us_turnover_missing,
            tape.view().us_turnover_out_of_tolerance
        ),
        (1, 1),
        "the view counts what the prices' quality does not show"
    );
    let written = us_first_contact(&session, at(&session, 9, 33, 2), rows()).await;
    let shape: Vec<(String, Option<i64>)> = written
        .iter()
        .map(|row| (row.quality.clone(), row.turnover))
        .collect();
    assert_eq!(
        shape,
        [
            ("HEALTHY".to_string(), Some(860_000)),
            ("DEGRADED".to_string(), Some(840_000)),
            ("HEALTHY".to_string(), None)
        ]
    );
}

/// The tape's rows commit into `bars_rest`, never `bars`, and a restarted
/// writer continues the partition instead of replacing it.
#[tokio::test(flavor = "multi_thread")]
async fn rows_land_in_their_own_dataset_and_a_restart_continues() {
    let root = common::TempRoot::new("tape");
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut api = Scripted::new(at(&session, 9, 3, 2));
    api.answer(
        KR_MINUTE_TR,
        page(vec![
            kr_row("090000", [1000, 1000, 1000, 1000], 1, 1_000),
            kr_row("090100", [1000, 1000, 1000, 1000], 1, 2_000),
            kr_row("090200", [1000, 1000, 1000, 1000], 1, 3_000),
        ]),
    );
    let batches = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    let unit = batches[0].bars[0].clone();
    let mut writer = LakeWriter::for_dataset(
        root.path(),
        "golden-tape",
        TAPE_DATASET,
        stock_domain::arrow_schema::Timeframe::M1,
    );
    writer.commit(&unit).expect("commit");
    let read = read_committed_bars_in(root.path(), TAPE_DATASET, &unit.partition, u64::MAX)
        .expect("read")
        .expect("committed");
    assert_eq!(read.rows.len(), 3);
    assert_eq!(read.schema_version, "bars.v2");
    assert!(
        read_committed_bars_in(root.path(), BARS_DATASET, &unit.partition, u64::MAX)
            .expect("read")
            .is_none(),
        "nothing in bars"
    );
    // A restart re-derives the same first minute: no revision, no loss.
    let mut restarted = LakeWriter::for_dataset(
        root.path(),
        "golden-tape-2",
        TAPE_DATASET,
        stock_domain::arrow_schema::Timeframe::M1,
    );
    let mut again = unit.clone();
    again.rows.truncate(1);
    restarted.commit(&again).expect("commit");
    let after = read_committed_bars_in(root.path(), TAPE_DATASET, &unit.partition, u64::MAX)
        .expect("read")
        .expect("committed");
    assert_eq!(after.rows, read.rows);
    assert_eq!(restarted.promotions(), 0);
}

/// `bars_rest_coverage` (lead 6e 2026-10-14): a live lane's poll whose newest complete minute is a
/// zero-volume tail past its newest bar states, in the same batch as the poll's bars and on their
/// partition path, how far it has received — never past the page (the forming minute and the
/// settle excluded), stamped with the page's receipt; a poll ending on a traded minute states
/// nothing (the bar proves it). The collector commits it after the bars; received through =
/// max(newest bar end, newest coverage), each received by the decision; the next statement is the
/// next revision; a restarted writer re-stating it appends nothing.
#[tokio::test(flavor = "multi_thread")]
async fn coverage_states_only_a_zero_volume_tail_and_the_reader_takes_the_later() {
    let root = common::TempRoot::new("tape-coverage");
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let mut bars_writer = LakeWriter::for_dataset(
        root.path(),
        "golden-tape",
        TAPE_DATASET,
        stock_domain::arrow_schema::Timeframe::M1,
    );
    let mut coverage_writer = RestCoverageWriter::new(root.path(), "golden-tape-coverage");
    let mut commit = |batch: &TapeBatch| {
        commit_tape_batch(
            TapeWriters {
                bars: Some(&mut bars_writer),
                ext_bars: None,
                nxt_bars: None,
                coverage: Some(&mut coverage_writer),
                quotes: None,
            },
            false,
            batch,
        )
        .expect("commit")
    };

    // 09:03:02 — 09:00 traded, 09:01 no trade, 09:02 traded (09:03 forming): the newest bar
    // ends where the lane's received minutes end, so no coverage row; 09:01 is still covered
    // (a bar after it).
    let mut api = Scripted::new(at(&session, 9, 3, 2));
    api.answer(
        KR_MINUTE_TR,
        page(vec![
            kr_row("090000", [1000, 1000, 1000, 1000], 1, 1_000),
            kr_row("090100", [1000, 1000, 1000, 1000], 0, 1_000),
            kr_row("090200", [1000, 1000, 1000, 1000], 1, 2_000),
            kr_row("090300", [1000, 1000, 1000, 1000], 1, 3_000),
        ]),
    );
    let first = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    assert_eq!(tape.lane_state("000070"), Some(LaneState::Live));
    let batch = &first[0];
    let minutes: Vec<i64> = batch.bars[0].rows.iter().map(|row| row.ts_ns).collect();
    assert_eq!(minutes, [at(&session, 9, 0, 0), at(&session, 9, 2, 0)]);
    assert!(batch.coverage.is_empty(), "the bar proves its minute");
    let committed = commit(batch);
    assert_eq!((committed.bars, committed.coverage), (2, 0));
    let partition = batch.bars[0].partition.clone();
    assert!(
        read_committed_rest_coverage(root.path(), &partition)
            .expect("read")
            .is_none()
    );

    // 09:04:02 — 09:03 had no trade: a zero-volume tail past the newest bar (09:03:00), stated
    // in the batch on the bars' partition path, never past the page.
    let mut api = Scripted::new(at(&session, 9, 4, 2));
    api.answer(
        KR_MINUTE_TR,
        page(vec![
            kr_row("090200", [1000, 1000, 1000, 1000], 1, 2_000),
            kr_row("090300", [1000, 1000, 1000, 1000], 0, 2_000),
            kr_row("090400", [1000, 1000, 1000, 1000], 1, 3_000),
        ]),
    );
    let second = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    let batch = &second[0];
    assert!(batch.bars.is_empty(), "no trade, no bar");
    assert_eq!(batch.coverage.len(), 1);
    assert_eq!(
        batch.coverage[0].partition, partition,
        "the bars' partition path"
    );
    let statement = &batch.coverage[0].statements[0];
    let received = at(&session, 9, 4, 2) + SECOND / 10;
    assert_eq!(
        (statement.through_end_ns, statement.received_ns),
        (at(&session, 9, 4, 0), received)
    );
    assert!(statement.through_end_ns <= received - SECOND);
    let committed = commit(batch);
    assert_eq!((committed.bars, committed.coverage), (0, 1));
    let (_, rows) = read_committed_rest_coverage(root.path(), &partition)
        .expect("read")
        .expect("committed");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].through_end_ns,
            rows[0].pit_available_at_ns,
            rows[0].revision
        ),
        (at(&session, 9, 4, 0), received, 0)
    );
    // Received through = the later of the newest bar end and the coverage, each by the decision.
    let bar_end = Some(at(&session, 9, 3, 0));
    assert_eq!(
        received_through(bar_end, rows_as_of(&rows, received - 1).get("000070")),
        bar_end,
        "before the tail's receipt: the bar alone"
    );
    assert_eq!(
        received_through(bar_end, rows_as_of(&rows, received).get("000070")),
        Some(at(&session, 9, 4, 0))
    );

    // 09:05:02 — 09:04 traded: the bar ends where the received minutes end again, no row; the
    // reader takes the bar (09:05:00) over the older coverage (09:04:00).
    let mut api = Scripted::new(at(&session, 9, 5, 2));
    api.answer(
        KR_MINUTE_TR,
        page(vec![
            kr_row("090300", [1000, 1000, 1000, 1000], 0, 2_000),
            kr_row("090400", [1000, 1000, 1000, 1000], 1, 3_000),
            kr_row("090500", [1000, 1000, 1000, 1000], 1, 4_000),
        ]),
    );
    let third = run_cycle(&mut tape, &mut api, &[target("000070", false)], false).await;
    let batch = &third[0];
    assert_eq!(batch.bars[0].rows[0].ts_ns, at(&session, 9, 4, 0));
    assert!(batch.coverage.is_empty());
    commit(batch);
    let (_, rows) = read_committed_rest_coverage(root.path(), &partition)
        .expect("read")
        .expect("committed");
    assert_eq!(rows.len(), 1, "no new row");
    assert_eq!(
        received_through(
            Some(at(&session, 9, 5, 0)),
            rows_as_of(&rows, i64::MAX).get("000070")
        ),
        Some(at(&session, 9, 5, 0))
    );

    // A restarted writer re-stating the tail appends nothing.
    let mut restarted = RestCoverageWriter::new(root.path(), "golden-tape-coverage-2");
    assert_eq!(restarted.commit(&second[0].coverage[0]).expect("commit"), 0);
}

fn line(id: &str, wire: Option<&str>, status: &'static str) -> DemandLine {
    DemandLine {
        instrument_id: id.to_string(),
        wire: wire.map(str::to_string),
        reason: DemandReason::EntryNearCandidate,
        status,
        detail: None,
    }
}

/// With the tape every supported demand is a target in the allocator's
/// order, socket-held or not, and the tiers add up; without it everything
/// off the socket is unfed.
#[test]
fn every_supported_demand_is_a_target_and_the_tiers_add_up() {
    let kr = HotConfig {
        include_nxt: false,
        book: BookFeed::Every,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(kr, 4, 0).expect("hot set");
    let demand = |id: &str, urgency: u64| Demand {
        instrument_id: InstrumentId::new(id).expect("id"),
        reason: DemandReason::EntryNearCandidate,
        strategy_id: Some("S04".to_string()),
        requested_at_ns: SECOND,
        weight: 1,
        urgency,
        socket: true,
    };
    let demands = [
        demand("000300", 5),
        demand("000100", NO_URGENCY),
        demand("000200", 1),
        demand("GOOGLE", 1),
    ];
    let update = hot.apply(&demands, 2 * SECOND).expect("apply");
    let targets = tape_targets(&hot, &demands, &update);
    let order: Vec<(&str, bool)> = targets
        .iter()
        .map(|target| (target.instrument_id.as_str(), target.ws_held))
        .collect();
    // Two fit on 4 wire units (trade + book): the two most urgent.
    assert_eq!(
        order,
        [("000200", true), ("000300", true), ("000100", false)]
    );

    let lines = [
        line("000200", Some("000200"), "SUBSCRIBED"),
        line("000300", Some("000300"), "SUBSCRIBED"),
        line("000100", Some("000100"), "REJECTED"),
        line("GOOGLE", None, "UNSUPPORTED"),
    ];
    let without = tier_view(&lines, None).expect("tiers");
    assert_eq!((without.ws, without.rest, without.unfed), (2, 0, 2));
    let tape = TapeView {
        targets: 3,
        ws: 2,
        rest: 1,
        unfed: 0,
        ..TapeView::default()
    };
    let with = tier_view(&lines, Some(&tape)).expect("tiers");
    assert_eq!(
        (with.ws, with.rest, with.unfed),
        (2, 1, 1),
        "only the id with no wire is unfed"
    );
}

/// Lead 46 decision d (2026-10-12, measured 10-13): the `M15` boundary's REST
/// book is due for every target but one whose only claims are `OBSERVING`
/// candidates (tier 2 in the urgency word): it has no trigger, so no entry is
/// sized on that book. A ready scenario (tier 1), a claim stating no
/// precedence, an observing claim beside a ready one and a pending entry keep
/// it.
#[test]
fn an_instrument_claimed_only_while_observing_takes_no_boundary_book() {
    let kr = HotConfig {
        include_nxt: false,
        book: BookFeed::Every,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(kr, 2, 0).expect("hot set");
    let tier = |tier: u8| u64::from(tier) << 56;
    let demand = |id: &str, reason: DemandReason, urgency: u64| Demand {
        instrument_id: InstrumentId::new(id).expect("id"),
        reason,
        strategy_id: Some("S04".to_string()),
        requested_at_ns: SECOND,
        weight: 1,
        urgency,
        socket: true,
    };
    let near = DemandReason::EntryNearCandidate;
    let demands = [
        demand(
            "000100",
            near,
            tier(stock_stream::hot_demand::PRIORITY_SCENARIO_READY),
        ),
        demand(
            "000200",
            near,
            tier(stock_stream::hot_demand::PRIORITY_OBSERVING) | 40,
        ),
        demand(
            "000300",
            near,
            tier(stock_stream::hot_demand::PRIORITY_OBSERVING),
        ),
        demand(
            "000300",
            near,
            tier(stock_stream::hot_demand::PRIORITY_SCENARIO_READY) | 7,
        ),
        demand("000400", near, NO_URGENCY),
        demand(
            "000500",
            DemandReason::PendingOrder,
            tier(stock_stream::hot_demand::PRIORITY_OBSERVING),
        ),
    ];
    let update = hot.apply(&demands, 2 * SECOND).expect("apply");
    let targets = tape_targets(&hot, &demands, &update);
    let due: Vec<(&str, bool)> = targets
        .iter()
        .map(|target| (target.instrument_id.as_str(), target.book_due))
        .collect();
    let of = |id: &str| due.iter().find(|(own, _)| *own == id).map(|(_, due)| *due);
    assert_eq!(of("000100"), Some(true), "a ready scenario");
    assert_eq!(of("000200"), Some(false), "observing only");
    assert_eq!(of("000300"), Some(true), "observing beside ready");
    assert_eq!(of("000400"), Some(true), "no precedence stated");
    assert_eq!(of("000500"), Some(true), "a working order");
}

/// FIX-1025 D3: a held lot whose claim states `PRIORITY_EXIT_PENDING` (a lot that wants out) is
/// `exit_due`; a held lot stating none, and any other claim of that tier, is not.
#[test]
fn a_held_lot_that_wants_out_is_exit_due() {
    let kr = HotConfig {
        include_nxt: false,
        book: BookFeed::Every,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(kr, 4, 0).expect("hot set");
    let exit = u64::from(stock_stream::hot_demand::PRIORITY_EXIT_PENDING) << 56;
    let demand = |id: &str, reason: DemandReason, urgency: u64| Demand {
        instrument_id: InstrumentId::new(id).expect("id"),
        reason,
        strategy_id: Some("S04".to_string()),
        requested_at_ns: SECOND,
        weight: 1,
        urgency,
        socket: true,
    };
    let demands = [
        demand("000100", DemandReason::OpenPosition, exit | (0xFFFF << 8)),
        demand("000200", DemandReason::OpenPosition, NO_URGENCY),
        demand("000300", DemandReason::PendingOrder, exit),
    ];
    let update = hot.apply(&demands, 2 * SECOND).expect("apply");
    let targets = tape_targets(&hot, &demands, &update);
    let of = |id: &str| {
        targets
            .iter()
            .find(|target| target.instrument_id == id)
            .map(|target| target.exit_due)
    };
    assert_eq!(of("000100"), Some(true), "a lot that wants out");
    assert_eq!(of("000200"), Some(false), "a lot that holds on");
    assert_eq!(of("000300"), Some(false), "a working order is no lot");
}

/// FIX-1025 D3: a lot that wants out (`exit_due`) takes its book on every regular cycle — off the
/// `M15` boundary and though the socket carries it — and no other target does.
#[tokio::test]
async fn a_lot_that_wants_out_takes_its_book_every_cycle() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, true);
    let rest = target("000070", false);
    let lot = TapeTarget {
        held_due: true,
        exit_due: true,
        pre_open_due: false,
        ..target("005930", true)
    };
    let minutes = vec![
        kr_row("090000", [1000, 1002, 999, 1000], 100, 100_000),
        kr_row("090100", [1000, 1001, 1000, 1001], 10, 110_010),
    ];
    // 09:01:02: first contact pages each lane to the open — no lane is live yet, no book.
    let mut api = Scripted::new(at(&session, 9, 1, 2));
    api.answer(KR_MINUTE_TR, page(minutes.clone()));
    api.answer(KR_MINUTE_TR, page(minutes.clone()));
    run_cycle(&mut tape, &mut api, &[rest.clone(), lot.clone()], false).await;
    assert_eq!(api.trs(), [KR_MINUTE_TR, KR_MINUTE_TR]);
    assert_eq!(tape.lane_state("005930"), Some(LaneState::Live));

    // 09:02:02, off the boundary: the lot's book, then the minutes; none for the other.
    let mut next = minutes;
    next.push(kr_row("090200", [1001, 1003, 1000, 1002], 5, 115_020));
    let book = json!({"rt_cd": "0", "output1": {
        "askp1": "1003", "bidp1": "1002", "askp_rsqn1": "30", "bidp_rsqn1": "40",
        "aspr_acpt_hour": "090201"
    }});
    let mut api = Scripted::new(at(&session, 9, 2, 2));
    api.answer(KR_BOOK_TR, book);
    api.answer(KR_MINUTE_TR, page(next.clone()));
    api.answer(KR_MINUTE_TR, page(next));
    let written = run_cycle(&mut tape, &mut api, &[rest, lot], false).await;
    assert_eq!(api.trs(), [KR_BOOK_TR, KR_MINUTE_TR, KR_MINUTE_TR]);
    let quotes: Vec<_> = written
        .iter()
        .flat_map(|batch| batch.quotes.iter().flat_map(|unit| unit.rows.clone()))
        .collect();
    assert_eq!(quotes.len(), 1);
    assert_eq!(quotes[0].instrument_id, "005930");
}

/// `quotes.v2` on the REST tape: an `FHKST01010200` book carries the sums of
/// `bidp_rsqn1..5`/`askp_rsqn1..5` (the levels the legacy order-book provider
/// read), and a book missing any of them carries no depth — never a partial
/// sum.
#[test]
fn a_rest_kr_book_carries_its_top_five_depth_or_none() {
    let session = kr_session();
    let received = at(&session, 9, 20, 3);
    let mut book = json!({
        "askp1": "1011", "bidp1": "1010", "aspr_acpt_hour": "092001",
        "bidp_rsqn1": "40", "bidp_rsqn2": "1,000", "bidp_rsqn3": "0", "bidp_rsqn4": "7",
        "bidp_rsqn5": "3", "bidp_rsqn6": "99999",
        "askp_rsqn1": "30", "askp_rsqn2": "20", "askp_rsqn3": "10", "askp_rsqn4": "0",
        "askp_rsqn5": "5"
    });
    let row = parse_kr_book(
        &json!({"output1": book.clone()}),
        "005930",
        &session,
        received,
    )
    .unwrap()
    .expect("a book");
    assert_eq!(row.bid_depth, Some(40 + 1_000 + 7 + 3));
    assert_eq!(row.ask_depth, Some(30 + 20 + 10 + 5));
    book.as_object_mut().unwrap().remove("askp_rsqn4");
    let row = parse_kr_book(&json!({"output1": book}), "005930", &session, received)
        .unwrap()
        .expect("a book");
    assert_eq!((row.bid_depth, row.ask_depth), (None, None));
}

/// HOT proximity A-1 6-7 (lead 46 2026-10-13): a regular cycle polls the live lanes in order
/// only until its head window ends; the lanes past it (the tail) share the tail window, least
/// recently polled first; each target's slot and the age of its tape are in the view — the
/// newest complete minute seen (a no-trade one included) apart from the newest bar written.
#[tokio::test]
async fn the_head_window_cuts_the_cycle_and_the_tail_rotates_by_staleness() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let targets = [
        target("000100", false),
        target("000200", false),
        target("000300", false),
    ];
    let first = vec![
        kr_row("090000", [1000, 1002, 999, 1000], 100, 100_000),
        kr_row("090100", [1000, 1001, 1000, 1001], 10, 110_005),
    ];
    let mut api = Scripted::new(at(&session, 9, 1, 2));
    for _ in &targets {
        api.answer(KR_MINUTE_TR, page(first.clone()));
    }
    run_cycle(&mut tape, &mut api, &targets, false).await;
    for target in &targets {
        assert_eq!(
            tape.lane_state(&target.instrument_id),
            Some(LaneState::Live)
        );
    }

    let cycle = |deadline_after: std::time::Duration| tokio::time::Instant::now() + deadline_after;
    // 09:02:02: 09:01 settled with no trade, 09:02 forming.
    let next = vec![
        kr_row("090100", [1000, 1001, 1000, 1001], 10, 110_005),
        kr_row("090200", [1001, 1001, 1001, 1001], 0, 110_005),
        kr_row("090300", [1001, 1001, 1001, 1001], 0, 110_005),
    ];
    // No head window: the tail window polls all three, the least recently polled first.
    let mut api = Scripted::new(at(&session, 9, 3, 2));
    for _ in &targets {
        api.answer(KR_MINUTE_TR, page(next.clone()));
    }
    let (sink, _rows) = mpsc::channel(64);
    tape.cycle(
        &mut api,
        &targets,
        false,
        cycle(BACKFILL_RESERVE + TAIL_WINDOW),
        &sink,
    )
    .await
    .expect("cycle");
    let view = tape.view().clone();
    assert_eq!((view.head, view.tail, view.tail_polled), (0, 3, 3));
    let slots: Vec<(&str, &str, Option<&str>)> = view
        .lanes
        .iter()
        .map(|mark| {
            (
                mark.instrument.as_str(),
                mark.slot,
                mark.tail_rank.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        slots,
        [
            ("000100", "TAIL", Some("1/3")),
            ("000200", "TAIL", Some("2/3")),
            ("000300", "TAIL", Some("3/3"))
        ]
    );
    // The newest bar written ends 09:02 (the 09:01 bar); the tape has seen through 09:03:
    // the minutes since traded nothing.
    let mark = &view.lanes[0];
    assert_eq!(mark.last_bar_end_ns, Some(at(&session, 9, 2, 0)));
    assert_eq!(mark.last_seen_end_ns, Some(at(&session, 9, 3, 0)));

    // No tail window either: nothing polled, each tail lane says its place by staleness.
    let mut api = Scripted::new(at(&session, 9, 4, 2));
    tape.cycle(&mut api, &targets, false, cycle(BACKFILL_RESERVE), &sink)
        .await
        .expect("cycle");
    assert!(api.trs().is_empty(), "the windows were closed");
    let view = tape.view().clone();
    assert_eq!((view.head, view.tail, view.tail_polled), (0, 3, 0));
    assert_eq!(view.lanes[0].slot, "TAIL_WAIT");
    assert_eq!(view.lanes[0].tail_rank.as_deref(), Some("1/3"));

    // A whole minute's budget: every live lane is the head, in target order.
    let mut api = Scripted::new(at(&session, 9, 5, 2));
    for _ in &targets {
        api.answer(KR_MINUTE_TR, page(next.clone()));
    }
    run_cycle(&mut tape, &mut api, &targets, false).await;
    let view = tape.view().clone();
    assert_eq!((view.head, view.tail), (3, 0));
    assert!(view.lanes.iter().all(|mark| mark.slot == "HEAD"));
}

/// 정민님 "판단 지연 0" (lead 6e 2026-10-14): the regular head polls the lots and working orders
/// first, then the candidates, then the names only observed — whatever the list's order, each
/// class in its own order — so their new minutes arrive within seconds of the minute's end; each
/// class's arrival is counted, and a socket-held name's REST arrival is recorded as its gap to the
/// roll-up.
#[tokio::test]
async fn the_lots_lead_the_head_and_arrive_first() {
    let session = kr_session();
    let mut tape = Tape::new(session.clone(), 16, false);
    let targets = [
        target("000100", true),
        TapeTarget {
            book_due: false,
            ..target("000200", false)
        },
        target("000300", false),
        TapeTarget {
            held_due: true,
            ..target("000400", false)
        },
        target("000500", false),
        target("000600", false),
    ];
    let first = vec![
        kr_row("090000", [1000, 1002, 999, 1000], 100, 100_000),
        kr_row("090100", [1000, 1001, 1000, 1001], 10, 110_005),
    ];
    let mut api = Scripted::new(at(&session, 9, 1, 2));
    for _ in &targets {
        api.answer(KR_MINUTE_TR, page(first.clone()));
    }
    run_cycle(&mut tape, &mut api, &targets, false).await;
    assert!(
        tape.view().arrival.is_empty(),
        "a first contact's minutes are history"
    );

    // 09:02:02: 09:01 complete, 09:02 forming.
    let next = vec![
        kr_row("090100", [1000, 1001, 1000, 1001], 10, 110_005),
        kr_row("090200", [1001, 1001, 1001, 1001], 5, 115_010),
    ];
    let mut api = Scripted::new(at(&session, 9, 2, 2));
    for _ in &targets {
        api.answer(KR_MINUTE_TR, page(next.clone()));
    }
    run_cycle(&mut tape, &mut api, &targets, false).await;
    let order: Vec<String> = (0..targets.len())
        .map(|call| api.param(call, "FID_INPUT_ISCD"))
        .collect();
    assert_eq!(
        order,
        ["000400", "000100", "000300", "000500", "000600", "000200"]
    );
    let view = tape.view().clone();
    assert_eq!(view.head, targets.len());
    // Each call answers 0.1 s after the last: the lot's 09:01 arrived 2.1 s after its end.
    let held = &view.arrival["HELD"];
    assert_eq!(
        (held.minutes, held.last_ms, held.within_3s),
        (1, Some(2_100), 1)
    );
    assert!(!view.arrival.contains_key("IMMINENT"));
    assert_eq!(view.arrival["CANDIDATE"].minutes, 4);
    assert_eq!(view.arrival["OBSERVED"].last_ms, Some(2_600));
    // 000100 is on the socket: its REST minute came 2.2 s after the roll-up's minute end.
    assert_eq!(
        (view.arrival_ws_held.minutes, view.arrival_ws_held.last_ms),
        (1, Some(2_200))
    );
}

/// `--tape-keys 2` (lead 46 2026-10-13): each instrument's key is a stable hash of its id —
/// the same whatever the order — the two keys' targets partition the list in its order, and
/// the health view is the two keys' views together.
#[test]
fn two_keys_split_the_targets_stably_and_merge_their_views() {
    let ids: Vec<String> = (0..40).map(|i| format!("{:06}", 100 + i)).collect();
    for id in &ids {
        assert_eq!(tape_key_of(id, 1), 0);
        assert_eq!(tape_key_of(id, 2), tape_key_of(id, 2), "stable");
        assert!(tape_key_of(id, 2) < 2);
    }
    let targets: Vec<TapeTarget> = ids.iter().map(|id| target(id, false)).collect();
    let first = targets_of_key(&targets, 0, 2);
    let second = targets_of_key(&targets, 1, 2);
    assert_eq!(first.len() + second.len(), targets.len());
    assert!(
        !first.is_empty() && !second.is_empty(),
        "both keys get some of 40"
    );
    let reversed: Vec<TapeTarget> = targets.iter().rev().cloned().collect();
    let again: Vec<String> = targets_of_key(&reversed, 0, 2)
        .into_iter()
        .rev()
        .map(|target| target.instrument_id)
        .collect();
    let first_ids: Vec<String> = first
        .into_iter()
        .map(|target| target.instrument_id)
        .collect();
    assert_eq!(
        again, first_ids,
        "the order does not move a lane between keys"
    );

    let a = TapeView {
        targets: 3,
        head: 2,
        tail: 1,
        ..TapeView::default()
    };
    let b = TapeView {
        targets: 4,
        head: 4,
        key: 1,
        ..TapeView::default()
    };
    let merged = merge_views(&[&a, &b]).expect("two views");
    assert_eq!(
        (merged.targets, merged.head, merged.tail, merged.key),
        (7, 6, 1, 0)
    );
    assert_eq!(merge_views(&[]), None);
}

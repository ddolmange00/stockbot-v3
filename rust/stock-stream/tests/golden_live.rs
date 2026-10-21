//! Golden: the desk's live view (`stock_stream::live`) against a routed quote
//! API — no socket, no credential, no KIS endpoint, no lake.
//!
//! What is pinned:
//!
//! * opening a KR instrument asks for its book first (the price on screen
//!   within one call), then pages every venue of the cached date; the regular
//!   minutes come from the KRX division only and the pre/after minutes from
//!   the integrated division only, each labelled with its session; the
//!   forming minute that has not printed, a minute of another date and a
//!   regular minute read on the integrated division are no bars;
//! * a US ticker without a known venue is found by asking the exchanges, not
//!   guessed, and its pre-market minutes come from the listing exchange and
//!   its day-market minutes from the day exchange;
//! * a lease that runs out stops the calls and leaves the instrument `IDLE`;
//! * a desk claim never takes a socket slot a trading claim wanted (IN-0065),
//!   and never reaches the runner's REST tape;
//! * the watch writes its cache and nothing else — no lake directory appears.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, NO_URGENCY, RejectReason};
use stock_stream::collector::runner_tape_targets;
use stock_stream::error::StreamError;
use stock_stream::hot::{BookFeed, HotConfig, HotSet};
use stock_stream::live::fetch::local_ns;
use stock_stream::live::store::{LiveReader, Tier, WatchState};
use stock_stream::live::watch::{LiveCalendars, LiveConfig, LiveWatch};
use stock_stream::live::{DisplaySession, UiDemandDocument, UiDemandEntry};
use stock_stream::rest::RestStats;
use stock_stream::tape::QuoteApi;

const SECOND: i64 = 1_000_000_000;
const TICK: i64 = SECOND / 4;

#[test]
fn live_clock_and_historical_minutes_use_the_same_dated_session() {
    use chrono::NaiveDate;
    use stock_data::calendar::{LocalMinute, SessionHours, TradingDaySet};
    use stock_stream::live::fetch::{MinuteRow, bars_from_rows_with_hours};
    let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.open_auction = LocalMinute::new(9, 50).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    let cal = TradingDaySet::kr(
        std::collections::BTreeSet::from([day]),
        (NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), day),
        "fixture",
    )
    .unwrap()
    .with_session_hours(BTreeMap::from([(day, hours)]))
    .unwrap();
    let calendars = LiveCalendars {
        kr: Some(cal),
        us: None,
    };
    assert!(
        calendars
            .hours(MarketId::Kr, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap())
            .is_none()
    );
    let before = local_ns(MarketId::Kr, "20260102", "095900").unwrap();
    let open = local_ns(MarketId::Kr, "20260102", "100000").unwrap();
    assert_eq!(calendars.clock(MarketId::Kr, before).0, None);
    assert_eq!(
        calendars.clock(MarketId::Kr, open).0,
        Some(DisplaySession::Regular)
    );
    let unknown = local_ns(MarketId::Kr, "20260105", "100000").unwrap();
    assert_eq!(calendars.clock(MarketId::Kr, unknown).0, None);
    let row = |minute, ts_ns| MinuteRow {
        trade_date: day,
        ts_ns,
        minute,
        open: 100,
        high: 100,
        low: 100,
        close: 100,
        volume: 1,
        cumulative: None,
    };
    let rows = [
        row(LocalMinute::new(9, 59).unwrap(), before),
        row(hours.regular_open, open),
    ];
    let bars = bars_from_rows_with_hours(
        MarketId::Kr,
        "005930",
        "J",
        &[DisplaySession::Regular],
        &rows,
        open + 120 * SECOND,
        |date| calendars.hours(MarketId::Kr, date),
    );
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].ts_ns, open);
    assert!(
        bars_from_rows_with_hours(
            MarketId::Kr,
            "005930",
            "J",
            &[DisplaySession::Regular],
            &rows,
            open + 120 * SECOND,
            |_| None
        )
        .is_empty()
    );
}

type Route = Box<dyn Fn(&str, &BTreeMap<String, String>) -> Option<Value> + Send>;

/// A quote API answering by TR and parameters, advancing its clock 50 ms a
/// call.
struct Routed {
    now: i64,
    calls: Vec<(String, BTreeMap<String, String>)>,
    route: Route,
}

impl Routed {
    fn new(now: i64, route: Route) -> Routed {
        Routed {
            now,
            calls: Vec::new(),
            route,
        }
    }
}

impl QuoteApi for Routed {
    fn get(
        &mut self,
        _path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        let params: BTreeMap<String, String> = params
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        self.now += SECOND / 20;
        let answer = (self.route)(tr_id, &params).ok_or_else(|| StreamError::Rest {
            reason: format!("no answer routed for {tr_id} {params:?}"),
        });
        self.calls.push((tr_id.to_string(), params));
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

fn dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "golden-live-{tag}-{}-{}",
        std::process::id(),
        stock_stream::short_digest(format!("{:?}", std::time::SystemTime::now()).as_bytes())
    ));
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn demand(dir: &std::path::Path, now: i64, entries: &[(MarketId, &str, Option<&str>)], lease: i64) {
    UiDemandDocument::new(
        now,
        "golden",
        entries
            .iter()
            .map(|(market, symbol, venue)| UiDemandEntry {
                market: *market,
                symbol: (*symbol).to_string(),
                venue: venue.map(str::to_string),
                requested_at_ns: now,
                expires_at_ns: now + lease,
                viewers: 1,
                days: 1,
            })
            .collect(),
    )
    .write(dir)
    .expect("demand written");
}

fn kr_row(date: &str, hour: &str, close: i64, vol: i64, acml: i64) -> Value {
    json!({
        "stck_bsop_date": date, "stck_cntg_hour": hour,
        "stck_prpr": close.to_string(), "stck_oprc": close.to_string(),
        "stck_hgpr": (close + 500).to_string(), "stck_lwpr": (close - 500).to_string(),
        "cntg_vol": vol.to_string(), "acml_tr_pbmn": acml.to_string(),
    })
}

fn us_row(tymd: &str, xymd: &str, xhms: &str, last: &str, evol: &str) -> Value {
    json!({
        "tymd": tymd, "xymd": xymd, "xhms": xhms,
        "open": last, "high": last, "low": last, "last": last, "evol": evol, "eamt": "1",
    })
}

async fn run(live: &mut LiveWatch, api: &mut Routed, ticks: usize) {
    for _ in 0..ticks {
        let now = api.now;
        live.read_demand(now);
        live.tick(api, now).await.expect("tick");
        api.now += TICK;
    }
}

fn param<'a>(call: &'a (String, BTreeMap<String, String>), key: &str) -> &'a str {
    call.1.get(key).map_or("", String::as_str)
}

#[tokio::test]
async fn a_kr_instrument_opened_after_the_close_is_fetched_by_session() {
    let state = dir("kr");
    let now = local_ns(MarketId::Kr, "20260928", "215500").expect("instant");
    demand(&state, now, &[(MarketId::Kr, "005930", None)], 60 * SECOND);
    let route: Route = Box::new(|tr, p| {
        let div = p.get("FID_COND_MRKT_DIV_CODE").map_or("", String::as_str);
        let anchor = p.get("FID_INPUT_HOUR_1").map_or("", String::as_str);
        match (tr, div, anchor) {
            ("FHKST01010200", "UN", _) => Some(json!({
                "output1": {"aspr_acpt_hour": "200000", "askp1": "270000", "bidp1": "269500",
                            "askp_rsqn1": "10", "bidp_rsqn1": "20"},
                "output2": {"stck_prpr": "270000", "stck_sdpr": "285500", "stck_oprc": "284500",
                            "stck_hgpr": "285500", "stck_lwpr": "268500"},
            })),
            ("FHKST03010200", "J", _) => Some(json!({
                "output1": {"stck_prpr": "270000", "stck_prdy_clpr": "285500", "acml_vol": "100"},
                "output2": [kr_row("20260928", "153000", 270_000, 50, 900),
                            kr_row("20260928", "151900", 270_500, 40, 800)],
            })),
            ("FHKST03010200", "UN", _) => Some(json!({
                "output1": {"stck_prpr": "270000", "stck_prdy_clpr": "285500", "acml_vol": "200"},
                // 20:00 repeats 19:59 (no print): no bar, and no session anyway.
                "output2": [kr_row("20260928", "200000", 270_000, 30, 5_000),
                            kr_row("20260928", "195900", 270_000, 30, 5_000)],
            })),
            ("FHKST03010230", "J", "153000") => Some(json!({"output2": [
                kr_row("20260928", "153000", 270_000, 50, 900),
                kr_row("20260928", "151900", 270_500, 40, 800),
                kr_row("20260928", "151800", 271_000, 10, 700),
                kr_row("20260928", "090100", 284_000, 10, 20),
                kr_row("20260928", "090000", 284_500, 10, 10),
            ]})),
            ("FHKST03010230", "UN", "200000") => Some(json!({"output2": [
                kr_row("20260928", "195900", 270_000, 30, 5_000),
                kr_row("20260928", "195800", 270_000, 20, 4_900),
                kr_row("20260928", "154000", 270_000, 5, 4_000),
                // A regular minute on the integrated division: not its to give.
                kr_row("20260928", "100000", 280_000, 99, 1_000),
            ]})),
            ("FHKST03010230", "UN", "084900") => Some(json!({"output2": [
                kr_row("20260928", "084900", 285_000, 3, 300),
                kr_row("20260928", "080000", 284_500, 2, 100),
                // Another date: not a cached one.
                kr_row("20260925", "195900", 285_500, 7, 9_000),
            ]})),
            _ => None,
        }
    });
    let mut api = Routed::new(now, route);
    let mut live = LiveWatch::open(
        LiveConfig {
            state_dir: state.clone(),
            markets: vec![MarketId::Kr],
            us_venues: BTreeMap::new(),
            calendars: LiveCalendars::default(),
        },
        now,
    )
    .expect("open");
    run(&mut live, &mut api, 12).await;

    // The book first: the price on screen within one call.
    assert_eq!(api.calls[0].0, "FHKST01010200");
    assert_eq!(param(&api.calls[0], "FID_COND_MRKT_DIV_CODE"), "UN");
    let reader = LiveReader::open(&state).expect("reader").expect("cache");
    let quote = reader
        .quote(MarketId::Kr, "005930")
        .expect("quote")
        .expect("some");
    assert_eq!(quote.quote.facts.price, Some(270_000));
    assert_eq!(quote.quote.facts.prev_close, Some(285_500));
    assert_eq!(
        (quote.quote.facts.bid, quote.quote.facts.ask),
        (Some(269_500), Some(270_000))
    );

    let bars = reader
        .bars(MarketId::Kr, "005930", 0, i64::MAX, 0)
        .expect("bars");
    let seen: Vec<(String, &str, &str)> = bars
        .iter()
        .map(|b| {
            (
                stock_stream::live::fetch::local_hms(MarketId::Kr, b.bar.ts_ns),
                b.bar.session.code(),
                b.bar.venue.as_str(),
            )
        })
        .collect();
    let expect = |h: &str, s: &'static str, v: &'static str| (h.to_string(), s, v);
    assert_eq!(
        seen,
        vec![
            expect("080000", "PRE", "UN"),
            expect("084900", "PRE", "UN"),
            expect("090000", "REGULAR", "J"),
            expect("090100", "REGULAR", "J"),
            expect("151800", "REGULAR", "J"),
            expect("151900", "REGULAR", "J"),
            expect("153000", "REGULAR", "J"),
            expect("154000", "AFTER", "UN"),
            expect("195800", "AFTER", "UN"),
            expect("195900", "AFTER", "UN"),
        ]
    );
    assert!(
        bars.iter()
            .all(|b| b.bar.complete && b.bar.trade_date == "2026-09-28")
    );
    let watch = reader
        .watch(MarketId::Kr, "005930")
        .expect("watch")
        .expect("row");
    assert_eq!(watch.state, WatchState::Live);
    assert_eq!(watch.tier, Tier::Rest);
    assert_eq!(watch.session, None, "after 20:00 no KR session is live");
    assert_eq!(watch.venue.as_deref(), Some("UN"));
    assert_eq!(watch.cached_dates, vec!["2026-09-28".to_string()]);
    assert!(watch.first_quote_ns.is_some_and(|at| at - now < SECOND));
    // The watch wrote its cache and the desk's document, nothing else.
    let mut files: Vec<String> = std::fs::read_dir(&state)
        .expect("list")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with("-wal") && !name.ends_with("-shm"))
        .collect();
    files.sort();
    assert_eq!(files, vec!["live_view.v2.sqlite", "ui_demand.v1.json"]);

    // The lease runs out: no more calls, the instrument idles.
    let before = api.calls.len();
    api.now = now + 61 * SECOND;
    demand(
        &state,
        api.now - 61 * SECOND,
        &[(MarketId::Kr, "005930", None)],
        60 * SECOND,
    );
    run(&mut live, &mut api, 8).await;
    assert_eq!(api.calls.len(), before);
    let watch = reader
        .watch(MarketId::Kr, "005930")
        .expect("watch")
        .expect("row");
    assert_eq!(watch.state, WatchState::Idle);
    drop(reader);
    drop(live);
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn a_us_listing_is_found_by_asking_and_each_session_by_its_exchange() {
    let state = dir("us");
    // 08:50 ET: pre-market.
    let now = local_ns(MarketId::Us, "20260928", "085000").expect("instant");
    demand(&state, now, &[(MarketId::Us, "KO", None)], 60 * SECOND);
    let route: Route = Box::new(|tr, p| {
        let excd = p.get("EXCD").map_or("", String::as_str);
        let keyb = p.get("KEYB").map_or("", String::as_str);
        match (tr, excd, keyb) {
            ("HHDFS76200100", "NAS", _) => Some(json!({
                "output1": {"rsym": "", "last": ""}, "output2": {"pbid1": ""},
            })),
            ("HHDFS76200100", "NYS", _) => Some(json!({
                "output1": {"rsym": "DNYSKO", "base": "87.8100", "last": "87.9013",
                            "open": "88.3625", "high": "88.3788", "low": "87.6339",
                            "dymd": "20260928", "dhms": "214500"},
                "output2": {"pbid1": "87.8000", "pask1": "87.9900", "vbid1": "10", "vask1": "37"},
            })),
            ("HHDFS76950200", "NYS", "") => Some(json!({"output2": [
                us_row("20260928", "20260928", "084900", "87.9000", "5"),
                us_row("20260928", "20260928", "040000", "87.8500", "3"),
            ]})),
            ("HHDFS76950200", "BAY", "") => Some(json!({"output2": [
                us_row("20260928", "20260928", "035900", "87.7000", "2"),
                us_row("20260928", "20260927", "200000", "87.6000", "1"),
            ]})),
            _ => None,
        }
    });
    let mut api = Routed::new(now, route);
    let mut live = LiveWatch::open(
        LiveConfig {
            state_dir: state.clone(),
            markets: vec![MarketId::Us],
            us_venues: BTreeMap::new(),
            calendars: LiveCalendars::default(),
        },
        now,
    )
    .expect("open");
    run(&mut live, &mut api, 10).await;
    let asked: Vec<(&str, &str)> = api
        .calls
        .iter()
        .take(2)
        .map(|c| (c.0.as_str(), param(c, "EXCD")))
        .collect();
    assert_eq!(
        asked,
        vec![("HHDFS76200100", "NAS"), ("HHDFS76200100", "NYS")]
    );
    let reader = LiveReader::open(&state).expect("reader").expect("cache");
    let quote = reader
        .quote(MarketId::Us, "KO")
        .expect("quote")
        .expect("some");
    assert_eq!(quote.quote.facts.prev_close, Some(878_100));
    assert_eq!(quote.quote.venue, "NYS");
    let bars = reader
        .bars(MarketId::Us, "KO", 0, i64::MAX, 0)
        .expect("bars");
    let sessions: Vec<(DisplaySession, &str, &str)> = bars
        .iter()
        .map(|b| {
            (
                b.bar.session,
                b.bar.venue.as_str(),
                b.bar.trade_date.as_str(),
            )
        })
        .collect();
    assert_eq!(
        sessions,
        vec![
            // 20:00 ET the evening before: the next day's day market.
            (DisplaySession::Day, "BAY", "2026-09-28"),
            (DisplaySession::Day, "BAY", "2026-09-28"),
            (DisplaySession::Pre, "NYS", "2026-09-28"),
            (DisplaySession::Pre, "NYS", "2026-09-28"),
        ]
    );
    // 08:49 is still forming at 08:50:00.x (it ends at 08:50 + 1 s settle).
    assert!(!bars.last().expect("bar").bar.complete);
    let watch = reader
        .watch(MarketId::Us, "KO")
        .expect("watch")
        .expect("row");
    assert_eq!(watch.session, Some(DisplaySession::Pre));
    assert_eq!(watch.venue.as_deref(), Some("NYS"));
    drop(reader);
    drop(live);
    let _ = std::fs::remove_dir_all(&state);
}

fn claim(id: &str, reason: DemandReason, at: i64) -> Demand {
    Demand {
        instrument_id: InstrumentId::new(id).expect("id"),
        reason,
        strategy_id: reason.is_trading().then(|| "S04".to_string()),
        requested_at_ns: at,
        weight: 1,
        urgency: NO_URGENCY,
        socket: true,
    }
}

/// The collector's KR socket: trade + book per instrument (2 wire units), 40
/// units. A desk claim may use only what no trading claim wanted; with the
/// trading demand over the cap it gets nothing, and open positions and
/// working orders are held whatever the desk asks.
#[test]
fn a_desk_claim_never_takes_a_trading_slot() {
    let config = HotConfig {
        book: BookFeed::Every,
        include_nxt: false,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(config, 40, 30 * SECOND).expect("hot set");
    let mut demands = vec![
        claim("000001", DemandReason::OpenPosition, 1),
        claim("000002", DemandReason::PendingOrder, 2),
    ];
    // 114 entry-near candidates (the 2026-09-28 KR demand): far over the cap.
    for i in 0..114 {
        demands.push(claim(
            &format!("1{i:05}"),
            DemandReason::EntryNearCandidate,
            10 + i,
        ));
    }
    let desk_at = demands.len();
    demands.push(claim("005930", DemandReason::OnDemandUi, 5));
    let update = hot.apply(&demands, 1_000).expect("cycle");
    let granted: Vec<&str> = update
        .allocation
        .subscribed
        .iter()
        .map(|s| s.instrument_id.as_str())
        .collect();
    assert!(granted.contains(&"000001") && granted.contains(&"000002"));
    assert!(!granted.contains(&"005930"));
    assert_eq!(update.wire_units(), 40);
    assert!(update.allocation.rejected.iter().any(|r| {
        r.instrument_id.as_str() == "005930" && r.reason == RejectReason::LimitReservedForTrading
    }));
    let (targets, held) = runner_tape_targets(&hot, &demands, &[desk_at], &update);
    assert!(held.is_empty());
    assert!(targets.iter().all(|t| t.instrument_id != "005930"));
    assert!(targets.iter().any(|t| t.instrument_id == "000001"));

    // Spare capacity: the desk gets a slot — and still no tape.
    let quiet = vec![
        claim("000001", DemandReason::OpenPosition, 1),
        claim("005930", DemandReason::OnDemandUi, 5),
    ];
    let update = hot.apply(&quiet, 2_000).expect("cycle");
    let (targets, held) = runner_tape_targets(&hot, &quiet, &[1], &update);
    assert_eq!(held, vec!["005930".to_string()]);
    assert_eq!(
        targets
            .iter()
            .map(|t| t.instrument_id.as_str())
            .collect::<Vec<_>>(),
        vec!["000001"]
    );

    // Trading demand comes back over the cap: the desk slot goes first, the
    // protective claims keep theirs.
    let update = hot.apply(&demands, 3_000).expect("cycle");
    assert!(
        update
            .allocation
            .evicted
            .iter()
            .any(|e| e.instrument_id.as_str() == "005930")
    );
    assert!(update.capacity_breach.is_none());

    // The same instrument demanded by the runner too stays on its tape.
    let both = vec![
        claim("005930", DemandReason::EntryNearCandidate, 1),
        claim("005930", DemandReason::OnDemandUi, 2),
    ];
    let update = hot.apply(&both, 4_000).expect("cycle");
    let (targets, _) = runner_tape_targets(&hot, &both, &[1], &update);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].instrument_id, "005930");
}

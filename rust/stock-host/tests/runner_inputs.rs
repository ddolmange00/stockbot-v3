//! `composition::runner_inputs` and `composition::universe_gate`: the DAT-24
//! rows the runner reads as of a decision instant — the `kr_status`
//! designation, the screeners' input tags, the adverse-disclosure poll and
//! the macro schedule, each knowable from its admission instant — and the
//! `STRATEGY.md` §2 KR universe a discovery must belong to.

#[path = "support/kr_status.rs"]
mod kr_status;
#[path = "support/kr_values.rs"]
mod kr_values;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use serde_json::json;
use sha2::{Digest, Sha256};
use stock_analysis::feature_commit::{OwnedFeature, commit_features, month_of};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::kr_status::{Block, Designation};
use stock_data::macro_window::MacroWindow;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::canonical::{EventRow, events_batch};
use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_host::composition::BarStore;
use stock_host::composition::daily_values::DailyValueBook;
use stock_host::composition::derive_reference::{ReferenceBook, ReferenceFact, ReferenceSource};
use stock_host::composition::runner_inputs::{
    DesignationReading, EVENT_ADMISSION_DELAY_NS, FEATURE_ADMISSION_DELAY_NS, LakeInputs,
};
use stock_host::composition::universe_gate::{GateInputs, UniverseGate};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
/// The session the readings are for: a Tuesday.
const SESSION: &str = "2026-09-22";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-inputs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn kst(day: &str, hour: u32, minute: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .from_local_datetime(&date(day).and_hms_opt(hour, minute, 0).expect("time"))
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("range")
}

/// A lake pair: `canonical` (symbol master, events) and `features`.
struct Lake {
    _temp: Temp,
    canonical: PathBuf,
    features: PathBuf,
}

impl Lake {
    fn new() -> Lake {
        let temp = Temp::new();
        let canonical = temp.0.join("canonical");
        let features = temp.0.join("features");
        fs::create_dir_all(&canonical).expect("canonical");
        fs::create_dir_all(&features).expect("features");
        Lake {
            _temp: temp,
            canonical,
            features,
        }
    }

    fn inputs(&self, now_ns: i64) -> LakeInputs {
        let mut inputs =
            LakeInputs::from_lake(Some(self.canonical.clone()), Some(self.features.clone()));
        inputs
            .refresh(&[MarketId::Kr, MarketId::Us], now_ns)
            .expect("read");
        inputs
    }
}

/// `CLEAR`, `INVEST_WARNING`, one field missing — and a ticker unlisted.
const CLEAN: &str = "KRX:000010";
const WARNED: &str = "KRX:000020";
const PARTIAL: &str = "KRX:000030";
const UNLISTED: &str = "KRX:000099";

fn designations(lake: &Lake, observed_ns: i64) -> BTreeMap<String, String> {
    let ids = kr_status::list_tickers(
        &lake.canonical,
        &[CLEAN, WARNED, PARTIAL],
        kst("2025-01-02", 9, 0),
    );
    let mut partial = kr_status::CLEAR.map(Some);
    partial[3] = None;
    kr_status::observe(
        &lake.features,
        &[
            (ids[CLEAN].as_str(), kr_status::CLEAR.map(Some)),
            (ids[WARNED].as_str(), kr_status::INVEST_WARNING.map(Some)),
            (ids[PARTIAL].as_str(), partial),
        ],
        observed_ns,
    );
    ids
}

/// The designation of the date's observation, from its admission on; one of
/// another date, a missing field, an unlisted ticker and no features lake are
/// unknown, never clear.
#[test]
fn the_designation_is_the_observation_of_the_date_once_admitted() {
    let lake = Lake::new();
    let observed = kst(SESSION, 7, 40);
    designations(&lake, observed);
    let admitted = observed + FEATURE_ADMISSION_DELAY_NS;
    let inputs = lake.inputs(kst(SESSION, 9, 0));
    let today = date(SESSION);

    assert!(matches!(
        inputs.designation(CLEAN, admitted - 1, today),
        DesignationReading::Unknown(_)
    ));
    assert_eq!(
        inputs.designation(CLEAN, admitted, today),
        DesignationReading::Decided {
            designation: Designation::Clear {
                notices: Vec::new()
            },
            observed_ns: observed,
        }
    );
    assert_eq!(
        inputs.designation(WARNED, admitted, today),
        DesignationReading::Decided {
            designation: Designation::Blocked {
                blocks: vec![Block::InvestWarning],
                notices: Vec::new(),
            },
            observed_ns: observed,
        }
    );
    match inputs.designation(PARTIAL, admitted, today) {
        DesignationReading::Decided {
            designation: Designation::Unknown { missing, .. },
            ..
        } => assert_eq!(missing, vec!["temp_stop_yn"]),
        other => panic!("a missing field decides nothing: {other:?}"),
    }
    match inputs.designation(UNLISTED, admitted, today) {
        DesignationReading::Unknown(why) => assert!(why.contains("does not resolve"), "{why}"),
        other => panic!("{other:?}"),
    }
    // The next day reads that day's observation: there is none yet.
    let next = date("2026-09-23");
    assert!(matches!(
        inputs.designation(CLEAN, kst("2026-09-23", 9, 0), next),
        DesignationReading::Unknown(_)
    ));
    let none = LakeInputs::from_lake(Some(lake.canonical.clone()), None);
    match none.designation(CLEAN, admitted, today) {
        DesignationReading::Unknown(why) => assert!(why.contains("no features lake"), "{why}"),
        other => panic!("{other:?}"),
    }
}

/// The screeners' input tags: 1 present, 0 absent; a `MISSING` row, no row,
/// and the US short variant (an owner decision) undecided with why.
#[test]
fn the_input_tags_are_present_absent_or_undecided_with_why() {
    let lake = Lake::new();
    let ids = kr_status::list_tickers(&lake.canonical, &[CLEAN], kst("2025-01-02", 9, 0));
    let run = kst("2026-09-21", 21, 30);
    let id = ids[CLEAN].as_str();
    let rows = vec![
        OwnedFeature::qty(
            id,
            run,
            "scrin_fund__fund_quality_strong".into(),
            1,
            run,
            "HEALTHY",
        ),
        OwnedFeature::missing(id, run, "scrin_fund__sue_premium".into(), "QTY", run),
        OwnedFeature::qty(
            id,
            run,
            "scrin_flow__supply_streak".into(),
            0,
            run,
            "HEALTHY",
        ),
        // DAT-27: the KIS lending proxy decided, the KRX balance surge side not produced.
        OwnedFeature::qty(
            id,
            run,
            "scrin_short__short_surge_proxy".into(),
            1,
            run,
            "HEALTHY",
        ),
    ];
    commit_features(
        &lake.features,
        rows,
        |row| {
            let set = row.feature_id.split("__").next().expect("set").to_owned();
            Ok(instrument_features_segment(
                MarketId::Kr,
                &set,
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("tags");
    let inputs = lake.inputs(kst(SESSION, 9, 0));
    let at = run + FEATURE_ADMISSION_DELAY_NS;
    let read = inputs.screen_inputs(MarketId::Kr, CLEAN, at, date("2026-09-21"));
    assert_eq!(
        read.decided,
        BTreeMap::from([
            ("FUND_QUALITY_STRONG".to_string(), true),
            ("SUPPLY_FOREIGN_INST_STREAK".to_string(), false),
            ("SHORT_SURGE_PROXY".to_string(), true),
        ])
    );
    assert_eq!(
        read.undecided.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "SUE_EARNINGS_PREMIUM".to_string(),
            "SUPPLY_ACCELERATING".to_string(),
            "SHORT_COVER_CANDIDATE".to_string(),
            "SHORT_SURGE_RISK".to_string(),
        ])
    );
    assert!(read.undecided["SUE_EARNINGS_PREMIUM"].contains("MISSING"));
    // Before admission nothing is decided.
    assert!(
        inputs
            .screen_inputs(MarketId::Kr, CLEAN, at - 1, date("2026-09-21"))
            .decided
            .is_empty()
    );
    let us = inputs.screen_inputs(MarketId::Us, "AAPL", at, date("2026-09-21"));
    assert!(us.undecided["SHORT_COVER_CANDIDATE"].contains("대표님 결정 대기"));
    assert!(us.undecided["SHORT_SURGE_PROXY"].contains("대표님 결정 대기"));
}

fn sha(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

/// One fixture event: `(event_id, instrument, payload, available, ingested,
/// revision, supersedes)`.
type EventFixture<'a> = (
    &'a str,
    Option<&'a str>,
    serde_json::Value,
    i64,
    i64,
    u32,
    Option<&'a str>,
);

/// Commits `rows` into `market=<market>/source=<source>/period=2026`.
fn commit_events(lake: &Lake, market: &str, source: &str, kind: &str, rows: &[EventFixture<'_>]) {
    let payloads: Vec<String> = rows.iter().map(|row| row.2.to_string()).collect();
    let digests: Vec<Vec<u8>> = payloads.iter().map(|payload| sha(payload)).collect();
    let events: Vec<EventRow<'_>> = rows
        .iter()
        .zip(payloads.iter().zip(&digests))
        .map(|(row, (payload, digest))| EventRow {
            event_id: row.0,
            instrument_id: row.1,
            source_id: source,
            // One logical fact per source event: the revision suffix off.
            source_event_id: row.0.split(":r").next().unwrap_or(row.0),
            event_kind: kind,
            source_event_kind: None,
            occurred_at_ns: None,
            available_at_ns: Some(row.3),
            available_date: None,
            availability_policy: "EXACT",
            ingested_at_ns: row.4,
            revision: row.5,
            supersedes: row.6,
            payload_json: payload,
            payload_sha256: digest,
            quality: "HEALTHY",
        })
        .collect();
    commit_partition(&CommitRequest {
        root: &lake.canonical,
        dataset: "events",
        partition: &format!("market={market}/source={source}/period=2026"),
        batches: &[events_batch(&events).expect("batch")],
        schema_version: stock_lake::schema::EVENTS_V1,
        key_columns: &["event_id"],
        expected_prev: 0,
        writer_id: "fixture",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("events");
}

/// The poll's filings of an instrument: each from its admission instant (the
/// later of its receipt and its ingest, plus the delay), at its latest
/// knowable revision; another instrument's are not its.
#[test]
fn a_polled_filing_is_read_from_its_admission_at_its_latest_revision() {
    let lake = Lake::new();
    let ids = kr_status::list_tickers(&lake.canonical, &[CLEAN, WARNED], kst("2025-01-02", 9, 0));
    let seen = kst(SESSION, 10, 5);
    let ingested = seen + 20 * NS;
    let filing = |title: &str| {
        json!({"rcept_no": "20260922000111", "rcept_dt": "20260922", "report_nm": title,
               "stock_code": "000010", "corp_name": "fixture", "pblntf_ty": "B"})
    };
    let other = json!({"rcept_no": "20260922000222", "rcept_dt": "20260922",
                       "report_nm": "감사보고서", "stock_code": "000020", "pblntf_ty": "I"});
    commit_events(
        &lake,
        "KR",
        "dart_list_poll",
        "DISCLOSURE_FILED",
        &[
            (
                "dart_list_poll:20260922000111:r0",
                Some(ids[CLEAN].as_str()),
                filing("주요사항보고서(유상증자결정)"),
                seen,
                ingested,
                0,
                None,
            ),
            (
                "dart_list_poll:20260922000111:r1",
                Some(ids[CLEAN].as_str()),
                filing("[정정]주요사항보고서(유상증자결정)"),
                seen + 10 * MINUTE,
                seen + 10 * MINUTE,
                1,
                Some("dart_list_poll:20260922000111:r0"),
            ),
            (
                "dart_list_poll:20260922000222:r0",
                Some(ids[WARNED].as_str()),
                other,
                seen,
                ingested,
                0,
                None,
            ),
        ],
    );
    let inputs = lake.inputs(kst(SESSION, 11, 0));
    let admitted = ingested + EVENT_ADMISSION_DELAY_NS;
    assert!(inputs.polled_filings(CLEAN, admitted - 1).is_empty());
    let first = inputs.polled_filings(CLEAN, admitted);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].filing, "20260922000111");
    assert_eq!(first[0].title, "주요사항보고서(유상증자결정)");
    assert_eq!(first[0].date, date(SESSION));
    assert_eq!(first[0].available_at_ns, admitted);
    let later = inputs.polled_filings(CLEAN, seen + 10 * MINUTE + EVENT_ADMISSION_DELAY_NS);
    assert_eq!(later.len(), 1, "one filing, its latest revision");
    assert_eq!(later[0].title, "[정정]주요사항보고서(유상증자결정)");
    assert!(inputs.polled_filings(UNLISTED, admitted).is_empty());

    // The market-wide read the disclosure seeds take (정민님 2026-11-03): each filing first seen
    // after `since` — by its earliest revision, so a later revision of an older filing is not
    // new — at its latest revision, with the ticker the filing names.
    let now = seen + 10 * MINUTE + EVENT_ADMISSION_DELAY_NS;
    let all = inputs.kr_filings_since(admitted - 1, now);
    let got: Vec<(&str, &str, &str, i64)> = all
        .iter()
        .map(|(ticker, filing)| {
            (
                ticker.as_str(),
                filing.filing.as_str(),
                filing.title.as_str(),
                filing.available_at_ns,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (
                "000010",
                "20260922000111",
                "[정정]주요사항보고서(유상증자결정)",
                admitted
            ),
            ("000020", "20260922000222", "감사보고서", admitted),
        ]
    );
    assert!(inputs.kr_filings_since(admitted, now).is_empty());
    assert!(
        inputs
            .kr_filings_since(admitted - 1, admitted - 1)
            .is_empty()
    );
}

/// The macro schedule as knowable: before the ledger's rows are admitted the
/// window cannot be told (`NOT_READY`); inside a scheduled release's window
/// it is `ACTIVE`.
#[test]
fn the_macro_window_reads_the_schedule_known_at_the_instant() {
    let lake = Lake::new();
    let received = kst("2026-09-20", 7, 15);
    let release = |kind: &str, country: &str, at: i64, id: &str| {
        json!({"kind": kind, "country": country, "scheduled_at_utc_ns": at,
               "ledger_event_id": id})
    };
    let cpi_at = kst(SESSION, 8, 0);
    let rows: Vec<(String, serde_json::Value)> = vec![(
        "macro:KR:CPI".into(),
        release("CPI", "KR", cpi_at, "KR:MODS:CPI:2026-09-22"),
    )];
    let rows: Vec<EventFixture<'_>> = rows
        .iter()
        .map(|(id, payload)| {
            (
                id.as_str(),
                None,
                payload.clone(),
                received,
                received,
                0,
                None,
            )
        })
        .collect();
    commit_events(
        &lake,
        "GLOBAL",
        "macro_releases",
        "MACRO_RELEASE_SCHEDULED",
        &rows,
    );
    let inputs = lake.inputs(kst(SESSION, 9, 0));
    let before = inputs
        .macro_window(MarketId::Kr, received + EVENT_ADMISSION_DELAY_NS - 1)
        .expect("kernel");
    assert!(matches!(before, MacroWindow::NotReady { .. }), "{before:?}");
    let inside = inputs
        .macro_window(MarketId::Kr, cpi_at + MINUTE)
        .expect("kernel");
    assert!(matches!(inside, MacroWindow::Active { .. }), "{inside:?}");
}

// ── the §2 universe gate ─────────────────────────────────────────────────────

fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (first, last) = (date("2026-06-01"), date("2026-12-31"));
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 {
            open.insert(day);
        }
        day = day.succ_opt().expect("next");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "inputs-test-v1").expect("calendar"))
}

/// The `n` sessions of the test calendar through `day`, oldest first (the gate's 20-session mean).
fn sessions_through(day: &str, n: usize) -> Vec<String> {
    let calendar = calendar();
    let mut out = vec![date(day)];
    while out.len() < n {
        let before = stock_host::composition::liquidity_floor::previous_session(
            calendar.as_ref(),
            *out.last().expect("a session"),
        )
        .expect("a session before");
        out.push(before);
    }
    out.into_iter().rev().map(|day| day.to_string()).collect()
}

/// A completed `D1` bar of `instrument` on `day`, its traded value `turnover`.
fn bar(instrument: &str, day: &str, turnover: Option<i64>) -> NormalizedFact {
    let calendar = calendar();
    let end = session_interval(Timeframe::D1, calendar.as_ref(), date(day))
        .expect("calendar")
        .expect("a session")
        .end_ns;
    let p = |raw: i64| Fixed::new(raw, 0).expect("price");
    let mut values = BTreeMap::from([
        ("open".into(), p(10_000)),
        ("high".into(), p(10_100)),
        ("low".into(), p(9_900)),
        ("close".into(), p(10_000)),
        ("volume".into(), p(1_000)),
    ]);
    if let Some(turnover) = turnover {
        values.insert("turnover".into(), p(turnover));
    }
    NormalizedFact {
        provider: ProviderId::new("KRX_DAILY").expect("provider"),
        route: "kr-daily".into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end + NS,
        revision: 0,
        quality: Quality::Healthy,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The detection's session and the instruments the gate is asked about:
/// `(ticker, cap, traded value)` — the floor is the owner's fixed 10억 (2026-10-12) whatever the
/// narrow universe's samples say; the cap floor is 500억.
const DETECTED: &str = "2026-09-21";
const BIG: &str = "KRX:000100";
const SMALL: &str = "KRX:000200";
const THIN: &str = "KRX:000300";
const NO_VALUE: &str = "KRX:000400";

#[test]
fn a_kr_discovery_must_belong_to_the_universe_or_says_why_not() {
    let lake = Lake::new();
    let tickers = [BIG, SMALL, THIN, NO_VALUE, WARNED, CLEAN];
    let ids = kr_status::list_tickers(&lake.canonical, &tickers, kst("2025-01-02", 9, 0));
    let observed = kst(DETECTED, 7, 40);
    let mut rows: Vec<(&str, [Option<i64>; 5])> = Vec::new();
    for ticker in [BIG, SMALL, THIN, NO_VALUE] {
        rows.push((ids[ticker].as_str(), kr_status::CLEAR.map(Some)));
    }
    rows.push((ids[WARNED].as_str(), kr_status::INVEST_WARNING.map(Some)));
    // CLEAN has no observation at all.
    kr_status::observe(&lake.features, &rows, observed);
    let inputs = lake.inputs(kst(DETECTED, 20, 0));

    let calendar = calendar();
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar.clone())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    let traded = [
        (BIG, Some(6_000_000_000)),
        (SMALL, Some(6_000_000_000)),
        (THIN, Some(900_000_000)),
        (NO_VALUE, None),
        (WARNED, Some(6_000_000_000)),
        (CLEAN, Some(6_000_000_000)),
    ];
    // Twenty sessions of each (owner 2026-10-13: the gate reads the 20-session mean).
    for day in sessions_through(DETECTED, 20) {
        for (ticker, turnover) in traded {
            let fact = bar(ticker, &day, turnover);
            let at = fact.ingested_at_ns;
            store.admit(&d1, &fact, at).expect("admitted");
        }
    }
    let cap = |ticker: &str| if ticker == SMALL { 4e10 } else { 2e11 };
    let refs = ReferenceBook::from_rows(
        tickers
            .iter()
            .map(|ticker| {
                (
                    MarketId::Kr,
                    (*ticker).to_string(),
                    ReferenceFact {
                        source: ReferenceSource::KrxOpenapiDaily,
                        as_of: date(DETECTED),
                        revision: 0,
                        knowable_ns: kst(DETECTED, 16, 0),
                        sector: None,
                        sector_code: None,
                        market_cap: Some(cap(ticker)),
                        board: None,
                    },
                )
            })
            .collect(),
    );
    let universe: Vec<&str> = tickers.to_vec();
    let none = DailyValueBook::default();
    let gate_inputs = GateInputs {
        bars: &store,
        refs: &refs,
        lake: &inputs,
        values: &none,
        calendar: calendar.as_ref(),
        universe: &universe,
    };
    let mut gate = UniverseGate::default();
    let at = kst(DETECTED, 19, 0);
    let session = date(DETECTED);
    let mut judge = |ticker: &str| gate.judge(&gate_inputs, ticker, session, at);

    assert_eq!(judge(BIG), Ok(20), "judged on the 20-session mean");
    let (code, detail) = judge(SMALL).expect_err("under 500억");
    assert_eq!(code, "BELOW_MARKET_CAP", "{detail}");
    // It names the market-cap line, not the liquidity floor beside it.
    assert!(detail.contains("< 50000000000"), "{detail}");
    assert!(detail.contains("market-cap line"), "{detail}");
    assert!(!detail.contains("fixed_fallback"), "{detail}");
    let (code, detail) = judge(THIN).expect_err("under the floor");
    assert_eq!(code, "BELOW_LIQUIDITY", "{detail}");
    assert!(
        detail.starts_with("20세션 평균 대금 9.0억 < 10억")
            && detail.contains("TURNOVER_MEAN_N:20")
            && detail.contains("owner_fixed_10eok")
            && detail.contains(stock_strategy::universe::KR_UNIVERSE_RULE),
        "the floor read says what it is: {detail}"
    );
    let (code, detail) = judge(NO_VALUE).expect_err("no official traded value");
    assert_eq!(code, "NOT_READY", "{detail}");
    assert!(detail.starts_with("TURNOVER_HISTORY_SHORT:0"), "{detail}");
    let (code, detail) = judge(WARNED).expect_err("designated");
    assert_eq!(code, "DESIGNATED", "{detail}");
    assert!(detail.starts_with("INVEST_WARNING"), "{detail}");
    let (code, detail) = judge(CLEAN).expect_err("no designation observed");
    assert_eq!(code, "NOT_READY", "{detail}");
    // Before the cap is knowable the cap is unknown, never under the floor.
    let (code, _) = gate
        .judge(&gate_inputs, BIG, session, kst(DETECTED, 15, 59))
        .expect_err("cap not yet knowable");
    assert_eq!(code, "NOT_READY");
}

/// A KR bar of a trade without its own traded value reads the official one
/// observed beside it (`daily_values`, the KRX board's `ACC_TRDVAL`,
/// `KRX_ONLY`) once knowable at the decision: `NOT_READY` before, a member
/// after. A bar's own value stands whatever the book says — compared, never
/// replaced.
#[test]
fn a_kr_bar_without_its_traded_value_reads_the_official_one_beside_it() {
    const OFFICIAL: &str = "000510";
    const OWN: &str = "000520";
    let lake = Lake::new();
    let tickers = [OFFICIAL, OWN];
    let ids = kr_status::list_tickers(&lake.canonical, &tickers, kst("2025-01-02", 9, 0));
    let rows: Vec<(&str, [Option<i64>; 5])> = tickers
        .iter()
        .map(|ticker| (ids[*ticker].as_str(), kr_status::CLEAR.map(Some)))
        .collect();
    kr_status::observe(&lake.features, &rows, kst(DETECTED, 7, 40));
    let inputs = lake.inputs(kst(DETECTED, 20, 0));

    let calendar = calendar();
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar.clone())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    // Nineteen earlier sessions of each bar's own value, then the judged one.
    let days = sessions_through(DETECTED, 20);
    for day in &days[..19] {
        for (ticker, turnover) in [(OFFICIAL, 6_000_000_000), (OWN, 900_000_000)] {
            let fact = bar(ticker, day, Some(turnover));
            let at = fact.ingested_at_ns;
            store.admit(&d1, &fact, at).expect("admitted");
        }
    }
    for (ticker, turnover) in [(OFFICIAL, None), (OWN, Some(900_000_000))] {
        let fact = bar(ticker, DETECTED, turnover);
        let at = fact.ingested_at_ns;
        store.admit(&d1, &fact, at).expect("admitted");
    }
    let refs = ReferenceBook::from_rows(
        tickers
            .iter()
            .map(|ticker| {
                (
                    MarketId::Kr,
                    (*ticker).to_string(),
                    ReferenceFact {
                        source: ReferenceSource::KrxOpenapiDaily,
                        as_of: date(DETECTED),
                        revision: 0,
                        knowable_ns: kst(DETECTED, 16, 0),
                        sector: None,
                        sector_code: None,
                        market_cap: Some(2e11),
                        board: None,
                    },
                )
            })
            .collect(),
    );
    let knowable = kst(DETECTED, 18, 30);
    kr_values::commit(
        &lake.canonical,
        &[
            (OFFICIAL, date(DETECTED), 6_000_000_000, knowable, 0),
            (OWN, date(DETECTED), 7_000_000_000, knowable, 0),
        ],
        0,
    );
    let values = kr_values::book(&lake.canonical);
    let universe: Vec<&str> = tickers.to_vec();
    let gate_inputs = GateInputs {
        bars: &store,
        refs: &refs,
        lake: &inputs,
        values: &values,
        calendar: calendar.as_ref(),
        universe: &universe,
    };
    let mut gate = UniverseGate::default();
    let session = date(DETECTED);

    // Before the judged session's official value is knowable the mean is of the 19 known
    // sessions (n ≥ 5, lead 46 2026-10-13); once knowable, of all 20.
    assert_eq!(
        gate.judge(&gate_inputs, OFFICIAL, session, knowable - 1),
        Ok(19)
    );
    assert_eq!(
        gate.judge(&gate_inputs, OFFICIAL, session, knowable),
        Ok(20)
    );
    // The bar's own 9억 is under the owner's fixed 10억 floor (2026-10-12); the book's 70억 is
    // not read.
    let (code, detail) = gate
        .judge(&gate_inputs, OWN, session, knowable)
        .expect_err("its own value is under the floor");
    assert_eq!(code, "BELOW_LIQUIDITY", "{detail}");
    assert!(
        detail.starts_with("20세션 평균 대금 9.0억 < 10억"),
        "{detail}"
    );
}

/// Owner 2026-10-13 05:0x (review A A3-1) and lead 46: the floor reads the mean official traded
/// value of the known sessions among the last 20 (5 at least) — a 12-session listing whose day
/// before the move traded 0.8억 but whose 12 sessions average 15억 is in the universe, judged on
/// 12 (`TURNOVER_MEAN_N:12`); the one-day reading left the 10-12 movers out.
#[test]
fn a_dry_day_before_a_move_keeps_a_name_whose_mean_passes() {
    const DRY: &str = "KRX:000610";
    let lake = Lake::new();
    let ids = kr_status::list_tickers(&lake.canonical, &[DRY], kst("2025-01-02", 9, 0));
    kr_status::observe(
        &lake.features,
        &[(ids[DRY].as_str(), kr_status::CLEAR.map(Some))],
        kst(DETECTED, 7, 40),
    );
    let inputs = lake.inputs(kst(DETECTED, 20, 0));
    let calendar = calendar();
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar.clone())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    let days = sessions_through(DETECTED, 12);
    for (at, day) in days.iter().enumerate() {
        // 11 sessions of 16.29억, the judged one 0.8억: a mean of 15.0억 over 12.
        let turnover = if at == 11 { 80_000_000 } else { 1_629_090_909 };
        let fact = bar(DRY, day, Some(turnover));
        let admitted = fact.ingested_at_ns;
        store.admit(&d1, &fact, admitted).expect("admitted");
    }
    let refs = ReferenceBook::from_rows(vec![(
        MarketId::Kr,
        DRY.to_string(),
        ReferenceFact {
            source: ReferenceSource::KrxOpenapiDaily,
            as_of: date(DETECTED),
            revision: 0,
            knowable_ns: kst(DETECTED, 16, 0),
            sector: None,
            sector_code: None,
            market_cap: Some(8e10),
            board: None,
        },
    )]);
    let none = DailyValueBook::default();
    let universe = vec![DRY];
    let gate_inputs = GateInputs {
        bars: &store,
        refs: &refs,
        lake: &inputs,
        values: &none,
        calendar: calendar.as_ref(),
        universe: &universe,
    };
    assert_eq!(
        UniverseGate::default().judge(&gate_inputs, DRY, date(DETECTED), kst(DETECTED, 19, 0)),
        Ok(12),
        "admitted on its 12 sessions' mean (TURNOVER_MEAN_N:12)"
    );
}

// ── the 300 s poll in A11 and §7-1 ⑤ ───────────────────────────────────────

fn polled(
    filing: &str,
    title: &str,
    day: &str,
    admitted_ns: i64,
) -> stock_strategy::disclosure::PolledFiling {
    stock_strategy::disclosure::PolledFiling {
        date: date(day),
        filing: filing.into(),
        title: title.into(),
        available_at_ns: admitted_ns,
    }
}

/// `STRATEGY.md` §7-1 ⑤ "폴 300초": a block filing the poll holds blocks new
/// risk from its admission on, the same session, with no snapshot read at
/// all; without one, no snapshot is unknown — the poll's silence proves
/// nothing.
#[test]
fn a_polled_block_filing_blocks_new_risk_the_same_session() {
    use stock_host::composition::disclosure::{self, DisclosureGate, POLL_SOURCE};
    let calendar = calendar();
    let admitted = kst(SESSION, 10, 8);
    let filings = vec![polled(
        "20260922000111",
        "주요사항보고서(횡령ㆍ배임 혐의발생)",
        SESSION,
        admitted,
    )];
    let usable_then: Vec<_> = filings
        .iter()
        .filter(|filing| filing.available_at_ns <= admitted)
        .cloned()
        .collect();
    match disclosure::entry_gate(
        None,
        &usable_then,
        &[],
        calendar.as_ref(),
        MarketId::Kr,
        CLEAN,
        admitted,
    ) {
        DisclosureGate::Blocked { source, hit } => {
            assert_eq!(source, POLL_SOURCE);
            assert_eq!(hit.filing, "20260922000111");
        }
        other => panic!("{other:?}"),
    }
    match disclosure::entry_gate(
        None,
        &[],
        &[],
        calendar.as_ref(),
        MarketId::Kr,
        CLEAN,
        admitted,
    ) {
        DisclosureGate::Unknown { reason } => assert!(reason.contains("acc_inputs"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // Not usable before its admission: the kernel reads only filings
    // available at the decision.
    match disclosure::entry_gate(
        None,
        &filings,
        &[],
        calendar.as_ref(),
        MarketId::Kr,
        CLEAN,
        admitted - 1,
    ) {
        DisclosureGate::Unknown { .. } => {}
        other => panic!("{other:?}"),
    }
    // The US reads the SEC 8-Ks by the same rules (owner D5, 2026-10-14): a 1.03 the poll holds
    // blocks new risk; without one, no fetch receipt states the window covered — unknown, never
    // clear.
    let bankruptcy = polled("0000320193-26-000101", "8-K:1.03,9.01", SESSION, admitted);
    match disclosure::entry_gate(
        None,
        std::slice::from_ref(&bankruptcy),
        &[],
        calendar.as_ref(),
        MarketId::Us,
        "AAPL",
        admitted,
    ) {
        DisclosureGate::Blocked { source, hit } => {
            assert_eq!(source, disclosure::SEC_SOURCE);
            assert_eq!(hit.classification.category, "bankruptcy");
        }
        other => panic!("{other:?}"),
    }
    match disclosure::entry_gate(
        None,
        &[],
        &[],
        calendar.as_ref(),
        MarketId::Us,
        "AAPL",
        admitted,
    ) {
        DisclosureGate::Unknown { reason } => {
            assert!(reason.contains("SEC fetch receipt"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
}

/// STR-32 §0-2 PB-MOM catalyst, as the feature layer reads it
/// (`stock_features::disclosure_readings`; the host's copy went with stage 3): a filing of the
/// decision day the poll holds is today's catalyst, classified by the one title table; without a
/// snapshot the previous session states why it was not read; before the filing's admission no
/// filing is held, and without a receipt of the day's list that is stated as unread, never read
/// as no filing — with one it is a covered none (lead 6e 2026-10-14); the US reads its 8-Ks and
/// its fetch receipts.
#[test]
fn the_catalyst_is_the_days_polled_filings_with_the_causes_of_what_was_not_read() {
    use stock_features::disclosure_readings::{
        CatalystReading, DAY_UNREAD_CAUSE, SEC_SOURCE, catalyst, catalyst_reading, decision_day,
    };
    use stock_features::{DisclosureFeed, DisclosureSource, ListReceipt, SecReceipt};
    let calendar = calendar();
    let admitted = kst(SESSION, 10, 8);
    let day = |market: MarketId, at: i64| decision_day(calendar.as_ref(), market, at);
    // KR without an admissible snapshot: the runner states why (`disclosure::disclosure_source`).
    let no_snapshot = "no KR acc_inputs.v1 snapshot is admissible";
    let previous_unread = format!("전 세션 공시 미확인: {no_snapshot}");
    let kr = DisclosureSource {
        feed: DisclosureFeed::NoSnapshot(no_snapshot.to_owned()),
        polled: vec![polled(
            "20260922000222",
            "단일판매ㆍ공급계약체결",
            SESSION,
            admitted,
        )],
    };
    match catalyst(
        Some(&kr),
        &[],
        day(MarketId::Kr, admitted),
        MarketId::Kr,
        admitted,
    ) {
        CatalystReading::Read {
            today,
            covered_through,
            previous_session,
            source,
            causes,
        } => {
            assert_eq!(today.len(), 1);
            assert_eq!(covered_through, None);
            assert_eq!(today[0].filing, "20260922000222");
            assert_eq!(today[0].classification.category, "major_contract");
            assert!(today[0].classification.severity > 0);
            assert!(previous_session.is_empty());
            assert_eq!(source, None);
            assert_eq!(causes, std::slice::from_ref(&previous_unread));
        }
        other => panic!("{other:?}"),
    }
    match catalyst(
        Some(&kr),
        &[],
        day(MarketId::Kr, admitted - 1),
        MarketId::Kr,
        admitted - 1,
    ) {
        CatalystReading::Read { today, causes, .. } => {
            assert!(today.is_empty());
            assert_eq!(
                causes,
                [DAY_UNREAD_CAUSE.to_owned(), previous_unread.clone()]
            );
        }
        other => panic!("{other:?}"),
    }
    // A DART day-list receipt of the decision day, committed before the instant: no filing is a
    // covered none through the read's start; a receipt of another day, or one committed after
    // the instant, covers nothing.
    let receipt = |list_date: &str, fetched: i64, knowable: i64| ListReceipt {
        receipt_id: format!("KR:{list_date}:{fetched}"),
        list_date: list_date.parse().expect("a date"),
        fetched_at_ns: fetched,
        knowable_ns: knowable,
    };
    let read_whole = [receipt(SESSION, admitted - 120 * NS, admitted - 100 * NS)];
    match catalyst(
        Some(&kr),
        &read_whole,
        day(MarketId::Kr, admitted - 1),
        MarketId::Kr,
        admitted - 1,
    ) {
        CatalystReading::Read {
            today,
            covered_through,
            causes,
            ..
        } => {
            assert!(today.is_empty());
            assert_eq!(covered_through, Some(admitted - 120 * NS));
            assert_eq!(causes, std::slice::from_ref(&previous_unread));
        }
        other => panic!("{other:?}"),
    }
    for stale in [
        receipt("2026-09-21", admitted - 120 * NS, admitted - 100 * NS),
        receipt(SESSION, admitted - 120 * NS, admitted),
    ] {
        match catalyst(
            Some(&kr),
            std::slice::from_ref(&stale),
            day(MarketId::Kr, admitted - 1),
            MarketId::Kr,
            admitted - 1,
        ) {
            CatalystReading::Read {
                covered_through, ..
            } => assert_eq!(covered_through, None, "{stale:?}"),
            other => panic!("{other:?}"),
        }
    }
    // The US: the day's 8-Ks (decision day = the New York date, 2026-09-21 at 21:08 EDT); a 1.01
    // is held as the day's filing and is no positive (a record category since 2026-10-29): the
    // catalyst is a known 0.
    let us = |polled: Vec<stock_strategy::disclosure::PolledFiling>, receipts: Vec<SecReceipt>| {
        DisclosureSource {
            feed: DisclosureFeed::SecReceipts(receipts),
            polled,
        }
    };
    let agreement = us(
        vec![polled(
            "0000320193-26-000202",
            "8-K:1.01,9.01",
            "2026-09-21",
            admitted,
        )],
        Vec::new(),
    );
    let reading = catalyst(
        Some(&agreement),
        &[],
        day(MarketId::Us, admitted),
        MarketId::Us,
        admitted,
    );
    match &reading {
        CatalystReading::Read { today, source, .. } => {
            assert_eq!(today.len(), 1);
            assert_eq!(today[0].classification.category, "material_agreement");
            assert_eq!(today[0].classification.severity, 0, "{today:?}");
            assert_eq!(source.as_deref(), Some(SEC_SOURCE));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        catalyst_reading(&reading).expect("a filing of the day held"),
        0.0
    );
    // The US without an 8-K today: the instrument's SEC fetch receipt of the New York decision
    // day covers it; none — unread.
    let fetched = admitted - 600 * NS;
    let sec = SecReceipt {
        since: "2026-09-18".parse().expect("a date"),
        truncated: false,
        recent_from_ns: None,
        fetched_at_ns: fetched,
        knowable_ns: fetched + NS,
    };
    for (receipts, covered) in [(vec![sec], Some(fetched)), (Vec::new(), None)] {
        let filer = us(Vec::new(), receipts);
        match catalyst(
            Some(&filer),
            &[],
            day(MarketId::Us, admitted),
            MarketId::Us,
            admitted,
        ) {
            CatalystReading::Read {
                today,
                covered_through,
                causes,
                ..
            } => {
                assert!(today.is_empty());
                assert_eq!(covered_through, covered);
                let unread: &[&str] = if covered.is_none() {
                    &[DAY_UNREAD_CAUSE]
                } else {
                    &[]
                };
                assert_eq!(causes, unread, "{covered:?}");
            }
            other => panic!("{other:?}"),
        }
    }
}

/// O-30e: a KR 공개매수신고서 the poll read with its cash price carries its cash mark into the title
/// the kernel reads; any other reading (unjudged, a broken figure) or filing carries none.
#[test]
fn a_kr_tender_offer_title_carries_its_cash_price() {
    use stock_host::composition::runner_inputs::kr_title;
    let read = json!({"tender_offer": {"class": "TENDER_CASH", "price_krw": "32000"}});
    assert_eq!(
        kr_title("공개매수신고서", &read),
        "공개매수신고서 [TENDER:CASH@32000]"
    );
    let unjudged = json!({"tender_offer": {"class": "UNJUDGEABLE", "why": "가격 없음"}});
    assert_eq!(kr_title("공개매수신고서", &unjudged), "공개매수신고서");
    let broken = json!({"tender_offer": {"class": "TENDER_CASH", "price_krw": "32,000"}});
    assert_eq!(kr_title("공개매수신고서", &broken), "공개매수신고서");
    assert_eq!(
        kr_title(" 공개매수결과보고서 ", &json!({})),
        "공개매수결과보고서"
    );
}

/// O-30c: an 8-K 1.01 the poll read as the company's cash merger carries the cash a share into the
/// title the kernel reads ([`merger_cash`]); any other 1.01, a missing or broken figure, or another
/// item carries none — and both readings of one 8-K read apart.
#[test]
fn an_8k_1_01_title_carries_a_cash_merger_reading() {
    use stock_host::composition::runner_inputs::sec_title;
    use stock_strategy::disclosure::merger_cash;
    let payload = |class: &str, cash: Option<&str>| {
        let mut item = json!({ "class": class });
        if let Some(cash) = cash {
            item["cash_per_share"] = json!(cash);
        }
        json!({"form": "8-K", "item_101": item}).to_string()
    };
    let lxp = sec_title(
        "8-K:1.01,5.03,7.01,9.01",
        &payload("MERGER_CASH", Some("61.20")),
    );
    assert_eq!(lxp, "8-K:1.01,5.03,7.01,9.01 [1.01:MERGER_CASH@61.20]");
    assert_eq!(merger_cash(&lxp), Some("61.20"));
    for title in [
        sec_title("8-K:1.01,2.03,9.01", &payload("NO_CASH_MERGER", None)),
        sec_title("8-K:1.01", &payload("MERGER_CASH", None)),
        sec_title("8-K:1.01", &payload("MERGER_CASH", Some("6]1"))),
        sec_title("8-K:2.02", &payload("MERGER_CASH", Some("61.20"))),
    ] {
        assert_eq!(merger_cash(&title), None, "{title}");
    }
    let both = json!({
        "item_101": {"class": "MERGER_CASH", "cash_per_share": "61.20"},
        "item_301": {"class": "DELISTING"},
    })
    .to_string();
    assert_eq!(
        sec_title("8-K:1.01,3.01", &both),
        "8-K:1.01,3.01 [1.01:MERGER_CASH@61.20] [3.01:DELISTING]"
    );
    // The agreement's date, a merger agreement terminated, the company acquired (lead 11-04).
    let dated = json!({"item_101": {"class": "MERGER_CASH", "cash_per_share": "61.20",
                                     "agreement_date": "2026-07-20"}})
    .to_string();
    assert_eq!(
        sec_title("8-K:1.01", &dated),
        "8-K:1.01 [1.01:MERGER_CASH@61.20~2026-07-20]"
    );
    let ended = json!({"item_102": {"class": "MERGER_TERMINATED", "agreement_date": "2026-07-20"}})
        .to_string();
    assert_eq!(
        sec_title("8-K:1.02,9.01", &ended),
        "8-K:1.02,9.01 [1.02:MERGER_TERMINATED~2026-07-20]"
    );
    let other = json!({"item_102": {"class": "OTHER_TERMINATION"}}).to_string();
    assert_eq!(sec_title("8-K:1.02", &other), "8-K:1.02");
    let acquired = json!({"item_201": {"class": "ACQUIRED"}}).to_string();
    assert_eq!(sec_title("8-K:2.01", &acquired), "8-K:2.01 [2.01:ACQUIRED]");
    let own = json!({"item_201": {"class": "NOT_ACQUIRED"}}).to_string();
    assert_eq!(sec_title("8-K:2.01", &own), "8-K:2.01");
}

/// An 8-K 3.01 carries the poll's reading of its text into the title the kernel classifies (lead 6e
/// 2026-10-14): a delisting notice reads as 상장폐지, a voluntary transfer as nothing, no reading
/// (or one that decided nothing) as the unjudged block; another item's title is untouched.
#[test]
fn an_8k_3_01_title_carries_the_reading_of_its_text() {
    use stock_host::composition::runner_inputs::sec_title;
    use stock_strategy::disclosure::classify;
    let payload = |class: &str| json!({"form": "8-K", "item_301": {"class": class}}).to_string();
    let delisting = sec_title("8-K:3.01,9.01", &payload("DELISTING_DEFICIENCY"));
    assert_eq!(delisting, "8-K:3.01,9.01 [3.01:DELISTING_DEFICIENCY]");
    assert_eq!(classify(&delisting).category, "delisting");
    // A merger's delisting (lead 08 2026-10-14): a cash-out on the close — Item 2.01 and the cash
    // a share is paid the poll read (LXP 11-02, $61.20) — blocks and freezes, never exits or
    // trims (O-30 — the broker pays); without both it exits as before (O-30 safety audit).
    let priced = |cash: &str| {
        json!({"form": "8-K", "item_301": {"class": "DELISTING_CASH_OUT", "cash_per_share": cash}})
            .to_string()
    };
    let lxp = sec_title(
        "8-K:2.01,3.01,3.03,5.01,5.02,5.03,7.01,8.01,9.01",
        &priced("61.20"),
    );
    assert_eq!(
        lxp,
        "8-K:2.01,3.01,3.03,5.01,5.02,5.03,7.01,8.01,9.01 [3.01:DELISTING_CASH_OUT@61.20]"
    );
    let cash_out = classify(&lxp);
    assert_eq!(cash_out.category, "corporate_action_cash_out");
    assert!(
        !cash_out.exits() && !cash_out.reduces() && cash_out.blocks_entry() && cash_out.freezes()
    );
    // A Chapter 11 delisting notice alone whose text names an asset sale "in cash": no 2.01 —
    // the exit stays, priced or not.
    for title in [
        sec_title("8-K:3.01", &payload("DELISTING_CASH_OUT")),
        sec_title("8-K:3.01,9.01", &priced("0.75")),
    ] {
        let chapter_11 = classify(&title);
        assert_eq!(chapter_11.category, "delisting_merger", "{title}");
        assert!(chapter_11.exits() && chapter_11.blocks_entry(), "{title}");
    }
    // The close named but the figure not read (or none a figure): the exit stays.
    for title in [
        sec_title("8-K:2.01,3.01,3.03", &payload("DELISTING_CASH_OUT")),
        sec_title("8-K:2.01,3.01,3.03", &priced("61.20]")),
    ] {
        let unpriced = classify(&title);
        assert_eq!(unpriced.category, "delisting_merger", "{title}");
        assert!(unpriced.exits(), "{title}");
    }
    let conversion = classify(&sec_title(
        "8-K:2.01,3.01,3.03",
        &payload("DELISTING_CONVERSION"),
    ));
    assert_eq!(conversion.category, "corporate_action_unfollowed");
    assert!(!conversion.exits() && conversion.blocks_entry() && conversion.freezes());
    assert_eq!(
        classify(&sec_title("8-K:3.01", &payload("DELISTING"))).category,
        "delisting"
    );
    assert_eq!(
        classify(&sec_title("8-K:3.01,9.01", &payload("TRANSFER"))).category,
        "neutral"
    );
    let unread = sec_title("8-K:3.01", &payload("UNJUDGEABLE"));
    assert_eq!(unread, "8-K:3.01");
    assert_eq!(classify(&unread).category, "listing_notice_unjudged");
    assert_eq!(sec_title("8-K:3.01", "{}"), "8-K:3.01");
    assert_eq!(
        sec_title("8-K:2.02,9.01", &payload("DELISTING")),
        "8-K:2.02,9.01"
    );
}

/// A fired disclosure verdict: its filing's source and the hit ([`layer_verdicts`]).
type Verdict = (String, stock_strategy::disclosure::Hit);

/// The §7-1 ⑤ and §7-1c verdicts of a lot of `instrument` entered on `entered`, as the runner
/// reads them since c4a398cc2: the feature layer's `adverse_disclosure` (exit x1) and
/// `disclosure_freeze` over the instrument's disclosure input — no snapshot admissible (KR) or no
/// SEC fetch receipt (US), and the polled filings, what the runner hands `on_disclosure` in
/// `AccountGates::sources` — at `at`, the market's `sessions` given. Each verdict's filing with
/// the source the layer names; `None` = not fired.
fn layer_verdicts(
    market: MarketId,
    instrument: &str,
    polled: Vec<stock_strategy::disclosure::PolledFiling>,
    entered: NaiveDate,
    sessions: Vec<(i64, i64)>,
    at: i64,
) -> (Option<Verdict>, Option<Verdict>) {
    use stock_features::{
        AsOf, DisclosureFeed, DisclosureSource, FeatureLayer, Sources, Subject, SubjectAnchors,
    };
    let mut sources = Sources::default();
    sources.set_sessions(market, sessions);
    let feed = match market {
        MarketId::Kr => {
            DisclosureFeed::NoSnapshot("no acc_inputs.v1 snapshot is admissible".to_owned())
        }
        _ => DisclosureFeed::SecReceipts(Vec::new()),
    };
    sources.set_disclosures(market, instrument, DisclosureSource { feed, polled });
    let subject = Subject {
        market,
        instrument: instrument.to_owned(),
        session: None,
        anchors: SubjectAnchors {
            entry_date: Some(entered),
            ..SubjectAnchors::default()
        },
        params: BTreeMap::new(),
        setup: None,
        score: None,
    };
    let supply = FeatureLayer::new(sources)
        .supply(
            &["adverse_disclosure", "disclosure_freeze"],
            std::slice::from_ref(&subject),
            AsOf::at(at),
        )
        .expect("the disclosure columns");
    let disclosure = supply
        .explanation(0)
        .and_then(|explanation| explanation.disclosure.clone());
    (
        disclosure
            .as_ref()
            .and_then(|disclosure| disclosure.exit.clone()),
        disclosure.and_then(|disclosure| disclosure.freeze),
    )
}

/// The KR regular sessions of the day before [`SESSION`] and of it (09:00–15:30 KST).
fn kr_sessions() -> Vec<(i64, i64)> {
    ["2026-09-21", SESSION]
        .iter()
        .map(|day| (kst(day, 9, 0), kst(day, 15, 30)))
        .collect()
}

/// The US regular sessions of the day before [`SESSION`] and of it (09:30–16:00 New York, EDT:
/// 22:30 KST to 05:00 KST the next day).
fn us_sessions() -> Vec<(i64, i64)> {
    ["2026-09-21", SESSION]
        .iter()
        .map(|day| (kst(day, 22, 30), kst(day, 22, 30) + 390 * MINUTE))
        .collect()
}

/// The exit fires on a polled exit filing dated on or after the entry date, from its admission,
/// with no snapshot read — the layer's `adverse_disclosure`, the exit the runner takes; a filing
/// dated before the entry is known at entry and never fires; the US exits on a 4.02 under the SEC
/// source.
#[test]
fn a_polled_exit_filing_fires_the_exit_the_same_session() {
    use stock_host::composition::disclosure::{POLL_SOURCE, SEC_SOURCE};
    let entered = date(SESSION);
    let at = kst(SESSION, 11, 0);
    assert_eq!(
        layer_verdicts(MarketId::Kr, CLEAN, Vec::new(), entered, kr_sessions(), at).0,
        None,
        "no filing, no snapshot: never fires"
    );
    let halt = polled("20260922000333", "주권매매거래정지", SESSION, at);
    let (source, hit) = layer_verdicts(MarketId::Kr, CLEAN, vec![halt], entered, kr_sessions(), at)
        .0
        .expect("the halt exits");
    assert_eq!(source, POLL_SOURCE);
    assert_eq!(hit.filing, "20260922000333");
    // Dated before the entry date: known at entry, not news.
    let old = polled("20260921000444", "주권매매거래정지", "2026-09-21", at);
    assert_eq!(
        layer_verdicts(MarketId::Kr, CLEAN, vec![old], entered, kr_sessions(), at).0,
        None
    );
    // The US: the same exit on a 4.02 (non-reliance = audit rejection), the SEC source named, in
    // New York's session of the same date (15:00 EDT).
    let us_at = kst("2026-09-23", 4, 0);
    let non_reliance = polled("0000320193-26-000303", "8-K:4.02", SESSION, us_at);
    let (source, hit) = layer_verdicts(
        MarketId::Us,
        "AAPL",
        vec![non_reliance],
        entered,
        us_sessions(),
        us_at,
    )
    .0
    .expect("a 4.02 exits a US lot");
    assert_eq!(source, SEC_SOURCE);
    assert_eq!(hit.classification.category, "audit_rejection");
}

/// `STRATEGY.md` §4-1 약화 · §7-1c (51f87cd4, 2026-10-06; review C1): a
/// polled 유증 filing since the entry freezes the lot's new legs
/// (`ExitMemo::freeze_trigger` → the runner's add block and
/// `InstrumentGates::warn_freeze`; the layer's `disclosure_freeze` agrees) and never fires the
/// exit (the layer's `adverse_disclosure`); a block filing exits and does not freeze.
#[test]
fn a_polled_warn_filing_freezes_the_lot_and_never_exits() {
    use stock_host::composition::disclosure::{ExitMemo, POLL_SOURCE};
    let calendar = calendar();
    let entered = Some(date(SESSION));
    let mut memo = ExitMemo::default();
    let at = kst(SESSION, 11, 0);
    let warn = [polled(
        "20260922000555",
        "주요사항보고서(유상증자결정)",
        SESSION,
        at,
    )];
    let (source, hit, others) = memo
        .freeze_trigger(
            "lot-1",
            None,
            &warn,
            calendar.as_ref(),
            MarketId::Kr,
            CLEAN,
            entered,
            at,
        )
        .expect("the 유증 freezes");
    assert_eq!(source, POLL_SOURCE);
    assert!(others.is_empty(), "one filing freezes: {others:?}");
    assert_eq!(hit.classification.category, "rights_issue");
    let (exit, freeze) = layer_verdicts(
        MarketId::Kr,
        CLEAN,
        warn.to_vec(),
        date(SESSION),
        kr_sessions(),
        at,
    );
    assert_eq!(exit, None, "a warn filing never sells the lot");
    assert_eq!(
        freeze.map(|(source, hit)| (source, hit.filing)),
        Some((POLL_SOURCE.to_owned(), "20260922000555".to_owned())),
        "the layer freezes on it as the memo does"
    );
    let halt = [polled("20260922000333", "주권매매거래정지", SESSION, at)];
    assert_eq!(
        memo.freeze_trigger(
            "lot-2",
            None,
            &halt,
            calendar.as_ref(),
            MarketId::Kr,
            CLEAN,
            entered,
            at
        ),
        None,
        "a block filing exits, it does not freeze"
    );
}

// ── the scan setup facts (`plan/impl/IMP-50-DATA.md` §19 A) ─────────────────

/// Lists `tickers` in the US symbol master (Venue `NYS`, provider `kis`) from
/// `listed_ns`; ticker → master id.
fn list_us(
    canonical: &std::path::Path,
    tickers: &[&str],
    listed_ns: i64,
) -> BTreeMap<String, String> {
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};
    let mut master = SymbolMaster::new();
    let mut events = Vec::new();
    let mut ids = BTreeMap::new();
    for ticker in tickers {
        let id = master
            .mint(MarketId::Us, "us-fixture", "us-fixture-rev")
            .expect("mint");
        let event = ListingEvent::new(NewListingEvent {
            event_id: format!("us-fixture-{}", id.as_str()),
            revision: 0,
            kind: EventKind::Listed,
            instrument: id.clone(),
            provider_id: "kis".into(),
            alias: Alias::Venue {
                venue: Venue::Nys,
                provider_symbol: (*ticker).to_string(),
            },
            valid_from_ns: listed_ns,
            valid_to_ns: None,
            source_id: "symbol-master-fixture".into(),
            source_revision: "us-1".into(),
            occurred_at_ns: listed_ns,
            available_at_ns: listed_ns,
            ingested_at_ns: listed_ns,
            supersedes: None,
        })
        .expect("listing");
        master.append(event.clone()).expect("appended");
        events.push(event);
        ids.insert((*ticker).to_string(), id.as_str().to_string());
    }
    arrow_io::commit(&CommitLedger {
        root: canonical,
        market: MarketId::Us,
        period: "2026",
        events: &events,
        writer_id: "us-fixture",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the US symbol master");
    ids
}

/// A setup hit on entry 100 / invalidation 90 / ATR 4 closing at `close`
/// (READY as the producer judges it).
fn setup_hit(
    setup: &'static str,
    timing: stock_data::screen::setups::Timing,
    close: f64,
    fired: bool,
) -> stock_data::screen::setups::SetupHit {
    use stock_data::screen::setups::{self, Archetype, Bucket, SetupHit};
    let (entry, invalidation, atr) = (100.0, 90.0, 4.0);
    let ready = fired || setups::within_reach(setup, timing, entry, invalidation, close, atr);
    SetupHit {
        setup,
        archetype: Archetype::Breakout,
        playbook: "S04",
        timing,
        entry,
        invalidation,
        hard_stop: invalidation - setups::H_ATR * atr,
        atr,
        close,
        fired,
        bucket: if ready { Bucket::Ready } else { Bucket::Watch },
    }
}

/// Publishes one `setup-facts` run of `market` judging `as_of` at `run_ns`
/// through the producer itself (`stock_analysis::setup_facts`): `members`
/// `(code, turnover)` (the proxy and the official 20-session mean alike),
/// `hits` `(code, hit)`, `unjudged` codes over the floor.
fn publish_setups(
    lake: &Lake,
    market: MarketId,
    as_of: NaiveDate,
    run_ns: i64,
    members: &[(&str, f64)],
    hits: Vec<(&str, stock_data::screen::setups::SetupHit)>,
    unjudged: &[&str],
) {
    use stock_analysis::scan_setups::{Member, Row, ScanRun, TurnoverReading, Unjudged};
    let official = |mean: f64| {
        Some(TurnoverReading {
            mean: Some(mean),
            known: 20,
            not_official: 0,
            no_bar: 0,
        })
    };
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    let day = i32::try_from((as_of - epoch).num_days()).expect("Date32");
    let run = ScanRun {
        market: market.code().to_string(),
        sessions: vec![(0, day)],
        members: members
            .iter()
            .map(|(code, turnover20)| Member {
                as_of: day,
                offset: 0,
                instrument: (*code).to_string(),
                turnover20: *turnover20,
                official: official(*turnover20),
                close_raw: 99.0,
                fwd: None,
                baseline: false,
            })
            .collect(),
        rows: hits
            .into_iter()
            .map(|(code, hit)| Row {
                as_of: day,
                offset: 0,
                instrument: code.to_string(),
                turnover20: 9e10,
                track: stock_data::screen::setups::track(&hit, &[]),
                hit,
                surge_low: None,
                net: None,
                fwd: None,
            })
            .collect(),
        unjudged: unjudged
            .iter()
            .map(|code| Unjudged {
                as_of: day,
                instrument: (*code).to_string(),
                turnover20: Some(9e10),
                official: official(9e10),
                reason: "short_history",
            })
            .collect(),
        ..ScanRun::default()
    };
    let resolve = stock_analysis::adjust_check::master_lookup(&lake.canonical, market, "kis")
        .expect("the master");
    let floor = if market == MarketId::Kr { 5e9 } else { 1e7 };
    let (rows, report) =
        stock_analysis::setup_facts::facts_rows(&run, floor, &resolve, run_ns, run_ns)
            .expect("rows");
    assert!(report.unresolved.is_empty(), "{:?}", report.unresolved);
    stock_analysis::setup_facts::publish(
        &lake.features,
        market,
        rows,
        &["fixture".to_string()],
        false,
    )
    .expect("published");
}

/// The §19 facts as the candidate tags read them: a judged instrument with its
/// fired setups (each recorded; shaped only when READY, near its line and not
/// observe-only) or with none; unknown — never "no setup" — for a `MISSING`
/// judgement, an instrument under the floor, a stale `as_of`, before
/// admission and an unresolved key. KR alphanumeric codes and the US master
/// spelling `BRK.B` are the keys; a later run on the same session replaces
/// the earlier one whole.
#[test]
fn the_scan_setup_facts_are_read_whole_for_the_session_or_unknown() {
    use stock_data::screen::setups::Timing;
    use stock_strategy::candidate_tags::{SetupFired, SetupReading, setup_tags};

    let lake = Lake::new();
    let listed = kst("2025-01-02", 9, 0);
    kr_status::list_tickers(
        &lake.canonical,
        &["0220W0", "005930", "000660", "000990", "000770"],
        listed,
    );
    list_us(&lake.canonical, &["BRK.B"], listed);
    let as_of = date("2026-10-05");
    let run = kst("2026-10-05", 21, 30);
    publish_setups(
        &lake,
        MarketId::Kr,
        as_of,
        run,
        &[
            ("0220W0", 9e9),
            ("005930", 9e9),
            ("000660", 9e9),
            ("000770", 1e9), // under the floor: no row
        ],
        vec![
            // Near its line and READY: candidate-shaped.
            (
                "0220W0",
                setup_hit("A1_52W_HIGH", Timing::LineCross, 99.0, false),
            ),
            // Fired far under its line: READY by `fired`, not near it.
            ("000660", setup_hit("A3_VCP", Timing::LineCross, 95.0, true)),
            // READY and near: shaped since rule `.3` took C5 out of observe-only (STR-31 §0).
            (
                "000660",
                setup_hit("C5_H2_PULLBACK", Timing::SignalBar, 99.0, true),
            ),
        ],
        &["000990"],
    );
    let us_run = kst("2026-10-06", 6, 30);
    publish_setups(
        &lake,
        MarketId::Us,
        as_of,
        us_run,
        &[("BRK.B", 5e8)],
        vec![(
            "BRK.B",
            setup_hit("A1_52W_HIGH", Timing::LineCross, 99.0, false),
        )],
        &[],
    );
    let mut inputs = lake.inputs(kst("2026-10-06", 8, 0));
    let at = run + FEATURE_ADMISSION_DELAY_NS;
    let read = |inputs: &LakeInputs, market: MarketId, ticker: &str, at: i64, session: &str| {
        inputs.scan_setups(market, ticker, at, date(session))
    };
    let a1 = SetupFired {
        setup: "A1_52W_HIGH",
        timing: Timing::LineCross,
        ready: true,
        proximity_ok: true,
        observe_only: false,
    };

    // KR alphanumeric code, candidate-shaped.
    let shaped = read(&inputs, MarketId::Kr, "0220W0", at, "2026-10-05");
    assert_eq!(
        shaped,
        SetupReading::Scanned {
            as_of,
            fired: vec![a1],
        }
    );
    assert!(
        setup_tags(&shaped)
            .present
            .contains(&"SETUP_A1_52W_HIGH_T2_SHAPED".to_string())
    );
    // Judged, nothing fired: recorded as scanned, every setup tag absent.
    let quiet = read(&inputs, MarketId::Kr, "005930", at, "2026-10-05");
    assert_eq!(
        quiet,
        SetupReading::Scanned {
            as_of,
            fired: Vec::new(),
        }
    );
    let tags = setup_tags(&quiet);
    assert_eq!(tags.present, vec!["SCAN_SETUP_SCANNED".to_string()]);
    assert!(tags.undecided.is_empty());
    // Fired but far from the line: recorded, not shaped. C5, READY and near its line, is shaped:
    // rule `.3` (`scan-setups.2026-10-11.3`) took it out of observe-only (STR-31 §0).
    let SetupReading::Scanned { fired, .. } =
        read(&inputs, MarketId::Kr, "000660", at, "2026-10-05")
    else {
        panic!("000660 was judged");
    };
    assert_eq!(fired.len(), 2, "{fired:?}");
    let vcp = fired.iter().find(|f| f.setup == "A3_VCP").expect("A3_VCP");
    assert!(vcp.ready && !vcp.proximity_ok && !vcp.observe_only);
    assert!(!vcp.candidate_shaped(), "{vcp:?}");
    let c5 = fired
        .iter()
        .find(|f| f.setup == "C5_H2_PULLBACK")
        .expect("C5");
    assert!(c5.ready && c5.proximity_ok && !c5.observe_only);
    assert!(c5.candidate_shaped(), "{c5:?}");
    let tags = setup_tags(&SetupReading::Scanned { as_of, fired });
    assert!(tags.present.contains(&"SETUP_A3_VCP_T2".to_string()));
    assert!(
        tags.present
            .contains(&"SETUP_C5_H2_PULLBACK_T5".to_string())
    );
    let shaped: Vec<&str> = tags
        .present
        .iter()
        .map(String::as_str)
        .filter(|t| t.ends_with("_SHAPED"))
        .collect();
    assert_eq!(shaped, ["SETUP_C5_H2_PULLBACK_T5_SHAPED"], "{tags:?}");

    let unknown = |reading: SetupReading, says: &str| match reading {
        SetupReading::Unknown(why) => assert!(why.contains(says), "{why}"),
        other => panic!("unknown expected ({says}): {other:?}"),
    };
    // MISSING judgement, under the floor, stale, before admission, unresolved.
    unknown(
        read(&inputs, MarketId::Kr, "000990", at, "2026-10-05"),
        "MISSING",
    );
    unknown(
        read(&inputs, MarketId::Kr, "000770", at, "2026-10-05"),
        "판정 없음",
    );
    unknown(
        read(&inputs, MarketId::Kr, "0220W0", at, "2026-10-06"),
        "오래된",
    );
    unknown(
        read(&inputs, MarketId::Kr, "0220W0", at - 1, "2026-10-05"),
        "판정 없음",
    );
    unknown(
        read(&inputs, MarketId::Kr, "0220w0", at, "2026-10-05"),
        "미해결",
    );
    // The US class share by the master spelling; the KIS spelling is not a key.
    let us_at = us_run + FEATURE_ADMISSION_DELAY_NS;
    assert_eq!(
        read(&inputs, MarketId::Us, "BRK.B", us_at, "2026-10-05"),
        SetupReading::Scanned {
            as_of,
            fired: vec![a1],
        }
    );
    unknown(
        read(&inputs, MarketId::Us, "BRK/B", us_at, "2026-10-05"),
        "미해결",
    );
    let none = LakeInputs::from_lake(Some(lake.canonical.clone()), None);
    unknown(
        read(&none, MarketId::Kr, "0220W0", at, "2026-10-05"),
        "features lake",
    );

    // A second run on the same session, where nothing fires any more: from its
    // admission on it is the answer, whole; before it the first run still is.
    let rerun = run + 3_600 * NS;
    publish_setups(
        &lake,
        MarketId::Kr,
        as_of,
        rerun,
        &[("0220W0", 9e9)],
        Vec::new(),
        &[],
    );
    inputs
        .refresh(&[MarketId::Kr, MarketId::Us], kst("2026-10-06", 8, 5))
        .expect("read again");
    assert_eq!(
        read(
            &inputs,
            MarketId::Kr,
            "0220W0",
            rerun + FEATURE_ADMISSION_DELAY_NS,
            "2026-10-05"
        ),
        SetupReading::Scanned {
            as_of,
            fired: Vec::new(),
        }
    );
    assert_eq!(
        read(&inputs, MarketId::Kr, "0220W0", at, "2026-10-05"),
        SetupReading::Scanned {
            as_of,
            fired: vec![a1],
        }
    );
}

// ── the selection-quality axis (`STRATEGY.md` §3-2a, PLAN STR-30) ───────────

/// One instrument's `scrin_select` rows as the producer writes them
/// (`stock_analysis::screen_inputs::select_rows`): `None` = a `MISSING` row.
struct Select<'a> {
    code: &'a str,
    session: i64,
    rule_a: Option<i64>,
    rule_b: Option<i64>,
}

/// Publishes one `screen-inputs` select run: rows at the producer's cutoff
/// `cutoff_ns`, admitted from `run_ns`.
fn publish_select(lake: &Lake, cutoff_ns: i64, run_ns: i64, rows: &[Select<'_>]) {
    let resolve = stock_analysis::adjust_check::master_lookup(&lake.canonical, MarketId::Kr, "kis")
        .expect("the master");
    let mut out = Vec::new();
    for row in rows {
        let id = resolve(row.code, cutoff_ns).expect("listed");
        let fid = |name: &str| format!("scrin_select__{name}");
        out.push(OwnedFeature::qty(
            &id,
            cutoff_ns,
            fid("session"),
            row.session,
            run_ns,
            "HEALTHY",
        ));
        for (name, value) in [
            ("rule_a_trend_cash", row.rule_a),
            ("rule_b_high_value", row.rule_b),
        ] {
            out.push(match value {
                Some(v) => OwnedFeature::qty(&id, cutoff_ns, fid(name), v, run_ns, "HEALTHY"),
                None => OwnedFeature::missing(&id, cutoff_ns, fid(name), "QTY", run_ns),
            });
        }
        out.push(OwnedFeature::stat(
            &id,
            cutoff_ns,
            fid("near_high"),
            0.97,
            run_ns,
            "HEALTHY",
        ));
    }
    commit_features(
        &lake.features,
        out,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_select",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("select rows");
}

/// The §3-2a rules as the candidate tags read them: a judged instrument with
/// each rule decided (1 → the tag, 0 → absent) or `MISSING` (the tag
/// undecided); unknown — never "no rule" — with no row, a stale session,
/// before admission, a run missing a rule row, a US instrument; a later run on
/// the same session replaces the earlier one whole.
#[test]
fn the_selection_quality_is_read_whole_for_the_session_or_unknown() {
    use stock_strategy::candidate_tags::{
        D3Filter, SELECT_QUALITY_HIGH_VALUE, SELECT_QUALITY_JUDGED, SELECT_QUALITY_TREND_CASH,
        SelectReading, select_tags,
    };

    let lake = Lake::new();
    let listed = kst("2025-01-02", 9, 0);
    kr_status::list_tickers(
        &lake.canonical,
        &["005930", "000660", "000990", "000770", "000880"],
        listed,
    );
    let session = date("2026-10-06");
    let cutoff = kst("2026-10-07", 6, 0);
    let run = kst("2026-10-07", 6, 40);
    publish_select(
        &lake,
        cutoff,
        run,
        &[
            // Rule ⓐ in the top 10 %, ⓑ not.
            Select {
                code: "005930",
                session: 20_261_006,
                rule_a: Some(1),
                rule_b: Some(0),
            },
            // ⓐ without its financial input, ⓑ decided.
            Select {
                code: "000660",
                session: 20_261_006,
                rule_a: None,
                rule_b: Some(1),
            },
            // Outside the population: both MISSING.
            Select {
                code: "000990",
                session: 20_261_006,
                rule_a: None,
                rule_b: None,
            },
        ],
    );
    // A run with its session row and nothing else (a defect, not "no rule").
    commit_features(
        &lake.features,
        vec![OwnedFeature::qty(
            &stock_analysis::adjust_check::master_lookup(&lake.canonical, MarketId::Kr, "kis")
                .expect("master")("000880", cutoff)
            .expect("listed"),
            cutoff,
            "scrin_select__session".into(),
            20_261_006,
            run,
            "HEALTHY",
        )],
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_select",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("partial run");
    let mut inputs = lake.inputs(kst("2026-10-07", 8, 0));
    let at = run + FEATURE_ADMISSION_DELAY_NS;
    let read = |inputs: &LakeInputs, market: MarketId, ticker: &str, at: i64, day: &str| {
        inputs.select_quality(market, ticker, at, date(day))
    };

    let a = read(&inputs, MarketId::Kr, "005930", at, "2026-10-06");
    assert_eq!(
        a,
        SelectReading::Judged {
            session,
            rule_a: Some(true),
            rule_b: Some(false),
            d3f: D3Filter::default(),
        }
    );
    let tags = select_tags(&a);
    assert_eq!(
        tags.present,
        vec![SELECT_QUALITY_JUDGED, SELECT_QUALITY_TREND_CASH]
    );
    assert!(tags.undecided.is_empty());

    let missing_a = read(&inputs, MarketId::Kr, "000660", at, "2026-10-06");
    assert_eq!(
        missing_a,
        SelectReading::Judged {
            session,
            rule_a: None,
            rule_b: Some(true),
            d3f: D3Filter::default(),
        }
    );
    let tags = select_tags(&missing_a);
    assert_eq!(tags.undecided, vec![SELECT_QUALITY_TREND_CASH]);
    assert!(
        tags.present
            .contains(&SELECT_QUALITY_HIGH_VALUE.to_string())
    );
    assert!(
        !tags
            .present
            .contains(&SELECT_QUALITY_TREND_CASH.to_string())
    );

    let outside = read(&inputs, MarketId::Kr, "000990", at, "2026-10-06");
    assert_eq!(
        outside,
        SelectReading::Judged {
            session,
            rule_a: None,
            rule_b: None,
            d3f: D3Filter::default(),
        }
    );
    assert_eq!(select_tags(&outside).present, vec![SELECT_QUALITY_JUDGED]);

    let unknown = |reading: SelectReading, says: &str| match reading {
        SelectReading::Unknown(why) => {
            assert!(why.contains(says), "{why}");
            assert!(select_tags(&SelectReading::Unknown(why)).present.is_empty());
        }
        other => panic!("unknown expected ({says}): {other:?}"),
    };
    unknown(
        read(&inputs, MarketId::Kr, "000770", at, "2026-10-06"),
        "판정 없음",
    );
    unknown(
        read(&inputs, MarketId::Kr, "005930", at, "2026-10-07"),
        "오래된",
    );
    unknown(
        read(&inputs, MarketId::Kr, "005930", at - 1, "2026-10-06"),
        "판정 없음",
    );
    unknown(
        read(&inputs, MarketId::Kr, "000880", at, "2026-10-06"),
        "행 없음",
    );
    unknown(
        read(&inputs, MarketId::Us, "AAPL", at, "2026-10-06"),
        "국장만",
    );
    unknown(
        read(&inputs, MarketId::Kr, "009999", at, "2026-10-06"),
        "미해결",
    );

    // A second run on the same session: from its admission on it is the
    // answer, whole; before it the first run still is.
    let rerun = run + 3_600 * NS;
    publish_select(
        &lake,
        cutoff + 3_600 * NS,
        rerun,
        &[Select {
            code: "005930",
            session: 20_261_006,
            rule_a: Some(0),
            rule_b: None,
        }],
    );
    inputs
        .refresh(&[MarketId::Kr], kst("2026-10-07", 8, 5))
        .expect("read again");
    assert_eq!(
        read(
            &inputs,
            MarketId::Kr,
            "005930",
            rerun + FEATURE_ADMISSION_DELAY_NS,
            "2026-10-06"
        ),
        SelectReading::Judged {
            session,
            rule_a: Some(false),
            rule_b: None,
            d3f: D3Filter::default(),
        }
    );
    assert_eq!(read(&inputs, MarketId::Kr, "005930", at, "2026-10-06"), a);
}

/// The D3 filter rows of one `screen-inputs` select run (SB-16): `session` and the two rules, then
/// `d3f_hit` · `dd756` · `op_profit_pos` — each `None` = a `MISSING` row, `skip` = no row at all.
struct SelectD3<'a> {
    code: &'a str,
    session: i64,
    hit: Option<i64>,
    dd756: Option<f64>,
    op_pos: Option<i64>,
    skip: bool,
}

fn publish_select_d3(lake: &Lake, cutoff_ns: i64, run_ns: i64, rows: &[SelectD3<'_>]) {
    let resolve = stock_analysis::adjust_check::master_lookup(&lake.canonical, MarketId::Kr, "kis")
        .expect("the master");
    let mut out = Vec::new();
    for row in rows {
        let id = resolve(row.code, cutoff_ns).expect("listed");
        let fid = |name: &str| format!("scrin_select__{name}");
        out.push(OwnedFeature::qty(
            &id,
            cutoff_ns,
            fid("session"),
            row.session,
            run_ns,
            "HEALTHY",
        ));
        for name in ["rule_a_trend_cash", "rule_b_high_value"] {
            out.push(OwnedFeature::qty(
                &id,
                cutoff_ns,
                fid(name),
                0,
                run_ns,
                "HEALTHY",
            ));
        }
        if row.skip {
            continue;
        }
        for (name, value) in [("d3f_hit", row.hit), ("op_profit_pos", row.op_pos)] {
            out.push(match value {
                Some(v) => OwnedFeature::qty(&id, cutoff_ns, fid(name), v, run_ns, "HEALTHY"),
                None => OwnedFeature::missing(&id, cutoff_ns, fid(name), "QTY", run_ns),
            });
        }
        out.push(match row.dd756 {
            Some(v) => OwnedFeature::stat(&id, cutoff_ns, fid("dd756"), v, run_ns, "HEALTHY"),
            None => OwnedFeature::missing(&id, cutoff_ns, fid("dd756"), "STAT", run_ns),
        });
    }
    commit_features(
        &lake.features,
        out,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_select",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("d3 run");
}

/// SB-16: the D3 filter is read from the same run as the selection rules — a hit on either leg, a
/// clear filter, a `MISSING` leg, and a run without the fields (an undecided filter, the rules still
/// judged — never an error); its tags follow (observation only).
#[test]
fn the_d3_filter_is_read_with_the_selection_run() {
    use stock_strategy::candidate_tags::{
        D3_FILTER_DD756_DEEP, D3_FILTER_HIT, D3_FILTER_JUDGED, D3_FILTER_OPERATING_LOSS, D3Filter,
        SelectReading, d3_filter_tags,
    };

    let lake = Lake::new();
    kr_status::list_tickers(
        &lake.canonical,
        &["005930", "000660", "000990", "000770"],
        kst("2025-01-02", 9, 0),
    );
    let session = date("2026-10-13");
    let cutoff = kst("2026-10-14", 6, 0);
    let run = kst("2026-10-14", 6, 40);
    publish_select_d3(
        &lake,
        cutoff,
        run,
        &[
            SelectD3 {
                code: "005930",
                session: 20_261_013,
                hit: Some(1),
                dd756: Some(-0.61),
                op_pos: Some(1),
                skip: false,
            },
            SelectD3 {
                code: "000660",
                session: 20_261_013,
                hit: Some(0),
                dd756: Some(-0.20),
                op_pos: Some(1),
                skip: false,
            },
            SelectD3 {
                code: "000990",
                session: 20_261_013,
                hit: None,
                dd756: Some(-0.20),
                op_pos: None,
                skip: false,
            },
            SelectD3 {
                code: "000770",
                session: 20_261_013,
                hit: None,
                dd756: None,
                op_pos: None,
                skip: true,
            },
        ],
    );
    let inputs = lake.inputs(kst("2026-10-14", 8, 0));
    let at = run + FEATURE_ADMISSION_DELAY_NS;
    let d3 = |ticker: &str| match inputs.select_quality(MarketId::Kr, ticker, at, session) {
        SelectReading::Judged {
            d3f,
            rule_a,
            rule_b,
            ..
        } => {
            assert_eq!(
                (rule_a, rule_b),
                (Some(false), Some(false)),
                "{ticker}: rules still judged"
            );
            d3f
        }
        other => panic!("{ticker}: judged expected, {other:?}"),
    };
    assert_eq!(
        d3("005930"),
        D3Filter {
            hit: Some(true),
            dd756_deep: Some(true),
            operating_loss: Some(false)
        }
    );
    assert_eq!(
        d3("000660"),
        D3Filter {
            hit: Some(false),
            dd756_deep: Some(false),
            operating_loss: Some(false)
        }
    );
    assert_eq!(
        d3("000990"),
        D3Filter {
            hit: None,
            dd756_deep: Some(false),
            operating_loss: None
        }
    );
    assert_eq!(d3("000770"), D3Filter::default());

    let tags = d3_filter_tags(&inputs.select_quality(MarketId::Kr, "005930", at, session));
    assert_eq!(
        tags.present,
        vec![D3_FILTER_DD756_DEEP, D3_FILTER_HIT, D3_FILTER_JUDGED]
    );
    let tags = d3_filter_tags(&inputs.select_quality(MarketId::Kr, "000770", at, session));
    assert!(tags.present.is_empty());
    assert_eq!(tags.undecided.len(), 4);
    assert!(
        tags.undecided
            .contains(&D3_FILTER_OPERATING_LOSS.to_string())
    );
}

// ── the story's measured inputs (`plan/impl/FLOW-1018.md` §1-3, `scrin_story`) ─────

/// FLOW-1018 §1-3 (`story_inputs_are_pit`): a `scrin_story` run is read whole from its admission —
/// its session, each value, a `MISSING` value's component cause by name (28 =
/// `ESTIMATE_HISTORY_SHORT`), a field the run has no row of `ROW_ABSENT` — nothing before it is
/// knowable, and an unresolved ticker says so. KR news is counted at the decision from the held
/// `company_news.v1` rows (lead 2026-10-19 (b)): `SOURCE_NOT_ACTIVE` without an analysis lake, the
/// recent window's tones with one — a headline not about the company left out.
#[test]
fn story_inputs_are_pit() {
    let lake = Lake::new();
    kr_status::list_tickers(&lake.canonical, &["005930"], kst("2025-01-02", 9, 0));
    let cutoff = kst("2026-10-07", 6, 0);
    let run = kst("2026-10-07", 6, 40);
    let id = stock_analysis::adjust_check::master_lookup(&lake.canonical, MarketId::Kr, "kis")
        .expect("the master")("005930", cutoff)
    .expect("listed");
    let fid = |name: &str| format!("scrin_story__{name}");
    let rows = vec![
        OwnedFeature::qty(&id, cutoff, fid("session"), 20_261_006, run, "HEALTHY"),
        OwnedFeature::stat(&id, cutoff, fid("eg_oi_yoy_pct"), 25.0, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("eg_turnaround"), 0, run, "HEALTHY"),
        OwnedFeature::missing(&id, cutoff, fid("es_surprise_pct"), "STAT", run),
        OwnedFeature::qty(&id, cutoff, fid("es_cause"), 28, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("cf_count"), 0, run, "HEALTHY"),
    ];
    commit_features(
        &lake.features,
        rows,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_story",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("story rows");
    let inputs = lake.inputs(kst("2026-10-07", 8, 0));
    let at = run + FEATURE_ADMISSION_DELAY_NS;

    let read = inputs.story_run(MarketId::Kr, "005930", at).expect("a run");
    assert_eq!(read.session, date("2026-10-06"));
    assert_eq!(read.columns["eg_oi_yoy_pct"], Ok(25.0));
    assert_eq!(read.columns["eg_turnaround"], Ok(0.0));
    assert_eq!(
        read.columns["es_surprise_pct"],
        Err("ESTIMATE_HISTORY_SHORT".to_owned())
    );
    assert_eq!(read.columns["cf_count"], Ok(0.0));
    assert_eq!(
        read.columns["ns_good_3d"],
        Err("SOURCE_NOT_ACTIVE".to_owned()),
        "no analysis lake named"
    );
    assert!(
        !read.columns.contains_key("es_cause") && !read.columns.contains_key("session"),
        "the cause and anchor rows are no columns"
    );

    let early = inputs.story_run(MarketId::Kr, "005930", at - 1);
    assert_eq!(early.map_err(|(code, _)| code), Err("STORY_NOT_KNOWABLE"));
    let unknown = inputs.story_run(MarketId::Kr, "999999", at);
    assert_eq!(unknown.map_err(|(code, _)| code), Err("SYMBOL_UNRESOLVED"));

    // The held KR news of the analysis lake named: reads at 07:30 KST each day,
    // the decision (06:40 on the 7th) reads through the 6th's — the recent window the 3rd..5th.
    use stock_analysis::company_news::{OK, naver_item, naver_read_row};
    let analysis = lake.features.parent().expect("the lake").join("analysis");
    let mut news = Vec::new();
    for d in [
        "2026-10-03",
        "2026-10-04",
        "2026-10-05",
        "2026-10-06",
        "2026-10-07",
    ] {
        let at = kst(d, 7, 30);
        news.push(naver_read_row(
            "005930",
            Some(id.as_str()),
            Some("삼성전자"),
            date(d),
            Some(1),
            OK,
            at,
            at,
        ));
    }
    let item = |key: &str, d: &str, title: &str| {
        naver_item(
            "005930",
            &id,
            "삼성전자",
            "Sat, 03 Oct 2026 06:00:00 +0900",
            kst(d, 6, 0),
            title,
            "",
            &format!("https://n.example/{key}"),
            kst(d, 6, 1),
            kst(d, 6, 1),
        )
    };
    news.push(item("a", "2026-10-05", "삼성전자 수주"));
    news.push(item("b", "2026-10-04", "삼성전자 급락"));
    news.push(item("c", "2026-10-03", "스페인 축구 소식"));
    stock_analysis::company_news::commit(&analysis, news).expect("news");
    let mut inputs =
        LakeInputs::from_lake(Some(lake.canonical.clone()), Some(lake.features.clone()))
            .with_analysis_lake(Some(analysis.clone()));
    inputs
        .refresh(&[MarketId::Kr, MarketId::Us], kst("2026-10-07", 8, 0))
        .expect("read");
    let read = inputs.story_run(MarketId::Kr, "005930", at).expect("a run");
    assert_eq!(read.columns["ns_good_3d"], Ok(1.0));
    assert_eq!(read.columns["ns_bad_3d"], Ok(1.0));
    assert_eq!(
        read.columns["ns_neutral_3d"],
        Ok(0.0),
        "the passing headline left out"
    );
    assert_eq!(read.columns["ns_as_of"], Ok(20_261_006.0));
    assert_eq!(
        read.columns["ns_tone_rule"],
        Ok(stock_analysis::news_tone::RULE_CODE as f64)
    );
}

/// FLOW-1018 §1-3 news (10-18 저녁): the story weighs the news tone of the rule the producer
/// counts by — the strategy crate cannot read the producer's constant, so it is pinned here.
#[test]
fn the_story_weighs_the_producers_news_tone_rule() {
    assert_eq!(
        stock_strategy::playbook::story::NEWS_TONE_RULE_CODE,
        stock_analysis::news_tone::RULE_CODE
    );
}

// ── the junk filter's verdicts (`plan/impl/FLOW-1018.md` §1-1, `scrin_junk`) ─────────────

/// FLOW-1018 §1-1 (`junk_inputs_are_pit_by_available_date` on the runner's side): a `scrin_junk`
/// run is read whole from its admission — its session, its rule version, each rule's verdict,
/// cause by name (`stock_analysis::junk::JUNK_CAUSES`) and as-of; a `MISSING` verdict is not
/// judged with its cause, a rule the run has no row of `ROW_ABSENT`, a cause row absent
/// `CAUSE_NOT_IN_RUN`, a verdict not 1/0 `VALUE_NOT_A_FLAG` — nothing before the admission is
/// knowable; and the filter judges the run — J8 holding on a penny price is recorded on the
/// admission, never an exclusion (G2 strategy audit L7).
#[test]
fn junk_runs_are_read_whole_and_pit() {
    use stock_analysis::junk::JUNK_RULE_CODE;
    use stock_host::composition::junk_filter;

    let lake = Lake::new();
    kr_status::list_tickers(&lake.canonical, &["005930"], kst("2025-01-02", 9, 0));
    let cutoff = kst("2026-10-07", 6, 0);
    let run = kst("2026-10-07", 6, 40);
    let id = stock_analysis::adjust_check::master_lookup(&lake.canonical, MarketId::Kr, "kis")
        .expect("the master")("005930", cutoff)
    .expect("listed");
    let fid = |name: &str| format!("scrin_junk__{name}");
    let rows = vec![
        OwnedFeature::qty(&id, cutoff, fid("session"), 20_261_006, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("rule"), JUNK_RULE_CODE, run, "HEALTHY"),
        // J1 passes: a profitable year (20), read on the 08-14 statement.
        OwnedFeature::qty(&id, cutoff, fid("j1"), 0, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("j1_cause"), 20, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("j1_as_of"), 20_260_814, run, "HEALTHY"),
        // J2 states 2: no verdict.
        OwnedFeature::qty(&id, cutoff, fid("j2"), 2, run, "HEALTHY"),
        // J3 not judged: the filing feed starts inside the window (44).
        OwnedFeature::missing(&id, cutoff, fid("j3"), "QTY", run),
        OwnedFeature::qty(&id, cutoff, fid("j3_cause"), 44, run, "HEALTHY"),
        // J4 passes without its cause row.
        OwnedFeature::qty(&id, cutoff, fid("j4"), 0, run, "HEALTHY"),
        // J8 holds: a penny (11).
        OwnedFeature::qty(&id, cutoff, fid("j8"), 1, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("j8_cause"), 11, run, "HEALTHY"),
        OwnedFeature::qty(&id, cutoff, fid("j8_as_of"), 20_261_006, run, "HEALTHY"),
    ];
    commit_features(
        &lake.features,
        rows,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_junk",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("junk rows");
    let inputs = lake.inputs(kst("2026-10-07", 8, 0));
    let at = run + FEATURE_ADMISSION_DELAY_NS;

    let read = inputs.junk_run(MarketId::Kr, "005930", at).expect("a run");
    assert_eq!(read.session, date("2026-10-06"));
    assert_eq!(read.rule, Some(JUNK_RULE_CODE));
    let rule = |n: usize| {
        let rule = &read.rules[n - 1];
        (rule.hit, rule.cause.as_str(), rule.as_of)
    };
    assert_eq!(
        rule(1),
        (Some(false), "PROFITABLE_YEAR", Some(date("2026-08-14")))
    );
    assert_eq!(rule(2), (None, "VALUE_NOT_A_FLAG", None));
    assert_eq!(rule(3), (None, "WINDOW_SHORT", None));
    assert_eq!(rule(4), (Some(false), "CAUSE_NOT_IN_RUN", None));
    assert_eq!(rule(5), (None, "ROW_ABSENT", None));
    assert_eq!(rule(8), (Some(true), "PENNY", Some(date("2026-10-06"))));

    // The detection on 10-07's close reads the run of the session before.
    let calendar = calendar();
    let verdict = junk_filter::judge_at(
        &inputs,
        MarketId::Kr,
        "005930",
        (date("2026-10-07"), calendar.as_ref()),
        at,
    );
    // G2 strategy audit L7: a penny is recorded on the admission, never left out — the rules not
    // judged named beside it.
    assert_eq!(
        verdict.exclusion(),
        None,
        "a penny is no exclusion: {verdict:?}"
    );
    assert_eq!(
        verdict.notes(),
        [
            "JUNK_J2_UNJUDGED{cause=VALUE_NOT_A_FLAG}",
            "JUNK_J3_UNJUDGED{cause=WINDOW_SHORT}",
            "JUNK_J5_UNJUDGED{cause=ROW_ABSENT}",
            "JUNK_J6_UNJUDGED{cause=ROW_ABSENT}",
            "JUNK_J7_UNJUDGED{cause=ROW_ABSENT}",
            "JUNK_PENNY_RECORDED{as_of=2026-10-06}",
        ]
    );

    let early = inputs.junk_run(MarketId::Kr, "005930", at - 1);
    assert_eq!(early.map_err(|(code, _)| code), Err("JUNK_NOT_KNOWABLE"));
    assert_eq!(
        junk_filter::judge_at(
            &inputs,
            MarketId::Kr,
            "005930",
            (date("2026-10-07"), calendar.as_ref()),
            at - 1,
        )
        .notes(),
        ["JUNK_RUN_NOT_READ{why=JUNK_NOT_KNOWABLE}"],
        "not knowable yet: admitted, the filter not judged"
    );
    let unknown = inputs.junk_run(MarketId::Kr, "999999", at);
    assert_eq!(unknown.map_err(|(code, _)| code), Err("SYMBOL_UNRESOLVED"));
}

/// OVERHAUL-1103 O-17: a market's earnings events file under the data root's
/// `state/earnings_events/<M>.json` (the features lake's `<data>/lake/features` two levels up): read
/// at a refresh for its market only, read again when its modified time moves, a rewrite that does
/// not parse keeps what was read (`EARNINGS_EVENTS_UNREADABLE`, said once for its modified time),
/// a file gone is no reading.
#[test]
fn the_earnings_events_file_is_read_again_only_when_it_moves() {
    use std::collections::BTreeMap;
    use std::time::{Duration, SystemTime};
    use stock_strategy::playbook::earnings::{
        EarningsEvent, EarningsFile, EarningsHour, EarningsSource, InstrumentEarnings, SCHEMA,
        file_path,
    };
    let temp = Temp::new();
    let data = temp.0.join("data");
    let (canonical, features) = (data.join("lake/canonical"), data.join("lake/features"));
    fs::create_dir_all(&canonical).expect("canonical");
    fs::create_dir_all(&features).expect("features");
    let state = data.join("state");
    fs::create_dir_all(state.join("earnings_events")).expect("the files' directory");
    let now = kst(SESSION, 7, 30);
    let text = |day: &str| {
        let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").expect("date");
        let mut instruments = BTreeMap::new();
        instruments.insert(
            "005930".to_owned(),
            InstrumentEarnings {
                symbol: "005930".to_owned(),
                read_day: date,
                read_at_ns: now,
                events: vec![EarningsEvent {
                    date,
                    hour: EarningsHour::Bmo,
                    source: EarningsSource::DartIr,
                    estimated: false,
                    reaction_proxy: false,
                    window_from: None,
                    window_to: None,
                    fiscal: None,
                    eps_estimate: None,
                    revenue_estimate: None,
                    detail: None,
                }],
                revisions: vec![],
                reported: vec![],
                reported_at_ns: None,
                reactions: vec![],
                reactions_blank: None,
                change_20d: None,
            },
        );
        serde_json::to_string(&EarningsFile {
            schema: SCHEMA.to_owned(),
            market: "KR".to_owned(),
            produced_at_ns: now,
            stale_after_days: 10,
            sources: vec![],
            instruments,
            reaction_sources: vec![],
            sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
            inputs: BTreeMap::new(),
        })
        .expect("json")
    };
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    let write = |path: &PathBuf, text: &str, at_s: u64| {
        fs::write(path, text).expect("write");
        fs::File::options()
            .write(true)
            .open(path)
            .expect("open")
            .set_modified(base + Duration::from_secs(at_s))
            .expect("modified time");
    };
    let path = file_path(&state, "KR");
    let event_day = |inputs: &LakeInputs| {
        inputs
            .earnings_file(MarketId::Kr)
            .map(|file| file.instruments["005930"].events[0].date.to_string())
    };
    write(&path, &text("2026-09-23"), 0);
    let mut inputs = LakeInputs::from_lake(Some(canonical), Some(features));
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(event_day(&inputs).as_deref(), Some("2026-09-23"));
    assert!(
        inputs.earnings_file(MarketId::Us).is_none(),
        "another market's"
    );
    // A rewrite with a new modified time is read again; one under the held time is not.
    write(&path, &text("2026-09-24"), 60);
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(event_day(&inputs).as_deref(), Some("2026-09-24"));
    write(&path, &text("2026-09-25"), 60);
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(event_day(&inputs).as_deref(), Some("2026-09-24"));
    // Garbage: said once, the reading kept.
    write(&path, "{not json", 120);
    let problem = inputs
        .refresh(&[MarketId::Kr], now)
        .expect_err("unreadable");
    assert!(
        problem.starts_with("EARNINGS_EVENTS_UNREADABLE"),
        "{problem}"
    );
    assert_eq!(event_day(&inputs).as_deref(), Some("2026-09-24"));
    inputs
        .refresh(&[MarketId::Kr], now)
        .expect("the failed modified time is not read again");
    // A file gone is no reading.
    fs::remove_file(&path).expect("remove");
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert!(inputs.earnings_file(MarketId::Kr).is_none());
}

/// DESK-1101 I-4: a market-session's AI selection file under the data root's `state/ai_selection`
/// (the features lake's `<data>/lake/features` two levels up): read at a refresh and answered for
/// its own market and session only; read again when its modified time moves, not before; a rewrite
/// that does not parse, or that names another session than its path, keeps what was read
/// (`AI_SELECTION_UNREADABLE`) once for its modified time — not read or said again until it moves;
/// the next session's file — the session after the close — is among the days read; a file gone is
/// no reading.
#[test]
fn the_ai_selection_file_of_a_session_is_read_again_only_when_it_moves() {
    use std::time::{Duration, SystemTime};
    use stock_strategy::playbook::ai_selection::{
        AiConfidence, AiFinalGrade, AiRunStatus, AiSelectionFile, AiSelectionRow, SCHEMA, file_path,
    };
    const NAME: &str = "KRX:005930";
    const NEXT: &str = "2026-09-23";
    let temp = Temp::new();
    let data = temp.0.join("data");
    let (canonical, features) = (data.join("lake/canonical"), data.join("lake/features"));
    fs::create_dir_all(&canonical).expect("canonical");
    fs::create_dir_all(&features).expect("features");
    let state = data.join("state");
    fs::create_dir_all(state.join("ai_selection")).expect("the files' directory");
    let now = kst(SESSION, 7, 30);
    let text = |session: &str, grade: AiFinalGrade| {
        serde_json::to_string(&AiSelectionFile {
            schema: SCHEMA.to_owned(),
            market: "KR".to_owned(),
            session: session.to_owned(),
            run_id: "run-1".to_owned(),
            produced_at_ns: now - MINUTE,
            model: "claude-opus-5-5".to_owned(),
            prompt_revision: "ai-selection.test".to_owned(),
            status: AiRunStatus::Complete,
            rows: vec![AiSelectionRow {
                symbol: NAME.to_owned(),
                setup: "PB_PULL".to_owned(),
                strategies: vec!["S03S_SWING_PULLBACK_BUY@1.9.0".to_owned()],
                final_grade: grade,
                rank: (grade == AiFinalGrade::Final).then_some(1),
                confidence: AiConfidence::High,
                decided_at_ns: now - 2 * MINUTE,
                review_id: "review-1".to_owned(),
                bundle_hash: "00".repeat(32),
                earnings_view: None,
            }],
            missing: Vec::new(),
        })
        .expect("json")
    };
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    let write = |path: &PathBuf, text: &str, at_s: u64| {
        fs::write(path, text).expect("write");
        fs::File::options()
            .write(true)
            .open(path)
            .expect("open")
            .set_modified(base + Duration::from_secs(at_s))
            .expect("modified time");
    };
    let path = file_path(&state, "KR", SESSION);
    let verdict = |inputs: &LakeInputs, session: &str| {
        inputs
            .ai_reading(MarketId::Kr, date(session), NAME, now)
            .map(|reading| reading.reviews["PB_PULL"].final_grade)
    };

    write(&path, &text(SESSION, AiFinalGrade::Final), 0);
    let mut inputs = LakeInputs::from_lake(Some(canonical), Some(features));
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(verdict(&inputs, SESSION), Some(AiFinalGrade::Final));
    assert!(
        inputs
            .ai_reading(MarketId::Us, date(SESSION), NAME, now)
            .is_none(),
        "another market's"
    );
    assert_eq!(verdict(&inputs, NEXT), None, "no file of the next session");
    // Before the review's instant the file holds nothing of the name.
    let before = inputs
        .ai_reading(MarketId::Kr, date(SESSION), NAME, now - 3 * MINUTE)
        .expect("the session's file");
    assert!(before.reviews.is_empty(), "{before:?}");

    // A rewrite with a new modified time is read again; one under the held time is not.
    write(&path, &text(SESSION, AiFinalGrade::Reject), 60);
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(verdict(&inputs, SESSION), Some(AiFinalGrade::Reject));
    write(&path, &text(SESSION, AiFinalGrade::Watch), 60);
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(
        verdict(&inputs, SESSION),
        Some(AiFinalGrade::Reject),
        "the modified time did not move"
    );

    // Garbage, and a file naming another session than its path: said so, the reading kept — and
    // said once for its modified time: the next refresh neither reads nor says it again.
    for (body, at_s) in [
        ("{not json".to_owned(), 120),
        (text(NEXT, AiFinalGrade::Final), 180),
    ] {
        write(&path, &body, at_s);
        let problem = inputs
            .refresh(&[MarketId::Kr], now)
            .expect_err("unreadable");
        assert!(problem.starts_with("AI_SELECTION_UNREADABLE"), "{problem}");
        assert_eq!(verdict(&inputs, SESSION), Some(AiFinalGrade::Reject));
        inputs
            .refresh(&[MarketId::Kr], now)
            .expect("the failed modified time is not read again");
        assert_eq!(verdict(&inputs, SESSION), Some(AiFinalGrade::Reject));
    }
    // A good rewrite under the failed modified time is not read either (the time did not move);
    // once it moves, it is.
    write(&path, &text(SESSION, AiFinalGrade::Final), 180);
    inputs.refresh(&[MarketId::Kr], now).expect("not read");
    assert_eq!(verdict(&inputs, SESSION), Some(AiFinalGrade::Reject));
    write(&path, &text(SESSION, AiFinalGrade::Final), 200);
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(verdict(&inputs, SESSION), Some(AiFinalGrade::Final));

    // After the close the runner's session is the next trading day's: its file is read too.
    write(
        &file_path(&state, "KR", NEXT),
        &text(NEXT, AiFinalGrade::Watch),
        240,
    );
    write(&path, &text(SESSION, AiFinalGrade::Reject), 300);
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(verdict(&inputs, NEXT), Some(AiFinalGrade::Watch));

    // Gone: no reading.
    fs::remove_file(&path).expect("remove");
    inputs.refresh(&[MarketId::Kr], now).expect("read");
    assert_eq!(verdict(&inputs, SESSION), None);
    assert_eq!(verdict(&inputs, NEXT), Some(AiFinalGrade::Watch));
}

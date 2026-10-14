//! Golden: the `STRATEGY.md` §2 US universe (owner 2026-10-05) — the
//! runner's discovery gate (`composition::us_universe_gate`: the floors at the
//! detection's session, in the KR gate's exclusion codes) and the monthly
//! producer (`us_universe`: a version from the lake, its evidence, the
//! version valid on a date).
//!
//! The producer reads the US daily lake under the commit clock — a
//! `GENERATION_COMMIT` bar is knowable from its commit instant, the wall clock
//! when the fixture is written — so its fixture is laid out around today, as
//! the deploy golden's is.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, NaiveDate};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_data::calendar::{MarketCalendar, UsRuleCalendar};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_host::composition::BarStore;
use stock_host::composition::daily_values::{
    DAILY_VALUE_ADMISSION_DELAY_NS, DailyValueBook, Disagreements,
};
use stock_host::composition::derive_reference::{ReferenceBook, ReferenceFact, ReferenceSource};
use stock_host::composition::forecast_inputs::indicator_adv;
use stock_host::composition::universe_gate::completed_session;
use stock_host::composition::us_universe_gate::{detail, exclusion_code, judge, window_from_store};
use stock_host::us_universe::{
    BuildRequest, Outcome, build, build_additions, latest_valid, session_traded_next,
};
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_strategy::us_universe::{US_ADV_SESSIONS, UsVerdict};
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn nyse() -> Arc<dyn MarketCalendar + Send + Sync> {
    Arc::new(UsRuleCalendar::nyse("us-universe-golden").expect("the NYSE rule"))
}

/// `(regular open, completion)` of the US session on `day`.
fn session(calendar: &dyn MarketCalendar, day: NaiveDate) -> (i64, i64) {
    let interval = session_interval(Timeframe::D1, calendar, day)
        .expect("a verdict")
        .expect("a session");
    (interval.start_ns, interval.end_ns)
}

// ── the runner's gate ───────────────────────────────────────────────────────

/// The detection's session: its window is 2026-09-04 ..= 2026-10-02, Labor
/// Day left out.
const DETECTED: &str = "2026-10-02";

/// A completed US `D1` fact of `instrument` on `day` whose official traded
/// value is `usd`, or none — available at the session's completion.
fn gate_bar(
    calendar: &dyn MarketCalendar,
    instrument: &str,
    day: NaiveDate,
    usd: Option<f64>,
) -> NormalizedFact {
    let (_, end) = session(calendar, day);
    let p = |raw: i64| Fixed::new(raw, 4).expect("price");
    let mut values = BTreeMap::from([
        ("open".to_string(), p(500_000)),
        ("high".to_string(), p(510_000)),
        ("low".to_string(), p(495_000)),
        ("close".to_string(), p(505_000)),
        ("volume".to_string(), Fixed::new(200_000, 0).expect("count")),
    ]);
    if let Some(usd) = usd {
        values.insert("turnover".to_string(), p((usd * 10_000.0) as i64));
    }
    NormalizedFact {
        provider: ProviderId::new("US_DAILY").expect("provider"),
        route: "us-d1".into(),
        instrument: instrument.into(),
        market: MarketId::Us,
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

#[test]
fn a_us_discovery_must_clear_the_floors_or_says_why_not() {
    let calendar = nyse();
    let detected = date(DETECTED);
    let (_, close) = session(calendar.as_ref(), detected);
    let window =
        stock_strategy::us_universe::session_window(calendar.as_ref(), detected, US_ADV_SESSIONS)
            .expect("window");
    assert_eq!(window.first(), Some(&date("2026-09-04")));

    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar.clone())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    // `(ticker, usd per session, the session without a bar, the session
    // without an official value)`.
    let traded: [(&str, f64, Option<usize>, Option<usize>); 6] = [
        ("LIQUID", 20_000_000.0, None, None),
        ("SMALL", 20_000_000.0, None, None),
        ("THIN", 8_000_000.0, None, None),
        ("HALTED", 20_000_000.0, Some(11), None),
        ("PROXY", 20_000_000.0, None, Some(3)),
        ("LATECAP", 20_000_000.0, None, None),
    ];
    for (ticker, usd, missing, proxy) in traded {
        for (index, day) in window.iter().enumerate() {
            if missing == Some(index) {
                continue;
            }
            let fact = gate_bar(
                calendar.as_ref(),
                ticker,
                *day,
                (proxy != Some(index)).then_some(usd),
            );
            let at = fact.ingested_at_ns;
            store.admit(&d1, &fact, at).expect("admitted");
        }
    }
    // New listings: bars of the last seven sessions, and of the last three.
    let young: [(&str, usize); 2] = [("NEW7", 7), ("NEW3", 3)];
    for (ticker, listed) in young {
        for day in &window[window.len() - listed..] {
            let fact = gate_bar(calendar.as_ref(), ticker, *day, Some(20_000_000.0));
            let at = fact.ingested_at_ns;
            store.admit(&d1, &fact, at).expect("admitted");
        }
    }
    let cap = |ticker: &str| if ticker == "SMALL" { 1.0e8 } else { 5.0e9 };
    let refs = ReferenceBook::from_rows(
        traded
            .iter()
            .map(|(ticker, ..)| *ticker)
            .chain(young.iter().map(|(ticker, _)| *ticker))
            .map(|ticker| {
                (
                    MarketId::Us,
                    ticker.to_string(),
                    ReferenceFact {
                        source: ReferenceSource::NasdaqScreener,
                        as_of: detected,
                        revision: 0,
                        // LATECAP's row is admitted only after the decision.
                        knowable_ns: if ticker == "LATECAP" {
                            close + 6 * HOUR
                        } else {
                            close + HOUR
                        },
                        sector: None,
                        sector_code: None,
                        market_cap: Some(cap(ticker)),
                        board: None,
                    },
                )
            })
            .collect(),
    );
    let at = close + 3 * HOUR;
    // No value observed beside the bars: each bar's own statement alone.
    let none = DailyValueBook::default();
    let decide = |ticker: &str| {
        let reading = judge(
            &store,
            &refs,
            &none,
            calendar.as_ref(),
            ticker,
            detected,
            at,
        );
        (
            exclusion_code(reading.verdict),
            detail(&reading, detected),
            reading,
        )
    };

    let (code, _, reading) = decide("LIQUID");
    assert_eq!(code, None, "{reading:?}");
    assert_eq!(reading.adv_usd, Some(20_000_000.0));
    assert_eq!(reading.market_cap_usd, Some(5.0e9));

    let (code, text, _) = decide("SMALL");
    assert_eq!(code, Some("BELOW_MARKET_CAP"));
    assert_eq!(text, "MARKET_CAP 100000000 < 300000000 USD on 2026-10-02");
    let (code, text, _) = decide("THIN");
    assert_eq!(code, Some("BELOW_LIQUIDITY"));
    assert!(text.starts_with("ADV20 8000000 < 10000000 USD"), "{text}");
    assert!(text.ends_with("· TURNOVER_MEAN_N:20"), "{text}");

    // A session the store holds no bar of is not known: the store has no
    // no-trade statement to count it 0 by, so it is not one of the sessions
    // the mean is of (owner 2026-10-13 05:0x, KR's rule) — 19 × 20M / 19.
    let (code, text, reading) = decide("HALTED");
    assert_eq!(code, None, "{text}");
    assert_eq!(
        (
            reading.missing_sessions,
            reading.known_sessions(),
            reading.adv_usd
        ),
        (1, 19, Some(20_000_000.0))
    );
    // `close × volume` is a proxy, never the rule's figure: not one of them
    // either (the proxy would be (19 × 20M + 10.1M) / 20).
    let (code, _, reading) = decide("PROXY");
    assert_eq!(code, None);
    assert_eq!(
        (
            reading.unofficial_sessions,
            reading.known_sessions(),
            reading.adv_usd
        ),
        (1, 19, Some(20_000_000.0))
    );
    // A new listing: judged on its seven sessions; three are too few.
    let (code, _, reading) = decide("NEW7");
    assert_eq!(code, None, "{reading:?}");
    assert_eq!(
        (reading.known_sessions(), reading.adv_usd),
        (7, Some(20_000_000.0))
    );
    let (code, text, reading) = decide("NEW3");
    assert_eq!(code, Some("NOT_READY"), "{text}");
    assert_eq!((reading.known_sessions(), reading.adv_usd), (3, None));
    assert!(text.starts_with("TURNOVER_HISTORY_SHORT:3 — "), "{text}");
    // A cap admitted after the decision is not known at it.
    let (code, text, reading) = decide("LATECAP");
    assert_eq!(code, Some("NOT_READY"));
    assert_eq!(reading.market_cap_usd, None);
    assert!(text.starts_with("시총 값 없음"), "{text}");
    // So is a bar received after it: at the session's own close nothing of
    // the detection's day has arrived — the mean is of the 19 before it —,
    // nor the cap of it (knowable an hour after the close).
    let early = judge(
        &store,
        &refs,
        &none,
        calendar.as_ref(),
        "LIQUID",
        detected,
        close - 1,
    );
    assert_eq!(
        (
            early.verdict,
            early.missing_sessions,
            early.known_sessions(),
            early.adv_usd,
            early.market_cap_usd
        ),
        (UsVerdict::NotReady, 1, 19, Some(20_000_000.0), None)
    );
}

/// The day a deployment reads a versions folder on: the session it trades
/// next on the NYSE rule — today's until its regular close, then the next.
#[test]
fn a_deployment_reads_the_version_of_the_session_it_trades_next() {
    let calendar = nyse();
    let et = |day: &str, hour: u32| {
        // 2026-10 is EDT: UTC-4.
        let start = date(day)
            .and_hms_opt(hour, 0, 0)
            .expect("time")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns");
        start + 4 * HOUR
    };
    let next = |at: i64| session_traded_next(calendar.as_ref(), at).expect("a session");
    // Friday 2026-10-02: open, closed; the weekend; Monday before the open.
    assert_eq!(next(et("2026-10-02", 10)), date("2026-10-02"));
    assert_eq!(next(et("2026-10-02", 17)), date("2026-10-05"));
    assert_eq!(next(et("2026-10-03", 12)), date("2026-10-05"));
    assert_eq!(next(et("2026-10-05", 7)), date("2026-10-05"));
    // A morning in Seoul is the US evening before: the next US session.
    assert_eq!(next(et("2026-10-05", 18)), date("2026-10-06"));
}

// ── the producer ────────────────────────────────────────────────────────────

fn wall_ns() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("nanoseconds")
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-us-universe-{}-{}",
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

/// A candidate of the fixture: `(symbol, listing exchange, cap, usd per
/// session)`. `ETFX` is a lake ticker the master does not list; `NEW7` and
/// `NEW3` are listings of the young fixture only ([`World::young`]).
const SPECS: [(&str, &str, Option<f64>, f64); 13] = [
    ("BIG", "NASDAQ", Some(5.0e9), 50_000_000.0),
    // Both floors met exactly: they are inclusive.
    ("EDGE", "NYSE", Some(3.0e8), 10_000_000.0),
    ("SMALL", "NYSE", Some(2.0e8), 50_000_000.0),
    ("THIN", "NASDAQ", Some(1.0e9), 5_000_000.0),
    // 19 sessions of 10.4M and one the source stated without a trade.
    ("QUIET", "AMEX", Some(1.0e9), 10_400_000.0),
    ("HALTED", "NASDAQ", Some(1.0e9), 50_000_000.0),
    ("PROXY", "NYSE", Some(1.0e9), 50_000_000.0),
    ("NOCAP", "NASDAQ", None, 50_000_000.0),
    // Listed where KIS cannot address it: the collector holds no bar of it.
    ("ARCAX", "ARCA", Some(5.0e9), 50_000_000.0),
    // BATS, but verified on AMS one by one (`VERIFIED_VENUES`).
    ("CBOE", "BATS", Some(2.0e10), 50_000_000.0),
    ("ETFX", "-", None, 50_000_000.0),
    // Listed seven and three collected sessions before the default as-of.
    ("NEW7", "NASDAQ", Some(1.0e9), 50_000_000.0),
    ("NEW3", "NYSE", Some(1.0e9), 50_000_000.0),
];

/// A young listing's first session, as an index into `sessions` of `n`.
fn listed_from(symbol: &str, n: usize) -> Option<usize> {
    match symbol {
        "NEW7" => Some(n - 8),
        "NEW3" => Some(n - 4),
        _ => None,
    }
}

/// Sessions laid out, oldest first: the last is collected for `BIG` only (the
/// daily job still running), so a build without an as-of steps back over it.
/// Enough for a build as of `sessions[n - 8]` to read its whole reach (the
/// window, the step-back sessions and the one before the window) inside the
/// lake's months.
const SESSIONS: usize = 34;

struct World {
    _dir: Temp,
    lake: PathBuf,
    analysis: PathBuf,
    master: PathBuf,
    out: PathBuf,
    sessions: Vec<NaiveDate>,
    known_at: i64,
}

impl World {
    /// The fixture; `gap` = a session (index into `sessions`) collected for
    /// `BIG` and `EDGE` only.
    fn new(gap: Option<usize>) -> World {
        World::laid_out(gap, false)
    }

    /// The fixture with two new listings in the master and the lake: `NEW7`
    /// trading from `sessions[n - 8]`, `NEW3` from `sessions[n - 4]`.
    fn young() -> World {
        World::laid_out(None, true)
    }

    fn laid_out(gap: Option<usize>, young: bool) -> World {
        let dir = Temp::new();
        let calendar = nyse();
        let now = wall_ns();
        // Every instant of the fixture lies days before the build's.
        let last = completed_session(calendar.as_ref(), now - 2 * DAY).expect("a session");
        let sessions =
            stock_strategy::us_universe::session_window(calendar.as_ref(), last, SESSIONS)
                .expect("sessions");
        let n = sessions.len();
        let quiet = n - 5;
        let halted = n - 10;
        let proxy = n - 15;

        let lake = dir.0.join("lake");
        let mut months: BTreeMap<String, (Vec<BarRow>, Vec<String>)> = BTreeMap::new();
        for (index, day) in sessions.iter().enumerate() {
            let (open, end) = session(calendar.as_ref(), *day);
            let partition = format!(
                "market=US/tf=D1/period={:04}-{:02}",
                day.year(),
                day.month()
            );
            let (rows, lineage) = months.entry(partition).or_default();
            let only: Option<&[&str]> = if index == n - 1 {
                Some(&["BIG"][..])
            } else if gap == Some(index) {
                Some(&["BIG", "EDGE"][..])
            } else {
                None
            };
            lineage.push(match only {
                None => format!("coverage:D1:{day}:us_daily:ALL"),
                Some(listed) => format!(
                    "coverage:D1:{day}:us_daily:LISTED:{}:0123456789abcdef",
                    listed.len()
                ),
            });
            for (symbol, _, _, usd) in SPECS {
                if symbol == "ARCAX" || only.is_some_and(|listed| !listed.contains(&symbol)) {
                    continue;
                }
                if listed_from(symbol, n).is_some_and(|first| !young || index < first) {
                    continue;
                }
                if (symbol == "QUIET" && index == quiet) || (symbol == "HALTED" && index == halted)
                {
                    if symbol == "QUIET" {
                        lineage.push(format!("bar-status:D1:{day}:NO_TRADE:QUIET"));
                    }
                    continue;
                }
                // $100.00 at price scale 2; the traded value at the same scale.
                let turnover =
                    (symbol != "PROXY" || index != proxy).then_some((usd * 100.0) as i64);
                rows.push(BarRow {
                    instrument_id: symbol.to_string(),
                    market: "US".to_string(),
                    ts_ns: open,
                    open: 9_990,
                    high: 10_020,
                    low: 9_970,
                    close: 10_000,
                    price_scale: 2,
                    volume: (usd / 100.0) as i64,
                    turnover,
                    pit_available_at_ns: end + 30 * MINUTE,
                    quality: "HEALTHY".to_string(),
                    source_id: "us_daily".to_string(),
                    revision: 0,
                    ingested_at_ns: Some(end + 30 * MINUTE + NS),
                });
            }
        }
        let mut writer = LakeWriter::new(lake.clone(), "us-universe-golden");
        for (partition, (mut rows, lineage)) in months {
            rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
            writer
                .commit(&CommitUnit {
                    partition,
                    rows,
                    source_revisions: lineage,
                })
                .expect("committed generation");
        }

        // The screener: snapshots eight and five sessions before the last,
        // and one of the last session.
        let analysis = dir.0.join("analysis");
        let epoch = date("1970-01-01");
        let mut references = Vec::new();
        for day in [sessions[n - 9], sessions[n - 6], sessions[n - 1]] {
            let (_, end) = session(calendar.as_ref(), day);
            for (symbol, _, cap, _) in SPECS {
                let Some(cap) = cap else {
                    continue;
                };
                references.push(screener_row(
                    symbol,
                    (day - epoch).num_days(),
                    cap,
                    end + HOUR,
                ));
            }
        }
        stock_analysis::ingest::ingest_reference(&analysis, "US", &references)
            .expect("the screener rows are committed");

        let master = dir.0.join("us_universe_master.json");
        write_master(&master, now - 3 * DAY, |symbol| {
            symbol != "ETFX" && (young || listed_from(symbol, n).is_none())
        });
        let out = dir.0.join("universe");
        World {
            _dir: dir,
            lake,
            analysis,
            master,
            out,
            sessions,
            known_at: wall_ns(),
        }
    }

    fn request(&self, as_of: Option<NaiveDate>) -> BuildRequest {
        BuildRequest {
            lake_root: self.lake.clone(),
            analysis_root: self.analysis.clone(),
            master: self.master.clone(),
            out_dir: self.out.clone(),
            known_at_ns: self.known_at,
            as_of,
        }
    }
}

fn screener_row(
    symbol: &str,
    as_of_days: i64,
    cap: f64,
    staged: i64,
) -> stock_analysis::staging::ReferenceRow {
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};
    let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
    let at = REFERENCE_NUMBER_COLUMNS
        .iter()
        .position(|column| *column == "market_cap")
        .expect("market_cap");
    numbers[at] = Some(cap);
    stock_analysis::staging::ReferenceRow {
        instrument_id: symbol.to_string(),
        market: "US".to_string(),
        as_of_date: i32::try_from(as_of_days).expect("days"),
        source_id: "nasdaq_screener".to_string(),
        source_revision: format!("nasdaq_screener:{as_of_days}:us-universe-golden"),
        texts: vec![None; REFERENCE_TEXT_COLUMNS.len()],
        numbers,
        shares_basis: None,
        shares_as_of: None,
        equity_as_of: None,
        fiscal_month: None,
        available_at_ns: Some(staged),
        ingested_at_ns: staged,
        quality: "HEALTHY".to_string(),
        revision: 0,
    }
}

/// The listing master, fetched at `fetched_ns`, of the symbols `keep` keeps.
fn write_master(path: &Path, fetched_ns: i64, keep: impl Fn(&str) -> bool) {
    let symbols: Vec<Value> = SPECS
        .iter()
        .filter(|(symbol, ..)| keep(symbol))
        .map(|(symbol, exchange, ..)| {
            json!({
                "symbol": symbol, "name": format!("{symbol} Inc. - Common Stock"),
                "name_ko": symbol, "name_en": symbol, "exchange": exchange,
            })
        })
        .collect();
    let document = json!({
        "schema_version": "us_universe_master.v1",
        "source": "nasdaqtrader_symbol_directory",
        "source_date": "20261001",
        "filter_revision": "common_stock_name_markers.v4",
        "fetched_at_utc": DateTime::from_timestamp_nanos(fetched_ns).to_rfc3339(),
        "counts": {}, "korean_names": {},
        "symbols": symbols,
    });
    fs::write(path, serde_json::to_vec_pretty(&document).expect("json")).expect("master");
}

/// An evidence row: `(verdict, adv20_usd, traded, no-trade, unofficial,
/// missing sessions)`.
type EvidenceRow = (String, Option<f64>, u32, u32, u32, u32);

fn evidence_rows(path: &Path) -> BTreeMap<String, EvidenceRow> {
    use arrow::array::{Array, Float64Array, StringArray, UInt32Array};
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path).expect("evidence"))
        .expect("parquet")
        .build()
        .expect("reader");
    let mut out = BTreeMap::new();
    for batch in reader {
        let batch = batch.expect("batch");
        let text = |name: &str| {
            batch
                .column_by_name(name)
                .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                .expect(name)
                .clone()
        };
        let count = |name: &str| {
            batch
                .column_by_name(name)
                .and_then(|column| column.as_any().downcast_ref::<UInt32Array>())
                .expect(name)
                .clone()
        };
        let ids = text("instrument_id");
        let verdicts = text("verdict");
        let adv = batch
            .column_by_name("adv20_usd")
            .and_then(|column| column.as_any().downcast_ref::<Float64Array>())
            .expect("adv20_usd")
            .clone();
        let (traded, quiet, unofficial, missing) = (
            count("traded_sessions"),
            count("no_trade_sessions"),
            count("unofficial_sessions"),
            count("missing_sessions"),
        );
        for row in 0..batch.num_rows() {
            out.insert(
                ids.value(row).to_string(),
                (
                    verdicts.value(row).to_string(),
                    (!adv.is_null(row)).then(|| adv.value(row)),
                    traded.value(row),
                    quiet.value(row),
                    unofficial.value(row),
                    missing.value(row),
                ),
            );
        }
    }
    out
}

#[test]
fn a_version_is_every_candidate_judged_over_the_sessions_the_lake_collected() {
    let world = World::new(None);
    let s = &world.sessions;
    let n = s.len();
    let built = build(&world.request(None)).expect("built");

    // The last session is collected for one candidate of eight: the as-of
    // steps back to the session before it, and the version is valid from
    // the session after that.
    assert_eq!(built.outcome, Outcome::Written);
    assert_eq!(built.as_of, s[n - 2]);
    assert!(built.as_of_requested >= s[n - 1]);
    assert_eq!(built.valid_from, s[n - 1]);
    assert_eq!(built.window, (s[n - 1 - US_ADV_SESSIONS], s[n - 2]));
    assert_eq!(
        built.file,
        world
            .out
            .join(format!("US_LIQUIDITY_FLOOR@{}.json", s[n - 1]))
    );
    assert_eq!(built.candidates, 10, "ETFX is not listed: no candidate");
    let counts: Vec<(&str, usize)> = built.counts.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(
        counts,
        [
            ("BELOW_ADV", 2),
            ("BELOW_CAP", 1),
            ("MEMBER", 5),
            ("NOT_COMMON", 0),
            ("NOT_READY", 1),
            ("UNSUPPORTED_EXCHANGE", 1),
        ]
    );
    // Only NOCAP: HALTED and PROXY are judged on their 19 sessions of a known
    // official value (rule v2, the mean over n >= 5).
    assert_eq!(
        (
            built.not_ready.history_short,
            built.not_ready.session_missing,
            built.not_ready.session_unofficial,
            built.not_ready.cap_unknown
        ),
        (0, 0, 0, 1)
    );
    assert_eq!(built.sessions.len(), US_ADV_SESSIONS);

    // The file: a stockbot_universe.v1 of the members, with their figures.
    let file: Value = serde_json::from_slice(&fs::read(&built.file).expect("file")).expect("json");
    assert_eq!(file["schema"], "stockbot_universe.v1");
    assert_eq!(file["universe_id"], "US_LIQUIDITY_FLOOR");
    assert_eq!(file["market"], "US");
    assert_eq!(file["id_scheme"], "raw");
    assert_eq!(file["valid_from"], s[n - 1].to_string());
    assert_eq!(file["version"], s[n - 1].to_string());
    assert_eq!(file["as_of"], s[n - 2].to_string());
    assert_eq!(file["rule"], "us_liquidity_floor.v2");
    assert_eq!(file["window"]["min_known_sessions"], 5);
    assert_eq!(
        file["exchange_source"]["filter_revision"],
        "common_stock_name_markers.v4"
    );
    let members: Vec<(&str, &str, f64, u64, f64)> = file["members"]
        .as_array()
        .expect("members")
        .iter()
        .map(|member| {
            (
                member["instrument_id"].as_str().expect("id"),
                member["kis_excd"].as_str().expect("excd"),
                member["adv20_usd"].as_f64().expect("adv"),
                member["adv_sessions"].as_u64().expect("adv sessions"),
                member["market_cap_usd"].as_f64().expect("cap"),
            )
        })
        .collect();
    assert_eq!(
        members,
        [
            ("BIG", "NAS", 5.0e7, 20, 5.0e9),
            ("CBOE", "AMS", 5.0e7, 20, 2.0e10),
            ("EDGE", "NYS", 1.0e7, 20, 3.0e8),
            ("HALTED", "NAS", 5.0e7, 19, 1.0e9),
            ("PROXY", "NYS", 5.0e7, 19, 1.0e9)
        ]
    );

    // The evidence: every candidate, named by its bytes and by the file.
    let bytes = fs::read(&built.evidence).expect("evidence");
    let sha = hex::encode(Sha256::digest(&bytes));
    assert_eq!(file["evidence"]["sha256"], sha.as_str());
    assert_eq!(
        built.evidence.file_name().and_then(|name| name.to_str()),
        Some(
            format!(
                "US_LIQUIDITY_FLOOR@{}.{}.evidence.parquet",
                s[n - 1],
                &sha[..16]
            )
            .as_str()
        )
    );
    let rows = evidence_rows(&built.evidence);
    let verdict = |symbol: &str| rows[symbol].0.as_str();
    assert_eq!(rows.len(), 10);
    assert_eq!(verdict("BIG"), "MEMBER");
    assert_eq!(verdict("SMALL"), "BELOW_CAP");
    assert_eq!(verdict("THIN"), "BELOW_ADV");
    assert_eq!(verdict("ARCAX"), "UNSUPPORTED_EXCHANGE");
    assert_eq!(verdict("NOCAP"), "NOT_READY");
    // The stated no-trade session counts 0: 19 × 10.4M / 20 under the floor.
    assert_eq!(
        rows["QUIET"],
        (
            "BELOW_ADV".to_string(),
            Some(19.0 * 10_400_000.0 / 20.0),
            19,
            1,
            0,
            0
        )
    );
    // A session neither traded nor stated is not known; neither is a value
    // the bar does not carry: not one of the sessions the mean is of.
    assert_eq!(
        rows["HALTED"],
        ("MEMBER".to_string(), Some(5.0e7), 19, 0, 0, 1)
    );
    assert_eq!(
        rows["PROXY"],
        ("MEMBER".to_string(), Some(5.0e7), 20, 0, 1, 0)
    );

    // Built again: the same version, nothing written.
    let again = build(&world.request(Some(s[n - 2]))).expect("built again");
    assert_eq!(again.outcome, Outcome::Unchanged);
    assert_eq!(again.evidence, built.evidence);
    // An as-of the lake has not collected is refused, not stepped back from.
    let error = build(&world.request(Some(s[n - 1]))).expect_err("not collected");
    assert!(error.contains("not collected"), "{error}");

    // A version is never rewritten: other members refuse, the file stays.
    let held = fs::read(&built.file).expect("file");
    write_master(&world.master, world.known_at - DAY, |symbol| {
        !matches!(symbol, "ETFX" | "BIG" | "NEW7" | "NEW3")
    });
    let error = build(&world.request(None)).expect_err("other members");
    assert!(error.contains("never rewritten"), "{error}");
    assert_eq!(fs::read(&built.file).expect("file"), held);

    // The version valid on a date.
    assert_eq!(latest_valid(&world.out, s[n - 2]).expect("read"), None);
    assert_eq!(
        latest_valid(&world.out, s[n - 1]).expect("read"),
        Some(built.file.clone())
    );
    let later = s[n - 1] + chrono::Days::new(40);
    assert_eq!(
        latest_valid(&world.out, later).expect("read"),
        Some(built.file.clone())
    );
    // A renamed version is not read; two universes in one directory are not
    // guessed between.
    let renamed = world.out.join(format!(
        "US_LIQUIDITY_FLOOR@{}.json",
        s[n - 1] + chrono::Days::new(30)
    ));
    fs::copy(&built.file, &renamed).expect("copied");
    let error = latest_valid(&world.out, later).expect_err("renamed");
    assert!(error.contains("renamed"), "{error}");
    fs::remove_file(&renamed).expect("removed");
    fs::write(world.out.join("OTHER@2026-01-02.json"), b"{}").expect("other");
    let error = latest_valid(&world.out, later).expect_err("two universes");
    assert!(error.contains("2 universes"), "{error}");
}

#[test]
fn a_collection_gap_or_a_listing_from_the_future_writes_nothing() {
    let n = SESSIONS;
    let world = World::new(Some(n - 9));
    let error = build(&world.request(None)).expect_err("a gap in the window");
    assert!(
        error.contains(&format!("a collection gap on {}", world.sessions[n - 9])),
        "{error}"
    );
    assert!(!world.out.exists(), "nothing written");

    let world = World::new(None);
    write_master(&world.master, world.known_at + HOUR, |symbol| {
        !matches!(symbol, "ETFX" | "NEW7" | "NEW3")
    });
    let error = build(&world.request(None)).expect_err("a master from the future");
    assert!(error.contains("version's future"), "{error}");
    assert!(!world.out.exists(), "nothing written");
}

// ── the daily additions ─────────────────────────────────────────────────────

/// `(known_sessions, admission)` of each evidence row.
fn admissions(path: &Path) -> BTreeMap<String, (u32, Option<String>)> {
    use arrow::array::{Array, StringArray, UInt32Array};
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path).expect("evidence"))
        .expect("parquet")
        .build()
        .expect("reader");
    let mut out = BTreeMap::new();
    for batch in reader {
        let batch = batch.expect("batch");
        let column = |name: &str| batch.column_by_name(name).expect(name).clone();
        let ids = column("instrument_id");
        let ids = ids.as_any().downcast_ref::<StringArray>().expect("ids");
        let known = column("known_sessions");
        let known = known.as_any().downcast_ref::<UInt32Array>().expect("n");
        let codes = column("admission");
        let codes = codes.as_any().downcast_ref::<StringArray>().expect("codes");
        for row in 0..batch.num_rows() {
            out.insert(
                ids.value(row).to_string(),
                (
                    known.value(row),
                    (!codes.is_null(row)).then(|| codes.value(row).to_string()),
                ),
            );
        }
    }
    out
}

fn member_ids(file: &Value) -> Vec<&str> {
    file["members"]
        .as_array()
        .expect("members")
        .iter()
        .map(|member| member["instrument_id"].as_str().expect("id"))
        .collect()
}

/// A listing too young for the monthly version joins the next session's
/// version once the rule admits it (`n ≥ 5`, lead 46 2026-10-13): a new whole
/// version of the base's members, none removed, and the admitted listing; one
/// with fewer sessions says why it waits; the monthly version is never
/// rewritten.
#[test]
fn a_new_listing_joins_the_next_sessions_version_once_the_rule_admits_it() {
    let world = World::young();
    let s = &world.sessions;
    let n = s.len();

    // Nothing to add to: an additions build never makes the first version.
    let error = build_additions(&world.request(None)).expect_err("no base");
    assert!(error.contains("no version is valid"), "{error}");
    assert!(!world.out.exists(), "nothing written");

    // The monthly version as of s[n-8]: NEW7's first session, n = 1; QUIET's
    // no-trade session is after its window.
    let monthly = build(&world.request(Some(s[n - 8]))).expect("monthly");
    assert_eq!(
        (monthly.outcome, monthly.valid_from),
        (Outcome::Written, s[n - 7])
    );
    let held = fs::read(&monthly.file).expect("monthly file");
    let file: Value = serde_json::from_slice(&held).expect("json");
    assert_eq!(
        member_ids(&file),
        ["BIG", "CBOE", "EDGE", "HALTED", "PROXY", "QUIET"]
    );
    assert_eq!(file.get("build"), None);
    assert_eq!(
        evidence_rows(&monthly.evidence)["NEW7"].0,
        "NOT_READY",
        "one session"
    );
    // The same session's additions: the monthly's own version, unchanged.
    let same = build_additions(&world.request(Some(s[n - 8]))).expect("same session");
    assert_eq!(
        (same.outcome, same.file.clone()),
        (Outcome::Unchanged, monthly.file.clone())
    );

    // The next session: NEW7 has two sessions — nothing to add, nothing
    // written; its cause is named.
    let early = build_additions(&world.request(Some(s[n - 7]))).expect("early");
    assert_eq!(early.outcome, Outcome::NothingToAdd);
    assert_eq!(early.file, monthly.file);
    assert_eq!(early.base.as_ref(), Some(&monthly.file));
    let codes: Vec<(&str, usize, bool, &str)> = early
        .new_listings
        .iter()
        .map(|new| {
            (
                new.symbol.as_str(),
                new.known_sessions,
                new.admitted,
                new.code.as_str(),
            )
        })
        .collect();
    assert_eq!(
        codes,
        [(
            "NEW7",
            2,
            false,
            "NEW_LISTING_PENDING:TURNOVER_HISTORY_SHORT:2"
        )]
    );
    assert!(
        !world
            .out
            .join(format!("US_LIQUIDITY_FLOOR@{}.json", s[n - 6]))
            .exists()
    );

    // As of s[n-2]: NEW7 has seven sessions and joins; NEW3 has three.
    let daily = build_additions(&world.request(None)).expect("daily");
    assert_eq!(daily.outcome, Outcome::Written);
    assert_eq!((daily.as_of, daily.valid_from), (s[n - 2], s[n - 1]));
    assert_eq!(daily.base.as_ref(), Some(&monthly.file));
    assert_eq!(
        daily.file,
        world
            .out
            .join(format!("US_LIQUIDITY_FLOOR@{}.json", s[n - 1]))
    );
    let file: Value =
        serde_json::from_slice(&fs::read(&daily.file).expect("daily file")).expect("json");
    assert_eq!(file["build"], "DAILY_ADDITIONS");
    assert_eq!(file["valid_from"], s[n - 1].to_string());
    assert_eq!(
        file["base"]["file"],
        format!("US_LIQUIDITY_FLOOR@{}.json", s[n - 7]).as_str()
    );
    assert_eq!(file["additions"], 1);
    // The base's members, none removed, and NEW7.
    assert_eq!(
        member_ids(&file),
        ["BIG", "CBOE", "EDGE", "HALTED", "NEW7", "PROXY", "QUIET"]
    );
    assert_eq!(daily.members, 7);
    let member = |id: &str| {
        file["members"]
            .as_array()
            .expect("members")
            .iter()
            .find(|member| member["instrument_id"] == id)
            .expect(id)
            .clone()
    };
    let new7 = member("NEW7");
    assert_eq!(new7["admission"], "NEW_LISTING_ADMITTED");
    assert_eq!(new7["adv_sessions"], 7);
    assert_eq!(new7["adv20_usd"], 5.0e7);
    assert_eq!(new7["kis_excd"], "NAS");
    assert_eq!(new7["admitted_as_of"], s[n - 2].to_string());
    // QUIET stays as the base states it, though it now reads under the floor
    // (removal is the monthly's).
    let base: Value = serde_json::from_slice(&held).expect("json");
    let quiet = base["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["instrument_id"] == "QUIET")
        .expect("QUIET")
        .clone();
    assert_eq!(member("QUIET"), quiet);
    let rows = evidence_rows(&daily.evidence);
    assert_eq!(rows["QUIET"].0, "BELOW_ADV");
    let codes = admissions(&daily.evidence);
    let kept = format!("MEMBER_KEPT:{}", s[n - 7]);
    assert_eq!(
        codes["NEW7"],
        (7, Some("NEW_LISTING_ADMITTED:7".to_string()))
    );
    assert_eq!(
        codes["NEW3"],
        (
            3,
            Some("NEW_LISTING_PENDING:TURNOVER_HISTORY_SHORT:3".to_string())
        )
    );
    assert_eq!(codes["QUIET"], (20, Some(kept.clone())));
    assert_eq!(codes["BIG"].1, Some(kept));
    // Not new: THIN and SMALL traded before the window — the monthly's.
    assert_eq!(codes["THIN"].1, None);
    assert_eq!(codes["SMALL"].1, None);
    let judged: Vec<(&str, NaiveDate, bool)> = daily
        .new_listings
        .iter()
        .map(|new| (new.symbol.as_str(), new.first_session, new.admitted))
        .collect();
    assert_eq!(
        judged,
        [("NEW3", s[n - 4], false), ("NEW7", s[n - 8], true)]
    );

    // The monthly version is never rewritten; each is read on its sessions.
    assert_eq!(fs::read(&monthly.file).expect("monthly file"), held);
    assert_eq!(
        latest_valid(&world.out, s[n - 2]).expect("read"),
        Some(monthly.file.clone())
    );
    assert_eq!(
        latest_valid(&world.out, s[n - 1]).expect("read"),
        Some(daily.file.clone())
    );
    // Built again: its own version holds NEW7 — unchanged.
    let again = build_additions(&world.request(None)).expect("again");
    assert_eq!(
        (again.outcome, again.file.clone(), again.evidence.clone()),
        (
            Outcome::Unchanged,
            daily.file.clone(),
            daily.evidence.clone()
        )
    );
    // An addition valid before a later version would never be read.
    let error = build_additions(&world.request(Some(s[n - 7]))).expect_err("a later version");
    assert!(error.contains("would never be read"), "{error}");
    assert_eq!(fs::read(&monthly.file).expect("monthly file"), held);
}

// ── the official values observed beside the bars (`daily_values`) ───────────

/// One value observed beside a bar: `(ticker, session, usd, knowable,
/// revision)` — knowable at that instant: staged (`ingested_at_ns`) the
/// admission grace before it, fetched (`available_at_ns`) a minute before
/// staging.
type Observed<'a> = (&'a str, NaiveDate, i64, i64, u32);

/// The book's admission grace (`daily_values.rs`, the reference book's).
const GRACE: i64 = DAILY_VALUE_ADMISSION_DELAY_NS;

/// When an [`Observed`] value knowable at `knowable` was fetched.
const fn fetched(knowable: i64) -> i64 {
    knowable - GRACE - MINUTE
}

/// Commits `observed` under `lake` as `daily_values` rows — one partition per
/// session year, each at `expected_prev` — and returns each partition with
/// the generation committed. A revision above 0 restates the one below it.
fn commit_values(
    lake: &Path,
    calendar: &dyn MarketCalendar,
    observed: &[Observed<'_>],
    expected_prev: u64,
) -> Vec<(String, u64)> {
    use stock_domain::canonical::{DailyValueRow, daily_value_id, daily_values_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    let epoch = date("1970-01-01");
    let ids: Vec<(String, Option<String>)> = observed
        .iter()
        .map(|(ticker, day, _, _, revision)| {
            let id = |revision: u32| {
                daily_value_id(
                    "kis_overseas_dailyprice",
                    "US",
                    ticker,
                    &day.to_string(),
                    "TRADED_VALUE",
                    revision,
                )
            };
            (id(*revision), revision.checked_sub(1).map(id))
        })
        .collect();
    let mut years: BTreeMap<i32, Vec<DailyValueRow<'_>>> = BTreeMap::new();
    for ((ticker, day, usd, knowable, revision), (id, supersedes)) in observed.iter().zip(&ids) {
        let (_, end) = session(calendar, *day);
        years.entry(day.year()).or_default().push(DailyValueRow {
            value_id: id,
            market: "US",
            instrument_id: ticker,
            id_scheme: "TICKER",
            permanent_id: None,
            session_date: i32::try_from((*day - epoch).num_days()).expect("days"),
            metric_id: "TRADED_VALUE",
            source_metric_id: "tamt",
            value_raw: *usd,
            value_scale: 0,
            currency: "USD",
            basis: "CONSOLIDATED",
            volume: None,
            source_id: "kis_overseas_dailyprice",
            source_revision: "kis_overseas_dailyprice:us-universe-golden",
            occurred_at_ns: end,
            available_at_ns: fetched(*knowable),
            ingested_at_ns: *knowable - GRACE,
            quality: "HEALTHY",
            revision: *revision,
            supersedes: supersedes.as_deref(),
        });
    }
    let lineage: [String; 0] = [];
    years
        .into_iter()
        .map(|(year, rows)| {
            let partition = format!("market=US/period={year:04}");
            let batches = [daily_values_batch(&rows).expect("valid values")];
            let manifest = commit_partition(&CommitRequest {
                root: lake,
                dataset: "daily_values",
                partition: &partition,
                batches: &batches,
                schema_version: stock_lake::schema::DAILY_VALUES_V1,
                key_columns: &["value_id"],
                expected_prev,
                writer_id: "us-universe-golden",
                source_revisions: &lineage,
                heartbeat_rows: None,
            })
            .expect("committed values");
            (partition, manifest.generation())
        })
        .collect()
}

/// The gate's reading with a book: a bar of a trade without its official
/// value takes the one observed beside it and knowable at the decision — not
/// one nanosecond before, and not one fetched before the decision but staged
/// within the grace of it (committed after it: a live host had not read it)
/// —, the highest revision so knowable; a bar's own statement stands and is
/// compared, a bar of no trade included.
#[test]
fn a_bar_without_its_official_value_takes_the_one_knowable_beside_it_at_the_decision() {
    let calendar = nyse();
    let detected = date(DETECTED);
    let (_, close) = session(calendar.as_ref(), detected);
    let window =
        stock_strategy::us_universe::session_window(calendar.as_ref(), detected, US_ADV_SESSIONS)
            .expect("window");
    let at = close + 3 * HOUR;

    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar.clone())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    for ticker in ["FILLED", "LATE", "OWN", "STILL"] {
        for (index, day) in window.iter().enumerate() {
            let own = ticker == "OWN" || index != 3;
            let mut fact = gate_bar(calendar.as_ref(), ticker, *day, own.then_some(20_000_000.0));
            if ticker == "STILL" && index == 3 {
                // Nothing traded: the bar's own statement of an official 0.
                fact.values
                    .insert("volume".to_string(), Fixed::new(0, 0).expect("count"));
            }
            let admitted = fact.ingested_at_ns;
            store.admit(&d1, &fact, admitted).expect("admitted");
        }
    }
    let refs = ReferenceBook::from_rows(
        ["FILLED", "LATE", "OWN", "STILL"]
            .iter()
            .map(|ticker| {
                (
                    MarketId::Us,
                    (*ticker).to_string(),
                    ReferenceFact {
                        source: ReferenceSource::NasdaqScreener,
                        as_of: detected,
                        revision: 0,
                        knowable_ns: close + HOUR,
                        sector: None,
                        sector_code: None,
                        market_cap: Some(5.0e9),
                        board: None,
                    },
                )
            })
            .collect(),
    );

    let dir = Temp::new();
    let lake = dir.0.join("lake");
    let mut observed = vec![
        ("FILLED", window[3], 30_000_000, at - 1, 0),
        // Fetched two minutes before the decision, staged one minute before
        // it: committed after it, so knowable only once the grace has run.
        ("LATE", window[3], 30_000_000, at - MINUTE + GRACE, 0),
        // OWN's bars carry their own: 2 % off is over the threshold, 0.25 %
        // is not.
        ("OWN", window[5], 20_400_000, at - HOUR, 0),
        ("OWN", window[6], 20_050_000, at - HOUR, 0),
        // STILL's bar states nothing traded on the session the book values.
        ("STILL", window[3], 5_000_000, at - HOUR, 0),
    ];
    let partitions = commit_values(&lake, calendar.as_ref(), &observed, 0);
    assert_eq!(partitions, [("market=US/period=2026".to_string(), 1)]);
    let mut values = DailyValueBook::from_lake(Some(lake.clone()));
    assert_eq!(values.refresh(&[MarketId::Us]).expect("read"), partitions);
    assert!(
        values.refresh(&[MarketId::Us]).expect("read").is_empty(),
        "nothing moved, nothing read again"
    );
    let reading = |values: &DailyValueBook, ticker: &str, cutoff: i64| {
        judge(
            &store,
            &refs,
            values,
            calendar.as_ref(),
            ticker,
            detected,
            cutoff,
        )
    };

    // Knowable at the decision: the session is official. (19 × 20M + 30M) / 20.
    let filled = reading(&values, "FILLED", at - 1);
    assert_eq!(
        (filled.verdict, filled.adv_usd, filled.unofficial_sessions),
        (UsVerdict::Member, Some(20_500_000.0), 0)
    );
    let read = window_from_store(
        &store,
        &values,
        "FILLED",
        MarketId::Us,
        &window,
        at - 1,
        |_| false,
    );
    assert_eq!(read.side_valued.len(), 1);
    let (session_filled, value) = read.side_valued[0];
    assert_eq!(
        (
            session_filled,
            value.value_raw,
            value.available_at_ns,
            value.knowable_ns,
            value.generation
        ),
        (window[3], 30_000_000, fetched(at - 1), at - 1, 1)
    );
    // One nanosecond before it is knowable, it is not known: never 0, never
    // the proxy — the mean is of the other 19 (19 × 20M / 19).
    let early = reading(&values, "FILLED", at - 2);
    assert_eq!(
        (
            early.verdict,
            early.adv_usd,
            early.unofficial_sessions,
            early.known_sessions()
        ),
        (UsVerdict::Member, Some(20_000_000.0), 1, 19)
    );
    // Without the book, the same.
    assert_eq!(
        reading(&DailyValueBook::default(), "FILLED", at).adv_usd,
        Some(20_000_000.0)
    );
    // Fetched before the decision, staged within the grace of it: not read
    // at it — by the live host, which had not read it, nor by a replay.
    let late = reading(&values, "LATE", at);
    assert!(fetched(at - MINUTE + GRACE) < at);
    assert_eq!(
        (late.adv_usd, late.unofficial_sessions),
        (Some(20_000_000.0), 1)
    );
    assert_eq!(
        reading(&values, "LATE", at - MINUTE + GRACE).adv_usd,
        Some(20_500_000.0)
    );

    // A bar's own value stands; where the book states the session too, the
    // two are compared, not chosen between.
    let own = reading(&values, "OWN", at);
    assert_eq!(
        (own.verdict, own.adv_usd),
        (UsVerdict::Member, Some(20_000_000.0))
    );
    let read = window_from_store(&store, &values, "OWN", MarketId::Us, &window, at, |_| false);
    assert!(read.side_valued.is_empty());
    let mut seen = Disagreements::default();
    for comparison in &read.compared {
        seen.add(comparison);
    }
    assert_eq!((seen.compared, seen.over_threshold), (2, 1));
    let worst = seen.worst.expect("worst");
    assert_eq!(
        (
            worst.instrument_id.as_str(),
            worst.session,
            worst.bar_value,
            worst.book_value
        ),
        ("OWN", window[5], 20_000_000.0, 20_400_000.0)
    );
    // So does a bar's statement that nothing traded: 19 × 20M / 20.
    let still = reading(&values, "STILL", at);
    assert_eq!(
        (still.verdict, still.no_trade_sessions, still.adv_usd),
        (UsVerdict::Member, 1, Some(19_000_000.0))
    );
    let read = window_from_store(&store, &values, "STILL", MarketId::Us, &window, at, |_| {
        false
    });
    assert!(read.side_valued.is_empty());
    assert_eq!(read.compared.len(), 1);
    assert_eq!(read.compared[0].delta(), 1.0);

    // A restatement is read once its generation moved, and taken from the
    // instant it is knowable.
    observed.push(("FILLED", window[3], 40_000_000, at + HOUR, 1));
    let restated = commit_values(&lake, calendar.as_ref(), &observed, 1);
    assert_eq!(values.refresh(&[MarketId::Us]).expect("read"), restated);
    assert_eq!(
        reading(&values, "FILLED", at).adv_usd,
        Some(20_500_000.0),
        "revision 0 until revision 1 is knowable"
    );
    assert_eq!(
        reading(&values, "FILLED", at + HOUR).adv_usd,
        Some(21_000_000.0)
    );
}

/// The `STRATEGY.md` §6 participation ADV (`forecast_inputs::indicator_adv`)
/// reads the same value: a bar of a trade without its reported value takes
/// the one knowable beside it at the instant; before that, `close × volume`
/// stands in, as without a book.
#[test]
fn the_participation_adv_takes_the_official_value_knowable_beside_a_bar_without_one() {
    let calendar = nyse();
    let detected = date(DETECTED);
    let window =
        stock_strategy::us_universe::session_window(calendar.as_ref(), detected, US_ADV_SESSIONS)
            .expect("window");
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar.clone())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    for (index, day) in window.iter().enumerate() {
        let fact = gate_bar(
            calendar.as_ref(),
            "SIDE",
            *day,
            (index != 3 && index != 7).then_some(20_000_000.0),
        );
        let admitted = fact.ingested_at_ns;
        store.admit(&d1, &fact, admitted).expect("admitted");
    }
    // The next morning in New York (EDT, UTC-4): the 20 sessions through
    // the detection's are the baseline.
    let now = date("2026-10-03")
        .and_hms_opt(14, 0, 0)
        .expect("time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("ns");
    let dir = Temp::new();
    let lake = dir.0.join("lake");
    commit_values(
        &lake,
        calendar.as_ref(),
        &[
            ("SIDE", window[3], 40_000_000, now, 0),
            ("SIDE", window[7], 40_000_000, now + 1, 0),
        ],
        0,
    );
    let mut values = DailyValueBook::from_lake(Some(lake));
    values.refresh(&[MarketId::Us]).expect("read");
    let adv = |values: &DailyValueBook, at: i64| {
        indicator_adv(&store, values, "SIDE", MarketId::Us, 4, at)
    };
    // The close $50.50 × 200,000 shares = 10.1M stands in for a session
    // without a value.
    assert_eq!(
        adv(&DailyValueBook::default(), now),
        Some((18.0 * 2.0e7 + 2.0 * 1.01e7) / 20.0)
    );
    assert_eq!(
        adv(&values, now),
        Some((18.0 * 2.0e7 + 4.0e7 + 1.01e7) / 20.0)
    );
    assert_eq!(adv(&values, now + 1), Some((18.0 * 2.0e7 + 8.0e7) / 20.0));
}

/// `(side-valued sessions, daily_values read, latest available_at_ns)` of
/// each evidence row.
type SideRow = (u32, Option<String>, Option<i64>);

fn side_evidence(path: &Path) -> BTreeMap<String, SideRow> {
    use arrow::array::{Array, Int64Array, StringArray, UInt32Array};
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path).expect("evidence"))
        .expect("parquet")
        .build()
        .expect("reader");
    let mut out = BTreeMap::new();
    for batch in reader {
        let batch = batch.expect("batch");
        let column = |name: &str| batch.column_by_name(name).expect(name).clone();
        let ids = column("instrument_id");
        let ids = ids.as_any().downcast_ref::<StringArray>().expect("ids");
        let sessions = column("side_valued_sessions");
        let sessions = sessions
            .as_any()
            .downcast_ref::<UInt32Array>()
            .expect("sessions");
        let read = column("daily_values_read");
        let read = read.as_any().downcast_ref::<StringArray>().expect("read");
        let received = column("daily_values_available_at_ns");
        let received = received
            .as_any()
            .downcast_ref::<Int64Array>()
            .expect("received");
        for row in 0..batch.num_rows() {
            out.insert(
                ids.value(row).to_string(),
                (
                    sessions.value(row),
                    (!read.is_null(row)).then(|| read.value(row).to_string()),
                    (!received.is_null(row)).then(|| received.value(row)),
                ),
            );
        }
    }
    out
}

/// A build reads the values observed beside the bars and knowable at its
/// `known_at` — the same value knowable one nanosecond later is not read —,
/// records in a candidate's evidence the sessions they gave a value, the
/// generation and when they were fetched, and reports where a bar's own value
/// and the book's disagree.
#[test]
fn a_version_takes_the_official_values_knowable_beside_the_bars_at_its_known_at() {
    let world = World::new(None);
    let calendar = nyse();
    let s = &world.sessions;
    let n = s.len();
    let knowable = world.known_at + 1;
    let partitions = commit_values(
        &world.lake,
        calendar.as_ref(),
        &[
            // PROXY's session without a value, knowable one nanosecond after
            // the build's instant (fetched before it).
            ("PROXY", s[n - 15], 50_000_000, knowable, 0),
            // BIG's bars carry their own: 1 % off is over the threshold,
            // 0.2 % is not.
            ("BIG", s[n - 3], 50_500_000, world.known_at - HOUR, 0),
            ("BIG", s[n - 4], 50_100_000, world.known_at - HOUR, 0),
        ],
        0,
    );

    let before = build(&world.request(None)).expect("built");
    assert_eq!(
        (before.counts["MEMBER"], before.counts["NOT_READY"]),
        (5, 1)
    );
    // PROXY's session without a value is not one of its 19.
    assert_eq!(
        evidence_rows(&before.evidence)["PROXY"],
        ("MEMBER".to_string(), Some(5.0e7), 20, 0, 1, 0)
    );
    assert_eq!(before.side_values.partitions, partitions);
    assert_eq!(
        (before.side_values.sessions, before.side_values.candidates),
        (0, 0)
    );
    let seen = &before.side_values.disagreements;
    assert_eq!((seen.compared, seen.over_threshold), (2, 1));
    let worst = seen.worst.as_ref().expect("worst");
    assert_eq!(
        (worst.instrument_id.as_str(), worst.session),
        ("BIG", s[n - 3])
    );

    // Built at the instant it is knowable (into another folder: the version
    // above is never rewritten), PROXY's window is official.
    let after = build(&BuildRequest {
        known_at_ns: knowable,
        out_dir: world.out.join("knowable"),
        ..world.request(None)
    })
    .expect("built");
    assert_eq!((after.counts["MEMBER"], after.counts["NOT_READY"]), (5, 1));
    assert_eq!(
        (after.side_values.sessions, after.side_values.candidates),
        (1, 1)
    );
    let rows = evidence_rows(&after.evidence);
    assert_eq!(
        rows["PROXY"],
        ("MEMBER".to_string(), Some(5.0e7), 20, 0, 0, 0)
    );
    let side = side_evidence(&after.evidence);
    assert_eq!(
        side["PROXY"],
        (
            1,
            Some(format!("market=US/period={:04}@1", s[n - 15].year())),
            Some(fetched(knowable))
        )
    );
    assert_eq!(side["BIG"], (0, None, None));
    let file: Value = serde_json::from_slice(&fs::read(&after.file).expect("file")).expect("json");
    let block = &file["daily_values"];
    assert_eq!(block["dataset"], "daily_values.v1");
    assert_eq!(block["side_valued_sessions"], 1);
    assert_eq!(block["side_valued_candidates"], 1);
    assert_eq!(block["disagreement_threshold"], 0.005);
    assert_eq!(block["disagreements"]["compared"], 2);
    assert_eq!(block["disagreements"]["over_threshold"], 1);
    assert_eq!(block["disagreements"]["worst"]["instrument_id"], "BIG");
    let held: Vec<(String, u64)> = block["partitions"]
        .as_array()
        .expect("partitions")
        .iter()
        .map(|held| {
            (
                held["partition"].as_str().expect("partition").to_string(),
                held["generation"].as_u64().expect("generation"),
            )
        })
        .collect();
    assert_eq!(held, partitions);
}

/// TXSE (otherlisted `F`) quotes under KIS `AMS` for every symbol (probe 2026-10-09), unlike
/// CBOE/BATS which is verified name by name.
#[test]
fn texas_listings_quote_on_ams() {
    use stock_host::us_universe::kis_excd;
    assert_eq!(kis_excd("TXSE", "ET"), Some("AMS"));
    assert_eq!(kis_excd("TXSE", "DDS"), Some("AMS"));
    assert_eq!(kis_excd("ARCA", "XYZ"), None);
}

//! Measurement harness of the runner's daily backfill over a real lake
//! (`composition/lake_daily.rs` `LakeDailyBackfill`): the peak memory of one
//! process that warms a bar store with every market's daily history the way the
//! runner's boot does, and a digest of what the store then holds — so two
//! builds can be compared on the same lake (the memory before / after a change
//! of the backfill, and that the store it leaves is the same bit for bit).
//!
//! It never runs in the ordinary suite (`#[ignore]`) and only reads: the
//! deployed `shadow_config.json` (instruments, benchmarks, lake root, each
//! market's daily history), the boot document it pins, and the lake.
//!
//! | variable | what |
//! |---|---|
//! | `MEASURE_SHADOW_CONFIG` | the deployed `shadow_config.json` |
//! | `MEASURE_TO` | last trading date read (ISO), every market |
//! | `MEASURE_FROM` | optional: first date read (ISO), every market — else each market's `daily_history.from` |
//! | `MEASURE_BOOT` | optional: another boot document |
//! | `MEASURE_CALENDAR` / `MEASURE_CALENDAR_RANGE` | optional: a deploy calendar file (`stockbot_io.jobs.export_calendar`) and its `start..end` — the KR table the boot carries instead (a calendar that reaches further back) |
//!
//! The boot document is re-pinned to this build's session revision (and to
//! the named calendar): it measures the backfill, it is not a deployment.
//! | `MEASURE_D1_DEPTH` / `MEASURE_W1_DEPTH` | store capacities (default 501 / 104 — the S04 grade's US depth) |
//! | `MEASURE_OUT` | optional: file the JSON result is written to |
//! | `MEASURE_MARKETS` | optional: market codes measured, comma separated (`KR`) — else every market |
//!
//! ```text
//! MEASURE_SHADOW_CONFIG=C:/stock/deploy/shadow_config.json MEASURE_TO=2026-10-02 \
//! cargo test --release -p stock-host --test lake_daily_measure -- --ignored --nocapture
//! ```
//!
//! Per market it also records the rows read off the calendar's regular open
//! (by session date) and what the one-bar-per-session rule dropped.
//!
//! The digest covers, per instrument of the universe in id order and per lane
//! (`D1`, `W1`): every completed bar (label, prices, scale, volume, turnover)
//! with its provenance (clocks, revision, quality, cut flag), the lane's
//! generation; then the store's revision log.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use chrono::NaiveDate;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_host::composition::lake_daily::{DailyHistory, LakeDailyBackfill};
use stock_host::composition::{
    BarStore, BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput,
    session_revision,
};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::config::digest;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn hex(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// (peak working set, peak private commit), MiB.
#[cfg(windows)]
fn peaks_mib() -> (f64, f64) {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).expect("size"),
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };
    // SAFETY: the pseudo handle of the current process needs no closing, and
    // `counters` is a correctly sized, writable PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, counters.cb) };
    assert!(ok != 0, "GetProcessMemoryInfo failed");
    let mib = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    (
        mib(counters.PeakWorkingSetSize),
        mib(counters.PeakPagefileUsage),
    )
}

#[cfg(not(windows))]
fn peaks_mib() -> (f64, f64) {
    (f64::NAN, f64::NAN)
}

fn store_digest(store: &BarStore, universe: &BTreeSet<String>) -> (String, usize, usize) {
    let mut digest = Sha256::new();
    let (mut daily, mut weekly) = (0, 0);
    for instrument in universe {
        for timeframe in [Timeframe::D1, Timeframe::W1] {
            digest.update(format!("{instrument}|{}|", timeframe.code()).as_bytes());
            for held in store.completed(instrument, timeframe) {
                let bar = held.bar;
                let meta = held.provenance;
                digest.update(
                    format!(
                        "{}:{}:{}:{}:{}:{}:{}:{:?}|{}:{}:{}:{}:{}:{}\n",
                        bar.ts_ns(),
                        bar.open().raw(),
                        bar.high().raw(),
                        bar.low().raw(),
                        bar.close().raw(),
                        bar.price_scale(),
                        bar.volume(),
                        bar.turnover(),
                        meta.occurred_at_ns,
                        meta.available_at_ns,
                        meta.ingested_at_ns,
                        meta.revision,
                        meta.quality.code(),
                        meta.session_truncated,
                    )
                    .as_bytes(),
                );
                if timeframe == Timeframe::D1 {
                    daily += 1;
                } else {
                    weekly += 1;
                }
            }
            digest.update(format!("gen={}\n", store.generation(instrument, timeframe)).as_bytes());
        }
    }
    for record in store.revisions() {
        digest.update(format!("{record:?}\n").as_bytes());
    }
    let hex: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (hex, daily, weekly)
}

#[test]
#[ignore = "reads a real deployment and lake; see the module doc"]
fn measure_daily_backfill() {
    let config_path = PathBuf::from(env("MEASURE_SHADOW_CONFIG").expect("MEASURE_SHADOW_CONFIG"));
    let to: NaiveDate = env("MEASURE_TO")
        .expect("MEASURE_TO")
        .parse()
        .expect("MEASURE_TO is an ISO date");
    let from_override: Option<NaiveDate> =
        env("MEASURE_FROM").map(|text| text.parse().expect("MEASURE_FROM is an ISO date"));
    let d1_depth: usize = env("MEASURE_D1_DEPTH").map_or(501, |t| t.parse().expect("depth"));
    let w1_depth: usize = env("MEASURE_W1_DEPTH").map_or(104, |t| t.parse().expect("depth"));

    let document: Value =
        serde_json::from_slice(&std::fs::read(&config_path).expect("shadow config")).expect("json");
    let (boot_bytes, boot_sha) = match env("MEASURE_BOOT") {
        Some(path) => {
            let bytes = std::fs::read(&path).expect("boot override");
            let sha = hex(&bytes);
            (bytes, sha)
        }
        None => {
            let path = document["boot"]["path"].as_str().expect("boot.path");
            (
                std::fs::read(path).expect("boot document"),
                document["boot"]["sha256"]
                    .as_str()
                    .expect("boot.sha256")
                    .to_owned(),
            )
        }
    };
    // The deployed boot was pinned by the build that wrote it: re-pin it to
    // this build's session revision, and to another calendar file when one
    // is named — a measurement, not a deployment.
    let _ = boot_sha;
    let mut doc: BootDocument = serde_json::from_slice(&boot_bytes).expect("boot document");
    if let Some(path) = env("MEASURE_CALENDAR") {
        let file: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("calendar file")).expect("json");
        let range = env("MEASURE_CALENDAR_RANGE").expect("MEASURE_CALENDAR_RANGE start..end");
        let (start, end) = range.split_once("..").expect("start..end");
        let day = |text: &str| -> NaiveDate { text.parse().expect("calendar date") };
        doc.calendar = CalendarInput {
            kr: KrCalendarInput {
                session_hours: serde_json::from_value(
                    file.get("kr_session_hours").cloned().unwrap_or(json!({})),
                )
                .expect("session hours"),
                provisional_days: serde_json::from_value(
                    file.get("kr_provisional_days")
                        .cloned()
                        .unwrap_or(json!([])),
                )
                .expect("provisional days"),
                revision: format!("measure:{path}"),
                start: day(start),
                end: day(end),
                open_days: file["kr"]
                    .as_array()
                    .expect("kr")
                    .iter()
                    .map(|d| day(d.as_str().expect("date")))
                    .collect(),
            },
            us_revision: format!("measure-nyse:{range}"),
            us: None,
        };
        doc.runtime.calendar_hash = digest(&serde_json::to_vec(&doc.calendar).expect("calendar"));
    }
    doc.runtime.session_revision = session_revision();
    let bytes = serde_json::to_vec(&doc).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot loads");
    let lake_root = PathBuf::from(document["lake_root"].as_str().expect("lake_root"));
    let benchmarks: Vec<(String, String)> = document["runner"]["derivations"]["benchmarks"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|b| {
                    (
                        b["market"].as_str().expect("market").to_owned(),
                        b["instrument_id"].as_str().expect("id").to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let mut store = BarStore::default();
    for history in document["runner"]["daily_history"]
        .as_array()
        .expect("daily_history")
    {
        let market =
            MarketId::from_code(history["market"].as_str().expect("market")).expect("market code");
        store = store
            .with_calendar(boot.calendar_handle(market))
            .expect("calendar");
    }
    store = store
        .with_capacity(Timeframe::D1, d1_depth)
        .expect("D1 capacity")
        .with_capacity(Timeframe::W1, w1_depth)
        .expect("W1 capacity");

    let started = Instant::now();
    let until_ns = chrono::Utc::now()
        .timestamp_nanos_opt()
        .expect("now in range");
    let mut markets = Vec::new();
    let mut everything = BTreeSet::new();
    for history in document["runner"]["daily_history"]
        .as_array()
        .expect("daily_history")
    {
        let code = history["market"].as_str().expect("market");
        if env("MEASURE_MARKETS").is_some_and(|only| !only.split(',').any(|m| m.trim() == code)) {
            continue;
        }
        let market = MarketId::from_code(code).expect("market code");
        let mut instruments: BTreeSet<String> = document["instruments"]
            .as_array()
            .expect("instruments")
            .iter()
            .filter(|i| i["venue_symbol"]["market"].as_str() == Some(code))
            .map(|i| i["instrument_id"].as_str().expect("id").to_owned())
            .collect();
        instruments.extend(
            benchmarks
                .iter()
                .filter(|(m, _)| m == code)
                .map(|(_, id)| id.clone()),
        );
        let from = from_override.unwrap_or_else(|| {
            history["from"]
                .as_str()
                .expect("from")
                .parse()
                .expect("from date")
        });
        let ingest = match history["ingest"].as_str().expect("ingest") {
            "GENERATION_COMMIT" => IngestClock::GenerationCommit,
            "ROW" => IngestClock::Row,
            other => panic!("ingest clock {other}"),
        };
        let backfill = LakeDailyBackfill::new(
            &boot,
            DailyHistory {
                root: lake_root.clone(),
                market,
                route: history["route"].as_str().expect("route").to_owned(),
                provider: ProviderId::new(history["provider"].as_str().expect("provider"))
                    .expect("provider"),
                ingest,
                instruments: instruments.clone(),
                from,
                to,
            },
        )
        .expect("backfill");
        let one = Instant::now();
        let report = backfill
            .backfill(&mut store, until_ns)
            .expect("backfill runs");
        markets.push(json!({
            "market": code,
            "from": from.to_string(),
            "to": to.to_string(),
            "instruments": instruments.len(),
            "daily": report.daily,
            "weekly": report.weekly,
            "deferred": report.deferred,
            "partitions": report.partitions.len(),
            "restated": report.restated,
            "off_open_rows": report.off_open.rows,
            "off_open_by_day": report
                .off_open
                .by_day
                .iter()
                .map(|(day, n)| (day.to_string(), json!(n)))
                .collect::<serde_json::Map<String, Value>>(),
            "d1_sessions": report.sessions.summary(),
            "seconds": one.elapsed().as_secs_f64(),
        }));
        everything.extend(instruments);
    }
    let seconds = started.elapsed().as_secs_f64();
    let (peak_ws, peak_commit) = peaks_mib();
    let (digest, held_daily, held_weekly) = store_digest(&store, &everything);
    let result = json!({
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "d1_depth": d1_depth,
        "w1_depth": w1_depth,
        "markets": markets,
        "seconds": seconds,
        "peak_working_set_mib": peak_ws,
        "peak_private_commit_mib": peak_commit,
        "store_digest": digest,
        "held_daily": held_daily,
        "held_weekly": held_weekly,
    });
    println!("{result}");
    if let Some(out) = env("MEASURE_OUT") {
        let mut file = std::fs::File::create(out).expect("out file");
        writeln!(file, "{result}").expect("write");
    }
}

/// F2 (lead 2026-10-11): the quality of the US daily lanes the runner's daily facts
/// inherit — ATR, the breakout detectors and the zones take the worst quality of the
/// lane they read (`derive.rs`) — per instrument of `MEASURE_INSTRUMENTS` (a file, one
/// id a line) the deployed US universe holds, warmed by the runner's own backfill
/// (`LakeDailyBackfill`, the deployed `daily_history`) — run on two builds, the same
/// lake, to compare a change of the quality rule. Per instrument: the stored D1
/// lane's worst quality (an upper bound of the window a fact reads after the price
/// view's last cut), how many of its bars are `DEGRADED`, `ATR(14)` over it and a digest
/// of the bars' values (prices, scale, volume, turnover — never the quality), which
/// shows the values unchanged between the builds.
///
/// ```text
/// MEASURE_SHADOW_CONFIG=C:/stock/deploy/shadow_config.json MEASURE_TO=2026-10-09 \
/// MEASURE_INSTRUMENTS=<file> MEASURE_OUT=<json> \
/// cargo test -p stock-host --test lake_daily_measure measure_daily_lane_quality -- --ignored --nocapture
/// ```
#[test]
#[ignore = "reads a real deployment and lake; see the module doc"]
fn measure_daily_lane_quality() {
    let config_path = PathBuf::from(env("MEASURE_SHADOW_CONFIG").expect("MEASURE_SHADOW_CONFIG"));
    let to: NaiveDate = env("MEASURE_TO")
        .expect("MEASURE_TO")
        .parse()
        .expect("MEASURE_TO is an ISO date");
    let wanted: BTreeSet<String> =
        std::fs::read_to_string(env("MEASURE_INSTRUMENTS").expect("MEASURE_INSTRUMENTS"))
            .expect("instrument file")
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
    let document: Value =
        serde_json::from_slice(&std::fs::read(&config_path).expect("shadow config")).expect("json");
    let path = document["boot"]["path"].as_str().expect("boot.path");
    let mut doc: BootDocument =
        serde_json::from_slice(&std::fs::read(path).expect("boot document")).expect("boot");
    doc.runtime.session_revision = session_revision();
    let bytes = serde_json::to_vec(&doc).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot loads");
    let lake_root = PathBuf::from(document["lake_root"].as_str().expect("lake_root"));
    let history = document["runner"]["daily_history"]
        .as_array()
        .expect("daily_history")
        .iter()
        .find(|h| h["market"].as_str() == Some("US"))
        .expect("the US daily history");
    let universe: BTreeSet<String> = document["instruments"]
        .as_array()
        .expect("instruments")
        .iter()
        .filter(|i| i["venue_symbol"]["market"].as_str() == Some("US"))
        .map(|i| i["instrument_id"].as_str().expect("id").to_owned())
        .filter(|id| wanted.contains(id))
        .collect();
    let mut store = BarStore::default()
        .with_calendar(boot.calendar_handle(MarketId::Us))
        .expect("calendar")
        .with_capacity(Timeframe::D1, 501)
        .expect("D1 capacity")
        .with_capacity(Timeframe::W1, 104)
        .expect("W1 capacity");
    let ingest = match history["ingest"].as_str().expect("ingest") {
        "GENERATION_COMMIT" => IngestClock::GenerationCommit,
        "ROW" => IngestClock::Row,
        other => panic!("ingest clock {other}"),
    };
    let backfill = LakeDailyBackfill::new(
        &boot,
        DailyHistory {
            root: lake_root,
            market: MarketId::Us,
            route: history["route"].as_str().expect("route").to_owned(),
            provider: ProviderId::new(history["provider"].as_str().expect("provider"))
                .expect("provider"),
            ingest,
            instruments: universe.clone(),
            from: history["from"]
                .as_str()
                .expect("from")
                .parse()
                .expect("from date"),
            to,
        },
    )
    .expect("backfill");
    let until_ns = chrono::Utc::now()
        .timestamp_nanos_opt()
        .expect("now in range");
    backfill
        .backfill(&mut store, until_ns)
        .expect("backfill runs");
    let mut rows = Vec::new();
    for id in &universe {
        let held: Vec<_> = store.completed(id, Timeframe::D1).collect();
        if held.is_empty() {
            rows.push(json!({ "instrument": id, "bars": 0 }));
            continue;
        }
        let quality = store
            .input_window(id, Timeframe::D1, 0..held.len())
            .map(|window| window.quality.code().to_owned());
        let degraded = held
            .iter()
            .filter(|bar| bar.provenance.quality == stock_domain::quality::Quality::Degraded)
            .count();
        let bars: Vec<stock_data::bar::Bar> = held.iter().map(|bar| *bar.bar).collect();
        let atr = stock_data::indicators::wilder_atr(&bars, 14)
            .ok()
            .flatten()
            .map(|atr| format!("{atr:?}"));
        let mut values = String::new();
        for bar in &bars {
            values.push_str(&format!(
                "{}|{}|{}|{}|{}|{}|{}|{:?};",
                bar.ts_ns(),
                bar.open().raw(),
                bar.high().raw(),
                bar.low().raw(),
                bar.close().raw(),
                bar.price_scale(),
                bar.volume(),
                bar.turnover()
            ));
        }
        rows.push(json!({
            "instrument": id,
            "bars": bars.len(),
            "lane_quality": quality,
            "degraded_bars": degraded,
            "atr14": atr,
            "values_sha256": hex(values.as_bytes()),
        }));
    }
    let healthy = rows
        .iter()
        .filter(|row| row["lane_quality"] == "HEALTHY")
        .count();
    let result = json!({
        "to": to.to_string(),
        "wanted": wanted.len(),
        "in_universe": universe.len(),
        "lanes_healthy": healthy,
        "instruments": rows,
    });
    println!(
        "MEASURE wanted {} in_universe {} lanes_healthy {}",
        wanted.len(),
        universe.len(),
        healthy
    );
    if let Some(out) = env("MEASURE_OUT") {
        std::fs::write(&out, serde_json::to_vec_pretty(&result).expect("json")).expect("out");
    }
}

/// F2 B (lead 2026-10-11): the price-basis view's closes of the US daily lanes of
/// `MEASURE_INSTRUMENTS`, as the runner reads them (`PriceBasisBook` over the deployed
/// lake root, the store warmed by the runner's own backfill) — run on two builds to
/// show what a change of the basis rule moves. Per instrument: `[date, view close,
/// stored close]` of every bar and the view's factor revision.
///
/// ```text
/// MEASURE_SHADOW_CONFIG=C:/stock/deploy/shadow_config.json MEASURE_TO=2026-10-09 \
/// MEASURE_INSTRUMENTS=<file> MEASURE_OUT=<json> \
/// cargo test -p stock-host --test lake_daily_measure measure_view_closes -- --ignored --nocapture
/// ```
#[test]
#[ignore = "reads a real deployment and lake; see the module doc"]
fn measure_view_closes() {
    let config_path = PathBuf::from(env("MEASURE_SHADOW_CONFIG").expect("MEASURE_SHADOW_CONFIG"));
    let to: NaiveDate = env("MEASURE_TO")
        .expect("MEASURE_TO")
        .parse()
        .expect("MEASURE_TO is an ISO date");
    let wanted: BTreeSet<String> =
        std::fs::read_to_string(env("MEASURE_INSTRUMENTS").expect("MEASURE_INSTRUMENTS"))
            .expect("instrument file")
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
    let document: Value =
        serde_json::from_slice(&std::fs::read(&config_path).expect("shadow config")).expect("json");
    let path = document["boot"]["path"].as_str().expect("boot.path");
    let mut doc: BootDocument =
        serde_json::from_slice(&std::fs::read(path).expect("boot document")).expect("boot");
    doc.runtime.session_revision = session_revision();
    let bytes = serde_json::to_vec(&doc).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot loads");
    let lake_root = PathBuf::from(document["lake_root"].as_str().expect("lake_root"));
    let history = document["runner"]["daily_history"]
        .as_array()
        .expect("daily_history")
        .iter()
        .find(|h| h["market"].as_str() == Some("US"))
        .expect("the US daily history");
    let instruments: BTreeSet<String> = wanted.clone();
    let mut store = BarStore::default()
        .with_calendar(boot.calendar_handle(MarketId::Us))
        .expect("calendar")
        .with_capacity(Timeframe::D1, 501)
        .expect("D1 capacity")
        .with_capacity(Timeframe::W1, 104)
        .expect("W1 capacity");
    let ingest = match history["ingest"].as_str().expect("ingest") {
        "GENERATION_COMMIT" => IngestClock::GenerationCommit,
        "ROW" => IngestClock::Row,
        other => panic!("ingest clock {other}"),
    };
    let backfill = LakeDailyBackfill::new(
        &boot,
        DailyHistory {
            root: lake_root.clone(),
            market: MarketId::Us,
            route: history["route"].as_str().expect("route").to_owned(),
            provider: ProviderId::new(history["provider"].as_str().expect("provider"))
                .expect("provider"),
            ingest,
            instruments: instruments.clone(),
            from: history["from"]
                .as_str()
                .expect("from")
                .parse()
                .expect("from date"),
            to,
        },
    )
    .expect("backfill");
    let now_ns = chrono::Utc::now()
        .timestamp_nanos_opt()
        .expect("now in range");
    backfill
        .backfill(&mut store, now_ns)
        .expect("backfill runs");
    let mut book = stock_host::composition::derive_basis::PriceBasisBook::from_lake(lake_root);
    book.refresh(&[MarketId::Us], now_ns)
        .expect("the price basis reads");
    let calendar = boot.calendar_handle(MarketId::Us);
    let mut rows = Vec::new();
    for id in &instruments {
        let lane: Vec<stock_data::bar::Bar> = store
            .completed(id, Timeframe::D1)
            .map(|bar| *bar.bar)
            .collect();
        if lane.is_empty() {
            continue;
        }
        let series = book.series(MarketId::Us, id, &lane, Some(calendar.as_ref()), now_ns);
        let closes: Vec<Value> = lane
            .iter()
            .zip(&series.bars)
            .map(|(stored, view)| {
                json!([
                    stock_analysis::price_basis::bar_date(MarketId::Us, stored.ts_ns()),
                    view.close().raw(),
                    stored.close().raw()
                ])
            })
            .collect();
        rows.push(json!({
            "instrument": id,
            "factor_revision": series.factor_revision,
            "after_last_cut": series.after_last_cut,
            "closes": closes,
        }));
    }
    println!("MEASURE views {}", rows.len());
    if let Some(out) = env("MEASURE_OUT") {
        std::fs::write(
            &out,
            serde_json::to_vec(&json!({ "instruments": rows })).expect("json"),
        )
        .expect("out");
    }
}

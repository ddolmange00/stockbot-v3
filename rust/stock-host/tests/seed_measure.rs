//! DESK-1101 P3-4 measurement: a day of prints through common truth the way the boot's seed
//! takes them (`Runner::seed_today`: each receipt second's inputs enqueued at their instant, one
//! drain a second), over a board shaped like the deployed one (KR bars at 5-minute freshness on
//! the event clock, a slow KR route and a US board that does not age in the KR session). It
//! times the enqueues and the drains and states the common truth it ends with
//! (`RuntimeComposition::decision_fingerprint`), so the freshness walk coalesced and the walk of
//! every lane at every new instant can be compared on the same stream.
//!
//! Never in the ordinary suite (`#[ignore]`); `--release` for times that mean anything:
//!
//! ```text
//! cargo test --release -p stock-host --test seed_measure -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use chrono::DateTime;
use serde_json::{Value, json};
use stock_domain::{
    exec_mode::ExecutionMode as Mode, market::MarketId as Market, numeric::Fixed, quality::Quality,
    time::Clock,
};
use stock_host::{composition::*, service::Time};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
/// KR instruments printing, and the US board's instruments.
const KR_BOARD: usize = 2_500;
const US_BOARD: usize = 2_500;

fn start() -> i64 {
    // 2026-09-22 09:00:00 KST.
    DateTime::parse_from_rfc3339("2026-09-22T00:00:00Z")
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

fn at(offset: i64) -> Time {
    Time {
        unix_ns: start() + offset,
        monotonic_ns: offset + 3_600 * NS,
    }
}

fn document() -> BootDocument {
    let route = |id: &str, primary: &str, fallback: Vec<&str>| {
        json!({
            "capability":id,"primary":primary,"fallback":fallback,"semantic_equivalence":"EXACT",
            "timestamp_semantics":"exchange_event_time","revision_policy":"append_revision","unit":"KRW",
            "class":"NEW_ENTRY","budget_priority":"REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec":100,"concurrent":10,"daily_quota":100000,"monthly_quota":1000000,
        "monthly_cost_cap":{"raw":0,"scale":0},"cost_per_request":{"raw":0,"scale":0}});
    let registry = json!({"route":[route("kr-bars","KIS_WS",vec!["KIS_REST"]),route("kr-sector","SEC_EDGAR",vec![]),
        route("us-bars","US_FEED",vec![])],"budget":{"KIS_WS":budget,"KIS_REST":budget,"SEC_EDGAR":budget,"US_FEED":budget}});
    let row = json!({"auth":"KEYED","hysteresis_n":2,"requires_resync":true});
    let profile = json!({"provider":{"KIS_WS":row,"KIS_REST":row,"SEC_EDGAR":row,"US_FEED":row}});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-measure-v1".into(),
            start: "2026-01-01".parse().unwrap(),
            end: "2026-12-31".parse().unwrap(),
            open_days: BTreeSet::from([
                "2026-09-21".parse().unwrap(),
                "2026-09-22".parse().unwrap(),
                "2026-09-23".parse().unwrap(),
            ]),
        },
        us_revision: "nyse-measure-v1".into(),
        us: None,
    };
    let binding = |route: &str, capability: &str, market, freshness_ns| CapabilityBinding {
        route: route.into(),
        capability: capability.into(),
        market,
        freshness_ns,
        freshness_clock: Clock::Event,
        conflict_tolerance: Fixed::new(0, 0).unwrap(),
    };
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: Mode::LiveDryRun,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .unwrap()
                .config_hash()
                .unwrap(),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).unwrap()),
            calendar_hash: digest(&serde_json::to_vec(&calendar).unwrap()),
            session_revision: session_revision(),
            bindings: vec![
                binding("kr-bars", "OHLCV.S1", Market::Kr, 300 * NS),
                binding("kr-sector", "SECTOR_RS.MAP", Market::Kr, 35_100 * NS),
                binding("us-bars", "OHLCV.S1", Market::Us, 300 * NS),
            ],
            common_required: vec!["kr-bars".into()],
            queue_capacity: 1_024,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}

fn fact(
    route: &str,
    source: &str,
    market: Market,
    instrument: &str,
    t: i64,
    price: i64,
) -> NormalizedFact {
    NormalizedFact {
        provider: ProviderId::new(source).unwrap(),
        route: route.into(),
        instrument: instrument.into(),
        market,
        occurred_at_ns: start() + t,
        available_at_ns: start() + t,
        ingested_at_ns: start() + t,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([("close".into(), Fixed::new(price, 0).unwrap())]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The day's KR prints by receipt second: instrument `k` prints every 40–400 s with a pause
/// past the freshness every few prints (illiquid names go stale and come back, as the board's
/// do), 09:00:01–15:20.
fn day_of_prints() -> BTreeMap<i64, Vec<(usize, i64)>> {
    let mut by_second: BTreeMap<i64, Vec<(usize, i64)>> = BTreeMap::new();
    for k in 0..KR_BOARD {
        let k64 = i64::try_from(k).unwrap();
        let mut t = (1 + k64 % 60) * NS;
        let mut n = 0i64;
        while t < 22_800 * NS {
            by_second.entry(t).or_default().push((k, 10_000 + n % 41));
            n += 1;
            t += (40 + (n * 31 + k64 * 17) % 361) * NS;
            if n % (5 + k64 % 7) == 0 {
                t += (300 + (k64 * 13) % 600) * NS;
            }
        }
    }
    by_second
}

/// The boards before the open: every KR instrument's slow route and every US instrument's bars,
/// each healthy (two observations), the second one at 08:59.
fn warmed() -> RuntimeComposition {
    let bytes = serde_json::to_vec(&document()).unwrap();
    let boot = BootInputs::load(&bytes, &digest(&bytes)).unwrap();
    let mut rt = RuntimeComposition::new(boot, at(-120 * NS)).unwrap();
    for (offset, price) in [(-90 * NS, 1), (-60 * NS, 2)] {
        for k in 0..KR_BOARD {
            let id = format!("KRX:{:06}", 100_000 + k);
            rt.enqueue(
                fact("kr-sector", "SEC_EDGAR", Market::Kr, &id, offset, price),
                at(offset),
            )
            .unwrap();
            if k % 1_000 == 999 {
                rt.drain(at(offset)).unwrap();
            }
        }
        for k in 0..US_BOARD {
            let id = format!("NYSE:U{k:05}");
            rt.enqueue(
                fact("us-bars", "US_FEED", Market::Us, &id, offset, price),
                at(offset),
            )
            .unwrap();
            if k % 1_000 == 999 {
                rt.drain(at(offset)).unwrap();
            }
        }
        rt.drain(at(offset)).unwrap();
    }
    rt
}

/// One pass of the day: the enqueues and the drains timed apart.
fn pass(
    day: &BTreeMap<i64, Vec<(usize, i64)>>,
    names: &[String],
    label: &str,
) -> (Value, RuntimeComposition) {
    let mut rt = warmed();
    let (mut enqueue_ns, mut drain_ns, mut views) = (0u128, 0u128, 0usize);
    // The host step's readiness at every second (`loop.host_step`), and what it stated.
    let (mut ready_ns, mut ready_seen) = (0u128, Vec::new());
    // Every drained view's semantic fingerprint, in order, hashed outside the timed parts: two
    // builds that drain the same views state the same digest.
    let mut seen = Vec::new();
    for (t, prints) in day {
        let part = Instant::now();
        for (k, close) in prints {
            let source = if close % 7 == 0 { "KIS_REST" } else { "KIS_WS" };
            let admitted = rt
                .enqueue(
                    fact("kr-bars", source, Market::Kr, &names[*k], *t, *close),
                    at(*t),
                )
                .unwrap();
            assert!(matches!(admitted, Admission::Queued));
        }
        enqueue_ns += part.elapsed().as_nanos();
        let part = Instant::now();
        let drained = rt.drain(at(*t)).unwrap();
        drain_ns += part.elapsed().as_nanos();
        let part = Instant::now();
        let ready = rt.readiness(at(*t)).unwrap();
        ready_ns += part.elapsed().as_nanos();
        ready_seen.extend_from_slice(format!("{ready:?}").as_bytes());
        views += drained.len();
        for view in &drained {
            seen.extend_from_slice(view.semantic_fingerprint().unwrap().as_bytes());
        }
    }
    let line = json!({
        "event": "P3_4_SEED_MEASURE",
        "label": label,
        "seconds": day.len(),
        "inputs": day.values().map(Vec::len).sum::<usize>(),
        "views": views,
        "enqueue_ms": enqueue_ns / 1_000_000,
        "drain_ms": drain_ns / 1_000_000,
        "total_ms": (enqueue_ns + drain_ns) / 1_000_000,
        "views_digest": digest(&seen),
        "readiness_ms": ready_ns / 1_000_000,
        "readiness_digest": digest(&ready_seen),
    });
    (line, rt)
}

#[test]
#[ignore = "measurement: run with --release -- --ignored --nocapture"]
fn a_day_of_prints_through_common_truth() {
    let day = day_of_prints();
    let names: Vec<String> = (0..KR_BOARD)
        .map(|k| format!("KRX:{:06}", 100_000 + k))
        .collect();
    // P3-4 HEAD ONLY BEGIN
    set_sweep_coalesce(false);
    let (mut walked, walked_rt) = pass(&day, &names, "walk every lane at every new instant");
    set_sweep_coalesce(true);
    walked["sweeps_full_skipped"] = json!(walked_rt.sweep_counts());
    eprintln!("{walked}");
    let (mut coalesced, coalesced_rt) = pass(&day, &names, "coalesced walk");
    coalesced["sweeps_full_skipped"] = json!(coalesced_rt.sweep_counts());
    eprintln!("{coalesced}");
    assert_eq!(
        walked_rt.decision_fingerprint().unwrap(),
        coalesced_rt.decision_fingerprint().unwrap()
    );
    assert_eq!(walked["views"], coalesced["views"]);
    assert_eq!(walked["views_digest"], coalesced["views_digest"]);
    assert_eq!(walked["readiness_digest"], coalesced["readiness_digest"]);
    // P3-4 HEAD ONLY END
    let (line, _) = pass(&day, &names, "this build");
    eprintln!("{line}");
}

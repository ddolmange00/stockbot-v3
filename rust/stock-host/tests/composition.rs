use std::collections::{BTreeMap, BTreeSet};

use chrono::DateTime;
use serde_json::json;
use stock_domain::{
    exec_mode::ExecutionMode as Mode, market::MarketId as Market, numeric::Fixed, quality::Quality,
};
use stock_host::{composition::*, service::Time};
use stock_provider::orchestrator::{
    fault_profile::FaultKind,
    registry::{ProviderId, ProviderRegistry},
};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
fn instant(s: &str) -> i64 {
    DateTime::parse_from_rfc3339(s)
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}
fn start() -> i64 {
    instant("2026-09-22T01:00:00Z")
}
fn now(offset: i64) -> Time {
    Time {
        unix_ns: start() + offset,
        monotonic_ns: offset,
    }
}
fn provider(s: &str) -> ProviderId {
    ProviderId::new(s).unwrap()
}

fn document(mode: Mode) -> BootDocument {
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
            revision: "kr-fixture-v1".into(),
            start: "2026-01-01".parse().unwrap(),
            end: "2026-12-31".parse().unwrap(),
            open_days: BTreeSet::from([
                "2026-09-22".parse().unwrap(),
                "2026-09-23".parse().unwrap(),
            ]),
        },
        us_revision: "nyse-fixture-v1".into(),
    };
    let binding = |route: &str, capability: &str, market| CapabilityBinding {
        route: route.into(),
        capability: capability.into(),
        market,
        freshness_ns: 10 * NS,
        conflict_tolerance: Fixed::new(0, 0).unwrap(),
    };
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .unwrap()
                .config_hash()
                .unwrap(),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).unwrap()),
            calendar_hash: digest(&serde_json::to_vec(&calendar).unwrap()),
            session_revision: session_revision(),
            bindings: vec![
                binding("kr-bars", "OHLCV.S1", Market::Kr),
                binding("kr-sector", "SECTOR_RS.MAP", Market::Kr),
                binding("us-bars", "OHLCV.S1", Market::Us),
            ],
            common_required: vec!["kr-bars".into()],
            queue_capacity: 4,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}
fn boot(doc: &BootDocument) -> BootInputs {
    let bytes = serde_json::to_vec(doc).unwrap();
    BootInputs::load(&bytes, &digest(&bytes)).unwrap()
}
fn runtime() -> RuntimeComposition {
    RuntimeComposition::new(boot(&document(Mode::LiveDryRun)), now(0)).unwrap()
}
fn fact(route: &str, source: &str, t: i64, price: i64) -> NormalizedFact {
    NormalizedFact {
        provider: provider(source),
        route: route.into(),
        instrument: "KRX:005930".into(),
        market: Market::Kr,
        occurred_at_ns: start() + t,
        available_at_ns: start() + t,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([("close".into(), Fixed::new(price, 0).unwrap())]),
    }
}
fn send(rt: &mut RuntimeComposition, f: NormalizedFact, t: i64) {
    assert!(matches!(rt.enqueue(f, now(t)).unwrap(), Admission::Queued));
    rt.drain(now(t)).unwrap();
}
fn quality(rt: &RuntimeComposition, id: &str, t: i64) -> Quality {
    rt.view(Market::Kr, "KRX:005930", 0, start() + t)
        .unwrap()
        .capabilities[&CapabilityId(id.into())]
        .quality
}

#[test]
fn boot_requires_exact_complete_pins_and_known_capabilities() {
    let doc = document(Mode::LiveDryRun);
    let bytes = serde_json::to_vec(&doc).unwrap();
    assert!(BootInputs::load(&bytes, &"0".repeat(64)).is_err());
    for field in [
        "provider_registry_hash",
        "fault_profile_hash",
        "calendar_hash",
        "session_revision",
        "bindings",
        "clock_tolerance_ns",
    ] {
        let mut value = serde_json::to_value(&doc).unwrap();
        value["runtime"].as_object_mut().unwrap().remove(field);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(
            BootInputs::load(&bytes, &digest(&bytes)).is_err(),
            "{field}"
        );
    }
    for replacement in [
        json!({"unexpected":true}),
        json!("LIMITED_LIVE"),
        json!("PRODUCTION_LIVE"),
    ] {
        let mut value = serde_json::to_value(&doc).unwrap();
        value["runtime"]["mode"] = replacement;
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(BootInputs::load(&bytes, &digest(&bytes)).is_err());
    }
    let mut unknown = doc.clone();
    unknown.runtime.bindings[0].capability = "MADE_UP".into();
    let bytes = serde_json::to_vec(&unknown).unwrap();
    assert!(BootInputs::load(&bytes, &digest(&bytes)).is_err());
    let mut bad_pin = doc.clone();
    bad_pin.runtime.session_revision = "a".repeat(64);
    let bytes = serde_json::to_vec(&bad_pin).unwrap();
    assert!(BootInputs::load(&bytes, &digest(&bytes)).is_err());
    assert_eq!(boot(&doc).config(), &doc.runtime);
}

#[test]
fn health_freshness_conflict_and_recovery_are_capability_scoped() {
    let mut rt = runtime();
    for t in [1, 2] {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
        send(&mut rt, fact("kr-sector", "SEC_EDGAR", t, 1), t);
    }
    assert_eq!(quality(&rt, "OHLCV.S1", 2), Quality::Healthy);
    rt.provider_fault(&provider("SEC_EDGAR"), FaultKind::Timeout, now(3))
        .unwrap();
    assert_eq!(quality(&rt, "OHLCV.S1", 3), Quality::Healthy);
    assert_ne!(quality(&rt, "SECTOR_RS.MAP", 3), Quality::Healthy);
    send(&mut rt, fact("kr-sector", "SEC_EDGAR", 4, 1), 4);
    assert_ne!(quality(&rt, "SECTOR_RS.MAP", 4), Quality::Healthy);
    send(&mut rt, fact("kr-sector", "SEC_EDGAR", 5, 1), 5);
    assert_eq!(quality(&rt, "SECTOR_RS.MAP", 5), Quality::Healthy);
    // Fresh primary/fallback observations for the identical revision disagree.
    send(&mut rt, fact("kr-bars", "KIS_REST", 6, 100), 6);
    send(&mut rt, fact("kr-bars", "KIS_REST", 7, 101), 7);
    send(&mut rt, fact("kr-bars", "KIS_WS", 7, 100), 7);
    assert_eq!(quality(&rt, "OHLCV.S1", 7), Quality::Conflicted);
    send(&mut rt, fact("kr-bars", "KIS_WS", 8, 100), 8);
    assert_eq!(quality(&rt, "OHLCV.S1", 8), Quality::Conflicted);
    rt.tick(now(11 * NS)).unwrap();
    assert_eq!(quality(&rt, "SECTOR_RS.MAP", 11 * NS), Quality::Stale);
}

#[test]
fn exact_fallback_reconnect_flap_and_duplicates_need_real_recovery_evidence() {
    let mut rt = runtime();
    for t in [1, 2] {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
    }
    rt.reconnect(&provider("KIS_WS"), now(3)).unwrap();
    assert_ne!(quality(&rt, "OHLCV.S1", 3), Quality::Healthy);
    rt.resync_complete(&provider("KIS_WS"), now(4)).unwrap();
    assert_ne!(quality(&rt, "OHLCV.S1", 4), Quality::Healthy);
    let clean = fact("kr-bars", "KIS_WS", 5, 100);
    send(&mut rt, clean.clone(), 5);
    send(&mut rt, clean, 6);
    assert_ne!(
        quality(&rt, "OHLCV.S1", 6),
        Quality::Healthy,
        "duplicate cannot heal"
    );
    rt.provider_fault(&provider("KIS_WS"), FaultKind::Timeout, now(7))
        .unwrap();
    send(&mut rt, fact("kr-bars", "KIS_WS", 8, 100), 8);
    assert_ne!(quality(&rt, "OHLCV.S1", 8), Quality::Healthy);
    send(&mut rt, fact("kr-bars", "KIS_WS", 9, 100), 9);
    assert_eq!(quality(&rt, "OHLCV.S1", 9), Quality::Healthy);
    for t in [10, 11] {
        send(&mut rt, fact("kr-bars", "KIS_REST", t, 100), t);
    }
    rt.provider_fault(&provider("KIS_WS"), FaultKind::AuthFail, now(12))
        .unwrap();
    assert_eq!(
        quality(&rt, "OHLCV.S1", 12),
        Quality::Healthy,
        "EXACT fallback"
    );
}

#[test]
fn bounded_backpressure_returns_ownership_and_does_not_stop_another_capability() {
    let mut doc = document(Mode::LiveDryRun);
    doc.runtime.queue_capacity = 1;
    let mut rt = RuntimeComposition::new(boot(&doc), now(0)).unwrap();
    for t in [1, 2] {
        send(&mut rt, fact("kr-sector", "SEC_EDGAR", t, 1), t);
    }
    assert!(matches!(
        rt.enqueue(fact("kr-bars", "KIS_WS", 3, 100), now(3))
            .unwrap(),
        Admission::Queued
    ));
    let rejected = fact("kr-bars", "KIS_WS", 4, 100);
    let Admission::Backpressured(returned) = rt.enqueue(rejected.clone(), now(4)).unwrap() else {
        panic!("backpressure")
    };
    assert_eq!(returned, rejected);
    assert_eq!(quality(&rt, "SECTOR_RS.MAP", 4), Quality::Healthy);
    rt.drain(now(4)).unwrap();
    send(&mut rt, returned, 5);
    assert_ne!(quality(&rt, "OHLCV.S1", 5), Quality::Healthy);
    send(&mut rt, fact("kr-bars", "KIS_WS", 6, 100), 6);
    assert_eq!(quality(&rt, "OHLCV.S1", 6), Quality::Healthy);
}

#[test]
fn calendar_identity_boundaries_dst_and_clock_fail_closed() {
    use stock_data::calendar::SessionState as Session;
    let rt = runtime();
    for (ts, expected) in [
        ("2026-03-06T14:29:59Z", Session::PreOpen),
        ("2026-03-06T14:30:00Z", Session::Regular),
        ("2026-03-09T13:30:00Z", Session::Regular),
        ("2026-11-02T14:30:00Z", Session::Regular),
        ("2026-11-27T17:59:59Z", Session::Regular),
        ("2026-11-27T18:00:00Z", Session::AfterHours),
    ] {
        let view = rt.view(Market::Us, "NASDAQ:AAPL", 0, instant(ts)).unwrap();
        assert_eq!(view.session, Some(expected), "{ts}");
        assert_eq!(view.session_revision, session_revision());
    }
    assert_eq!(
        rt.view(Market::Kr, "KRX:005930", 0, instant("2026-09-22T06:20:00Z"))
            .unwrap()
            .session,
        Some(Session::CloseAuction)
    );
    assert!(
        rt.view(Market::Kr, "KRX:005930", 0, instant("2027-01-04T01:00:00Z"))
            .unwrap()
            .session
            .is_none()
    );
    let mut bad_clock = runtime();
    assert!(
        bad_clock
            .tick(Time {
                unix_ns: start() + 10 * NS,
                monotonic_ns: 1
            })
            .is_err()
    );
    assert!(!bad_clock.clock_healthy());
    assert!(bad_clock.tick(now(2)).is_err());
    assert!(
        bad_clock
            .readiness(now(3))
            .unwrap()
            .iter()
            .all(|s| s.status() == stock_runtime::lifecycle::ConditionStatus::NotMet)
    );
}

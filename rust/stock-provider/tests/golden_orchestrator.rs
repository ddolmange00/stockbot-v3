//! Golden: provider registry, budget, fault profile and capability state
//! (S8 E-3 spec §4, IN-0046·IN-0091, GPT-PROPOSAL-0001 §4).

use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_provider::error::ProviderError;
use stock_provider::orchestrator::budget::{
    ACTIVE_ENRICHMENT_CEILING_PCT, BudgetKind, BudgetLedger, BudgetPriority,
    OPTIONAL_RESEARCH_CEILING_PCT,
};
use stock_provider::orchestrator::fault_profile::{
    DamageScope, FaultKind, FaultOutcome, FaultProfile, HYSTERESIS_MARKET, HYSTERESIS_REFERENCE,
    PROVIDER_DART, PROVIDER_FINNHUB, PROVIDER_KIS_REST, PROVIDER_KIS_WS, PROVIDER_KRX_REFERENCE,
    PROVIDER_SEC_EDGAR, PROVIDER_YFINANCE, ProviderAuth, default_profile,
};
use stock_provider::orchestrator::health::{
    ProviderHealthFsm, RuntimeTransient, severity, worse_of,
};
use stock_provider::orchestrator::registry::{
    CapabilityClass, Equivalence, ProviderId, ProviderRegistry,
};
use stock_provider::orchestrator::{
    CallDecision, ComparisonOutcome, Orchestrator, RefusalReason, Serving, compare,
};

const NS: i64 = 1_000_000_000;
const FRESHNESS_SLA_NS: i64 = 10 * NS;

const REGISTRY_TOML: &str = r#"
[[route]]
capability = "QUOTE.KRX.L2"
primary = "KIS_WS"
fallback = ["KIS_REST"]
semantic_equivalence = "EXACT"
timestamp_semantics = "exchange_event_time"
revision_policy = "snapshot_replaces"
unit = "KRW"
class = "NEW_ENTRY"
budget_priority = "REQUIRED_LIVE_TRUTH"

[[route]]
capability = "POSITION.BROKER_TRUTH"
primary = "KIS_REST"
fallback = []
semantic_equivalence = "NONE"
timestamp_semantics = "broker_query_time"
revision_policy = "append_revision"
unit = "SHARES"
class = "PROTECTION"
budget_priority = "REQUIRED_LIVE_TRUTH"

[[route]]
capability = "FUNDAMENTALS.EPS_TTM"
primary = "SEC_EDGAR"
fallback = ["FINNHUB"]
semantic_equivalence = "PARTIAL"
timestamp_semantics = "filing_acceptance"
revision_policy = "append_revision"
unit = "USD_PER_SHARE"
class = "CONTEXT"
budget_priority = "OPTIONAL_RESEARCH"
retention = "provider_contract_v3"

[budget.KIS_WS]
req_per_sec = 2
concurrent = 8
daily_quota = 4
monthly_quota = 8
monthly_cost_cap = { raw = 0, scale = 2 }
cost_per_request = { raw = 0, scale = 2 }

[budget.KIS_REST]
req_per_sec = 10
concurrent = 1
daily_quota = 100
monthly_quota = 1000
monthly_cost_cap = { raw = 0, scale = 2 }
cost_per_request = { raw = 0, scale = 2 }

[budget.SEC_EDGAR]
req_per_sec = 10
concurrent = 10
daily_quota = 100
monthly_quota = 1000
monthly_cost_cap = { raw = 0, scale = 2 }
cost_per_request = { raw = 0, scale = 2 }

[budget.FINNHUB]
req_per_sec = 10
concurrent = 10
daily_quota = 100
monthly_quota = 1000
monthly_cost_cap = { raw = 1000, scale = 2 }
cost_per_request = { raw = 300, scale = 2 }
"#;

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("non-blank provider id")
}

fn registry() -> ProviderRegistry {
    ProviderRegistry::from_toml(REGISTRY_TOML).expect("registry loads")
}

fn ledger() -> BudgetLedger {
    BudgetLedger::new(registry().budgets(), 0).expect("budgets are valid")
}

fn orchestrator() -> Orchestrator {
    Orchestrator::new(
        registry(),
        default_profile().expect("default profile"),
        FRESHNESS_SLA_NS,
        0,
    )
    .expect("every routed provider has a fault row")
}

const REQUIRED: BudgetPriority = BudgetPriority::RequiredLiveTruth;

/// Drives `provider` to `HEALTHY` by feeding it clean results.
fn make_healthy(orchestrator: &mut Orchestrator, id: &str, from_ns: i64) {
    let profile = orchestrator.profile().clone();
    let provider = provider(id);
    let hysteresis = profile.row(&provider).expect("row").hysteresis_n();
    let fsm = orchestrator.health_mut(&provider).expect("known provider");
    for step in 0..hysteresis {
        fsm.on_success(&profile, true, true, from_ns + i64::from(step))
            .expect("clean result");
    }
    assert_eq!(fsm.state(), Quality::Healthy);
}

/// Capturing every meaningful FSM phase preserves both canonical quality and
/// the recovery axis. A Healthy label during resync must not lose its gate.
#[test]
fn health_checkpoint_resumes_the_actual_fsm_phase_and_next_observation() {
    let profile = default_profile().unwrap();
    for phase in 0..10 {
        let make = || {
            ProviderHealthFsm::new(provider(PROVIDER_KIS_WS), &profile, FRESHNESS_SLA_NS).unwrap()
        };
        let mut original = make();
        for i in 1..=phase.min(3) {
            original
                .on_success(&profile, true, true, i64::from(i) * NS)
                .unwrap();
        }
        if phase == 4 {
            original
                .on_fault(&profile, FaultKind::PartialBatch, 4 * NS)
                .unwrap();
        }
        if (5..=8).contains(&phase) {
            original.on_gap_detected(4 * NS).unwrap();
        }
        if (6..=8).contains(&phase) {
            original.on_resync_started(5 * NS).unwrap();
        }
        if (7..=8).contains(&phase) {
            original.on_resync_complete(6 * NS).unwrap();
        }
        if phase == 8 {
            original.on_success(&profile, true, true, 7 * NS).unwrap();
        }
        if phase == 9 {
            original
                .on_fault(&profile, FaultKind::FallbackConflict, 4 * NS)
                .unwrap();
        }
        let bytes = serde_json::to_vec(&original.checkpoint(10 * NS).unwrap()).unwrap();
        let saved = serde_json::from_slice(&bytes).unwrap();
        let mut resumed = make();
        resumed.restore_checkpoint(&saved, 10 * NS).unwrap();
        assert_eq!(resumed, original, "phase {phase}");
        for i in 11..=14 {
            let at = i * NS;
            assert_eq!(
                resumed.on_success(&profile, true, true, at).unwrap(),
                original.on_success(&profile, true, true, at).unwrap()
            );
            assert_eq!(resumed, original, "phase {phase} next {i}");
        }
    }
}

#[test]
fn health_checkpoint_keeps_comparison_latches_and_never_resets_live_budgets() {
    let mut source = orchestrator();
    make_healthy(&mut source, PROVIDER_KIS_WS, NS);
    make_healthy(&mut source, PROVIDER_KIS_REST, NS);
    source
        .record_comparison("QUOTE.KRX.L2", ComparisonOutcome::MaterialConflict)
        .unwrap();
    source
        .record_comparison("FUNDAMENTALS.EPS_TTM", ComparisonOutcome::Malformed)
        .unwrap();
    let bytes = serde_json::to_vec(&source.health_checkpoint(5 * NS).unwrap()).unwrap();
    let saved = serde_json::from_slice(&bytes).unwrap();
    let mut recovered = orchestrator();
    recovered.restore_health_checkpoint(&saved, 6 * NS).unwrap();
    for route in [
        "QUOTE.KRX.L2",
        "POSITION.BROKER_TRUTH",
        "FUNDAMENTALS.EPS_TTM",
    ] {
        assert_eq!(
            recovered.capability_status(route).unwrap(),
            source.capability_status(route).unwrap()
        );
    }
    assert_eq!(recovered.health_checkpoint(5 * NS).unwrap(), saved);
    // Health restore is idempotent and does not reopen an outstanding slot.
    let held = recovered
        .ledger_mut()
        .try_acquire(&provider(PROVIDER_KIS_REST), REQUIRED, 6 * NS)
        .unwrap();
    recovered.restore_health_checkpoint(&saved, 6 * NS).unwrap();
    assert!(
        recovered
            .ledger_mut()
            .try_acquire(&provider(PROVIDER_KIS_REST), REQUIRED, 6 * NS)
            .is_err()
    );
    recovered.ledger_mut().release(&held).unwrap();
}

/// Decode is not validation: corrupt/partial/provider-mismatched projections
/// cannot become live state, and an error after an earlier provider validates
/// still leaves all health and comparison latches untouched.
#[test]
fn invalid_health_checkpoint_does_not_partially_replace_truth() {
    use stock_provider::orchestrator::checkpoint::HealthCheckpoint;
    let mut source = orchestrator();
    for id in [
        PROVIDER_KIS_WS,
        PROVIDER_KIS_REST,
        PROVIDER_SEC_EDGAR,
        PROVIDER_FINNHUB,
    ] {
        make_healthy(&mut source, id, NS);
    }
    let good = source.health_checkpoint(5 * NS).unwrap();
    let value = serde_json::to_value(&good).unwrap();
    let mut mutations = Vec::new();
    let mut bad = value.clone();
    bad["schema"] = "unknown".into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["configuration"] = "0".repeat(64).into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["captured_at_ns"] = (7 * NS).into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"].as_array_mut().unwrap().pop();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"][1] = bad["providers"][0].clone();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"][1]["watermark_ns"] = (8 * NS).into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"][1]["last_good_at_ns"] = (4 * NS).into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"][1]["last_good_at_ns"] = serde_json::Value::Null;
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"][1]["state"] = "STALE".into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["providers"][1]["freshness_sla_ns"] = 1.into();
    mutations.push(bad);
    let mut bad = value.clone();
    bad["conflicted"] = serde_json::json!(["UNKNOWN.ROUTE"]);
    mutations.push(bad);
    for bad in mutations {
        let saved: HealthCheckpoint = serde_json::from_value(bad).unwrap();
        let mut destination = orchestrator();
        let before = destination.health_checkpoint(5 * NS).unwrap();
        assert!(matches!(
            destination.restore_health_checkpoint(&saved, 6 * NS),
            Err(ProviderError::InvalidHealthCheckpoint { .. })
        ));
        assert_eq!(destination.health_checkpoint(5 * NS).unwrap(), before);
    }
    let mut destination = orchestrator();
    destination
        .restore_health_checkpoint(&good, 6 * NS)
        .unwrap();
    destination
        .health_mut(&provider(PROVIDER_KIS_WS))
        .unwrap()
        .on_fault(&default_profile().unwrap(), FaultKind::PartialBatch, 6 * NS)
        .unwrap();
    let faulted = destination.health_checkpoint(6 * NS).unwrap();
    assert!(
        destination
            .restore_health_checkpoint(&good, 7 * NS)
            .is_err(),
        "a previous healthy capture cannot clear a new fault"
    );
    assert_eq!(destination.health_checkpoint(6 * NS).unwrap(), faulted);
}

// --- registry --------------------------------------------------------------

#[test]
fn toml_and_json_documents_load_to_the_same_registry() {
    let from_toml = registry();
    let as_json = serde_json::json!({
        "route": from_toml.routes().collect::<Vec<_>>(),
        "budget": from_toml.budgets(),
    })
    .to_string();
    let from_json = ProviderRegistry::from_json(&as_json).expect("json round trip");
    assert_eq!(from_toml, from_json);
    assert_eq!(
        from_toml.config_hash().expect("hash"),
        from_json.config_hash().expect("hash"),
        "config hash must not depend on the serialization format"
    );
}

#[test]
fn config_hash_is_stable_under_route_order() {
    let reordered = {
        let mut blocks: Vec<&str> = REGISTRY_TOML.split("\n\n").collect();
        blocks.swap(1, 3);
        blocks.join("\n\n")
    };
    let a = registry().config_hash().expect("hash");
    let b = ProviderRegistry::from_toml(&reordered)
        .expect("reordered registry loads")
        .config_hash()
        .expect("hash");
    assert_eq!(a, b);
    assert_eq!(a.len(), 64, "sha256 hex");
}

#[test]
fn route_fields_survive_the_load() {
    let registry = registry();
    let quote = registry.route("QUOTE.KRX.L2").expect("routed");
    assert_eq!(quote.primary, provider("KIS_WS"));
    assert_eq!(quote.fallback, vec![provider("KIS_REST")]);
    assert_eq!(quote.semantic_equivalence, Equivalence::Exact);
    assert_eq!(quote.class, CapabilityClass::NewEntry);
    assert_eq!(quote.budget_priority, BudgetPriority::RequiredLiveTruth);
    assert_eq!(quote.retention, None);

    let eps = registry.route("FUNDAMENTALS.EPS_TTM").expect("routed");
    assert_eq!(eps.unit, "USD_PER_SHARE");
    assert_eq!(eps.timestamp_semantics, "filing_acceptance");
    assert_eq!(eps.revision_policy, "append_revision");
    assert_eq!(eps.retention.as_deref(), Some("provider_contract_v3"));
    assert_eq!(eps.class, CapabilityClass::Context);
    assert_eq!(eps.budget_priority, BudgetPriority::OptionalResearch);

    assert!(matches!(
        registry.route("NOPE"),
        Err(ProviderError::UnknownCapability(_))
    ));

    let budget = registry.budget(&provider("FINNHUB")).expect("budgeted");
    assert_eq!(budget.req_per_sec, 10);
    assert_eq!(
        budget.monthly_cost_cap,
        Fixed::new(1_000, 2).expect("scale")
    );
    assert!(matches!(
        registry.budget(&provider("YFINANCE")),
        Err(ProviderError::UnknownProvider(_))
    ));
    assert_eq!(orchestrator().registry(), &registry);
}

#[test]
fn a_duplicate_capability_is_refused() {
    let doubled = format!(
        "{REGISTRY_TOML}\n[[route]]\ncapability = \"QUOTE.KRX.L2\"\nprimary = \"KIS_REST\"\n\
         fallback = []\nsemantic_equivalence = \"NONE\"\ntimestamp_semantics = \"x\"\n\
         revision_policy = \"y\"\nunit = \"KRW\"\nclass = \"CONTEXT\"\n\
         budget_priority = \"OPTIONAL_RESEARCH\"\n"
    );
    match ProviderRegistry::from_toml(&doubled) {
        Err(ProviderError::DuplicateCapability(capability)) => {
            assert_eq!(capability, "QUOTE.KRX.L2");
        }
        other => panic!("a duplicate capability must be refused, got {other:?}"),
    }
}

#[test]
fn an_unknown_field_is_refused() {
    let extended = REGISTRY_TOML.replacen("unit = \"KRW\"", "unit = \"KRW\"\nnotes = \"x\"", 1);
    assert!(matches!(
        ProviderRegistry::from_toml(&extended),
        Err(ProviderError::ConfigParse(_))
    ));
}

#[test]
fn a_blank_reference_is_refused() {
    let blank_unit = REGISTRY_TOML.replacen("unit = \"KRW\"", "unit = \"  \"", 1);
    // The wire type refuses it during deserialization, so it surfaces as a
    // parse failure rather than a second validation pass.
    assert!(matches!(
        ProviderRegistry::from_toml(&blank_unit),
        Err(ProviderError::ConfigParse(_))
    ));

    let blank_provider = REGISTRY_TOML.replacen("primary = \"KIS_WS\"", "primary = \"\"", 1);
    assert!(matches!(
        ProviderRegistry::from_toml(&blank_provider),
        Err(ProviderError::ConfigParse(_)),
    ));
}

#[test]
fn a_repeated_provider_in_one_route_is_refused() {
    let repeated = REGISTRY_TOML.replacen(
        "fallback = [\"KIS_REST\"]",
        "fallback = [\"KIS_REST\", \"KIS_REST\"]",
        1,
    );
    assert!(matches!(
        ProviderRegistry::from_toml(&repeated),
        Err(ProviderError::ConfigParse(_))
    ));
}

#[test]
fn a_none_equivalence_route_may_not_list_a_fallback() {
    // POSITION.BROKER_TRUTH is the NONE-equivalence route; give it a fallback.
    let contradictory = REGISTRY_TOML.replacen(
        "primary = \"KIS_REST\"\nfallback = []",
        "primary = \"KIS_REST\"\nfallback = [\"KIS_WS\"]",
        1,
    );
    match ProviderRegistry::from_toml(&contradictory) {
        Err(ProviderError::ConfigParse(message)) => {
            assert!(
                message.contains("NONE-equivalent"),
                "the contradiction must be named: {message}"
            );
        }
        other => panic!("NONE + fallback must be refused, got {other:?}"),
    }
}

#[test]
fn a_routed_provider_without_a_budget_is_refused() {
    let unbudgeted = REGISTRY_TOML.replacen(
        "fallback = [\"KIS_REST\"]",
        "fallback = [\"KIS_REST\", \"YFINANCE\"]",
        1,
    );
    match ProviderRegistry::from_toml(&unbudgeted) {
        Err(ProviderError::UnbudgetedProvider { provider, .. }) => {
            assert_eq!(provider, "YFINANCE");
        }
        other => panic!("an unbudgeted provider must be refused, got {other:?}"),
    }
}

#[test]
fn a_budget_no_route_uses_is_refused() {
    let orphan = format!(
        "{REGISTRY_TOML}\n[budget.YFINANCE]\nreq_per_sec = 1\nconcurrent = 1\n\
         daily_quota = 1\nmonthly_quota = 1\nmonthly_cost_cap = {{ raw = 0, scale = 2 }}\n\
         cost_per_request = {{ raw = 0, scale = 2 }}\n"
    );
    match ProviderRegistry::from_toml(&orphan) {
        Err(ProviderError::OrphanBudget(id)) => assert_eq!(id, "YFINANCE"),
        other => panic!("an orphan budget must be refused, got {other:?}"),
    }
}

#[test]
fn a_ceiling_that_can_never_grant_is_refused_at_deserialization() {
    let zero_rate = REGISTRY_TOML.replacen("req_per_sec = 2", "req_per_sec = 0", 1);
    match ProviderRegistry::from_toml(&zero_rate) {
        Err(ProviderError::ConfigParse(message)) => {
            assert!(message.contains("req_per_sec"), "{message}");
        }
        other => panic!("req_per_sec 0 must be refused, got {other:?}"),
    }

    // Same through JSON, so the wire type is doing the work and not a
    // TOML-only second pass.
    let json = serde_json::json!({
        "route": [],
        "budget": {
            "KIS_WS": {
                "req_per_sec": 0,
                "concurrent": 1,
                "daily_quota": 1,
                "monthly_quota": 1,
                "monthly_cost_cap": {"raw": 0, "scale": 2},
                "cost_per_request": {"raw": 0, "scale": 2},
            }
        }
    })
    .to_string();
    match ProviderRegistry::from_json(&json) {
        Err(ProviderError::ConfigParse(message)) => {
            assert!(message.contains("req_per_sec"), "{message}");
        }
        other => panic!("req_per_sec 0 must be refused in JSON too, got {other:?}"),
    }
}

// --- budget ----------------------------------------------------------------

#[test]
fn the_rate_bucket_is_deterministic_and_refills_by_elapsed_time() {
    let mut ledger = ledger();
    let kis = provider("KIS_WS");
    // Capacity = req_per_sec = 2.
    ledger.try_acquire(&kis, REQUIRED, 0).expect("first");
    ledger.try_acquire(&kis, REQUIRED, 0).expect("second");
    match ledger.try_acquire(&kis, REQUIRED, 0) {
        Err(ProviderError::Exhausted { kind, provider }) => {
            assert_eq!(kind, BudgetKind::RatePerSec);
            assert_eq!(provider, "KIS_WS");
        }
        other => panic!("the bucket must be empty, got {other:?}"),
    }
    // Half a second buys exactly one token back at 2/s.
    ledger
        .try_acquire(&kis, REQUIRED, NS / 2)
        .expect("refilled");
    assert!(ledger.try_acquire(&kis, REQUIRED, NS / 2).is_err());
    assert_eq!(ledger.calls_today(&kis).expect("counter"), 3);
}

#[test]
fn a_refusal_does_not_consume_a_token() {
    let mut ledger = ledger();
    let rest = provider("KIS_REST");
    // concurrent = 1, so the second call is refused on concurrency.
    let permit = ledger.try_acquire(&rest, REQUIRED, 0).expect("first");
    assert_eq!(permit.provider(), &rest);
    assert_eq!(permit.granted_at_ns(), 0);
    assert!(matches!(
        ledger.try_acquire(&rest, REQUIRED, 0),
        Err(ProviderError::Exhausted {
            kind: BudgetKind::Concurrent,
            ..
        })
    ));
    assert_eq!(
        ledger.calls_today(&rest).expect("counter"),
        1,
        "a refused call must not be charged"
    );
    ledger.release(&permit).expect("release");
    assert_eq!(ledger.in_flight(&rest).expect("in flight"), 0);
    ledger.try_acquire(&rest, REQUIRED, 0).expect("slot freed");
}

#[test]
fn a_permit_cannot_be_released_twice() {
    let mut ledger = ledger();
    let rest = provider("KIS_REST");
    let permit = ledger.try_acquire(&rest, REQUIRED, 0).expect("acquire");
    ledger.release(&permit).expect("first release");
    assert!(matches!(
        ledger.release(&permit),
        Err(ProviderError::UnknownPermit { .. })
    ));
}

#[test]
fn a_leaked_permit_is_reclaimed_and_reported() {
    let mut ledger = ledger();
    let rest = provider("KIS_REST");
    let leaked = ledger.try_acquire(&rest, REQUIRED, 0).expect("acquire");
    assert_eq!(
        ledger.in_flight_ages(&rest, 5 * NS).expect("ages"),
        vec![5 * NS]
    );

    // Not yet stale.
    assert!(ledger.expire(5 * NS, 10 * NS).expect("sweep").is_empty());
    assert_eq!(ledger.in_flight(&rest).expect("in flight"), 1);

    let expired = ledger.expire(11 * NS, 10 * NS).expect("sweep");
    assert_eq!(expired.len(), 1, "the leak is reported, not silently freed");
    assert_eq!(expired[0].provider, rest);
    assert_eq!(expired[0].seq, leaked.seq());
    assert_eq!(expired[0].age_ns, 11 * NS);
    assert_eq!(ledger.in_flight(&rest).expect("in flight"), 0);
    // The permit is gone, so handing it back afterwards is still an error.
    assert!(matches!(
        ledger.release(&leaked),
        Err(ProviderError::UnknownPermit { .. })
    ));
    assert!(matches!(
        ledger.expire(11 * NS, -1),
        Err(ProviderError::NegativeWindow { .. })
    ));
}

#[test]
fn the_daily_quota_stops_calls_until_the_day_rolls() {
    let mut ledger = ledger();
    let kis = provider("KIS_WS");
    for step in 0..4 {
        ledger
            .try_acquire(&kis, REQUIRED, step * NS)
            .unwrap_or_else(|err| panic!("call {step} should be granted: {err}"));
    }
    match ledger.try_acquire(&kis, REQUIRED, 4 * NS) {
        Err(ProviderError::Exhausted { kind, .. }) => assert_eq!(kind, BudgetKind::DailyQuota),
        other => panic!("the daily quota must stop the fifth call, got {other:?}"),
    }
    ledger.begin_day();
    ledger
        .try_acquire(&kis, REQUIRED, 5 * NS)
        .expect("new quota day");
}

#[test]
fn the_monthly_cost_cap_stops_spending_until_the_month_rolls() {
    let mut ledger = ledger();
    let finnhub = provider("FINNHUB");
    // cap 10.00, price 3.00 -> three calls fit, the fourth does not.
    for step in 0..3 {
        ledger
            .try_acquire(&finnhub, REQUIRED, step * NS)
            .expect("within cap");
    }
    assert_eq!(
        ledger.spent_this_month(&finnhub).expect("spend"),
        Fixed::new(900, 2).expect("scale 2")
    );
    match ledger.try_acquire(&finnhub, REQUIRED, 3 * NS) {
        Err(ProviderError::Exhausted { kind, .. }) => assert_eq!(kind, BudgetKind::MonthlyCost),
        other => panic!("the cost cap must stop the fourth call, got {other:?}"),
    }
    ledger.begin_month().expect("roll month");
    ledger
        .try_acquire(&finnhub, REQUIRED, 4 * NS)
        .expect("new month");
}

#[test]
fn the_monthly_call_quota_is_separate_from_the_cost_cap() {
    let mut ledger = ledger();
    let kis = provider("KIS_WS");
    // KIS_WS: 4 calls a day, 8 a month, free. Two full days exhaust the month
    // while the cost cap (0 spend against a 0 cap) never binds.
    for day in 0..2 {
        ledger.begin_day();
        for step in 0..4 {
            let permit = ledger
                .try_acquire(&kis, REQUIRED, (day * 10 + step) * NS)
                .unwrap_or_else(|err| panic!("day {day} call {step}: {err}"));
            // Hand each slot straight back so concurrency is not what bites.
            ledger.release(&permit).expect("release");
        }
    }
    assert_eq!(ledger.calls_this_month(&kis).expect("counter"), 8);
    ledger.begin_day();
    match ledger.try_acquire(&kis, REQUIRED, 30 * NS) {
        Err(ProviderError::Exhausted { kind, .. }) => assert_eq!(
            kind,
            BudgetKind::MonthlyQuota,
            "the day rolled but the month did not"
        ),
        other => panic!("the monthly allowance must stop the ninth call, got {other:?}"),
    }
    ledger.begin_month().expect("roll month");
    assert_eq!(
        ledger.calls_this_month(&kis).expect("counter"),
        0,
        "begin_month resets the call counter, not only the spend"
    );
    ledger
        .try_acquire(&kis, REQUIRED, 31 * NS)
        .expect("new billing month");
}

#[test]
fn a_zero_monthly_quota_is_refused_at_deserialization() {
    let zero = REGISTRY_TOML.replacen("monthly_quota = 8", "monthly_quota = 0", 1);
    match ProviderRegistry::from_toml(&zero) {
        Err(ProviderError::ConfigParse(message)) => {
            assert!(message.contains("monthly_quota"), "{message}");
        }
        other => panic!("monthly_quota 0 must be refused, got {other:?}"),
    }
    // And a month that allows fewer calls than a single day is incoherent.
    let smaller = REGISTRY_TOML.replacen("monthly_quota = 8", "monthly_quota = 2", 1);
    match ProviderRegistry::from_toml(&smaller) {
        Err(ProviderError::ConfigParse(message)) => {
            assert!(message.contains("monthly_quota"), "{message}");
        }
        other => panic!("monthly_quota < daily_quota must be refused, got {other:?}"),
    }
}

#[test]
fn optional_work_is_refused_before_required_work_is() {
    assert_eq!(OPTIONAL_RESEARCH_CEILING_PCT, 70);
    assert_eq!(ACTIVE_ENRICHMENT_CEILING_PCT, 90);
    let mut ledger = ledger();
    let finnhub = provider("FINNHUB");
    // cap 10.00 at 3.00 a call: the first call projects 30%, the second 60%,
    // the third 90%.
    ledger
        .try_acquire(&finnhub, BudgetPriority::OptionalResearch, 0)
        .expect("30% is below the optional ceiling");
    ledger
        .try_acquire(&finnhub, BudgetPriority::OptionalResearch, NS)
        .expect("60% is below the optional ceiling");
    match ledger.try_acquire(&finnhub, BudgetPriority::OptionalResearch, 2 * NS) {
        Err(ProviderError::Exhausted { kind, .. }) => assert_eq!(kind, BudgetKind::PriorityFloor),
        other => panic!("90% must be above the optional ceiling, got {other:?}"),
    }
    // Enrichment still fits at 90%, but not beyond.
    ledger
        .try_acquire(&finnhub, BudgetPriority::ActiveEnrichment, 2 * NS)
        .expect("90% is at the enrichment ceiling");
    assert!(matches!(
        ledger.try_acquire(&finnhub, BudgetPriority::ActiveEnrichment, 3 * NS),
        Err(ProviderError::Exhausted {
            kind: BudgetKind::PriorityFloor,
            ..
        })
    ));
    // Live truth keeps the remainder until the hard ceiling says otherwise.
    match ledger.try_acquire(&finnhub, REQUIRED, 3 * NS) {
        Err(ProviderError::Exhausted { kind, .. }) => assert_eq!(
            kind,
            BudgetKind::MonthlyCost,
            "required work is only stopped by the real cap"
        ),
        other => panic!("expected the hard cap, got {other:?}"),
    }
}

#[test]
fn the_ledger_refuses_a_backwards_clock() {
    let mut ledger = ledger();
    let kis = provider("KIS_WS");
    ledger.try_acquire(&kis, REQUIRED, 5 * NS).expect("acquire");
    assert!(matches!(
        ledger.try_acquire(&kis, REQUIRED, 4 * NS),
        Err(ProviderError::ClockWentBackward { .. })
    ));
}

#[test]
fn an_unregistered_provider_cannot_acquire_and_does_not_move_the_clock() {
    let mut ledger = ledger();
    let kis = provider("KIS_WS");
    ledger.try_acquire(&kis, REQUIRED, 5 * NS).expect("acquire");
    assert!(matches!(
        ledger.try_acquire(&provider("YFINANCE"), REQUIRED, 9 * NS),
        Err(ProviderError::UnknownProvider(_))
    ));
    // The typo must not have advanced the watermark to 9s.
    ledger
        .try_acquire(&kis, REQUIRED, 6 * NS)
        .expect("the watermark is still 5s");
}

#[test]
fn the_same_instant_sequence_grants_the_same_calls() {
    let run = || -> Vec<Result<u64, BudgetKind>> {
        let mut ledger = ledger();
        let kis = provider("KIS_WS");
        (0..8)
            .map(
                |step| match ledger.try_acquire(&kis, REQUIRED, step * NS / 4) {
                    Ok(permit) => Ok(permit.seq()),
                    Err(ProviderError::Exhausted { kind, .. }) => Err(kind),
                    Err(err) => panic!("unexpected error: {err}"),
                },
            )
            .collect()
    };
    assert_eq!(run(), run(), "budget decisions must be deterministic");
}

// --- fault profile ---------------------------------------------------------

/// Independent expectation literal, written from GPT-PROPOSAL-0001 §4 rather
/// than from `default_profile()`: `D` = degraded, `S` = stale, `M` = missing,
/// `U` = unsupported, `C` = conflicted, `D->S` and `D/M` as in the review pack.
///
/// | provider | timeout | 429 | auth | malformed | stale | partial | conflict | hyst |
/// |---|---|---|---|---|---|---|---|---|
/// | DART | D->S | D->S | M | D/M | S | D | C | 2 |
/// | KRX_REFERENCE | D->S | D->S | U | D/M | S | D | C | 2 |
/// | KIS_REST | D->S | D->S | M | D/M | S | D | C | 3 |
/// | KIS_WS | D->S | D->S | M | D/M | S | D | C | 3 |
/// | SEC_EDGAR | D->S | D->S | U | D/M | S | D | C | 2 |
/// | FINNHUB | D->S | D->S | M | D/M | S | D | C | 3 |
/// | YFINANCE | D->S | D->S | U | D/M | S | D | C | 3 |
#[test]
fn the_default_profile_matches_the_hand_written_gpt_table() {
    let profile = default_profile().expect("profile");
    let expected: [(&str, Quality, u32, bool); 7] = [
        ("DART", Quality::Missing, 2, false),
        ("KRX_REFERENCE", Quality::Unsupported, 2, false),
        ("KIS_REST", Quality::Missing, 3, false),
        ("KIS_WS", Quality::Missing, 3, true),
        ("SEC_EDGAR", Quality::Unsupported, 2, false),
        ("FINNHUB", Quality::Missing, 3, false),
        ("YFINANCE", Quality::Unsupported, 3, false),
    ];
    assert_eq!(profile.providers().count(), expected.len());

    for (id, auth_fail, hysteresis, requires_resync) in expected {
        let id = provider(id);
        let row = profile.row(&id).expect("row");
        assert_eq!(row.hysteresis_n(), hysteresis, "{id} hysteresis");
        assert_eq!(row.requires_resync(), requires_resync, "{id} resync gate");
        assert_eq!(
            row.outcome(&id, FaultKind::Timeout).expect("row"),
            FaultOutcome::DegradedUntilStale,
            "{id} timeout"
        );
        assert_eq!(
            row.outcome(&id, FaultKind::RateLimited).expect("row"),
            FaultOutcome::DegradedUntilStale,
            "{id} 429"
        );
        assert_eq!(
            row.outcome(&id, FaultKind::AuthFail).expect("row"),
            FaultOutcome::Fixed(auth_fail),
            "{id} auth fail"
        );
        assert_eq!(
            row.outcome(&id, FaultKind::Malformed).expect("row"),
            FaultOutcome::DegradedOrMissing,
            "{id} malformed"
        );
        assert_eq!(
            row.outcome(&id, FaultKind::StaleCache).expect("row"),
            FaultOutcome::Fixed(Quality::Stale),
            "{id} stale cache"
        );
        assert_eq!(
            row.outcome(&id, FaultKind::PartialBatch).expect("row"),
            FaultOutcome::Fixed(Quality::Degraded),
            "{id} partial batch"
        );
        assert_eq!(
            row.outcome(&id, FaultKind::FallbackConflict).expect("row"),
            FaultOutcome::Fixed(Quality::Conflicted),
            "{id} fallback conflict"
        );
    }

    // And the two conditional rows resolve as documented, for every provider.
    for id in [
        PROVIDER_DART,
        PROVIDER_KRX_REFERENCE,
        PROVIDER_KIS_REST,
        PROVIDER_KIS_WS,
        PROVIDER_SEC_EDGAR,
        PROVIDER_FINNHUB,
        PROVIDER_YFINANCE,
    ] {
        let id = provider(id);
        let row = profile.row(&id).expect("row");
        let d_to_s = row.outcome(&id, FaultKind::Timeout).expect("row");
        assert_eq!(
            d_to_s.resolve(DamageScope::Batch, Some(NS), FRESHNESS_SLA_NS),
            Quality::Degraded,
            "{id} D->S inside the SLA"
        );
        assert_eq!(
            d_to_s.resolve(
                DamageScope::Batch,
                Some(FRESHNESS_SLA_NS + 1),
                FRESHNESS_SLA_NS
            ),
            Quality::Stale,
            "{id} D->S past the SLA"
        );
        assert_eq!(
            d_to_s.resolve(DamageScope::Batch, None, FRESHNESS_SLA_NS),
            Quality::Stale,
            "{id} D->S with no cache at all"
        );
        let d_or_m = row.outcome(&id, FaultKind::Malformed).expect("row");
        assert_eq!(
            d_or_m.resolve(DamageScope::Row, Some(0), FRESHNESS_SLA_NS),
            Quality::Degraded,
            "{id} D/M row damage"
        );
        assert_eq!(
            d_or_m.resolve(DamageScope::Batch, Some(0), FRESHNESS_SLA_NS),
            Quality::Missing,
            "{id} D/M batch damage"
        );
    }
}

#[test]
fn the_auth_fail_cell_follows_the_declared_auth_mode() {
    assert_eq!(
        ProviderAuth::Anonymous.auth_fail_state(),
        Quality::Unsupported
    );
    assert_eq!(ProviderAuth::Keyed.auth_fail_state(), Quality::Missing);
}

#[test]
fn a_drill_profile_can_be_loaded_from_a_document() {
    let toml = r#"
[provider.KIS_WS]
auth = "KEYED"
hysteresis_n = 5
requires_resync = true

[provider.KIS_REST]
auth = "ANONYMOUS"
hysteresis_n = 1
requires_resync = false
overrides = { TIMEOUT = { Fixed = "MISSING" } }
"#;
    let profile = FaultProfile::from_toml(toml).expect("drill profile loads");
    let ws = provider("KIS_WS");
    assert_eq!(profile.row(&ws).expect("row").hysteresis_n(), 5);
    let rest = provider("KIS_REST");
    assert_eq!(
        profile
            .row(&rest)
            .expect("row")
            .outcome(&rest, FaultKind::Timeout)
            .expect("row"),
        FaultOutcome::Fixed(Quality::Missing),
        "the drill may override a single cell"
    );
    assert_eq!(
        profile
            .row(&rest)
            .expect("row")
            .outcome(&rest, FaultKind::AuthFail)
            .expect("row"),
        FaultOutcome::Fixed(Quality::Unsupported),
        "and the rest still follows the declared auth mode"
    );
    assert!(matches!(
        FaultProfile::from_toml(
            "[provider.KIS_WS]\nauth = \"KEYED\"\nhysteresis_n = 0\nrequires_resync = false\n"
        ),
        Err(ProviderError::InvalidFaultProfile { .. })
    ));
}

#[test]
fn severity_orders_the_six_terms_and_a_fault_never_improves_a_state() {
    assert!(severity(Quality::Healthy) < severity(Quality::Degraded));
    assert!(severity(Quality::Degraded) < severity(Quality::Stale));
    assert!(severity(Quality::Stale) < severity(Quality::Missing));
    assert_eq!(
        severity(Quality::Missing),
        severity(Quality::Unsupported),
        "the two absences are the same rank"
    );
    assert!(severity(Quality::Unsupported) < severity(Quality::Conflicted));
    // Equal rank keeps what was already there.
    assert_eq!(
        worse_of(Quality::Missing, Quality::Unsupported),
        Quality::Missing
    );
    assert_eq!(
        worse_of(Quality::Unsupported, Quality::Missing),
        Quality::Unsupported
    );

    let profile = default_profile().expect("profile");
    let dart = provider(PROVIDER_DART);
    let mut fsm = ProviderHealthFsm::new(dart, &profile, FRESHNESS_SLA_NS).expect("provider");
    fsm.on_success(&profile, true, true, 0).expect("clean");
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::AuthFail, NS)
            .expect("fault"),
        Quality::Missing
    );
    // A milder fault arriving afterwards must not look like an improvement.
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::Timeout, 2 * NS)
            .expect("fault"),
        Quality::Missing,
        "a DEGRADED-grade fault cannot lift MISSING"
    );
    assert_eq!(fsm.clean_streak(), 0);
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::PartialBatch, 3 * NS)
            .expect("fault"),
        Quality::Missing
    );
}

#[test]
fn a_fault_from_the_initial_missing_state_keeps_missing() {
    let profile = default_profile().expect("profile");
    let dart = provider(PROVIDER_DART);
    let mut fsm = ProviderHealthFsm::new(dart, &profile, FRESHNESS_SLA_NS).expect("provider");
    assert_eq!(
        fsm.state(),
        Quality::Missing,
        "nothing has been received yet"
    );
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::Timeout, 0)
            .expect("fault"),
        Quality::Missing,
        "a timeout on a provider we have never heard from is not an improvement"
    );
    assert_eq!(fsm.clean_streak(), 0);
}

#[test]
fn degraded_becomes_stale_once_the_last_good_cache_ages_out() {
    let profile = default_profile().expect("profile");
    let dart = provider(PROVIDER_DART);
    let mut fsm = ProviderHealthFsm::new(dart, &profile, FRESHNESS_SLA_NS).expect("provider");
    // Earn HEALTHY first: from MISSING a fault can only stay MISSING.
    fsm.on_success(&profile, true, true, 0).expect("clean");
    fsm.on_success(&profile, true, true, NS).expect("clean");
    assert_eq!(fsm.state(), Quality::Healthy);

    assert_eq!(
        fsm.on_fault(&profile, FaultKind::Timeout, NS + FRESHNESS_SLA_NS)
            .expect("fault"),
        Quality::Degraded,
        "inside the freshness SLA the cache still serves"
    );
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::RateLimited, NS + FRESHNESS_SLA_NS + 1)
            .expect("fault"),
        Quality::Stale,
        "past the SLA the cache is stale, not degraded"
    );
}

#[test]
fn malformed_damage_scope_separates_degraded_from_missing() {
    let profile = default_profile().expect("profile");
    let finnhub = provider(PROVIDER_FINNHUB);
    let mut fsm = ProviderHealthFsm::new(finnhub, &profile, FRESHNESS_SLA_NS).expect("provider");
    for step in 0..HYSTERESIS_MARKET {
        fsm.on_success(&profile, true, true, i64::from(step))
            .expect("clean");
    }
    assert_eq!(fsm.state(), Quality::Healthy);

    assert_eq!(
        fsm.on_fault_scoped(&profile, FaultKind::Malformed, DamageScope::Row, NS)
            .expect("fault"),
        Quality::Degraded,
        "some rows were unusable, the rest are intact"
    );
    assert_eq!(
        fsm.on_fault_scoped(&profile, FaultKind::Malformed, DamageScope::Batch, 2 * NS)
            .expect("fault"),
        Quality::Missing,
        "the whole batch was unusable"
    );
    // The unscoped call takes the stricter reading.
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::Malformed, 3 * NS)
            .expect("fault"),
        Quality::Missing
    );
}

#[test]
fn recovery_needs_hysteresis_n_consecutive_clean_results() {
    let profile = default_profile().expect("profile");
    let dart = provider(PROVIDER_DART);
    let mut fsm = ProviderHealthFsm::new(dart, &profile, FRESHNESS_SLA_NS).expect("provider");
    fsm.on_fault(&profile, FaultKind::Timeout, 0)
        .expect("fault");

    assert_eq!(
        fsm.on_success(&profile, true, true, NS).expect("clean"),
        Quality::Missing,
        "one clean poll of two is not a recovery"
    );
    assert_eq!(fsm.clean_streak(), 1);
    assert_eq!(
        fsm.on_success(&profile, true, true, 2 * NS).expect("clean"),
        Quality::Healthy
    );
    assert_eq!(HYSTERESIS_REFERENCE, 2);
    assert_eq!(HYSTERESIS_MARKET, 3);
}

#[test]
fn a_two_hundred_carrying_stale_or_malformed_data_is_not_a_recovery() {
    let profile = default_profile().expect("profile");
    let finnhub = provider(PROVIDER_FINNHUB);
    let mut fsm = ProviderHealthFsm::new(finnhub, &profile, FRESHNESS_SLA_NS).expect("provider");
    fsm.on_success(&profile, true, true, 0).expect("clean");
    fsm.on_success(&profile, true, true, NS).expect("clean");
    assert_eq!(fsm.clean_streak(), 2, "one short of three");
    assert_eq!(
        fsm.state(),
        Quality::Missing,
        "two of three clean polls is not a recovery"
    );
    fsm.on_success(&profile, true, true, 2 * NS).expect("clean");
    assert_eq!(fsm.state(), Quality::Healthy);

    assert_eq!(
        fsm.on_success(&profile, false, true, 3 * NS)
            .expect("stale body"),
        Quality::Stale,
        "a 200 carrying a stale body is the STALE_CACHE fault"
    );
    assert_eq!(fsm.clean_streak(), 0, "a stale body resets the streak");

    assert_eq!(
        fsm.on_success(&profile, true, false, 4 * NS)
            .expect("malformed body"),
        Quality::Missing,
        "and a 200 carrying a malformed body is the MALFORMED fault"
    );
    assert_eq!(fsm.clean_streak(), 0);
}

#[test]
fn a_conflicted_provider_is_not_healed_by_a_successful_poll() {
    let profile = default_profile().expect("profile");
    let finnhub = provider(PROVIDER_FINNHUB);
    let mut fsm = ProviderHealthFsm::new(finnhub, &profile, FRESHNESS_SLA_NS).expect("provider");
    assert_eq!(
        fsm.on_fault(&profile, FaultKind::FallbackConflict, 0)
            .expect("fault"),
        Quality::Conflicted
    );
    for step in 1..=10 {
        assert_eq!(
            fsm.on_success(&profile, true, true, step * NS)
                .expect("clean"),
            Quality::Conflicted,
            "a disagreement is not cured by one side answering again"
        );
    }
    assert_eq!(fsm.clean_streak(), 0);
    assert_eq!(
        fsm.clear_conflict(11 * NS).expect("resolved"),
        Quality::Degraded,
        "resolution drops to DEGRADED; health still has to be earned"
    );
    for step in 12..=14 {
        fsm.on_success(&profile, true, true, step * NS)
            .expect("clean");
    }
    assert_eq!(fsm.state(), Quality::Healthy);
}

#[test]
fn a_websocket_reconnect_alone_is_not_a_recovery() {
    let profile = default_profile().expect("profile");
    let ws = provider(PROVIDER_KIS_WS);
    let mut fsm = ProviderHealthFsm::new(ws, &profile, FRESHNESS_SLA_NS).expect("provider");
    fsm.on_gap_detected(0).expect("gap");
    assert_eq!(fsm.transient(), Some(RuntimeTransient::GapDetected));

    for step in 1..=5 {
        let state = fsm
            .on_success(&profile, true, true, step * NS)
            .expect("delta arrives");
        assert_ne!(
            state,
            Quality::Healthy,
            "no delta may heal a gapped stream before the resync"
        );
    }
    assert_eq!(fsm.clean_streak(), 0);

    fsm.on_resync_started(6 * NS).expect("resync");
    assert_eq!(fsm.transient(), Some(RuntimeTransient::Resyncing));
    fsm.on_resync_complete(7 * NS).expect("contiguous replay");
    assert_eq!(fsm.transient(), None);

    fsm.on_success(&profile, true, true, 8 * NS).expect("clean");
    fsm.on_success(&profile, true, true, 9 * NS).expect("clean");
    assert_ne!(fsm.state(), Quality::Healthy, "two of three");
    assert_eq!(
        fsm.on_success(&profile, true, true, 10 * NS)
            .expect("clean"),
        Quality::Healthy
    );
}

// --- capability state ------------------------------------------------------

#[test]
fn an_exact_fallback_can_carry_the_capability() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_KIS_REST, 0);
    let profile = orchestrator.profile().clone();
    orchestrator
        .health_mut(&provider(PROVIDER_KIS_WS))
        .expect("provider")
        .on_fault(&profile, FaultKind::Timeout, 10 * NS)
        .expect("fault");

    let status = orchestrator
        .capability_status("QUOTE.KRX.L2")
        .expect("routed");
    assert_eq!(status.state, Quality::Healthy);
    assert_eq!(
        status.transient, None,
        "the serving provider has no outstanding resync"
    );
    assert_eq!(
        status.serving,
        Serving::Fallback {
            provider: provider(PROVIDER_KIS_REST),
            equivalence: Equivalence::Exact,
        }
    );
    assert_eq!(status.class, CapabilityClass::NewEntry);
}

#[test]
fn a_partial_fallback_can_never_restore_healthy() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_FINNHUB, 0);
    let profile = orchestrator.profile().clone();
    orchestrator
        .health_mut(&provider(PROVIDER_SEC_EDGAR))
        .expect("provider")
        .on_fault(&profile, FaultKind::Timeout, 10 * NS)
        .expect("fault");

    let status = orchestrator
        .capability_status("FUNDAMENTALS.EPS_TTM")
        .expect("routed");
    assert_eq!(status.state, Quality::Degraded);
    assert_eq!(
        status.serving,
        Serving::Fallback {
            provider: provider(PROVIDER_FINNHUB),
            equivalence: Equivalence::Partial,
        }
    );
}

#[test]
fn a_none_equivalence_route_is_exactly_as_healthy_as_its_primary() {
    let mut orchestrator = orchestrator();
    let status = orchestrator
        .capability_status("POSITION.BROKER_TRUTH")
        .expect("routed");
    assert_eq!(status.state, Quality::Missing, "nothing received yet");
    assert_eq!(status.serving, Serving::None);
    assert_eq!(status.class, CapabilityClass::Protection);

    make_healthy(&mut orchestrator, PROVIDER_KIS_REST, 0);
    let status = orchestrator
        .capability_status("POSITION.BROKER_TRUTH")
        .expect("routed");
    assert_eq!(status.state, Quality::Healthy);
    assert_eq!(
        status.serving,
        Serving::Primary(provider(PROVIDER_KIS_REST))
    );
}

#[test]
fn a_material_disagreement_is_conflicted_and_picks_no_winner() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_SEC_EDGAR, 0);
    make_healthy(&mut orchestrator, PROVIDER_FINNHUB, 0);
    assert_eq!(
        orchestrator
            .capability_status("FUNDAMENTALS.EPS_TTM")
            .expect("routed")
            .state,
        Quality::Healthy
    );

    orchestrator
        .record_comparison("FUNDAMENTALS.EPS_TTM", ComparisonOutcome::MaterialConflict)
        .expect("routed");
    assert_eq!(
        orchestrator
            .capability_status("FUNDAMENTALS.EPS_TTM")
            .expect("routed")
            .state,
        Quality::Conflicted,
        "a healthy primary must not paper over a disagreement"
    );

    orchestrator
        .clear_conflict("FUNDAMENTALS.EPS_TTM", NS)
        .expect("routed");
    assert_eq!(
        orchestrator
            .capability_status("FUNDAMENTALS.EPS_TTM")
            .expect("routed")
            .state,
        Quality::Healthy
    );
}

/// A provider FSM that went `CONFLICTED` through the fault path must reach the
/// capability, and a healthy `EXACT` fallback must not hide it.
#[test]
fn a_conflict_on_the_provider_outranks_a_healthy_exact_fallback() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_KIS_REST, 0);
    let profile = orchestrator.profile().clone();
    orchestrator
        .health_mut(&provider(PROVIDER_KIS_WS))
        .expect("provider")
        .on_fault(&profile, FaultKind::FallbackConflict, 10 * NS)
        .expect("fault");

    let status = orchestrator
        .capability_status("QUOTE.KRX.L2")
        .expect("routed");
    assert_eq!(
        status.state,
        Quality::Conflicted,
        "the fallback being healthy is exactly what the disagreement is about"
    );
    assert_eq!(status.serving, Serving::Primary(provider(PROVIDER_KIS_WS)));

    orchestrator
        .clear_conflict("QUOTE.KRX.L2", 11 * NS)
        .expect("resolved");
    assert_eq!(
        orchestrator
            .capability_status("QUOTE.KRX.L2")
            .expect("routed")
            .state,
        Quality::Healthy,
        "the EXACT fallback carries it again once the conflict is resolved"
    );
}

#[test]
fn a_comparison_that_could_not_be_made_degrades_without_latching() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_SEC_EDGAR, 0);
    orchestrator
        .record_comparison("FUNDAMENTALS.EPS_TTM", ComparisonOutcome::Malformed)
        .expect("routed");
    assert_eq!(
        orchestrator
            .capability_status("FUNDAMENTALS.EPS_TTM")
            .expect("routed")
            .state,
        Quality::Degraded,
        "an uncomparable pair is not a disagreement, and not an agreement"
    );
    // No human needed: the next comparable pair clears it.
    orchestrator
        .record_comparison(
            "FUNDAMENTALS.EPS_TTM",
            ComparisonOutcome::EquivalentWithinTolerance,
        )
        .expect("routed");
    assert_eq!(
        orchestrator
            .capability_status("FUNDAMENTALS.EPS_TTM")
            .expect("routed")
            .state,
        Quality::Healthy
    );
}

#[test]
fn protection_and_new_entry_capabilities_are_reported_separately() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_KIS_REST, 0);
    let profile = orchestrator.profile().clone();
    // The realtime feed dies. It is the primary of a NEW_ENTRY capability.
    orchestrator
        .health_mut(&provider(PROVIDER_KIS_WS))
        .expect("provider")
        .on_fault(&profile, FaultKind::AuthFail, 4 * NS)
        .expect("fault");
    // And the exact fallback is gone too, so the capability really is down.
    // Its last good response is well inside the freshness SLA, so the
    // protection capability degrades rather than going stale.
    orchestrator
        .health_mut(&provider(PROVIDER_KIS_REST))
        .expect("provider")
        .on_fault(&profile, FaultKind::Timeout, 5 * NS)
        .expect("fault");

    let statuses = orchestrator.capability_statuses().expect("all routes");
    assert_eq!(statuses.len(), 3);
    let by_class = |class: CapabilityClass| {
        statuses
            .iter()
            .filter(|status| status.class == class)
            .count()
    };
    assert_eq!(by_class(CapabilityClass::NewEntry), 1);
    assert_eq!(by_class(CapabilityClass::Protection), 1);
    assert_eq!(by_class(CapabilityClass::Context), 1);

    // Each capability carries its own state; there is no single flag that
    // could tell a caller to stop managing an open position.
    let protection = statuses
        .iter()
        .find(|status| status.class == CapabilityClass::Protection)
        .expect("one protection capability");
    assert_eq!(protection.capability, "POSITION.BROKER_TRUTH");
    assert_eq!(protection.state, Quality::Degraded, "cache is still fresh");
    let new_entry = statuses
        .iter()
        .find(|status| status.class == CapabilityClass::NewEntry)
        .expect("one new-entry capability");
    assert_eq!(new_entry.state, Quality::Missing);
    assert_eq!(new_entry.serving, Serving::None);
}

#[test]
fn an_orchestrator_needs_a_fault_row_for_every_routed_provider() {
    assert!(matches!(
        Orchestrator::new(registry(), FaultProfile::new(), FRESHNESS_SLA_NS, 0),
        Err(ProviderError::UnknownProvider(_))
    ));
}

// --- the single call gate ---------------------------------------------------

#[test]
fn may_call_resolves_provider_budget_and_permit_in_one_place() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_KIS_WS, 0);

    let decision = orchestrator
        .may_call("QUOTE.KRX.L2", REQUIRED, NS)
        .expect("gate runs");
    let permit = match decision {
        CallDecision::Granted {
            provider: called,
            state,
            permit,
        } => {
            assert_eq!(called, provider(PROVIDER_KIS_WS));
            assert_eq!(state, Quality::Healthy);
            permit
        }
        other => panic!("expected a grant, got {other:?}"),
    };
    orchestrator.release(&permit).expect("release");
    assert_eq!(
        orchestrator
            .budget(&provider(PROVIDER_KIS_WS))
            .expect("budgeted")
            .daily_quota,
        4
    );
}

#[test]
fn may_call_refuses_when_nobody_can_serve() {
    let mut orchestrator = orchestrator();
    // Nothing has been received from either KIS provider yet.
    match orchestrator
        .may_call("QUOTE.KRX.L2", REQUIRED, NS)
        .expect("gate runs")
    {
        CallDecision::Refused {
            reason: RefusalReason::NoServingProvider { state },
        } => assert_eq!(state, Quality::Missing),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn may_call_reports_which_budget_gate_refused() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_KIS_WS, 0);
    // Rate ceiling is 2/s.
    for _ in 0..2 {
        assert!(matches!(
            orchestrator
                .may_call("QUOTE.KRX.L2", REQUIRED, NS)
                .expect("gate runs"),
            CallDecision::Granted { .. }
        ));
    }
    match orchestrator
        .may_call("QUOTE.KRX.L2", REQUIRED, NS)
        .expect("gate runs")
    {
        CallDecision::Refused {
            reason: RefusalReason::Budget { provider, kind },
        } => {
            assert_eq!(provider.as_str(), PROVIDER_KIS_WS);
            assert_eq!(kind, BudgetKind::RatePerSec);
        }
        other => panic!("expected a budget refusal, got {other:?}"),
    }
}

#[test]
fn may_call_refuses_to_escalate_a_routes_declared_priority() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_SEC_EDGAR, 0);
    // FUNDAMENTALS.EPS_TTM is declared OPTIONAL_RESEARCH.
    assert!(matches!(
        orchestrator.may_call("FUNDAMENTALS.EPS_TTM", REQUIRED, NS),
        Err(ProviderError::PriorityEscalation { .. })
    ));
    // Asking at or below the declared class is fine.
    assert!(matches!(
        orchestrator
            .may_call("FUNDAMENTALS.EPS_TTM", BudgetPriority::OptionalResearch, NS)
            .expect("gate runs"),
        CallDecision::Granted { .. }
    ));
    // A REQUIRED route may be called by lower-priority work.
    make_healthy(&mut orchestrator, PROVIDER_KIS_REST, 0);
    assert!(matches!(
        orchestrator
            .may_call(
                "POSITION.BROKER_TRUTH",
                BudgetPriority::OptionalResearch,
                2 * NS
            )
            .expect("gate runs"),
        CallDecision::Granted { .. }
    ));
}

#[test]
fn the_ledger_periods_are_reachable_through_the_orchestrator() {
    let mut orchestrator = orchestrator();
    make_healthy(&mut orchestrator, PROVIDER_KIS_WS, 0);
    for step in 0..4 {
        assert!(matches!(
            orchestrator
                .may_call("QUOTE.KRX.L2", REQUIRED, step * NS)
                .expect("gate runs"),
            CallDecision::Granted { .. }
        ));
    }
    assert!(matches!(
        orchestrator
            .may_call("QUOTE.KRX.L2", REQUIRED, 4 * NS)
            .expect("gate runs"),
        CallDecision::Refused {
            reason: RefusalReason::Budget {
                kind: BudgetKind::DailyQuota,
                ..
            }
        }
    ));
    orchestrator.ledger_mut().begin_day();
    assert!(matches!(
        orchestrator
            .may_call("QUOTE.KRX.L2", REQUIRED, 5 * NS)
            .expect("gate runs"),
        CallDecision::Granted { .. }
    ));
}

// --- conflict comparison ---------------------------------------------------

#[test]
fn compare_separates_tolerance_from_material_conflict_and_malformed() {
    let cents = |raw: i64| Fixed::new(raw, 2).expect("scale 2");
    assert_eq!(
        compare(cents(1_000), cents(1_005), cents(5)),
        ComparisonOutcome::EquivalentWithinTolerance
    );
    assert_eq!(
        compare(cents(1_000), cents(1_006), cents(5)),
        ComparisonOutcome::MaterialConflict
    );
    // Zero tolerance is meaningful; a negative one is not.
    assert_eq!(
        compare(cents(1_000), cents(1_000), cents(0)),
        ComparisonOutcome::EquivalentWithinTolerance
    );
    assert_eq!(
        compare(cents(1_000), cents(1_000), cents(-1)),
        ComparisonOutcome::Malformed
    );
    // Mixed scales are reconciled upward, never by dropping digits.
    assert_eq!(
        compare(Fixed::new(10, 0).expect("scale 0"), cents(1_001), cents(1)),
        ComparisonOutcome::EquivalentWithinTolerance
    );
    // An upward rescale that would overflow cannot be compared honestly.
    assert_eq!(
        compare(
            Fixed::new(i64::MAX, 0).expect("scale 0"),
            cents(0),
            cents(1)
        ),
        ComparisonOutcome::Malformed
    );
}

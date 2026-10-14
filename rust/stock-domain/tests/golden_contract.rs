//! Contract surface the W2 `stockcore` conformance test binds to
//! (S8A spec §4/§6/§8-1): enum `code()` strings, `contract_items()` ids,
//! identity validation. Additional to spec §3's nine golden tests — it exists
//! because the JSON schema and the Python wheel are checked against exactly
//! these strings.

use stock_domain::abi::{self, ABI_VERSION};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateState, CandidateTerminalReason};
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::feature::FeatureValueKind;
use stock_domain::human::HumanCommandState;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::ScenarioRevisionKind;
use stock_domain::schema_status::SchemaStatus;

/// The 47 ids `semantic_abi.v1.json` must carry as IMPLEMENTED
/// (spec §8-1, §9-2.9, §10-1).
const EXPECTED_IDS: [&str; 48] = [
    "abi.v1",
    "arrow.bars",
    "arrow.candidates",
    "arrow.corporate_actions",
    "arrow.decisions",
    "arrow.events",
    "arrow.features",
    "arrow.fundamentals",
    "arrow.relations",
    "arrow.segments",
    "arrow.symbol_master",
    "candidate.fsm",
    "candidate.identity",
    "candidate.terminal_reason.enum",
    "capital.reservation_class",
    "capital.reservation_saga",
    "capital_policy",
    "capital_request",
    "clock.enum",
    "data_authority.enum",
    "data_trigger.enum",
    "deadline",
    "discovery_axis.enum",
    "entry.fsm",
    "exec_mode",
    "execution.fsm",
    "family.enum",
    "feature.value_kind.enum",
    "fingerprint.v1",
    "human_command.fsm",
    "instrument.id",
    "ipc.domain.v1",
    "ipc.v1",
    "lake.layout",
    "market.enum",
    "numeric.fixed",
    "ordering_key",
    "package.v1",
    "pit4",
    "quality.enum",
    "reconcile.fsm",
    "scenario.envelope",
    "scenario.revision_kind.enum",
    "sqlite.execution",
    "sqlite.human",
    "sqlite.runtime",
    "sqlite.writer_lease",
    "timeframe.enum",
];

#[test]
fn abi_version_is_pinned() {
    assert_eq!(ABI_VERSION, "semantic_abi.v1");
}

#[test]
fn family_has_eight_cores_plus_unresolved() {
    assert_eq!(Family::ALL.len(), 9);
    let codes: Vec<&str> = Family::ALL.iter().map(|f| f.code()).collect();
    assert_eq!(
        codes,
        vec![
            "F01_TREND_CONTINUATION",
            "F02_BREAKOUT_CONTINUATION",
            "F03_BREAKOUT_FAILURE",
            "F04_PULLBACK_CONTINUATION",
            "F05_STRUCTURAL_BREAKDOWN",
            "F06_REVERSAL",
            "F07_RANGE_STATE",
            "F08_RECLAIM_RECOVERY",
            "UNRESOLVED",
        ]
    );
    // QUALITY is a discovery axis, never a family.
    assert!(!codes.contains(&"QUALITY"));
}

#[test]
fn family_from_code_round_trips_and_rejects_unknown() {
    for family in Family::ALL {
        assert_eq!(Family::from_code(family.code()).expect("known"), family);
        assert_eq!(family.to_string(), family.code());
    }
    assert!(matches!(
        Family::from_code("F09_MADE_UP"),
        Err(DomainError::UnknownCode(_))
    ));
}

#[test]
fn quality_vocabulary_is_the_six_declared_terms() {
    let codes: Vec<&str> = Quality::ALL.iter().map(|q| q.code()).collect();
    assert_eq!(
        codes,
        vec![
            "HEALTHY",
            "DEGRADED",
            "STALE",
            "MISSING",
            "UNSUPPORTED",
            "CONFLICTED",
        ]
    );
}

#[test]
fn remaining_enum_vocabularies_are_pinned() {
    assert_eq!(
        DiscoveryAxis::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec!["STRUCTURAL", "QUALITY", "ANOMALY"]
    );
    assert_eq!(
        DataAuthority::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec![
            "REQUIRED",
            "CONFIRMATORY",
            "RISK_ONLY",
            "CONTEXT_ONLY",
            "OFF"
        ]
    );
    assert_eq!(
        DataTrigger::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec!["SCHEDULED", "EVENT"]
    );
    assert_eq!(
        ExecutionMode::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec![
            "REPLAY",
            "SHADOW",
            "LIVE_DRY_RUN",
            "LIMITED_LIVE",
            "PRODUCTION_LIVE",
            "PAPER",
        ]
    );
    assert_eq!(
        MarketId::ALL.iter().map(|v| v.code()).collect::<Vec<_>>(),
        vec!["KR", "US"]
    );
    // STRATEGY.md 3-5 swing example: 60m primary, 1D/1W context, 15m/30m trigger.
    // 4h was retired in the v2 answer key and is deliberately absent.
    assert_eq!(
        Timeframe::ALL.iter().map(|v| v.code()).collect::<Vec<_>>(),
        vec!["S1", "M1", "M5", "M15", "M30", "H1", "D1", "W1"]
    );
    assert!(!Timeframe::ALL.iter().any(|tf| tf.code() == "H4"));
    assert_eq!(
        CandidateState::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec!["DISCOVERED", "OBSERVING", "SCENARIO_READY", "CLOSED"]
    );
    assert_eq!(
        CandidateTerminalReason::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec![
            "HORIZON_EXPIRED",
            "STRUCTURE_LOST",
            "EVIDENCE_STALE",
            "THESIS_INVALIDATED",
            "GRADE_DEMOTED",
            "SUPERSEDED",
            "LOT_CLOSED",
        ]
    );
    assert_eq!(
        ScenarioRevisionKind::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec![
            "SCENARIO_STRENGTHENED",
            "SCENARIO_WEAKENED",
            "SCENARIO_INVALIDATED",
        ]
    );
    assert_eq!(
        FeatureValueKind::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec!["RATIO", "STAT", "PROB", "PRICE", "MONEY", "QTY"]
    );
    assert_eq!(
        HumanCommandState::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec!["RECEIVED", "DISPATCHED", "APPLIED", "REJECTED"]
    );
    assert_eq!(MarketId::Kr.to_string(), "KR");
    assert_eq!(MarketId::Us.to_string(), "US");
}

#[test]
fn contract_items_are_exactly_the_declared_forty_two() {
    let items = abi::contract_items();
    let mut ids: Vec<&str> = items.iter().map(|i| i.id).collect();
    let mut expected: Vec<&str> = EXPECTED_IDS.to_vec();
    ids.sort_unstable();
    expected.sort_unstable();
    assert_eq!(ids, expected);

    let mut deduped = ids.clone();
    deduped.dedup();
    assert_eq!(deduped.len(), ids.len(), "contract ids must be unique");

    assert!(
        items.iter().all(|i| i.status == SchemaStatus::Implemented),
        "this crate only publishes items it actually implements"
    );
}

#[test]
fn schema_status_codes_are_pinned() {
    assert_eq!(
        SchemaStatus::ALL
            .iter()
            .map(|v| v.code())
            .collect::<Vec<_>>(),
        vec![
            "PROPOSED",
            "LOCKED_TARGET",
            "IMPLEMENTED",
            "VERIFIED",
            "DEPRECATED",
        ]
    );
}

#[test]
fn instrument_id_must_not_be_blank() {
    let id = InstrumentId::new("KRX:005930").expect("non-empty");
    assert_eq!(id.as_str(), "KRX:005930");
    assert_eq!(id.to_string(), "KRX:005930");
    for blank in ["", "   "] {
        assert!(matches!(
            InstrumentId::new(blank),
            Err(DomainError::InvalidInstrumentId)
        ));
    }
}

#[test]
fn a_blank_instrument_id_cannot_arrive_through_serde() {
    let good: InstrumentId = serde_json::from_str("\"KRX:005930\"").expect("valid");
    assert_eq!(good.as_str(), "KRX:005930");
    assert!(serde_json::from_str::<InstrumentId>("\"\"").is_err());
    assert_eq!(
        serde_json::to_string(&good).expect("serializable"),
        "\"KRX:005930\""
    );
}

#[test]
fn venue_symbol_validity_window_must_not_run_backwards() {
    let open_ended = VenueSymbol::new(MarketId::Kr, "005930", 0, None).expect("open ended");
    assert_eq!(open_ended.market(), MarketId::Kr);
    assert_eq!(open_ended.symbol(), "005930");
    assert_eq!(open_ended.valid_from_ns(), 0);
    assert!(open_ended.valid_to_ns().is_none());
    assert!(open_ended.is_valid_at(i64::MAX));

    let retired = VenueSymbol::new(MarketId::Us, "OLD", 10, Some(20)).expect("closed window");
    assert!(!retired.is_valid_at(9));
    assert!(retired.is_valid_at(10));
    assert!(!retired.is_valid_at(20));

    assert!(VenueSymbol::new(MarketId::Kr, "005930", 10, Some(9)).is_err());
    assert!(VenueSymbol::new(MarketId::Us, "", 0, None).is_err());
}

#[test]
fn a_backwards_venue_window_cannot_arrive_through_serde() {
    let good = VenueSymbol::new(MarketId::Kr, "005930", 10, Some(20)).expect("valid");
    let json = serde_json::to_string(&good).expect("serializable");
    assert_eq!(
        serde_json::from_str::<VenueSymbol>(&json).expect("round trip"),
        good
    );
    let backwards = json.replace("\"valid_to_ns\":20", "\"valid_to_ns\":9");
    assert!(serde_json::from_str::<VenueSymbol>(&backwards).is_err());
}

/// STRATEGY.md:150 — one `management_owner_strategy` per lot/tranche, attributed
/// to `originating_scenario_id/revision`. A pin without an owner would let two
/// position managers touch the same lot.
#[test]
fn a_position_pin_names_its_single_management_owner() {
    let pin = PositionPin::new(
        "S04_SWING_BREAKOUT@1.0.0".to_string(),
        "0".repeat(64),
        "1.0.0".to_string(),
        "SCN-77".to_string(),
        3,
        "pm.swing.v1".to_string(),
        "ENT-9".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("owner present");
    assert_eq!(pin.management_owner_strategy(), "S04_SWING_BREAKOUT");
    assert_eq!(pin.originating_scenario_revision(), 3);

    assert!(matches!(
        PositionPin::new(
            "S04_SWING_BREAKOUT@1.0.0".to_string(),
            "0".repeat(64),
            "1.0.0".to_string(),
            "SCN-77".to_string(),
            3,
            "pm.swing.v1".to_string(),
            "ENT-9".to_string(),
            "   ".to_string(),
        ),
        Err(DomainError::MissingField(_))
    ));
}

#[test]
fn an_ownerless_position_pin_cannot_arrive_through_serde() {
    let pin = PositionPin::new(
        "S04_SWING_BREAKOUT@1.0.0".to_string(),
        "0".repeat(64),
        "1.0.0".to_string(),
        "SCN-77".to_string(),
        3,
        "pm.swing.v1".to_string(),
        "ENT-9".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("owner present");
    let json = serde_json::to_string(&pin).expect("serializable");
    assert_eq!(
        serde_json::from_str::<PositionPin>(&json).expect("round trip"),
        pin
    );

    let ownerless = json.replace(
        "\"management_owner_strategy\":\"S04_SWING_BREAKOUT\"",
        "\"management_owner_strategy\":\"\"",
    );
    assert_ne!(ownerless, json, "the replacement must actually apply");
    assert!(serde_json::from_str::<PositionPin>(&ownerless).is_err());
}

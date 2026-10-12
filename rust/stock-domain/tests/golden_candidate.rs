//! Golden (S8A spec §9-1/§10-1 candidate, IN-0013 P0): candidate identity and
//! terminal lifecycle.
//!
//! `STRATEGY.md:151` fixes the identity as
//! `instrument_id + strategy_id/version + structural_scope + horizon +
//! discovery_epoch`, so that "the same symbol and strategy on a new breakout
//! cycle is a new candidate_id" and an expired candidate cannot be revived.
//! §4 makes the expiry reason durable.

use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::error::DomainError;
use stock_domain::scenario::Horizon;

fn id() -> CandidateId {
    CandidateId::new(
        "KRX:005930",
        "S04_SWING_BREAKOUT",
        "1.0.0",
        "DAILY_BASE",
        Horizon::Weeks,
        7,
    )
    .expect("valid identity")
}

#[test]
fn closed_is_the_only_terminal_state() {
    assert_eq!(CandidateState::ALL.len(), 4);
    assert_eq!(
        CandidateState::ALL
            .iter()
            .map(|s| s.code())
            .collect::<Vec<_>>(),
        vec!["DISCOVERED", "OBSERVING", "SCENARIO_READY", "CLOSED"]
    );
    for state in CandidateState::ALL {
        assert_eq!(
            state.is_terminal(),
            state == CandidateState::Closed,
            "{state}"
        );
    }
}

#[test]
fn every_live_state_can_close_and_nothing_leaves_closed() {
    for live in [
        CandidateState::Discovered,
        CandidateState::Observing,
        CandidateState::ScenarioReady,
    ] {
        assert!(
            live.can_transition(CandidateState::Closed),
            "{live} must be closable"
        );
    }
    for to in CandidateState::ALL {
        assert!(
            !CandidateState::Closed.can_transition(to),
            "CLOSED -> {to} must fail closed"
        );
    }
    assert!(matches!(
        CandidateState::Closed.transition(CandidateState::Observing),
        Err(DomainError::InvalidTransition)
    ));
}

#[test]
fn forward_progress_is_still_one_step_at_a_time() {
    assert!(CandidateState::Discovered.can_transition(CandidateState::Observing));
    assert!(CandidateState::Observing.can_transition(CandidateState::ScenarioReady));
    assert!(!CandidateState::Discovered.can_transition(CandidateState::ScenarioReady));
    assert!(!CandidateState::ScenarioReady.can_transition(CandidateState::Observing));
    assert!(!CandidateState::Observing.can_transition(CandidateState::Observing));
}

#[test]
fn terminal_reason_vocabulary_is_pinned() {
    assert_eq!(
        CandidateTerminalReason::ALL
            .iter()
            .map(|r| r.code())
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
        CandidateTerminalReason::from_code("HORIZON_EXPIRED").expect("known"),
        CandidateTerminalReason::HorizonExpired
    );
    assert!(matches!(
        CandidateTerminalReason::from_code("BECAUSE"),
        Err(DomainError::UnknownCode(_))
    ));
}

/// All six identity elements of `STRATEGY.md:151`, none of them optional.
#[test]
fn candidate_id_carries_all_six_identity_elements() {
    let id = id();
    assert_eq!(
        id.as_str(),
        "KRX:005930:S04_SWING_BREAKOUT@1.0.0:DAILY_BASE:WEEKS:7"
    );
    assert_eq!(id.instrument_id(), "KRX:005930");
    assert_eq!(id.strategy_id(), "S04_SWING_BREAKOUT");
    assert_eq!(id.strategy_version(), "1.0.0");
    assert_eq!(id.structural_scope(), "DAILY_BASE");
    assert_eq!(id.horizon(), Horizon::Weeks);
    assert_eq!(id.discovery_epoch(), 7);
}

/// Each element is part of identity, so changing any one of them is a different
/// candidate — not a mutation of the existing one.
#[test]
fn every_element_changes_the_identity() {
    let base = id();
    let variants = [
        CandidateId::new(
            "KRX:000660",
            "S04_SWING_BREAKOUT",
            "1.0.0",
            "DAILY_BASE",
            Horizon::Weeks,
            7,
        ),
        CandidateId::new(
            "KRX:005930",
            "S06_SWING_TREND_FOLLOW",
            "1.0.0",
            "DAILY_BASE",
            Horizon::Weeks,
            7,
        ),
        CandidateId::new(
            "KRX:005930",
            "S04_SWING_BREAKOUT",
            "1.1.0",
            "DAILY_BASE",
            Horizon::Weeks,
            7,
        ),
        CandidateId::new(
            "KRX:005930",
            "S04_SWING_BREAKOUT",
            "1.0.0",
            "WEEKLY_BASE",
            Horizon::Weeks,
            7,
        ),
        CandidateId::new(
            "KRX:005930",
            "S04_SWING_BREAKOUT",
            "1.0.0",
            "DAILY_BASE",
            Horizon::Days,
            7,
        ),
        CandidateId::new(
            "KRX:005930",
            "S04_SWING_BREAKOUT",
            "1.0.0",
            "DAILY_BASE",
            Horizon::Weeks,
            8,
        ),
    ];
    for variant in variants {
        let variant = variant.expect("valid identity");
        assert_ne!(base, variant, "{} must differ from base", variant.as_str());
    }
}

/// New evidence after a horizon expiry is a new epoch, hence a different id —
/// the same id can never be re-activated.
#[test]
fn a_new_epoch_is_a_different_candidate() {
    let first = id();
    let second = CandidateId::new(
        "KRX:005930",
        "S04_SWING_BREAKOUT",
        "1.0.0",
        "DAILY_BASE",
        Horizon::Weeks,
        8,
    )
    .expect("valid identity");
    assert_ne!(first, second);
    assert_eq!(first.instrument_id(), second.instrument_id());
    assert_eq!(first.discovery_epoch() + 1, second.discovery_epoch());
}

#[test]
fn candidate_id_rejects_malformed_parts() {
    let cases: [(&str, &str, &str, &str); 7] = [
        ("", "S04", "1.0.0", "DAILY_BASE"),
        ("KRX:005930", "", "1.0.0", "DAILY_BASE"),
        ("KRX:005930", "S04", "", "DAILY_BASE"),
        ("KRX:005930", "S04", "1.0.0", ""),
        // A colon would make the right-to-left parse ambiguous.
        ("KRX:005930", "S04:X", "1.0.0", "DAILY_BASE"),
        ("KRX:005930", "S04", "1.0:0", "DAILY_BASE"),
        // `@` separates strategy_id from strategy_version.
        ("KRX:005930", "S04", "1.0.0", "DAILY@BASE"),
    ];
    for (instrument, strategy, version, scope) in cases {
        assert!(
            matches!(
                CandidateId::new(instrument, strategy, version, scope, Horizon::Weeks, 1),
                Err(DomainError::InvalidCandidateId)
            ),
            "({instrument:?}, {strategy:?}, {version:?}, {scope:?}) must be refused"
        );
    }
}

#[test]
fn candidate_id_parse_accepts_only_the_canonical_spelling() {
    let id = id();
    assert_eq!(CandidateId::parse(id.as_str()).expect("round trip"), id);

    for bad in [
        "",
        "CND-1",
        "KRX:005930",
        "KRX:005930:S04_SWING_BREAKOUT:DAILY_BASE:WEEKS:7", // no @version
        "KRX:005930:S04@1.0.0:DAILY_BASE:WEEKS",            // no epoch
        "KRX:005930:S04@1.0.0:DAILY_BASE:WEEKS:notanumber",
        "KRX:005930:S04@1.0.0:DAILY_BASE:WEEKS:-1",
        "KRX:005930:S04@1.0.0:DAILY_BASE:WEEKS:007", // non-canonical epoch
        "KRX:005930:S04@1.0.0:DAILY_BASE:FORTNIGHT:7", // not a Horizon code
        "KRX:005930:S04@1.0.0::WEEKS:7",             // blank scope
        "KRX:005930:@1.0.0:DAILY_BASE:WEEKS:7",      // blank strategy_id
        "KRX:005930:S04@:DAILY_BASE:WEEKS:7",        // blank version
        ":S04@1.0.0:DAILY_BASE:WEEKS:7",             // blank instrument
    ] {
        assert!(
            matches!(
                CandidateId::parse(bad),
                Err(DomainError::InvalidCandidateId)
            ),
            "{bad:?} must be refused"
        );
    }
}

#[test]
fn candidate_id_round_trips_as_a_plain_string() {
    let id = id();
    let json = serde_json::to_string(&id).expect("serializable");
    assert_eq!(
        json,
        "\"KRX:005930:S04_SWING_BREAKOUT@1.0.0:DAILY_BASE:WEEKS:7\""
    );
    assert_eq!(
        serde_json::from_str::<CandidateId>(&json).expect("round trip"),
        id
    );
    assert!(serde_json::from_str::<CandidateId>("\"CND-1\"").is_err());
}

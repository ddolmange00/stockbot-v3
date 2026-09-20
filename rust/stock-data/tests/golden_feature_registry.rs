//! Golden: feature registry contract (IMP-20 §3~§5, IN-0032/IN-0067).
//!
//! Warmup is MISSING with a reason, never an early number; a spec's meaning
//! version is immutable; the compiler's kind check distinguishes "unknown
//! feature" from "wrong kind"; every built-in id has a real producer in this
//! crate.

use stock_data::error::KernelError;
use stock_data::feature_registry::{
    FeatureDatum, FeatureId, FeatureRegistry, FeatureSpec, FeatureValue, MissingReason, SemVer,
    Unit, builtin_registry,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::feature::FeatureValueKind;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

fn spec(id: &str, kind: FeatureValueKind, unit: Unit, min_obs: u32) -> FeatureSpec {
    FeatureSpec {
        id: FeatureId::new(id).expect("valid id"),
        version: SemVer::parse("1.0.0").expect("semver"),
        kind,
        unit,
        timeframe: Timeframe::D1,
        min_observations: min_obs,
        min_sessions: min_obs,
        producer_version: SemVer::parse("1.0.0").expect("semver"),
        max_staleness_ms: 1_000,
    }
}

#[test]
fn feature_id_and_semver_are_validated_at_the_boundary() {
    assert!(FeatureId::new("atr_14").is_ok());
    assert!(FeatureId::new("ATR").is_err());
    assert!(FeatureId::new("").is_err());
    assert!(FeatureId::new("atr-14").is_err());
    assert_eq!(SemVer::parse("1.2.3").expect("ok").to_string(), "1.2.3");
    assert!(SemVer::parse("1.2").is_err());
    assert!(SemVer::parse("a.b.c").is_err());
    assert!(SemVer::parse("1.10.0").expect("ok") > SemVer::parse("1.9.9").expect("ok"));
    let json = serde_json::to_string(&SemVer::parse("2.0.1").expect("ok")).expect("ser");
    assert_eq!(json, "\"2.0.1\"");
    assert!(serde_json::from_str::<SemVer>("\"2.0\"").is_err());
}

#[test]
fn spec_kind_must_agree_with_unit() {
    assert!(
        spec("x", FeatureValueKind::Ratio, Unit::Percent, 1)
            .validate()
            .is_ok()
    );
    assert!(
        spec("x", FeatureValueKind::Stat, Unit::Ratio, 1)
            .validate()
            .is_ok()
    );
    assert!(
        spec("x", FeatureValueKind::Price, Unit::Price, 1)
            .validate()
            .is_ok()
    );
    assert!(matches!(
        spec("x", FeatureValueKind::Price, Unit::Percent, 1).validate(),
        Err(KernelError::InvalidParameter { name: "kind", .. })
    ));
    assert!(matches!(
        spec("x", FeatureValueKind::Ratio, Unit::Ratio, 0).validate(),
        Err(KernelError::InvalidParameter {
            name: "min_observations",
            ..
        })
    ));
}

#[test]
fn spec_requires_at_least_one_session() {
    let mut zero_sessions = spec("x", FeatureValueKind::Ratio, Unit::Ratio, 5);
    zero_sessions.min_sessions = 0;
    assert!(matches!(
        zero_sessions.validate(),
        Err(KernelError::InvalidParameter {
            name: "min_sessions",
            ..
        })
    ));
}

/// IN-0067: observations alone do not discharge warmup — the completed-session
/// count is enforced independently, so 15 intraday observations from 2 sessions
/// cannot be promoted when the spec asks for 15 sessions.
#[test]
fn enough_observations_but_too_few_sessions_is_still_warmup() {
    let s = spec("atr_14", FeatureValueKind::Stat, Unit::Ratio, 15); // min_sessions = 15
    let early = FeatureDatum::present(
        &s,
        FeatureValue::Stat(5.5),
        Quality::Healthy,
        1_000,
        15,
        2,
        "rev-1",
    );
    assert!(matches!(
        early,
        Err(KernelError::InvalidParameter {
            name: "sessions_n",
            ..
        })
    ));
    let ok = FeatureDatum::present(
        &s,
        FeatureValue::Stat(5.5),
        Quality::Healthy,
        1_000,
        15,
        15,
        "rev-1",
    )
    .expect("both thresholds met");
    assert_eq!(ok.sessions_n, Some(15));
    let warm = FeatureDatum::missing(&s, MissingReason::Warmup, 1_000, Some(15), Some(2), "rev-1");
    assert_eq!(warm.value, None);
    assert_eq!(warm.sessions_n, Some(2));
}

/// IMP-20 Acceptance "look-ahead fixture PASS": knowledge that became available
/// after the decision instant is refused as a PIT violation, not aged to zero.
#[test]
fn future_availability_at_decision_time_is_a_pit_violation() {
    let s = spec("z", FeatureValueKind::Stat, Unit::Ratio, 1);
    let d = FeatureDatum::present(
        &s,
        FeatureValue::Stat(1.0),
        Quality::Healthy,
        5_000,
        1,
        1,
        "r",
    )
    .expect("ok");
    assert_eq!(
        d.effective_quality(&s, 5_000)
            .expect("same instant is knowable"),
        Quality::Healthy
    );
    assert!(matches!(
        d.effective_quality(&s, 4_999),
        Err(KernelError::Domain(DomainError::PitOrderViolation))
    ));
    // The refusal does not depend on quality: a MISSING datum from the future is
    // still not knowable.
    let m = FeatureDatum::missing(&s, MissingReason::NoInput, 5_000, None, None, "r");
    assert!(matches!(
        m.effective_quality(&s, 4_999),
        Err(KernelError::Domain(DomainError::PitOrderViolation))
    ));
}

#[test]
fn a_version_meaning_is_immutable() {
    let mut reg = FeatureRegistry::new();
    let a = spec("atr_14", FeatureValueKind::Stat, Unit::Ratio, 15);
    reg.register(a.clone()).expect("first");
    reg.register(a.clone())
        .expect("identical re-register is a no-op");
    assert_eq!(reg.len(), 1);
    let mut b = a.clone();
    b.min_observations = 16;
    assert!(reg.register(b).is_err());
    let mut v2 = a.clone();
    v2.version = SemVer::parse("2.0.0").expect("semver");
    v2.min_observations = 16;
    reg.register(v2.clone()).expect("new version is fine");
    assert_eq!(reg.latest(&a.id).expect("latest").version, v2.version);
    assert_eq!(reg.get(&a.id, a.version), Some(&a));
    assert!(reg.latest(&FeatureId::new("nope").expect("id")).is_none());
}

#[test]
fn compiler_kind_check_separates_unknown_from_mismatch() {
    let reg = builtin_registry().expect("builtin");
    let atr = FeatureId::new("atr_14").expect("id");
    let v1 = SemVer::parse("1.0.0").expect("semver");
    assert!(reg.check_kind(&atr, v1, FeatureValueKind::Stat).is_ok());
    let wrong = reg.check_kind(&atr, v1, FeatureValueKind::Price);
    assert!(matches!(
        wrong,
        Err(KernelError::InvalidParameter { name: "kind", .. })
    ));
    let unknown = reg.check_kind(
        &FeatureId::new("ghost").expect("id"),
        v1,
        FeatureValueKind::Stat,
    );
    assert!(matches!(
        unknown,
        Err(KernelError::InvalidParameter {
            name: "feature_id",
            ..
        })
    ));
    let v9 = SemVer::parse("9.0.0").expect("semver");
    assert!(reg.check_kind(&atr, v9, FeatureValueKind::Stat).is_err());
}

#[test]
fn warmup_is_missing_with_a_reason_never_an_early_number() {
    let s = spec("atr_14", FeatureValueKind::Stat, Unit::Ratio, 15);
    let d = FeatureDatum::missing(&s, MissingReason::Warmup, 1_000, Some(10), Some(2), "rev-1");
    assert_eq!(d.value, None);
    assert_eq!(d.quality, Quality::Missing);
    assert_eq!(d.missing_reason, Some(MissingReason::Warmup));
    assert_eq!(d.sample_n, Some(10));
    // A present value below the warmup threshold is refused outright.
    let early = FeatureDatum::present(
        &s,
        FeatureValue::Stat(5.5),
        Quality::Healthy,
        1_000,
        10,
        10,
        "rev-1",
    );
    assert!(matches!(
        early,
        Err(KernelError::InvalidParameter {
            name: "sample_n",
            ..
        })
    ));
    let ok = FeatureDatum::present(
        &s,
        FeatureValue::Stat(5.5),
        Quality::Healthy,
        1_000,
        15,
        15,
        "rev-1",
    )
    .expect("enough observations");
    assert_eq!(ok.value, Some(FeatureValue::Stat(5.5)));
    assert_eq!(ok.feature_version, s.version);
    // Serialized shape keeps `value: null` rather than dropping or zeroing it.
    let json = serde_json::to_value(&d).expect("ser");
    assert!(json["value"].is_null());
    assert_eq!(json["quality"], "MISSING");
    assert_eq!(json["missing_reason"], "Warmup");
}

#[test]
fn present_value_refuses_kind_mismatch_nan_and_contradictory_quality() {
    let s = spec("px", FeatureValueKind::Price, Unit::Price, 1);
    let px = FeatureValue::Price(Fixed::new(71_500, 0).expect("fixed"));
    assert!(FeatureDatum::present(&s, px, Quality::Healthy, 0, 1, 1, "r").is_ok());
    assert!(
        FeatureDatum::present(&s, FeatureValue::Stat(1.0), Quality::Healthy, 0, 1, 1, "r").is_err()
    );
    assert!(FeatureDatum::present(&s, px, Quality::Missing, 0, 1, 1, "r").is_err());
    let f = spec("z", FeatureValueKind::Stat, Unit::Ratio, 1);
    assert!(matches!(
        FeatureDatum::present(
            &f,
            FeatureValue::Stat(f64::NAN),
            Quality::Healthy,
            0,
            1,
            1,
            "r"
        ),
        Err(KernelError::NonFinite(_))
    ));
}

#[test]
fn staleness_is_judged_at_decision_time() {
    let s = spec("z", FeatureValueKind::Stat, Unit::Ratio, 1); // max_staleness 1 000 ms
    let d = FeatureDatum::present(&s, FeatureValue::Stat(1.0), Quality::Healthy, 0, 1, 1, "r")
        .expect("ok");
    assert_eq!(
        d.effective_quality(&s, 1_000_000_000).expect("ok"),
        Quality::Healthy
    ); // exactly 1 s
    assert_eq!(
        d.effective_quality(&s, 1_000_000_001).expect("ok"),
        Quality::Stale
    );
    let m = FeatureDatum::missing(&s, MissingReason::NoInput, 0, None, None, "r");
    assert_eq!(
        m.effective_quality(&s, i64::MAX).expect("ok"),
        Quality::Missing
    );
}

#[test]
fn every_builtin_feature_names_a_producer_in_this_crate() {
    let reg = builtin_registry().expect("builtin");
    let ids: Vec<&str> = reg.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "atr_14",
            "avg_volume_20",
            "bb_lower_20_2",
            "bb_mid_20_2",
            "bb_upper_20_2",
            "market_rv20_pctile",
            "market_trend_vote",
            "rsi_14",
            "sma_120",
            "sma_20",
            "sma_240",
            "sma_5",
            "sma_60",
        ]
    );
    // Warmup thresholds mirror the Python `period + 1` / `window` rules.
    let get = |id: &str| {
        reg.latest(&FeatureId::new(id).expect("id"))
            .expect("registered")
            .min_observations
    };
    assert_eq!(get("atr_14"), 15);
    assert_eq!(get("rsi_14"), 15);
    assert_eq!(get("sma_20"), 20);
    assert_eq!(get("avg_volume_20"), 20);
    for s in reg.iter() {
        s.validate().expect("every builtin spec validates");
    }
}

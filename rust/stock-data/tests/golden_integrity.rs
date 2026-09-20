//! Hand-computed fixtures and Python parity for all 11 public kernel functions.
//! Python evidence obtained with `.venv/Scripts/python.exe -B -` importing the
//! original stockbot.market_data.bar_integrity functions (no replacement math).

use chrono::{NaiveDate, TimeZone};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use stock_data::bar::Bar;
use stock_data::calendar::{TradingDayVerdict, session::market_tz};
use stock_data::error::KernelError;
use stock_data::integrity::*;
use stock_data::integrity::{BarIntegrityVerdict as V, IntegrityCode as C};
use stock_domain::{
    market::MarketId,
    numeric::{Fixed, Price},
};

fn day(n: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 9, n).unwrap()
}
fn ts(market: MarketId, label: &str) -> i64 {
    market_tz(market)
        .from_local_datetime(&parse_bar_label(label).unwrap())
        .single()
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}
fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).unwrap()
}
fn bar(market: MarketId, label: &str, raw: i64) -> Bar {
    let price = px(raw);
    Bar::new(ts(market, label), price, price, price, price, 1).unwrap()
}
fn daily(ns: &[u32]) -> Vec<Bar> {
    ns.iter()
        .map(|d| bar(MarketId::Kr, &format!("2026-09-{d:02} 15:30"), 100))
        .collect()
}
struct Calendar {
    unknown: BTreeSet<NaiveDate>,
    closed: BTreeSet<NaiveDate>,
}
impl TradingDayVerdict for Calendar {
    fn is_open_day(&self, d: NaiveDate) -> Option<bool> {
        if self.unknown.contains(&d) {
            None
        } else {
            Some(!self.closed.contains(&d))
        }
    }
}
fn calendar() -> Calendar {
    Calendar {
        unknown: BTreeSet::new(),
        closed: BTreeSet::new(),
    }
}
fn intraday_spec(market: MarketId, minutes: u16) -> IntradayIntegritySpec {
    IntradayIntegritySpec {
        market,
        minutes,
        cutoff_ns: None,
        early_close_sessions: BTreeSet::new(),
        require_regular_only: false,
        price_basis: None,
        age_seconds: None,
    }
}
fn minute_bars(minutes: &[u32]) -> Vec<Bar> {
    minutes
        .iter()
        .map(|m| bar(MarketId::Us, &format!("2026-09-14 09:{m:02}"), 100))
        .collect()
}
fn closes(values: &[i64]) -> BTreeMap<NaiveDate, Price> {
    values
        .iter()
        .enumerate()
        .map(|(i, v)| (day(14 + i as u32), px(*v)))
        .collect()
}
fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
}

#[test]
fn daily_gap_has_exact_python_wire_shape() {
    // Three expected sessions, two observed: 2/3 coverage; one missing run of 1.
    // Python command: show('gap', daily_series_integrity(['20260914','20260916'],
    // expected_sessions=['20260914','20260915','20260916']))
    // gap={"age_seconds": null, "codes": ["SESSION_BARS_MISSING"], "coverage": 0.6666666666666666, "cross_tf_dev_pct": null, "expected_bars": 3, "gap_count": 1, "max_gap_bars": 1, "missing_sample": ["20260915"], "observed_bars": 2, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": null, "verdict": "GAPPED"}
    let result = daily_series_integrity(
        &daily(&[14, 16]),
        MarketId::Kr,
        Some(&calendar()),
        &DailyIntegritySpec::default(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        json!({
            "schema_version":"bar_integrity.v1", "verdict":"GAPPED", "codes":["SESSION_BARS_MISSING"],
            "expected_bars":3, "observed_bars":2, "gap_count":1, "coverage":2.0/3.0,
            "max_gap_bars":1, "age_seconds":null, "session_mix":null, "missing_sample":["20260915"],
            "price_basis":null, "cross_tf_dev_pct":null
        })
    );
    assert_eq!(result.schema_version(), BAR_INTEGRITY_SCHEMA_VERSION);
}

#[test]
fn daily_stale_and_pit_severity_keep_every_reason_in_order() {
    // Python stale={"age_seconds": null, "codes": ["SERIES_BEHIND_LATEST_SESSION"], "coverage": 1.0, "cross_tf_dev_pct": null, "expected_bars": 1, "gap_count": 0, "max_gap_bars": 0, "missing_sample": null, "observed_bars": 1, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": null, "verdict": "STALE"}
    let stale = DailyIntegritySpec {
        latest_completed_session: Some(day(16)),
        ..Default::default()
    };
    let result =
        daily_series_integrity(&daily(&[14]), MarketId::Kr, Some(&calendar()), &stale).unwrap();
    assert_eq!(result.verdict(), V::Stale);
    assert_eq!(result.codes(), &[C::SeriesBehindLatestSession]);
    assert_eq!(result.metrics().coverage, Some(1.0));
    // Python pit={"age_seconds": null, "codes": ["SESSION_BARS_MISSING", "SERIES_BEHIND_LATEST_SESSION", "BAR_AFTER_PIT_CUTOFF", "PRICE_BASIS_BOUNDARY_CROSSED"], "coverage": 0.6666666666666666, "cross_tf_dev_pct": null, "expected_bars": 3, "gap_count": 1, "max_gap_bars": 1, "missing_sample": ["20260915"], "observed_bars": 2, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": null, "verdict": "LOOKAHEAD"}
    let spec = DailyIntegritySpec {
        latest_completed_session: Some(day(17)),
        pit_cutoff_ns: Some(ts(MarketId::Kr, "2026-09-15")),
        price_basis_boundary: true,
        ..Default::default()
    };
    let result =
        daily_series_integrity(&daily(&[14, 16]), MarketId::Kr, Some(&calendar()), &spec).unwrap();
    assert_eq!(result.verdict(), V::Lookahead);
    assert_eq!(
        result.codes(),
        &[
            C::SessionBarsMissing,
            C::SeriesBehindLatestSession,
            C::BarAfterPitCutoff,
            C::PriceBasisBoundaryCrossed
        ]
    );
}

#[test]
fn unknown_calendar_is_not_a_closed_day_or_complete() {
    // Python unknown={"age_seconds": null, "codes": ["EXPECTED_BARS_UNKNOWN"], "coverage": null, "cross_tf_dev_pct": null, "expected_bars": null, "gap_count": null, "max_gap_bars": null, "missing_sample": null, "observed_bars": 2, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": null, "verdict": "UNKNOWN"}
    let cal = Calendar {
        unknown: BTreeSet::from([day(15)]),
        ..calendar()
    };
    assert_eq!(
        expected_sessions_between(day(14), day(16), &cal).unwrap(),
        None
    );
    for source in [Some(&cal as &dyn TradingDayVerdict), None] {
        let result = daily_series_integrity(
            &daily(&[14, 16]),
            MarketId::Kr,
            source,
            &DailyIntegritySpec::default(),
        )
        .unwrap();
        assert_eq!(result.verdict(), V::Unknown);
        assert_eq!(result.codes(), &[C::ExpectedBarsUnknown]);
        assert_eq!(result.metrics().expected_bars, None);
        assert_eq!(result.metrics().coverage, None);
    }
    let closed = Calendar {
        closed: BTreeSet::from([day(15)]),
        ..calendar()
    };
    assert!(
        daily_series_integrity(
            &daily(&[14, 16]),
            MarketId::Kr,
            Some(&closed),
            &DailyIntegritySpec::default()
        )
        .unwrap()
        .is_complete()
    );
    assert_eq!(
        expected_sessions_between(day(16), day(14), &cal).unwrap(),
        Some(vec![])
    );
    assert_eq!(
        expected_sessions_between(day(14), day(14), &cal).unwrap(),
        Some(vec![day(14)])
    );
    assert_eq!(
        expected_sessions_between(NaiveDate::MAX, NaiveDate::MAX, &calendar()).unwrap(),
        Some(vec![NaiveDate::MAX])
    );
}

#[test]
fn daily_age_boundary_and_local_date_pit_are_exact() {
    // age == limit is allowed; only age > limit is stale. Date-only PIT allows
    // a later instant on the same local date, even if its UTC date differs.
    let mut spec = DailyIntegritySpec {
        age_seconds: Some(as_of_age_seconds(120_000_000_000, 60_000_000_000)),
        max_age_seconds: Some(60.0),
        pit_cutoff_ns: Some(ts(MarketId::Kr, "2026-09-14")),
        ..Default::default()
    };
    assert!(
        daily_series_integrity(&daily(&[14]), MarketId::Kr, Some(&calendar()), &spec)
            .unwrap()
            .is_complete()
    );
    spec.age_seconds = Some(60.001);
    let result =
        daily_series_integrity(&daily(&[14]), MarketId::Kr, Some(&calendar()), &spec).unwrap();
    assert_eq!(result.codes(), &[C::AsOfAgeExceeded]);
    assert_eq!(as_of_age_seconds(0, 1_000_000_000), -1.0);
    assert!(as_of_age_seconds(i64::MAX, i64::MIN).is_finite());
    spec.age_seconds = None;
    spec.price_basis = Some(price_basis_of(None).to_owned());
    assert_eq!(
        daily_series_integrity(&daily(&[14]), MarketId::Kr, Some(&calendar()), &spec)
            .unwrap()
            .codes(),
        &[C::PriceBasisUnknown]
    );
}

#[test]
fn coverage_trims_outside_observation_deduplicates_and_caps_samples() {
    // Expected 13..19; observed 14,17,18. Interior 14..18: five slots, two
    // missing (15,16), longest run 2, coverage 3/5. No prelisting/tail gaps.
    let expected: Vec<_> = (13..=19).map(day).collect();
    let coverage =
        interior_session_coverage(&[day(18), day(14), day(17), day(14)], &expected).unwrap();
    assert_eq!(
        coverage,
        SessionCoverage {
            expected_bars: 5,
            observed_bars: 3,
            gap_count: 2,
            coverage: 0.6,
            max_gap_bars: 2,
            missing: vec![day(15), day(16)]
        }
    );
    let result = daily_series_integrity(
        &daily(&[1, 30]),
        MarketId::Kr,
        Some(&calendar()),
        &DailyIntegritySpec::default(),
    )
    .unwrap();
    assert_eq!(result.metrics().gap_count, Some(28));
    assert_eq!(result.metrics().missing_sample.len(), MISSING_SAMPLE_CAP);
    assert_eq!(result.metrics().missing_sample[9], "20260911");
    // Python empty_daily={"age_seconds": null, "codes": [], "coverage": 0.0, "cross_tf_dev_pct": null, "expected_bars": 0, "gap_count": 0, "max_gap_bars": 0, "missing_sample": null, "observed_bars": 0, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": null, "verdict": "COMPLETE"}
    let empty = daily_series_integrity(
        &[],
        MarketId::Kr,
        Some(&calendar()),
        &DailyIntegritySpec::default(),
    )
    .unwrap();
    assert!(empty.is_complete());
    assert_eq!(empty.metrics().coverage, Some(0.0));
    assert_eq!(empty.metrics().expected_bars, Some(0));
}

#[test]
fn minute_grid_off_grid_and_interior_hole_match_python() {
    // Python offgrid={"age_seconds": null, "codes": ["BAR_LABEL_OFF_GRID"], "coverage": 1.0, "cross_tf_dev_pct": null, "expected_bars": 2, "gap_count": 0, "max_gap_bars": 0, "missing_sample": null, "observed_bars": 3, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": {"REGULAR": 3}, "verdict": "MISALIGNED"}
    // 09:30 and 09:35 fill both 5m slots; 09:32 is extra, not a third slot.
    let result = intraday_series_integrity(
        &minute_bars(&[30, 32, 35]),
        &calendar(),
        &intraday_spec(MarketId::Us, 5),
    )
    .unwrap();
    assert_eq!(result.verdict(), V::Misaligned);
    assert_eq!(result.codes(), &[C::BarLabelOffGrid]);
    assert_eq!(result.metrics().coverage, Some(1.0));
    assert_eq!(result.metrics().expected_bars, Some(2));
    assert_eq!(result.metrics().observed_bars, 3);
    // Python minute_gap={"age_seconds": null, "codes": ["INTERIOR_BAR_MISSING"], "coverage": 0.6666666666666666, "cross_tf_dev_pct": null, "expected_bars": 3, "gap_count": 1, "max_gap_bars": 1, "missing_sample": ["2026-09-14 09:31"], "observed_bars": 2, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": {"REGULAR": 2}, "verdict": "GAPPED"}
    let result = intraday_series_integrity(
        &minute_bars(&[30, 32]),
        &calendar(),
        &intraday_spec(MarketId::Us, 1),
    )
    .unwrap();
    assert_eq!(result.verdict(), V::Gapped);
    assert_eq!(result.codes(), &[C::InteriorBarMissing]);
    assert_eq!(result.metrics().missing_sample, ["2026-09-14 09:31"]);
    assert_eq!(result.metrics().coverage, Some(2.0 / 3.0));
    assert_eq!(result.session_mix_map().get("REGULAR"), Some(&2));
}

#[test]
fn minute_pit_completion_boundary_and_unknown_calendar() {
    let mut spec = intraday_spec(MarketId::Us, 1);
    spec.cutoff_ns = Some(ts(MarketId::Us, "2026-09-14 09:32"));
    assert!(
        intraday_series_integrity(&minute_bars(&[30, 31]), &calendar(), &spec)
            .unwrap()
            .is_complete()
    );
    let result = intraday_series_integrity(&minute_bars(&[30, 32]), &calendar(), &spec).unwrap();
    assert_eq!(result.verdict(), V::Lookahead);
    assert_eq!(
        result.codes(),
        &[C::BarAfterPitCutoff, C::InteriorBarMissing]
    );
    assert_eq!(result.metrics().expected_bars, Some(2));
    let cal = Calendar {
        unknown: BTreeSet::from([day(14)]),
        ..calendar()
    };
    let unknown = intraday_series_integrity(&minute_bars(&[30, 31]), &cal, &spec).unwrap();
    assert_eq!(unknown.verdict(), V::Unknown);
    assert_eq!(unknown.metrics().gap_count, None);
    assert_eq!(unknown.metrics().coverage, None);
    let late = intraday_series_integrity(&minute_bars(&[30, 32]), &cal, &spec).unwrap();
    assert_eq!(late.verdict(), V::Lookahead);
    assert!(late.codes().contains(&C::ExpectedBarsUnknown));
    let empty = intraday_series_integrity(&[], &calendar(), &spec).unwrap();
    assert_eq!(empty.verdict(), V::Unknown);
    assert_eq!(empty.metrics().coverage, None);
}

#[test]
fn kr_auction_and_us_early_close_grids_have_no_fabricated_minutes() {
    // KR continuous: 6h20m=380 slots plus one auction=381, 5m: 76+1=77.
    // US full: 6h30m=390, early close: 3h30m=210.
    // Python grid_lengths=[381, 77, 390, 210]
    assert_eq!(expected_kr_minute_starts(1).unwrap().len(), 381);
    assert_eq!(expected_kr_minute_starts(5).unwrap().len(), 77);
    assert_eq!(expected_us_minute_starts(1, false).unwrap().len(), 390);
    assert_eq!(expected_us_minute_starts(1, true).unwrap().len(), 210);
    let kr = [
        bar(MarketId::Kr, "2026-09-14 15:19", 100),
        bar(MarketId::Kr, "2026-09-14 15:30", 100),
    ];
    assert!(
        intraday_series_integrity(&kr, &calendar(), &intraday_spec(MarketId::Kr, 1))
            .unwrap()
            .is_complete()
    );
    // Hour buckets floor inside the hour, not relative to the US open.
    assert_eq!(expected_us_minute_starts(60, false).unwrap()[0].minute(), 0);
    for minutes in [0, 7, 61, u16::MAX] {
        assert!(expected_kr_minute_starts(minutes).is_err());
        assert!(expected_us_minute_starts(minutes, false).is_err());
        assert!(
            intraday_series_integrity(&[], &calendar(), &intraday_spec(MarketId::Us, minutes))
                .is_err()
        );
    }
}

#[test]
fn session_mix_and_last_close_respect_dst_and_early_close() {
    for (label, expected_utc_hour) in [("2026-03-06 09:30", 14), ("2026-03-09 09:30", 13)] {
        let stamp = ts(MarketId::Us, label);
        assert_eq!(
            chrono::DateTime::from_timestamp_nanos(stamp)
                .format("%H")
                .to_string(),
            format!("{expected_utc_hour:02}")
        );
        assert_eq!(us_minute_session_tag(stamp, false), "REGULAR");
    }
    let bars = [
        bar(MarketId::Us, "2026-11-27 12:59", 100),
        bar(MarketId::Us, "2026-11-27 13:00", 110),
    ];
    let early_day = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
    let early = BTreeSet::from([early_day]);
    assert_eq!(
        session_last_close(&bars, MarketId::Us, &early, true).unwrap()[&early_day],
        px(100)
    );
    assert_eq!(
        session_last_close(&bars, MarketId::Us, &early, false).unwrap()[&early_day],
        px(110)
    );
    let mut spec = intraday_spec(MarketId::Us, 1);
    spec.early_close_sessions = early;
    spec.require_regular_only = true;
    let result = intraday_series_integrity(&bars, &calendar(), &spec).unwrap();
    assert_eq!(result.verdict(), V::Misaligned);
    assert_eq!(result.codes(), &[C::SessionMixUntagged]);
    assert_eq!(
        result.session_mix_map(),
        &BTreeMap::from([("AFTER".to_owned(), 1), ("REGULAR".to_owned(), 1)])
    );
    assert_eq!(
        us_minute_session_tag(ts(MarketId::Us, "2026-09-14 09:29"), false),
        "PRE"
    );
    assert_eq!(
        us_minute_session_tag(ts(MarketId::Us, "2026-09-14 20:00"), false),
        "CLOSED"
    );
}

#[test]
fn cross_tf_constant_short_and_small_deviation_precedence() {
    // Hand: (110/100-1)*100=10%, spread=0, three overlaps => SUSPECT_CA.
    // Python cross={"code": "CROSS_TF_CONSTANT_BASIS_DEVIATION", "dev_pct_median": 10.000000000000009, "dev_pct_spread_pp": 0.0, "overlap_sessions": 3, "per_session": [["20260914", 10.000000000000009], ["20260915", 10.000000000000009], ["20260916", 10.000000000000009]], "verdict": "SUSPECT_CA"}
    let result = cross_tf_basis_deviation(
        &closes(&[100; 3]),
        &closes(&[110; 3]),
        &CrossTfSpec::default(),
    )
    .unwrap();
    assert_eq!(result.verdict, V::SuspectCa);
    assert_eq!(result.code, Some(C::CrossTfConstantBasisDeviation));
    near(result.dev_pct_median.unwrap(), 10.000000000000009);
    assert_eq!(result.dev_pct_spread_pp, Some(0.0));
    assert_eq!(result.overlap_sessions, 3);
    assert_eq!(result.per_session[0].0, "20260914");
    assert_eq!(
        result
            .as_integrity(Some("raw"))
            .unwrap()
            .metrics()
            .cross_tf_dev_pct,
        result.dev_pct_median
    );
    // Python short={"code": "CROSS_TF_INSUFFICIENT_OVERLAP", "dev_pct_median": 10.000000000000009, "dev_pct_spread_pp": 0.0, "overlap_sessions": 1, "per_session": [["20260914", 10.000000000000009]], "verdict": "UNKNOWN"}
    let short = cross_tf_basis_deviation(&closes(&[100]), &closes(&[110]), &CrossTfSpec::default())
        .unwrap();
    assert_eq!(short.verdict, V::Unknown);
    assert_eq!(short.code, Some(C::CrossTfInsufficientOverlap));
    // Python short_flat={"code": null, "dev_pct_median": 0.0, "dev_pct_spread_pp": 0.0, "overlap_sessions": 1, "per_session": [["20260914", 0.0]], "verdict": "COMPLETE"}
    let flat = cross_tf_basis_deviation(&closes(&[100]), &closes(&[100]), &CrossTfSpec::default())
        .unwrap();
    assert_eq!(flat.verdict, V::Complete);
    assert_eq!(flat.code, None);
    let empty = cross_tf_basis_deviation(
        &closes(&[0, -1]),
        &closes(&[100, 100]),
        &CrossTfSpec::default(),
    )
    .unwrap();
    assert_eq!(empty.verdict, V::Unknown);
    assert_eq!(empty.overlap_sessions, 0);
    assert_eq!(empty.dev_pct_median, None);
}

#[test]
fn cross_tf_varying_even_median_and_exact_thresholds() {
    // 0%,10%,20%,30% => median=(10+20)/2=15, spread=30, not constant.
    let varying = cross_tf_basis_deviation(
        &closes(&[100; 4]),
        &closes(&[100, 110, 120, 130]),
        &CrossTfSpec::default(),
    )
    .unwrap();
    assert_eq!(varying.verdict, V::Misaligned);
    assert_eq!(varying.code, Some(C::CrossTfVaryingDeviation));
    near(varying.dev_pct_median.unwrap(), 15.0);
    near(varying.dev_pct_spread_pp.unwrap(), 30.0);
    // Binary-exact ratios 1/2 and 3/4 give -50% and -25%: threshold/spread equality passes.
    let spec = CrossTfSpec {
        min_overlap_sessions: 2,
        material_dev_pct: 25.0,
        constant_band_pp: 25.0,
    };
    let result = cross_tf_basis_deviation(&closes(&[4, 4]), &closes(&[2, 3]), &spec).unwrap();
    assert_eq!(result.verdict, V::SuspectCa);
    assert_eq!(result.dev_pct_median, Some(-37.5));
    assert_eq!(result.dev_pct_spread_pp, Some(25.0));
    for spec in [
        CrossTfSpec {
            min_overlap_sessions: 0,
            ..Default::default()
        },
        CrossTfSpec {
            material_dev_pct: f64::NAN,
            ..Default::default()
        },
        CrossTfSpec {
            constant_band_pp: -1.0,
            ..Default::default()
        },
    ] {
        assert!(cross_tf_basis_deviation(&BTreeMap::new(), &BTreeMap::new(), &spec).is_err());
    }
    let mixed = BTreeMap::from([(day(14), Fixed::new(100, 2).unwrap())]);
    assert!(matches!(
        cross_tf_basis_deviation(&closes(&[100]), &mixed, &CrossTfSpec::default()),
        Err(KernelError::MixedScale { .. })
    ));
}

#[test]
fn malformed_bar_sequences_are_rejected_by_every_bar_entry_point() {
    let pair = daily(&[14, 15]);
    let wrong_scale = Fixed::new(100, 2).unwrap();
    let mixed = Bar::new(
        pair[1].ts_ns(),
        wrong_scale,
        wrong_scale,
        wrong_scale,
        wrong_scale,
        1,
    )
    .unwrap();
    for bars in [
        vec![pair[1], pair[0]],
        vec![pair[0], pair[0]],
        vec![pair[0], mixed],
    ] {
        assert!(
            daily_series_integrity(
                &bars,
                MarketId::Kr,
                Some(&calendar()),
                &DailyIntegritySpec::default()
            )
            .is_err()
        );
        assert!(
            intraday_series_integrity(&bars, &calendar(), &intraday_spec(MarketId::Kr, 1)).is_err()
        );
        assert!(session_last_close(&bars, MarketId::Kr, &BTreeSet::new(), true).is_err());
        assert!(opening_range_check(&bars, pair[1].ts_ns()).is_err());
    }
    assert!(matches!(
        daily_series_integrity(
            &[pair[1], pair[0]],
            MarketId::Kr,
            None,
            &DailyIntegritySpec::default()
        ),
        Err(KernelError::UnorderedBars(1))
    ));
    assert!(parse_bar_label("not a date").is_err());
    assert!(parse_bar_label("2026-02-30").is_err());
    assert_eq!(parse_bar_label(" 2026-09-14 ").unwrap().date(), day(14));
}

#[test]
fn record_invariants_refuse_malformed_facts_and_preserve_signed_statistics() {
    assert!(
        BarIntegrity::new(
            V::Complete,
            vec![C::ExpectedBarsUnknown],
            Default::default()
        )
        .is_err()
    );
    assert!(BarIntegrity::new(V::Unknown, vec![], Default::default()).is_err());
    assert!(
        BarIntegrity::new(
            V::Unknown,
            vec![C::ExpectedBarsUnknown; 2],
            Default::default()
        )
        .is_err()
    );
    let invalid = vec![
        BarIntegrityMetrics {
            expected_bars: Some(-1),
            ..Default::default()
        },
        BarIntegrityMetrics {
            observed_bars: -1,
            ..Default::default()
        },
        BarIntegrityMetrics {
            gap_count: Some(-1),
            ..Default::default()
        },
        BarIntegrityMetrics {
            max_gap_bars: Some(-1),
            ..Default::default()
        },
        BarIntegrityMetrics {
            coverage: Some(-0.01),
            ..Default::default()
        },
        BarIntegrityMetrics {
            coverage: Some(1.01),
            ..Default::default()
        },
        BarIntegrityMetrics {
            coverage: Some(f64::NAN),
            ..Default::default()
        },
        BarIntegrityMetrics {
            age_seconds: Some(f64::INFINITY),
            ..Default::default()
        },
        BarIntegrityMetrics {
            cross_tf_dev_pct: Some(f64::NEG_INFINITY),
            ..Default::default()
        },
        BarIntegrityMetrics {
            price_basis: Some("ADJUSTED".into()),
            ..Default::default()
        },
        BarIntegrityMetrics {
            session_mix: BTreeMap::from([(" ".into(), 1)]),
            ..Default::default()
        },
        BarIntegrityMetrics {
            session_mix: BTreeMap::from([("REGULAR".into(), -1)]),
            ..Default::default()
        },
        BarIntegrityMetrics {
            missing_sample: vec![" ".into()],
            ..Default::default()
        },
        BarIntegrityMetrics {
            missing_sample: vec!["same".into(); 2],
            ..Default::default()
        },
        BarIntegrityMetrics {
            missing_sample: (0..11).map(|n| n.to_string()).collect(),
            ..Default::default()
        },
    ];
    for metrics in invalid {
        assert!(BarIntegrity::new(V::Unknown, vec![C::ExpectedBarsUnknown], metrics).is_err());
    }
    for coverage in [0.0, 1.0] {
        assert!(
            BarIntegrity::new(
                V::Complete,
                vec![],
                BarIntegrityMetrics {
                    coverage: Some(coverage),
                    age_seconds: Some(-1.0),
                    cross_tf_dev_pct: Some(-50.0),
                    ..Default::default()
                }
            )
            .is_ok()
        );
    }
    assert_eq!(price_basis_of(Some(true)), "adjusted");
    assert_eq!(price_basis_of(Some(false)), "raw");
    assert_eq!(price_basis_of(None), "unknown");
}

#[test]
fn every_verdict_severity_and_reason_code_wire_string_is_stable() {
    let ordered = [
        V::Complete,
        V::Unknown,
        V::Gapped,
        V::Stale,
        V::Misaligned,
        V::SuspectCa,
        V::Lookahead,
    ];
    assert_eq!(worst_verdict(&[]), V::Unknown);
    for (i, v) in ordered.iter().enumerate() {
        assert_eq!(verdict_severity(*v), i as u8);
        for (j, w) in ordered.iter().enumerate() {
            assert_eq!(worst_verdict(&[*v, *w]), ordered[i.max(j)]);
        }
    }
    let codes = [
        (C::SessionBarsMissing, "SESSION_BARS_MISSING"),
        (C::InteriorBarMissing, "INTERIOR_BAR_MISSING"),
        (C::SeriesBehindLatestSession, "SERIES_BEHIND_LATEST_SESSION"),
        (C::AsOfAgeExceeded, "AS_OF_AGE_EXCEEDED"),
        (C::BarLabelOffGrid, "BAR_LABEL_OFF_GRID"),
        (C::SessionMixUntagged, "SESSION_MIX_UNTAGGED"),
        (C::PriceBasisBoundaryCrossed, "PRICE_BASIS_BOUNDARY_CROSSED"),
        (
            C::CrossTfConstantBasisDeviation,
            "CROSS_TF_CONSTANT_BASIS_DEVIATION",
        ),
        (C::CrossTfVaryingDeviation, "CROSS_TF_VARYING_DEVIATION"),
        (C::BarAfterPitCutoff, "BAR_AFTER_PIT_CUTOFF"),
        (C::ExpectedBarsUnknown, "EXPECTED_BARS_UNKNOWN"),
        (
            C::CrossTfInsufficientOverlap,
            "CROSS_TF_INSUFFICIENT_OVERLAP",
        ),
        (C::PriceBasisUnknown, "PRICE_BASIS_UNKNOWN"),
        (C::InsufficientCompletedBars, "INSUFFICIENT_COMPLETED_BARS"),
        (C::MissingOpeningBar, "MISSING_OPENING_BAR"),
        (C::IncompleteOpeningRange, "INCOMPLETE_OPENING_RANGE"),
    ];
    for (code, text) in codes {
        assert_eq!(code.code(), text);
        assert_eq!(serde_json::to_value(code).unwrap(), text);
    }
}

#[test]
fn merge_is_left_biased_but_keeps_the_worst_verdict_and_code_union() {
    let left = BarIntegrity::new(
        V::Gapped,
        vec![C::SessionBarsMissing],
        BarIntegrityMetrics {
            coverage: Some(0.5),
            observed_bars: 2,
            missing_sample: vec!["20260915".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let right = BarIntegrity::new(
        V::Lookahead,
        vec![C::SessionBarsMissing, C::BarAfterPitCutoff],
        BarIntegrityMetrics {
            coverage: Some(1.0),
            observed_bars: 3,
            age_seconds: Some(12.0),
            price_basis: Some("raw".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let result = left.merged_with(&right).unwrap();
    assert_eq!(result.verdict(), V::Lookahead);
    assert_eq!(
        result.codes(),
        &[C::SessionBarsMissing, C::BarAfterPitCutoff]
    );
    assert_eq!(result.metrics().coverage, Some(0.5));
    assert_eq!(result.metrics().observed_bars, 3);
    assert_eq!(result.metrics().age_seconds, Some(12.0));
    assert_eq!(result.metrics().price_basis.as_deref(), Some("raw"));
    assert_eq!(result.metrics().missing_sample, ["20260915"]);
}

#[test]
fn reconcile_uses_session_distance_or_explicit_calendar_approximation() {
    // One of two flags confirmed => 1/2=0.5, below floor 0.8.
    // Python reconcile={"confirmed": 1, "distance_basis": "SESSIONS", "flagged": 2, "floor": 0.8, "horizon_sessions": 5, "precision": 0.5, "unmatched": [["B", "20260914"]]}
    let flags = [("A".into(), day(14)), ("B".into(), day(14))];
    let events = [("A".into(), day(15))];
    let result = reconcile_suspect_ca(&flags, &events, Some(&[day(14), day(15)]), 5, 0.8).unwrap();
    assert_eq!(result.precision, Some(0.5));
    assert_eq!(result.confirmed, 1);
    assert!(!result.meets_floor());
    assert_eq!(result.unmatched, [("B".into(), "20260914".into())]);
    assert_eq!(
        serde_json::to_value(&result).unwrap()["precision_floor"],
        0.8
    );
    assert_eq!(serde_json::to_value(&result).unwrap()["meets_floor"], false);
    // One calendar-day difference fits horizon 1 * 2; absent session endpoints do not match.
    let calendar_result = reconcile_suspect_ca(&flags, &events, None, 1, 0.5).unwrap();
    assert_eq!(calendar_result.distance_basis, "CALENDAR_DAYS");
    assert!(calendar_result.meets_floor());
    assert_eq!(
        reconcile_suspect_ca(&flags, &events, Some(&[day(14)]), 5, 0.8)
            .unwrap()
            .confirmed,
        0
    );
    let empty = reconcile_suspect_ca(&[], &events, Some(&[]), 5, 0.8).unwrap();
    assert_eq!(empty.precision, None);
    assert!(!empty.meets_floor());
    assert_eq!(empty.distance_basis, "CALENDAR_DAYS");
    assert!(reconcile_suspect_ca(&[], &[], None, -1, 0.8).is_err());
    assert!(reconcile_suspect_ca(&[], &[], None, 5, f64::NAN).is_err());
}

#[test]
fn opening_range_checks_use_completed_minutes_and_preserve_reason_priority() {
    // Python original build_us_intraday_evidence, same minutes and valid priors:
    // opening_ok=None
    // opening_short=INSUFFICIENT_COMPLETED_BARS
    // opening_missing=MISSING_OPENING_BAR
    // opening_hole=INCOMPLETE_OPENING_RANGE
    // 09:30..09:44 contains all first 5 and first 15 minutes, complete at 09:45.
    let complete = minute_bars(&(30..45).collect::<Vec<_>>());
    let now = ts(MarketId::Us, "2026-09-14 09:46");
    assert_eq!(opening_range_check(&complete, now).unwrap(), None);
    assert_eq!(
        opening_range_check(&complete, ts(MarketId::Us, "2026-09-14 09:44")).unwrap(),
        Some(C::InsufficientCompletedBars)
    );
    let missing_open = minute_bars(&(31..46).collect::<Vec<_>>());
    assert_eq!(
        opening_range_check(&missing_open, now).unwrap(),
        Some(C::MissingOpeningBar)
    );
    let missing_inside = minute_bars(&(30..46).filter(|m| *m != 32).collect::<Vec<_>>());
    assert_eq!(
        opening_range_check(&missing_inside, now).unwrap(),
        Some(C::IncompleteOpeningRange)
    );
    assert_eq!(
        opening_range_check(&[], now).unwrap(),
        Some(C::InsufficientCompletedBars)
    );
}

#[test]
fn observed_closed_dates_and_second_labels_keep_python_grid_semantics() {
    // Python weekend_grid={"age_seconds": null, "codes": ["INTERIOR_BAR_MISSING"], "coverage": 0.6666666666666666, "cross_tf_dev_pct": null, "expected_bars": 3, "gap_count": 1, "max_gap_bars": 1, "missing_sample": ["2026-09-19 09:31"], "observed_bars": 2, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": {"REGULAR": 2}, "verdict": "GAPPED"}
    // Observed dates define the grid, even on a known closed date: 2/3 slots.
    let bars = [
        bar(MarketId::Us, "2026-09-19 09:30", 100),
        bar(MarketId::Us, "2026-09-19 09:32", 100),
    ];
    let cal = Calendar {
        closed: BTreeSet::from([day(19)]),
        ..calendar()
    };
    let result = intraday_series_integrity(&bars, &cal, &intraday_spec(MarketId::Us, 1)).unwrap();
    assert_eq!(result.verdict(), V::Gapped);
    assert_eq!(result.metrics().coverage, Some(2.0 / 3.0));
    assert_eq!(result.metrics().missing_sample, ["2026-09-19 09:31"]);
    // Python seconds_label={"age_seconds": null, "codes": [], "coverage": 1.0, "cross_tf_dev_pct": null, "expected_bars": 1, "gap_count": 0, "max_gap_bars": 0, "missing_sample": null, "observed_bars": 2, "price_basis": null, "schema_version": "bar_integrity.v1", "session_mix": {"REGULAR": 2}, "verdict": "COMPLETE"}
    // Off-grid tests minute modulo only; the :30 second extra is not a defect.
    // The first full grid start after 09:30:30 is 09:31, and it is present.
    let price = px(100);
    let seconds = Bar::new(
        ts(MarketId::Us, "2026-09-14 09:30") + 30_000_000_000,
        price,
        price,
        price,
        price,
        1,
    )
    .unwrap();
    let result = intraday_series_integrity(
        &[seconds, minute_bars(&[31])[0]],
        &calendar(),
        &intraday_spec(MarketId::Us, 1),
    )
    .unwrap();
    assert!(result.is_complete());
    assert_eq!(result.metrics().expected_bars, Some(1));
    assert_eq!(result.metrics().observed_bars, 2);
}

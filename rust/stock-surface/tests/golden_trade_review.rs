use stock_surface::trade_review::{
    AdvisoryBias, LaneSummary, TradeGrade, TradeLane, TradeReviewError, TradeReviewInput,
};

fn good_manual() -> TradeReviewInput {
    TradeReviewInput {
        trade_id: "toss-1".to_string(),
        symbol: "005930".to_string(),
        lane: TradeLane::ManualToss,
        entry_price_ticks: 100_000,
        mark_price_ticks: 106_000,
        exit_price_ticks: Some(106_000),
        high_after_entry_ticks: 108_000,
        low_after_entry_ticks: 99_000,
        scenario_score_bps: 8_200,
        sector_rs_bps: 260,
        extension_bps: 80,
        entry_band_ticks: Some((99_500, 100_500)),
        stop_price_ticks: Some(97_500),
    }
}

#[test]
fn manual_toss_review_is_numeric_template_only_and_advisory() {
    let review = good_manual().evaluate().unwrap();
    assert_eq!(review.return_bps, 600);
    assert_eq!(review.mfe_bps, 800);
    assert_eq!(review.mae_bps, -100);
    assert_eq!(review.mfe_capture_bps, Some(7_500));
    assert!(review.entry_score >= 80);
    assert_eq!(review.exit_score, Some(85));
    assert!(matches!(
        review.grade,
        TradeGrade::Good | TradeGrade::Excellent
    ));
    assert_eq!(review.execution_authority, "OBSERVATION_ONLY");
    assert!(
        review
            .narrative
            .iter()
            .any(|line| line.contains("MFE 800bp"))
    );
}

#[test]
fn chasing_and_extension_reduce_entry_quality() {
    let good = good_manual().evaluate().unwrap();
    let mut bad = good_manual();
    bad.entry_price_ticks = 103_000;
    bad.mark_price_ticks = 104_000;
    bad.high_after_entry_ticks = 104_500;
    bad.low_after_entry_ticks = 101_000;
    bad.scenario_score_bps = 3_500;
    bad.sector_rs_bps = -250;
    bad.extension_bps = 650;
    let bad = bad.evaluate().unwrap();
    assert!(bad.entry_score < good.entry_score);
    assert!(bad.reason_codes.contains(&"CHASE_ABOVE_BAND".to_string()));
    assert!(bad.reason_codes.contains(&"ENTRY_OVEREXTENDED".to_string()));
}

#[test]
fn open_position_management_is_deterministic_without_llm() {
    let mut input = good_manual();
    input.exit_price_ticks = None;
    input.mark_price_ticks = 101_000;
    input.high_after_entry_ticks = 106_000;
    assert_eq!(
        input.evaluate().unwrap().advisory_bias,
        AdvisoryBias::Protect
    );
    input.mark_price_ticks = 97_000;
    assert_eq!(
        input.evaluate().unwrap().advisory_bias,
        AdvisoryBias::ExitReview
    );
}

#[test]
fn shadow_and_manual_books_compare_but_never_merge() {
    let shadow = LaneSummary {
        lane: TradeLane::Shadow,
        closed_trades: 20,
        net_return_bps: 1_200,
        win_rate_bps: 6_000,
        avg_entry_score: 82,
        avg_exit_score: 76,
        avg_mfe_capture_bps: 6_100,
    };
    let manual = LaneSummary {
        lane: TradeLane::ManualToss,
        closed_trades: 10,
        net_return_bps: 450,
        win_rate_bps: 5_000,
        avg_entry_score: 72,
        avg_exit_score: 64,
        avg_mfe_capture_bps: 4_900,
    };
    let delta = shadow.compare(manual).unwrap();
    assert_eq!(delta.net_return_bps_delta, 750);
    assert_eq!(delta.closed_trades_delta, 10);
    assert_eq!(delta.entry_score_delta, 10);
    assert_eq!(delta.mfe_capture_bps_delta, 1_200);
}

#[test]
fn future_live_lanes_are_distinct_contracts() {
    assert_ne!(TradeLane::AutoLive, TradeLane::ManualLive);
    assert_eq!(TradeLane::AutoLive.code(), "AUTO_LIVE");
    assert_eq!(TradeLane::ManualLive.code(), "MANUAL_LIVE");
}

#[test]
fn invalid_inputs_fail_closed() {
    let mut input = good_manual();
    input.entry_price_ticks = 0;
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::NonPositive("entry_price_ticks"))
    );
    let summary = LaneSummary {
        lane: TradeLane::Shadow,
        closed_trades: 1,
        net_return_bps: 0,
        win_rate_bps: 10_001,
        avg_entry_score: 50,
        avg_exit_score: 50,
        avg_mfe_capture_bps: 0,
    };
    assert!(matches!(
        summary.compare(summary),
        Err(TradeReviewError::SameLane)
    ));
}

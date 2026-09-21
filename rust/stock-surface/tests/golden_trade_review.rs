use stock_surface::trade_review::{
    LaneComparisonPhase, LaneComparisonReadModel, LaneSummary, TradeLane, TradeReviewError,
    TradeReviewInput,
};

fn canonical_review() -> TradeReviewInput {
    TradeReviewInput {
        trade_id: "toss-1".to_string(),
        symbol: "005930".to_string(),
        lane: TradeLane::ManualToss,
        return_bps: 600,
        mfe_bps: 800,
        mae_bps: -100,
        giveback_bps: 200,
        mfe_capture_bps: Some(7_500),
        entry_score: Some(17),
        exit_score: Some(93),
        reason_codes: vec![
            "UPSTREAM_ENTRY_FACT".to_string(),
            "UPSTREAM_EXIT_FACT".to_string(),
        ],
        advisory_code: Some("UPSTREAM_REVIEW_ONLY".to_string()),
    }
}

fn summary(lane: TradeLane) -> LaneSummary {
    match lane {
        TradeLane::Shadow | TradeLane::AutoLive => LaneSummary {
            lane,
            closed_trades: 20,
            net_return_bps: 1_200,
            win_rate_bps: 6_000,
            avg_entry_score: 82,
            avg_exit_score: 76,
            avg_mfe_capture_bps: 6_100,
        },
        TradeLane::ManualToss | TradeLane::ManualLive => LaneSummary {
            lane,
            closed_trades: 10,
            net_return_bps: 450,
            win_rate_bps: 5_000,
            avg_entry_score: 72,
            avg_exit_score: 64,
            avg_mfe_capture_bps: 4_900,
        },
    }
}

#[test]
fn trade_review_is_an_exact_projection_only_golden() {
    let review = canonical_review().evaluate().unwrap();

    assert_eq!(review.trade_id, "toss-1");
    assert_eq!(review.symbol, "005930");
    assert_eq!(review.lane, TradeLane::ManualToss);
    assert_eq!(review.return_bps, 600);
    assert_eq!(review.mfe_bps, 800);
    assert_eq!(review.mae_bps, -100);
    assert_eq!(review.giveback_bps, 200);
    assert_eq!(review.mfe_capture_bps, Some(7_500));
    assert_eq!(review.entry_score, Some(17));
    assert_eq!(review.exit_score, Some(93));
    assert_eq!(
        review.reason_codes,
        vec!["UPSTREAM_ENTRY_FACT", "UPSTREAM_EXIT_FACT"]
    );
    assert_eq!(
        review.advisory_code.as_deref(),
        Some("UPSTREAM_REVIEW_ONLY")
    );
    assert_eq!(
        review.narrative,
        vec![
            "거래 toss-1(005930)의 MANUAL_TOSS 관찰 결과입니다.",
            "현재/최종 수익률 600bp, MFE 800bp, MAE -100bp, 되돌림 200bp입니다.",
            "상류 정규 MFE 포착률은 7500bp입니다.",
            "상류 정규 점수는 진입 17/100, 청산 93/100입니다.",
            "상류 정규 사유 코드는 UPSTREAM_ENTRY_FACT, UPSTREAM_EXIT_FACT입니다.",
            "상류 정규 자문 코드는 UPSTREAM_REVIEW_ONLY입니다.",
            "이 화면은 정규 사실만 투영하며 실행 권한은 OBSERVATION_ONLY입니다.",
        ]
    );
    assert_eq!(review.execution_authority, "OBSERVATION_ONLY");
}

#[test]
fn numeric_facts_never_create_or_change_quality_semantics() {
    let original = canonical_review().evaluate().unwrap();
    let mut changed = canonical_review();
    changed.return_bps = -9_000;
    changed.mfe_bps = 50_000;
    changed.mae_bps = -50_000;
    changed.giveback_bps = 49_000;
    changed.mfe_capture_bps = Some(123);
    let changed = changed.evaluate().unwrap();

    assert_eq!(changed.entry_score, original.entry_score);
    assert_eq!(changed.exit_score, original.exit_score);
    assert_eq!(changed.reason_codes, original.reason_codes);
    assert_eq!(changed.advisory_code, original.advisory_code);
    assert_eq!(changed.return_bps, -9_000);
    assert_eq!(changed.mfe_bps, 50_000);
    assert_eq!(changed.mae_bps, -50_000);
    assert_eq!(changed.giveback_bps, 49_000);
    assert_eq!(changed.mfe_capture_bps, Some(123));
}

#[test]
fn optional_upstream_semantics_remain_absent() {
    let mut input = canonical_review();
    input.mfe_capture_bps = None;
    input.entry_score = None;
    input.exit_score = None;
    input.reason_codes.clear();
    input.advisory_code = None;

    let review = input.evaluate().unwrap();
    assert_eq!(review.mfe_capture_bps, None);
    assert_eq!(review.entry_score, None);
    assert_eq!(review.exit_score, None);
    assert!(review.reason_codes.is_empty());
    assert_eq!(review.advisory_code, None);
    assert_eq!(
        review.narrative,
        vec![
            "거래 toss-1(005930)의 MANUAL_TOSS 관찰 결과입니다.",
            "현재/최종 수익률 600bp, MFE 800bp, MAE -100bp, 되돌림 200bp입니다.",
            "이 화면은 정규 사실만 투영하며 실행 권한은 OBSERVATION_ONLY입니다.",
        ]
    );
}

#[test]
fn invalid_review_facts_fail_closed() {
    let mut input = canonical_review();
    input.trade_id = " ".to_string();
    assert_eq!(input.evaluate(), Err(TradeReviewError::Blank("trade_id")));

    let mut input = canonical_review();
    input.symbol = " ".to_string();
    assert_eq!(input.evaluate(), Err(TradeReviewError::Blank("symbol")));

    let mut input = canonical_review();
    input.mfe_bps = -1;
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::InvalidSign("mfe_bps"))
    );

    let mut input = canonical_review();
    input.mae_bps = 1;
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::InvalidSign("mae_bps"))
    );

    let mut input = canonical_review();
    input.giveback_bps = -1;
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::InvalidSign("giveback_bps"))
    );

    let mut input = canonical_review();
    input.mfe_capture_bps = Some(10_001);
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::OutOfRange("mfe_capture_bps"))
    );

    let mut input = canonical_review();
    input.entry_score = Some(101);
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::OutOfRange("entry_score"))
    );

    let mut input = canonical_review();
    input.exit_score = Some(101);
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::OutOfRange("exit_score"))
    );

    let mut input = canonical_review();
    input.advisory_code = Some(" ".to_string());
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::Blank("advisory_code"))
    );

    let mut input = canonical_review();
    input.reason_codes.push(String::new());
    assert_eq!(
        input.evaluate(),
        Err(TradeReviewError::Blank("reason_codes"))
    );
}

#[test]
fn boundary_values_are_valid_without_semantic_thresholds() {
    let mut input = canonical_review();
    input.return_bps = i64::MAX;
    input.mfe_bps = 0;
    input.mae_bps = 0;
    input.giveback_bps = 0;
    input.mfe_capture_bps = Some(10_000);
    input.entry_score = Some(100);
    input.exit_score = Some(100);

    let review = input.evaluate().unwrap();
    assert_eq!(review.return_bps, i64::MAX);
    assert_eq!(review.mfe_bps, 0);
    assert_eq!(review.mae_bps, 0);
    assert_eq!(review.giveback_bps, 0);
    assert_eq!(review.mfe_capture_bps, Some(10_000));
    assert_eq!(review.entry_score, Some(100));
    assert_eq!(review.exit_score, Some(100));
}

#[test]
fn shadow_and_manual_books_compare_but_never_merge() {
    let shadow = summary(TradeLane::Shadow);
    let manual = summary(TradeLane::ManualToss);
    let delta = shadow.compare(manual).unwrap();
    assert_eq!(delta.left, TradeLane::Shadow);
    assert_eq!(delta.right, TradeLane::ManualToss);
    assert_eq!(delta.net_return_bps_delta, 750);
    assert_eq!(delta.closed_trades_delta, 10);
    assert_eq!(delta.win_rate_bps_delta, 1_000);
    assert_eq!(delta.entry_score_delta, 10);
    assert_eq!(delta.exit_score_delta, 12);
    assert_eq!(delta.mfe_capture_bps_delta, 1_200);
}

#[test]
fn current_human_comparison_is_an_exact_observation_only_golden() {
    let shadow = summary(TradeLane::Shadow);
    let manual = summary(TradeLane::ManualToss);
    let view = shadow.compare_for_human(manual).unwrap();

    assert_eq!(view.phase, LaneComparisonPhase::CurrentShadowVsManual);
    assert_eq!(view.phase.code(), "CURRENT_SHADOW_VS_MANUAL");
    assert_eq!(view.left_lane_label, "SHADOW");
    assert_eq!(view.right_lane_label, "MANUAL_TOSS");
    assert_eq!(view.left, shadow);
    assert_eq!(view.right, manual);
    assert_eq!(view.deltas.closed_trades_delta, 10);
    assert_eq!(view.deltas.net_return_bps_delta, 750);
    assert_eq!(view.deltas.win_rate_bps_delta, 1_000);
    assert_eq!(view.deltas.entry_score_delta, 10);
    assert_eq!(view.deltas.exit_score_delta, 12);
    assert_eq!(view.deltas.mfe_capture_bps_delta, 1_200);
    assert_eq!(
        view.reason_codes,
        vec![
            "CURRENT_SHADOW_VS_MANUAL",
            "LANE_SUMMARIES_RETAINED",
            "POSITIONS_PNL_NOT_MERGED",
            "OBSERVATION_ONLY",
        ]
    );
    assert_eq!(
        view.narrative,
        vec![
            "SHADOW 요약: 청산 20건, 순수익 1200bp, 승률 6000bp, 진입 점수 82/100, 청산 점수 76/100, MFE 회수율 6100bp.",
            "MANUAL_TOSS 요약: 청산 10건, 순수익 450bp, 승률 5000bp, 진입 점수 72/100, 청산 점수 64/100, MFE 회수율 4900bp.",
            "SHADOW - MANUAL_TOSS 표시 차이: 청산 건수 +10, 순수익 +750bp, 승률 +1000bp, 진입 점수 +10, 청산 점수 +12, MFE 회수율 +1200bp.",
            "두 lane의 요약과 손익은 합산하지 않으며 실행 권한은 OBSERVATION_ONLY입니다.",
        ]
    );
    assert_eq!(view.execution_authority, "OBSERVATION_ONLY");
}

#[test]
fn future_human_comparison_uses_the_live_pair_golden() {
    let left = summary(TradeLane::AutoLive);
    let right = summary(TradeLane::ManualLive);
    let view = LaneComparisonReadModel::new(left, right).unwrap();

    assert_eq!(view.phase, LaneComparisonPhase::LiveAutoVsManual);
    assert_eq!(view.phase.code(), "LIVE_AUTO_VS_MANUAL");
    assert_eq!(view.left_lane_label, "AUTO_LIVE");
    assert_eq!(view.right_lane_label, "MANUAL_LIVE");
    assert_eq!(view.left, left);
    assert_eq!(view.right, right);
    assert_eq!(
        view.reason_codes,
        vec![
            "LIVE_AUTO_VS_MANUAL",
            "LANE_SUMMARIES_RETAINED",
            "POSITIONS_PNL_NOT_MERGED",
            "OBSERVATION_ONLY",
        ]
    );
    assert!(view.narrative[2].starts_with("AUTO_LIVE - MANUAL_LIVE 표시 차이:"));
    assert_eq!(view.execution_authority, "OBSERVATION_ONLY");
}

#[test]
fn lane_comparison_rejects_same_reversed_unsupported_and_invalid_ranges() {
    let shadow = summary(TradeLane::Shadow);
    assert_eq!(
        shadow.compare_for_human(shadow),
        Err(TradeReviewError::SameLane)
    );
    assert_eq!(
        shadow.compare_for_human(summary(TradeLane::ManualLive)),
        Err(TradeReviewError::UnsupportedLanePair)
    );
    assert_eq!(
        summary(TradeLane::ManualToss).compare_for_human(shadow),
        Err(TradeReviewError::ReversedLanePair)
    );
    assert_eq!(
        summary(TradeLane::ManualLive).compare_for_human(summary(TradeLane::AutoLive)),
        Err(TradeReviewError::ReversedLanePair)
    );

    let manual = summary(TradeLane::ManualToss);
    for (invalid, field) in [
        (
            LaneSummary {
                win_rate_bps: 10_001,
                ..shadow
            },
            "win_rate_bps",
        ),
        (
            LaneSummary {
                avg_entry_score: 101,
                ..shadow
            },
            "avg_entry_score",
        ),
        (
            LaneSummary {
                avg_exit_score: 101,
                ..shadow
            },
            "avg_exit_score",
        ),
        (
            LaneSummary {
                avg_mfe_capture_bps: 10_001,
                ..shadow
            },
            "avg_mfe_capture_bps",
        ),
    ] {
        assert_eq!(
            invalid.compare_for_human(manual),
            Err(TradeReviewError::OutOfRange(field))
        );
    }
}

#[test]
fn lane_comparison_rejects_net_return_delta_overflow() {
    let left = LaneSummary {
        net_return_bps: i64::MAX,
        ..summary(TradeLane::Shadow)
    };
    let right = LaneSummary {
        net_return_bps: -1,
        ..summary(TradeLane::ManualToss)
    };
    assert_eq!(left.compare(right), Err(TradeReviewError::Overflow));
}

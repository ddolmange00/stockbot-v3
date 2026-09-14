# trade/learn — 측정·학습

매매·스캔 원장을 읽어 **무엇이 실제로 돈이 됐는지** 판정한다. trade-inert — 주문·리스크·전략 파라미터를 바꾸지 않고 측정 산출물만 만든다.

```
trade_events.jsonl · reject jsonl · candidate 파일 · deny/funnel 원장
  → exit_attribution(청산 귀속) · measurement(forward 정산·코호트·리포트)
  → data/learning/*  → dashboard 리더 · EOD 배치 · discord /pnl
```

## 모듈 — 최상위

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `deny_ledger.py` | 거부된 진입 durable 원장 | `DenyLedger` | observe/order_loop, shadow_lifecycle, dashboard |
| `gate_funnel.py` | 게이트 단계별 유지율 r | `GateFunnelLedger` | observe/order_loop, report_gate_funnel |
| `improvement_governance.py` | 개선 후보 사람 결정 계약 | `build_improvement_decision` | improvement_reader |
| `thesis_store.py` | 워치리스트 thesis 스토어 | `WatchlistStore` | scan_orchestration/-ator, discord ops |
| `thesis_tracker.py` | thesis 상태기계 | `update_thesis_tracking` | scan_orchestrator, strategy/watchlist |

## exit_attribution

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `journal_writer.py` | TradeEvent append-only writer | `TradeJournalWriter` | cohort_report, retention |
| `closed_trade_builder.py` | 이벤트 → ClosedTrade 페어링 | `build_closed_trades` | cohort/calibration/promotion/summary |
| `exit_reason_map.py` | reason → ExitReason/tier | `map_exit_reason` | exit_attribution |
| `cohort_report.py` | archetype별 net-R 코호트 | `build_cohort_report` | run_eod_cohort, 워커, cohort_reader |
| `retention.py` | 날짜파티션 retention 계획 | `plan_partition_dir` | run_retention |

## measurement

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `equity_curve.py` | 일별 시가평가 자본곡선 | `build_equity_point` | runner, core_rebalance, portfolio_reader |
| `shadow_trade_summary.py` | shadow 성과 집계 SSOT | `summarize_shadow_trades` | discord /pnl, run_daily_digest |
| `live_session_audit.py` | 세션 원장 항목별 감사 | `audit_kr_session` | 워커 |
| `eod_review_brief.py` | 장마감 LLM 회고(표시) | `refresh_eod_review_brief` | run_eod_review |
| `calibration_report.py` | 주간 net-R + shape 진단 | `build_calibration_report` | run_calibration_report |
| `promotion_metrics.py` | 연속손실·집중도 순수 지표 | `promotion_metrics` | promotion_report |
| `promotion_report.py` | PASS/FAIL/INSUFFICIENT | `build_promotion_report` | shadow_perf_reader |
| `observation_history.py` | "왜 진입 안 됐나" 누적 | `ObservationHistoryStore` | observe_loop |
| `core_screen_forward.py` | 스크린 등재 후 forward | `build_forward_report` | run_core_screen, dashboard |
| `candidate_grade_forward.py` | 후보 등급 forward 정산 | `build_grade_forward_report` | 워커, dashboard |
| `stock_direction_grade.py` | KR 방향 등급 2팔 정산 | `build_report` | 워커, dashboard |
| `market_direction_forward.py` | 시장축 방향 정산 | `settle_market_direction_forward` | 워커 |
| `event_window_cohort.py` | 이벤트 창 안/밖 net R | `build_event_window_cohort_report` | 워커, dashboard |
| `entry_selection_report.py` | 진입 vs enter-at-open | `build_entry_selection_report` | (테스트만) |
| `manage_resim.py` | 과거 일봉 관리 재시뮬 | `resim_campaign` | manage_resim_replay |
| `manage_resim_replay.py` | 코호트 대량 재시뮬 | `run_manage_replay` | run_experiment |
| `full_chain_replay.py` | 번들 백테스트 | `replay_cohort` | (CLI 전용) |
| `historical_replay.py` | as-of 리플레이 피드 | `HistoricalBarProvider` | improvement_loop |
| `archive_bar_source.py` | 봉 아카이브 → replay 소스 | `ArchiveBarSource` | replay·verdict·tag |
| `dynamic_threshold.py` | rolling 백분위 임계 | `DynamicThresholdTracker` | rvol_band, risk_score_tracker |
| `factor_snapshot.py` | per-factor 측정 캡처 | `FactorSnapshot` | scan_orchestration/-ator |
| `first5m_volume.py` | 첫 5분 거래량 원장 | `First5mVolumeRow` | scan_orchestration/-ator |
| `reject_rollup.py` | reject → parquet 롤업 | `rollup_reject_to_parquet` | run_retention |
| `thesis_cohort.py` | thesis 성숙도 엣지 | `compute_maturation_lift` | (테스트만) |

## measurement/reject_tracker — over-filter 측정

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `models.py` | Gate·Reject·Verdict 좌표계 | `RejectRecord`, `Gate` | 패키지 전역 |
| `recorder.py` | 게이트 결과 → RejectRecord | `GateChainRecorder` | scan_orchestrator |
| `loader.py` | 오염 cohort fail-closed 로더 | `load_reject_records` | verdict_runner |
| `forward.py` | 이후 window max(룩어헤드 차단) | `compute_forward_windows` | verdict_runner, tag_verdict |
| `baseline.py` | universe 분모 샘플러 | `compute_baseline` | verdict_runner |
| `verdict.py` | window/eod → Verdict | `judge` | verdict_runner |
| `verdict_runner.py` | cohort+forward → P0 리포트 | `run_eod_verdicts` | run_eod_verdict |
| `report.py` | over-filter 리포트 조립 | `build_report` | verdict_runner |
| `tag_verdict.py` | per-TAG forward verdict | `run_tag_verdicts` | run_eod_verdict, 코호트 |
| `tag_day_stratified.py` | 일자 층화 계산 공통핵 | `compute_tag_stratified` | sector/flow cohort |
| `tag_edge_report.py` | FDR 통제 태그 엣지 표 | `measure_tag_edges` | tag_verdict |
| `signal_unit_registry.py` | 태그 분석 단위 SSOT | `family_of` | tag_edge_report |
| `sector_cohort.py` | 섹터 강도 엣지 | `measure_sector_edge` | tag_verdict |
| `flow_cohort.py` | 외인·기관 수급 엣지 | `measure_flow_edge` | tag_verdict |
| `breadth_cohort.py` | breadth 레짐 엣지 | `measure_breadth_edge` | tag_verdict |
| `improvement_loop.py` | 가설→관찰→판정 폐회로 | `run_improvement_loop` | run_eod_improvement |
| `backtest_overfitting_runner.py` | DSR + PBO 전략 비교 | `run_overfitting_analysis` | improvement_loop |

## 계약·불변식

- **trade-inert**: 측정이 전략·리스크를 자동 변경하지 않는다. 승격은 `improvement_governance`의 사람 결정을 거친다.
- **look-ahead 차단**: forward 값은 결정 시점 이후 창에서만 계산한다.
- **성과는 net 기준**(수수료·세금·슬리피지 반영).
- 오염 cohort는 통과시키지 않고 fail-closed로 거부한다.

## 상태 파일 (`trade/shared/paths.py`)

쓰기: `entry_deny_log_path` · `gate_funnel_log_path` · `improvement_dir` · `candidate_grade_forward_path` · `core_screen_forward_path` · `stock_direction_grade_ledger_path`/`_report_path`

읽기: `candidates_dir` · `shadow_comparison_book_dir` · `regime_plan_dir` · `market_internals_history_path` · `index_history_cache_path` · `market_ohlcv_cache_dir` · `us_market_ohlcv_cache_dir` · `resolve_learning_dir`/`resolve_state_dir`

## 테스트

`tests/unit/` 중 `trade.learn` 을 import 하는 파일 87개.

## 알려진 한계

- `entry_selection_report`·`thesis_cohort`·`full_chain_replay`는 확인 범위에서 **런타임 소비자가 없다**(테스트·CLI 전용).
- `reject_rollup`은 pyarrow 선택 의존이라 미설치 환경에서 no-op이다.
- 표본 의존 판정(등급·breadth·스코어카드)은 관측 누적 전까지 `INSUFFICIENT`로만 나온다.

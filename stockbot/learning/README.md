# stockbot/learning — 측정·저널·학습

체결·거부 원장을 읽어 **무엇이 실제로 통했는가**를 판정하는 관측 계층(`trade-inert`)이다.
입력 = TradeEvent·reject 원장 · 후보 파일 · 봉 아카이브 → 출력 = 코호트·forward·verdict 리포트 → 표면 리더·회고.

## 1. 저널·거부 원장

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `exit_attribution/journal_writer.py` | `TradeJournalWriter`·`trade_events_filename()` | learning |
| `exit_attribution/closed_trade_builder.py` | `build_closed_trades_with_diagnostics()` | learning·portfolio |
| `exit_attribution/exit_reason_map.py` | `map_exit_reason()` — `position_manager` reason 문자열 → `ExitReason`/tier(STR-19 로 `reverse_signal` 행 추가: 구 매핑 부재로 UNKNOWN 으로 새던 실발화 청산 수리) | learning |
| `exit_attribution/cohort_report.py` | `build_cohort_report()`·`read_trade_events_span()` | scripts(EOD)·surface |
| `exit_attribution/retention.py` | `plan_partition_dir()`·`RetentionPolicy` | `scripts/run_retention.py` |
| `trade_journal_cohort.py` | `build_cohort_stats()`·`prior_write_gate()` | learning |

## 2. 통계 프리미티브 (순수)

라벨링 `backtest.py`·`triple_barrier.py`·`multi_horizon.py` · 검정 `multiple_testing.py`(BH/BHY FDR)·`overfitting.py`(DSR·PBO)·`information_coefficient.py`(rank-IC·ICIR)·`stratified_test.py` · 운영 `us_core_screen_forward.py`.

구 러너 원장·구 데스크(9101) 전용이던 등급 정산(`direction_grade`·`us_stock_direction_grade`)·개선 거버넌스·LAB 실험·신호 스코어카드·교차검증·deny 원장·US 저널은 STR-25 에서 삭제됐다.

## 3. 측정 (`measurement/`)

| 묶음 | 파일 |
|---|---|
| 리플레이 | `historical_replay.py` · `archive_bar_source.py` |
| forward 정산 | `core_screen_forward.py` |
| 성과 | `shadow_trade_summary.py` |
| 세션·관측 | `factor_snapshot.py` · `first5m_volume.py` · `dynamic_threshold.py` · `reject_rollup.py` |
| 회고 | `weekly_review.py`(STR-8 · `refresh_weekly_review()`·`classify_losses()`·`format_weekly_review_message()`) |


### `measurement/reject_tracker/` (거부 코호트 = over-filter 측정)

| 묶음 | 파일 |
|---|---|
| 기록·적재 | `recorder.py` · `models.py` · `loader.py` · `baseline.py` · `forward.py` |
| 판정 | `verdict.py` · `verdict_runner.py` · `tag_verdict.py` · `report.py` |
| 코호트 | `breadth_cohort.py` · `flow_cohort.py` · `sector_cohort.py` · `tag_day_stratified.py` · `tag_edge_report.py` · `signal_unit_registry.py` |
| 캘리브레이션 | `improvement_loop.py` · `backtest_overfitting_runner.py` |

## 4. 계약·불변식

- **trade-inert · 주문 능력 0**: 진입·청산 결정에 값을 주입하지 않는다(다수 모듈 docstring `pure · trade-inert`).
- **look-ahead 차단**: `historical_replay.HistoricalBarProvider` 는 as-of 게이트를 걸고 `triple_barrier` 는 first-touch 순서를 지킨다.
- **net 기준**: 비용이 미배선이면 `net=None` 으로 남기고 0 으로 강등하지 않는다.
- **오염 fail-closed**: `reject_tracker/loader.py` 는 오염 코호트를 통과시키지 않는다.
- **다중검정 통제**: 태그 엣지는 FDR 로 보정하고 승격은 DSR·PBO 를 통과해야 한다(`improvement_loop`). 표본·임계는 결과를 보기 전에 고정하며 부족하면 `INSUFFICIENT` 다.
- **US 규약**: 미장 측정은 `us_*` 모듈로 분리한다.

## 5. 상태 파일·원장 (`stockbot/shared/paths.py`)

원장·리포트 = `entry_deny_log_path()` · `verdict_reports_dir()` · `improvement_dir()` · `weekly_review_dir()`(STR-8 주 1파일).
forward 정산 = `candidate_grade_forward_path()` · `core_screen_forward_path()` · `us_core_screen_forward_path()` · `stock_direction_grade_ledger_path()`/`_report_path()` · `us_stock_direction_grade_ledger_path()`/`_report_path()`.
입력 캐시 = `candidates_dir()` · lake KR D1(`stockbot.markets.kr.sources.kr_lake_daily`) · lake US D1(`stockbot.markets.us.sources.us_lake_daily`) · `index_history_cache_path()` · lake features `MKT:KR` `kr_breadth_*`(시장 내부지표 세션 이력 — 2026-10-04 까지 `market_internals_history.json`) · core 스크린 = 분석 lake `core_screen`(`stockbot.shared.contracts.core_screen`). 계층 = `../../ARCHITECTURE.md` §6.

## 6. 테스트

`tests/unit/` — 저널 `test_cohort_report.py`·`test_trade_events_partition.py` · 거부 코호트 `test_reject_tracker.py`·`test_reject_verdict_runner.py`·`test_tag_verdict.py`·`test_tag_edge_report.py`·`test_tag_day_stratified.py`·`test_improvement_loop.py`·`test_backtest_overfitting_runner.py` · 성과 `test_shadow_trade_summary.py` · forward `test_core_screen_forward.py` · 회고 `test_weekly_review.py`.

## 7. 알려진 한계 (코드 주석에서 확인된 것만)

- `reject_tracker/verdict.py:65`·`verdict_runner.py:536` — 분봉 probe 실패/미배선이면 EOD-only DEGRADED 또는 UNKNOWN.
- `reject_tracker/signal_unit_registry.py:222` — 이벤트 창 안/밖 net R 비교의 ②측정 축은 **미배선**.
- `measurement/weekly_review.py` — 규칙 위반 판정은 원장만으로 재현되는 두 축(1R 예산 초과·스탑
  하향)뿐이다. 추격 진입·미집행 스탑처럼 원장에 흔적이 남지 않는 위반은 **판정하지 못한다**
  (준수율은 그만큼 낙관적이다). 판정 모집단은 **측정 가능한 청산 전수**이고(수익으로 끝난 위반도
  준수율 분자에 든다) 손실 4분류 버킷만 손실 한정이다. 손실 ②분류(규칙이 틀림)는 그 주 표본
  n>=3 기준이라 주 단위 판정이지 승격/폐기 판정이 아니다(그건 cohort/promotion 소관).
- `weekly_review.v1.forced_agenda` 의 모든 항목은 `enforced: false` 다 — 이 producer 는 어떤
  게이트도 닫지 않는다. §7-2 "만료 시 신규 트랜치 매수 정지"는 **미배선**이라 수동 판단이
  필요하다(`PLAN.md` STR-10 잔여).

관련 문서: `../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`.

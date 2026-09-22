# stockbot/portfolio — 장부·자본·리밸런스

체결 원장에서 장부(core book / shadow book)와 자본곡선을 만들고, 목표 비중·편입/제거 job·국면 배합을 계산한다.
입력 = 체결 원장 + 보유 스냅샷 + 스크린 산출 · 출력 = 원장 파일·리밸런스 제안 → 표면 리더·러너.

## 1. 자본·노출

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `capital_accounting.py` | `compute_gross_exposure()`·`GrossExposure` · **단일 장부 NAV**: `read_kr_shadow_side()`·`read_us_shadow_side()`·`compose_shadow_nav_krw()`·`us_side_overlay_krw()`·`us_sizing_equity_usd()`·`ShadowSideTotals`·`ShadowNavView`·`UsSideOverlay`·`NAV_BASIS_*`·`US_TARGET_ALLOCATION_FRAC` | `app.runtime.order_loop`·`app.runtime.observe_loop`·`app.us_shadow_runner` |
| `equity_curve.py` | `build_equity_point()`·`load_equity_curve()`·`write_equity_curve()`·`EquityCurveLedger`·`reconcile_realized_totals()`·`journal_realized_net_total()` | app·surface·analysis·scripts |

## 2. 리밸런스·편입

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `portfolio_rebalance.py` | `build_rebalance_plan()`·`RebalanceProposal`·`review_due()`·`accumulate_review_schedule()`(STR-10 90일/12개월 기한 파생)·`exposure_governor()`·`in_month_end_window()` | `core_rebalance`·`analysis.holding_events` |
| `core_rebalance.py` | `run_core_rebalance_once()`·`load_core_book_for_accounting()`·`done_marker_path()` | `app.runner`(러너 전용) |
| `portfolio_admission_jobs.py` | `submit_portfolio_admission()`·`apply_portfolio_admission_job()`·`drain_portfolio_admission_jobs()`·`PortfolioAdmissionJobStore` | surface·scripts(워커 = 단일 writer) |
| `regime_plan.py` | `build_regime_plan()`·`resolve_targets()`·`split_attack_budget()`·`sleeve_discipline()` | `regime_plan_runner` |
| `regime_plan_runner.py` | `run_regime_plan()` | scripts(EOD 슬롯) |

## 3. 외부·수동 보유

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `manual_positions.py` | `ManualPositionStore`·`ManualPosition`·`normalize_symbol()` | surface·analysis |
| `external_position_annotations.py` | `ExternalPositionAnnotationStore` | surface·analysis |
| `toss_account_ledger.py` | `apply_position_events()`(호출자가 `actor` 를 명시 — 기본값 없음, 진입 리뷰가 여는 분석 job 의 생산자 표기)·`write_daily_pnl_sample()`·`load_entry_reviews()`·`upsert_toss_orders()`·`summarize_pnl_windows()`·`advisory_action_band()` · **STR-1 자본**: `build_capital_snapshot()`·`write_capital_snapshot()`·`detect_capital_flow()`·`record_capital_flow()`·`build_capital_view()` | scripts(`ops/toss_snapshot_consumer.py`, `actor="toss-snapshot-consumer"`)·surface(`/api/capital`)·`learning.measurement.weekly_review` |

## 4. US 레인 (`us_*` 규약)

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `us_portfolio.py` | `submit_us_portfolio_job()`·`drain_us_portfolio_jobs()`·`load_us_portfolio()`·`UsPortfolioTarget`·`UsExitThesis` | surface·scripts |
| `us_core_rebalance.py` | `run_us_core_lane()`·`select_us_core_targets()`·`decide_us_core_actions()`·`UsCoreParams` | `app` |
| `us_cash_ledger.py` | `UsCashLedger` | `app.us_order_runner` |

## 5. 계약·불변식

- **주문 능력 0**: `core_rebalance`·`us_core_rebalance` 는 **반사실 체결**만 기록한다(실주문 0). 발주는 `stockbot/execution`.
- **`portfolio_rebalance` 는 제안만**: 순수 계산·I/O 0. 집행은 `core_rebalance` 가 한다.
- **단일 writer**: 편입/재목표/제거는 typed job 으로 제출되고 워커 한 프로세스만 원장에 적용한다(`portfolio_admission_jobs`·`us_portfolio`).
- **모드 파티션**: 장부·자본곡선 경로는 전부 `mode` 키워드를 요구한다(`core_book_path(..., mode=)` 등) — shadow/live 원장이 섞이지 않는다.
- **US 현금 hard gate**: 체결이 현금을 차감하는 fundable 장부(`UsCashLedger`)를 통과해야 한다.
- **단일 장부 분모는 KRW·읽기 전용·양방향**: `read_kr_shadow_side()`/`read_us_shadow_side()` 가 각 시장의 섀도우 장부 JSON 을 직접 판독하고(portfolio 층은 app 을 import 하지 않는다) 파일 부재는 `None`(미확인)으로 돌려준다 — 0 강등 금지. 판독 불가·구조 파손은 `KrSideUntrusted`/`UsSideUntrusted` 로 fail-loud 하고 호출자가 그 틱 신규 진입을 보류한다.
- **명목자본은 장부의 속성**: `compose_shadow_nav_krw(nominal_krw=…)` 가 직접 받는다(시장 항에는 손익·노출만). 시장마다 명목자본을 들려주면 그 합이 곧 자본 칸막이가 되고, 한쪽 장부를 못 읽는 순간 분모가 0 이 된다. 미확인 쪽은 `nav_basis=US_ONLY`/`KR_ONLY` 로 **그 시장 항만** 제외한다. 환율 비유한/<=0 은 fail-loud(1.0 대체 금지).
- **US 사이징 분모**: `us_sizing_equity_usd(nav_krw, fx)` = `nav × US_TARGET_ALLOCATION_FRAC(0.30) ÷ FX`(`STRATEGY.md` §1 KR:US 7:3). 고정 명목자본 env 없음 — 산출 불가면 등록 보류(폴백 금지).
- **KR 게이트의 US 항**: `us_side_overlay_krw()` 가 US 합계를 KRW 로 환산한 오버레이를 만들고 `ShadowBook.apply_us_side()` 가 패스당 1회 받는다. KR 항은 패스 안에서 변하므로 게이트가 호출마다 라이브로 재계산한다(한 패스에 몰아 넣어 캡을 우회하는 경로 차단).
- `regime_plan` 은 ADVISORY_ONLY — 판정을 소비해 배합을 제시할 뿐 진입을 강제하지 않는다.

## 6. 상태 파일·원장 (`stockbot/shared/paths.py`)

| 대상 | 경로 함수 |
|---|---|
| core 장부·체결·상태 | `core_book_path()` · `core_fills_path()` · `core_rebalance_status_path()` |
| US core 장부 | `us_core_book_path()` · `us_core_fills_path()` · `us_core_status_path()` |
| 목표·이벤트 | `portfolio_targets_path()` · `portfolio_events_path()` |
| 자본곡선 | `equity_curve_path(mode=...)` · `equity_curve_dir()` |
| 편입 job | `portfolio_admission_jobs_dir()` · `portfolio_admission_job_path()` |
| 국면 플랜 | `regime_plan_dir()` · `REGIME_PLAN_JUDGMENT_LOG_FILENAME` |
| 수동·외부 보유 | `manual_positions_path()` · `external_position_annotations_path()` |
| 토스 | `toss_entry_reviews_dir()` · `toss_orders_dir()` · `toss_pnl_samples_dir()` |
| 실계좌 자본(STR-1) | `capital_samples_dir()`(일 1파일 `capital_snapshot.v1`) · `capital_flow_log_path()`(`CAPITAL_DEPOSIT`/`CAPITAL_WITHDRAWAL` 일자파티션) |
| shadow 장부 | `shadow_book_path()` |

## 7. 테스트

`tests/unit/` — `test_portfolio_ledger.py`·`test_portfolio_rebalance.py`·`test_core_rebalance.py`·`test_portfolio_admission_jobs.py`·`test_equity_curve.py`·`test_regime_plan.py`·`test_regime_plan_sleeves.py`·`test_manual_position_review.py`·`test_external_position_review.py`·`test_toss_account_ledger.py`·`test_capital_ledger.py`·`test_us_cash_ledger.py`·`test_us_core_book.py`·`test_us_core_rebalance.py`.

## 8. 알려진 한계

- 코드 주석에서 확인된 `미확인`·`미배선` 표기 없음.
- 자본은 원화 환산 통합 NAV 하나로 본다(목표 KR:US = 7:3). 배합 정본은 `../../STRATEGY.md`.
- STR-1 실계좌 NAV 는 **읽기·표시·대조 전용**이다. 섀도우 사이징 분모는 여전히 명목자본
  (`app.runtime.shadow_lifecycle.nominal_equity_for_shadow_budget`)이고 `build_capital_view()` 의
  괴리 값은 어떤 판정 축도 읽지 않는다.
- 입금·출금은 **원장 기록까지만**이다. 자본곡선의 flow-adjusted(시간가중) 재계산은 미구현
  (`STRATEGY.md` §1 STR-1 잔여) — 현재 자본곡선은 입금분을 수익으로 세지도, 빼지도 않는다
  (분모가 명목자본이라 무영향).
- `detect_capital_flow()` 는 `(사건|None, 사유)` 를 돌려준다. 결제일 결측(구간 안 행)·통화 미상·
  **USD 예수금 동반 변동**(`fx_conversion_unresolved` — 환전과 출금을 원장만으로 못 가른다)은
  사건을 만들지 않고 사유로 남는다. `record_capital_flow()` 의 멱등 키는 날짜쌍(`flow_key`)이되
  금액이 다르면 `revision` 을 올린 **보정 행**을 append 하고 `load_capital_flows()` 가 날짜쌍당
  최신 revision 만 돌려준다(같은 날 2차 입금이 1차 금액에 멈추지 않는다).
- `accumulate_review_schedule()` 은 `added_date` + 시계로 기한을 **파생**한다. 절대날짜를
  `PortfolioTarget` 에 따로 저장하지 않는다(편입일 정정 시 두 진실이 생긴다) — 영속은
  `holding_events.v1`·`weekly_review.v1` 산출물이 맡는다.

관련 문서: `../../ARCHITECTURE.md` §4·§6 · `../../STRATEGY.md` · `../../PLAN.md`.

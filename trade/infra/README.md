# trade/infra — 러너·런타임·표면 경계

거래 시스템을 **실제로 돌리는** 단일 데몬(`python -m trade.infra.runner`)과 그 시간축(루프·스케줄러·부팅·감시), 그리고 표면(대시보드·discord)과 주고받는 파일 경계를 소유한다.

```
trade.infra.runner (단일 프로세스, TRADE_MODE=shadow|live)
 ├ 트레이드 틱: supervise( shadow → observe_loop / live → order_loop )
 ├ 데몬 스레드: scan(_SCAN_SLOTS) · surface-export · watchlist-intake · reintake
 │              interpretation · market-context-fallback · premarket-plan
 │              us-shadow-plan · us-shadow
 └ 경계: 표면→코어 = 요청 마커 / 코어→표면 = export 스냅샷
```

## 모듈 — 러너·스캔·표면

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `runner.py` | 단일 트레이드 데몬 진입점 + in-process 스캔 슬롯 스케줄러 | `main`, `_SCAN_SLOTS` | CLI, desk_methodology |
| `scan_runner.py` | 장전/장중 스캔 진입점(수동 one-shot CLI) | `main` | runner, 워커, desk_methodology |
| `scan_orchestration.py` | provider 조립 + 펀넬 1회 + candidate/reject/측정 영속 | `execute_live_scan`, `run_measurement_scan_once` | scan_runner |
| `scan_profile_resolver.py` | 시각/모드 → 실행 가능한 ScanProfile(순수) | `resolve_runnable_scan_profile` | scan_runner, scan_orchestration |
| `surface_export.py` | 러너가 쓰는 단일 표면 스냅샷 producer | `build_*_section` 계열 | runner, dashboard, 워커, refresh_stock_desk |
| `surface_requests.py` | 표면→코어 요청 마커 프리미티브 | `write_request`, `consume_requests` | discord, dashboard, runner, 워커 |
| `surface_intake.py` | 요청 마커 → 코어 집행(fail-soft) | `consume_watchlist_requests`, `consume_scenario_evaluation_requests` | runner, 워커 |
| `surface_command_receipts.py` | 운영자 명령의 typed 요청/영수증 원장 | `SurfaceCommandReceiptStore` | surface_export, surface_intake, operator_commands |
| `notify.py` | 채널 중립 운영자 알림 코어(durable-before-notify) | `make_alert_sink` | runner, observe/order_loop |
| `delivery_receipt.py` | 운영자 메시지 전달 증거 append-only | `record_delivery_receipt` | runner, 루프 2종, watchdog, run_daily_digest |
| `owner_requests.py` | 봇이 "사람만 할 수 있는 일"을 남기는 원장 | `record_owner_requests`, `project_owner_requests` | dashboard/app, 워커 |
| `manual_positions.py` | 운영자 수동 보유·자본 컨텍스트(advisory-only) | `ManualPositionStore` | dashboard/app, position_advisor |
| `external_position_annotations.py` | 외부 수동 포지션의 로컬 주석 | `ExternalPositionAnnotationStore` | surface_export, operator_commands |
| `desk_source_health_store.py` | 크로스 프로세스 refresh lease + 소스 건강 | `DeskSourceHealthStore` | surface_export, refresh_desk_market_data |
| `macro_release_store.py` | 공식 매크로 발표 point-in-time 스토어 | `MacroReleaseStore` | event_window_stamp, surface_export |
| `public_figure_store.py` | 검증된 공인 발언 원문 append-only | `PublicFigureStore` | surface_export, 워커 |
| `signal_scorecard_store.py` | 심볼별 신호 발행·정확 세션 정산 | `SignalScorecardStore` | external_context_features |

## 모듈 — runtime (시간축)

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `order_loop.py` | 주문 가능 라이브 루프 + 부팅 정합 | `build_order_runtime`, `boot_rehydrate_or_halt` | runner, trade_journal_sink |
| `observe_loop.py` | read-only 관측 루프(shadow) | `build_observe_runtime` | runner, order_loop |
| `shadow_lifecycle.py` | 반사실 진입·사다리·북(실주문 0) | `ShadowBook`, `ShadowPlan` | runner, 루프 2종, surface_export |
| `shadow_approval.py` | revision 고정 Shadow 승인·claim 원장 | `ShadowApprovalGate`, `publish_approved_shadow_manifest` | runner, observe_loop |
| `core_rebalance.py` | CORE 리밸런스·계획 익절 집행(반사실) | `run_core_rebalance_once` | runner, observe_loop, shadow_lifecycle |
| `live_boot.py` | 런 단위 사실 조립 + quote 스택 | `build_live_runtime`, `build_quote_stack` | 루프 2종, probe·availability 스크립트 |
| `run_mode.py` | shadow/live 파티션 방화벽 | `resolve_partition`, `ModePartitionGuard` | 루프·runner·EOD 스크립트 전반 |
| `run_context.py` | 실행 provenance(계좌 지문 포함) | `build_run_context` | live_boot |
| `supervisor.py` | 크래시 재시작 + 서킷 브레이커 | `supervise` | runner, order_loop |
| `runtime_manifest.py` | 의도적으로 활성인 러너 인스턴스 권위 | `RuntimeManifest`, `write_runtime_running` | runner, 루프, watchdog, 워커 |
| `runtime_watchdog.py` | manifest 인지 하드데스 복구 판정 | `run_watchdog_once` | 워커 |
| `heartbeat.py` | 루프별 생존 heartbeat 스탬프 | `make_heartbeat_writer`, `read_heartbeat` | 루프 2종, scan_runner, surface_export |
| `heartbeat_check.py` | 외부 생존 체커 | `check_loop`, `main` | CLI |
| `control_requests.py` | typed durable 런타임 제어 요청·영수증 | `RuntimeControlStore`, `consume_runtime_control_requests` | order_loop, watchdog, surface_export |
| `observe_scheduler.py` | 타입×근접도 티어드 폴 cadence | `ObserveScheduler` | 루프 2종 |
| `idle_policy.py` | 세션 인지 절전 정책(주기만 조절) | `resolve_idle_plan` | runner, 루프 2종, surface_export, 워커 |
| `availability.py` | 세션 분모 availability 체크포인트 | `append_availability_checkpoint`, `rollup_availability` | observe_loop, promotion_report |
| `candidate_state.py` | 후보 평가 → 단일 수명 상태(파생) | `derive_runtime_candidate_state` | observe_loop |
| `transitions.py` | 순수 포지션 전이 탐지 | `detect_transitions` | 루프 2종 |
| `trade_journal_sink.py` | fill/manage/exit → TradeEvent sink | `TradeJournalSink` | order_loop |
| `event_window_stamp.py` | 이벤트 창 would-block 스탬프(관측) | `event_window_entry_stamp` | 루프 2종 |
| `external_context_stamp.py` | 외부 컨텍스트 counterfactual 스탬프 | `external_context_entry_stamp` | runner, 루프 2종 |
| `main.py` | 시나리오 큐 intake 부팅 슬라이스 CLI | `run_once`, `main` | telegram notifier |
| `orchestrator.py` | 은퇴한 Gen1 루프의 잔존 설정(`LoopParams`) | `LoopParams` | order_loop |

## 계약·불변식

- **부팅 게이트 우선**: `TraderEnvGuard.check`가 가장 먼저 돌고 잘못된 env면 프로세스를 fail-close 한다.
- **shadow는 주문 능력 자체가 없다**: `TRADE_MODE=shadow`면 order client를 아예 만들지 않는다(E2 게이트가 `env!="prod"`를 거부).
- **모드 파티션 방화벽**: live/paper writer와 shadow writer가 같은 원장을 공유하지 않는다(`run_mode`).
- **표면 경계 단방향**: 표면→코어는 요청 마커만, 코어→표면은 export 스냅샷만.
- **스캔 실패 격리**: 스캔은 자기 데몬 스레드의 try/except 안에 있어 트레이드 틱을 멈출 수 없다.
- **부팅 재수화 실패 = HALT**: 귀속 불가한 상태로는 라이브 루프를 시작하지 않는다.
- 코어는 discord 표면을 import 하지 않는다(headless 가동). telegram은 예외적으로 in-process sink다.

## 상태 파일 (`trade/shared/paths.py`)

- 표면: `surface_snapshot_path` · `desk_surface_snapshot_path` · `intake_summary_path` · `owner_requests_path` · `surface_command_receipts_dir`
- 요청 마커: `scan_requests_dir` · `watchlist_requests_dir` · `control_requests_dir` · `scan_markers_dir`
- 진입 상태: `scenario_queue_path` · `watchlist_path` · `entry_pause_path` · `marks_path`
- shadow/CORE 원장: `shadow_book_path` · `shadow_comparison_book_dir` · `core_fills_path` · `core_rebalance_status_path` · `equity_curve_path`
- 측정: `reject_records_dir` · `factor_snapshots_dir` · `first5m_volume_dir` · `band_transition_log_path` · `measurement_*_dir`
- 공유 state 루트 직접 파일: `kill_switch.json`, `heartbeat_<loop>.json`, `runtime_state.json`

## 테스트

`tests/unit/` 중 `trade.infra` 를 import 하는 파일 137개. 경계 강제는 `tests/unit/test_process_boundary.py`.

## 알려진 한계

- `heartbeat_check.py`는 확인 범위에서 CLI 전용(런타임 import 소비자 없음).
- `orchestrator.py`는 은퇴한 Gen1 루프에서 살아남은 설정 dataclass 하나뿐이다.
- 새벽 KRX/pykrx 응답 가용성은 미검증이라 `premarket_early`(06:30) 슬롯은 실행 결과를 보고 조정 대상이다(`runner.py` 주석).

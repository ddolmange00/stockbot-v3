# stockbot/app — 러너·루프·스케줄러

프로세스 진입점과 조립 층. 아래 계층(스캔·시나리오·진입·리스크·집행·관리·측정)을 **하나의 트레이드 프로세스**로 묶어 틱을 돌린다.
입력 = env(명시 경로)+스캔 산출+시세 → 출력 = 체결/반사실 체결·원장·표면 스냅샷.

## 1. 프로세스 진입점

| 파일 | 실행 | 역할 |
|---|---|---|
| `runner.py` | `python -m stockbot.app.runner --env-file <path>` — 기동 SSOT = `scripts/restart_bot.py`/`.sh` | 단일 트레이드 데몬. `TRADE_MODE`(기본 `shadow`)로 observe/order 루프를 고르고 스캔 스케줄러·표면 스냅샷 쓰기·워치 인테이크를 데몬 스레드로 띄운다 |
| `us_shadow_runner.py` | `run_loop()`·`run_tick()`·`main()` | US shadow 러너(실주문 0) |
| `us_order_runner.py` | `python -m stockbot.app.us_order_runner` | US 라이브 주문 루프(REGULAR 세션 게이트)·별도 프로세스 |
| `us_scan_runner.py` | `main()` one-shot CLI (`--env-file`·`--slot`·`--dry-run`) | US 전 유니버스 스캔(read-only). PREMARKET 은 러너 `us_premarket` 슬롯이 자식 프로세스로, INTRADAY/CLOSE 는 분석 워커가 호출 |
| `scan/scan_runner.py` | in-process 스케줄러 + one-shot CLI | 장전/장중 스캔 |
| `runtime/main.py` | `run_once()`·`main()` | 시나리오 큐 인테이크 부트 |
| `runtime/heartbeat_check.py`·`runtime/runtime_watchdog.py` | `main()` | liveness·하드데스 복구 |

대시보드(`stockbot.surface.dashboard.app` :9101)와 분석 워커는 `scripts/ops/stock_desk.py` 가 띄운다 — 러너는 직접 spawn 하지 않고 `scripts/restart_bot.py` 에 위임한다.

## 2. 러너 스캔 슬롯 (`runner._SCAN_SLOTS`)

`premarket` 07:00~08:10 (PREMARKET · 주 스캔) · `premarket_catchup` 08:30 (PREMARKET_CATCHUP · 공시·마스터 신선화, 후보 재생성 0) · `orb0906` 09:06 · `intraday1` 10:00 · `intraday2` 11:30 (INTRADAY_UPDATE · 감시 갱신·rescue) · `us_premarket` 21:00~21:45 (US_PREMARKET) · `measurement` 16:10 (MEASUREMENT) · `weekly_review` 일요일 10:00~12:00 (WEEKLY_REVIEW). 시간표 정본 = `../../STRATEGY.md` §12. 표 순서 = 우선순위(한 tick 에 한 슬롯). 슬롯별 KST 창·catch-up·일자별 done 마커·3회 실패 give-up 은 스케줄러 소유.

요일 게이트는 **배타적**이다: 평일 tick 은 `_WEEKEND_SCAN_MODES` 밖 슬롯만, 일요일 tick 은 그 안의 슬롯만 연다(토요일은 둘 다 닫힘).
`INTRADAY_UPDATE` 는 `execute_live_scan(enqueue_update_only=True)` 로 흐른다 — 후보 파일·거절 원장·표면 산출은 그대로이고 **시나리오 큐에 신규 (symbol, playbook) 키만 적재하지 않는다**(기존 키 갱신·reconcile 은 그대로).
`PREMARKET_CATCHUP` 은 스캔이 아니라 `refresh_desk_market_data`(kr_earnings·kr_market_news·watchlist_news·holding_events 강제 갱신) + `load_or_build_taxonomy`(종목 마스터)만 호출한다 — 08:30 에 전체 스캔을 시작하면 개장을 넘긴다(§S10-e).
`WEEKLY_REVIEW` 는 `learning.measurement.weekly_review.refresh_weekly_review()` 산출 후 텔레그램 요약을 fan-out 한다(durable-before-notify).

`us_premarket` 만 in-process 가 아니라 **자식 프로세스**(`run_without_console([repo python, "-m", "stockbot.app.us_scan_runner", "--env-file", <러너 env>], cwd=repo, timeout=2400s)`)로 돈다 — 6천 종목 yfinance 벌크를 매매 프로세스 메모리에 올리지 않는다. NYSE 개장일(`UsTradingCalendar.is_open_day`)이 True 일 때만 열고, 아니면 done 마커 없이 사유 영수증(`status=skipped`·`marker_status=us_market_closed|us_open_day_unknown`)만 남긴다. 자식이 exit 0 을 내도 `US_PREMARKET_<거래일>.json` 이 이 패스에서 다시 쓰이지 않았으면 실패로 올려(`us_scan_no_output`) 기존 재시도·give-up 경로를 탄다.

## 3. `runtime/`

| 묶음 | 파일 |
|---|---|
| 트레이드 루프 | `observe_loop.py`(shadow·read-only) · `order_loop.py`(주문 가능) · `shadow_lifecycle.py` · `orchestrator.py` |
| 부트·조립 | `live_boot.py` · `run_context.py` · `run_mode.py` · `runtime_manifest.py` · `main.py` |
| 생존·복구 | `supervisor.py` · `runtime_watchdog.py` · `heartbeat.py` · `heartbeat_check.py` · `availability.py` |
| 스케줄·절전 | `observe_scheduler.py` · `idle_policy.py` · 승인 `shadow_approval.py` · `control_requests.py` |
| 관측 스탬프 | `event_window_stamp.py` · `external_context_stamp.py` · `candidate_state.py` · `transitions.py` |

## 4. `scan/`

`scan_runner.py`(진입점) · `scan_orchestrator.py`(`run_scan()` 펀넬 1회) · `scan_orchestration.py`(provider 조립+영속 `run_scan_once()`·`run_measurement_scan_once()`) · `scan_profile_resolver.py` · `live_providers.py` · `provider_bundle.py` · `candidate_writer.py`(`write_candidate_file()` candidate.v1).

## 5. US 모듈 (`us_*` 규약)

`us_scan_runner.py`·`us_shadow_runner.py`·`us_shadow_approval.py`·`us_order_runner.py` — KR 모듈과 파일·상태를 공유하지 않는다.

## 6. 계약·불변식

- **부트 가드 우선**: `TraderEnvGuard` 최초 실행·잘못된 env 면 fail-close. env 는 `load_env(명시 경로)` 만.
- **발주 유일 지점 호출자**: 브로커 상태 변경 호출은 `runtime/order_loop.py`(KR)·`us_order_runner.py`(US) 에서만 `stockbot/execution` 클라이언트로 나간다. shadow 모드는 order client 를 만들지 않는다.
- **3중 게이트 기본 잠김**: `KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`.
- **kill/pause 매 패스 재읽기**(fail-safe) — 청산 경로는 막지 않는다.
- **감독 하에서만 가동**: 두 트레이드 경로 모두 `supervise()`(재기동+서킷브레이커) 아래.
- **스캔 실패 격리**: 데몬 스레드 자체 try/except — 트레이드 틱을 멈추지 못한다. **모드 파티션** = `run_mode.ModePartitionGuard`.
- **코어 ↛ discord**(headless 가동). 표면으로 = 스냅샷, 표면에서 = 요청 마커뿐.
- **절전은 주기만 조절**: `idle_policy` 는 산출물을 없애지 않는다(스캔·워치 소비는 대상 밖).

## 7. 상태 파일·원장 (`stockbot/shared/paths.py`)

루트 `resolve_state_dir()`·`resolve_observe_dir()`·`resolve_learning_dir()` · 큐·워치 `scenario_queue_path()`·`watchlist_path()`·`watch_marks_path()`·`marks_path()` · 요청·마커 `scan_markers_dir()`·`scan_requests_dir()`·`control_requests_dir()`·`entry_pause_path()` · 산출 `candidates_dir()`·`surface_snapshot_path()`·`band_transition_log_path()` · 장부 `shadow_book_path()`·`shadow_comparison_book_dir()`·`equity_curve_path()` · 승인 `shadow_approval_manifest_path()`/`_claims_path()`.
kill switch = 공유 state 루트 `kill_switch.json`(`KILL_SWITCH_PATH` override) · trading arm = `trading_arm.json`(`TRADING_ARM_PATH`).

## 8. 테스트

`tests/unit/` — 러너·생존 `test_runner.py`·`test_supervisor.py`·`test_runtime_manifest.py`·`test_runtime_watchdog.py`·`test_heartbeat.py`·`test_availability.py`·`test_idle_policy.py`·`test_run_mode.py` · 루프 `test_live_boot.py`·`test_observe_loop.py`·`test_observe_scheduler.py`·`test_order_loop*.py`·`test_shadow_lifecycle.py`·`test_shadow_approval.py`·`test_runtime_control_requests.py` · 스캔 `test_scan_runner.py`·`test_scan_orchestrator.py`·`test_scan_profile.py`·`test_candidate_writer.py` · US `test_us_scan.py`·`test_us_shadow_runner_comparison.py`·`test_us_order_runner.py`. 경계·런처 위임 = `test_process_boundary.py`.

## 9. 알려진 한계 (코드 주석에서 확인된 것만)

- `runner.py:147` — 06:30 슬롯의 새벽 KRX/pykrx 응답 가용성은 **미검증**(오프라인 리플레이로 확인 불가).
- `runtime/observe_loop.py:410~448` — sector RS·해석 severity·`kr_flow_state`·공식 거래대금 분모는 producer 부재 시 `None = 미배선 inert`.
- US 주문 러너는 현재 **미기동**(`../../ARCHITECTURE.md` §2).

관련 문서: `../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`.

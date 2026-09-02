# infra 계층 — 단일 러너·런타임 루프·표면 경계 사전 (작동원리 한눈에 보기)

> **이 파일 = "infra 계층의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> infra 는 **① 단일 trade 프로세스 진입점(runner) ② 부트·모드·프로비넌스 파티션 ③ trade-tick 루프 본체
> (order/observe/shadow) ④ 운영 감시(supervisor·heartbeat·cadence) ⑤ 스캔 오케스트레이터 ⑥ 표면 경계
> (요청 마커·export·notify)** 를 담당한다 — 매매 판단(risk/entry/manage 수식)은 각 도메인 계층 소관이며
> 여기는 그 판단이 **언제·어느 프로세스에서·어떤 안전장치로** 실행되는지의 배선이다.
> 코드에 흩어진 docstring 을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 현행 계획과 완료 조건 = [plan.md](plan.md). 과거 재설계 이력은 Git에 보존한다.
> 프로세스 토폴로지 = [architecture.md](../../.claude/rules/architecture.md).

파일 수·줄 수 스냅샷은 유지하지 않는다. 현재 구성은 아래 코드 지도와
`find trade/infra -type f -name '*.py'` 결과로 확인한다.

## 0. 프로세스 토폴로지 (D1 — 구 v3_discord/v3_trader 2-프로세스 세계관 폐기)

```
┌───────────────────── trade.infra.runner (단일 trade 프로세스 · KIS 전체키 · env/trade.env) ─────────────────────┐
│                                                                                                                │
│  TraderEnvGuard.check() → reject_legacy_shared_dirs()   ── boot guard FIRST·fail-closed(§1-1)                 │
│                                                                                                                │
│  scan 스레드(daemon)                    trade-tick(supervise() = crash-restart + circuit breaker)             │
│   _ScanScheduler → _SCAN_SLOTS 5슬롯      TRADE_MODE=shadow → observe_loop.main                               │
│   (premarket/orb0906/intraday×2/           (주문 0·KisReadOnlyClient만 구성·would_trigger 후보를              │
│    measurement) → scan_runner              shadow_lifecycle 로 faithful-shadow counterfactual 진입)           │
│    .run_scan_once() lazy-import(§1-5)     TRADE_MODE=live    → order_loop.main                                │
│                                             (발주 4중 방어: env=="prod" ∧ ENABLE_TRADING ∧                    │
│  surface-export 스레드(daemon)               CONFIRM_LIVE_TRADING[OrderRuntime 생성자 강제] ∧                  │
│   _SurfaceExportScheduler(10s 기본)          kill_switch_active[매 틱 read] ∧ risk 초크포인트)                 │
│   → surface_export.export_surface_                                                                            │
│     snapshot()(§2)                       watchlist-intake 스레드(daemon)                                      │
│                                             _WatchlistIntakeScheduler → surface_intake                        │
│                                             .consume_watchlist_requests()(§2)                                 │
└───────────┬───────────────────────────────────────────────────────────────┬──────────────────────────────────┘
            │ write(durable JSON, atomic)                                    │ read(요청 마커, best-effort-once)
            ▼                                                                │
  data/observe/surface_snapshot.json                              data/state/watch_requests/ · scan_requests/
            │                                                                ▲
    ┌───────┴────────┐                                        surface_requests.write_request()(§2, write-only)
    ▼                ▼                                                       │
dashboard.app    surface.discord.main ───────────────────────────────────────┘
(무키·read-only)   (무키·SurfaceEnvGuard = KIS_* 전 네임스페이스 거부)
surface_reader     /scan refresh · /watch_add · /watch_remove = 마커 write만(직접 실행 능력 0)
직독

EOD 스크립트(launchd, 읽기 위주) — run_daily_digest · run_eod_verdict · run_eod_cohort ·
  run_retention · run_calibration_report (scripts/)
```

- **경계**: trade 코어 ↛ surface.discord(러너는 headless 가동 가능) · surface ↛
  trade.{execute,risk,infra.runtime,infra.runner,infra.scan_runner}(무주문능력 floor) —
  `tests/unit/test_process_boundary.py` 로 강제. [architecture.md:10-24](../../.claude/rules/architecture.md).
- **발주 4중 방어**: ①발주 게이트(env=="prod" ∧ ENABLE_TRADING ∧ CONFIRM_LIVE_TRADING 3중, `KisOrderClient`
  생성자 — [kis_order_client.py:90](../../trade/execute/kis_order_client.py)·게이트별 raise
  [113](../../trade/execute/kis_order_client.py)·[117-118](../../trade/execute/kis_order_client.py)·
  [122-123](../../trade/execute/kis_order_client.py)) ②kill_switch(`kill_switch_active` 매 틱 검사 —
  [order_loop.py:4490](../../trade/infra/runtime/order_loop.py)·
  [4893](../../trade/infra/runtime/order_loop.py)·[5240](../../trade/infra/runtime/order_loop.py))
  ③risk 단일 초크포인트([risk_engine.py:159,172](../../trade/risk/risk_engine.py)) ④발주 유일 지점 1곳
  ([kis_order_client.py:72](../../trade/execute/kis_order_client.py) `KisOrderClient`).
- candidate.v1 파일·시나리오 큐는 표시·감사 export(§ observe/strategy README 참조) — infra 는 그 진입 결정을
  **실행**하는 층이지 산출하는 층이 아니다.

---

## 1. 러너·런타임 (18파일) — [../../trade/infra/runner.py](../../trade/infra/runner.py) ·
[../../trade/infra/runtime/](../../trade/infra/runtime/) · [../../trade/infra/scan_runner.py](../../trade/infra/scan_runner.py)

### 1-1. 단일 러너 진입점 (root — 1파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **runner** | `python -m trade.infra.runner` = 유일한 trade 데몬. mode별 observe/order 분기, 부트 후 active-runtime manifest 영속, scanner top-level 예외를 1/2/4/8초 bounded backoff 후 5회/300초에 component HALTED로 남김. trade-tick은 `supervise()`로 감싸고 clean exit만 manifest stopped 처리 | S4-6c2·SH-6.1~6.3 | [runner.py](../../trade/infra/runner.py) |

### 1-2. 부트·모드·프로비넌스 파티션 (5파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **run_mode** | 모드 파티션 방화벽 — live/counterfactual 이 물리적으로 분리된 subtree(`<root>/<mode>/...`)에만 쓰게 강제, 디렉터리별 `.run_mode` sentinel 로 이종모드/심링크/손상을 boot 시 FAIL-CLOSED(원칙 H 분기표 8케이스) | V2 사고 승계(공유 원장 mode-flag 만으로 오염 방지 실패) | [run_mode.py:1](../../trade/infra/runtime/run_mode.py)·[27-37](../../trade/infra/runtime/run_mode.py)(분기표) |
| **live_boot** | 라이브 런타임 부트 조립 — KisConfig(paper\|prod) 생성 + 모드 파티션 secure(어떤 write 도 이전엔 금지) + RunContext 생성. 주문 0·네트워크 0(토큰 매니저는 생성만, 인증은 안 함) | Phase 5D-2b-3 b3-① | [live_boot.py:1](../../trade/infra/runtime/live_boot.py) |
| **run_context** | 모든 영속 아티팩트에 `run_id/mode/broker/account_hash(sha256[:12], raw 미저장)/market/source` provenance 스탬프 — 기록을 자기-식별화 | V2 추적불가 사고([[feedback-traceability]]) | [run_context.py:1](../../trade/infra/runtime/run_context.py) |
| **main**(intake) | `python -m trade.infra.runtime.main` — 시나리오 큐 rehydrate → intake 로그 append → 텔레그램 notify 만 수행하는 INTAKE 슬라이스(라이브 루프 본체 아님, 그건 order/observe_loop). run_once 는 큐에 read-only, append-only 감사 로그만 씀 | S4-6c1 컷오버(입력경계 = candidate 파일 → 시나리오 큐) | [main.py:1](../../trade/infra/runtime/main.py) |
| **candidate_state** | `RuntimeCandidateState` 리듀서 — 라이브 평가(bool 플래그)를 단일 lifecycle state(RETIRED/BLOCKED/INVALIDATED/ENTRY_ELIGIBLE/ARMED/WATCHING) 로 매핑하는 순수 read-only projection. 주문 결정과 무관(잘못돼도 대시보드만 틀림) | skeleton §2/§9 S-B1 | [candidate_state.py:1](../../trade/infra/runtime/candidate_state.py)·[23](../../trade/infra/runtime/candidate_state.py)(enum) |
| **runtime_manifest** | `active_runtime.json` atomic 권위 — mode·boot ID·PID·OS process 시작시각·expected loop/thread·generation·component 상태. PID 숫자뿐 아니라 OS 시작시각을 대조해 PID 재사용을 생존으로 오인하지 않음 | SH-6.1 | [runtime_manifest.py](../../trade/infra/runtime/runtime_manifest.py) |

### 1-3. trade-tick 루프 본체 (6파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **order_loop** | 발주 가능 라이브 루프(6,684줄) — `OrderRuntime` 이 `KisOrderClient` 보유(생성자가 env=="prod"∧ENABLE_TRADING∧CONFIRM_LIVE_TRADING 3게이트를 **타입으로** 강제), `boot_rehydrate_or_halt` 로 fail-closed 재기동(미귀속 보유물=HALT), `order_tick`/`run_order_loop` 이 활성화→watcher→사이징→risk→decide→제출→체결반영(합성스톱·부분체결·PARTIAL/FULL_EXIT)을 매 틱 수행 | Phase 5D-2b-3 S4a~S6b(entry+exit+synthetic protection) | [order_loop.py:1](../../trade/infra/runtime/order_loop.py)·[399](../../trade/infra/runtime/order_loop.py)(`OrderRuntime`)·[588](../../trade/infra/runtime/order_loop.py)(`KisOrderClient(...)`)·[5329](../../trade/infra/runtime/order_loop.py)(`order_tick`)·[5634](../../trade/infra/runtime/order_loop.py)(`run_order_loop`) |
| **observe_loop** | 주문 0 read-only shadow 루프 — **KIS read-only 키 보유**(env/trade.env 주키로 실 KIS 조회 — 무키 아님·표면과 다름). 주문 불가의 정확한 근거 = **order client(`KisOrderClient`) import 없음**(구성은 `KisReadOnlyClient` 만). 단 "order-path import 없음"은 거짓 — [observe_loop.py:107-116](../../trade/infra/runtime/observe_loop.py)이 `trade.execute` 5모듈(entry_freeze_gate·kis_holding_view·order_reconciler·order_state_machine·position_ownership)을 **판정·시뮬용**으로 import 한다. 같은 프로세스에서 order_loop 정적 도달성도 존재([runner.py:988](../../trade/infra/runner.py) 지연 import — live 모드 선택 시에만 실행). `observe_once` 6단계(AUTH PROBE→BALANCE→OWNERSHIP→RECONCILE→SNAPSHOT→GATE), would_trigger 후보는 exact Shadow 승인 선점 뒤 `_shadow_enter_or_plan`/`_dry_run_entry` 로 shadow_lifecycle 에 위임(counterfactual 진입) | Phase 5D-2b-3 b3-②·RD-8.17·SB-4 문구 정정(2026-09-02) | [observe_loop.py](../../trade/infra/runtime/observe_loop.py) |
| **shadow_approval** | 장전 LLM의 `PROPOSAL_ONLY` plan을 현재 queue/evaluation exact identity(candidate·scan·match·scenario·bar revision)와 재대조해 `SHADOW_ONLY` 매니페스트로 고정한다. missing/corrupt/stale/tamper는 신규 노출 fail-closed. 별도 atomic claim 원장이 종목별 `FIRST_VALID_WINS`를 재시작 후에도 보존하며 ShadowBook 생성 실패 때만 선점을 해제한다. live order loop와 수동 `entry_arm_cohort`는 소비하지 않는다 | Phase 4 승인 매니페스트·RD-8.17 | [shadow_approval.py](../../trade/infra/runtime/shadow_approval.py) |
| **shadow_lifecycle** | faithful-shadow 포지션 라이프사이클. 현재 세션 상·하한가와 executable-side 잔량으로 lock을 분류해 하한가 SELL/상한가 BUY 체결을 발명하지 않고 pending으로 영속한다. 거래 가능 복구 시 SELL은 최초 blocked 가격과 복구 가격 중 불리한 값으로 체결 | flow/10 D0·체결 정직성 | [shadow_lifecycle.py](../../trade/infra/runtime/shadow_lifecycle.py) |
| **orchestrator** | Gen1 `TradingLoop`(퇴역) 의 `LoopParams` 만 잔존 — sector/spread 의 neutral stand-in(soft downsize 만 가능, PASS 조작 불가). order_loop 이 여전히 import(안정 경로 보존 목적, 로직 아님) | D6(Gen1 퇴역·Gen2 trade_events.jsonl 로 대체) | [orchestrator.py:1](../../trade/infra/runtime/orchestrator.py)·[19](../../trade/infra/runtime/orchestrator.py)(`LoopParams`) |
| **transitions** | 포지션 전이 순수 감지(진입/청산/부분청산/추가매수/상태변화) — order_loop·observe_loop 공용, 이전 `order_loop._detect_transitions` 와 byte-for-byte 동일 동작. observational only(managed/ledger/orders 무변경) | P1-3/R7-D1 | [transitions.py:1](../../trade/infra/runtime/transitions.py)·[23](../../trade/infra/runtime/transitions.py)(`detect_transitions`) |
| **trade_journal_sink** | order_loop SYNC/PROTECT phase 가 fill/manage/exit 확정 **후** 호출하는 학습루프 sink — 이미 산출된 행(FillBuildRow 등)만 READ 해 `TradeEvent` 를 `trade_events.jsonl` 로 흘림(가산 관측, 기존 주문/체결/realized/포지션 경로 1bit 무변경). fail-soft·멱등(event_id = fill 데이터에서 도출) | flow/10 ⑥(19 청산→attribution→04 랭킹 환류) | [trade_journal_sink.py:1](../../trade/infra/runtime/trade_journal_sink.py) |

### 1-4. 운영 감시 — supervisor·heartbeat·cadence (4파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **supervisor** | crash-restart supervisor(loop-agnostic, in-process) — 클린 반환=재시작 안 함, `Exception`=exponential backoff 재시작, `max_restarts`/`window_sec` 초과 시 circuit breaker 가 멈추고 CRITICAL alert, `KeyboardInterrupt`/`SystemExit` 은 그대로 전파(삼킴 금지) | Phase 5D-2b-3 S0c | [supervisor.py:1](../../trade/infra/runtime/supervisor.py)·[63](../../trade/infra/runtime/supervisor.py)(`supervise`) |
| **heartbeat** | 루프별 atomic liveness heartbeat + progress-pulse 시 mode-partition availability JSONL 체크포인트(raw stale/reconcile/order telemetry·wall+monotonic 증거) | P1-2·SH-7.3 | [heartbeat.py](../../trade/infra/runtime/heartbeat.py) |
| **runtime_watchdog** | active manifest·OS process identity·current heartbeat를 대조. alive-stale는 경보만, proven-dead만 `restart_bot.sh start`; 새 manifest+실제 PID 생존을 bounded 재검증한 뒤에만 성공 처리. 5회/300초 durable breaker와 flock 단일실행. LaunchAgent는 background child 생존을 위해 `AbandonProcessGroup=true`; 장애 episode terminal delivery receipt/dedup | SH-6.2~6.4 | [runtime_watchdog.py](../../trade/infra/runtime/runtime_watchdog.py) |
| **availability** | coverage 전 날짜를 session/closed로 완전 분류한 실제 session authority 위에서 raw stale/reconcile/order-rtt를 재계산하고 same-boot·seq+1·wall+monotonic·bounded-gap GOOD만 집계. 대시보드 표본기간 coverage 강제; 부분범위/원장 부재·손상은 INSUFFICIENT | SH-7.3 code+authority complete·운영 checkpoint 잔여 | [availability.py](../../trade/infra/runtime/availability.py) |
| **observe_scheduler** | 적응형 관찰 cadence 티어드 스케줄러(HOT/WARM/COLD) — (종목타입[단타/스윙] × 트리거 근접도)로 폴 우선순위 차등, 매 폴마다 tier 재평가(멀던 게 다가오면 즉시 HOT 승격), 제한된 KIS 대역폭을 우선순위 배분(non-HOT 아사 방지). 주문·측정 가중 무관(원칙 G — "얼마나 자주 볼지"만) | observe 전용 read-only cadence | [observe_scheduler.py:1](../../trade/infra/runtime/observe_scheduler.py)·[28](../../trade/infra/runtime/observe_scheduler.py)(`Tier`) |

### 1-5. 스캔 오케스트레이터 (root — 1파일, 1,265줄)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **scan_runner** | 장전/장중 스캔 오케스트레이터 — 스케줄 스캔의 **유일 경로 = runner 의 in-process `_SCAN_SLOTS`**(이 모듈을 lazy-import 로 구동, restart_bot.sh SCAN_SLOTS 와 byte-parity). 수동 one-shot CLI 도 겸함: `TraderEnvGuard.check()`(D1: 스캐너-키 방화벽 폐지) + 러너 heartbeat 신선 감지 시 CLI 거부(`--force` 우회, 가동 중 러너와의 큐레이션 레이스 차단) → `build_live_provider()` → `run_scan_once()`. 성분 100% `trade/*`(discord 라이브러리 의존 0 — 코어 귀속) | S6 잔여2(cross-process 레이스)→S7-W3(heartbeat 차단으로 구조 마감) | [scan_runner.py:1](../../trade/infra/scan_runner.py) |

*(+ `runtime/__init__.py` 마커 — eager import 0, 순환/조기로딩 회피 docstring 전용 [runtime/__init__.py:1](../../trade/infra/runtime/__init__.py))*

---

## 2. 표면·외부 조회 경계 — [../../trade/infra/](../../trade/infra/)

> keyless 표면과 credential 보유 producer/runner 사이에는 코드 capability를 넘기지 않고 파일 경계
> (요청 마커 / redacted snapshot / receipt)만 공유한다. 토스 조회 producer도 같은 격리 원칙을 따르며
> Surface는 credentialed client를 import하지 않는다.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **surface_requests** | 표면→코어 요청 마커 프리미티브 — `write_request`(payload → `<UTC초정밀>-<uuid8>.json` atomic write, 파일명 사전순=시각순) / `consume_requests`(시각순 drain, 손상·핸들러 실패 마커도 **삭제**해 poison-loop 방지 = best-effort-once). 디렉터리 경계만 공유(코어 로직 import 0) | S6-B2 | [surface_requests.py:1](../../trade/infra/surface_requests.py)·[25](../../trade/infra/surface_requests.py)(`write_request`)·[37](../../trade/infra/surface_requests.py)(`consume_requests`) |
| **surface_intake** | 요청 마커 → 코어 집행 — 러너 스레드가 주기 호출해 워치리스트 등록/제거(`WatchlistCurationStore`, source="manual")를 적용, 절대 raise 하지 않음(fail-soft). `CURATION_WRITE_LOCK` 으로 스캔스레드↔intake스레드 lost-update 레이스 직렬화(S6 검수 F1 수정) | S6-B2 | [surface_intake.py:1](../../trade/infra/surface_intake.py) |
| **surface_export** | 코어→표면 export 스냅샷 생산. candidate evidence와 full `ScenarioMatchSet`, per-symbol `CompanyAnalysis`의 동일-revision Quick/Full view, durable `EVALUATE_SCENARIOS` job/result를 투영한다. watchlist 현재 레코드의 정확한 등록·제거 날짜/사유/provenance는 가격 없는 lifecycle event로 보존한다. board별 수급은 실제 provider와 완료-session anchor가 함께 있을 때만 `market_flows`로 내고 결손은 `UNSUPPORTED`다. one-shot export는 새 `MarketBrief`를 archive한 뒤 같은 atomic output에 갱신 catalog를 포함하고, brief source digest는 embedded archive를 제외해 자기참조하지 않는다. malformed row/file은 sibling을 지우지 않고 `BROKEN`으로 격리하며 `capture_price`는 현재가로 위장하지 않고 `scan_price`+기준시각으로 낸다. 평가 worker의 one-shot refresh는 network enrichment를 비활성화한다. state 루트 해석은 `resolve_state_dir` SSOT 한 지점이며(리터럴 재해석 0 — `tests/unit/test_paths.py` 가 소스 수준으로 잠근다), 스냅샷은 실제로 해석한 계층 루트·cwd·entrypoint·pid를 `producer_roots`로 각인하고 "state 계층 전 섹션 0 + observe 계층 실데이터"를 `state_layer_anomaly`와 warning 로그로 낸다(SC-0 재발 가드 — 경로 오해석을 "0건(정상)"으로 강등하지 않는다) | S6-A/D4 + Phase 1~2 Research parity + SC-0 | [surface_export.py](../../trade/infra/surface_export.py) |
| **notify** | 채널중립 operator-alert 코어 — `make_alert_sink` 가 CRITICAL 로그 + durable JSONL append + optional `notify` callable fan-out(텔레그램은 표면층에서 주입, 여기선 transport 0). **durable-before-notify**(durable write 가 먼저 — 느린/실패한 notifier 가 durable 기록 비용을 못 물림). never-raise(alert 부수경로가 매매 루프를 죽이면 안 됨) | S6-B2(telegram 표면에서 분리) | [notify.py:1](../../trade/infra/notify.py)·[21](../../trade/infra/notify.py)(`make_alert_sink`) |
| **delivery_receipt** | operator-facing 메시지의 ENQUEUED/SENT/FAILED terminal 결과를 message_id와 함께 append-only JSONL로 영속 | SH-6.4 | [delivery_receipt.py](../../trade/infra/delivery_receipt.py) |
| **external_position_annotations** | `MANUAL_EXTERNAL` 포지션의 operator thesis·strategy·stop·target·horizon을 broker와 분리된 atomic local SSOT로 저장한다. UPSERT/REMOVE request ID·actor·timezone을 history로 보존하고 중복 ID의 다른 payload나 손상 history는 fail-loud한다. Surface는 손상을 정상 미주석으로 강등하지 않고 `ANNOTATION_STORE_BROKEN`·`REVIEW/BLOCKED`로 투영한다 | P3-B offline preflight | [external_position_annotations.py](../../trade/infra/external_position_annotations.py) |

전용 토스 producer [sync_toss_positions.py](../../scripts/sync_toss_positions.py)는 `0600` env·salt와 OAuth 키 두
개만 읽는 별도 one-shot이며 runner·surface·주문 모듈을 import하지 않는다. 성공·실패 attempt receipt와 마지막
snapshot 보존을 담당한다. [refresh_stock_desk.py](../../scripts/refresh_stock_desk.py)는 자격증명·네트워크 없이
snapshot과 annotation을 Surface에 재투영한다. 두 실행 파일의 존재는 실계좌 probe·스케줄 운영 채택을 뜻하지
않는다. 허용되지 않은 HTTP capability 관측은 typed `TossIsolationViolation` 실패 receipt와 redacted CLI
JSON으로 닫힌다. 전용 secret file은 same-fd `O_NOFOLLOW`·regular-file·`0600`·current-owner·size 검증 뒤
파싱하고, output write target을 네트워크 전에 probe한다. attempt는 `STARTED`, commit 직전 snapshot/event
identity를 가진 `COMMITTING`, terminal 상태 순으로 atomic 교체한다. 금지 endpoint는 event/snapshot 쓰기 전
precommit guard가 막으며, 최종 receipt 갱신 실패 시 `COMMITTING`을 보존해 commit 여부를 재조정할 수 있다.
`--contract-check`의 `CONTRACT_READY`는 이 local file/process contract만 뜻하고 OAuth·등록 IP·live holdings
준비 완료를 뜻하지 않는다.

실제 제한 probe 명령과 수용 증거 순서는
[완성형 Workstation 계획 작업 12](../../docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md)의
“승인 후 제한 probe 순서”만 따른다. 2026-07-30 대표님 승인 아래 전용 두 키·salt·`accountSeq=1`·등록 IP를
실검증했고 token/accounts/holdings one-shot과 credential-free Desk 재투영을 완료했다. 당시 holdings는 0개,
주문 endpoint 호출은 0건이었다. 이 성공은 스케줄 설치·자동매매 소비 승인을 뜻하지 않는다.

2026-08-01 curses Desk(`surface/desk/**`)를 삭제하고 Desk 표면을 웹 하나로 단일화했다. canonical 실행은
[ops/stock_desk.py](../../scripts/ops/stock_desk.py)이며 read-only `dashboard.app`(:9101)·분석 워커를 띄운다.
**2026-08-03 KP-4.6 으로 앱 기동과 자동매매를 분리했다**(구 서술 "앱이 트레이드 러너를 보장 기동하고
entry_pause 부재 시 OFF 파일을 생성하며 토글은 entry_pause 만 제어한다"는 폐기 — owner "앱 켜면 자동매매
배선 없이 나머지 기능만"): `--ensure` 기본은 **러너 미기동**이고(`--with-runner` 가 구 동작), 데스크 토글
`POST /api/control/bot` 이 진입 스위치 **+ 러너 프로세스 수명**을 함께 소유한다(ON=런처 `start` 위임 후
성공 시에만 진입 개방 · OFF=진입 잠금 뒤 `stop trade_runner` 위임). 수명 조작은 공식 런처 argv 2개뿐이고
대시보드가 러너를 직접 spawn 하거나 시그널을 보내지 않는다. 구 TUI의 `[M]` 주석 입력은
[operator_commands.py](../../trade/application/operator_commands.py)로 이관해 웹 라우트
`POST /api/position/annotation`이 호출한다. 주석은 로컬 원장에만 쓰고, Surface의 PositionReview 갱신은
[refresh_stock_desk.py](../../scripts/refresh_stock_desk.py) 또는 runner의 재투영이 담당한다. 재투영은
stale Surface의 `loop_running`을 writer 증거로 쓰지 않고 canonical snapshot `flock`을 nonblocking으로 잡은
뒤 현재 heartbeat를 확인하며, active writer가 있으면 defer한다. runner는 같은 lock의 blocking writer다.
대시보드는 Toss/order capability와 프로세스 시그널 능력을 갖지 않는다(`tests/unit/test_process_boundary.py`
의 웹 Desk 가드 4종이 기계 강제).

**데이터 상태 2축 분리(2026-08-04 KP-4.5⑥)**: `dashboard/surface_reader.py`의 `data_status`는 **파일 판독
결과**(부재 offline / 손상 broken / 판독OK live)일 뿐 데이터가 신선하다는 뜻이 아니다 — 봇이 며칠 멈춰도
파일은 멀쩡히 읽히므로 화면이 그 값을 "데이터 live"로 쓰면 낡은 스냅샷을 실시간이라 말한다. 그래서 같은
리더가 `data_freshness`(LIVE / FALLBACK / DEGRADED / STALE · 파일 문제면 OFFLINE / BROKEN)를 추가로 싣고
표시 권위는 그쪽이다. 판정 입력은 전부 스냅샷 실필드다 — `generated_at_utc` 나이(임계 5분 = producer
export 주기 10s 장중·60s 절전의 5회 연속 결번), producer가 쓴 `section_health`, 그리고 폴백 마커
(`kr_earnings.rows[].basis != statutory` · `benchmark_race.series[].basis == US_CLOSE_USD_UNCONVERTED` ·
`watchlist.rows[].current_price_stale`). `UNSUPPORTED`는 고장이 아니라 능력 사실이라 목록·사유에만 싣고
등급을 내리지 않는다(등급에 넣으면 상시 DEGRADED로 굳어 신호가 죽는다). `GET /api/alerts`는 같은 스냅샷
에서 **판정 가능한 위험만** 만든다(kill switch · `producer_roots.state_layer_anomaly` · 신선도 등급 ·
BROKEN 구획 · 폴백 사용 · 진입 잠금) — 브로커 연결·주문 지연처럼 소스 없는 알림은 만들지 않는다.

**소비처 실측**: `make_alert_sink` ← [observe_loop.py:2166](../../trade/infra/runtime/observe_loop.py)·
[order_loop.py:6011](../../trade/infra/runtime/order_loop.py). `consume_requests`(scan) ←
[runner.py:218-220](../../trade/infra/runner.py). `consume_watchlist_requests` ←
[runner.py:125](../../trade/infra/runner.py).

---

## 3. 영속 — data/ 4계층 (D5 완결) — [../../trade/shared/paths.py](../../trade/shared/paths.py)

> infra 의 모든 durable read/write 는 이 4계층 경로 SSOT 를 통해서만 이뤄진다(개별 아티팩트 env 키 신설 금지
> — 계층 루트만 `settings.get(LAYER_KEY, DEFAULT_CONST)` 로 오버라이드). 구 `shared/` 는 S7-W2 에서 물리
> 이동 완료·소멸(legacy `SHARED_*` env = 부팅 fail-loud).

| 계층 | 경로 | 역할 | file:line |
|---|---|---|---|
| **state** | `data/state` | 시나리오 큐·워치리스트·북(재기동 복구용 내부 영속) — scan_requests/·watch_requests/·kill_switch.json·heartbeat_*.json 도 이 아래 | [paths.py:64](../../trade/shared/paths.py) |
| **ledger** | `data/ledger` | 체결·포지션·realized 원장 | [paths.py:65](../../trade/shared/paths.py) |
| **learning** | `data/learning` | thesis·측정·forward 학습 저널(trade_events.jsonl 계열) | [paths.py:66](../../trade/shared/paths.py) |
| **observe** | `data/observe` | 스캔 산출·reject·factor 관측·`surface_snapshot.json` | [paths.py:67](../../trade/shared/paths.py) |

실측(2026-07-12): `data/{ledger,learning,state,observe}` 4개 디렉터리만 존재(구 `shared/` 디렉터리 소멸 —
현재 경로 검증 `grep "shared/"` → 0).

---

### QL — 데스크 시세 폴 루프 (2026-08-05 구현)

owner: *"종목들 현재시세·어제 장마감 대비 몇퍼 움직였는지 안 나오네"* + *"검색해서 나온 한 종목은
그 시간 실시간으로."*  **왜 없었나**: 현재가의 유일한 생산자가 러너의 ``marks.json`` 이었고 러너는
꺼져 있다(owner 의도). 조회 기능은 자동매매와 무관해야 하므로(KP-4.6) **분석 워커**가 만든다.

```
data/state/quote_watch/<KR|US>_<코드>.json   ← 데스크가 분석 화면 여는 동안 30초마다 재발행(TTL 2분)
        ↓ 워커 틱마다 값싼 시계 검사
①활성 조회 7초(장중)/60초(장외)  ②기본 60초: 보유(core+shadow)∪목표∪관심 상한 50
        ↓ KIS inquire-price(FHKST01010100) — 계정없는 quote 키(주문·잔고 구조적 불가)
data/state/quote_poll.json  → surface mark overlay + GET /api/quotes → 분석 헤더·관심종목·포폴 목표 표
```

- 코드: [../../trade/application/quote_poll.py](../../trade/application/quote_poll.py)(폴·파싱·투영) ·
  [../../scripts/ops/stock_analysis_worker.py](../../scripts/ops/stock_analysis_worker.py)
  `_drain_quote_poll` · [../../dashboard/app.py](../../dashboard/app.py) `/api/quotes`·`/api/quote_watch`.
- **KR 값은 응답 필드 그대로**: `stck_prpr`·`prdy_vrss`·`prdy_ctrt`, 부호는 `prdy_vrss_sign`
  으로 확정한다(원본이 절대값을 담아도 안전 — `kis_index_realtime`·`night_market` 과 같은 규약).
  기준가 `stck_sdpr` 교차검산이 어긋나면 **값을 고치지 않고 플래그**만 남긴다(응답이 권위).
  필드는 2026-08-05 라이브 probe(`scripts/probe_kis_price_band.py` · 80필드)로 확인했다.
- **콜 예산**: 기본 폴 상한 50(초과분은 사유 기록) · 활성 조회 종목은 기본 폴에서 제외(중복 콜 0) ·
  장외에는 기본 폴 0 · 화면을 닫으면 마커 TTL 만료로 고빈도 폴이 자동 종료된다.
- **정직 규약**: 부분 갱신(못 받은 종목의 옛 값을 지우지 않는다) · 행마다 나이(age_sec)와
  STALE(3×주기 초과). US는 거래소 캘린더와 조기폐장으로 DAY/PRE/REGULAR/AFTER/CLOSED를 판정하고
  현재 phase 가격 하나와 최근 완료 정규장 종가만 노출한다. 확장장 등락률은 검증된 정규장 종가 대비이며,
  종가를 못 구하면 퍼센트를 만들지 않는다. 시세가 없으면 기존 폴백을 쓰되 basis와 나이를 함께 표시한다.
- **실측(2026-08-05 장중)**: 20건 중 19건 2.5초 · 활성 조회 연속 갱신 7.1초(체감 실시간) ·
  검산 불일치 0. 실가동이 잡은 결함 1건: shadow book 의 키는 **포지션 id**(`439960|S10_...`)라
  그대로 폴하면 KIS 가 `rt_cd=2 OPSQ2002` 로 거절한다 → `positions[*].position.symbol` 로 수리.
- **경계**: 시세 TR 만 호출(주문·잔고 클라이언트 생성 0) · 러너·kill·env 무접촉 · 대시보드는 여전히
  KIS 를 부르지 않는다(마커만 쓰고 산출을 읽는다). REST 한계 정직 — 틱 단위 실시간은 러너 웹소켓 소관.

### RD-8.19/US U4.1 Shadow LLM 런타임 폐회로 (2026-08-09)

KR 장전 스캔 callback은 LLM을 직접 기다리지 않고 `premarket-plan` daemon에 신호만 보낸다. daemon은
exact 분석 대기 후보가 0이 되거나 bounded deadline/stop에 도달할 때까지 30초 기본 주기로 재발행하며,
새 분석 revision은 fact fingerprint 변경으로 자동 재심사된다. Shadow 모드의 루트 러너는 별도
`us-shadow-plan` 생산자와 `us-shadow` quote/book 루프를 각각 하나만 소유한다. 두 US 스레드는 live mode와
dry-dispatch에서 시작하지 않으며 실주문 client·kill·env를 변경하지 않는다.

## 잔여 — 현행 계획

현재 열린 계약은 [plan.md](plan.md)가 단일 기준이다.

- runtime manifest, heartbeat/watchdog, 재시작 복구 및 알림 경로를 Phase 1에서 검증한다.
- 환경파일 권한·비밀 격리·데이터 품질 게이트를 fail-closed로 고정한다.
- 운영체제에 설치된 launchd 상태는 저장소 파일과 별개이므로 실제 재가동 시 대조 검증한다.

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 단일 러너 진입점 | [runner.py](../../trade/infra/runner.py) | TRADE_MODE 분기·3 daemon 스레드·supervise 래핑 |
| 발주 가능 루프 | [runtime/order_loop.py](../../trade/infra/runtime/order_loop.py) | 발주 4중 방어·활성화→체결→관리→청산 전체 |
| 주문 0 shadow 루프 | [runtime/observe_loop.py](../../trade/infra/runtime/observe_loop.py) | KisReadOnlyClient 전용·faithful-shadow 진입 위임 |
| faithful-shadow 진입 | [runtime/shadow_lifecycle.py](../../trade/infra/runtime/shadow_lifecycle.py) | counterfactual 포지션 라이프사이클(D0) |
| 모드 파티션 방화벽 | [runtime/run_mode.py](../../trade/infra/runtime/run_mode.py) | live/counterfactual 물리 분리·sentinel |
| 스캔 오케스트레이터 | [scan_runner.py](../../trade/infra/scan_runner.py) | `_SCAN_SLOTS` lazy-import 대상·수동 CLI 겸용 |
| 표면 요청 마커 | [surface_requests.py](../../trade/infra/surface_requests.py) · [surface_intake.py](../../trade/infra/surface_intake.py) | write/consume 계약·워치리스트 집행 |
| 표면 export | [surface_export.py](../../trade/infra/surface_export.py) | durable 소스→화이트리스트 스냅샷(honest/broken-blank) |
| 알림 sink | [notify.py](../../trade/infra/notify.py) | 채널중립 CRITICAL alert·durable-before-notify |
| 운영 감시 | [runtime/supervisor.py](../../trade/infra/runtime/supervisor.py) · [runtime/heartbeat.py](../../trade/infra/runtime/heartbeat.py) · [runtime/heartbeat_check.py](../../trade/infra/runtime/heartbeat_check.py) | crash-restart·liveness·외부 STALE 알림 |
| 경로 SSOT | [../../trade/shared/paths.py](../../trade/shared/paths.py) | data/ 4계층 리졸버 |
| 표면 진입점(무키) | [../../surface/discord/main.py](../../surface/discord/main.py) | SurfaceEnvGuard·요청 마커 write만 |
| 대시보드(무키) | [../../dashboard/app.py](../../dashboard/app.py) · [../../dashboard/surface_reader.py](../../dashboard/surface_reader.py) | export 직독 |
| 부트 가드 | [../../trade/shared/utils/env_loader.py](../../trade/shared/utils/env_loader.py) | `TraderEnvGuard`(:256) · `SurfaceEnvGuard`(:227) |
| 발주 게이트 | [../../trade/execute/kis_order_client.py](../../trade/execute/kis_order_client.py) | `KisOrderClient` 3게이트(:90) |

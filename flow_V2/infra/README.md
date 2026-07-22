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
| **observe_loop** | 주문 0 read-only shadow 루프 — `KisReadOnlyClient` 만 구성(order client import 자체가 없어 구조적으로 주문 불가), `observe_once` 6단계(AUTH PROBE→BALANCE→OWNERSHIP→RECONCILE→SNAPSHOT→GATE), would_trigger 후보는 `_shadow_enter_or_plan`/`_dry_run_entry` 로 shadow_lifecycle 에 위임(counterfactual 진입) | Phase 5D-2b-3 b3-② | [observe_loop.py:1](../../trade/infra/runtime/observe_loop.py)·[263](../../trade/infra/runtime/observe_loop.py)(`ObserveRuntime`)·[631](../../trade/infra/runtime/observe_loop.py)(`build_observe_runtime`)·[742](../../trade/infra/runtime/observe_loop.py)(`observe_once`)·[1681](../../trade/infra/runtime/observe_loop.py)(`run_observe_loop`) |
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

## 2. 표면 경계 (4파일) — [../../trade/infra/](../../trade/infra/)

> keyless 표면(discord)과 KIS 키 보유 러너 사이를 잇는 **유일한 통로**. 코드 import 는 절대 교차하지 않고
> 파일 경계(요청 마커 / export 스냅샷)만 공유한다(architecture.md 표면 경계 규칙).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **surface_requests** | 표면→코어 요청 마커 프리미티브 — `write_request`(payload → `<UTC초정밀>-<uuid8>.json` atomic write, 파일명 사전순=시각순) / `consume_requests`(시각순 drain, 손상·핸들러 실패 마커도 **삭제**해 poison-loop 방지 = best-effort-once). 디렉터리 경계만 공유(코어 로직 import 0) | S6-B2 | [surface_requests.py:1](../../trade/infra/surface_requests.py)·[25](../../trade/infra/surface_requests.py)(`write_request`)·[37](../../trade/infra/surface_requests.py)(`consume_requests`) |
| **surface_intake** | 요청 마커 → 코어 집행 — 러너 스레드가 주기 호출해 워치리스트 등록/제거(`WatchlistCurationStore`, source="manual")를 적용, 절대 raise 하지 않음(fail-soft). `CURATION_WRITE_LOCK` 으로 스캔스레드↔intake스레드 lost-update 레이스 직렬화(S6 검수 F1 수정) | S6-B2 | [surface_intake.py:1](../../trade/infra/surface_intake.py) |
| **surface_export** | 코어→표면 export 스냅샷 생산 — durable 소스(watchlist/scenario/position/candidate/heartbeat/kill-switch)에서 **읽기 전용** 1 JSON(`data/observe/surface_snapshot.json`)을 durable write. `honest-blank`(정상 0건) vs `broken-blank`(읽기 실패) 를 필드 규율로 구분(원칙 D). 화이트리스트 필드만 투영해 계좌번호/앱키/토큰 구조적 누출 불가(redaction 테스트 강제). 봇 OFF 에도 렌더(consumer 는 core 무접촉) | S6-A/D4(crypto_dashboard_state 패턴 승계) | [surface_export.py:1](../../trade/infra/surface_export.py)·[580](../../trade/infra/surface_export.py)(`build_surface_snapshot`)·[619](../../trade/infra/surface_export.py)(`export_surface_snapshot`) |
| **notify** | 채널중립 operator-alert 코어 — `make_alert_sink` 가 CRITICAL 로그 + durable JSONL append + optional `notify` callable fan-out(텔레그램은 표면층에서 주입, 여기선 transport 0). **durable-before-notify**(durable write 가 먼저 — 느린/실패한 notifier 가 durable 기록 비용을 못 물림). never-raise(alert 부수경로가 매매 루프를 죽이면 안 됨) | S6-B2(telegram 표면에서 분리) | [notify.py:1](../../trade/infra/notify.py)·[21](../../trade/infra/notify.py)(`make_alert_sink`) |
| **delivery_receipt** | operator-facing 메시지의 ENQUEUED/SENT/FAILED terminal 결과를 message_id와 함께 append-only JSONL로 영속 | SH-6.4 | [delivery_receipt.py](../../trade/infra/delivery_receipt.py) |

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

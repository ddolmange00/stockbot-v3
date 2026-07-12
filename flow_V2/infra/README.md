# infra 계층 — 단일 러너·런타임 루프·표면 경계 사전 (작동원리 한눈에 보기)

> **이 파일 = "infra 계층의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> infra 는 **① 단일 trade 프로세스 진입점(runner) ② 부트·모드·프로비넌스 파티션 ③ trade-tick 루프 본체
> (order/observe/shadow) ④ 운영 감시(supervisor·heartbeat·cadence) ⑤ 스캔 오케스트레이터 ⑥ 표면 경계
> (요청 마커·export·notify)** 를 담당한다 — 매매 판단(risk/entry/manage 수식)은 각 도메인 계층 소관이며
> 여기는 그 판단이 **언제·어느 프로세스에서·어떤 안전장치로** 실행되는지의 배선이다.
> 코드에 흩어진 docstring 을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../06_S4_execution/result.md ·
> ../08_S6_surfaces/result.md ·
> ../09_S7_cleanup/result.md ·
> [../../.claude/rules/architecture.md](../../.claude/rules/architecture.md)(D1 프로세스 토폴로지).

**규모(실측 2026-07-12): `trade/infra/` 하위 Python 파일 총 23개**(root 7 · runtime/ 16) ·
**17,057줄**(order_loop.py 6,684 · shadow_lifecycle.py 3,237 · observe_loop.py 2,526 이 대부분).
`__init__.py` 2개는 패키지 마커(`trade/infra/__init__.py`·`trade/infra/runtime/__init__.py` — 후자는
"eager import 0" 순환회피 docstring 보유).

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
| **runner** | `python -m trade.infra.runner` = 유일한 trade 데몬. `TRADE_MODE`(shadow\|live)로 observe/order 루프 분기, 스캔(`_ScanScheduler`)·표면 export(`_SurfaceExportScheduler`)·워치리스트 인테이크(`_WatchlistIntakeScheduler`) 3 daemon 스레드 기동, trade-tick 은 `supervise()`(crash-restart+circuit breaker) 로 감쌈. `TraderEnvGuard` 가 부트 최우선 fail-closed | S4-6c2(단일 러너로 스캐너-키 방화벽 폐지·D1) | [runner.py:1](../../trade/infra/runner.py)·[56](../../trade/infra/runner.py)(`_SCAN_SLOTS`)·[288](../../trade/infra/runner.py)(`main`) |

### 1-2. 부트·모드·프로비넌스 파티션 (5파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **run_mode** | 모드 파티션 방화벽 — live/counterfactual 이 물리적으로 분리된 subtree(`<root>/<mode>/...`)에만 쓰게 강제, 디렉터리별 `.run_mode` sentinel 로 이종모드/심링크/손상을 boot 시 FAIL-CLOSED(원칙 H 분기표 8케이스) | V2 사고 승계(공유 원장 mode-flag 만으로 오염 방지 실패) | [run_mode.py:1](../../trade/infra/runtime/run_mode.py)·[27-37](../../trade/infra/runtime/run_mode.py)(분기표) |
| **live_boot** | 라이브 런타임 부트 조립 — KisConfig(paper\|prod) 생성 + 모드 파티션 secure(어떤 write 도 이전엔 금지) + RunContext 생성. 주문 0·네트워크 0(토큰 매니저는 생성만, 인증은 안 함) | Phase 5D-2b-3 b3-① | [live_boot.py:1](../../trade/infra/runtime/live_boot.py) |
| **run_context** | 모든 영속 아티팩트에 `run_id/mode/broker/account_hash(sha256[:12], raw 미저장)/market/source` provenance 스탬프 — 기록을 자기-식별화 | V2 추적불가 사고([[feedback-traceability]]) | [run_context.py:1](../../trade/infra/runtime/run_context.py) |
| **main**(intake) | `python -m trade.infra.runtime.main` — 시나리오 큐 rehydrate → intake 로그 append → 텔레그램 notify 만 수행하는 INTAKE 슬라이스(라이브 루프 본체 아님, 그건 order/observe_loop). run_once 는 큐에 read-only, append-only 감사 로그만 씀 | S4-6c1 컷오버(입력경계 = candidate 파일 → 시나리오 큐) | [main.py:1](../../trade/infra/runtime/main.py) |
| **candidate_state** | `RuntimeCandidateState` 리듀서 — 라이브 평가(bool 플래그)를 단일 lifecycle state(RETIRED/BLOCKED/INVALIDATED/ENTRY_ELIGIBLE/ARMED/WATCHING) 로 매핑하는 순수 read-only projection. 주문 결정과 무관(잘못돼도 대시보드만 틀림) | skeleton §2/§9 S-B1 | [candidate_state.py:1](../../trade/infra/runtime/candidate_state.py)·[23](../../trade/infra/runtime/candidate_state.py)(enum) |

### 1-3. trade-tick 루프 본체 (6파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **order_loop** | 발주 가능 라이브 루프(6,684줄) — `OrderRuntime` 이 `KisOrderClient` 보유(생성자가 env=="prod"∧ENABLE_TRADING∧CONFIRM_LIVE_TRADING 3게이트를 **타입으로** 강제), `boot_rehydrate_or_halt` 로 fail-closed 재기동(미귀속 보유물=HALT), `order_tick`/`run_order_loop` 이 활성화→watcher→사이징→risk→decide→제출→체결반영(합성스톱·부분체결·PARTIAL/FULL_EXIT)을 매 틱 수행 | Phase 5D-2b-3 S4a~S6b(entry+exit+synthetic protection) | [order_loop.py:1](../../trade/infra/runtime/order_loop.py)·[399](../../trade/infra/runtime/order_loop.py)(`OrderRuntime`)·[588](../../trade/infra/runtime/order_loop.py)(`KisOrderClient(...)`)·[5329](../../trade/infra/runtime/order_loop.py)(`order_tick`)·[5634](../../trade/infra/runtime/order_loop.py)(`run_order_loop`) |
| **observe_loop** | 주문 0 read-only shadow 루프 — `KisReadOnlyClient` 만 구성(order client import 자체가 없어 구조적으로 주문 불가), `observe_once` 6단계(AUTH PROBE→BALANCE→OWNERSHIP→RECONCILE→SNAPSHOT→GATE), would_trigger 후보는 `_shadow_enter_or_plan`/`_dry_run_entry` 로 shadow_lifecycle 에 위임(counterfactual 진입) | Phase 5D-2b-3 b3-② | [observe_loop.py:1](../../trade/infra/runtime/observe_loop.py)·[263](../../trade/infra/runtime/observe_loop.py)(`ObserveRuntime`)·[631](../../trade/infra/runtime/observe_loop.py)(`build_observe_runtime`)·[742](../../trade/infra/runtime/observe_loop.py)(`observe_once`)·[1681](../../trade/infra/runtime/observe_loop.py)(`run_observe_loop`) |
| **shadow_lifecycle** | faithful-shadow counterfactual 포지션 라이프사이클(flow/10 D0) — observe_loop 이 would_trigger 한 후보를 가짜 호가창 없이 **실관측가**로 반사실 진입, `trade_events.jsonl`(counterfactual 파티션 전용) 에 ENTRY_SNAPSHOT/FILL 기록. 주문 0(order client 일절 미보유)·결정론(trade_id = run_id:symbol:seq) | flow/10/plan/03 D0-S1 | [shadow_lifecycle.py:1](../../trade/infra/runtime/shadow_lifecycle.py)·[294](../../trade/infra/runtime/shadow_lifecycle.py)(`ShadowPosition`)·[355](../../trade/infra/runtime/shadow_lifecycle.py)(`ShadowBook`) |
| **orchestrator** | Gen1 `TradingLoop`(퇴역) 의 `LoopParams` 만 잔존 — sector/spread 의 neutral stand-in(soft downsize 만 가능, PASS 조작 불가). order_loop 이 여전히 import(안정 경로 보존 목적, 로직 아님) | D6(Gen1 퇴역·Gen2 trade_events.jsonl 로 대체) | [orchestrator.py:1](../../trade/infra/runtime/orchestrator.py)·[19](../../trade/infra/runtime/orchestrator.py)(`LoopParams`) |
| **transitions** | 포지션 전이 순수 감지(진입/청산/부분청산/추가매수/상태변화) — order_loop·observe_loop 공용, 이전 `order_loop._detect_transitions` 와 byte-for-byte 동일 동작. observational only(managed/ledger/orders 무변경) | P1-3/R7-D1 | [transitions.py:1](../../trade/infra/runtime/transitions.py)·[23](../../trade/infra/runtime/transitions.py)(`detect_transitions`) |
| **trade_journal_sink** | order_loop SYNC/PROTECT phase 가 fill/manage/exit 확정 **후** 호출하는 학습루프 sink — 이미 산출된 행(FillBuildRow 등)만 READ 해 `TradeEvent` 를 `trade_events.jsonl` 로 흘림(가산 관측, 기존 주문/체결/realized/포지션 경로 1bit 무변경). fail-soft·멱등(event_id = fill 데이터에서 도출) | flow/10 ⑥(19 청산→attribution→04 랭킹 환류) | [trade_journal_sink.py:1](../../trade/infra/runtime/trade_journal_sink.py) |

### 1-4. 운영 감시 — supervisor·heartbeat·cadence (4파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **supervisor** | crash-restart supervisor(loop-agnostic, in-process) — 클린 반환=재시작 안 함, `Exception`=exponential backoff 재시작, `max_restarts`/`window_sec` 초과 시 circuit breaker 가 멈추고 CRITICAL alert, `KeyboardInterrupt`/`SystemExit` 은 그대로 전파(삼킴 금지) | Phase 5D-2b-3 S0c | [supervisor.py:1](../../trade/infra/runtime/supervisor.py)·[63](../../trade/infra/runtime/supervisor.py)(`supervise`) |
| **heartbeat** | 루프별(order/observe) liveness heartbeat — 매 틱 `<DATA_STATE_DIR>/heartbeat_<loop>.json` stamp(status='running'), 클린 종료 시 'stopped'. 공유 state root(모드 무관 단일 체커) atomic+fail-soft | P1-2 운영 생존성 | [heartbeat.py:1](../../trade/infra/runtime/heartbeat.py)·[33](../../trade/infra/runtime/heartbeat.py)(`HEARTBEAT_LOOPS`) |
| **heartbeat_check** | 외부 라이브니스 체커(launchd 스케줄) — 'running' 인데 STALE(틱 미갱신) 인 루프를 텔레그램 알림. 클린 stopped/미부팅 heartbeat 는 무알림(24/7 스케줄 오탐 방지). episode-dedup(frozen `at_utc` 키) | P1-2 | [heartbeat_check.py:1](../../trade/infra/runtime/heartbeat_check.py) |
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
S7 result.md 검증 `grep "shared/"` → 0).

---

## 잔여 — 귀속 (공지-only 금지, S7 result.md 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **장중 실관측(shadow 재가동 검증)** — 주말 작성이라 라이브 스레드 3종(scan/surface-export/watchlist-intake) 실동작 미관측 | 평일 `restart_bot start` → `_SCAN_SLOTS`·export·heartbeat 실관측(점화 게이트 4항과 병행) | 평일 재가동 절차 |
| 2 | **KIS_QUOTE_* 실키 미설정** — 스캔 KIS 보조신호(fundamentals/credit/status/intraday) 는 실 `trade.env` 에 4키 설정 후 활성(미설정=soft omit·intraday fail-loud) | env example 안내 등재 완료 — owner 1회 설정 | 재가동 절차 |
| 3 | **validate_state 경로 현행화** — PATH_IMPACT 구경로(engine/·v3_trader/·shared/) → trade/·data/ 교체 + evidence whitelist `shared/verdict_reports`→`data/learning/verdict_reports` | owner 승인 게이트(2026-07-12 승인 완료·MANIFEST 재생성은 owner 직접 실행 경계) | 승인 대기→구현중(STATUS 참조) |
| 4 | **설치 launchd 정리** — `~/Library` 의 dormant 구 scan plist 3종(코드는 폐기했으나 시스템 설정은 세션 무접촉) | owner 재가동 시 repo `scripts/launchd` 기준 재설치(scan 3종은 설치 불요 — 러너 in-process 흡수) | owner 재가동 |
| 5 | **cross-process 큐레이션 레이스(구조 마감 완료·잔존 절차 리스크만)** — 러너 가동 중 별도 프로세스로 수동 `scan_runner` CLI 실행은 여전히 운영 절차상 비권장 조합(heartbeat 신선 감지가 기본 차단하나 `--force` 우회 시 재노출) | 운영 절차: `--force` 는 러너 정지 확인 후에만 사용 | 운영 절차(문서화 완료) |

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

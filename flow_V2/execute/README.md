# execute 계층 — 발주 유일 지점·주문 상태·reconcile·shadow 체결 사전 (작동원리 한눈에 보기)

> **이 파일 = "execute 층의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> execute 는 **① 발주 유일 지점(KIS 실제출) ② 주문 생애주기(OSM) ③ 브로커 정합(reconcile) ④ 나체(naked) 재고
> 감시 ⑤ shadow 체결 시뮬레이션 ⑥ 주문 부가 메타(sidecar)·소유권 분류**를 담당한다 — 이 값들을 **소비·오케스트레이션**
> 하는 실제 라이브 루프(무엇을 언제 부르나·shadow/live 프로세스 분기)는 `trade/infra/runtime/{order_loop,observe_loop}.py`
> (infra 층) 소관이며, 여기서는 execute 층 부품 **각각의 순수 원리**만 다룬다.
> 코드에 흩어진 docstring·라이브 probe·검수 근거를 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../06_S4_execution/research.md · ../06_S4_execution/result.md.

**규모(실측 2026-07-12): `trade/execute/` 하위 Python 파일 총 13개**(발주 클라이언트/타입seam 2 · 주문
상태머신 1 · 브로커뷰/정합 4 · 부가 안전장치(entry_gate·소유권·protective) 3 · shadow 체결 1 · sidecar 1 ·
`__init__.py` 1 마커). 총 2,931줄(마커 제외).

## 0. 발주 경로 다이어그램 (EntryDecision → 제출 → 정합)

```
                         ┌────────────── trade/execute (이 문서) ──────────────┐
EntryDecision            │                                                     │
(entry/watch 산출)  ──▶  OrderStateMachine.register(CREATED) ──▶ submit(PENDING_SUBMIT)
                         │        │                                            │
                         │        ▼                                            │
                         │  OrderSidecarRegistry.register_intent               │
                         │  (ODNO 이전 부가메타: qty_at_submit·EntryDecision·   │
                         │   position_key — durable-before-broker-call)        │
                         │        │                                            │
                         │        ▼                                            │
                         │  BrokerOrderClient(Protocol) 시딩 지점               │
                         │   ── LIVE(TRADE_MODE=live·env=="prod") ──▶ KisOrderClient
                         │        │  3중 게이트: env=="prod" ∧ ENABLE_TRADING   │
                         │        │  ∧ CONFIRM_LIVE_TRADING(각자 OWN 에러)      │
                         │        │  construction 시 + 매 호출 시 재확인        │
                         │        │  → KIS order-cash API 제출(발주 유일 지점)  │
                         │        │                                            │
                         │   ── SHADOW(TRADE_MODE=shadow) ──▶ order_client 자체 │
                         │        미구성(env!="prod" 이면 KisOrderClient 생성   │
                         │        구조적 불가) — observe_loop.main 이 대신 구동, │
                         │        PaperBroker.market_fill_price 로 반사실 체결   │
                         │        가격만 산출(trade/infra/runtime/shadow_       │
                         │        lifecycle.py 소비 — §2-4 참조)                │
                         │        │                                            │
                         │        ▼ (ack 또는 KisApiError/KisAuthError)         │
                         │  OSM acknowledge + sidecar.attach_ack(ODNO/org_no)   │
                         │  또는 실패 시 OSM.mark_unknown(BLOCKING — 절대       │
                         │  "still flat" 가정 금지)                            │
                         │        │                                            │
                         │        ▼                                            │
                         │  Reconciler.reconcile_all(broker_views)             │
                         │   broker_views = build_paper_broker_views(잔고 기반  │
                         │   position-level 추론 — shadow·live 공통 오늘 유일   │
                         │   경로. per-order live 뷰[kis_order_view.py]는       │
                         │   설계는 있으나 프로덕션 미소비 — §2-3)              │
                         │   classify() → IN_SYNC | CAUGHT_UP(OSM 갱신) |      │
                         │   DIVERGED(symbols_blocked 편입 → 신규진입 동결)     │
                         │        │                                            │
                         │        ▼                                            │
                         │  entry_gate.evaluate_gate(ENTRY) — kill_switch ∨    │
                         │  blocked_union ∨ external → 차단. EXIT는 무조건 허용 │
                         └─────────────────────────────────────────────────────┘
```

- **경계**: *발주 자체·상태머신·정합·게이트 순수함수*는 execute. *언제 이 함수들을 호출하나(틱 오케스트레이션·
  shadow/live 프로세스 분기·`_detect_naked` 나체 재고 판정·kill_switch 소스)*는 infra(`trade/infra/runtime/order_loop.py`·
  `observe_loop.py`) 소관 — execute 는 그 함수들이 소비하는 **순수 부품**만 제공한다.
- **발주 유일 지점 = `KisOrderClient`**([kis_order_client.py:72](../../trade/execute/kis_order_client.py)) 하나뿐
  — 코드베이스 전체에서 KIS 에 상태변경 요청(주문 제출/취소/정정)을 보내는 유일한 클래스(자기 docstring
  명시 [kis_order_client.py:3](../../trade/execute/kis_order_client.py)).
- candidate 파일과 무관: execute 층은 시나리오 큐/EntryDecision 을 **입력으로만** 받는다(생성하지 않음).

---

## 1. 발주 클라이언트·타입 seam (2파일) — [kis_order_client.py](../../trade/execute/kis_order_client.py) · [broker_order_client.py](../../trade/execute/broker_order_client.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **kis_order_client** | KIS 주문 제출/취소/정정 — 발주 유일 지점. `_assert_can_trade`가 env=="prod"·ENABLE_TRADING·CONFIRM_LIVE_TRADING 3중을 **각자 OWN 에러**로 검사, construction 시(fail-fast) + `_submit`/`cancel`/`replace` 매 호출 시(defense-in-depth) 재확인. LIMIT가는 송신 직전 `round_to_kr_tick`으로 호가단위 정렬(매수 내림·매도 올림). ODNO/org_no 부재는 KisApiError로 fail-closed(추적불가 주문 방지) | S4 E2(two-trading-modes — paper 모의제출 경로 폐기) | [kis_order_client.py:109](../../trade/execute/kis_order_client.py) (`_assert_can_trade`) · [kis_order_client.py:141](../../trade/execute/kis_order_client.py) (`_submit`) |
| **broker_order_client** | `BrokerOrderClient` Protocol — 발주 4메서드(submit_buy/submit_sell/cancel/replace)를 구체 `KisOrderClient`에서 구조적으로 분리한 타입 seam(런타임 동작 0 추가, `OrderRuntime.order_client` 애노테이션만 이동). 미래 LS/Toss 어댑터가 지켜야 할 **6항 안전계약**(예외 2종만·submit 실패=미확정으로 취급·게이트 무조건·tick정렬은 구현체 소관·재시도 자체금지·주문ID fail-closed)을 docstring에 명문화 | R5 typing slice(byte-identical) | [broker_order_client.py:57](../../trade/execute/broker_order_client.py) |

---

## 2. 주문 상태머신 (1파일) — [order_state_machine.py](../../trade/execute/order_state_machine.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **order_state_machine** | `OrderStateMachine` — 단일 주문의 권위 생애주기(CREATED→PENDING_SUBMIT→ACKNOWLEDGED/PARTIALLY_FILLED→FILLED 등 13-state). 상태별 합법 이벤트를 테이블(`_BASE_ALLOWED`)로 선분류(원칙 H) — 불법 (state,event)는 rejected `TransitionResult`(크래시 아님), 배선버그(중복 order_id·overfill·resolve 불법타깃)만 `OrderStateError` raise. per-symbol lock 직렬화(다른 심볼은 병렬). `UNKNOWN`/`FAILED_SAFE_MODE` = 신규 진입 차단(`BLOCKING_STATES`) | V2 post-mortem(반응형 폴링·불변식 부재 대비 proactive fail-closed) | [order_state_machine.py:228](../../trade/execute/order_state_machine.py) (class) · [order_state_machine.py:367](../../trade/execute/order_state_machine.py) (`_apply` 단일 검증 전이) |

---

## 3. 브로커뷰·정합(reconcile) (4파일) — [broker_order_view.py](../../trade/execute/broker_order_view.py) 외

> "브로커가 진실, 로컬 OSM은 캐시" 계약. `classify()`가 pure 하게 IN_SYNC/CAUGHT_UP/DIVERGED + **원인**을 판정한다
> (V2는 원인 기록이 없어 나체/유령 포지션 triage 불가 — 이 결함 해소가 설계 동기).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **broker_order_view** | `BrokerOrderView`/`BrokerOrderStatus` — 정규화된 브로커측 주문 상태 seam(LIVE/PARTIALLY_FILLED/FILLED/CANCELLED/REJECTED/EXPIRED/UNKNOWN). `avg_fill_price=None` 허용(가격 조작 금지 — reconciler가 PRICE_UNAVAILABLE로 처리) | 5D 정규화 계약 | [broker_order_view.py:46](../../trade/execute/broker_order_view.py) |
| **kis_order_view** | KIS raw daily-ccld dict → (order_qty,filled_qty,flags) 기반 `derive_broker_status`/`build_broker_view` 순수 파생(완전체결이 어떤 flag보다 우선·거부>취소>만료 순). **prod 전용 per-order 뷰 설계**(5D-2b) | 원칙 A(추정 0 — 이 모듈 raw 필드 추출은 5D-2b 별도 확정 예정 명시) | [kis_order_view.py:29](../../trade/execute/kis_order_view.py) (`derive_broker_status`) |
| **kis_paper_broker_view** | KIS 모의투자는 주문별 상태를 안 주므로(라이브 probe: daily-ccld output1 빈 행) **잔고(POSITION-LEVEL) 진실**에서 주문별 뷰를 역추론 — BUY=`holding−external`, SELL=`qty_at_submit−현재잔고`(가격은 반드시 caller 소싱, 잔고 행에서 절대 유추 금지 — CRITICAL#2). over-attribution/가격불가는 클램프 없이 RAW 통과시켜 `classify()`가 QTY_OVER_ORDER/PRICE_UNAVAILABLE로 적발 | 2026-05-29 paper probe(daily-ccld output1 empty·정정취소가능주문조회 미제공) | [kis_paper_broker_view.py:191](../../trade/execute/kis_paper_broker_view.py) (`build_paper_broker_views`) |
| **order_reconciler** | `classify(local,broker)` — 로컬 OSM 레코드 × 브로커뷰 pair 를 판정(orphan/missing/양쪽존재 각 분기). 종결(terminal) 로컬은 OSM이 봉인되어 MARK_UNKNOWN 불가 → reconciler 자체 `_blocked` 집합이 대신 심볼을 동결(`symbols_blocked()` = OSM UNKNOWN∪FAILED_SAFE **합집합** reconciler 자체 divergence) | V2 post-mortem(원인 미기록 → triage 불가) | [order_reconciler.py:175](../../trade/execute/order_reconciler.py) (`classify`) · [order_reconciler.py:380](../../trade/execute/order_reconciler.py) (class `Reconciler`) |

**실측 배선(grep, `trade/infra/runtime/` 대상)**: `OrderStateMachine()`·`Reconciler()` 구성 = `observe_loop.py:682-683`(런타임 공유 빌더 — order_loop 도 `rt.observe.reconciler` 로 동일 인스턴스 재사용). reconcile 호출부(`order_loop.py:3877`)는 **shadow/live 무관하게 `build_paper_broker_views`(잔고추론)만 사용** — `kis_order_view.py`의 `derive_broker_status`/`build_broker_view`는 grep 결과 자기 모듈·테스트 외 프로덕션 소비처 미발견(inspected scope; prod per-order 뷰 배선은 5D-2b 이후 항목으로 보임 — §5 잔여).

---

## 4. 부가 안전장치 (3파일) — [entry_gate.py](../../trade/execute/entry_gate.py) 외

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **entry_gate** | `evaluate_gate` — ENTRY(진입)∧EXIT(청산) 비대칭 순수 게이트. **EXIT는 무조건 허용**(kill switch 가 청산까지 막으면 kill switch 자체보다 더 위험 — 손 못 떼는 포지션 고착), ENTRY만 kill_switch_active∨blocked_symbols∨external_symbols 로 차단 | Phase 5D-2b-4 설계 원칙 | [entry_gate.py:52](../../trade/execute/entry_gate.py) |
| **position_ownership** | `classify_holdings` — 브로커 보유종목을 bot_owned/external 로 순수 분류. bot-owned 집합에 없으면 무조건 external(귀속 불가는 안전방향 = 외부 취급, 자동청산 금지) — 빙그레 사고 케이스 방어 | PHASES 안전불변식 | [position_ownership.py:60](../../trade/execute/position_ownership.py) |
| **protective_order_manager** | `classify_protection`/`ProtectiveOrderManager` — "보유 롱은 항상 브로커측 살아있는 보호 SELL(스탑)로 커버되어야 한다"를 판정하는 순수 워치독(RESTING/PENDING 상태 분류→PROTECTED/PARTIALLY_PROTECTED/UNPROTECTED). 명시적으로 **등록된 protective_order_id만** 카운트(제네릭 SELL을 스탑으로 추정 금지 — 원칙 A) | V2 post-mortem(정합≠보호 — reconciler가 못 잡는 "재고는 in-sync인데 스탑이 없는" 갭) | [protective_order_manager.py:171](../../trade/execute/protective_order_manager.py) (`classify_protection`) · [protective_order_manager.py:266](../../trade/execute/protective_order_manager.py) (class) |

**실측 배선(grep)**: `classify_holdings`는 양 루프(`order_loop.py:3814`·`observe_loop.py:790`)에서 실사용. **`ProtectiveOrderManager`/`classify_protection`은 자기 모듈·`tests/unit/test_protective_order_manager.py` 외 import 0건**(inspected scope) — 라이브 루프의 실제 나체(naked) 재고 감시는 이 클래스가 아니라 `order_loop.py`의 내장 `_detect_naked`("synthetic stop" 모델: 브로커측 리모트 스탑 주문을 두지 않고, 루프가 매 틱 재평가하는 관리 Position 자체가 스탑 역할)로 수행된다(`order_loop.py:2396` 근처). `protective_blocked` 매개변수는 기본값 `tuple`(빈 콜러블)로 통과되며 이 클래스의 output을 주입하는 실배선은 미발견 — §5 잔여 등재.

---

## 5. shadow 체결 시뮬레이션 (1파일) — [paper_broker.py](../../trade/execute/paper_broker.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **paper_broker** | `PaperBroker` — MARKET 체결가 합성의 **단일 소스**(`market_fill_price`: 기준가+역방향 슬리피지[스프레드/사이즈 인지 가능]±KR 호가단위 정렬). KR 현금시장 비용모델(수수료 양측·증권거래세 매도측·`DEFAULT_KR_COST` 단일 소스로 forward-verdict net-of-cost 경로와 동일 파라미터 공유) | KR cash-market cost model(v3_discord 경로와 drift 방지 명시) | [paper_broker.py:149](../../trade/execute/paper_broker.py) (class) · [paper_broker.py:163](../../trade/execute/paper_broker.py) (`market_fill_price`) |

**실측 배선(grep)**: `PaperBroker(` 인스턴스화는 `trade/infra/runtime/shadow_lifecycle.py:424` **1곳뿐**(반사실 진입/관리 라이프사이클) — `market_fill_price`만 호출(`shadow_lifecycle.py:1063,2582,3016`), `fill_entry`/`fill_exit`(주문객체 기반 완전 체결 시뮬레이션 메서드)는 `tests/unit/test_paper_broker.py`·`test_loop_helpers.py` 외 프로덕션 호출처 미발견(inspected scope — 구 "paper 루프"용으로 설계된 완전체결 API가 현 shadow 아키텍처[observe_loop+shadow_lifecycle, 반사실 관측만·주문 0]에서는 `market_fill_price` 프리미티브만 재사용되는 것으로 보임).

---

## 6. 주문 부가 메타 — sidecar (1파일) — [order_sidecar.py](../../trade/execute/order_sidecar.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **order_sidecar** | `OrderSidecarRegistry` — OSM이 담지 않는 주문별 out-of-band 사실 3종을 하나로 묶은 레지스트리: ①로컬 order_id↔KIS ODNO/org_no 역맵(cancel/replace용) ②SELL 청산의 `qty_at_submit`(잔고 감소분 귀속 baseline — `build_paper_exit_view` 입력) ③BUY 진입의 `EntryDecision`(체결 시 지연 Position 생성용). `position_key`(symbol,strategy_id)로 공존 setup 정밀 귀속. **S2 스코프 = in-memory 전용**(durable 영속은 S7 이후 boot-reconcile 소비처 생길 때 — 소비처 없는 durable store 는 원칙 D dangling infra) | 설계리뷰(project-b3-3-design-blockers — sidecar 통합 결정) | [order_sidecar.py:148](../../trade/execute/order_sidecar.py) (class `OrderSidecarRegistry`) |

**실측 배선(grep)**: `OrderSidecarRegistry()` = `order_loop.py:595`(`rt.sidecar`) 1회 구성, `register_intent`(진입/청산 등록)·`exit_context`(reconcile 청산가 소싱)·`attach_ack`(ODNO 부착) 전부 `order_loop.py` 실호출 확인.

---

## 부록 — 코드 SSOT 지도

| 부품 | 파일 | 역할 |
|---|---|---|
| 발주 유일 지점 | [kis_order_client.py](../../trade/execute/kis_order_client.py) | KIS 주문 제출/취소/정정 — 3중 게이트 |
| 발주 타입 seam | [broker_order_client.py](../../trade/execute/broker_order_client.py) | Protocol(안전계약 6항 명문화) |
| 주문 생애주기 | [order_state_machine.py](../../trade/execute/order_state_machine.py) | OSM 13-state·per-symbol lock |
| 브로커뷰 정규화 | [broker_order_view.py](../../trade/execute/broker_order_view.py) · [kis_order_view.py](../../trade/execute/kis_order_view.py) · [kis_paper_broker_view.py](../../trade/execute/kis_paper_broker_view.py) | 정규화 상태·live/paper 뷰 파생 |
| 정합 | [order_reconciler.py](../../trade/execute/order_reconciler.py) | classify·Reconciler(symbols_blocked) |
| 진입 게이트 | [entry_gate.py](../../trade/execute/entry_gate.py) | ENTRY 차단·EXIT 무조건 허용 |
| 소유권 분류 | [position_ownership.py](../../trade/execute/position_ownership.py) | bot_owned/external 격리 |
| 보호주문 워치독(미배선) | [protective_order_manager.py](../../trade/execute/protective_order_manager.py) | classify_protection(§4 잔여 참조) |
| shadow 체결 | [paper_broker.py](../../trade/execute/paper_broker.py) | market_fill_price 단일 소스 |
| 주문 사이드카 | [order_sidecar.py](../../trade/execute/order_sidecar.py) | ODNO맵·qty_at_submit·EntryDecision |
| **소비(infra)** | [../../trade/infra/runtime/order_loop.py](../../trade/infra/runtime/order_loop.py) · [../../trade/infra/runtime/observe_loop.py](../../trade/infra/runtime/observe_loop.py) · [../../trade/infra/runner.py](../../trade/infra/runner.py) | TRADE_MODE 분기(live→order_loop·shadow→observe_loop)·틱 오케스트레이션(execute 밖·infra README 소관) |

---

## 잔여 — 후속 확인 필요(inspected scope 한정 — 결함 판정 아님)

| # | 잔여 | 근거(grep) | 귀속 |
|---|---|---|---|
| 1 | `protective_order_manager.py`(`ProtectiveOrderManager`/`classify_protection`) 프로덕션 import 0건 — 실 나체감시는 `order_loop._detect_naked`(synthetic-stop 모델)가 별도 수행 | `grep -rn "ProtectiveOrderManager\|classify_protection" trade/` → 자기 모듈+테스트만 | S5/차기 실코드 정합 확인(두 모델이 의도적 대체인지, 미완 배선인지 owner 판단 필요) |
| 2 | `kis_order_view.py`(`derive_broker_status`/`build_broker_view`) 프로덕션 import 0건 — reconcile 은 shadow·live 공통으로 `kis_paper_broker_view.build_paper_broker_views`(잔고추론)만 사용 | `grep -rn "derive_broker_status\|build_broker_view" trade/` → 자기 모듈만 | 5D-2b 후속(prod per-order daily-ccld 뷰 실배선) — 점화 게이트 항목과 연계 가능성 |
| 3 | `paper_broker.py`의 `fill_entry`/`fill_exit`(완전 체결 시뮬레이션 API) 프로덕션 호출처 미발견 — 실사용은 `market_fill_price` 프리미티브뿐(`shadow_lifecycle.py`) | `grep -rn "\.fill_entry(\|\.fill_exit(" trade/` → 테스트만 | 구 "paper 루프" 잔재 여부 확인(two-trading-modes 재설계 이후 API 축소 대상인지) |
| 4 | KR 호가단위(tick) 표 — 문서 검증분(2023-01-25 개편 기준), 라이브 점화 전 KIS probe 미확정 | `kis_order_client.py:87` 주석 | 점화 게이트(owner 입회) |
| 5 | order-cash/order-rvsecncl 요청·응답 필드명 — KIS 문서+V2 매핑 기반, 실주문 미체결(라이브 컨펌 전) | `kis_order_client.py:24-28` VERIFICATION STATUS | 점화 게이트(5D-2b 실제 1주문 확인) |

> 상위 트랙 잔여(점화 게이트 4항·shadow_lifecycle↔order_tick 관리 이원화 등)는 ../06_S4_execution/result.md §잔여 SSOT — 본 표는 execute 층 파일 단위로 이번 조사에서 추가 확인한 항목만 등재.

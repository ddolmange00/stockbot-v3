# flow/08 entry_execution — stage plan (구현현황·계약·잔여)

> 관통 계약·불변식·로드맵 = `flow/system_flow_map.md`(SSOT). 이 문서 = **stage 08 세부만**(중복 서술 금지).
> 검수 표기 = self-reviewed, no cross-model. 표기 = ✅ 가동 / 🔶 부분 / ◻ 목표형.
> 구 plan/ 4파일(00_order_tick_decomposition·entry_matrix_policy·entry·execution) 흡수·정정본.

## 1. 역할·계약

07 risk_allocation의 RiskResult+SizingResult를 받아 **트리거 판정 → per-order 하드블록 → 단일 발주 경로**로
주문을 제출한다(L3 실행). 입력 = activation trigger(06)·RiskResult(07). 출력 = 주문 제출(KIS/paper) + OrderAck.
불변식(§5): 전략은 주문을 모른다 · 실행은 전략을 모른다 · protect ⊥ entry 순서.

## 2. 현구현 매핑 (실측 file:line 2026-07-05)

**entry 결정·사이징 (`engine/entry/`)** — 구 `v3_trader/entry` migration 완료(byte-identical R100):
- `entry_decider.py` — EntryDecider·DeciderParams·TriggerIntent(ENTER_NOW/ENTER_SMALL/ENTER_LIMIT_PULLBACK/
  WATCH_TRIGGER/QUEUE_PULLBACK/REJECT/BLOCK). `conviction.py` graded 사이징(S00). `tranche_plan.py`(435줄)
  build_tranche_plan 사다리(anti-martingale·2차≤1차·총1R 기계강제). `limit_reaper.py` resting-limit 회수.
- `assembly/`(position_factory·signals_assembler).

**execution 11 order-path (`engine/entry/execution/`)** — 구 `v3_trader/execution` 11모듈 migration 완료:
- paper_broker·order_state_machine(OSM)·broker_order_view·order_reconciler·order_sidecar·
  protective_order_manager·entry_gate·position_ownership·kis_order_view·kis_paper_broker_view·**kis_order_client**.
- 8 KIS read-only stack(kis_auth/client/config/transport/feed/daily_records/minute_feed/order_records)은
  `v3_trader/execution` 잔류(engine/shared/kis 승격 = discord 라이브피드 배선과 묶어 deferred).

**order_tick 4-phase (`engine/orchestration/runtime/order_loop.py`)** — god-function(733줄) 분해 ✅ 완료:
- `_tick_sync`(:2356) SYNC — auth·balance·ownership·snapshots·reconcile·apply-exit·naked·prune.
- `_tick_protect`(:2613) PROTECT — 합성스톱·protective SELL·deferred/unknown escalation.
- `_tick_assess`(:2822) ASSESS — MTM·daily-loss gate·cumulative DD·kill vs resting BUY·휴장일 인지.
- `_tick_entry`(:3009) ENTRY — continuous-session gate·per-candidate 발주·OrderTickReport 조립.
- `order_tick`(:3188) = 4-phase composition. **순서 불변 SYNC→PROTECT→ASSESS→ENTRY**(CX-2 골든순서).

## 3. 구현 현황 (압축)

- ✅ order_tick 4-phase 추출 완료(byte-identity 기계증명·라인 verbatim) — 구 계획의 최우선 이슈 해소.
- ✅ entry·execution 패키지 engine/ 이관 완료(16+ 소비처 재배선·순환 0·로직 byte-identical).
- ✅ per-order 하드블록 15종·고정-R 사이징·resting-limit(PULLBACK)·OSM·reconciler fail-closed.
- 🔶 사다리(tranche): `build_tranche_plan` shadow만 배선 · live ◻(order_loop 발주는 단일 leg).

## 4. 잔여·owner 대기

- ◻ **브로커 어댑터 (§4-A2·F4)**: submit측 `KisOrderClient` 하드타입(order_loop.py:301,439)·OrderAck.org_no=KRX
  고유. `BrokerOrderClient` Protocol 추출 + 식별자 일반화(reconcile측 BrokerOrderView 패턴 미러). 토스/미장 선결.
- ◻ **kis_order_client co-locate (§4-A2)**: 현 위치 `engine/entry/execution/kis_order_client.py`가 engine/shared/kis
  밖 — 주문 리터럴이 정확히 1모듈이라 이동 저비용. v3_trader shim 상향 import 4건(S3) 동반 청산.
- ◻ **확신도×과열도 진입 매트릭스 (AB-0009)**: thesis_strength·gap 밴드·do_not_chase_above(DEAD·소비처 0)를
  watcher chase_cap_pct(고정 3.0)·entry_decider 분기에 실배선. order-path·attended·prior-first(임계값 이론 prior→
  SHADOW 조정, 0.49 AUC 함정). DAY/SWING style 소비처 0(진입/보유기간/청산 미차별) 동반.
- 🔶→◻ 사다리 live 배선(shadow 성과 후·§10 게이트).

## 5. 감사 findings (2026-07-05 — §11 등록부 귀속)

- 🔶 사다리는 shadow만(live ◻).
- **§5b-L** `entry_decider.py:185` else→IMMEDIATE — trigger 계약 위반(None/bogus) 시 fail-OPEN. 현 Watcher enum
  반환이라 **production 미도달**(unreachable)·byte-identity 우선으로 기각·order-path fail-open이라 방어심층 권고(fail-closed).
- **§5b-M** paper_broker 입력검증 3종 부재(음수 limit/fill·float qty·과대 slippage) — pre-existing·shadow·owner 하드닝.
- **§5b-N** protective_order_manager `check_all` incremental vs snapshot 계약 모호 — **미배선**(order_loop은 별도
  `_stale_protection` 사용)·POM 배선 시 정의.
- ENTER_SMALL = 프로덕션 dead · decider REJECT/WATCH는 would_trigger 사전필터와 이중이라 live 도달불가.
- live 체결이 PaperFill DTO에 결합(`_synthesize_fill`) — F3 이중엔진 정합 시 함께.
- KIS 주문 어댑터 위치 비정합(§4-A2 co-locate 귀속·위 4절).

## 6. 불변식 (위반 시 설계 무효)

- **protect ⊥ entry 순서**: 합성스톱 무장(PROTECT)이 진입 평가(ENTRY)보다 먼저 — order_tick 4-phase 핀.
- **byte-identity**: order_tick 분해·패키지 이관은 주문 제출 횟수·조건·시퀀스 1bit 무변경. RiskEngine/kill/
  stale-protection 무접촉.
- **exit ⊥ kill/session**: 보유 청산은 kill/session 게이트에 안 막힘(entry만 게이트). CX-2 골든순서.
- managed/ledger 동일 객체 참조(phase 간 복사 금지 = 동작변경).
- 하드블록은 안전 + 진짜 쓰레기만 — 전략 신호는 soft-gate(하드차단 금지).

## 7. research

08은 별도 자료조사 원본(research/) 없음 — 진입 방법론(zone_scenario·anti-martingale·확신도×과열도) 근거는
`flow/13_strategies/research.md`(전략 geometry)와 system_flow_map §6(관통 최종형태)에 승계.

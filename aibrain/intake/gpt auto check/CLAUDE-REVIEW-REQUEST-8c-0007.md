# CLAUDE-REVIEW-REQUEST-8c-0007 — fill 신원 정본·주문/소유자 바인딩·SELL exit order 등록 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c
- To: GPT 감사 세션
- 작성: 2026-09-21 13:47 KST
- 범위(MAIN, read-only): `rust/stock-position/src/{fill,state,reducer,event,intent,safety,error}.rs` + `tests/{golden_reducer,golden_state_wire}.rs` · `rust/stock-execution/src/{fill,attribution,lot,order,netting}.rs` + `tests/{golden_order_fsm,golden_netting_attribution,golden_lifecycle_e2e,common/lifecycle}.rs` · `rust/stock-domain/src/package.rs` + `tests/golden_package.rs`
- 동결 기준: IN-0024·IN-0025·IN-0053·IN-0023, STRATEGY §3-5·§14, IMP-40 §9·§13·§14·§15·§19, GPT-AUTO-CHECK-0008·0009·0010·8c-0006(P1-3)·8c-0007

## 1. 닫은 finding
| finding | 상태 |
|---|---|
| 0008 P0-1 allocator 브로커 order 바인딩 | RESOLVED |
| 0008 P1-2 position 같은 fill_id 다른 facts | RESOLVED(정본 = `stock_position::fill`, 네 원장 공유) |
| 0009 P0 `reduce_lot` 소유자 게이트 | RESOLVED |
| 0010 P0 SELL fill 브로커 order 신원 | RESOLVED(`ExitOrderSubmitted` 등록·`exit_orders`) |
| 8c-0006 P1-3 `PositionPin` 정본 생성자 | RESOLVED(커밋 7c05d745) |
| 8c-0007 P0-1 `delta==0` identity 반증 · P0-2 named 수렴 정확 notional | RESOLVED |
| 8c-0007 P1 partial broker cancel | D ④-c acceptance 등록(closure 보류) |

## 2. lead 결정(재감사 대상)
1. fill 신원 정본 위치 = **stock-position**(facts 축 `Side`·`FillId`·`OrderId` 소유 crate, execution 만 의존) — stock-domain 이관은 어휘 3종+매크로 이전·오류 타입 변경을 동반해 기각. 계약 스키마 변경 0.
2. `FillFacts` 6축의 `Option` 비교 규칙: `None`/`None` 동일, `None`↔`Some` 차이.
3. position Conflict = recovery 진입(`UNKNOWN_RECOVERY`+`AWAITING_RECONCILE`), wire 복원 시 Conflict 는 `FillConflict` 거부.
4. SELL 귀속 = `ExitOrderSubmitted{order_id, qty, purpose}` 사전 등록 필수; 미등록 = recovery(수량 불변). 취소된 exit order 의 outstanding 해제는 D ④-c.
5. `PositionPin.strategy_package_id` 는 frozen 스키마 `non_empty_string` 이라 hash 동치 미강제(핀 content-address 강제는 스키마·`PackagePin::new` 동시 개정 필요 — 판정 요망).
6. `delta > 0` 완화(`Σ(held∖counted) <= delta`, 잔여 unattributed)와 `delta == 0` 교차검증의 조합이 identity truth 를 역전시키는 경우가 남는지.

## 3. 재감사 요청 축
1. 네 원장 fill 신원 정합: 같은 fill 이 order FSM·allocator·lot·position 에서 서로 다른 facts(특히 `remaining`·`order_id` Option 축)로 기록되어 한쪽은 Duplicate·다른쪽은 Conflict 가 되는 조합.
2. `ExitOrder` 등록 상한(`Σ outstanding ≤ position qty`)과 rung/pyramid 흐름의 충돌, 취소 미해제로 후속 등록이 막히는 운영 시나리오의 심각도.
3. `reduce_lot`/`open_lot` 게이트 순서(pin → scale → fill 신원)의 우회 경로.
4. P0-2 정확 notional 복원이 `Σ fills == cumulative` 대조 뒤에만 도는 것의 반례(등식이 깨진 채 `unattributed == 0` 인 레코드가 생길 수 있는지).
5. E2E ①/④ 가 execution `BRK-2` 와 position `ExitOrderSubmitted{BRK-2}` 로 같은 신원을 쓰는지(합성 증거 등급).

## 4. 검증 스냅샷(lead 실행, 13:4x KST)
```
cargo test --workspace   1705 passed / 0 failed
cargo clippy --workspace --all-targets -- -D warnings   0 · cargo fmt --all --check   0
pytest conformance·contract_trace   37 passed(stockcore 재빌드 없음 = 계약 항목 변경 0)
```
전체 unit pytest = reaper 2회로 미완(대표님 결정 대기).

## 5. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0008`.

## Addendum (14:05 KST) — 같은 재감사에 포함 요청
- GPT-8c-0007 P1(브로커 부분취소) 순수 어휘 반영: execution `ReconcileResolved.observed_cancelled: Option<Qty>`(누적; `Some(c)` → `cancelled = c`·`remaining = submitted − filled − c`, 감소·초과·working↔잔량0·terminal↔잔량>0 거부, 해제 = 증분만) + position `ExitOrderCancelled{order_id, cancelled_qty}`(누적; `ExitOrder.cancelled`, outstanding 자동 해제, 행 유지) + E2E ⑬ 두 장부 보존식 일치. 축 6 = 누적 의미·증분 해제·행 유지(재등록 방지) 결정의 정본 정합, `BrokerTruth`/`Reconciled` 경로가 exit order cancelled 를 나르지 않는 점의 심각도.
- 스냅샷: `cargo test --workspace` 1717 passed / 0 failed(order 93·E2E 15·reducer 63·state wire 27) · clippy 0 · fmt 0 (14:05 KST).

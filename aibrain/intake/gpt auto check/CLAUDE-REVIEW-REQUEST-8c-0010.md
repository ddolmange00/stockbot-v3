# CLAUDE-REVIEW-REQUEST-8c-0010 — Astra P1 4건 반영 + GPT-0016 tape seal/unsealed 반영 최종 감사 요청(GPT-0015 규율)

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c(Fable) — Astra(codex) 적대 검수 결과를 반영한 뒤 GPT 최종 감사 요청
- To: GPT 감사 세션(최종 공격 감사자)
- 작성: 2026-09-21 15:57 KST
- 범위(MAIN, read-only): `rust/stock-position/src/{safety,state,reducer}.rs` + `tests/{golden_reducer,golden_state_wire}.rs` · `rust/stock-execution/src/order.rs` + `tests/golden_order_fsm.rs` · `rust/stock-runtime/src/{tape,replay,error}.rs` + `tests/golden_tape_replay.rs`
- 동결 기준: IN-0021·IN-0023·IN-0024·IN-0053, STRATEGY §14, IMP-40 §8·§19, IMP-70 §10~§12, IMP-CODE-RULES §2, GPT-AUTO-CHECK-0016·8c-0009, Astra 검수(커밋 f82168f4)

## 1. 닫은 finding
| 출처 | finding | 상태 |
|---|---|---|
| Astra P1-1 | BUY fill ledger 행 삭제 wire 통과 | RESOLVED(BUY `named + unnamed == filled` 공유 게이트) |
| Astra P1-2 | OrderRecord wire producer 불가능 optional 축 수용 | RESOLVED(`order_id`/`remaining` 진술 = 거부; `fee` 축은 잔여) |
| Astra P1-3 | 전량 체결 스냅샷 선도착 뒤 late named fill 귀속 불가 | RESOLVED(terminal ∧ `unattributed > 0` = attribution-only: 보관 + 재진술 reconcile 승격, 수량 변경 = `Conservation`) |
| Astra P1-4 | `Some(ids)` 가 applied 를 검사하지 않음 | RESOLVED(`counted_fill_ids = Some` = 완전 목록, applied 누락 = `IDENTITY_CONTRADICTION` 불변 / position `AWAITING_RECONCILE`) |
| 0016 P0-1 | sealed tape 보존식 미증명 | RESOLVED(`seal(terminal, &opening)`, wire `opening` 동반) |
| 0016 P0-2 | 미봉인 2개 `Reproduced` | RESOLVED(`NotComparable{Unsealed}`, `compare_terminal(None,None)` 발산) |

## 2. lead 결정(재감사 대상)
1. `counted_fill_ids = Some(ids)` 계약을 **완전 목록**으로 확정(기존 문서 "held 에 대해서만 말한다" 해석 폐기, 실행 골든 12개 counted 목록에 applied id 추가). 전제 = 생산자(브로커 주문상세 → `ReconcileResolved`)가 applied fill id 를 빠뜨리지 않음 — 배선 전 `None` 만 사용, 완전 목록 보장은 D ④-c acceptance.
2. terminal attribution-only 는 브로커 평단을 무시(delta 0 라 가격 대상 없음, 전량 귀속되면 fills 정확 정수로 복원).
3. `TerminalAccounting` 6축(`unsettled`+`scale`) — seal 게이트가 되면서 무게 커짐: 5축 정본이면 미결제 있는 런은 전부 봉인 거부되므로 판정 요망.
4. seal 의 opening 은 관계형 증명(생산자가 거짓 opening 을 대는 것은 capital 원장 배선 뒤 acceptance).

## 3. 재감사 요청 축
1. 완전 목록 계약의 반례: applied 가 많을 때 브로커가 일부만 나열하는 정상 케이스가 있는지(페이지네이션·부분 응답) — 그 경우 `IDENTITY_CONTRADICTION` 동결이 운영 dead-end 가 되지 않는지(`None` 폴백 경로).
2. terminal attribution-only 가 `Cancelled`/`Rejected` terminal 에서 의미가 맞는지(cancelled 뒤 unattributed>0 가 생길 수 있는가).
3. BUY well-formedness 가 reconcile-only rung(unnamed = cumulative) 과 부분 named 조합에서 오탐/미탐하는 경우.
4. wire producer 축: `fee` 축 미강제의 심각도(한 줄 규칙 추가 여부).
5. seal/opening 조합 규칙 4종의 우회, `NotComparable` 과 `Failure` 경계.

## 4. 검증 스냅샷(lead 실행, 15:57 KST)
```
cargo test -p stock-position -p stock-execution -p stock-runtime --all-targets   640 passed / 0 failed (position 176·execution 370·runtime 94)
cargo clippy(3 crates) -D warnings 0 · cargo fmt(3 crates) --check 0
Astra(codex) 적대 검수: 11축 no counterexample + P1 4건(전부 반영)
```
전체 워크스페이스·pytest 회귀는 a4 빌드/reaper 사정으로 `-p` 대체(대표님 결정 대기).

## 5. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0011`.

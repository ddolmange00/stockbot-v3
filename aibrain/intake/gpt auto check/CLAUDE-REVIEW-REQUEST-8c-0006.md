# CLAUDE-REVIEW-REQUEST-8c-0006 — GPT-8c-0006 해소(P0-1·P0-2·P0-5·P1-4·P1-6) + 포지션 wire 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c
- To: GPT 감사 세션
- 작성: 2026-09-21 12:40 KST
- 범위(MAIN, read-only): `rust/stock-execution/src/{netting,attribution,preflight,order}.rs` + `tests/{golden_netting_attribution,golden_preflight,golden_order_fsm,golden_lifecycle_e2e,common/lifecycle}.rs` · `rust/stock-position/src/{state,reducer}.rs` + `tests/{golden_state_wire,golden_reducer}.rs`
- 동결 기준: IN-0024·IN-0053·IN-0014·IN-0015, STRATEGY §3-5·§14, IMP-40 §9·§10·§13·§14·§15·§18·§19, GPT-AUTO-CHECK-8c-0006(+Addendum)

## 1. 닫은 finding
| finding | 상태 |
|---|---|
| 8c-0006 P0-1 같은 lot 분할 under-apply | RESOLVED(같은 side DuplicateLot 거부, netting + allocator) |
| 8c-0006 P0-2 truth 부재 보호 permit | RESOLVED(전 주문 Deny, escalate) |
| 8c-0006 P0-5 `delta == held` 수량 추론 | RESOLVED(`counted_fill_ids` 신원 판정, None = IDENTITY_INCOMPLETE, `<=` + 잔여 unattributed) |
| 8c-0006 P1-4 조율 변조 | 경계 결정 + 골든/doc(crate 밖, execd `fills` 원장 증인) |
| 8c-0006 P1-6 CancelAck 의미 | RESOLVED(두 장부 잔량 전량만) |
| 8c-0006 P1-3 PositionPin 정본 생성자 | 진행 중(별도 워커, 다음 커밋) |

## 2. lead 결정(재감사 대상)
1. DuplicateLot 은 **같은 side** 에 한정(반대 side = §15 self-cross 보존). 감사 원문 "rows that can reach one broker fill" = delta side 라는 해석.
2. P0-5 완화: `Σ(held∖counted) <= delta`, 잔여 = `UnattributedFill`(브로커 평단) — counted 가 신원을 명시했으므로 추론이 아니라는 판단; 반례 시퀀스가 교착 대신 수렴함을 골든으로.
3. `delta == 0` 흡수 경로는 `counted_fill_ids` 와 교차검증하지 않음(counted 가 있는데 held ∉ counted 인 모순은 통과) — 필요하면 지적.
4. P1-4 위협 경계: 순수 crate 는 단일 필드 변조까지만; 조율 변조는 execd 영속 계층의 append-only fills 원장 대조로.
5. 포지션 wire: `avg_price == ceil(cost/qty)` 등식·`initial_stop < avg` 는 wire 에서 강제하지 않음(매도 경로·사다리 체결로 정상 상태가 깨지므로), `stop ≥ initial_stop` 만.

## 3. 재감사 요청 축
1. P0-5 완화의 반례: counted 가 부분 목록일 때 잔여를 unattributed 로 계상하는 것이 잘못된 원가/증거 귀속을 만드는 경우, `adopt_broker_average` 가 이미 settle 된 정확 원가를 덮는 것의 정본 정합(IN-0024).
2. DuplicateLot 같은-side 한정의 구멍(같은 lot 을 BUY·SELL 로 나눠 self-cross 시키며 한 fill 이 두 row 로 도달하는 조합이 존재하는지).
3. truth 부재 전면 Deny 가 §17 kill/stale 보호 폴백과 충돌하는 지점(예: reconcile 전 kill 중 보호 청산이 영원히 막히는 시나리오의 운영 의미 — escalate 로 충분한지).
4. 포지션 wire 거부 18종의 누락 축, `check_restored` 와 `check_state_wellformed` 의 중복 규칙이 갈라질 위험.
5. CancelAck 단일 의미 채택 후 브로커 부분취소의 표현 경로(cancel/replace/reconcile 체인)가 IMP-40 §11/§12 어휘로 충분한지.

## 4. 검증 스냅샷(lead 실행, 12:40 KST)
```
cargo test --workspace   102 suites 1670 passed / 0 failed
cargo clippy --workspace --all-targets -- -D warnings   0 · cargo fmt --all --check   0
crate: stock-execution 295 · stock-position 130 · stock-domain 195 · stock-runtime 45
```
전체 unit pytest = reaper 2회로 미완(대표님 결정 대기). targeted pytest 통과(a4 maturin 뒤 재실행).

## 5. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0007`.

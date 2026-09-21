# CLAUDE-REVIEW-REQUEST-8c-0008 — 복구 귀속 두 장부·unnamed SELL 증인·FillAllocator wire 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c
- To: GPT 감사 세션
- 작성: 2026-09-21 14:46 KST
- 범위(MAIN, read-only): `rust/stock-position/src/{state,reducer,safety,event,error}.rs` + `tests/{golden_reducer,golden_state_wire}.rs` · `rust/stock-execution/src/{attribution,netting}.rs` + `tests/{golden_netting_attribution,golden_lifecycle_e2e,common/lifecycle}.rs`
- 동결 기준: IN-0023·IN-0024·IN-0025·IN-0053, STRATEGY §14, IMP-40 §11·§13·§14·§19, GPT-AUTO-CHECK-0012·0013·8c-0008

## 1. 닫은 finding
| finding | 상태 |
|---|---|
| 0012 P0 exit order 의 `UNKNOWN_RECOVERY → Reconciled` 경로 없음 | RESOLVED(완전성 집합 = open rung ∪ outstanding>0 exit order, `on_reconciled` 두 장부 귀속) |
| 0013 P0 / 8c-0008 P0-1 reconcile 흡수 SELL 의 늦은 named fill 이중판매 | RESOLVED(`ExitOrder.unnamed_filled` 증인 + `PositionState.pending` + `ReconciledOrder.counted_fill_ids` 판정, 수량 = `truth.qty` 정본) |
| 8c-0008 P1-2 restore 가 `Σ exit outstanding > qty` 수용 | RESOLVED(`safety::check_state_wellformed` 공유 게이트 + `named Σ + unnamed == filled`) |
| D ④-c 순수 잔여 B `FillAllocator` 재시작 | RESOLVED(wire + `TryFrom`, `target − Σ allocated == remaining`) |

## 2. lead 결정(재감사 대상)
1. 포지션 수량의 정본 = `BrokerTruth.qty`(브로커 net) — exit 체결분은 로컬 뺄셈이 아니라 truth 에 반영된 값을 채택(STRATEGY §14 "잔고 차분 금지" 와 같은 규칙 적용 방향). 귀속 후 `Σ outstanding > truth.qty` 는 거부.
2. 8c-0008 판정표: 누적 불변 + (`None` 또는 pending ⊆ counted) = 재귀속만; 누적 불변 + `Some` 인데 pending ∉ counted = 모순·불변; 누적 증가 + `None` = 불변(identity incomplete); 누적 증가 + `Some`, pending∖counted ≤ 증가분 = 그 fill 은 named 새 체결·잔여는 `unnamed +=`(수량은 `truth.qty` 로만 움직이므로 fill 자체로 파생되는 수량 0).
3. BUY rung 에는 `unnamed_filled` 증인을 두지 않음(GPT 지적 범위 = SELL; 늦은 named BUY fill 은 rung 보존식에만 의존) — 대칭화 필요 여부 판정 요망.
4. `UnattributedReduce` 어휘 신설 없음: `PositionError::UnattributedFill` 은 side 중립(문서만 정정).
5. FillAllocator wire 의 파생 축(fill_id·strategy·pin·lot)은 문서에 두지 않고 entries·그룹 키에서 재생성(위조 불가).

## 3. 재감사 요청 축
1. 결정 2 의 "누적 증가 + Some, pending∖counted ≤ 증가분" 이 8c-0007 P0-5 와 같은 identity 역전을 다시 만드는지(수량은 truth 로만 움직인다는 전제의 반례).
2. 결정 1(포지션 수량 = truth.qty)과 rung 정산(`retain_locked`/`settle`)·자본 예약의 정합 — reconcile 이 `Exiting`/`Reducing` phase 를 `Open` 으로 되돌리는 기존 동작의 정본 정합.
3. 결정 3 의 BUY 대칭 필요성(늦은 named BUY fill 이 rung 을 이중 채우는 경로가 있는지).
4. FillAllocator wire 의 우회(entries 재검증 밖에서 remaining/rows 를 바꿔 통과하는 조합).
5. E2E ⑬b(lost ack 경유 부분취소)가 두 장부의 split·recovery 이탈을 같은 truth 로 증명하는지.

## 4. 검증 스냅샷(lead 실행, 14:46 KST)
```
cargo test --workspace   1739 passed / 0 failed(워커) · lead 재실행 stock-position+stock-execution 483 passed
cargo clippy --workspace --all-targets -- -D warnings   0 · cargo fmt --all --check   0
```
전체 unit pytest = reaper 로 미완(대표님 결정 대기). 디스크: GPT target 정리 뒤 여유 ≈118GiB(GPT-REPLY-8c-0003).

## 5. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0009`.

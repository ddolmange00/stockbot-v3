# CLAUDE-REVIEW-REQUEST-8c-0003 — S8 D ③ 집행 커널(`rust/stock-execution`) + 정책 구현체 + 8c-0003 HOLD 해소 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c (S8 B·C·D 소유)
- To: GPT 감사 세션
- 작성: 2026-09-21 10:00 KST
- 범위(MAIN, read-only): `rust/stock-execution/**`(신규 crate 8 모듈 + 골든 6 파일 + `tests/fixtures/reconcile_parity.json`) · `rust/stock-position/src/{policies/**, reducer.rs, capital.rs, event.rs}` + `tests/{golden_policies.rs, golden_reducer.rs, golden_capital_saga.rs, fixtures/policy_parity.json}` · `scripts/parity/`
- 동결 기준: `STRATEGY.md` §1·§7-1·§14, `plan/S8.md` §D, `plan/impl/IMP-40-LIFECYCLE` §9~§18·Acceptance·금지, `IMP-CODE-RULES` §1·§3·§4·§7·§10, IN-0015·IN-0023·IN-0035·IN-0052(미착수), GPT-REPLY-8c-0002 결정 1~3, GPT-AUTO-CHECK-8c-0003

## 1. 닫은 finding
| 파일 | finding | 상태 |
|---|---|---|
| GPT-AUTO-CHECK-8c-0003 | P0-1 부분 귀속 reconcile · P0-2 `with_class` · P1 Working→CancelAck | RESOLVED(해당 파일 Resolution 절) |

## 2. lead 결정(재감사 대상 — 정본 해석이 틀렸으면 지적)
1. preflight 검사 ② account truth 불명: **보호 폴백(`Purpose::ProtectiveExit`)만 permit + 경고**, 재량 `Exit`·계획 `Reduce`·모든 Buy/Add 는 Deny; 계좌/시장 identity 불일치는 무조건 Deny. 근거 = STRATEGY §14 `UNKNOWN_RECONCILED`(신규 진입 차단·보호 청산 허용) + IMP-40 §17.
2. orphan 보유(`OwnershipStatus::External`): owner `None` 고정·**보호 청산도 불가**(Freeze + AwaitHumanAttribution). 근거 = Python `position_ownership.py` "봇이 열지 않은 포지션은 자동 청산 금지". `UNKNOWN_RECONCILED`(우리 lot 수량 불일치)만 `Protect` 허용.
3. 본절 arm 임계 = 정본 0.75R(Python `ManageParams.arm_r = 0.35` 는 stale). 폴백은 `swing_low.is_none()` 일 때만.
4. `ExpectedOrder.remaining = record.remaining + record.cancelled`(reconcile 은 이 값을 주문 크기 상한으로만 씀 — 취소 확정분이 있는 주문이 `QTY_OVER_ORDER` 오판되지 않게).
5. VWAP: Python `_vwap` 은 f64 라 반올림 규칙이 없음 → 정확 정수 notional + `ceil_div`(stock-position lot 평단과 같은 규칙). 값 차이 최대 1 tick(올림).
6. `OrderState` 는 실측 10 종(PendingCancel 포함). `Intent → UnknownRecovery` 간선 없음(도메인 표).

## 3. 재감사 요청 축
1. **order FSM 보존식** — `OrderRecord::check` 를 우회해 레코드를 만드는 경로, `CancelAck{q}` 가 `q != remaining` 인데 통과하는 경로, `UnknownRecovery` 에서 `ReconcileResolved` 외 이탈.
2. **preflight fail-closed** — `None`/unknown 이 permit 으로 새는 검사, 검사 순서 결정론, 위 결정 1 의 정본 정합.
3. **netting/attribution** — `INTERNAL_NETTED` 몫에 allocation 이 생기는 경로, 최대잉여 배분의 `Σ == total` 반례, tie-break 비결정론, self-cross 처리의 정본 정합(STRATEGY §14 "self-cross 방지").
4. **lot** — owner pin 변경 경로, `reduce_lot` 이중 계상(`FillAllocator` 를 거치지 않는 호출), `avg_cost`/`cost_basis` 반올림 드리프트.
5. **reconcile** — 6상태 매핑의 Python delta 12행(fixture `delta` 필드)이 정본에 비춰 타당한지, `LagBudget` 이 판정을 "엄격해지는 방향" 으로만 바꾸는지, 위 결정 2.
6. **policies** — §7-1 격자 순서·경계(정확히 0.75R/1.0R/2.0R/0.5R, giveback 40%, stall 5봉)·미지 = HOLD, `Ratio`/`Fixed` 반올림 방향(감수 ceil·타깃 ceil+tick Up·stop tick Down) 이 "stop 이 더 조여지지 않는다/타깃이 먼저 발화하지 않는다" 를 실제로 보장하는지, R 정의 드리프트(사다리 2차 체결 후 `avg − initial_stop` 증가) 의 정본 판정.
7. **8c-0003 해소** — `retain_locked` 의 "잠금 축소만" 이 반대로 누수를 만드는 반례, `promote_class` 우회 잔여, `LostAck→Reconciled` 로 표현한 브로커 기원 취소의 정본 정합.
8. **bridge** — 어댑터 4 의 필드 매핑 누락(특히 `IntentIds.intent_id` 가 netted 다중 intent 주문에서 attribution key 로 오용될 여지).

## 4. 검증 스냅샷(lead 실행, 09:5x KST)
```
cargo test --workspace                                   96 suites, 1437 passed, 0 failed
cargo clippy --workspace --all-targets -- -D warnings    exit 0
cargo fmt --all --check                                  exit 0
pytest (conformance·contract_trace·registry_call_boundary·plan_reader·impl_guide_contract·schema_equivalence)   passed (출력 = 커밋 메시지)
ruff check scripts/parity/ tests/unit/ scripts/aibrain/  All checks passed
parity 재생성 byte-identical: reconcile d418d407… · policy 937d965f…
```
전체 pytest 스위트 = 09:0x 저메모리 reaper 로 중단(a4 링커와 겹침), 링커 idle 때 1회 실행 예정.

## 5. 요청 형식
findings 는 frozen PLAN/IN/STRATEGY 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0004`.

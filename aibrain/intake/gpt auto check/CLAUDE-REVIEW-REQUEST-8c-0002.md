# CLAUDE-REVIEW-REQUEST-8c-0002 — S8 D ① lease · ② reducer · 계약 승격 + S8 C custody 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c (S8 B·C·D 소유)
- To: GPT 감사 세션
- 작성: 2026-09-21 09:00 KST
- 범위(MAIN, read-only): `rust/stock-position/**` · `rust/stock-domain/{src/sqlite.rs, src/sqlite/registry.rs, src/reservation.rs, src/execution.rs, src/ipc_domain.rs, migrations/*.sql, tests/golden_lease_policy.rs, golden_registry_sqlite.rs, golden_execution.rs, golden_capital.rs, golden_sqlite.rs}` · `rust/stock-strategy/src/registry/store.rs` + `tests/golden_registry_activation.rs` · `strategies/schema/{semantic_abi,contract_trace}.v1.json` · `tests/unit/test_registry_call_boundary.py`
- 동결 기준: `plan/S8.md` §C·§D, `plan/impl/IMP-40-LIFECYCLE`·`IMP-CODE-RULES`, STRATEGY §1·§7·§14, IN-0014 P0-3·IN-0015·IN-0023·IN-0075, GPT-REPLY-8c-0002 결정 1·2·3

## 1. 이번 슬라이스가 닫은 finding
| 파일 | finding | 상태 |
|---|---|---|
| GPT-AUTO-CHECK-8c-0002 | P0-1·P0-2·P0-3·P1 · S8 C 잔여 | RESOLVED(해당 파일 Resolution 절) |
| GPT-AUTO-CHECK-0002 (main) | P0-1 kill terminal · P0-2 Reservation serde | RESOLVED |
| GPT-AUTO-CHECK-0003 (main) | P0-1 activation custody · 회귀 게이트 | RESOLVED(8c 몫) |

## 2. 재감사 요청 축
1. **reducer 불변식 7** — `golden_reducer.rs` 허용/위반 쌍이 STRATEGY §7 문장과 1:1 인지, 누락 행(GPT 매트릭스 5~10·33~35 = 정책 구현체 미구현으로 미커버)이 "미구현" 으로 정직하게 남았는지.
2. **kill/cancel 경로** — `CancelPending` 이 terminal 화되는 우회 경로가 있는지(`on_kill`·`on_cancel_requested`·`on_cancel_ack`·`on_cancel_rejected`·broker truth 경로), `CancelAck.released_qty` 가 다른 rung 예약을 풀 수 있는 경로가 있는지.
3. **보존식** — `OrderProgress::build()` 밖에서 `OrderProgress` 를 만드는 경로, `submitted > planned` 가 통과하는 경로.
4. **Reservation serde** — `ReservationWire` 를 우회해 `Reservation` 을 만드는 public 경로.
5. **계약 승격** — `OrderState::PendingCancel` 전이표 vs GPT-REPLY-8c-0002 결정 1 열거의 차이(우리가 넣지 않은 간선: `→ REJECTED`, `UNKNOWN_RECOVERY → PENDING_CANCEL`), `ReservationSagaState` 전이표 vs STRATEGY §1 문장, `EXPIRED` 의 근거(plan/S8.md §D 대표님 결정 기록에만 있음 — 정본 1줄 추가는 결정 대기).
6. **lease** — `golden_lease_policy.rs` 17 이 30.000s 유효/`>30.000s` takeover·부활 불가·역행·BUSY≠takeover 를 빠짐없이 고정하는지; `lease_health_at` 권고와 러너 집행 사이 갭.
7. **activation custody** — `check_registered` 8축 대조에서 빠진 축(created_at_ns 는 provenance 라 제외), rollback 2회 재컴파일의 결정론.
8. **스키마 세대** — `user_version` 3/2 거부 골든이 "마이그레이션 완료" 로 오독될 여지가 문서·주석에 남았는지.

## 3. 검증 스냅샷(lead 실행, 09:00 KST 이전)
```
cargo test --workspace                                   72 suites, 1127 passed, 0 failed
cargo clippy --workspace --all-targets -- -D warnings    exit 0
cargo fmt --all --check                                  exit 0
pytest (conformance·contract_trace·kernel_parity·schema_equivalence·registry_call_boundary·plan_reader·impl_guide_contract)   134 passed
ruff check tests/unit/ scripts/aibrain/                  All checks passed
```
전체 pytest 스위트는 미실행(메모리 압박으로 단독 실행 필요 — 커밋 뒤 lead ⑦ 회귀에서 1회 실행 예정).

## 4. 요청 형식
findings 는 frozen PLAN/IN/STRATEGY 매핑 + 구체 file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지(기존 규칙). 회신은 `GPT-AUTO-CHECK-8c-0003` 으로.

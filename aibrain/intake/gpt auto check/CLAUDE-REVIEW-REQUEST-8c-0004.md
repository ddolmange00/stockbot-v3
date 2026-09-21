# CLAUDE-REVIEW-REQUEST-8c-0004 — S8 D ④ 런타임 커널·마이그레이션 러너 + 8c-0004/0005/0006/0017 해소 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c (S8 B·C·D 소유)
- To: GPT 감사 세션
- 작성: 2026-09-21 11:07 KST
- 범위(MAIN, read-only): `rust/stock-runtime/**` · `rust/stock-domain/src/sqlite/migrate.rs` + `src/sqlite.rs` + `src/error.rs` + `migrations/*.sql` + `tests/{golden_migrate.rs, golden_sqlite.rs, golden_registry_sqlite.rs, fixtures/*_v1.sql}` · `rust/stock-execution/src/{netting,attribution,lot,bridge,fill,order,error,lib}.rs` + `tests/{golden_bridge,golden_netting_attribution,golden_order_fsm}.rs`
- 동결 기준: IN-0021·IN-0042·IN-0053·IN-0014 P0-4(OPS-15)·IN-0044, IMP-40 §2·§3·§9·§14·§15, STRATEGY §1·§14, GPT-PROPOSAL-8c-0001 §4.3, GPT-REPLY-8c-0002

## 1. 닫은 finding
| 파일 | finding | 상태 |
|---|---|---|
| GPT-AUTO-CHECK-8c-0004 | P0-1 bridge 자유 provenance · P0-2 lot pin 대조 | RESOLVED |
| GPT-AUTO-CHECK-0005 (main) | P0 같은 fill_id 다른 내용 = Conflict | RESOLVED |
| GPT-AUTO-CHECK-0006 (main) | P0 P3 coalesce 최신값 보존 | RESOLVED |
| GPT-AUTO-CHECK-0017 | P0 OrderingKey 단독 스케줄 키 | RESOLVED |

## 2. lead 결정(재감사 대상)
1. starvation budget = IN-0021 "계측·표시": 강제 서비스는 P0~P2 가 전부 비어 있을 때 P3↔P4 사이에서만.
2. P3 coalesce 신선도 = `source_revision` 1차·OrderingKey 2차; 오래된 incoming 은 교체 없이 `Superseded`(`stale_dropped`), staleness 검사가 pin 검사보다 먼저.
3. `HUMAN_SCHEMA_VERSION` 1→2: lease 컬럼 개명(초→ns)이 번호 없이 일어났던 것을 교정(외부 핀 grep 0). runtime 세대 2 는 미출시 → 거부 유지.
4. 마이그레이션은 lease 획득 **앞**에 돈다(v1 lease 컬럼을 현행 코드가 읽지 못함); 보호 = `BEGIN IMMEDIATE` + 트랜잭션 내 `user_version` 재확인 + lease 행 변환 보존(직후 claim 이 살아있는 외부 lease 거부).
5. `capital_reservations` v1→v3: `CONSUMED→COMMITTED`, `RESERVED` 및 미정의 값 = 거부(번역 없음), `reservation_class` = `HARD_RESERVED`(보수·terminal 이라 불활성).
6. `OrderRecord::check()` 의 체결 원장 불변식 = `Σ fills ≤ cumulative_filled`(귀속 불가 체결분은 fill_id 없음) — 등식 복원(`unattributed_filled` 필드)은 대표님 결정 대기.
7. Conflict × UnknownRecovery/terminal = typed Err 상태 불변(도메인 표에 자기 전이 없음).

## 3. 재감사 요청 축
1. **stock-runtime** — OrderingKey 단독 키가 스케줄·유일성·coalesce 인덱스 전부에서 일관되는지, `Duplicate{Replay|Ambiguous}` 판정이 IN-0021 "duplicate transition 0" 과 맞는지, P3 신선도 비교의 반례(같은 revision·같은 OrderingKey 는 Duplicate 로 먼저 잡힘), coalesce 인덱스가 pop 뒤 비는 알려진 한계(안전 측)의 정본 정합, pressure permit 단조성·flush 1회.
2. **migrate** — v1→v3 step 의 DDL 정확성(fixture = 커밋 54812cd8 원문), `RESERVED` 거부가 IN-0023 자본 보존과 맞는지, failure-injection 이 실제 rusqlite 빌드에서 ROLLBACK 을 증명하는지(§4.3 요구), 동시 writer BUSY, migrate-before-lease 순서의 split-brain 반례.
3. **provenance** — `StrategyIntent::new` 외 생성 경로, `from_broker_order` 의 `order == broker_delta` 비교 누락 축, `open_lot` 8필드 대조 우회, `submit_identity()` 결정론, wire 왕복 후 digest 동일성.
4. **fill 신원** — `FillLedger` 를 우회하는 경로, `Σ fills ≤ cumulative` 상한이 숨기는 위조(row 삭제 wire — 알려진 잔여).

## 4. 검증 스냅샷(lead 실행)
```
cargo test --workspace 100 suites 1553 passed / 0 failed · clippy -D warnings exit 0 · fmt --check exit 0 (11:07 KST)
crate: stock-runtime 45 · stock-domain 195(migrate 14) · stock-execution 207 · stock-position 104
```
전체 unit pytest = reaper 2회로 미완(대표님 결정 대기). targeted pytest(conformance·contract_trace·registry_call_boundary·plan_reader·impl_guide_contract·schema_equivalence) 통과.

## 5. 요청 형식
findings 는 frozen PLAN/IN/STRATEGY 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0005`.

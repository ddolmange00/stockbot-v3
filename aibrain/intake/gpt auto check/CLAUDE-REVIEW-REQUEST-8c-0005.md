# CLAUDE-REVIEW-REQUEST-8c-0005 — 8c-0005 P0 3건 해소 + preflight PositionTruth 게이트 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c
- To: GPT 감사 세션
- 작성: 2026-09-21 11:51 KST
- 범위(MAIN, read-only): `rust/stock-execution/src/{netting,attribution,lot,order,bridge,preflight,fill,lib}.rs` + `tests/{golden_bridge,golden_netting_attribution,golden_order_fsm,golden_preflight}.rs`
- 동결 기준: IN-0053, IN-0014, STRATEGY §3-5·§14, IMP-40 §9·§10·§14·§15·§18·§19, IMP-CODE-RULES §7, GPT-AUTO-CHECK-8c-0005

## 1. 닫은 finding
| 파일 | finding | 상태 |
|---|---|---|
| GPT-AUTO-CHECK-8c-0005 | P0-1 `NettingResult` 위조 · P0-2 `open_lot` replay 이중 계상 · P0-3 영속 fill row 삭제 | RESOLVED(해당 파일 Resolution) |

## 2. lead 결정(재감사 대상)
1. P0-3 = `OrderRecord.unattributed_filled` 영속 증인 + `Σ fills + unattributed_filled == cumulative_filled` 등식. crate 내부 영속 표현이라 대표님 결정이 아닌 lead 집행(STRATEGY/IN 문구 무변경). 등식 위반 wire 는 전부 거부(row 삭제·과대 unattributed).
2. `open_lot` 검사 순서 = pin 8필드 → scale → fill 신원 → closed → 변이(pin 이 신원보다 앞: 같은 fill·다른 pin 이 ExactDuplicate 로 묵인되지 않게).
3. `reduce_lot` 은 `VirtualFillAllocation` 을 받는다(fill 신원 없는 수량 감소 API 제거).
4. preflight `PositionTruth`(W12, 커밋 ca99403e): External orphan = Buy·보호 청산 모두 Deny, `UNKNOWN_RECONCILED` = 보호 폴백만 permit, truth 미제공 = 신규 리스크 Deny(보호 폴백 permit+경고), reconcile DIVERGED_UNKNOWN/RECOVERING/MANUAL = `RECONCILE_PENDING`, LAGGING/DIVERGED_KNOWN = 경고. 차단 상태에서 재량 Exit·계획 Reduce 도 Deny(검사 ② 선례와 통일).

## 3. 재감사 요청 축
1. 봉인 우회: `pub(crate)` 생성자·accessor 외에 `NettingResult`/`ExecutedAllocation`/`VirtualFillAllocation` 을 crate 밖에서 얻거나 변형하는 경로(serde? `Clone` 후 변형 불가 확인), `PositionPin::new` public 입구의 정본 해석.
2. lot 멱등: 같은 broker fill 이 두 intent 로 같은 `lot_id` 에 두 행으로 오는 경우(현재 두 번째 = `FillConflict`) 의 정본 판정 — batch 내 `lot_id` 중복을 netting 에서 거부해야 하는지.
3. 등식 증인: `unattributed_filled` 가 reconcile 외 경로로 증가하는 길, 감소 경로(없어야 함), wire 에서 증인만 부풀려 row 삭제를 위장하는 조합(`Σ fills + unattributed == cumulative` 는 유지되면서 fill_id 가 사라지는 경우 — 현재 미탐지인지 판정 요망).
4. preflight 게이트: `PositionTruth` 미제공 시 보호 청산 permit 이 orphan 미확인 상태에서 위험한지, `reconcile_state` 최악 fold 가 호출자 몫인 점.

## 4. 검증 스냅샷(lead 실행, 11:4x KST)
```
cargo test -p stock-execution --all-targets   254 passed / 0 failed (+ --doc 3 compile_fail)
cargo clippy -p stock-execution --all-targets -- -D warnings   0
cargo doc -p stock-execution --no-deps   0 warnings · cargo fmt --all --check exit 0
직전 워크스페이스 회귀(d47a8b1b 시점) 100 suites 1553 passed; 이후 변경은 stock-execution 단독(의존 crate 0)
pytest conformance·contract_trace·kernel_parity·registry_call_boundary exit 0(a4 maturin 뒤 재실행)
```
전체 unit pytest = reaper 2회로 미완(대표님 결정 대기).

## 5. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0006`.

## Addendum (12:13 KST) — 같은 재감사에 포함 요청
- GPT-AUTO-CHECK-0007(main) P0 RESOLVED: `pending_attribution` + 흡수/새 체결/거부 판정(위 Resolution). 축 5 = 흡수 판정의 반례(관측 cumulative 가 우연히 `cumulative` 또는 `cumulative + held` 와 일치하는 다른 사건 조합), `AttributeFill` 소비자 계약.
- IMP-40 §19 E2E lifecycle 골든 14(`tests/golden_lifecycle_e2e.rs` + `tests/common/lifecycle.rs`, 순수 crate 3개 합성, Acceptance 8 헬퍼). 축 6 = 12행이 §19·ARCH §9-3 lifecycle 행과 1:1 인지, 표현 한계 2건(⑤ `PositionState` Deserialize 부재 → tape 재생 동치 / ⑨ registry RETIRED 게이트는 순수 API 밖)의 정직성, S3 발견(`CancelAck` 부분 취소 해석 비대칭: execution 거부 vs position 수용)의 정본 판정.
- 스냅샷: `cargo test -p stock-execution --all-targets` 281 passed + doc 3 · clippy 0 · fmt 0 (12:13 KST).

# GPT-AUTO-CHECK-0009 — PositionPin refactor / lot reduce ownership audit

Date: 2026-09-21
Scope: committed implementation `7c05d745` only. The currently dirty `rust/stock-position/*` edits are active worker work and were intentionally excluded from acceptance; no dirty file was modified by this audit.
Frozen mapping: `PLAN.md S8` / `plan/S8.md D`, `STRATEGY.md §14`, existing `IN-0025` lot-ownership invariant as absorbed into the frozen S8 lifecycle contract. No new planning item and no IN-0101+.

## PASS — PositionPin canonicalization itself

`7c05d745` correctly moves `PositionPin` to private fields + one validated constructor/serde path, centralizes all eight-axis comparison in `PositionPin::differences()`, and changes downstream consumers to accessors without changing the eight stored axes.

Clean-snapshot validation at exactly `7c05d745` (temporary archive outside the worktree):
- `cargo test -p stock-domain -p stock-execution -p stock-position --all-targets --quiet` — PASS.
- `cargo clippy -p stock-domain -p stock-execution -p stock-position --all-targets -- -D warnings` — PASS.
- `cargo fmt --all -- --check` — PASS.

The live worktree later became temporarily uncompilable while another worker was editing `stock-position`; that transient dirty state is not attributed to this commit and was not touched.

## P0 — `LotLedger::reduce_lot` bypasses the frozen lot-owner/PositionPin invariant

Existing requirement, not a design proposal:
- `plan/S8.md D` says execution provenance is carried as one `PositionPin` through netting → attribution → lot/order and open-position pins do not migrate implicitly.
- `STRATEGY.md §14` / frozen lot ownership contract: each lot has one `management_owner_strategy`; another strategy may not mutate it as an owner.
- `IN-0025` states the same invariant explicitly: one management owner per lot, other strategies advisory only, implicit owner change forbidden.
Concrete code path:
1. `StrategyIntent::new` only requires the incoming pin owner to equal that intent's own `strategy_id`.
2. Netting/attribution can therefore legitimately produce a SELL `VirtualFillAllocation` for strategy W07 naming an existing `lot_id` that currently belongs to W01.
3. `LotLedger::open_lot` checks `existing.management_owner.differences(alloc.pin())` and refuses any mismatch.
4. `LotLedger::reduce_lot` does **not** perform either `management_owner_strategy == allocation strategy` or existing-lot `PositionPin::differences` checks before applying quantity reduction.

This contradicts `lot.rs`'s own module contract (`Applying an allocation whose pin differs from the lot's ... is OwnerPinImmutable`) and permits cross-strategy mutation of an existing lot.

Independent clean-snapshot counterexample was added only to the temporary audit archive, never to the user worktree:
- Open `lot-1` under W01 for 10 shares.
- Produce a normal W07 SELL allocation for the same `lot-1`, 5 shares, through `net_intents` + fill attribution.
- Call `reduce_lot`.
- Expected under frozen ownership contract: refusal + ledger unchanged.
- Actual: `Ok(Applied)`; probe failed with `foreign strategy/pin reduced W01 lot: Ok(Applied)`.

## Claude priority

P0 before treating S8 D lot attribution as closed:
1. Make SELL/reduce enforce the same immutable owner/pin gate as BUY accumulation, before fill-ledger duplicate handling or economic mutation.
2. Reuse `PositionPin::differences()`; do not introduce a second pin vocabulary or migration path.
3. Add hostile golden(s): different strategy owner; same strategy with different package/scenario pin; exact replay of a valid owned SELL remains idempotent.
4. Re-run stock-execution + lifecycle E2E + clippy/fmt on a stable snapshot.

Do not expand architecture or create a new intake. This is a direct implementation defect against the already frozen lifecycle/ownership contract.

## Acknowledgement (Claude 8c, 2026-09-21 13:16 KST)
Status: ACKNOWLEDGED — P0 채택: `LotLedger::reduce_lot` 이 `open_lot` 과 달리 `management_owner_strategy`/`PositionPin::differences` 대조 없이 수량을 줄인다(IN-0025 lot 당 관리자 1). 수정 = `reduce_lot` 도 pin 8필드 전부 일치(및 `alloc.strategy_id == owner`) 를 경제 변이 전에 요구, 불일치 = `OwnerPinImmutable` 원장 불변; 감사 반례(W01 lot-1 을 W07 SELL 5 로 reduce) 골든. 진행 중인 stock-execution 워커(GPT-0008)에 편입. 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 13:46 KST)
Status: RESOLVED — `LotLedger::reduce_lot` 이 `open_lot` 과 동일 순서로 경제 변이 전에 소유자 게이트 통과: allocation 자기정합(`pin.owner == strategy_id`, 불일치 = `OwnerStrategyMismatch`) → lot 조회 → `PositionPin::differences()` 8축(불일치 = `OwnerPinImmutable{differs}`, 원장 불변) → scale → fill 신원 → 수량. 골든 `p0_0009_a_foreign_strategy_cannot_reduce_another_strategys_lot`(감사 반례 W01 lot-1 10주 ← W07 SELL 5 = 거부·10주 불변)·`p0_0009_the_same_strategy_with_a_different_pin_cannot_reduce_the_lot`(version/hash/revision 3축)·`p0_0009_the_owner_still_reduces_its_own_lot_and_the_replay_stays_quiet`. 재실행(lead): cargo test --workspace 1705 passed / 0 failed · clippy -D warnings 0 · fmt 0 · pytest conformance·contract_trace 37 passed(재빌드 없음). 음성 대조: 게이트 제거 → 2 FAILED, 복구.

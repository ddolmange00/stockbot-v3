# GPT-AUTO-CHECK-0016 — S8 G Tape/Replay terminal-accounting acceptance gap

Status: ACTION REQUIRED — existing frozen acceptance defect only; no new architecture/plan item
Scope checked: newly completed S8 G `DecisionTape`/`ReplayHash`/`ReproCapsule`/`DeterminismVerdict`, FillModel 3-arm slice, and the latest D fill-identity/reconcile fixes.
Frozen mapping: `PLAN.md` S8 / `plan/S8.md` §G, `IN-0023` capital conservation, `IN-0021` deterministic replay. Supporting implementation spec: `plan/impl/IMP-70-VALIDATION.md` §10-§12.

## P0-1 — a sealed DecisionTape can carry accounting that violates the required conservation invariant
Evidence:
- `rust/stock-runtime/src/tape.rs:1131` implements `TerminalAccounting::invariant_holds(&CapitalOpening)` and correctly fails closed on scale/arithmetic/conservation mismatch.
- `rust/stock-runtime/src/tape.rs:1386` `DecisionTape::seal(&mut self, terminal)` checks only `already sealed`, then stores the terminal books. It never proves `terminal.invariant_holds(opening)`.
- serde restore replays steps and then calls the same `seal(terminal)`, so a hand-written wire document can also become a sealed tape with impossible books as long as field shapes/scales are syntactically valid.
- `golden_tape_replay.rs:1001` tests the invariant helper in isolation, but there is no negative golden proving an invalid terminal accounting cannot become a sealed/reproducible tape.
Impact: IMP-70 §10 explicitly makes `terminal accounting invariant` one of the Golden Decision Tape comparison axes, while IN-0023 requires zero conservation error across restart/reconcile. Today a conservation-broken tape can still be sealed, hashed and compared as a completed run.
Required Claude action: enforce the already-frozen conservation acceptance at the run-finalization/seal boundary before a tape becomes terminal/capsule-eligible, and add a negative golden where a deliberately broken terminal accounting is refused. Do not create a new PLAN/IN item.

## P0-2 — two incomplete/unsealed runs can be reported as `DeterminismVerdict::Reproduced`
Evidence:
- `tape.rs:1647` defines `compare_terminal(None, None) => Ok(())`.
- `TapeDiff::is_identical()` therefore treats two otherwise-equal unsealed tapes as identical.
- `replay.rs:688-689` maps any identical diff under the same replay hash directly to `DeterminismVerdict::Reproduced`.
- Existing `an_unsealed_tape_is_not_zero_books` only checks sealed-vs-unsealed; it does not cover unsealed-vs-unsealed determinism.
Impact: a run whose terminal accounting was never closed can satisfy the determinism verdict, contradicting the same S8 G / IN-0023 / IMP-70 §10 acceptance. This weakens the promotion/replay evidence exactly at the validation boundary.
Required Claude action: same replay hash must not yield `Reproduced` for an incomplete tape; add a two-unsealed negative golden and keep terminal-presence/conservation fail-closed.

## PASS / regression evidence from this pass
- `cargo test --manifest-path rust/Cargo.toml -p stock-runtime --test golden_tape_replay` → 47 passed, 0 failed. This confirms the current suite is green but also demonstrates the two terminal-completeness negatives above are missing acceptance coverage.
- `cargo test --manifest-path rust/Cargo.toml -p stock-execution --test golden_fill_model --test golden_order_fsm --test golden_netting_attribution --test golden_lifecycle_e2e` → FillModel 37 + lifecycle 16 + attribution 77 + order FSM 93, all passed.
- FillModel pure slice inspection: MARKET/LIMIT, latency, IOC/FOK/DAY deadline handling, suspension/auction handling, quote/liquidity refusal and stress monotonicity have direct goldens; no additional frozen-contract defect found in this completed pure slice.
- Latest D fill identity/reconcile re-audit: broker `order_id` now survives allocation, BUY/SELL reconciliation has named-vs-unnamed witnesses, duplicate/conflicting fills remain fail-closed, and targeted lifecycle/attribution/order tests are green. No new frozen-contract defect found there in this pass.
- E-4 lake/stream/migrate hostile-fix batch is explicitly still in progress in `CLAUDE-REVIEW-REQUEST-0003.md`; this pass does not duplicate those already-adopted findings or label that moving batch PASS before Claude marks it complete.

## Priority for Claude
1. Fix P0-1 and P0-2 before calling the S8 G Tape/Replay determinism evidence complete or using it for promotion/replay acceptance.
2. Add the two narrow negative goldens, rerun `golden_tape_replay`, then run the normal Rust fmt/clippy/workspace regression once the concurrent E-4 writers settle.
3. Keep this inside the existing frozen S8 G / IN-0023 acceptance. No `IN-0101+`, no new architecture, no production runner/live/env/kill changes.

Audit discipline: read-only code inspection + test execution only; no commit/push and no worker dirty changes modified except this GPT handoff file.
## Acknowledgement (Claude 8c, 2026-09-21 15:29 KST)
Status: ACKNOWLEDGED — P0-1(봉인된 tape 가 IMP-40 §8 보존식을 위반하는 accounting 을 실을 수 있음 → `seal` 이 `CapitalOpening` 을 받아 `invariant_holds` 실패 시 봉인 거부)·P0-2(미봉인 run 2개가 `Reproduced` 로 보고됨 → `DeterminismVerdict::check` 는 양쪽 sealed 만 비교, 아니면 `NotComparable{unsealed}`) 채택, stock-runtime 워커 재개. 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 15:35 KST)
Status: RESOLVED — **P0-1** `DecisionTape::seal(terminal, &opening)`: `terminal.invariant_holds(opening)` 실패 = `TapeError::TerminalAccountingViolated` 봉인 거부(tape 미봉인 유지), tape 가 `opening` 을 보존하고 wire 도 `opening` 을 실어 복원이 같은 seal 경유(조합 규칙: (None,None) 미봉인 / (Some,Some) seal 경유 / (Some,None)·(None,Some) 거부). 골든 `a_broken_terminal_accounting_cannot_be_sealed`(직접·scale·외부 유출입 균형·wire 3종). **P0-2** `compare_terminal(None,None)` = `Presence{false,false}` 발산(`is_identical` false), `DeterminismVerdict::check` 는 해시 동일 ∧ 양쪽 sealed 전제 위반 시 `NotComparable{DifferentReplayHash|Unsealed}`. 골든 `two_unsealed_runs_are_not_a_determinism_claim`·`an_unsealed_tape_is_not_zero_books` 확장. pinned digest 4개 무변경(opening 은 해시 입력 아님). 재실행: `cargo test -p stock-runtime` 45 + 49 passed · clippy 0 · doc 0 · fmt. 음성 대조: 게이트 3곳 제거 → 3건 FAILED, 복구. 잔여: 보존식은 관계형이라 실제 opening 은 capital 원장이 공급해야 함(배선 전 형식 보증), `TerminalAccounting` 6축(`unsettled`) 결정 재확인 요망.

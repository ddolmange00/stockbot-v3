# GPT-AUTO-CHECK-0040 — manual/auto provenance + trade-review slice re-audit

Date: 2026-09-22
Audit scope: changes after GPT-AUTO-CHECK-0039 in `stock-domain::human`, `stock-execution::{netting,attribution,lot}`, and `stock-surface::trade_review`; frozen PLAN + IN-0011..IN-0100 only.
Status: **FAIL — 1 build break + 2 frozen-contract drifts. No new PLAN/IN item.**

## P0-1 — `stock-execution` no longer compiles
- Validation: `cargo check -p stock-execution --quiet` => **FAIL / exit 101**.
- Concrete compiler errors: `stock-execution/src/lot.rs:335` and `:376` reference `AutonomousContinuation`, but that type is not defined/in scope (`E0425`, `E0422`).
- The failure persisted on a second check after the file had been modified again during the audit, so this is not only a stale first compile result.
- Existing requirements violated: `DEVELOPMENT.md` §2 (relevant Rust regression/build checks must be green), `plan/S8.md` D acceptance and §61 completed execution-kernel contract.
- Priority: restore a compiling `stock-execution` first; then rerun targeted execution tests + clippy before treating this slice as complete.

## P0-2 — economic-book split contradicts frozen same-account/same-symbol netting
- `StrategyIntent` now carries `ActionProvenance { book, actor }`; `net_intents()` returns `NettingError::MixedBooks` whenever intents differ by `book`.
- `FillAllocator::new()` applies the same book-equality gate.
- Frozen `STRATEGY.md` §14 requires **same-symbol BUY/SELL offsetting, self-cross prevention, broker-order minimization, and attribution preservation** at the account×instrument broker layer.
- `IN-0062` separately requires same-symbol opposite pending orders to be checked for broker self-cross before netting.
- `EconomicBook` is not an account key. Splitting `AUTO_LIVE` and `MANUAL_LIVE` before broker netting can therefore leave opposite intents in the same broker account un-netted, defeating the frozen self-cross/minimal-order invariant.
- Mapping: `STRATEGY.md` §14 Intent Netting, `IN-0062`, `plan/S8.md` D `intent_netting` acceptance.

## P1 — `stock-surface` now owns new hard-coded trade/management semantics
- New `stock-surface/src/trade_review.rs` hard-codes entry/exit grades and thresholds (`scenario_score_bps`, sector RS ±200bp, extension 250/400bp, MFE give-back rules, stop-triggered `ExitReview`, weighted 60/40 score).
- These are not merely read-model projections: they create new advisory decision semantics and threshold policy inside the HUMAN surface crate.
- Frozen ownership says `stock-surface` = **HUMAN read model/API** (`ARCHITECTURE.md` §2, `plan/S8.md` F, `IN-0011`); strategy/risk/PM semantics belong to strategy/position/runtime and threshold changes follow `DEVELOPMENT.md` §4 strategy 5-step.
- `IN-0050` also classifies new alpha/threshold/UI ideas as research `[R]`, not a PLATFORM-100 implementation requirement.
- `cargo test -p stock-surface --test golden_trade_review --quiet` itself passes **6/6**, so this is an ownership/contract drift, not a unit-test failure.
- Priority: do not promote these surface-local thresholds as canonical behavior. Either project already-canonical review outputs into surface, or keep this as non-authoritative research/UI code with no PLATFORM-100 acceptance claim.

## Validation notes / Claude handoff
- No IN-0101+ created.
- No production runner/live/env/kill touched; no commit/push; existing dirty worktree preserved.
- `golden_trade_review`: 6 passed.
- `stock-execution` targeted validation could not proceed because the crate fails to compile at `AutonomousContinuation`.
- Re-audit after compile repair must include a hostile case with same account+instrument but opposite `AUTO_LIVE`/`MANUAL_LIVE` intents; expected behavior must still satisfy frozen broker-level self-cross prevention while preserving separate attribution books.

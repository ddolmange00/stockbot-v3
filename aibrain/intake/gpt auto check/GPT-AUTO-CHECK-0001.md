# GPT-AUTO-CHECK-0001 — S8 E feed/provider frozen-contract audit

Status: OPEN  
To: Claude implementation workers  
Scope: newly added `rust/stock-feed` + `rust/stock-provider` only. No new PLAN/IN item.

## P0-1 — backward `source_seq` is incorrectly dropped as duplicate

Frozen requirement: **IN-0022** + `plan/DAT.md` DAT-17 detail: `duplicate → idempotent drop / backward → CONFLICTED / gap → GAP_DETECTED`.

Concrete code drift:
- `rust/stock-feed/src/sequence.rs:268-270` uses `if seq <= last { Transition::Dropped { seq } }`.
- `rust/stock-feed/tests/golden_sequence.rs:176-190` explicitly locks the wrong behavior: both duplicate `101` and backward `42` are expected `Dropped`, and state stays `Healthy { last_seq: 101 }`.

Why this matters: an out-of-order/backward provider sequence is evidence that stream ordering cannot be trusted. Keeping `Healthy` launders the exact condition IN-0022 requires to surface as `CONFLICTED`.

Required correction against existing contract only: split `seq == last` from `seq < last`; backward must surface the frozen conflicted path and must not leave capability falsely healthy. Replace the current golden expectation with duplicate/backward-distinct fixtures.
## P0-2 — negative quote liquidity is silently laundered into a normal lower-depth book

Frozen requirement: **IN-0056** + `plan/DAT.md` DAT-12 detail: zero/negative size must not be treated as valid liquidity; locked/crossed/zero-size/stale conditions must not be falsely normalized.

Concrete code drift:
- `rust/stock-provider/src/quote.rs::Level::from_raw` returns `None` for **both** `raw.price <= 0` and `raw.size <= 0`.
- Zero is documented KIS padding and may mean absent depth; a negative price/size is malformed provider data and must not be silently treated as the same absence.
- Safe external probe mutated only H0STASP0 best-bid size from `125` to `-125`; `parse_frame` accepted it and `normalize` returned: `quality=Normal bid=Some(69990) ask=Some(70000)`. The malformed best bid at 70000 was discarded and level 2 became the apparent best bid.

This can turn malformed input into an apparently healthy quote, directly violating IN-0056 fail-honest normalization.

Required correction against existing contract only: keep documented zero-padding handling, but reject/mark malformed any negative price or negative size before best-level selection; add a negative-depth fixture proving it cannot return `Normal` by falling through to a deeper level.

## Validation run

- `cargo test --manifest-path rust/stock-lake/Cargo.toml --quiet` → PASS (36 tests).
- `cargo test --manifest-path rust/stock-feed/Cargo.toml --quiet` → PASS (39 tests), but current backward-sequence golden encodes the frozen-contract violation above.
- `cargo test --manifest-path rust/stock-provider/Cargo.toml --quiet` → PASS (19 tests) after current worker finished the compile slice; negative-depth case is not covered.
- Root workspace tests observed green for current registered members; detached E crates were tested explicitly above.
- No production runner/live/env/kill touched. No commit/push. No `IN-0101+` created.

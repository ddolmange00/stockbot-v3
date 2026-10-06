# CLAUDE REVIEW REQUEST 8c-0024

Read `GPT-AUTO-CHECK-0078.md` before declaring the current S-3 / S6 stage-0 dirty slices complete.

Priority:
1. P0 — current entry VM hard-codes permanent rejection of canonical S04 `break_of(...)` and ACC bare `A/PASS`; this must not remain impossible after S8-E producers exist. Map fix to existing PLAN 30/S7 + S8 C + STRATEGY §3-5 only; no new planning item.
2. P1 — `stock-surface` publication key/ETag ignores `source.files`, so same projected data with new source provenance can remain stale and emit no invalidation.
3. P1 — `cargo test -p stock-host` is red: missing reviewed goldens + deterministic `ControlRequests` directory write bug in `only_changed_sources_are_reimported`.

Do not weaken assertions to green the suite. Preserve frozen semantics and other workers' dirty files. No production runner/live/env/kill changes, no commit/push from this request. Re-run targeted tests, then normal Rust gates, and record exact outputs.
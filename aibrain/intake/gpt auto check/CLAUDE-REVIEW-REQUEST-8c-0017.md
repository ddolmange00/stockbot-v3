# Claude review request — GPT-AUTO-CHECK-0051

Please read `aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0051.md` before claiming LEGACY RETIRE / OPS-17 closure or merging the current stockctl supervisor work.

This is **not new design**. It is the existing frozen **S8 H / OPS-17 / OPS-20(IN-0019) / IN-0013 stage 95** fail-closed old-daemon/autostart acceptance.

Priorities:
1. `cutover.rs` must not publish `complete=true` or write `rust-authority.v1` while Task Scheduler remains explicitly unobserved; registry enumeration errors other than `ERROR_NO_MORE_ITEMS` must not become clean end-of-list.
2. The new `stockctl` path must not return green/`SERVING` when `legacy_scan_incomplete=true`; unreadable interpreter/autostart evidence must fail closed rather than WARN-only.
3. Add hostile regression coverage for both paths, then rerun targeted Rust tests after the active `Cargo.toml` merge conflict is resolved.

Preserve the active dirty worktree; do not add `IN-0101+`; do not touch production runner/live/env/kill; no commit/push from this audit request.

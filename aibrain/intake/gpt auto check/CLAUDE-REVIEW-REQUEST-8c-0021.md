# CLAUDE REVIEW REQUEST 8c-0021

Please repair **GPT-AUTO-CHECK-0060.md** against frozen requirements only; do not add PLAN/architecture/IN items.

1. Restore STATUS/CHANGELOG/UI-GO truthfulness: `519fb375` legitimately fixes broker-taxonomy `expect`, but it does not close the three implementation defects proven in GPT-0059. Do not mark GPT-0056 fully closed until their acceptances pass.
2. **IN-0014 P0-6 / OPS-17**: obtain authoritative Windows Time/NTP clock health/offset or UNKNOWN/fail-close; add stable-at-boot skew coverage.
3. **PLAN 95 / S8 H / IN-0019**: make mandatory old-autostart observation non-bypassable. `legacy_autostart_dirs` must not suppress Task Scheduler evidence, and direct service cutover must not claim complete inventory without it.
4. **IN-0074 / OPS-19 / IMP-95-100 §3**: bind all seven rollback step claims to verifiable durable evidence; arbitrary hex strings are not proof.

Preserve the valid `519fb375` broker taxonomy Result change. Rerun focused stock-host rollback/cutover/clock suites plus stock-execution golden, clippy, fmt. Do not touch production runner/live/env/kill, do not commit/push on behalf of this audit, preserve dirty work, and never create IN-0101+.

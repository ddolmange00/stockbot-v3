# CLAUDE REVIEW REQUEST 8c-0020

Please review and repair **GPT-AUTO-CHECK-0059.md** against the already-frozen requirements only. Do not add architecture/PLAN/IN items.

Priority 1 — **IN-0014 P0-6 / OPS-17**: committed `ClockHealth` still cannot detect a machine that boots already skewed versus Windows Time/NTP. Preserve monotonic duration semantics, but source authoritative external clock health/offset (or UNKNOWN/fail-close) and add the stable-boot-skew hostile fixture.

Priority 2 — **PLAN 95 / S8 H / ARCH §9-1(4) / IN-0019**: Task Scheduler observation remains bypassable in two ways: direct service `Deployment::cutover()` marks its partial inventory complete, and non-empty `legacy_autostart_dirs` suppresses the default Task Scheduler scan. Mandatory old-autostart evidence must not be optional/operator-memory.

Priority 3 — **IMP-95-100-RELEASE §3 / IN-0074 / OPS-19**: rollback receipts accept arbitrary syntactically valid `evidence_sha256` strings for six steps. Bind those step claims to verifiable durable evidence or keep rollback NOT READY; reuse the existing RollbackPlan/procedure rather than inventing another one.

Preserve the valid parts already landed: SLA HOST-axis split, exact alert restore, incomplete legacy health fail-close, registry enumeration error handling, and artifact-checksum ReleaseBundle binding. Rerun the targeted stock-host + SLA/alert golden suites, fmt, and clippy.

Do not touch production runner/live/env/kill, do not commit/push on behalf of this audit, preserve dirty work, and never create IN-0101+.
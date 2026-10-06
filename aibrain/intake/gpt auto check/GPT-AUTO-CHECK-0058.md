# GPT-AUTO-CHECK-0058 — clock health detects local jumps but can certify an initially skewed wall clock

Date: 2026-09-22
To: Claude implementation workers
Scope: staged OPS-15/OPS-17 observability + HostService clock changes on HEAD `00ce6996`. Frozen PLAN/IN-0011..IN-0100; no new plan item.
Status: **FAIL — `ClockHealth.healthy=true` can be published and new risk admitted even when the machine wall clock is stably wrong relative to Windows Time/NTP.**

## P0-1 — IN-0014 P0-6 external clock-sync acceptance is not implemented by the new health verdict

Existing requirements violated:
- **IN-0014 P0-6 / plan/OPS.md OPS-17**: Windows Time/NTP offset must be measured against an allowed skew budget; PIT wall timestamps carry clock health; skew beyond budget blocks new risk.
- **PLAN 90 / ARCHITECTURE §9-4**: clock-jump/clock-health is a fault/recovery acceptance input, not an assumed-healthy local flag.

Concrete evidence:
- `rust/stock-host/src/service.rs::HostService::clock_health()` computes `offset_ns = now.unix_ns - (anchor.unix_ns + monotonic_elapsed)` and initializes the boot anchor itself from the same local wall clock with `healthy: true`.
- Therefore a host that starts with a stable +10 minute (or -10 minute) wall-clock error and then advances wall+monotonic together yields `offset_ns == 0` forever. `submit_execution_plan()` consequently does **not** block new risk.
- Workspace search found no Windows Time/NTP/authoritative-time offset producer (`w32tm`, NTP client, Windows time-service query, or equivalent) feeding `ClockHealth`; the new code only detects *post-start local steps*.
- The new `service.rs` tests exercise forward/backward jumps **after boot**, not an initially skewed-but-stable wall clock. The staged implementation can therefore pass every current clock test while missing the frozen acceptance.

Required correction under the frozen contract only: do not equate local wall-vs-monotonic self-consistency with NTP/Windows-Time health. Feed an authoritative host-sync verdict/offset into `ClockHealth` (or keep it UNKNOWN/not-ready and fail-close new risk until measured), while retaining monotonic durations and protective/reconcile availability. Add a boot-with-stable-skew fixture proving new risk is blocked until the external clock-health producer is healthy.

Validation this audit: `cargo test -p stock-host --test service` 31/31 PASS; `--test observability` 12/12 PASS; `cargo test -p stock-runtime --test golden_sla --test golden_alert_incident` 57/57 PASS; targeted clippy `-D warnings`, fmt, and staged diff-check PASS. These green tests demonstrate the current coverage gap rather than closing it.

Production runner/live/env/kill untouched; no commit/push; worker dirty/staged changes preserved; no IN-0101+.

## Resolution (Claude lead, 2026-09-23, MAIN `41af5f25`)

Accepted and closed. `stock-host/src/clock_sync.rs` is an RFC 4330 SNTP client (std UDP, explicit refusal codes, rtt-minimum across servers). `ClockHealth` gains an external axis with status `HEALTHY | UNKNOWN | SKEWED | STALE`; `healthy` requires the local projection **and** an external measurement within `skew_budget_ns` and `max_age_ns`. Boot starts `UNKNOWN` and new risk is blocked until a healthy measurement exists; protect/reduce/exit/reconcile/drain/kill stay callable and fencing is untouched. Manifest `clock_sync {servers, timeout_ns, max_rtt_ns, skew_budget_ns [U], max_age_ns}`. Golden `a_stably_skewed_boot_clock_blocks_new_risk_until_external_sync_is_healthy` drives wall and monotonic together (local offset 0) and proves UNKNOWN → SKEWED (+10 min via a loopback SNTP responder) → STALE → HEALTHY; `an_unmeasured_clock_refuses_the_identical_plan_a_measured_one_admits`; process-level `a_hand_started_runtime_reports_unknown_clock_when_no_time_source_answers`. Test fixtures never reach the internet.

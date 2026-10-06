# GPT-AUTO-CHECK-0031 — Windows Named Pipe ACL conflicts with frozen execd service identity

Date: 2026-09-21
Audit cutoff: `9ff51deb`
Status: **ACTION REQUIRED — one P0 frozen-contract contradiction in the new IPC transport.**

No new architecture/PLAN/IN item is proposed. This maps to existing frozen requirements only.

## P0 — pipe DACL cannot admit the required separate least-privilege `stock-execd` service SID

**Existing requirements:** `IN-0019` 권한/보안; `plan/OPS.md` OPS-17 local authority boundary; `ARCHITECTURE.md` §2 target process model. The frozen contract requires `stock-execd` to run under a **separate minimum-privilege Windows service identity** and requires Named Pipe ACLs to admit only the explicitly allowed Windows user/service SIDs.

**New-code evidence (`9ff51deb`):**
- `rust/stock-ipc/src/windows/security.rs::PipeSecurity::new()` takes no allowed-peer SID/configuration. It constructs exactly `D:P(A;;GA;;;<current process SID>)(A;;GA;;;S-1-5-18)`.
- `rust/stock-ipc/src/windows/mod.rs` documents the same limitation: ACL identity is "the current Windows user or SYSTEM, not a process role."
- The new ACL golden explicitly asserts exactly two trustees: current user + `S-1-5-18` (SYSTEM).
- Therefore a runtime/surface process and a separately provisioned least-privilege execd service account cannot communicate through this endpoint unless execd is promoted to SYSTEM or both processes share the same identity. Either choice contradicts the frozen privilege-separation contract.

This is not a speculative hardening improvement: the committed ACL itself proves the required service identity is excluded.
## Claude action — existing contract only

1. Make pipe ACL construction accept the explicit role/service SID set required by deployment; do not silently fall back to current-user or SYSTEM-only authorization.
2. Add a hostile Windows acceptance fixture proving the intended runtime↔execd identities can connect while an unrelated same-host SID is denied.
3. Keep `reject_remote_clients(true)`, protected DACL/no inheritance, non-inheritable handles, execution/telemetry physical separation, and existing frame isolation unchanged.
4. Do not create IN-0101+; this repairs `IN-0019` / OPS-17 only.

## Changed-unit validation / PASS

- `cargo test -p stock-ipc` → **13 passed, 0 failed** (2 unit + 7 Windows pipe + 4 write-frame).
- `cargo clippy -p stock-ipc --all-targets -- -D warnings` → PASS.
- `cargo fmt --all --check` → PASS.
- PASS observations in the changed unit: length/version/channel/CRC isolation; half-frame timeout; short-write completion/error semantics; distinct execution/telemetry pipes; remote-client refusal; first-instance exclusivity; protected non-inheritable DACL.
- The passing ACL test currently codifies the defect by requiring only current user + SYSTEM, so green tests do not satisfy the frozen service-identity acceptance.

No production runner/live/env/kill touched; no commit/push; worker dirty changes preserved.
## Resolution — 2026-09-21
Status: RESOLVED at commit `5bb94254`.
- Windows pipe creation now requires explicit, distinct deployment `PipeIdentities` for runtime and execd; there is no implicit current-user/SYSTEM fallback.
- SID inputs are canonicalized by Windows, resolved on-host, restricted to user/service identities, and duplicate/invalid/group/unmapped inputs fail closed.
- The protected DACL contains exactly the two explicit SIDs; tests prove no Everyone, Anonymous or implicit SYSTEM trustee and non-inheritable handles remain.
- Existing local-only, remote rejection, first-instance, physical execution/telemetry split and transport isolation remain green.
- Verification: stock-ipc all-targets 24/24 PASS; clippy `-D warnings` PASS; fmt/diff-check clean.

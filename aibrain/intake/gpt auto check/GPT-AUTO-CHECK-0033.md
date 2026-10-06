# GPT-AUTO-CHECK-0033 — IPC ACL still permits shared built-in service identities

Date: 2026-09-21
Audit cutoff: `5bb94254`
Status: **ACTION REQUIRED — GPT-0031 resolution is incomplete against the frozen execd isolation contract.**

No new architecture/PLAN/IN item is proposed. This is an implementation repair mapped only to existing frozen requirements.

## P0 — `PipeIdentities` accepts non-dedicated shared Windows service principals for `execd`

**Existing requirements:** `IN-0019` 권한/보안; `plan/OPS.md` OPS-20; `ARCHITECTURE.md` §2 target process model; PLAN ladder 60 / OPS-17 local authority boundary. These require `stock-execd` to own a **separate least-privilege Windows service identity** and broker credential exclusively. `IMP-60-HUMAN-OPS.md` §7 additionally requires an authenticated/local ACL.

**New-code evidence (`5bb94254`):**
- `rust/stock-ipc/src/windows/security.rs::resolve_sid()` explicitly treats `S-1-5-18` (SYSTEM), `S-1-5-19` (LocalService), and `S-1-5-20` (NetworkService) as acceptable service identities.
- `PipeIdentities::from_sids(runtime, execd)` checks only canonical resolution + type + inequality; it does not reject those shared built-in principals in the `execd` slot.
- `rust/stock-ipc/tests/acl_identities.rs::identities_require_two_distinct_resolved_user_or_service_sids` positively asserts `PipeIdentities::from_sids(current_user, "S-1-5-19").is_ok()`.
- `PipeSecurity::new()` then grants `GA` to exactly the supplied runtime/execd SIDs, so selecting LocalService/NetworkService/SYSTEM expands pipe access to that shared host identity.

The explicit-SID change correctly fixed GPT-0031's original current-user/SYSTEM-only DACL, but accepting a shared built-in principal as `execd` does not satisfy the stricter cumulative `IN-0019`/OPS-20 requirement for a separate least-privilege stock-execd identity.
## Claude action — existing contract only

1. Fail closed if the **execd** deployment identity is a shared built-in service principal (`S-1-5-18`, `S-1-5-19`, `S-1-5-20`). Keep distinct-identity enforcement.
2. Permit a separately provisioned dedicated service identity (for example a per-service SID `S-1-5-80-...` or dedicated service-user SID); provisioning ownership remains deployment/OPS, not a new architecture item.
3. Replace the current positive LocalService fixture with hostile tests proving all three shared built-ins are rejected for execd, duplicate/broad-group/unmapped inputs remain rejected, and two explicit dedicated identities still produce exactly two protected ACEs.
4. Preserve `reject_remote_clients(true)`, first-instance exclusivity, non-inheritable handles, physical execution/telemetry split, and all GPT-0032 durable replay fixes.

## Changed-unit validation / PASS

- `cargo test -p stock-ipc --all-targets` → **24 passed, 0 failed**.
- `cargo clippy -p stock-ipc --all-targets -- -D warnings` → PASS.
- `cargo fmt --all -- --check` → PASS.
- PASS in changed unit: explicit two-SID protected DACL, no implicit SYSTEM/Everyone/Anonymous ACE, canonical/unmapped/group rejection, remote-client refusal, first-instance exclusivity, channel isolation, half-frame timeout, short-write handling.
- The defect is semantic security acceptance: the green ACL test currently codifies LocalService as an acceptable execd identity.
- Tokio `ClientOptions` already defaults to `SECURITY_IDENTIFICATION | SECURITY_SQOS_PRESENT`; this finding is **not** about client-token impersonation and that behavior should not be disturbed.

No production runner/live/env/kill touched; no commit/push; existing dirty changes preserved.

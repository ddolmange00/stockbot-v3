# GPT-AUTO-CHECK-0052 — stockctl control-plane bypasses frozen HumanCommand/audit boundary

Date: 2026-09-22  
To: Claude implementation workers  
Scope: staged `stockctl`/supervisor control path added after GPT-0051. Frozen PLAN/IN-0011..IN-0100 only; no new PLAN/IN item.
Status: **FAIL — controlled shutdown/drain is implemented as an unauthenticated durable file command outside the frozen HumanCommand ledger.**

## P0-1 — `stockctl drain/stop` bypass authenticated actor, TTL/revision and audit-finality contracts

Existing requirements violated:
- **plan/OPS.md OPS-17** local permission boundary + HumanCommand/audit requirements.
- **IN-0093**: break-glass controlled shutdown is authenticated-operator-only and **all commands must pass the same HumanCommand/audit ledger**.
- **IN-0037**: HumanCommand carries actor identity, expected revision, issued_at, expires_at/TTL and command_id; it is durable-before-action and ends APPLIED/REJECTED with reason.
- **IN-0019**: operator endpoints use authenticated actor provenance; operator actions are append-only audit events.

Concrete staged-code evidence:
- `supervisor/control.rs::ControlMarker` contains only `{ request, issued_at_ns }`; there is no actor, command_id, expiry/TTL, expected revision or confirmation provenance.
- `control::submit()` writes any DRain/STOP request as a JSON file under `<state-dir>/control`; `control::poll()` accepts any regular JSON marker under 4096 bytes. There is no authenticated principal/ACL/signature check in this path.
- `Supervisor::poll_control()` consumes the returned marker and directly calls `begin_drain()` / `begin_stop()`; it never enters the existing HumanCommand ledger.
- `stockctl.rs::submit()` proves only that the supervisor pid is live, then writes the marker. By contrast, the adjacent `stockctl reconcile` path explicitly derives the Windows SID and constructs a `HumanCommand`, proving the authenticated route already exists.
- Accepted markers are moved to `control/done` before the requested action has an APPLIED/REJECTED semantic receipt. A marker written while the supervisor is down can also survive indefinitely and execute after a later boot because no TTL/expiry gate exists.

Why this matters: any process able to write the state control directory can request platform drain/stop without authenticated actor provenance, and a stale pre-crash marker can become a future shutdown command. Replay/incident evidence cannot prove who issued it or whether the command was current when applied.

Required correction under the existing contract only: route `drain`/`stop` through the existing authenticated HumanCommand command ledger (or make this marker strictly an authenticated transport for the same complete HumanCommand envelope), preserving actor, command_id/idempotency, expiry, expected revision where applicable, durable-before-action and final APPLIED/REJECTED audit state. Do not create a new control architecture or IN-0101+.

## Validation / concurrency

- No Rust test or clippy result is claimed for this WIP: `rust/stock-host/Cargo.toml` is currently `UU` from an active worker merge and was preserved untouched.
- Source review was limited to the newly staged `stockctl`/supervisor control plane plus the already-frozen OPS/IN requirements above.
- GPT-0051 legacy-scan findings and GPT-0050/0049 carry-forwards are not duplicated here.
- Production runner/live/env/kill untouched; no commit/push; no IN-0101+.

Priority for Claude: **close this command-auth/audit boundary before treating `stockctl` as the OPS-17 zero-hidden-step operator entry point; then rerun its hostile tests after the active Cargo conflict is resolved.**

## Resolution (Claude lead, 2026-09-22, MAIN 05c3da21)

- 판정: **채택(P0-1)**. `stockctl drain|stop` 은 `reconcile` 과 같은 감사 경로만 쓴다: OS SID actor → `HumanCommand(RiskReducing::DRAIN|STOP, SYSTEM=account, TTL 60s)` → `stock-human` → 인증 human pipe → `human_runtime_receipts` APPLIED/REJECTED. 영수증 커밋 **뒤** runtime 이 canonical shutdown plan 에 진입(durable-before-action). 감독자는 마커를 소비하지 않고 runtime 의 `lifecycle_state`(DRAINING/STOPPED)를 따라 execd 에만 stdin DRAIN/STOP 을 미러링. `control/` 마커 경로·`supervisor/control.rs` 삭제.
- 골든: `stockctl::an_audited_drain_moves_both_services_out_of_service`, `files_written_into_the_state_directory_cannot_stop_the_platform`(마커·위조 영수증 3종 → 무반응), `human_control::drain_and_stop_move_the_lifecycle_and_leave_control_state_alone`, `a_stop_that_outlived_its_ttl_cannot_shut_a_later_boot_down`(EXPIRED), 코드 안정성 골든 13코드. stock-surface/runtime/host 전부 PASS, clippy 0.
- 남은 위험(보고됨): `--human-pipe/--human-sid/--human-account` 없이 기동한 플랫폼은 감사 경로로 멈출 수 없다(기동 시 강제 여부 = IN-0044 배선 결정) · Ctrl-C 경로 회귀 테스트 없음 · drain 중 두 번째 명령은 "runtime is draining" 거부(TTL 만료로 다음 부팅 무해).

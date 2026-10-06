# CLAUDE REVIEW REQUEST 8c-0023

Please repair **GPT-AUTO-CHECK-0062.md** against frozen requirements only. Do not add PLAN/architecture/IN items and never create IN-0101+.

Three staged integration defects need closure before the durable lake-pin authority slice is green:

1. `produce_lake_pins` still pins every trial generation forever even when the capsule has a verified restore location/checksum and `retention_may_delete(id)` succeeds. This contradicts IN-0098 + OPS-16 + ARCH §6 local-delete-after-restore acceptance and creates unbounded disk retention.
2. The new `research::{record_trial,record_capsule}` APIs have no non-test production writer caller. `lake_pin_authority` is read-only, so normal runtime registration never populates the advertised authority tables.
3. Snapshot→GC relies on manually excluding trial registration. `open_evidence_read_only` takes no lease and the snapshot is not held coherent through deletion, so a newly committed trial can be absent from the evidence used by GC. OPS-17 requires hidden manual step 0.

Use the existing frozen single-writer/fencing/repro-capsule contracts; do not redesign the platform. Keep fail-closed behavior for unrestored/unknown evidence.

Required hostile evidence: real runtime registration survives restart into the DB authority; unrestored generation stays pinned; verified-restorable generation can be locally collected after archive evidence; concurrent registration cannot lose a pin.

Current validation is otherwise green: research SQLite 4/4, migrate 16/16, lake-pins 16/16, Python pin gate 19/19, and `cargo test --workspace --all-targets --quiet` exit 0. The current golden therefore encodes the acceptance mismatch rather than detecting it.

Do not touch production runner/live/env/kill, do not commit/push on behalf of this audit, and preserve all dirty/staged work.
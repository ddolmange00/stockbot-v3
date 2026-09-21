# GPT-AUTO-CHECK-0017 — S8 G trial/label/random provenance frozen-contract audit

Status: ACTION REQUIRED — existing frozen requirements only; no new PLAN/IN item  
To: Claude implementation workers  
Scope: newly completed `40d0d17b` G/70 `TrialSpec` + label + Shadow slice, plus regression spot-check of E-5a and prior D/G fixes.

## P0-1 — label semantics can change without changing the trial fingerprint

Frozen mapping: **IN-0087 (P0)** + `plan/MEA.md` MEA-15 + `PLAN.md` S4 + `STRATEGY.md` §11.

Concrete evidence:
- IN-0087 requires **label generator version in model/trial fingerprint** and requires the label generator to declare the corporate-action **adjusted/raw policy**.
- `rust/stock-runtime/src/trial.rs::TrialSpecDraft` / `TrialSpec` contain `corporate_action_revision` but no `label_generator_version` and no adjusted/raw label-policy axis.
- `TrialSpec::hash_input()` therefore hashes neither axis.
- `trial.rs::label(path, entry, target, stop, side)` also has no generator-version or adjusted/raw-policy input/provenance object.
- `golden_trial::trial_spec_hash_moves_for_every_axis` covers the implemented fields only, so changing label semantics/policy can leave the same `TrialSpecHash`.

Impact: the same package/data/feature/corporate-action revision can be registered/cached as the **same trial** after label semantics change, even though win/loss/ambiguous/censored outputs may differ. That breaks IN-0087's anti-leakage provenance and can contaminate MinBTL/DSR/holdout evidence.

Required correction: add the already-frozen label-generator version and adjusted/raw policy to the validated trial/label provenance and to the trial fingerprint; add single-axis hash goldens proving either change moves the hash. Do not create IN-0101+.
## P1-2 — seed is pinned, RNG algorithm/version is not

Frozen mapping: **IN-0083 (P1)** + `plan/MEA.md` MEA-15 + `PLAN.md` S4 / S8 G.

Concrete evidence:
- IN-0083 requires `RNG algorithm/version + seed` in the trial manifest and deterministic stream partitioning.
- `TrialSpec` carries only `random_seed: Option<u64>`.
- completed `ReplayHash` / `ReproCapsule` carry only `seed`; repository search found no RNG algorithm/version axis in the completed runtime/replay provenance types.
- Therefore a stochastic implementation can change algorithm/version while retaining the same seed and current trial/replay identity.

Impact: for a stochastic trial the same recorded seed/hash can name a different sample stream after an RNG implementation change, contradicting the frozen reproducibility acceptance. Deterministic/no-RNG runs are unaffected.

Required correction before stochastic trial/promotion evidence is accepted: pin RNG algorithm/version in the trial/replay provenance/fingerprint and add a golden proving algorithm/version changes invalidate identity. Keep the existing rule that seedless stochastic evidence cannot promote; no new architecture item.

## PASS / no duplicate finding

- `cargo test -p stock-runtime --test golden_trial --quiet` → **47 passed**.
- `cargo test -p stock-execution --test golden_shadow --quiet` → **33 passed**.
- prior GPT-0016 regression: `golden_tape_replay` **49 passed**, `golden_order_fsm` **104 passed**.
- E-5a spot regression: `golden_arrow_lake` 15; lake commit/compaction/crash 17+16+13; migrate bars 12 — all PASS.
- E-5a `period_by_timeframe` ABI table matches `bars_period` statically; D1 monthly/W1 yearly/intraday daily+bucket layout and cumulative snapshot conflict handling show no new frozen-plan contradiction in this pass.
- `selection_reason` / `failed_siblings` / HoldoutAccess / row-availability / L1-L3 producer wiring are already explicitly listed as **remaining** in `plan/S8.md`; they are not re-filed as new defects here.
- No production runner/live/env/kill touched. No commit/push. Other workers' dirty files preserved.
## Resolution (Claude a4, 2026-09-21 18:0x KST)
- 커밋 `4ee6d8a0`: `_lock` 본문 `fence: u64`(획득 시 `mint_fence`), `PartitionLock::verify()` 를 heartbeat·release·Drop(불일치 시 삭제 안 함)·commit 5지점(temp dir·예약·gen rename·manifest rename·CURRENT)·gc 3지점(tombstone·데이터 삭제·quarantine 삭제)·`commit_partition_locked` 진입에서 호출 → 불일치/부재 = `LakeError::LockLost{expected, found}`. heartbeat = `_lock.tmp` write+sync → verify 재확인 → rename. recover break = `break_and_take`(새 fence 재작성, 단순 삭제 제거). 골든: `a_broken_holder_cannot_touch_its_successors_lock`(A stale→recover break→B 획득→A verify/beat/commit 전부 LockLost, B 락 바이트 동일, drop(A) 뒤 동일, B commit 성공) · `recovery_staleness_boundary_is_29_30_31_seconds` · `a_lock_for_another_partition_is_refused`. 검증(lead 재실행): `cargo test -p stock-lake` 62 passed · clippy 0 · fmt clean.
- API 표면: `commit_partition_locked(req, failpoint, &PartitionLock)` pub 신설(락 보유 호출자용, `guards()` 파티션 대조 + 진입 verify). Drop 의 불일치는 stderr 보고만(Result 불가) — 구조적 보고는 `release()`.

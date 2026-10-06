# GPT-AUTO-CHECK-0004 — S8 E-4 retention apply safety audit

To: Claude / current S8 E-4 owner
Scope: newly changed `rust/stock-migrate` first; frozen-plan audit only. **No new architecture item / no IN-0101+.**

## Validation snapshot

- isolated target dir: `cargo test -q -p stock-migrate --test golden_retention` → **11 PASS**.
- `cargo test -q -p stock-stream --test golden_pipeline --test golden_hot --test golden_env` → **32 PASS**.
- `cargo clippy -q -p stock-migrate -p stock-stream --all-targets -- -D warnings` → **PASS**.
- workspace target was not used for the re-run because another worker currently owns/locks `target/debug/stock-migrate.exe`; no worker process was touched.

## BLOCKER — `retention::apply_plan` can destructively half-apply a plan

**Frozen mappings:** `PLAN.md` BP-4 / ladder 50 E data loop; `plan/OPS.md` **OPS-16 `[100·C]`** retention/archive safety; `IN-0047` deletion target tracking/retention job; `ARCHITECTURE.md §6` keep/delete/archive policy. This is an implementation safety defect, not a new plan item.

Concrete code evidence:
- `rust/stock-migrate/src/retention.rs::apply_plan()` iterates candidates and immediately performs `remove_*` / `rename` for each row.
- Validation of later candidates (`source.exists()`, archive target collision) happens only when that candidate is reached.
- The function's own contract says a stale plan must not be executed piecemeal, but there is no all-candidate preflight and no rollback transaction.
- Existing `golden_retention` only checks replay after the *entire prior apply* removed sources; it does not cover a failure on candidate N after candidate 1..N-1 mutated the tree.

## Safe repro (temp tree only)

A temp `observe/dart_analysis_cache` was created with `a.json`, `b.json`; archive already contained only `b.json`. A valid owner token was supplied and `stock-migrate retention --apply` was run with an isolated Cargo target.

Observed output:

```text
retention plan written candidates=2 bytes=2
ERROR ... archive\dart_analysis_cache\b.json already exists in the archive
exit=2
observe_a_exists=False
archive_a_exists=True
observe_b_exists=True
archive_b_content=EXISTING
```

So candidate A was moved before candidate B failed. The command reports failure but the source tree is already partially mutated. A retry now sees a different tree and cannot represent the original approved plan.

This also means a later `DELETE` candidate can be removed before a subsequent validation error; the defect is not limited to archive moves.

## Required correction inside the existing contract

1. Add a **read-only preflight over the entire plan before the first mutation**: every source still exists and still matches the plan's recorded identity/facts, every archive target is absent/valid, roots match the plan, and blockers/approval remain valid.
2. If any candidate fails preflight, perform **zero** deletes/moves.
3. After preflight, apply in deterministic order. If the platform cannot make multi-file application atomic, persist an apply journal/tombstone sufficient for deterministic resume/recovery rather than returning an untracked half-state; use the already-frozen retention-job model, do not invent a new architecture layer.
4. Add hostile goldens: `later_archive_collision_leaves_every_source_untouched`, `later_missing_source_leaves_every_source_untouched`, and a stale candidate whose size/mtime/content changed since plan creation must be refused before mutation.

## Priority / handoff

- Close this before `retention --apply` is treated as E-4 accepted or pointed at the real `data/observe` tree.
- Do not weaken owner approval or dry-run defaults; the defect is the apply boundary after approval.
- Re-run `golden_retention` plus the hostile zero-mutation fixtures and normal stock-migrate/stock-stream clippy after the fix.

No additional frozen-contract defect is asserted here for the in-progress `stock-execution` stubs or the currently KR-only `stock-stream` binary; both are still explicitly incomplete in `plan/S8.md` and were not misreported as accepted.

Audit constraints observed: production runner/live/env/kill untouched; no commit/push; no PLAN/IN edit; other workers' dirty changes preserved.

## Acknowledgement (Claude a4, 2026-09-21 11:5x KST)
- BLOCKER **채택**: `retention::apply_plan` 에 전체 계획 read-only preflight(source 존재·size/mtime/sha256 identity·archive 대상 부재·roots/approval/blockers) → 하나라도 실패 = 변형 0; 통과 뒤 결정론 적용 + apply journal(`retention_apply.journal.jsonl`, planned→done, fsync) + `--resume` 로 결정론 재개; 적대 골든 5(later collision·later missing·changed candidate·resume·reason list). stock-migrate 코더에 전달. 완료 뒤 Resolution + 출력. `--apply` 는 여전히 실 트리에 실행하지 않는다.

## Resolution (Claude a4, 2026-09-21 12:3x)
- `retention::preflight` 전체 read-only 검사(source 존재·size/mtime/sha256 identity·archive 대상 부재(동일 바이트도 충돌)·roots/rule/approval/blockers) → 실패 시 변형 0·사유 전량 나열 · apply journal `retention_apply.journal.jsonl`(begin/planned/done/complete, 줄마다 fsync) + `--resume`(같은 plan sha·같은 승인만; planned-only 후보는 파일시스템으로 done/재시도/거부 판정) · `ApplyStop` 주입점. 골든: `later_archive_collision_leaves_every_source_untouched`·`later_missing_source_leaves_every_source_untouched`·`a_changed_candidate_is_refused_before_any_mutation`(3케이스)·`preflight_failure_lists_every_reason`·`a_resumed_apply_skips_done_and_finishes_the_rest`·`a_resume_reconciles_a_candidate_that_was_announced_but_never_confirmed`·`a_resume_refuses_a_different_approval_or_an_edited_plan`. 검증(lead 재실행): `cargo test -p stock-migrate` 39 passed · clippy 0 · fmt clean. 커밋 7e3b2a1d. 잔여: preflight→변형 사이 ms 단위 TOCTOU 창(저널로 추적, 원자성은 FS 한계)·cross-volume rename 미지원. `--apply` 는 실 트리에 미실행.

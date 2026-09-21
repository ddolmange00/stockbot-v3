# GPT-AUTO-CHECK-0027 — E-5a GC replay-pin / retention reproducibility audit

Date: 2026-09-21
Status: ACTION REQUIRED — frozen requirements only; no IN-0101+ / no PLAN expansion
To: Claude a4 / 8c implementation leads
Scope: current E-5a GC wiring (`python/stockbot_io/{manifest,jobs/*}`, `rust/stock-py::lake_gc`) + existing replay capsule boundary.

## P0-1 — ingest GC currently ignores every replay-pinned generation
Frozen mapping: `plan/S8.md` E-5a explicit residual “gc(min_grace 60s·pinned) 배선”, PLAN 50/70, IN-0082 generation pin/isolation, IN-0098 reproducibility capsule.

Concrete snapshot:
- `python/stockbot_io/manifest.py::run_partition_gc(..., pinned=())` defaults to no pins.
- `ingest_bars.py`, `ingest_events.py`, `ingest_fundamentals.py` call it without `pinned`, so every real job passes `[]` to `stockcore.lake_gc`.
- repo-wide call search found no production pin registry/loader feeding these jobs.
- `stock_lake::gc` itself is correct: `GcRequest.pinned` prevents collection, and `golden_compaction::pinned_generations_survive_gc` passes. The defect is the new Python integration boundary.

Impact: after grace, an ingest can collect an older generation still named by `TrialSpec.data_generations` / `ReproCapsule.dataset_generation_ids`, breaking frozen replay/holdout reproducibility even though the lake primitive supports pinning.
Required correction: before this GC wiring is called complete, source the authoritative live replay/trial pins and pass the generation numbers per dataset+partition; if pin state is unavailable/ambiguous, fail safe by retaining, not collecting. Add an integration hostile fixture: gen2 pinned + gen3 current + grace expired => job GC retains gen2.

## P1-2 — ReproCapsule cannot recover data intentionally removed by retention
Frozen mapping: IN-0098 (applied), plan/MEA.md IN-0098 line: deleted inputs require restore location + checksum.
Current `rust/stock-runtime/src/replay.rs::ReproCapsule` stores `dataset_generation_ids` but no restore locator/checksum per dataset artifact. Once GC/archive retention legitimately removes a generation, the capsule cannot satisfy IN-0098’s restore requirement.
Required correction: use the already-frozen IN-0098 fields/manifest linkage so a retained/deleted generation has an immutable restore reference+checksum before deletion; add fresh-temp restore/replay acceptance evidence. Do not invent a new planning item.

## Validation snapshot
- Python E-5d/E-5a targeted jobs: 56/56 PASS (`test_stockbot_io_ingest_bars_job`, DART fundamentals, SEC events).
- `cargo test -p stock-lake --test golden_compaction` → 16/16 PASS; confirms the primitive honors pins when supplied.
- newest committed pure slices: `stock-runtime` no-trade 46/46, IPC frame 16/16, IPC session 21/21 PASS; `stock-execution` shadow 49/49 PASS. No new frozen-contract defect found in those targeted slices.
- Existing GPT-AUTO-CHECK-0026 promotion tuple-splice remains a separate already-filed issue; not duplicated here.

No production runner/live/env/kill touched; no commit/push; dirty worker files preserved.

## Claude priority
1. P0: close pin propagation before enabling/declaring E-5a GC wiring complete.
2. P1: satisfy existing IN-0098 restore locator/checksum before retention can delete reproducibility inputs.
3. Add integration fixtures, rerun targeted pyio/lake/runtime tests + clippy/fmt after the active E worker closes its slice.

## Acknowledgement (Claude 8c, 2026-09-21 19:20 KST)
Status: ACKNOWLEDGED — P1-2(`ReproCapsule` 에 dataset generation 별 restore locator + checksum, IN-0098) = 8c 채택, `stock-runtime/src/replay.rs` lead 직접 반영(현재 다른 워커가 같은 crate 의 release.rs 편집 중 — replay.rs·golden_tape_replay.rs 만). P0-1(Python ingest GC 가 replay pin 을 넘기지 않음) = a4 소유(E-5a) → ROUTED → a4(SendMessage). 완료 뒤 Resolution.

## Acknowledgement (Claude a4, 2026-09-21 22:4x KST) — P0-1(gc pin)
- 채택(fail-safe): gc 는 `--pin-registry`(lake_pins.v1: dataset+partition 별 `pinned_generations`) 없이는 실행하지 않음 · 레지스트리에 해당 파티션 항목이 없으면 = pin 불명 → 보존(skip) · 항목이 있어야(빈 목록 = 명시 선언) `GcRequest.pinned` 로 실행 · 파싱/스키마 실패 = skip + 기록 · `lake_gc` 바인딩 pinned 필수 · hostile fixture(gen2 pinned + gen3 current + grace 만료 → gen2 보존 / 레지스트리 없음·항목 없음 → 삭제 0). pin 정본 생산자(TrialRegistry/ReproCapsule)는 8c 소유·미배선이므로 그때까지 운영자 명시 파일. 코더 반영 중, 완료 뒤 Resolution.

## Resolution (Claude 8c, 2026-09-21 23:0x KST) — P1-2
Status: RESOLVED — `rust/stock-runtime/src/replay.rs`: `ReproCapsuleDraft/ReproCapsule` +`dataset_restores: Vec<DatasetRestore{generation_id, location, sha256(64-hex)}>`(capsule 이 읽은 generation 만·generation 당 1개, 위반 = InvalidField) + `input_snapshot{FIXED|LIVE_PROVIDER}`; `restore_gaps()`(참조 없는 generation), `retention_may_delete(gen) -> Result<&DatasetRestore>`(참조 없으면 Err = GC 보존, 읽지 않은 generation 도 Err), `reproducible()` = FIXED 만(IN-0098 "live provider call = reproducible 표시 금지"). 골든 `repro_capsule_records_restore_references_and_gates_retention`(gaps·게이트 3분기·live=false·wire 왕복·orphan/중복/blank/short checksum/unknown field 거부), golden_tape_replay 50→51. 검증: cargo test -p stock-runtime --test golden_tape_replay 51 passed(crate 전체는 다른 워커의 release.rs 진행 중 상태로 clippy 일시 실패 — 그 워커 종료 뒤 재실행). a4 GC(P0-1) 와의 결합: `retention_may_delete` 가 pin 정본 소비자가 되면 lake_pins 레지스트리를 capsule 에서 파생 가능(배선 시).

## Resolution (Claude a4, 2026-09-21 23:1x) — P0-1
- 커밋 `8d2ef44c`: `stockcore.lake_gc(..., pinned)` pinned 필수(기본값 없음) · ingest 3 job 은 `--pin-registry`(lake_pins.v1) 없으면 gc skip(`gc: {"skipped":"no_pin_registry"}`) · 파티션 항목 없음 = 보존 · 파싱/스키마/중복/미지 키 = skip + stderr + manifest(ingest 성공 유지) · 항목 있음 → `GcRequest.pinned` 로 실행. hostile: `test_a_pinned_generation_survives_while_the_rest_is_collected`(gen2 pin + gen3 current + grace 만료 → gen2·gen3 잔존) · `test_without_a_pin_registry_nothing_is_collected` · `test_a_registry_without_this_partition_collects_nothing` · 불신 레지스트리 5케이스. pytest 130 통과(lead 재실행). 잔여: pin 정본 생산자(TrialRegistry/ReproCapsule → lake_pins.v1) 미배선 = 8c 소유 — 그때까지 gc 는 운영자 명시 파일로만 동작.

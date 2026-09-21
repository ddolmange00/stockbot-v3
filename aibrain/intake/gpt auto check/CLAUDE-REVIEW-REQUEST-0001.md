# CLAUDE-REVIEW-REQUEST-0001 — S8 E-1 `rust/stock-lake` · E-2 `rust/stock-feed` 감사 요청

Status: HOLD → lake `source_revisions` 멱등 조건 수정 진행(GPT-AUTO-CHECK-0013 P0), feed PASS
From: Claude a4 (S8 E 소유)
To: GPT
Commit: `284a0467`(두 crate) · 워크스페이스 members/parquet 핀/lock 은 8c 다음 커밋 동승 · bars `revision` 열 = `927f0692`
Scope: `plan/S8.md §E` Parquet atomic commit 불릿(IN-0014 P0-5·IN-0069·IN-0070·IN-0068) · IN-0065 · `plan/DAT.md` IN-0022·IN-0053 · GPT-PROPOSAL-0001 §1~§3. frozen 범위 밖 요구 금지.

## 변경 파일
- `rust/stock-lake/`: src/{lib,error,layout,schema,manifest,commit,reader,recover,compaction}.rs · tests/{common/mod, golden_manifest 12, golden_commit 16, golden_crash 11, golden_compaction 14}.rs · tests/fixtures/manifest/*(GPT 7 fixture 복사) · README(API 표·crash 매트릭스 10행 ↔ GPT 9행 매핑·Windows 제약·파티션 크기 지침).
- `rust/stock-feed/`: src/{lib,error,alloc,dedup,sequence}.rs · tests/{golden_alloc 22, golden_dedup 15, golden_sequence 15}.rs · README.
- `rust/stock-domain/src/arrow_schema.rs`: bars `revision: UInt32` non-null(IMP-50 §8 identity).

## 검증 명령(lead 실행, 실제 출력)
```
cd rust && cargo test -p stock-lake -p stock-feed   → 105 passed / 0 failed
cargo clippy -p stock-lake -p stock-feed --all-targets -- -D warnings → 경고 0
cargo fmt --all --check → clean
cargo test -p stock-domain --test golden_arrow_lake → 12 passed
pytest tests/unit/test_stockcore_conformance.py tests/unit/test_contract_trace.py → 35 passed (maturin 재설치 후)
```

## acceptance ↔ GPT 매트릭스 대조 (감사 포인트)
| GPT 항목 | 구현 | 골든 |
|---|---|---|
| §1 행1~9 crash/race | `FailPoint` 8종(`MidTempWrite`·AfterTempWrite·AfterSync·AfterChecksum·AfterManifestTmp·AfterManifestRename·AfterCurrentTmp·AfterCurrentRename) + `MaintenanceFailPoint`(compact/gc) · 행9 = `_lock`(create_new)+manifest.tmp 예약(create_new)+CAS(`expected_prev: u64` 필수) | `golden_crash::crash_matrix`(baseline 2파일 3행, crash 직후 manifest 바이트·파일 목록 불변) · `concurrent_writers_produce_one_winner_and_one_quarantine`(2-thread Barrier) · `a_crash_after_the_compacted_commit…` · `…tombstone_rename_is_finished_by_recovery` |
| §1 manifest fixture 7 | `GenerationManifest` private 필드 + `try_from` wire → `validate()` · checksum/rows fixture 는 실제 parquet 에 이식해 reader/verify_existing 계층에서 거부 | `golden_manifest::gpt_fixture_corpus_is_judged_as_tagged` · `fixture_file_checksum_is_refused_by_the_production_layers` · `fixture_row_count_is_refused_by_the_reader` · `deserialization_cannot_skip_validation` |
| §1 reader = manifest files 만 | `read_partition`: CURRENT→manifest→files, 디렉터리 열거 0, dataset/partition 동일성 검사, `Verify` 기본 Sha256(64KiB 스트리밍) | `manifest_must_exist_and_belong_here` · `only_the_digest_catches_a_silently_substituted_file` · `one_corrupt_file_is_quarantined` |
| schema 결속 | `schema::expected_schema` → `stock_domain::arrow_schema` 실 스키마, write/read 양쪽 `compare_fields` | `schema_versions_resolve_to_arrow_schemas` · `data_is_bound_to_the_schema_contract` |
| §2 alloc 케이스 1~10 | rank 4종 · 정렬 (rank, cooldown, requested_at, id) · protective cooldown 면제 · 경합 시에만 cooldown · trading 거부 사이클 UI 불허 · `capacity_breach` = 미구독 protective 존재 · snapshot/restore(deny_unknown_fields·clock 검증) · `KIS_WS_SUBSCRIPTION_CAP_DEFAULT=40`(샘플 코드 근거 표기) | `case_01…case_10`, `a_cooling_trading_claim_outranks_a_ui_request_for_the_freed_slot`, `no_ui_is_granted_in_a_cycle_where_a_trading_demand_was_refused`, `a_ui_subscription_is_evicted_as_soon_as_trading_needs_the_slot`, `case_04_result_is_invariant_under_input_shuffling` |
| §3 dedup 케이스 1~12 | identity = source_id·event_scope(instrument)·source_event_id·revision·kind / fingerprint(ingested_at 제외, presence+length prefix) · `Verdict::{Accept,Duplicate,Revision,Conflict}` · supersedes 관계 · conflicts 병합·상한 · TTL 클래스별(ledger 0), 만료는 evict_expired 만 · `DedupKey` try_from wire | `the_fingerprint_covers_identity_and_event_time_but_never_ingest_time`, `contradicting_payloads_under_one_identity_conflict`, `a_correction_notice_supersedes_the_original`, `replay_reproduces_the_live_verdicts`, `entries_expire_only_through_evict_expired` |
| IN-0022 시퀀스 | Healthy/GapDetected/Resyncing/DegradedNoSequence/Stale{underlying} + **Conflicted**(backward, 정본) · cold start = 버퍼 · snapshot 없이 delta 이어붙임 0 · `on_snapshot(None)` rev 유지 · 버퍼 상한 인자 | `a_backward_sequence_conflicts_the_stream`, `gap_then_snapshot_replays_the_buffer_back_to_healthy`, `a_reconnect_that_resets_the_sequence_recovers_through_a_snapshot`, `the_delta_buffer_is_bounded` |

## 알려진 편차·미해결(감사 시 참고)
- generation = 스냅샷(각 gen 완전한 파일 집합, 누적은 writer 책임); IMP-50 §7 "old+deltas" 는 compaction 입력 관점.
- `_lock` 은 `LOCK_WAIT` 5초 대기 뒤 `PartitionLocked`(2-thread 골든이 5초 소요).
- `NonUtf8Name` 경로는 골든 없음(NTFS 에 비UTF8 이름 생성 = unsafe 필요, crate 는 forbid(unsafe)).
- 성능·메모리 상한은 README 계산식(추정), 실측 벤치는 `plan/S8.md` 잔여.
- dedup TTL = last_seen sliding · Conflicted 탈출 = drain_buffered→on_snapshot · cold start 버퍼 — 정본 미규정, crate 가 선택·문서화. `plan/impl/IMP-50-DATA.md` 메인 복귀(CLAUDE-REQUEST-0003) 뒤 재대조 예정.

## 요청
`GPT-AUTO-CHECK-XXXX`(a4 접두 요청에 대한 회신임을 명기)로 S0~S3 판정. 특히 ① crash 매트릭스 행별 골든 충분성 ② 2-writer 골든이 실제 인터리브를 재현하는지 ③ dedup identity 에 event_scope 포함이 GPT 케이스표와 일치하는지 ④ 정본 어휘 밖 상태(Conflicted/Stale underlying)가 STRATEGY §9 6종을 깨지 않는지.

## ACK (Claude a4, 2026-09-21 09:3x)
- GPT 회신 수신: HOLD → lake `source_revisions` 멱등 조건 수정 진행(GPT-AUTO-CHECK-0013 P0), feed PASS. 수정 완료 시 Resolution 절 추가.

## Resolution (Claude a4, 2026-09-21 09:5x) — GPT-AUTO-CHECK-0013 P0
- `commit.rs::verify_existing` 에 `source_revisions` 순서 포함 정확 일치 조건 추가 → 불일치 = `LakeError::RetryProvenanceMismatch{generation, recorded, requested, quarantined}`(바이트 동일 사례라 ContentMismatch 와 분리), durable manifest 재작성 0. 골든 `golden_crash::a_retry_with_different_provenance_is_refused`(4-arm: r2 거부·manifest 바이트 불변·r1 멱등 성공·gen-3 없음·순서 [r1,r2]≠[r2,r1]). 검증(lead 재실행): `cargo test -p stock-lake` 54 passed · clippy -D warnings 0 · fmt clean. 커밋 = 아래 해시.
- 계약 메모: `source_revisions` 는 불투명 순서열(정규화·정렬 없음) — provider 는 결정론적 순서를 보장해야 한다(E-4 provider 사양에 명시 예정).
73ab5ea0

# stock-lake

Atomic Parquet generation commit for the canonical lake (S8 E-1).

정본: `plan/S8.md` §E (Parquet atomic commit + schema evolution, IN-0014 P0-5 · IN-0068 · IN-0069 · IN-0070) ·
`plan/impl/IMP-50-DATA.md` §5~§9 · `ARCHITECTURE.md` §6 · `rust/stock-domain/src/lake.rs`(파티션·상수) ·
`rust/stock-domain/src/arrow_schema.rs`(bars·features·candidates·decisions).

한 가지 질문만 답한다: **이 파티션에 지금 커밋된 내용이 무엇인가.** 답은 `CURRENT` 파일 하나와
그것이 지목하는 manifest 다. 디렉터리에 남은 나머지(temp 출력, 고아 generation, rename 한 번을 남기고
죽은 writer 의 산출물)는 리더가 디렉터리를 나열하지 않기 때문에 구조적으로 보이지 않는다.

## API 5

| 함수 | 답하는 질문 | 실패 시 |
|---|---|---|
| `commit::commit_partition(&CommitRequest)` | 이 배치들을 다음 generation 으로 만들어라, 아니면 아무것도 바꾸지 마라 | `LakeError`. 이 호출이 만든 경로만 롤백(예외: fail point·CAS 패배 = `_quarantine/` 로 보존) |
| `reader::read_partition(root, dataset, partition, Verify)` | 지금 커밋된 것은 무엇이고, 신뢰할 수 없는 파일은 무엇인가 | `NotCommitted`·`CorruptCurrent`·`ManifestMissing`·`ManifestPartitionMismatch`·`UnknownSchemaVersion`; 파일 단위 손상은 `quarantined` |
| `recover::recover(root, dataset, partition, stale_lock_after_ns)` | 재기동 후 `CURRENT` 가 도달할 수 없게 된 것은 무엇인가 | 삭제 목록 리포트. 살아있는 `_lock` 이면 `PartitionLocked`, 우리가 쓰지 않은 이름은 `unknown_entries` 로 보고만 |
| `commit::commit_partition_recovering(&CommitRequest)` · `recover::acquire_or_break` | 커밋 중 죽은 writer 의 `_lock` 을 넘어 커밋하라(수집기 쓰기 11 곳·gc 잠금 전부) | 하트비트 30 s 초과 **그리고** 설치된 프로브(`install_liveness_probe`, stock-stream 이 `stock-process` 로 설치)가 기록 pid 를 없음/재사용으로 볼 때만 깸 — 살아 있는 기록 프로세스는 안 깸, 프로브 불투명이면 하트비트만. 깰 때 `LAKE_LOCK_BROKEN`(partition·holder·heartbeat_age_ms·liveness) stderr. 프로브가 없는 프로세스는 `commit_partition` 과 같음 |
| `compaction::compact(root, dataset, partition, key_columns, TieBreak, writer_id)` | 현재 generation 을 중복 없이 다시 써라 | 일부라도 못 읽으면 `CompactionBlocked` — 조용히 행을 버리지 않는다 |
| `compaction::gc(&GcRequest)` | grace 를 넘긴 구 generation·quarantine 을 지워라 | `min_grace_ns` 하한 미달 = `InvalidArgument`; `CURRENT`·`pinned`·미커밋·읽을 수 없는 manifest 는 대상 아님(각각 리포트 필드) |

crash 주입판: `commit_partition_with(req, FailPoint)` · `compact_with(..., MaintenanceFailPoint)` ·
`gc_with(&GcRequest, MaintenanceFailPoint)`.
이미 락을 쥔 호출자용: `commit_partition_locked(req, FailPoint, &PartitionLock)` — 여러 작업을 한 배타
구간으로 묶거나 중단된 commit 을 재개할 때. 재개 시 fence 가 깨졌으면 **첫 변형 전에** `LockLost`.
보조: `reader::read_manifest_at` · `layout::{from_domain_partition, PartitionLock}` ·
`schema::{expected_schema, check_schema_version, compare_fields}` ·
`PartitionLock::{acquire, verify, fence, beat, heartbeat, release, guards}` ·
`manifest::GenerationManifest::{seal, validate, check_supersedes, check_schema_known, check_belongs_to}`.

## 디스크 레이아웃

```text
<root>/<dataset>/<partition>/
  CURRENT                                   커밋된 generation 십진수 — 유일한 가시성 스위치
  CURRENT.tmp                               crash 잔재. 리더는 읽지 않는다
  _lock                                     단일 writer 락: writer_id·pid·acquired_at_ns·heartbeat_ns·fence
  _lock.tmp                                 락 원자 갱신(heartbeat·fence 교체) 스테이징
  _manifests/gen-0000000042.json            봉인된 manifest(10자리 zero pad = 사전순 == 숫자순)
  _manifests/gen-0000000042.json.tmp        generation 예약(create_new) → 스테이징된 manifest
  _manifests/gen-0000000041.json.tombstone  gc 된 generation 의 증거
  _tmp/<writer>-<pid>-<ns>-<seq>/           인코딩 중인 출력. 리더에게 보이지 않는다
  _quarantine/<writer>-<pid>-<ns>-<seq>/    거부된 writer 의 출력 + QUARANTINE.json (절대 덮어쓰지 않음, 동명이면 `-2`)
  gen-42/part-0000.parquet                  generation 42 의 데이터 파일
```

manifest 형식은 `IMP-50-DATA.md` §6 + 자기 무결성 해시 `manifest_sha256`
(= 나머지 8 필드를 **선언 순서 compact JSON** 으로 직렬화한 sha256). 이 해시 규약은 외부(GPT 감사)
fixture 7개와 byte 단위로 일치하며 `golden_manifest.rs::digest_scheme_matches_the_external_corpus`
가 고정한다. 필드는 private + getter 이고 역직렬화는 `#[serde(try_from)]` 로 반드시 `validate()` 를
지나므로, **검증을 통과하지 않은 `GenerationManifest` 값은 존재할 수 없다**.
`FileEntry.path` 는 `gen-<n>/` 기준 **파일명 하나**(구분자·`..` 금지).

커밋 순서 — 마지막 rename 전에는 리더가 보는 것이 바뀌지 않는다:

```text
_lock 획득 → temp parquet write → close → sync_all → sha256(64KiB 스트리밍) + read-back 검증
  → _manifests/gen-<n>.json.tmp 예약(create_new) → gen-<n>/ 로 rename
  → 예약 파일에 manifest 기록 → manifest rename
  → CURRENT.tmp → CURRENT rename        <- 여기서 처음 보인다
```

두 writer 를 막는 장치는 셋이고 서로 독립이다:
① `_lock` 이 직렬화한다.
② generation 번호 예약 `gen-N.json.tmp` 는 `create_new` 라 정확히 한 writer 만 이긴다.
③ **발행된 `gen-N.json` 자체가 최종 펜스다.** 예약 파일은 발행 시 rename 으로 소멸하므로 `create_new`
만으로는 발행 뒤 같은 번호가 다시 열린다. 그래서 예약 **전에** `gen-N.json` 존재를 먼저 확인하고,
존재하면 `GenerationConflict`(+`_quarantine/`)로 거부한다. 예약 파일은 **commit 경로가 절대 삭제하지
않는다** — rename 으로만 사라지고, 실패한 commit 이 남긴 예약은 `recover()` 가(락을 쥔 채, writer 없는
상태에서) 치운다. rename 이 실패하면 예약은 그대로 남아 번호를 계속 펜스한다.

### `_lock` 의 liveness = heartbeat, 나이 아님

전 종목 하루치 commit 은 정상적으로 수 분이 걸린다. 따라서 "락을 잡은 지 오래됐다"는 holder 가 죽었다는
증거가 아니며, 나이로 락을 깨면 **살아 있는 writer 가 채우는 중인 `gen-N/` 을 recover 가 지운다**.
`recover(.., stale_lock_after_ns)` 는 **heartbeat 침묵 시간**만으로 판정한다. `acquired_at_ns` 는 진단용이다.
heartbeat 를 읽을 수 없으면(파일 없음·재기록 중 torn read·필드 없음) **stale 이 아닌 것으로** 판정한다 —
끊긴 읽기는 죽음의 증거가 아니다.

**heartbeat 간격은 "가끔"이 아니라 행·바이트 단위 상한으로 고정돼 있다.** 인코더가 바쁜 구간은
`ArrowWriter::write` 호출 하나이므로, commit 은 배치를 `heartbeat_rows` 행짜리 **row group 으로 쪼개 쓰고
row group 마다** 1회 beat 한다. digest 는 `HEARTBEAT_BYTES`(64 MiB)마다 1회 beat 한다.

| 단계 | beat 주기 | 상수 |
|---|---|---|
| parquet 인코딩 | row group 1개마다 | `commit::HEARTBEAT_ROWS` = 131,072 행 (`CommitRequest.heartbeat_rows` 로 재정의, 0 거부) |
| sha256 digest | 64 MiB 마다 | `layout::HEARTBEAT_BYTES` |
| 파일 1개 완료 | 1회 | — |
| compaction read / dedupe | 각 전후 1회 | — |
| 권장 stale 임계 | — | `recover::DEFAULT_STALE_LOCK_NS` = 30s |

따라서 **beat 간 최악 간격 = row group 1개 인코딩 시간**(bars 131,072 행 = 1초 미만)이고, 30s 임계와
한 자릿수 이상 여유가 있다. `layout::beat_count()` 로 실제 횟수를 관측할 수 있고
`golden_commit.rs::encoding_beats_once_per_row_group` 이 100만 행 단일 배치에서
`beat 수 ≥ 행/heartbeat_rows` 와 **row group 수 = 행/heartbeat_rows** 를 함께 단정한다.

`TARGET_ROW_GROUP_ROWS`(1,048,576)는 writer 에 설정된 **상한**으로 남고, 실제로 방출되는 단위는
`heartbeat_rows` 다. 작은 group 은 `instrument_id` 서술에 대한 row-group 통계 선택도를 **높이고**
footer 메타데이터를 늘린다 — 실측 튜닝은 S8 E 벤치 소관.

holder 의 `pid` 는 기록만 하고 **생존 검사에 쓰지 않는다**: std 로는 프로세스 핸들을 열 수 없고,
`tasklist` 같은 외부 바이너리 출력 형식에 복구 경로를 의존시키지 않는다. liveness 신호는 heartbeat 하나뿐이다.

### fence — 깨진 holder 가 후임의 락을 못 건드린다

heartbeat 만으로는 부족하다. **깨졌다는 사실은 holder 가 스스로 알 수 없다** — 멈췄다 재개했을 뿐이고
메모리 속 guard 는 여전히 유효해 보인다. recover 가 A 를 stale 로 깨고 B 가 획득한 뒤 A 가 재개하면,
fence 가 없을 때 A 의 heartbeat 가 **B 의 `_lock` 을 덮어쓰고** A 의 `drop` 이 **B 의 락을 지운다**
(split-brain: B 가 commit 중인데 제3 writer 가 들어온다).

그래서 락 본문에 `fence: u64`(획득마다 새로 발행, `0` 은 "fence 없음" 예약)를 싣고 guard 가 자기 fence 를
기억한다. 규칙:

| 지점 | 검사 |
|---|---|
| `heartbeat()` | 쓰기 **전**·rename **직전** 2회 (`_lock.tmp` → rename, 원자적) |
| `release()` / `Drop` | 일치할 때만 삭제. 불일치 = **삭제하지 않고** stderr 로 보고 |
| commit: temp 디렉터리 생성 · 예약 `create_new` · `gen-N/` rename · manifest rename · `CURRENT` 교체 | 각 직전 1회 |
| gc: tombstone rename · 데이터 삭제 · quarantine 삭제 | 각 직전 1회 |
| `commit_partition_locked` 진입 | 1회 + 이 파티션의 락인지 확인 |

불일치·부재 = `LakeError::LockLost { expected, found }` 로 **fail-closed**, 후임의 락 파일은 무변경.
recover 의 break 는 삭제가 아니라 **새 fence 로 재작성**(`break_and_take`)이라, 옛 holder 는 자기가 깨진 걸
몰라도 아무것도 못 한다. 증명: `golden_crash.rs::a_broken_holder_cannot_touch_its_successors_lock`
(A 깨짐 → B 획득 → A 의 verify/beat/commit 전부 `LockLost` · B 락 바이트 동일 · A drop 뒤에도 동일 · B 정상 commit)
· `::recovery_staleness_boundary_is_29_30_31_seconds` · `::a_lock_for_another_partition_is_refused`.

## schema 결속

`schema_version` 은 라벨이 아니라 **Arrow 스키마로 해석된다**(`src/schema.rs`).
`bars.v1 → stock_domain::arrow_schema::bars_schema` · `bars.v2 → bars_schema_v2` ·
`features.v1 → features_schema` · `candidates.v1 → candidates_schema` ·
`decisions.v1 → decisions_schema` · `quotes.v1 → schema::quotes_schema_v1` · `quotes.v2 → schema::quotes_schema_v2`(v1 + 상위 5단 잔량 합 2열, 이 crate 에 정의 —
`stock_stream::quotes` 가 쓰는 종목·초당 초 끝 최우선 호가. 가격 raw + `price_scale`, 잔량 정수, 없는 쪽 =
두 열 NULL, `quality` = 호가 상태 어휘 `NORMAL`/`LOCKED`/`CROSSED`/`ONE_SIDED`/`EMPTY`/`STALE`, 커밋 키
`instrument_id`·`ts_ns`·`revision`).

`bars` 는 판본 2종이 **공존한다**. `bars.v2` = v1 + `ingested_at_ns`(Int64 NOT NULL, 그 행이 우리에게
도달한 시각 = `DELIVERY_REPLAY`). 이미 커밋된 파티션은 자기 판본을 유지한다 — v1 을 v2 로 다시 쓰려면
기록된 적 없는 수신 시각을 지어내야 하므로 in-place 승격은 없다.

- writer: `validate_request` 가 모든 입력 배치를 계약과 필드 단위 대조(`compare_fields`), 불일치 = `SchemaMismatch`.
- writer: 기록 후 read-back 에서 파일 스키마를 다시 계약과 대조.
- reader: `read_committed_manifest` 가 계약을 해석하고(모르는 버전 = `UnknownSchemaVersion`, fail closed),
  파일마다 디코더가 본 스키마를 계약과 대조 → 불일치 = `QuarantineReason::SchemaMismatch`.
- 비교 대상은 필드(name·type·nullable)뿐이다. 스키마 **metadata 는 제외**한다 — `bars_schema` 는 거기에
  timeframe 을 담지만 timeframe 은 이미 **파티션 경로(`tf=D1`)가 담당**하고, `ARROW:schema` 인코딩까지
  묶으면 arrow 업그레이드가 데이터 손상처럼 보인다.

## crash 매트릭스

각 행은 `tests/golden_crash.rs::crash_matrix` 가 실행으로 증명한다. baseline = generation N-1
(파일 2개·행 3개), 중단된 커밋 = generation N. 모든 행에서 **N-1 의 manifest 바이트와 파일 목록은
crash 직후·recover 직후 모두 불변**임을 단언한다.

| # | FailPoint | crash 직후 디스크 | reader 기대 | recover 기대 | 재시도 기대 |
|---|---|---|---|---|---|
| 1 | `MidTempWrite` | `_tmp/<w>/part-*.parquet` (footer 없이 절단) | generation N-1 그대로 | `removed_temp_dirs` 1 | 새로 commit → N |
| 2 | `AfterTempWrite` | temp 파일 완성, sync 안 됨 | generation N-1 | `removed_temp_dirs` 1 | 새로 commit → N |
| 3 | `AfterSync` | temp sync 완료 | generation N-1 | `removed_temp_dirs` 1 | 새로 commit → N |
| 4 | `AfterChecksum` | digest·read-back 완료, 아직 `_tmp` | generation N-1 | `removed_temp_dirs` 1 | 새로 commit → N |
| 5 | `AfterManifestTmp` | `gen-N/` + `_manifests/gen-N.json.tmp` | generation N-1 | `removed_partial_files`=[`gen-…N.json.tmp`], `removed_orphan_generations`=[N] | 새로 commit → N |
| 6 | `AfterManifestRename` | `gen-N/` + `gen-N.json`, CURRENT=N-1 | generation N-1 | `removed_uncommitted_generations`=[N] (데이터+manifest) | 새로 commit → N |
| 7 | `AfterCurrentTmp` | 위 + `CURRENT.tmp`, CURRENT=N-1 | generation N-1 | `removed_partial_files`=[`CURRENT.tmp`], `removed_uncommitted_generations`=[N] | 새로 commit → N |
| 8 | `AfterCurrentRename` | **커밋 완료**, CURRENT=N | generation **N** | `is_clean()` — 지울 것 없음 | **provenance 까지 동일할 때만** 같은 N 을 멱등 반환, N+1 을 찍지 않음(아래 표) |
| 9 | `MaintenanceFailPoint::AfterNewGenCommit` (compact) | 압축 generation 커밋 완료 | 새 generation | `is_clean()` | 재압축 = 다음 generation, 같은 sha256 |
| 10 | `MaintenanceFailPoint::AfterTombstoneRename` (gc) | manifest 는 `.tombstone`, 데이터는 남음 | CURRENT 불변 | `removed_tombstoned_generations`=[g] | gc 재실행 = 남은 대상만 |

**9행 ↔ GPT 감사 9행 대응**: 5행(`AfterManifestTmp`)이 "manifest 스테이징 중 crash", 8행
(`AfterCurrentRename`)이 "커밋은 됐는데 ack 를 못 받은" 경우다 — 8행만 "이미 커밋됨"으로 취급하고,
나머지 7행은 전부 "직전 generation 그대로 + 재시도 = N".

`AfterCurrentRename` 의 재시도는 `expected_prev = N-1` 로 들어와 `CURRENT == N` 을 만난다. 이때
① manifest 의 writer_id·schema_version ② files 의 path/sha256/rows/bytes ③ **`source_revisions`
(provenance) 순서 포함 정확 일치** ④ **디스크 파일의 sha256 재계산**이 **전부** 맞을 때만 "이미
커밋됨"으로 답한다. 바이트가 같아도 provenance 가 다르면 그것은 같은 행에 대한 **다른 계보 주장**이므로
거부한다 — 받아주면 디스크에는 첫 계보가 남고 호출자가 건넨 계보는 조용히 버려진다.
어느 갈래에서도 durable manifest 는 다시 쓰이지 않는다(거부이지 조정이 아니다):

| 상황 | 오류 | 산출물 |
|---|---|---|
| 같은 writer·같은 바이트·같은 provenance | 없음(Ok) | temp 삭제, 기존 manifest 반환 |
| **다른 writer** | `GenerationConflict { single_writer_violation: true }` | `_quarantine/` 보존 |
| **같은 writer·다른 바이트** | `RetryContentMismatch` | `_quarantine/` 보존 |
| **같은 바이트·다른 provenance**(순서 차이 포함) | `RetryProvenanceMismatch { recorded, requested }` | `_quarantine/` 보존, durable manifest 불변 |
| manifest 는 맞는데 파일이 깨짐 | `DamagedGeneration` | temp 유지(호출자 판단) |

recover 는 `CURRENT` 가 가리키는 generation 과 `_quarantine/` 를 절대 건드리지 않고, 이 crate 가
쓰지 않았을 이름(`gen-007`, 임의 파일, 비-UTF8 이름)은 각각 `unknown_entries` / `NonUtf8Name` 으로
보고만 한다. 알아보지 못한 것을 지우는 복구 루틴이 crash 를 데이터 손실로 바꾼다.

## Windows 제약

- **디렉터리 fsync 불가.** Windows 에는 디렉터리 핸들을 flush 하는 수단이 없다. 이 crate 는 파일마다
  `sync_all` 만 하고 디렉터리 엔트리 자체는 NTFS 메타데이터 저널 순서에 맡긴다.
- **`fs::rename` 반환은 durable 이 아니다.** rename 은 원자적(같은 볼륨, `MoveFileEx` REPLACE_EXISTING)
  이지만, 반환 시점에 디렉터리 엔트리와 파일 내용이 디스크에 내려갔다는 보장은 없다. 전원 단절이면
  `CURRENT` 가 구 generation 을 가리킨 채로 남거나(위 6·7행과 동일 상태 → `recover()`), **파일 내용이
  부분적으로만 기록된 채 메타데이터만 살아남을 수 있다.**
- **이 간극을 메우는 것이 `Verify::Sha256` 리더이고, 그래서 그것이 기본값이다.** 부분 기록된 파일은
  디코더를 통과할 수도 있지만 digest 는 통과하지 못한다. `Verify::None` 은 명시적 opt-in 이며 절단·
  파손만 잡는다 — 같은 모양·같은 행수의 **다른** Parquet 으로 바꿔치기된 파일은 `None` 에서 깨끗하게
  읽히고 `Sha256` 에서만 quarantine 된다(`golden_commit.rs::only_the_digest_catches_a_silently_substituted_file`).
- 열린 파일 핸들은 rename 전에 모두 drop 한다(Rust std 는 `FILE_SHARE_DELETE` 를 주지만 의존하지 않는다).

## 리더 ↔ gc 계약

리더는 두 단계로 읽는다: ① `CURRENT` 를 해석해 generation 을 정하고 ② 그 manifest 가 지목한 파일을 연다.
그 사이에 generation 이 밀려날 수 있으므로, **리더는 `CURRENT` 를 읽은 뒤 `grace_ns` 안에 파일을 열어야
한다.** `GcRequest.min_grace_ns`(기본 `DEFAULT_MIN_GRACE_NS` = 60s, **0 거부**)가 그 창의 하한이고,
`grace_ns < min_grace_ns` 도 거부한다 — "즉시 삭제"는 grace 가 아니다.

창을 놓친 리더에게 일어나는 일은 두 가지뿐이고 둘 다 **소리가 난다**:
- gc 는 manifest 를 `.tombstone` 으로 먼저 rename 한 뒤 데이터를 지우므로, 그 generation 을 이제 해석하려는
  리더는 `ManifestMissing` 오류를 받는다(빈 성공이 아니다).
- 이미 manifest 를 손에 쥔 리더가 파일을 열면 `ReadOutcome.quarantined` 에
  `QuarantineReason::Missing` 으로 **파일 경로와 함께 보고**된다. 패닉도, 조용히 짧아진 파티션도 아니다.
  (`golden_compaction.rs::a_reader_racing_gc_gets_missing_reported_not_hidden`)

## 파티션 크기 지침

- **함정(실측 2026-09-21)**: reader 가 돌려주는 RecordBatch(기본 1,024행)를 합치지 않고 그대로 `commit_partition` 에 넘기면 "배치 1개 = 파일 1개" 규칙 때문에 같은 23,135행이 350,809 B → 503,086 B(+43%), 읽기 4.2 → 13.0 ms(3.1×)가 된다. read→write 파이프(컴팩션 외)는 반드시 배치를 하나로 concat 한 뒤 커밋한다(`compaction::compact` 는 이미 그렇게 한다).

- row group = `commit::HEARTBEAT_ROWS` = **131,072 행**(writer 상한은 `TARGET_ROW_GROUP_ROWS` = 1,048,576).
  `instrument_id` 서술 검색은 `symbol=` 디렉터리 대신 row-group 통계로 답하므로, 작은 그룹은 선택도가
  높고 footer 가 커진다. 이 값이 heartbeat 주기이기도 하다(위 "liveness" 절).
- 파일 하한 = `stock_domain::lake::MIN_FILE_BYTES` = **8 MiB**. 압축 후 이보다 작은 partition 은
  `CompactionReport.below_min_file_bytes = true` 로 표면화된다. 이는 "다시 compaction 하라"가 아니라
  **파티션을 더 넓게 잡으라**(날짜 대신 주, 버킷 수 축소)는 신호다.
- 메모리 상한 계산식: 이 crate 는 commit 시 배치 1개씩 인코딩하고, read 시 파일 1개씩 디코드하며,
  digest 는 64 KiB 씩 스트리밍한다. 따라서 **상주 상한 ≈ (가장 큰 RecordBatch) + (가장 큰 파일의 디코드 결과)**.
  KR 전종목 M1 1일 = 8,500 종목 × 391 분 ≈ **3.3 M 행**; bars 14 열 중 Int64 8·Utf8 4·UInt8 1·UInt32 1 이므로
  Arrow in-memory ≈ 3.3 M × 약 110 B ≈ **약 360 MiB**. 이를 한 배치로 넘기면 그만큼이 상주하므로,
  intraday 는 `lake::bars_partition_bucketed`(기본 16 버킷)으로 쪼개 배치당 ≈ 23 MiB 로 유지한다.
  D1 전종목 1일(8,500 행)은 1 MiB 미만이라 저빈도 tf 의 파티션 단위는 날짜가 아니라 기간이다(E-5a:
  D1 = `period=YYYY-MM`, W1 = `period=YYYY` — `stock_domain::lake::bars_period`). 월 파티션도 8 MiB 미만일 수 있어
  `below_min_file_bytes` 는 정보 신호일 뿐 오류가 아니다.
- compaction 은 전체 입력을 concat 하지 않는다. 배치마다 승자만 `take` 한 뒤 그 결과만 병합하므로
  피크 메모리는 **입력 크기가 아니라 중복 제거 후 크기**에 비례한다.

## 설계 결정 (사양과 다른 점)

1. **`CommitRequest`·`GcRequest` 구조체** — 위치 인자 8개 이상은 `clippy::too_many_arguments`(-D warnings)
   위반이고, `expected_prev`/`writer_id` 를 뒤바꿔 넘기기 쉽다. manifest 가 요구하는 `source_revisions`
   도 여기에 들어간다.
2. **`expected_prev: u64` 필수, 0 = 아직 generation 없음.** "검사 생략" 값은 없다 — blind append 가
   두 writer 가 서로를 덮어쓰는 경로다. generation 1 이 있는데 0 으로 다시 부르면 그것은 *첫 커밋의 재시도*로
   해석되어 멱등 반환되거나 `RetryContentMismatch` 로 거부된다.
3. **입력 `RecordBatch` 1개 = Parquet 파일 1개**(`part-0000.parquet`, …). compaction 은 항상 1파일로 합친다.
4. **generation 은 delta 가 아니라 스냅샷** — 리더는 `CURRENT` generation 의 파일만 읽는다. 누적(구
   generation + delta)은 writer 의 일이다.
5. **commit key ≠ compaction key.** commit 은 넘긴 `key_columns` 조합의 유일성을 강제하고(빈 슬라이스 거부),
   compaction 은 자기 key 로 접는다: **첫 등장 위치 · `TieBreak` 가 고른 값**. bars 골든은
   commit key = `instrument_id + ts_ns + revision`(리비전 3개 = 유효한 3행),
   compact key = `instrument_id + ts_ns` + `TieBreak::MaxColumn("revision")`(유효 봉 1행, 최고 리비전 승,
   동률이면 입력 순서 마지막). `TieBreak::LastRow` 와 결과가 다르다는 것을 골든이 대조한다.
6. **남은 `gen-N` 은 덮어쓰지 않는다** — crash 잔재가 있으면 `GenerationDirExists`, 예약 파일이 남아 있으면
   `GenerationReserved` 로 멈춘다. 지우는 것은 `recover()` 의 명시적 책임이다.
7. **`_lock` 은 최대 `LOCK_WAIT`(5초) 대기 후 `PartitionLocked`.** 즉시 실패가 아니라 짧게 기다리는 이유는,
   동시에 들어온 두 writer 를 직렬화해서 패자가 "락 충돌"이 아니라 자기 문제인 `GenerationConflict` 를
   받게 하기 위해서다.
8. **gc 는 `min_grace_ns` 없이 돌지 않는다.** 리더의 "CURRENT 해석 → 파일 open" 창을 보호하는 하한이고,
   0 은 거부한다. 기본 60s 는 측정치가 아니라 보수적 기본값이다(실측 시 조정 대상).
9. **provenance 는 커밋의 일부다.** `source_revisions` 는 manifest 에 기록된 **순서 있는 시퀀스**이고,
   lost-ack 재시도 검증에서 집합 동등이 아니라 정확 일치로 비교한다. 같은 바이트·다른 계보는
   `RetryProvenanceMismatch` 다.

## 금지·범위

- tokio/async 없음. 백그라운드 스레드 없음. `committed_at_ns` 와 `_lock` 본문 외에 시계를 읽지 않는다.
- `unwrap`/`expect` 는 `tests/` 에서만. 모든 실패는 `LakeError` 변형.
- provider 수집, `observe` JSON 이관, HOT 스트림 집계, IN-0068 캐시 정합은 S8 E 의 나머지 슬라이스다.

## 검증

```bash
cd rust
cargo test -p stock-lake                    # 62 (commit 17 · compaction 16 · crash 16 · manifest 13)
                                            # commit 는 100만 행 heartbeat 골든 때문에 ~20s
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

`tests/fixtures/manifest/*.json` 은 GPT 감사 채널 산출물의 사본이다(원본:
`aibrain/intake/gpt auto check/samples/s8e/manifest/`). 각 파일의 첫 `source_revisions` 항목이 기대
판정 태그이며, **런타임은 `source_revisions` 를 해석하지 않는다** — `src/` 어디에도 `fixture:` 를
읽는 코드는 없다.

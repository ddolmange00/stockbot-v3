# stock-migrate

`data/observe` JSON 퇴역 도구 3종 (S8 E-4b — `plan/S8.md` §E · `ARCHITECTURE.md` §6 ·
`plan/OPS.md` OPS-16 · `plan/impl/IMP-50-DATA.md` §4·§13).

`ARCHITECTURE.md` §6 이 정한 이관 순서 = **converter → 검증 → replay 표본 → read-only archive
→ 삭제**, 그리고 **삭제 정책이 형식 전환보다 먼저**. 이 crate 은 그 순서의 앞 두 단계와 뒤 두 단계의
*계획*이다. 실행(삭제·이동)은 대표님 승인 파일이 있을 때만 동작하며, **이 세션은 dry-run 만
실행했다**(아래 §5 실측).

```
stock-migrate inventory   data/observe 전수 → observe_inventory.v1.json
stock-migrate bars        chart_series/*_1d.json → bars.v1 Parquet (+ 커밋 후 재읽기 대조)
stock-migrate retention   삭제·아카이브 후보 → retention_plan.v1.json
```

---

## 1. 명령

### `inventory`

```
stock-migrate inventory --observe-root <dir> --out <dir> [--rules <file>]
```

`--observe-root` 전수 스캔(심볼릭 링크 미추적, 이름 정렬) → 클래스 규칙(`src/classes.toml`)으로
분류 → `<out>/observe_inventory.v1.json`.

클래스 8종 = `BARS` · `FEATURES_CANDIDATE` · `DECISIONS_CANDIDATE` · `RAW_ARCHIVE` · `LOG` ·
`GENERATIONAL_SQLITE` · `ORPHAN_TMP` · `UNMAPPED`.

규칙은 **데이터**(toml)다. 패턴은 observe 루트 기준 상대경로(`/` 구분)에 대해 `*`(한 세그먼트 안
임의 문자열) · `**`(0개 이상 세그먼트)만 지원하고, **파일 순서대로 첫 매칭이 이긴다**.
`--rules <file>` 로 교체 가능(같은 `schema_version = "observe_class_rules.v1"`).

어떤 규칙에도 안 걸린 파일은 버리지 않고 `UNMAPPED` 클래스의 `unmapped_groups[]`(최상위 엔트리별
파일 수·바이트·예시)로 전량 집계된다. **클래스 합계 = 트리 합계**가 항상 성립한다(골든이 강제).

### `bars`

```
stock-migrate bars --observe-root <dir> --lake-root <dir> --out <dir>
                   [--market KR|US] [--since YYYY-MM-DD] [--limit N] [--apply]
```

`chart_series/<MARKET>_<SYMBOL>_1d.json`(latest 만 — `by_id/` 는 하위 디렉터리라 접미사 규칙에
걸리지 않는다) → `bars.v1` Arrow → `stock-lake::commit_partition` 으로
`bars/market=<M>/tf=D1/date=<D>` 파티션마다 generation 1개.

**기본 = dry-run**(파싱·스케일 복원·`Bar::new` 불변식 검사·파티션 편성까지 하고 lake 에 0 바이트).
`--apply` 를 줘야 커밋한다. 커밋 직후 `read_partition(Verify::Sha256)` 으로 다시 읽어 행 수와
`(instrument_id, ts_ns)` 별 OHLCV·scale·volume·PIT·quality·source·revision 을 원본과 대조하고,
**MISMATCH 가 1건이라도 있으면 종료 코드 1**.

### `retention`

```
stock-migrate retention --observe-root <dir> --out <dir> [--archive-root <dir>]
                        [--dart-ttl-days N] [--tmp-age-days N] [--keep-generations N]
                        [--as-of <RFC3339>] [--apply --approval-file <file>]
```

`<out>/retention_plan.v1.json` 을 쓴다. `--as-of` 를 주지 않으면 시스템 시각을 **한 번** 읽어
파라미터로 넣는다(규칙 안에서는 시계를 읽지 않는다 — 같은 트리·같은 `as_of` = 같은 계획).
`--archive-root` 기본값 = `<observe-root>/../archive/legacy_json`
(`stock_domain::lake::ARCHIVE_LEGACY_JSON`).

| rule id | 후보 | 조치 |
|---|---|---|
| `R1_SEC_GENERATION_KEEP_2` | `sec_*/generations/<gen>` 중 최신 2개 밖 | `DELETE` (재생성 가능한 인덱스) |
| `R2_DART_CACHE_TTL` | `dart_analysis_cache/*` mtime > TTL(기본 90일) | `ARCHIVE_MOVE` |
| `R3_ORPHAN_TMP` | 루트 `tmp*.tmp` mtime > 기본 1일 | `ARCHIVE_MOVE` |
| `R4_SURFACE_SNAPSHOT_DUPLICATE` | 없음 | **보고만** (desk/base 스냅샷 바이트 동일 여부) |

R1 보호 규칙: `sec_*/` 바로 아래 모든 `*.json`(`current.json`·`_manifest.json`·
`_index_manifest.json` …)의 **모든 문자열 값과 그 경로 구성요소**를 모아, 그 이름에 해당하는
generation 은 순위와 무관하게 절대 후보가 아니다. 그 json 중 하나라도 읽기·파싱에 실패하면 그
`sec_*` 디렉터리는 **후보 0건**이 되고 `blockers[]` 에 사유가 남는다(보호를 증명 못 하면 허가가
아니다). 경계는 keep 쪽 포함: `mtime == cutoff` 는 후보가 아니고 1ns 더 오래된 것부터 후보다.

---

## 2. 리포트 스키마

세 문서 모두 **wall-clock 필드가 없다**. 같은 트리를 두 번 훑으면 바이트 동일한 JSON 이 나온다
(골든 3개가 각각 강제). 파일은 `<name>.tmp` 로 쓴 뒤 rename 한다.

### `observe_inventory.v1.json`

```
schema_version  "observe_inventory.v1"
observe_root · rules_origin · total_files · total_bytes
classes[]  (MappingClass::ALL 순서, 빈 클래스도 0으로 남는다)
  class · files · bytes · oldest_mtime_ns/_utc · newest_mtime_ns/_utc
  rules[]            rule_id · pattern · note · files · bytes · oldest/newest mtime · newest_path
  unmapped_groups[]  prefix · files · bytes · newest_mtime_ns · example   (UNMAPPED 전용)
```

### `bars_migration_report.v1.json`

```
schema_version  "bars_migration_report.v1"
observe_root · lake_root · dry_run · market_filter · since · limit
files[]       path · status(OK|SKIPPED) · reason · symbol · market · bar_set_id · bars
              · price_scale · quality · gap_count · pit_available_at_ns · session
partitions[]  partition · market · date · rows · instruments · source_revisions[]
              · status(PLANNED|VERIFIED|MISMATCH) · generation · bytes · detail
files_ok · files_skipped · rows_total · mismatches
```

### `retention_plan.v1.json`

```
schema_version  "retention_plan.v1"
observe_root · archive_root · as_of_utc
params        as_of_ns · dart_ttl_days · tmp_age_days · keep_generations
rules[]       rule_id · description · count · bytes
  candidates[] path · is_dir · action(DELETE|ARCHIVE_MOVE) · bytes · mtime_ns/_utc · reason
               · archive_target
  protected[]  path · bytes · reason
  blockers[]   판정 불가 사유 (비어있지 않으면 후보 집합이 의도적으로 불완전하다는 뜻)
  notes[]      후보가 아닌 관측 (R4 가 여기 산다)
total_candidates · total_bytes
```

---

## 3. 승인 파일 규칙 (`--apply` 게이트)

`retention --apply` 는 `--approval-file <path>` 가 필요하고, 그 파일 내용은 앞뒤 공백을 제거했을 때
**정확히 한 줄**이어야 한다.

```
APPROVED-BY-OWNER 2026-09-21
```

거부 대상: 파일 없음 · 빈 파일 · 두 줄 이상 · 다른 문구(`APPROVED BY OWNER`) · 날짜 없음 ·
`YYYY-MM-DD` 아닌 날짜 · 존재하지 않는 날짜(`2026-02-30`). 거부는 `ApprovalRefused` 전용 오류이며
파일을 하나도 건드리지 않는다. 계획이 트리와 어긋나면(경로가 이미 사라졌거나 아카이브 대상이 이미
있으면) 부분 실행하지 않고 오류로 멈춘다 — 낡은 계획은 다시 만들어야 한다.

`bars --apply` 는 lake 에 **추가만** 하므로 승인 파일을 요구하지 않는다(사용자 데이터 삭제 아님).
대신 재실행 시 generation 을 늘리지 않는다 — 아래 §4.

> **이 세션은 `--apply` 를 실행하지 않았다.** `data/` 아래에는 아무것도 쓰지 않았고, 골든 테스트는
> 전부 시스템 임시 디렉터리의 합성 트리에서만 돈다.

---

## 4. 사양 판단 근거 (추측하지 않은 것들)

### D1 `ts_ns` = 거래일 **세션 개장 시각**

`stock_domain::arrow_schema::bars_schema` 는 `ts_ns` 가 봉의 시작인지 끝인지 **선언하지 않는다**.
이 저장소에서 봉 라벨을 정한 유일한 계약은 `stock_data::resample::BarLabel::Start`("bucket start.
This is the Python original's behaviour", `resample.rs:100-102`)이고, `IMP-50-DATA.md` §13·금지
목록은 **"date-only disclosure 를 midnight 로 위장" 금지**를 명시한다. 따라서 00:00 스탬프를 쓰지
않고, 거래일의 정규장 개장 시각을 쓴다:

- KR = `stock_data::calendar::session::KR_CONTINUOUS_OPEN`(09:00 KST)
- US = `US_REGULAR_OPEN`(09:30 ET — early close 는 종료만 당기므로 개장은 불변)

시각 문자열은 이 crate 안에 없다. 상수는 S8 B 세션 테이블에서 가져오고 UTC 변환은
`market_tz(market).from_local_datetime(..).single()` 이다(`.single()` = 모호하거나 존재하지 않는
지역시각을 고르지 않고 거부). 골든이 KR 09-17/09-18, US 09-18(EDT)·11-20(EST)의 epoch ns 를
`zoneinfo` 로 따로 계산한 리터럴과 대조한다.

### `instrument_id` = 파일의 `symbol` 원문

`stock_domain::instrument::InstrumentId::new` 는 **공백 아님**만 강제하고 형식 규칙이 없다
(`instrument.rs:22-30`). 현재 production 에서 `InstrumentId` 를 만드는 유일한 생산자는
`stock-provider/src/kis/frame.rs:1029`(`MKSC_SHRN_ISCD` 원문 그대로)이므로 여기서도 `symbol` 을
그대로 쓴다. `"KRX:005930"` 은 골든 테스트 리터럴에만 존재하는 표기라 정본으로 채택하지 않았다
(`stock-domain/tests/golden_contract.rs:267`). market 은 별도 컬럼 + 파티션 경로에 있으므로
파티션 안에서 bare symbol 은 유일하다. **프로젝트가 나중에 접두사 형식을 채택하면 이 crate 이
바뀌어야 한다 — 잔여 위험으로 남긴다.**

### 가격 스케일

파일 안 모든 `open/high/low/close` 에 대해 `round(v*10^s)/10^s` 가 상대오차 `1e-9` 안에서 `v` 를
복원하는 **가장 작은 s**(0..=9 탐색)를 구하고, 파일 전체의 최댓값을 `price_scale` 로 쓴다.
4 초과면 그 파일은 `SKIPPED{"price scale N exceeds the accepted maximum 4"}`. 변환값은 다시
역변환해 재검증하고(`to_fixed`), volume 은 정수가 아니면 SKIP 한다. 실측: KR 1,043파일 = scale 0,
US 112파일 = scale 4.

### 그 밖의 SKIP 사유 (침묵 폴백 없음)

`as_of` 부재(= PIT 를 지어내지 않는다) · `source` 공백 · `adjusted: false`(bars.v1 에 수정주가
여부 컬럼이 없어 한 파티션에 두 의미가 섞인다) · `timezone` 이 시장 표준시와 불일치 ·
파일명과 `market`/`symbol` 불일치 · 같은 instrument 를 두 파일이 주장 · 같은 날짜 중복 ·
`schema_version`/`interval` 불일치 · JSON 파싱 실패 · 알 수 없는 필드(`deny_unknown_fields`).

### `quality`

`gap_count == 0` → `HEALTHY`, 그 외(양수 **또는 `null`**) → `DEGRADED`. `null` 은 "모름"이지
"0" 이 아니므로 HEALTHY 로 올리지 않는다(실측: 1d 파일 중 gap_count=null 이 존재).
`turnover` = NULL(원본에 거래대금 없음), `revision` = 0, `source_id` = 파일 `source`,
`pit_available_at_ns` = 파일 `as_of`.

### 멱등

파티션마다 `CURRENT` 를 읽어 `expected_prev = CURRENT - 1` 로 커밋한다. 그러면 lake 의 재시도
경로(`VerifyExisting`)가 동작해 **같은 바이트 + 같은 `source_revisions`** 면 기존 generation 을
그대로 돌려주고, 다르면 `RetryContentMismatch` / `RetryProvenanceMismatch` 로 거부한다. 즉 재실행은
generation 을 올리지 않고, 내용이 달라졌으면 조용히 덮어쓰는 대신 MISMATCH 로 보고한다.
`source_revisions` = `["legacy-chart-series:<bar_set_id>", …]` 정렬. **주의**: `--limit`/`--since`
로 부분 실행한 파티션에 나중에 전량 실행을 하면 내용이 달라져 MISMATCH 가 난다(설계된 거부다).

---

## 5. 실측 (2026-09-21, dry-run, 실제 `data/observe`)

```
inventory  86,880 files / 13.77 GB   (6.1s)
  BARS 1,584 / 0.190GB · FEATURES_CANDIDATE 54 / 0.020GB · DECISIONS_CANDIDATE 116 / 0.433GB
  RAW_ARCHIVE 85,031 / 7.094GB · LOG 29 / 0.333GB · GENERATIONAL_SQLITE 18 / 5.248GB
  ORPHAN_TMP 15 / 0.453GB · UNMAPPED 33 / 0.001GB (루트 소형 json 33종, 전부 그룹으로 열거)

bars --dry-run  files_ok=1155 files_skipped=0 partitions=1774 rows=794,854 mismatches=0 (22s)

retention --as-of 2026-09-21T09:00+09:00  candidates=18 / 1.086GB
  R1 3 / 0.632GB (sec_ftd 구세대 3) · protected 6 (세 sec 디렉터리 각각 최신 1 + pointer 1) · blockers 0
  R2 0            (dart 캐시 mtime 이 전부 2026-08-09 이후 — 90일 TTL 로는 해당 없음.
                   `--dart-ttl-days 30` 이면 3,502건 / 203MB)
  R3 15 / 0.453GB
  R4 후보 0, 관측 = surface_desk_snapshot.json 이 surface_snapshot.json 과 바이트 동일(158,198,205 B)
```

`--apply` 는 실행하지 않았다. `data/` 아래 파일 생성·삭제 0.

---

## 6. 검증

```bash
cd rust
cargo test -p stock-migrate
cargo clippy -p stock-migrate --all-targets -- -D warnings
cargo fmt -p stock-migrate --check
```

골든 3종(30 테스트):

- `tests/golden_inventory.rs` — 8클래스 합성 트리, 클래스·바이트·rule 분해, UNMAPPED 그룹, 빈
  클래스 0 유지, 결정론(2회 동일 + 디스크 바이트 동일), 규칙 문서 검증(중복 id·미지 클래스·잘못된
  schema·빈 패턴), glob 의미.
- `tests/golden_bars.rs` — 세션 개장 시각(KR·US EDT/EST), dry-run = lake 파일 0, scale 0/4 ·
  gap>0 DEGRADED · 5자리 SKIP, apply → VERIFIED + 재읽기 ts 대조, **재실행 generation 불변 + 파일
  추가 0**, 원본 변경 시 MISMATCH(덮어쓰기 없음), 필터 3종, 이름/내용 불일치·`as_of` 부재·JSON
  파손 SKIP, 리포트 파일명.
- `tests/golden_retention.rs` — 세대 4개 중 후보 2, pointer 가 가리키면 최고령도 보호, 파싱 실패 =
  디렉터리 전체 차단, TTL·tmp 경계 1ns, R4 보고 전용, 결정론, 승인 파일 6종 거부, 승인 후 apply
  (삭제·아카이브 이동·보호 세대 생존·낡은 계획 재실행 거부), 바이너리 `--apply` 승인 없음 → exit 2.

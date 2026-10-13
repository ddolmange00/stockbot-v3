# stock-migrate

`data/observe` JSON 퇴역 도구 3종 (S8 E-4b — `plan/S8.md` §E · `ARCHITECTURE.md` §6 ·
`plan/OPS.md` OPS-16 · `plan/impl/IMP-50-DATA.md` §4·§13).

`ARCHITECTURE.md` §6 이 정한 이관 순서 = **converter → 검증 → replay 표본 → read-only archive
→ 삭제**, 그리고 **삭제 정책이 형식 전환보다 먼저**. 이 crate 은 그 순서의 앞 두 단계와 뒤 두 단계의
*계획*이다. 실행(삭제·이동)은 대표님 승인 파일이 있을 때만 동작하며, **이 세션은 dry-run 만
실행했다**(아래 §5 실측).

```
stock-migrate inventory          data/observe 전수 → observe_inventory.v1.json
stock-migrate bars               chart_series/*_1d.json → bars.v1 Parquet (+ 커밋 후 재읽기 대조)
stock-migrate retention          삭제·아카이브 후보 → retention_plan.v1.json
stock-migrate symbols bootstrap  유니버스 파일 → symbol_master.v1 최초 LISTED 이벤트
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
                   [--symbol-master <lake-root>] [--symbol-provider <id>] [--supersede]
```

`chart_series/<MARKET>_<SYMBOL>_1d.json`(latest 만 — `by_id/` 는 하위 디렉터리라 접미사 규칙에
걸리지 않는다) → `bars.v1` Arrow → `stock-lake::commit_partition` 으로
`bars/market=<M>/tf=D1/period=<YYYY-MM>` 파티션마다 generation 1개. **`D1` 파티션은 하루가 아니라
한 달**이다(`stock_domain::lake::bars_period` — 하루짜리 D1 파티션은 8,500행 몇백 KB 에 디렉터리·
manifest·`CURRENT` 를 하나씩 쓰는 tiny-file 문제 자체다). 한 달의 전 종목·전 거래일이 한 세대에
들어가고, 정확한 거래일은 행의 `ts_ns` 가 그대로 담는다.

**기본 = dry-run**(파싱·스케일 복원·`Bar::new` 불변식 검사·파티션 편성까지 하고 lake 에 0 바이트).
`--apply` 를 줘야 커밋한다. 커밋 직후 `read_partition(Verify::Sha256)` 으로 다시 읽어 행 수와
`(instrument_id, ts_ns)` 별 OHLCV·scale·volume·PIT·quality·source·revision 을 원본과 대조하고,
**MISMATCH 가 1건이라도 있으면 종료 코드 1**.

**신원(S8 E-5b)**: 레거시 `symbol` 은 raw 티커이고 티커는 재사용·개명된다. `--symbol-master
<lake-root>` 를 주면 봉마다 **그 봉의 `ts_ns`** 로 `stock-symbol` 원장에 물어 불투명 영구
`instrument_id` 로 바꿔 쓴다. 파일 안 어느 날짜에서든 판정이 UNKNOWN·AMBIGUOUS 면 그 파일 전체가
`SKIPPED`(사유 접두 `symbol master: `)이고 canonical 행은 하나도 나가지 않는다
(GPT-PROPOSAL-0003 §5-3). 한 파일이 두 종목으로 갈라져도 쪼개지 않고 SKIPPED 다 — 레거시 파일을
반으로 자르는 결정은 도구가 아니라 운영자 몫이다. 중복 판정은 파일 이름이 아니라 **신원** 기준이라
개명 전후 두 파일이 한 id 로 모이면 둘째가 SKIPPED 된다. 플래그가 없으면 raw 티커가 그대로 id 이고,
어느 쪽인지는 generation 계보의 `id-scheme:raw|canonical` 항목과 보고서의 `id_scheme` 이 말한다.

### `symbols bootstrap`

```
stock-migrate symbols bootstrap --from <universe.json> --market KR|US --out <dir>
                        [--provider <id>] [--lake-root <dir> --apply --approval-file <file>]
```

오늘의 유니버스 파일(`data/state/kis_sector_master.json` · `data/state/us_universe_master.json`)을
읽어 종목마다 canonical id 하나와 `LISTED` 이벤트 하나를 만든다. **이력 import 가 아니다**: 두
파일 모두 "지금 상장된 것"의 스냅샷이고 상장일을 담지 않으므로 모든 창은 문서 자신의
`fetched_at_utc` 에서 열린다. 실제 상장일 채우기는 같은 원장의 나중 revision 이다.

**발급 전에 그 시장의 커밋된 기간을 전부 읽는다.** 두 가지가 따라온다: ① 카운터가 원장이 이제껏
내준 최고 id 다음에서 시작하므로 내년 실행이 `KR-000000000` 을 두 번째 종목에 주지 못한다(보고서
`resumed_after` 가 어디서 이어받았는지 말한다) ② 스냅샷 시각에 원장이 이미 매핑하고 있는 티커는
그 id 를 사유에 적고 **skip** 한다 — 이미 영구 id 가 있는 종목에 두 번째 id 를 주는 것이 이 원장이
막으려는 실패 자체다. 같은 기간을 다시 돌리면 새 이벤트가 0 이라 lake 의 멱등 경로(`CURRENT - 1`)로
들어가 **같은 generation** 이 돌아온다.

번호는 **정렬된 provider 심볼 순**이라 같은 파일은 언제 누가 돌려도 같은 종목에 같은 id 를 준다.
KR 은 `ST`(보통주)만 발급하고 나머지 유형·미지 거래소는 `skipped[]` 에 사유와 함께 남는다(조용한
누락 0). `etp_universe.v1` 문서(`kr_etp_master.json`)는 KIS 그룹 `EF`/`EN`(ETF/ETN)과
`RT`/`IF`/`DR`/`FS`/`MF`(`REIT`/`INFRA_FUND`/`DR`/`FOREIGN_SHARE`/`INVESTMENT_COMPANY`)에 종류를 준다 —
원장이 이미 매핑한 티커는 id 를 그대로 두고 종류가 없을 때만 `CLASSIFIED` 하나를 더한다. 기본 = dry-run. `--apply` 는 `--lake-root` 와 **승인 파일**이 둘 다 필요하다 — 발급은
되돌릴 수 없는 유일한 행위다(bars 파티션에 적힌 id 는 영구다).

### `retention`

```
stock-migrate retention --observe-root <dir> --out <dir> [--archive-root <dir>]
                        [--dart-ttl-days N] [--tmp-age-days N] [--keep-generations N]
                        [--as-of <RFC3339>] [--apply --approval-file <file>]
stock-migrate retention --resume <journal> --approval-file <file>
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

**후보 identity**: 모든 후보는 계획 시점의 `bytes`·`mtime_ns`·**`sha256`** 를 함께 기록한다.
파일은 내용 digest, 디렉터리는 정렬된 `(상대경로, bytes, mtime_ns, 파일 digest)` 목록의 digest다
(파일 추가·삭제·개명·재스탬프·수정이 전부 값을 바꾼다). 이 때문에 계획 작성이 후보 바이트만큼
읽는다 — 실측 1.086GB 후보 = 19.4s(debug 빌드). 보호 대상은 해싱하지 않는다.

### apply = 전량 preflight → 저널 → 필요 시 resume

후보를 돌면서 바로 지우는 루프는 **half-apply** 를 만든다(N번째에서 실패하면 1..N-1 은 이미 변형,
계획도 트리도 결과를 설명하지 못함). 그래서 순서를 고정했다:

```
preflight (read-only, 계획 전량)  ── 1건이라도 실패 ──▶ 변형 0건, 사유 전부 나열, exit 2
     │ 실패 0
     ▼
계획 순서대로: journal "planned"+fsync ─▶ 변형 ─▶ journal "done"+fsync
     │ 중단되면
     ▼
stock-migrate retention --resume <journal> --approval-file <file>   ← 남은 후보만 결정론 재개
```

preflight 가 검사하는 것(하나도 short-circuit 하지 않고 전부 모아서 정렬 보고):

- 계획 `schema_version` · 모든 `rule_id` 가 이 빌드가 아는 4종인가
- 어떤 rule 에도 `blockers` 가 없는가 (판정 불완전 = 판정된 부분을 지울 허가가 아니다)
- 계획의 `observe_root`·`archive_root` 가 지금 적용 대상과 같은가
- **`--out` 의 plan 문서가 지금 실행 중인 계획과 바이트 동일한가** — 저널 digest 가 메모리 위
  계획이 아니라 파일에서만 계산되면, 계획 A 를 실행하면서 저널엔 B 의 digest 가 남고 resume 이 B 를
  마저 끝낸다. 그래서 in-memory 계획을 `write_plan` 과 같은 canonical 바이트로 직렬화해 대조한다.
- 모든 source 가 존재하고, 파일/디렉터리 구분과 `bytes`·`mtime_ns`·`sha256` 이 계획과 일치하는가
- 모든 archive 대상이 비어 있는가 (**바이트가 같아도 충돌** — 점유된 목적지는 지름길이 아니다),
  두 후보가 같은 대상을 주장하지 않는가, `ARCHIVE_MOVE` 에 target 이 있는가,
  **대상 경로의 조상 중 일반 파일이 없는가**(`create_dir_all` 이 apply 도중에 실패하면 그 앞
  후보들은 이미 변형된 뒤다)

**preflight 통과 전에는 파일시스템을 전혀 건드리지 않는다** — `--out` 디렉터리도, 저널도 만들지
않는다. 거부된 apply 뒤의 트리는 실행 전과 바이트 단위로 같다.

저널 `<out>/retention_apply.journal.jsonl`(jsonl, 줄마다 fsync):

```
{"event":"begin",...,"approval":...,"observe_root":...,"archive_root":...,"plan_path":...,"plan_sha256":...,"candidates":N}
{"event":"planned","rule_id":...,"path":...,"action":...,"bytes":...,"sha256":...}
{"event":"done","rule_id":...,"path":...,...,"moved_to":...}
{"event":"complete","applied":N,"bytes":B}
```

저널은 **apply 당 하나**다. 이미 저널이 있으면 새 apply 는 `create_new` 로 거부한다(끝내려면
`--resume`, 새로 하려면 옮겨라) — `begin` 이 두 개 쌓이는 경로를 원천에서 막는다.

저널을 읽을 때 거부하는 두 가지:

- **torn tail** — 이 도구가 쓰는 모든 레코드는 `\n` 으로 끝나고 fsync 된다. 마지막 줄에 `\n` 이
  없으면 끝나지 않은 write 다. `lines()` 는 그것도 온전한 레코드로 넘겨주므로, 반쪽짜리 `done` 을
  `done` 으로 읽는 최악의 답이 나온다 → `JournalInvalid{torn}`.
- **`begin` 2개 이상** — 한 파일에 두 apply 가 쓴 것이고 "이건 어느 계획인가"에 답이 하나가 아니다.
  첫 번째를 고르는 것은 두 진실 사이의 조용한 선택이다 → `JournalInvalid{ambiguous}`.

`--resume` 는 begin 줄에서 roots·plan 경로·plan digest 를 읽는다. **승인 줄이 다르거나 계획
문서가 바뀌었으면 거부**한다(같은 계획을 끝내거나, 아무것도 하지 않거나). resume 도 남은 후보에
대해 preflight 를 먼저 통과해야 한다. `done` 이 있는 후보는 건너뛰고, `planned` 만 있고 `done` 이
없는 후보(= 변형 직후 크래시)는 파일시스템으로 판정한다: DELETE 는 source 부재 = 완료,
`ARCHIVE_MOVE` 는 (source 없음 ∧ target 있음) = 완료 · (source 있음 ∧ target 없음) = 재시도 ·
둘 다 있거나 둘 다 없으면 **사람이 볼 일**로 거부한다.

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

### `bars_migration_report.v4.json`

```
schema_version  "bars_migration_report.v4"
observe_root · lake_root · symbol_master · id_scheme · dry_run · market_filter · since · limit
files[]       path · status(OK|SKIPPED) · reason · symbol · instrument_id · market · bar_set_id
              · bars · incomplete_sessions · incomplete_dates[] · price_scale · quality
              · gap_count · pit_available_at_ns · session
partitions[]  partition · market · period · dates · rows · incomplete_sessions · instruments
              · source_revisions[] · status(PLANNED|VERIFIED|MISMATCH) · generation
              · superseded_generation · bytes · detail
files_ok · files_skipped · rows_total · mismatches · unresolved_files · incomplete_sessions
· supersede
```

v2 = 파티션이 월이 되면서 `partitions[].date` 가 `period`(`YYYY-MM`) + `dates`(그 안의 거래일 수)로
갈라진 판본이다. 한 파티션이 한 날짜였던 v1 모양을 그대로 읽으면 `period` 를 잘린 날짜로 오해한다.
v3 = `id_scheme`·`symbol_master`·`files[].instrument_id`·`unresolved_files` 추가. `--symbol-master`
를 주면 행의 `instrument_id` 가 더 이상 파일의 `symbol` 이 아니므로, 둘을 같다고 읽던 소비자에게는
말해 줘야 한다.
v4 = `INCOMPLETE_SESSION` 집계(`files[].incomplete_sessions`·`incomplete_dates`,
`partitions[].incomplete_sessions`, 전체 `incomplete_sessions`)와 `--supersede` 결과
(`partitions[].superseded_generation`, `supersede`) 추가.

### `symbols_bootstrap_report.v1.json`

```
schema_version  "symbols_bootstrap_report.v1"
source · source_id · source_revision · market · provider_id · period · dry_run · valid_from_ns
resumed_after  이 실행 전에 원장이 이미 갖고 있던 최고 id(없으면 null)
assignments[] instrument_id · venue · symbol · name · event_id      (정렬된 심볼 순)
skipped[]     symbol · reason
minted · skipped_count · generation · lake_root
```

시계를 읽지 않는다(모든 시각이 문서의 `fetched_at_utc`) → 같은 파일을 두 번 돌리면 바이트가
같은 보고서가 나온다.

### `retention_plan.v1.json`

```
schema_version  "retention_plan.v1"
observe_root · archive_root · as_of_utc
params        as_of_ns · dart_ttl_days · tmp_age_days · keep_generations
rules[]       rule_id · description · count · bytes
  candidates[] path · is_dir · action(DELETE|ARCHIVE_MOVE) · bytes · mtime_ns/_utc · sha256
               · reason · archive_target
  protected[]  path · bytes · reason
  blockers[]   판정 불가 사유 (비어있지 않으면 후보 집합이 의도적으로 불완전하다는 뜻)
  notes[]      후보가 아닌 관측 (R4 가 여기 산다)
total_candidates · total_bytes
```

`retention_plan.v1.json` 은 읽기도 된다(`retention::read_plan`, `deny_unknown_fields`) — resume 이
저널의 `plan_sha256` 과 대조해 같은 계획만 재개하기 때문이다.

### `retention_apply.journal.jsonl` / `ApplyReport`

저널 줄 = 위 §1 참조. `apply`/`resume` 반환값은
`schema_version("retention_apply.v1") · approval · journal · applied[]{rule_id, path, action,
bytes, moved_to, already_done} · bytes(이번 실행이 비운 바이트) · resumed(이미 done 이던 수)`.

---

## 3. 승인 파일 규칙 (`--apply` 게이트)

`retention --apply` 는 `--approval-file <path>` 가 필요하고, 그 파일 내용은 앞뒤 공백을 제거했을 때
**정확히 한 줄**이어야 한다.

```
APPROVED-BY-OWNER 2026-09-21
```

거부 대상: 파일 없음 · 빈 파일 · 두 줄 이상 · 다른 문구(`APPROVED BY OWNER`) · 날짜 없음 ·
`YYYY-MM-DD` 아닌 날짜 · 존재하지 않는 날짜(`2026-02-30`). 거부는 `ApprovalRefused` 전용 오류이며
파일을 하나도 건드리지 않는다. 계획이 트리와 어긋나면(경로 소실·identity 변화·아카이브 충돌)
**preflight 단계에서 변형 0건으로** 멈춘다 — 낡은 계획은 다시 만들어야 한다. resume 은 저널을
연 것과 **같은 승인 줄**을 요구한다.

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

### 미완결 세션 (`INCOMPLETE_SESSION`)

`as_of` 는 파일 전체에 하나다. 그날 정규장이 끝나기 전(또는 열리기도 전)에 뜬 스냅숏이 담은 그날 봉은
완결 D1 이 아니다 — legacy US 캐시(`US_AS_OF`)는 장중에 갱신됐다. `as_of` 가 그 봉 날짜의 세션 완료
(`session_close_ns`: KR 15:30, US 16:00, NYSE 조기폐장일 13:00 — 런타임 `session_interval` 이 D1 을
끝내는 분과 같은 세션표) 보다 이르면 그 봉은 **쓰지 않고** 파일 보고에 `incomplete_sessions` 와
`incomplete_dates` 로 센다. 가격 scale 은 여전히 범위의 모든 봉으로 정하므로 한 봉을 빼도 나머지의
scale 은 바뀌지 않는다. 모든 봉이 미완결이면 그 파일은 `SKIPPED`(`INCOMPLETE_SESSION: …`).
lake 의 D1 리더(`stock-host` `lake_daily::daily_fact`)는 이런 행을 `available < occurred` 로 거부하므로,
이 규칙 이전에 커밋된 generation 은 러너 백필을 통째로 막는다.

### 세대 교체 (`--supersede`)

이 규칙 이전에 커밋된 generation 은 그 행을 들고 있어 재시도 규칙이 교정된 계획을 거부한다.
`--supersede` 를 주면 커밋된 generation 이 계획과 다를 때 행 단위로 비교해, **커밋된 행 = 계획 행 +
이번 실행이 `INCOMPLETE_SESSION` 으로 뺀 행** 이 정확히 성립할 때만(나머지 행은 모든 컬럼이 같고,
계보는 계획의 것 + 거기서 행이 전부 빠진 파일의 revision) 계획을 **다음** generation 으로 커밋한다
(`expected_prev` = 현재 generation, 보고서 `superseded_generation` → `generation`). 그 밖의 차이는
전부 `MISMATCH`, 아무것도 쓰지 않는다. 이전 generation 파일은 지우지 않는다(lake 보존·GC 규칙).
계획과 이미 같은 파티션은 보통의 재시도 경로다. dry-run(기본)도 같은 비교를 하고 `--apply` 가 할
일을 `detail` 에 적는다.

---

## 5. 실측 (2026-09-21, dry-run, 실제 `data/observe`)

```
inventory  86,880 files / 13.77 GB   (6.1s)
  BARS 1,584 / 0.190GB · FEATURES_CANDIDATE 54 / 0.020GB · DECISIONS_CANDIDATE 116 / 0.433GB
  RAW_ARCHIVE 85,031 / 7.094GB · LOG 29 / 0.333GB · GENERATIONAL_SQLITE 18 / 5.248GB
  ORPHAN_TMP 15 / 0.453GB · UNMAPPED 33 / 0.001GB (루트 소형 json 33종, 전부 그룹으로 열거)

bars --dry-run  files_ok=1155 files_skipped=0 partitions=88 rows=794,854 mismatches=0 (9.5s)
  월 파티션 88 = KR 38 + US 50 (2022-08 ~ 2026-09). 파티션 안의 거래일 수 합계 = 1,774 로
  일 파티션이던 판본의 개수와 같다(= 행이 옮겨간 것이 아니라 묶인 것). 한 파티션 최대 23,135행.

retention --as-of 2026-09-21T09:00+09:00  candidates=18 / 1.086GB (19.4s — 후보 digest 계산 포함)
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

골든 3종(44 테스트):

- `tests/golden_inventory.rs` — 8클래스 합성 트리, 클래스·바이트·rule 분해, UNMAPPED 그룹, 빈
  클래스 0 유지, 결정론(2회 동일 + 디스크 바이트 동일), 규칙 문서 검증(중복 id·미지 클래스·잘못된
  schema·빈 패턴), glob 의미.
- `tests/golden_bars.rs` — 세션 개장 시각(KR·US EDT/EST), dry-run = lake 파일 0, scale 0/4 ·
  gap>0 DEGRADED · 5자리 SKIP, apply → VERIFIED + 재읽기 ts 대조, **재실행 generation 불변 + 파일
  추가 0**, 원본 변경 시 MISMATCH(덮어쓰기 없음), 필터 3종, 이름/내용 불일치·`as_of` 부재·JSON
  파손 SKIP, 리포트 파일명.
- `tests/golden_retention.rs`(25) — 계획: 세대 4개 중 후보 2, pointer 가 가리키면 최고령도 보호,
  파싱 실패 = 디렉터리 전체 차단, TTL·tmp 경계 1ns, R4 보고 전용, 결정론, 승인 파일 6종 거부.
  적대(half-apply 방지): `later_archive_collision_leaves_every_source_untouched` ·
  `an_identical_file_already_in_the_archive_is_still_a_collision` ·
  `later_missing_source_leaves_every_source_untouched` ·
  `a_changed_candidate_is_refused_before_any_mutation`(size·content·mtime 3종 — content 는 길이와
  mtime 을 유지한 채 바이트만 바꿔 digest 만이 잡는 경우) · `preflight_failure_lists_every_reason`
  (동시 3건 전부 열거) · `a_blocked_rule_refuses_the_apply_...` ·
  `a_refused_preflight_creates_nothing_at_all`(out 디렉터리에 새 파일 0, 없던 out 은 생성조차 안 됨) ·
  `an_archive_parent_that_is_a_file_is_caught_before_any_mutation` ·
  `applying_a_plan_that_is_not_the_document_on_disk_is_refused`.
  저널·재개: `a_resumed_apply_skips_done_and_finishes_the_rest`(중단 후 done 2 skip, done 줄 총 4,
  begin 1) · `a_resume_reconciles_a_candidate_that_was_announced_but_never_confirmed` ·
  `a_resume_refuses_a_different_approval_or_an_edited_plan` ·
  `a_journal_with_two_begin_records_is_ambiguous_and_refused`(기존 저널 = apply 거부 + 수작업 2 begin =
  ambiguous) · `a_journal_whose_last_record_is_torn_is_refused`(개행 절단 → torn, 복구하면 재개 가능).
  바이너리: `--apply` 승인 없음 → exit 2, dry-run 계획 작성.

# 사유 코드 레지스트리 설계 (84, 2026-10-14)

> 근거: 구조 제안서 `docs/research/2026-10-14-architecture-simplification.md` §2-3 "사유 코드 한 목록" · §4-0 ① · §4-1 ②(기능 보존 대응표, 동의어를 합칠 때 옛 코드는 별칭으로 남김), de 판단 층 설계 §8(`wk/de-codemap` 2d6044059). 담당 = 84(레지스트리·데스크). 판단 층 = de, 특징 층·리포트 계약 = 8f, 경계 문서·병합 = 리드.
> 상태: **형식 초안(코드 전)**. de·8f 와 형식을 맞춘 뒤 확정한다. 빌드·시험은 마지막 한 번(§4-0).
> 조사: `docs/research/2026-10-14-reason-code-inventory.csv` — 사유형(core·ctx) Rust 정의 + Python 공유 코드 2,484행. 키워드·경로 기반 추정이라 실마리일 뿐, 각 행의 최종 판정은 레지스트리 TOML 의 별칭이 정본이다(§6).

## 0. 한 줄 요약

사유 코드는 **TOML 한 벌(소유 기계별 파일)** 이 정본이고, 거기서 Rust `enum Reason`(+ 인자 있는 `ReasonRef`)과 데스크 사전 JSON 을 생성한다. 코드 문자열은 전역에서 하나이고, 옛 문자열은 전부 **별칭**으로 남아 테이프·측정·옛 기록·데스크가 계속 읽는다. 입력이 없거나 늦거나 못 읽은 계열(지금 철자 7종, 170여 개)은 **입력 상태 가족 7개 × 입력 이름**으로 접는다.

## 1. 실측 (조사 2026-10-14, 기준 bc020e2e5 + 02 커밋)

| 항목 | 수 |
|---|---|
| Rust SCREAMING_SNAKE 문자열(상태·모드·태그 포함) | 3,496 |
| 그중 const 로 정의된 것 / 사유형(core) | 836 / 약 260 |
| 사유 낱말을 가진 것(core, 정의 방식 무관) | 1,296 |
| 한국어(글로서리)가 있는 비율 | 약 25 % (core 329/1,296) |
| Python 과 Rust·데스크가 같이 쓰는 코드 | 172 |
| 실행 중 조립되는 코드: `CODE:{꼬리}` / 밑줄 조립 | 113곳(42파일) / 23곳 |
| 같은 문자열이 데스크 글로서리 여러 도메인에 | NOT_READY 13 · UNKNOWN 12 · READY 10 |

대표 중복: `NoTradeReason` 9코드 3중 정의(stock-runtime 정본 · stock-host runtime.rs · attribution/kernel.rs) · 전략 수명 거부 6종 host 재선언 · BrokerRefusal 2곳 · BreakVerdict 2곳 + 데스크 세 번째 철자 · 입력 없음 철자 7종(`*_UNREADABLE` ~50 · `*_MISSING` 75 · `*_NOT_READ` 18 · `*_UNAVAILABLE` 14 · `*_NOT_PRODUCED` 12 · `*_NOT_READY` 7 · `*_ABSENT`·`NO_*`) · STALE 변형 10곳+ · 거부 철자(REFUSED/REJECTED/DENIED) 혼용.

## 2. 형식

### 2-1. 정본 파일

`rust/stock-reasons/registry/<owner>.toml` — 소유 기계(§2-4)마다 한 파일. 새 crate `stock-reasons` 는 의존이 없다(serde 만). 표·효과기·생산자·데스크가 모두 이 crate(또는 생성 JSON)를 읽는다.

```toml
# rust/stock-reasons/registry/zone.toml
[owner]
id = "zone"
ko = "존 기계"

[[reason]]
code     = "PM_ZONE_BREAKOUT"
ko       = "존 돌파 — 손절 올림 · 다리 회수 · 불타기 요청"
detail   = "보유 lot 의 감시 존을 M15 종가가 상단 위로 닫았고 거래량 조건을 채웠다"
kind     = "decision"
severity = "notice"
measure  = ["pm_events"]
evidence = ["m15_close", "band_hi", "rvol_session"]   # 판단 층 술어·특징 이름(8f 레지스트리)

[[reason]]
code     = "ZONE_REJECT_BEFORE_START"
ko       = "기계 시작 전 존 거부 — 기록만"
kind     = "record"
severity = "info"
measure  = ["pm_events"]
```

### 2-2. 필드

| 필드 | 필수 | 뜻 |
|---|---|---|
| `code` | 예 | 전역 유일. 새 코드 = `<기계>_<사건>[_<세부>]`(de §8). 지금 쓰는 이름은 그대로 둔다(테이프·측정 호환) — `legacy = true` 로 이름 규칙 검사에서 뺀다 |
| `ko` | 예 | 화면 한 줄(한국어, 40자 안팎). 인자를 `{input}`·`{gate}` 처럼 끼울 수 있다 |
| `detail` | 아니오 | 툴팁 문장(조건·근거를 사람 말로) |
| `kind` | 예 | §2-3 어휘 |
| `severity` | 예 | §2-3 어휘 |
| `owner` | 파일에서 | 소유 기계·단계(§2-4) — 파일의 `[owner].id` |
| `measure` | 예(빈 목록 허용) | 이 코드를 세는 측정 묶음(§2-5). 측정 코드는 자기 목록을 따로 두지 않고 이 필드를 읽는다 |
| `evidence` | 아니오 | 이 코드를 낸 입력: 술어·특징 이름(8f) 또는 입력 id(§2-6). 데스크 "근거" 칸 |
| `args` | 아니오 | 인자 스키마(§2-7). 있으면 가족 코드 |
| `aliases` | 아니오 | 이 코드로 읽히는 옛 문자열(전역 유일, §2-8) |
| `markets` | 아니오 | `["KR"]`·`["US"]` — 한 시장 전용일 때만(없으면 둘 다). 한 시장 전용은 이유(`market_note`)를 같이 적는다 |
| `retired` | 아니오 | 더 이상 내지 않는 코드(옛 기록 읽기용으로만 남음) — 날짜·대체 코드 |

### 2-3. `kind` · `severity` 어휘(닫힌 목록)

`kind` — 이 코드가 무엇인가(데스크가 어디에 그리나):

| kind | 뜻 | 데스크 자리 |
|---|---|---|
| `decision` | 표 행이 고른 행동의 사유 | 봇 판단 · 타임라인 |
| `wait` | 조건 미충족·대기(정상 흐름) | 기다리는 자리 · 후보 줄 |
| `refuse` | 게이트·안전·자본 거부 | 봇 판단(막힘) |
| `unjudged` | 모름 때문에 판정 중단(`UNJUDGED`) | 봇 판단 + 원인 원자 |
| `data_gap` | 입력 상태(§2-6) | 빈 칸 사유 줄 · 근거 절 |
| `fault` | 계약 위반·불일치·오류 | 시스템 · 주의 띠(이 종목·매매에 걸릴 때만) |
| `record` | 기록 전용(행동 없음) | 타임라인(접힘) |

`severity` — 얼마나 볼 일인가(데스크 표현):

| severity | 표현 |
|---|---|
| `info` | 흐린 글 |
| `notice` | 기본 글 |
| `warn` | `--warn` 표지 + 원인 |
| `critical` | `--crit` + 아이콘 + 문구, 주의 띠 후보 |

### 2-4. 소유 기계·단계 어휘

de 기계(§3): `candidate` · `scenario` · `entry` · `gate` · `arbitration` · `position` · `pm` · `zone` · `invalid` · `exit` · `extended` · `ladder` · `judge`(표 로드·`UNJUDGED`).
그 밖의 단계: `collect`(수집기·테이프) · `lake` · `feature`(8f 특징 층) · `universe` · `scan` · `exec`(execd·주문) · `reconcile` · `broker` · `disclosure` · `report`(기업 리포트) · `desk`(조회 모델 조립) · `ops`(예약 작업·설치·부팅).
한 코드 = 한 소유자. 두 기계가 같은 뜻을 쓰면 정의는 한 곳(먼저 내는 쪽)에 두고 다른 쪽은 그 코드를 쓴다.

### 2-5. 측정 묶음(8f·측정과 이름 확정)

`no_trade`(지금 `NoTradeReason` 9 — 이 묶음의 정본은 그대로 stock-runtime 순서 계약을 따른다) · `entry_funnel` · `exit_attribution` · `pm_events` · `data_health` · `ops_alert`. 묶음 안 순서가 계약인 곳(`NoTradeReason::ALL`)은 레지스트리에 `order` 를 둔다 — 생성된 `ALL` 이 그 순서를 지키고, 새 코드는 끝에만 붙는다.

### 2-6. 입력 상태 가족 — 철자 7종을 접는다

입력이 없거나 늦은 계열은 사유가 7가지뿐이고, 달라지는 것은 **어느 입력이냐**다. 그래서 코드가 아니라 인자로 뺀다:

| 코드 | 뜻 | 인자 |
|---|---|---|
| `INPUT_MISSING` | 생산자는 돌았는데 그 행·값이 없음 | `input`, `as_of?` |
| `INPUT_NOT_PRODUCED` | 생산자가 아직 안 돌았거나 이 입력을 만들지 않음 | `input`, `producer?` |
| `INPUT_UNREADABLE` | 읽기·해석 실패(파일·스키마·파싱) | `input`, `error?` |
| `INPUT_STALE` | 있지만 기준 시각보다 오래됨 | `input`, `as_of`, `limit` |
| `INPUT_PARTIAL` | 일부만 | `input`, `have`, `want` |
| `INPUT_CONFLICT` | 원천끼리 어긋남 | `input`, `sources` |
| `INPUT_UNSUPPORTED` | 제도·원천상 이 시장·종목에 없음(미국 투자자별 수급 같은 경우만) | `input`, `market`, `why` |

입력 이름은 `registry/inputs.toml` 한 목록 — **원천 이름 사전(G8)을 겸한다**:

```toml
[[input]]
id     = "kr_flow"
ko     = "국장 투자자 수급"
source = ["investor_flows"]          # 조회 모델·근거 구획의 원천 id
[[input]]
id     = "kr_consensus"
ko     = "국장 컨센서스"
source = ["FHKST663300C0", "FHKST663400C0"]
```

옛 코드는 고정 인자를 가진 별칭이 된다: `FLOW_NOT_READ` → `INPUT_UNREADABLE{input=kr_flow}`, `KR_FLOW_NOT_READ` → 같은 것, `FLOWS_MISSING` → `INPUT_MISSING{input=kr_flow}`. 사이트마다 원래 뜻(못 읽음·없음·안 만듦)을 확인해 고른다 — 철자만 보고 합치지 않는다. 지금 `NoTradeRecord::data_quality` 가 이미 "사유 1 + 어느 입력" 모양이라 같은 결이다.

### 2-7. 가족 코드(인자) · 전선 형식

```toml
[[reason]]
code     = "TAPE_STALE"
ko       = "분봉 테이프 늦음 — {seen_ms}ms 전 값"
kind     = "data_gap"
severity = "warn"
args     = { seen_ms = "u64" }
legacy_form = "TAPE_STALE:seen_ms={seen_ms}"
```

- 인자 타입: `u64` · `i64` · `dec` · `date` · `ts` · `text` · `input`(inputs.toml id) · `reason`(다른 레지스트리 코드) · `atom`(판단 층 원자 이름, de) · `row`(표 행 id, de) · `[t]`(목록) · 뒤에 `?` = 선택.
- JSON 전선: `{"code":"INPUT_STALE","args":{"input":"kr_flow","as_of":"2026-10-13","limit":"1d"}}`. 인자 없는 코드는 문자열 하나 그대로(`"PM_ZONE_BREAKOUT"`) — 지금 직렬화와 바이트 같음.
- 문자열만 들어가는 자리(SQLite CHECK 열·테이프 `reason`)는 `legacy_form` 으로 쓰고 `ReasonRef::parse_legacy` 가 되읽는다. 지금 흩어진 `format!("{CODE}:{tail}")` 113곳은 `legacy_form` 하나로 모인다.
- 조립 코드 중 사유가 아닌 것(`SETUP_{setup}_{timing}` 같은 태그·`{prefix}_DETECTED` 엔진 이름)은 레지스트리 밖이다(§6 "범위 밖").

### 2-8. `UNJUDGED`(de §5-1·§8)

```toml
[[reason]]
code     = "UNJUDGED"
ko       = "판정 못 함 — {row} · 모르는 조건 {atoms}"
kind     = "unjudged"
severity = "warn"
args     = { machine = "text", row = "row", atoms = "[atom]", causes = "[reason]" }
legacy_form = "UNJUDGED:{row}:{atoms}"
```

`causes` 는 원자마다의 모름 원인 코드(대부분 §2-6 입력 상태 — 예: A11 의 `M1_LANE_EMPTY` → `INPUT_MISSING{input=m1_lane}`). 데스크는 원자 이름(8f 술어 사전의 한국어)과 원인 한 줄을 그대로 보인다.

### 2-9. 별칭

- **전역 별칭**: `aliases = ["FLOW_NOT_READ"]` — 어디서 나와도 같은 뜻인 옛 문자열. 전역 유일, 정본 코드와도 겹치지 않음.
- **범위 별칭**: 같은 문자열이 자리마다 뜻이 다른 경우(`NOT_READY` 13곳). `registry/scoped_aliases.toml`:
  ```toml
  [[scoped]]
  field  = "runner.lane_cause"          # 데스크 글로서리 도메인 또는 조회 모델 필드 경로
  legacy = "NOT_READY"
  code   = "INPUT_NOT_PRODUCED"
  args   = { input = "m1_lane" }
  ```
- 별칭은 **읽기 전용**이다: 생성된 Rust 는 정본 코드만 낸다. 테이프·측정·옛 SQLite 행·옛 lake 행을 읽을 때 별칭이 정본으로 접힌다.
- 재생 비교(§4-1 ④)는 양쪽 사유를 별칭으로 정규화한 뒤 비교한다 — 이름만 바뀐 사유는 "설명된 차이"로 자동 분류.

## 3. 생성물

| 대상 | 무엇 | 위치 |
|---|---|---|
| Rust | `enum Reason`(serde rename = 코드) · `ALL`(묶음 순서 계약 포함) · `code()` · `ko()` · `severity()` · `kind()` · `owner()` · `measure()` · `from_code()`(모르는 문자열 = 오류) · `ReasonRef { code, args }` · `parse_legacy()`(별칭·`legacy_form`) | `stock-reasons`(build.rs 가 TOML 을 읽어 생성) |
| 데스크 | `reasons.v1.json`(코드 → ko·detail·kind·severity·owner·args·aliases, scoped, inputs) + 읽는 함수 `reasonTerm(ref, field?)` | `ui/desk/src/lib/generated/reasons.v1.json` · `ui/desk/src/lib/reasons.ts` |
| Python | 같은 JSON 을 읽는 시험만(Python 리터럴 ⊂ 정본 ∪ 별칭) | `tests/unit/` |

- 생성 JSON 은 커밋한다. Rust 시험 하나가 "TOML → JSON" 을 다시 만들어 커밋본과 바이트 비교한다(갱신은 `STOCK_REASONS_UPDATE=1`, 골든과 같은 방식).
- 데스크 `glossary.ts` 의 사유 도메인(사유 코드를 옮기던 도메인)은 이 JSON 으로 옮기고 지운다(뜰채). 상태·태그·라벨 같은 사유 아닌 어휘는 글로서리에 남는다.
- 각 crate 의 `pub const X: &str = "X";` 와 거울 정의(NoTradeReason 3중 등)는 `stock_reasons::Reason::X` 로 바꾸고 지운다. 단계 경계 타입(리드)의 사유 필드는 `String` 이 아니라 `Reason`/`ReasonRef`.

## 4. 검사(빌드 때, 마지막 한 번 빌드에 포함)

1. 코드 전역 유일 · 별칭 전역 유일 · 별칭 ∩ 정본 = ∅ · 범위 별칭 (field, legacy) 유일.
2. 필수 필드 · `kind`·`severity`·`owner`·`measure` 어휘 안 · `ko` 비어 있지 않고 한글 포함 · 영어 코드 낱말이 `ko` 에 없음.
3. 새 코드(`legacy` 아님) 이름 규칙 `<OWNER 접두>_…`.
4. `args` 타입 어휘 안, `ko`·`legacy_form` 의 `{자리}` 가 전부 `args` 에 있음, `input` 인자의 고정값이 inputs.toml 에 있음.
5. 순서 계약 묶음(`no_trade`)의 `ALL` 이 커밋된 순서와 같음(끝에 붙이기만 허용).
6. 생성 JSON = 커밋본.
7. 저장소 불변식(새 시험): `rust/` 에서 사유 자리(`reason:`·`cause(`·`Refusal::new(`·`code:` 등)에 문자열 리터럴로 SCREAMING_SNAKE 코드를 쓰면 실패 — 레지스트리를 거치지 않는 새 코드 차단(pykrx 격리 시험과 같은 방식).
8. de 표 로드: 모든 `code`·`hold` 이유·`record` 코드가 `Reason::from_code` 로 풀림(de §9-6).

## 5. 동의어 정리 규칙과 첫 판정

규칙: ① 뜻이 같고 근거 입력도 같으면 하나로(나머지는 별칭) ② 근거가 다르면 둘 다 남긴다(철자만 비슷한 것은 합치지 않음) ③ 입력 상태는 §2-6 가족으로 ④ 정본 이름은 먼저 내는 기계의 이름, 같으면 측정·테이프에 이미 저장된 쪽 ⑤ 사유가 아닌 상태·태그는 범위 밖.

| 묶음 | 판정(초안) |
|---|---|
| NoTradeReason 9 × 3곳 | 정본 = stock-runtime 순서 그대로, 레지스트리 `no_trade` 묶음으로. host runtime.rs·kernel.rs 거울 삭제 |
| 전략 수명 거부 6(CALENDAR_UNKNOWN·KERNEL_REFUSED·DOMAIN_REFUSED·INSTANT_REGRESSION·PACKAGE_MISMATCH·HORIZON_MISMATCH) | 정본 = stock-strategy, host 재선언 삭제 |
| BrokerRefusal(PERMANENT_REJECT·RATE_LIMIT·AUTH) | 정본 = stock-execution, host execution.rs 거울 삭제 |
| BreakVerdict 5 × 2 + 데스크 `VERIFIED_` 접두 | 정본 = stock-domain(판정 저장 쪽), stock-data 는 그것을 씀, 데스크 접두 철자는 범위 별칭 |
| 입력 없음 7철자 ~170개 | §2-6 가족 + 입력 이름. 사이트별로 뜻 확인 뒤 별칭(§6) |
| STALE 변형(STALE 10곳·DATA_STALE·EVIDENCE_STALE·STALE_CACHE·EXPIRED 4곳·입력별 *_STALE ~15) | 입력이 늦은 것 → `INPUT_STALE{input}`. 후보·초안의 유효기간 만료(`EXPIRED`·`EXPIRED_DRAFT`·`STALE_DRAFT`) → `CANDIDATE_EXPIRED`·`SCENARIO_DRAFT_EXPIRED` 로 나눔(근거가 다름). `TRUTH_LAPSED`(브로커 진실 갱신 끊김)는 reconcile 고유로 유지 |
| 거부 철자(CANCEL_REFUSED/CANCEL_REJECTED, EXECUTION_FRAME_REFUSED/_REJECTED/FRAME_REJECTED/EXECUTION_PROTOCOL_REJECTED) | 브로커가 거절 = `*_REJECTED`, 우리 쪽이 안 보냄 = `*_REFUSED` 로 뜻을 고정하고 사이트별로 재분류 |
| 패키지 없음 5–6철자(NOT_LOADED·UNREADABLE·NOT_READY·UNAVAILABLE·NOT_ACTIVE·NOT_STEPPING) | 로드 실패 = `INPUT_UNREADABLE{input=package}`, 배포에 없음 = `INPUT_NOT_PRODUCED{input=package}`, 배포에 있으나 꺼짐 = `GATE_PACKAGE_INACTIVE` — 단계가 달라 둘 이상 남을 수 있음 |
| 시세·봉 없음(QUOTE_ABSENT·QUOTE_MISSING·NO_QUOTE · NO_BARS·BARS_MISSING·BARS_UNREADABLE·BARS_SHORT·D1_BAR_MISSING) | `INPUT_*{input=quote|bars_<tf>}`, `BARS_SHORT` 는 `INPUT_PARTIAL{have, want}` |
| 판정 못 함(UNJUDGEABLE·NOT_JUDGED·SETUPS_UNJUDGED:{why}·NOT_PREVIEWED 묶음·RUNNER_NOT_READ/RUNNER_NOT_READY) | `UNJUDGED`(§2-8) 하나 + 원인. 게이트 미리보기 `NOT_PREVIEWED_CODES` 11은 gate 기계의 `wait`/`unjudged` 로 재분류 |
| 재생·연구 모드 코드(IDEAL_PIT_REPLAY 등)·후보 태그·티어 | 사유 아님 — 범위 밖(상태 어휘). 거울 정의 정리는 해당 담당 |

## 6. 기능 보존 대응표

- 조사표(`2026-10-14-reason-code-inventory.csv`)의 모든 행이 레지스트리 TOML 어딘가에 들어간다: 정본 `code` 이거나, 전역·범위 `aliases` 이거나, "범위 밖(사유 아님)" 목록 `registry/out_of_scope.toml`(문자열 + 이유 한 줄)이다. 셋 중 어디에도 없는 문자열이 남으면 검사 실패 — 이것이 §4-1 ② 의 대응표다.
- 생성기가 `docs/research/2026-10-14-reason-code-mapping.csv`(옛 문자열 · 정의 위치 · 정본 코드 · 고정 인자 · 판정 이유)를 같이 내고, 리드 정적 대조와 재생 비교가 이 표를 쓴다.
- 의도적으로 없애는 사유는 `retired` 에 대체 코드와 근거(정민님 결정·리드 결정 날짜)를 적는다. 대응 없는 옛 코드는 지우지 않는다.

## 7. 소비자 계약

- **de 판단 층**: 표 로드 때 `Reason::from_code`, `Decision.code: Reason`, `UNJUDGED` 는 §2-8 인자. 행동 `record(code)`·`hold(reason)`·`refuse(gate, reason)` 의 인자 타입 = `Reason`/`ReasonRef`.
- **8f 특징·술어 레지스트리**: 술어·특징 이름은 8f 레지스트리가 정본, 이 레지스트리의 `evidence`·`atom` 인자는 그 이름을 참조만(한국어 이름도 8f 쪽). 모름 원인 코드는 이 레지스트리(§2-6).
- **측정**: `measure` 필드로 묶음을 읽는다(측정 코드 안 목록 삭제).
- **데스크**: 모든 사유 칸은 `reasonTerm({code, args}, field)` 하나로 그린다 — 정본 → 범위 별칭 → 전역 별칭 순으로 찾고, 그래도 없으면 원 코드 + "번역 없음"(숨기지 않음, 지금 규칙). 인자는 `ko` 자리에 끼우고, `input`·`atom` 인자는 각 사전의 한국어로.
- **생산자 문장(G1)**: 조립 문자열 대신 `{code, args, detail}` — `detail` 은 사람이 쓴 보충 한 줄(코드·영어 금지).

## 8. 이행(중간 빌드 없음)

1. 이 형식 de·8f 합의 → 확정.
2. `stock-reasons` crate + build.rs 생성기 + 검사(§4) + 생성 JSON.
3. TOML 채우기: 소유 기계별로 조사표를 훑어 정본·별칭·범위 밖 판정(사이트 뜻 확인). de 표가 쓰는 코드(PM_ZONE_* 등)는 de 와 같이.
4. Rust 사이트 교체(const·거울 삭제, 경계 타입 사유 필드 `Reason` 화) — 각 영역 담당이 자기 crate 를 바꿀 때 같이, 84 는 stock-host surface_http·데스크 데이터·수집기 쪽.
5. 데스크: `reasons.ts` + 글로서리 사유 도메인 이전·삭제.
6. 마지막 한 번 빌드·시험·재생 비교(별칭 정규화).

## 9. de · 8f 에 묻는 것

- de: ① 필드 셋(§2-2) 충분한가 — 특히 `kind` 어휘(§2-3)와 de 행동 어휘(`hold`·`refuse`·`record`)의 대응 ② `UNJUDGED` 인자 모양(§2-8)과 `legacy_form` ③ PM_* 기존 이름 목록을 레지스트리 첫 판에 그대로 넣을 범위.
- 8f: ① 입력 상태 가족(§2-6)을 특징 층 모름 원인으로 그대로 쓸 수 있나 — 입력 id 와 특징 레지스트리 원천 이름을 한 목록(inputs.toml)으로 할지 ② 측정 묶음 이름(§2-5) ③ 리포트 `inputs[].cause` 코드도 이 레지스트리로(지금 report/bundle 의 `*_MISSING`·`*_NOT_PRODUCED` 다수가 글로서리 없음).

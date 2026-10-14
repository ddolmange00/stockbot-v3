# 특징 층 설계 — 레지스트리 · 축 · 이중 시간축 · 엔진 · 쿼리 (8f, 2026-10-14)

> 근거: 리드 제안서 `2026-10-14-architecture-simplification.md` §2-1 · §2-4(정민님 07:5x — 축 수를 정하지 않고 따로 움직이는 축마다 이름 붙은 차원, 희소, 축 선택 근거 = 없애는 분기) · §4-0 · §4-1(기능 보존) · STAGE-BOUNDARIES(§1 crate, §3 술어 표) · 정민님 07:3x '뜰채'.
> 짝 문서: 술어 표 `2026-10-14-feature-predicates.md`(§3 경계, de 와 확정) · 기능 보존 대응표(현재 계산 전수) `2026-10-14-feature-inventory.md`.
> 기준 트리: 태그 `pre-restructure-20261014`(96f3731d4) 병합 트리(C:\t\5a-brief).

## 0. 한 줄

시장 특징은 **하나의 레지스트리**(이름·TF·창·warmup·지식 시각 규칙·계산·원천·반올림)가 정의하고, **하나의 엔진**이 그 정의대로 종목 × 특징 열을 이중 시간축(사건 시각 × 지식 시각) as-of 로 계산해, 판단 층(술어 열)·스캔·점수·리포트·데스크에 같은 값을 준다. 같은 계산의 두 번째 구현은 없다: 지금의 흩어진 지표(SMA 5벌·ATR 커널 4 + 변환 9곳·VWAP 넷·세션 창 12곳·지식 시각 거름 60여 곳)는 레지스트리 항목 하나씩으로 모이고, 옛 구현은 같은 작업에서 지운다(대응 없는 줄은 남김).

## 1. 경계와 crate

| 무엇 | 어디 | 이유 |
|---|---|---|
| 레지스트리 **명세**(`FeatureSpec` 확장) + **TOML 읽기·명세 수준 검사** | `stock-data::feature_registry`(있음, 확장) | 패키지 컴파일러(stock-strategy)가 지금처럼 읽힌 `FeatureRegistry` 를 받아 타입 검사한다 — 읽기를 아래 crate 에 두어야 순환이 없다(stock-strategy 는 stock-features 에 의존할 수 없음). 커널 **결합**(이름 → 함수)만 stock-features |
| 커널(수식: 이동평균·ATR·스윙·존·띠·확인·셋업 판정) | `stock-data`(있음, 그대로) | 수식은 한 곳 — 특징 층은 커널을 **부른다**, 다시 쓰지 않는다 |
| **엔진**(레인·열 저장, 증분 갱신, as-of, DAG, 질의, 술어 열 공급, U 원인 맵) | 새 crate **`stock-features`** → stock-domain · stock-data · stock-strategy(Lane) · stock-reasons | STAGE-BOUNDARIES §1 승인. stock-data 에 두면 Lane(stock-strategy) 때문에 순환, stock-analysis 는 lake·리포트를 러너 경로에 끌어옴 |
| 술어 평가 | `stock_strategy::eval`(de, S1 6aae602ed·4f7b49e57) — `Program::compile_with` + `evaluate_columns` | 두 번째 평가기 금지. 특징 층은 자기 `Binder`(특징·매개변수 이름표)로 술어 정의식을 컴파일하고 `ColumnInput` 을 만든다 |
| 입력(봉·사실·체결·호가) 공급 | stock-host(스케줄러·입출력) | 특징 층은 host·stream 을 import 하지 않는다 — host 가 typed 사건으로 넘긴다 |
| 소비 | stock-judge(술어 열만), host 스캔·발견·점수, 리포트 빌더, 데스크 조회 | 소비자는 이름으로만 읽는다 |

Cargo: 새 멤버 `rust/stock-features` 를 workspace 에 더하고, 의존은 기존 workspace 패키지(arrow 58, serde, thiserror …)만 — 새 외부 패키지 0. Cargo.lock 은 손대지 않는다(리드가 병합 때 `cargo metadata --offline` 으로 멤버 항목 생성·새 외부 패키지 없음 확인).

## 2. 축 표 — 따로 움직이는 차원마다 이름 하나

축은 "그 축이 없으면 코드에 분기가 생기는가"로 고른다. 저장은 희소(값이 있는 칸만).

| 축 | 값 | 없애는 분기·중복 (지금 위치 → 대응표) | 저장 |
|---|---|---|---|
| **종목** `instrument` | KR·US 유니버스(합 ≈ 5천) — 사전 색인 u32 | 종목마다 손으로 도는 루프(derive·scan·score) → 열 연산 | 희소: 레인이 있는 종목만, 색인은 세션마다 고정 |
| **사건 시각** `event_time` | 봉 끝·사실 occurred·체결 시각(ns) | '최신 완료 봉' 찾기 제각각, through 자름(SH:derive.rs:3352·3617·4400·4019·4053) | 레인 안 단조 증가 열 |
| **지식 시각** `knowledge_time` | available_at·받은 시각·커밋 시각(ns) + `revision` | 지식 시각 거름 60여 곳(대응표 §A: PIT-4·stale·품질·revision 선택·ingested/available/knowable/커밋 시계·through) | 값마다 (knowledge_time, revision) 두 열 — §3 |
| **TF** `tf` | M1·M3·M5·M15·M30·H1·D1·W1·MN1 + `session`(세션 집계) | 롤업 9 경로(대응표 §B — epoch/개장/ISO/Date32 기준 제각각), TF 별 ATR 변환 | TF 마다 레인 하나, 롤업은 커널 하나 |
| **특징** `feature` | 레지스트리 id(현재 계산 300+ → 정본 이름) | 특징마다 손 배관(사실 발행·점수 입력 읽기·리포트 근거 만들기) | 열 = (특징, TF) |
| **시장·세션** `market` × `session` | KR 정규·종가 동시호가·NXT 프리/메인/애프터·KRX 시간외 / US 프리·정규·애프터 | 세션 창 12곳(하드코딩 분 ET:276–322·`regular_open_ns` SH:derive.rs:3966 포함), KR/US 식 분기(가격 제한폭·틱·통화) | 축 매개변수(달력 API 하나), 값을 곱하지 않음 |
| **원천·개정** `source` × `revision` | KIS·KRX·NXT·SEC·Finnhub … × 정정 번호 | 원천별 품질·revision 고르기(SH:bars.rs:849–867, quotes·volume_basis·kr_flow 각자) | 행마다 원천 표지, 고르기 규칙 하나 |
| **개체 닻** `anchor` | 첫 체결·ready·돌파 봉 끝·세션 시작·마지막 판정 M15 끝 … (`SubjectAnchors`) | 'since fill' 거름 중복(`start ≥ fill` vs `end > fill`, M:4941·5062) | 저장 축 아님 — 질의 인자(개체 × 닻 특징을 그때 계산) |

**고르지 않은 축**: 계좌·패키지·플레이북은 판단 층 축(de §2)이라 특징 값을 바꾸지 않는다. 다만 warmup 처럼 특징의 **요구**를 바꾸는 판(패키지) 매개변수는 엔진이 질의 인자로 받는다(A12: 1.1.1 계열 D1 60·W1 12).

## 3. 이중 시간축 — as-of 보기 하나

- 값 하나 = (종목, 특징, TF, `event_time`) 의 값 + `knowledge_time` + `revision` + 원천.
- **as-of(t)** = `event_time ≤ t ∧ knowledge_time ≤ t` 인 행 중, 같은 (종목, 특징, TF, event_time) 의 **가장 높은 revision**. 같은 revision 에 값이 다르면 `INPUT_CONFLICT{input}`(지금 SH:bars.rs 의 RevisionConflict). 낮은 revision 이 나중에 오면 무시(Superseded).
- 품질: Healthy·Degraded 만 값, 그 밖은 U + 원인(`INPUT_STALE|PARTIAL|UNREADABLE{input}`). 나이 한도(stale)는 레지스트리 `stale_after`.
- 원천 어댑터가 지식 시각을 정한다(한 번): 봉 = 봉 끝 + 원천의 공개 지연(lake 커밋 시계 `committed_at`, 실시간 = 받은 시각), 사실 = 그 사실의 `available_at`, 정정 행 = 정정이 알려진 시각, 일 단위 원장(가격 기준·기업 행동·공시) = `knowable_ns`(적재 + 허용 지연). 지금 절단 규칙(커밋 시계·`SECTOR_READ_LAG_NS` 15분·`committed_at ≥ close`)은 어댑터의 이 한 줄로 옮긴다.
- 바뀌는 곳: 대응표 §A 의 행 전부가 `as_of(t)` 호출 하나로 줄어든다 — 그 행들의 함수는 엔진 질의로 바뀌고 지운다. 예외 둘을 남긴다: ① PIT-4 검증(stock-stream facts.rs:120)은 사실 **입구**의 불변식 — 그대로 ② 반사실의 역거름(SH:counterfactual.rs:469 `available > decided`)은 결정 **이후** 관측을 일부러 읽는 측정 — as-of 의 반대 질의 `after(t)` 로 같은 엔진이 낸다.
- 재생: as-of 는 순수 함수라 같은 lake·같은 t → 같은 열. 열마다 `(as_of, revision 최대값)`을 원자 행렬 해시에 넣는다(STAGE-BOUNDARIES §3).

## 4. 레지스트리 형식

정본 = `strategies/features/registry.toml`(패키지처럼 로드 때 컴파일, 거부 = 그 판 전체) → `FeatureSpec`(stock-data, 지금 필드 + 아래 추가). 지금 등록부 코드(SD:feature_registry.rs:527–) 의 항목은 이 파일로 옮기고 지운다.

```toml
[[feature]]
id = "d1_atr14"                  # [a-z0-9_]+ (지금 FeatureId 규칙)
version = "1.0.0"                # 뜻이 바뀌면 major (지금 SemVer)
kind = "price"                   # price | ratio | money | qty | count | bool | code | ts
unit = "price"                   # 지금 Unit
tf = "D1"
kernel = "wilder_atr"            # stock-data 커널 이름(로드 때 결합, 모르는 이름 = 거부)
params = { n = 14 }
inputs = ["d1.high", "d1.low", "d1.close"]   # 레인 필드 또는 다른 특징 id (DAG)
source = "lake_d1"               # 84 inputs.toml 이름 — U 원인 가족의 input
knowledge = "bar_complete"       # bar_complete | fact_available | received | knowable | session_complete
anchor = "none"                  # none | first_fill | ready | breakout_end | session_start | last_judged_m15
session = "regular"              # 장중 입력의 세션 거름 (축 §2)
price_basis = "adjusted"         # adjusted(PB) | raw
volume_basis = "regular"         # regular(VB 규칙) | daily | with_auctions | continuous
round = "half_even"              # f64·비율 → Fixed 로 갈 때 하나 (대응표 §D-8 의 다섯 갈래 중 특징마다 하나)
scale = "price"                  # price(종목 척도) | 숫자(고정 척도)
warmup = "derived"               # derived = 커널이 계산식에서 냄(여기선 n+1 = 15) · 판 매개변수와 큰 값
stale_after = "1 session"
consumers = ["STRUCTURE.CONFLUENCE", "predicate:approach", "score:pullback_depth_atr"]   # 정보용, 검사함
```

- **id 규칙 — 발행된 이름은 바꾸지 않는다.** 패키지·사실·점수표가 이미 부르는 이름(능력 `FEATURE.atr_14` 의 `atr_14`, `avg_volume_20`, SESSION.ACTIVITY `tick_rvol`·`session_volume`, STRUCTURE.CONFLUENCE `res<k>_lo` …, REGIME `rv20_annual_pct` …, 점수 행 키)은 **그대로 레지스트리 id** 다(대응표 첫 열 괄호의 키). `<tf>_<measure>` 새 이름은 지금 발행 키가 없는 내부 계산에만 붙는다. 그래서 패키지 toml·`deploy.toml`·`package_set_hash`·사실 키는 바뀌지 않고, 재생 비교가 같은 키로 맞물린다. 이름을 나누는 합침(§9 V16·V17·V18·V20·V21)도 **발행 키 쪽은 지금 뜻 그대로** 두고 새 뜻에만 새 id 를 준다(예 `rv20_annual_pct` = 로그 수익률 그대로, 예보의 단순 수익률 = 새 `rv21_simple_annual_pct`; CONFLUENCE `high_52w` = 마지막 봉 포함 그대로, 앞 252 = 새 `d1_high_52w_prior`). 술어 표의 특징 이름 중 발행 키와 같은 값은 발행 키로 읽는다: `d1_atr14` ≡ `atr_14`, `rvol_session` ≡ `tick_rvol`, `res1_lo/hi/strength` ≡ 그 키(술어 정의식은 결합기가 같은 열로 묶음 — de 표는 그대로 둬도 됨). 바뀌는 패키지 대상 이름: 없음.
- **warmup 은 커널이 계산식에서 낸다** — 손으로 적은 숫자가 커널과 어긋나는 일(대응표 §D-1: `market_trend_vote` 200 vs 264, `market_rv20_pctile` 264 vs ≈ 272)이 구조적으로 사라진다. 파일의 숫자는 판 매개변수(A12)와 비교만.
- 술어 열 중 커널 판정(F·커널)은 `kind = "bool"`, `anchor` 로 `SubjectAnchors` 값을 인자로 받는 항목으로 등록하고, de 술어 목록이 이름으로 참조한다.
- 로드 검사: id 유일 · 커널·인자 이름 · inputs DAG 비순환 · kind/unit 일치(지금 `validate`) · `source` 가 inputs.toml 에 있음 · consumers 의 사실 키·술어·점수 행이 실재 · 같은 (kernel, params, inputs, basis) 두 항목 금지(**중복 구현을 레지스트리가 거부**).

## 5. 엔진 — 선택과 구조

### 5-1. 선택: arrow-rs 위 자체 커널 (DataFusion·Polars 아님)

| 기준 | DataFusion | Polars | 자체 커널(arrow-rs) |
|---|---|---|---|
| **스캔·술어**: 평가기 하나(STAGE-BOUNDARIES §3) | ✗ SQL/식 평가기가 하나 더 — Kleene·U 원인·척도 맞춤이 de 의 Lane 과 다른 의미 | ✗ 같은 문제(식 엔진) | ✓ 스캔·술어는 de 의 `evaluate_columns` 하나 |
| **계산**: 정확 정수·반올림 이름 | ✗ f64/Decimal128, 반올림 규칙 다름 → 거의 전 특징이 UDF(엔진은 껍데기만 남음) | ✗ 같음 | ✓ Fixed 정수·`round` 를 레지스트리가 지정 |
| **계산**: 증분(틱마다 새 봉 하나) | ✗ 배치 질의 — 창을 다시 계산 | △ 지연 프레임, 상태 재귀(EMA·Wilder) 는 다시 계산 | ✓ 재귀 상태(EMA·RMA·세션 누적)를 O(1) 갱신 — 성능 쪽 근거(정민님 '성능 > 간편'과 같은 방향) |
| Python 일치 골든(대응표 §C) | 재현 어려움 | 재현 어려움 | ✓ 지금 커널 그대로 부름 |
| 무게(빌드·바이너리·상주 메모리) | 큼(수십 MB 바이너리, 컴파일 시간) | 큼 | 작음 — arrow 58 은 이미 workspace 의존 |
| 열 배치의 이점 | ✓ | ✓ | ✓ 그대로: `PrimitiveArray<Int64>` + validity 비트맵(= U), lake Parquet·pyarrow 와 0 복사 |

스캔·술어 쪽은 **계약**(평가기 하나)으로, 계산 쪽은 **정확 정수 + 증분 재귀**(UDF 로 채우면 엔진이 껍데기만 남고, 배치 엔진은 틱마다 창을 다시 계산)로 고른다 — 간편해서가 아니다. 성능은 §10 에서 이 구조의 합격선으로 재고, 못 넘으면 커널 쪽(arrow compute·SIMD)을 고친다. 산술이 단순한 곳(정수 더하기·비교)은 arrow compute 커널(정확)을 쓴다.

### 5-2. 구조

- **레인**: (종목, TF) 마다 완료 봉 링 버퍼 — 열 배열(시·고·저·종·거래량·거래대금·사건 시각·지식 시각·revision·품질). 용량 = 그 TF 를 읽는 특징 warmup 최대값(지금 `BarStore::from_capabilities` 와 같은 규칙, 레지스트리에서 계산). BarStore(SH:bars.rs:625) 의 규칙(revision 4갈래, 거부 세션, 구멍, W1 ISO 주 닫힘, 정규 거래량 레인)을 이 레인이 소유하고 BarStore 는 지운다 — 가장 위험한 이관이라 §11 의 따로 된 단위(규칙 옮김 + 시험 이식).
- **롤업**: 커널 하나 `resample`(SD:resample.rs) — 버킷 기준 = 시장 세션 개장(축 §2), 부분 버킷 허용 여부는 특징의 `inputs` 에 표기(`m3.full_only`). 대응표 §B 의 9 경로가 이 하나로(V7).
- **특징 열**: (특징, TF) 마다 종목 길이 열(`Option<Fixed>`/Kleene/코드) + 재귀 상태. 새 봉 사건 → DAG 위상 순서로 그 종목의 영향받는 특징만 갱신. 사실(STRUCTURE.* 등) 입력은 사실 레인.
- **as-of 읽기**: 지금 시각의 열은 증분으로 유지, 과거 시각(재생·리포트 `as_of`)은 lake 에서 같은 커널로 다시 계산(결정적).
- **닻 특징**: `query(feature, subjects: &[SubjectAnchors], as_of)` → 개체 길이 열. 닻이 같은 개체는 묶어 한 번 계산.
- **U 원인 맵**: `BTreeMap<(FeatureId, subject), Cause>` 희소 — 값이 None/U 인 칸만. 원인 = 84 레지스트리 가족(`INPUT_*{input}`·`FEATURE_WARMUP{feature,have,need}`·`FEATURE_UNDEFINED{feature,why}`).
- **원자 행렬 공급**(de 계약 2026-10-14, `stock_judge::matrix` d59569796): `subject_columns(names, subjects, as_of) -> (Vec<(String, Column)>, BTreeMap<(String, usize), String>)` — (a) 특징 **값 열**(`Column::Number`·`Code`·`Bool`, 이름 = 발행 키) (b) F·커널 술어의 **Bool 열**(m5_reclaim_band·breakout_failed·setup_*·in_starter_band·adverse_disclosure …) + U 원인 맵(개체 번호 = host 가 넘긴 개체 목록의 위치, 값 = 84 가족 코드 문자열). 비교 정의식은 **판단 층 `AtomMatrix::build` 한 곳**에서 평가한다(정의식이 특징과 판단 층 수준값을 섞어 쓰므로 — 특징 층이 같은 식을 또 평가하면 두 벌). host 가 판단 층 상태·매개변수·수준값 열과 합쳐 `ColumnInput::new` 를 한 번 만든다. 특징 층의 de Lane 소비는 **스캔·검색식**(§6, 특징만 쓰는 식) 쪽이다.

## 6. 스캔·점수·셋업 = 질의

- **스캔·검색식**: 레지스트리 특징 위의 가드 언어 식(점 없는 이름, 비교·AND/OR/NOT — 산술 없음, 파생 선은 특징이나 수준 함수로) → 유니버스 열에 `evaluate_columns` 한 번 → 후보 비트열. 지금 스크린 엔진·검색식(SD:screen/engines.rs·patterns·context·confluence, SD:screen/inputs.rs 태그)은 ① 수치 판정 → 특징 + 식 ② 순서 패턴(차트 패턴 17·베이스·스윙) → F·커널 특징(`kind = bool|code`) 으로 나뉜다. '발견'(STAGE-BOUNDARIES §2) = 이 질의의 결과 사건.
- **셋업**: `SETUP_TIMINGS` 33 짝(SD:screen/setups.rs:207)의 판정은 F·커널 특징 `setup_<pair>_{state,entry,invalidation,detected_at}`(종목 열) — 지금 STRUCTURE.SETUPS(_M15) 키 그대로가 특징 이름이 된다. 진입 술어(`setup_arm/fire/hold/x_broken`)는 같은 커널을 닻 질의로(술어 표 §3).
- **점수**: 플레이북 점수표(SS:playbook/score.rs)의 행은 특징 이름 + 변환(구간·문턱) + 가중 → `score_ppm`·`score_coverage_ppm` 특징(종목 열). score_inputs·score_geometry 의 손 계산(대응표 §1–§8 의 점수 행들)은 각 특징 항목으로 옮기고 두 파일은 지운다. 기록 전용 행(가중 0, 결정 h)은 같은 열을 읽어 기록만.
- **리포트·데스크**: 리포트 빌더(밸류에이션·실적 파생·시장 수익률·차트 레벨)와 데스크 조회 모델은 같은 엔진 질의를 as-of 로 — G4 의 '밸류에이션 하나'가 이 원칙의 첫 사례.

## 7. 술어 공급

술어 이름·정의·값 타입·TF·warmup·지식 시각·U 의미·제공 = `2026-10-14-feature-predicates.md`(de 와 확정: 보호 원자 skip+note + `protective_skip_basis`, 원자 열 = 술어 이름 하나(매개변수는 개체마다 해석된 값의 Number 열 — de), `ext_low` 는 개체 = (lot, 연장 세션), F·닻 `SubjectAnchors`, 이름 받음). 엔진 쪽 계약 = §5-2 마지막 항목.

## 8. warmup·모름 — 엔진이 자동으로

- 특징 하나의 warmup = max(커널이 계산식에서 낸 최소, inputs 의 warmup 전파, 판 매개변수). 모자라면 그 칸 U + `FEATURE_WARMUP{feature, have, need}` — 0 이나 빈 값으로 두지 않는다(IN-0067 그대로).
- 입력이 U 면 그 칸 U, 원인은 **가장 아래 입력의 원인**을 올린다(DAG 전파) — 원자 설명(`Explanation`)과 데스크 빈칸 줄이 진짜 원인을 보인다.
- 분모 0·비유한 → `FEATURE_UNDEFINED{feature, why}`.
- 지금 흩어진 모자람 코드(`D1_HISTORY_SHORT`·`M5_HISTORY_SHORT`·`BARS_SHORT_FOR_SETUP:n/60`·`벤치마크 일봉 n/264`·`INTRADAY_VOLUME_PARTIAL:*` …)는 84 레지스트리의 별칭으로 남고(테이프·측정 호환) 새 판정은 가족 코드로 낸다.

## 9. 값이 다른 중복 — 합침 지도 (V: 값 합침)

술어 표 §5 의 V1–V11 에 대응표 전수에서 나온 것을 더한다. 원칙: **뜻이 같으면 정본 하나 + 차이 기록, 뜻이 다르면 이름을 나눔**(조용히 덮지 않음). 재생에서 보일 차이는 STAGE-BOUNDARIES §7 '값 합침'.

| id | 무엇 | 지금 | 처리 | 재생 차이 |
|---|---|---|---|---|
| V1–V11 | 술어 표 §5 | — | 그대로 | (술어 표) |
| V12 | SMA | IND:360 단순 합 · pyf Neumaier · setups 단순 · regime `sma_local`(평균 ≤ 0 거부 안 함, 의도) · score_geometry 인라인 · ExactMean 정수(key_levels·breakout·trend_template·derive_acc) | 정본 = **정확 정수 합**(Fixed raw 의 i128 합 → 한 번 나눔) 하나. 정수 척도 가격(KR 원 단위 원주가)은 합이 2⁵³ 보다 훨씬 작아 단순·Neumaier·정확이 모두 같은 값, 소수 척도(US 센트·수정 가격)에서만 마지막 비트 차 — 정확 합이 그 둘의 극한이라 골든은 그대로 통과하거나 ULP 만 다름(그 골든은 근거와 함께 갱신 = V 기록). `sma_local` 의 '≤ 0 거부 안 함'은 지수(항상 양수)에만 쓰여 같은 값 | 소수 척도 가격 ULP |
| V13 | EMA | `ema_series`(SMA 씨앗) · setups `ema_c`(계열 처음 씨앗) | 정본 `ema_series` 하나 — 씨앗 위치가 다른 `ema_c` 는 창 길이 ≥ 3·w 에서 수렴(창 310 이라 실제 차 0 에 가까움) | setups C2 경계 |
| V14 | ATR 창 | 전체 이력 Wilder(FEATURE.atr_14) · derive_grade 25 봉 · plan 80 봉 · discovery 저장 레인(PB 없음) · 표면 4곳 | 정본 `d1_atr14` = PB 레인 전체 이력 하나. 25·80 봉 창 값은 씨앗이 달라 다른 값 — 그 소비처(§3-3 등급, plan `d1_recent`)는 정본으로 바꾸는 **의도된 변경**. discovery 의 PB 없는 ATR 은 기업 행동 뒤 틀린 값이라 정본으로(버그 고침) | 등급·계획의 ATR 경계 |
| V15 | 평탄 RSI | indicators·pyf 50 · setups 100(setups.rs:753, 손실 0 이면 평탄이어도) | 정본 50(평탄 = 중립, Python 일치 골든이 핀) · 손실 0 ∧ 이득 > 0 은 둘 다 100 | setups 의 RSI 규칙이 평탄 종목에서 |
| V16 | 실현 변동성 | regime 로그 수익률 ddof 1 · forecast 단순 수익률 fsum 21 · factor `annualized_std` | **이름을 나눔**: `idx_rv{20,60}_log_annual_pct`(국면, market_regime.py 골든) / `rv21_simple_annual_pct`(vol_mult, forecast parity 골든) — 각 골든이 다른 식을 핀이라 뜻이 다른 두 특징 | 없음 |
| V17 | VWAP | 대표가 f64(세션·MOM 접두·스크린) · 대표가 정확(level_engine, 호출자 없음) · 중간값 정확(AVWAP 닻) · 거래대금/거래량(manage·예보) | 세 이름: `vwap_typical_session`(정확 i128 HE 하나 — f64 세 곳 대체) · `avwap_mid_<anchor>`(중간값, 뜻이 다름) · `vwap_turnover_session`. 호출자 없는 `anchored_vwap` 은 정본에 흡수 | 대표가 f64 → 정확: 마지막 틱 |
| V18 | 52주 고가 | 다섯 창(대응표 §D-3) | 두 이름: `d1_high_52w`(마지막 완료 봉 포함 252) · `d1_high_52w_prior`(판정 봉 앞 252 — 돌파·시장 폭). score_geometry 의 253 창(`[n−253, n−1)`)은 `_prior` 로(1 봉 차 = V). KRX 364 달력일(kr_derive)은 거래소 공식 정의라 `d1_high_364d` 따로 | score 1 봉 |
| V19 | 'prior' 레벨 | key levels n − 2 · level_engine·ScanBar n − 1 | 이름을 뜻으로: `prior_day_*` = 마지막 완료 봉의 전날(n − 1). key levels 의 n − 2 는 '판정 봉의 전날'(판정 봉 = n − 1)이면 같은 뜻 — 구현 때 key_levels 호출자가 넘기는 봉 끝을 확인해 같으면 합치고, 다르면 이름 `prior_day_before_judged_*` | 확인 뒤 결정(기록) |
| V20 | 갭 | 저가 > 전 고가(level_engine, `[i+1..]` 메움) · 시가 > 전 고가(vwap_anchors, `[i..]`) · FVG 3 봉 | 이름을 나눔: `gap_true_*`(봉 사이 빈 가격대) · `gap_open_*`(시가 갭) · FVG 는 구조 | 없음 |
| V21 | 정규 거래량 | 동시호가 제외(`regular_session_totals`) · 포함(`kr_kernel_day`) | 이름을 나눔: `kr_volume_continuous` / `kr_volume_with_auctions` — RVOL 기준은 연속 매매(지금), 셋업 레인은 동시호가 포함(지금) | 없음 |
| V22 | 날짜 기준 | derive_grade `day_of` UTC(SH:derive_grade.rs:238) · 나머지 시장 현지 | 시장 현지 하나(축 §2) — KR 09:00 KST = 00:00 UTC 라 KR 은 같은 날, US 는 UTC 자정 넘는 저녁 봉에서 다름 → 버그 고침 | US 저녁 봉 날짜 |
| V23 | 반올림 | 다섯 갈래(대응표 §D-8) | 특징마다 레지스트리 `round` 하나 — 지금 그 특징이 쓰는 갈래를 그대로 적는다(값 같음). 같은 특징이 두 갈래로 계산되던 곳만 V | 해당 특징 경계 |
| V24 | 세션 상수 | `regular_open_ns` KR 09:00/US 09:30 하드코딩·`REGULAR_SESSION_NS` 23,400 s(조기 폐장 무시) | 달력 API(축 §2) | 조기 폐장일 |
| V25 | 등록부 warmup | 손 숫자(§D-1) | 커널이 냄(§4) | warmup 경계 날 |

**합치지 않는 것(뜻이 다름, 이름만 정리)**: ATR 의 살아 있는 값 vs 시나리오 고정(V2) · MFE hw vs mark(V5) · 스윙 프랙탈 vs ATR 지그재그(V8) · TF 별 존 ATR(TF 마다 다른 특징) · `tick_rvol`(속도) vs `tod_rvol`(같은 시각 대비) · `vwap_turnover` vs 대표가.

## 10. 측정 계획 (마지막 빌드 때 한 번)

| 무엇 | 어떻게 | 합격선 |
|---|---|---|
| 정합 | 같은 실거래일(KR 하루·US 하루, 같은 lake)을 태그와 새 구조로 재생 → 모든 발행 사실(FEATURE·STRUCTURE·SESSION·REGIME·BREADTH)의 값·원인 행 단위 비교 | 차이 = §9 V 목록·STAGE-BOUNDARIES §7 로 전부 설명. 설명 안 되는 차이 0 |
| 지연 | 재생 중 사건(새 M1 봉·사실)마다 특징 갱신 시간, 유니버스 스캔 한 번 시간 — p50·p99 | 새 봉 사건 p99 가 태그의 같은 경로(derive) 이하, 유니버스(≈ 5천) 스캔 p99 ≤ 50 ms [U] |
| 메모리 | 러너 상주 RSS(부팅 직후·장중 최대) — 태그 vs 새 구조 | 새 구조 ≤ 태그(BarStore·사실 레인 둘 보관이 하나로 줄어야 함), 늘면 원인(레인 용량)을 표로 |
| 결정성 | 새 구조끼리 같은 재생 두 번 | 열 해시 바이트 같음 |

측정 하네스는 scratch(저장소 밖), 결과 표만 문서로.

## 11. 이행 (중간 빌드 없음 — 마지막 한 번)

1. `stock-features` 뼈대: 레지스트리(`strategies/features/registry.toml` — 읽기·명세 검사는 stock-data, 커널 결합은 stock-features) · 레인·롤업·as-of · DAG · U 원인 맵 · 원자 행렬 공급 API(`subject_columns`, de S6 전에 — 리드 조건) · 스캔용 `FeatureBinder` + de Lane 소비.
   - **런타임 데이터 파일로 싣기**: `registry.toml` 은 패키지처럼 릴리스 트리(`strategies/`)에 실리고, 러너는 런타임 설정의 경로로 읽는다(시험은 `include_bytes!`). 릴리스 매니페스트에 새 축 `schemas.feature_registry_sha256`(release_bundle.rs 의 `SEMANTIC_ABI`·`PACKAGE_SCHEMA` 와 같은 파일 다이제스트 축)을 더해 레지스트리가 바뀌면 다른 릴리스가 되게 하고, 결정 지문(표 해시 + 매개변수 표 해시 + 행렬 해시)에 레지스트리 다이제스트를 넣는다. 데이터 파일이 시험 입력이라는 함정(표 커밋이 시험을 깨뜨린 10-12 사례) — 레지스트리 로드 시험은 파일에서 기대값을 읽는다.
1-b. **BarStore 이관(따로 된 단위)**: SH:bars.rs 의 규칙 — revision 4갈래(Superseded·Duplicate·RevisionConflict·교체), 거부 세션(`Refusals`, W1 주 표지 보존), 구멍(`Holes`), WeeklyLane ISO 주 닫힘, 정규 거래량 레인, 용량 = warmup 최대 — 을 stock-features 레인으로 옮기고, 그 시험(TH:bars.rs·bar_lanes.rs·lake_intraday.rs 와 runner/manage/counterfactual 의 레인 읽기)을 새 레인에 이식(기대값 그대로). 옮긴 규칙마다 대응표 줄을 닫은 뒤 BarStore 를 지운다.
   - **입구(10-15, STAGE-BOUNDARIES §1 — 레인은 stream 을 모른다)**: 사실은 `lanes::BarFact`(종목·시장·세 시각·revision·품질·값·플래그·`validate`·`identity`)로 읽는다. 전환 때 host 가 `&NormalizedFact` newtype 으로 구현한다 — 복사 없음, `validate` = `NormalizedFact::validate` 전달(PIT-4 는 사실 입구 그대로), `identity` = SH:identity.rs `fact_digest`. 파생 봉을 사실로 쓰는 `derived_fact` 는 host 몫이고 값 철자는 `lanes::bar_values`·`lanes::SESSION_TRUNCATED` 를 쓴다. 읽기 집합 지문 = `lanes::read_set_digest`(SH:identity.rs `input_digest` 대체). `severity`·`worse_of` = `stock_domain::quality`(stock-provider 는 다시 내보냄 — 호출처 그대로).
   - **정규 거래량 레인(10-15, `stock_features::regular_sessions`)**: 책·답·개장 기준 세대 선택·합계 규칙은 층, 입출력은 host. ① lake 읽기 = host 가 `RegularSessionSource` 를 SH:lake_intraday.rs 위에 구현 — `current`(CURRENT 세대, 파티션 없으면 None) · `committed_at`(manifest 의 커밋 시각, `ManifestMissing` → `Ok(None)`) · `read`(`read_minute_partition` → `SourceDay`: 분봉·품질, `SessionSkip` 코드, 버린 종목·날). ② 지분 장부 = host 가 `ShareActions` 로 `ShareLedger` 를 채움(`YYYY-MM-DD` 가 아닌 날은 어느 창에도 안 걸렸으므로 뺌). ③ 캐시 파일 = host: 읽은 것 `absorb` → `refresh` → `changed` 이거나 캐시 거부면 `sessions` 를 씀(보고의 `cache` 줄도 host). ④ SH:liquidity_floor.rs `month_anchor`·`previous_session` 은 층의 것을 다시 내보냄. 전환 때 바뀌는 문구 둘: `regular_days` 거부가 `composition: ` 접두를 잃음(감싸개가 붙이면 그대로), ToD 프로필 거부 문구의 공백 덩어리가 사라짐(패치 사고). 같은 crate 의 `sources::HeldBar`(`(Bar, 끝 ns)`)와 `lanes::HeldBar`(출처 구조체)는 이름만 같다 — `Sources` 를 레인에서 채울 때 `(bar, provenance.occurred_at_ns)` 로 옮긴다.
   - **점수 읽음(FEAT-SCORE-READINGS, 10-15 — 층 쪽 끝, 전환은 de 단위)**: 계산은 `stock_features::score_inputs`·`score_geometry`·`kr_flow`·`sector_context`·`regime_window`·`disclosure_readings`, 조립은 `score_supply(sources, subject, now)` → `ScoreSupply`(ScoreInputs·진술 읽음과 원인 전부·원 국면·뉴스 창·rs_benchmark·hold_basis·섹터 표지·기록 행). ① host 채움(de 합의, 각 setter 는 자기 as-of 를 실음): `set_ranks`(RankView) · `set_book_flow`(BookFlow, 읽기 오류는 글, 코드는 층) · `set_quote_ask` · `set_sector_members`(우주 행) · `set_kr_flows`(창 상태/가장 새 덮인 세션의 칸·특징 답 넷·신용 잔고 상태/수신점) · `set_tod_baseline`(`tod_baseline_on` 답 + 세션·컷오프·경과) · `set_rs`(조정 연속 D1·지수 id 와 D1 또는 원인·섹터 동료(창과 함께)) · `set_sector_indexes`(기준 표가 있는 시장만: 표의 지수와 레인·basis·오늘 지수 행) · `set_sector_pick` · `set_calendar`(boot 달력) · `set_kr_list_receipts` · 기존 `set_fact`(REGIME.COMPOSITE·BREADTH.INTERNALS·STRUCTURE.TIERS·STRUCTURE.CONFLUENCE·SESSION.ACTIVITY)·`set_bars`(D1·M5·M1)·`set_disclosures`. **`set_sector_indexes` 를 준 시장에서는 모든 종목에 `set_sector_pick` 을 준다** — 주지 않은 pick 과 키 없음(None)이 둘 다 `SECTOR_UNMAPPED` 로 읽힌다. ② host `card_of`: `score: Some(score_supply(..).inputs)`, 같은 supply 로 증거(card_record), `anchors.h` 를 채움, `book_pivot_sell_depth` 의 `NOT_PB_BRK` 대체는 host `PlaybookCard::of` 에 남음. ③ host forecast_inputs·regime_basis 는 `regime_window`(`basis_regime_of`·`window_of`·`stale`·`WindowRefusal`·`BasisRegime`)를 import. ④ 같은 단위에서 지움: SH:score_inputs.rs·score_geometry.rs·kr_flow 읽음·derive_sector.rs·sector_index 기록 행/오늘·disclosure `catalyst`/`news_window`·runner `score_readings`/`view_readings`/`no_news_window`/`rvol_tod`/`rs_readings`/`sector_heat`/`sector_context`/`book_and_flow` 읽음·plan `score_supply`. ⑤ 재생 비교 라벨 = 점수 입력 행 단위(id 마다 값 또는 원인), 차이 = STAGE-BOUNDARIES §7(F-19 등) — 채움이 완전하면 층 자신의 원인(CALENDAR_NOT_SUPPLIED·RVOL_TOD_BASELINE_*·RS_*·FEATURES_NOT_READ·NO_ENTRY)은 0 행.
2. 가족 순서로 옮김 — 각 가족마다 ① 레지스트리 항목 ② 소비처를 엔진 질의로 ③ **같은 작업에서** 옛 계산 삭제(대응 없는 줄은 남김) ④ 대응표 행 닫음: 이동평균·변동성 → 거래량·활동 → VWAP·밴드 → 구조(스윙·존·CONFLUENCE·VP·돌파) → 셋업·스크린(질의로) → 점수(score_inputs·score_geometry 삭제) → 국면·섹터·시장 폭·팩터 → 수급 → 세션·달력.
3. 술어 열 공급(술어 표 전부) → de 판단 층과 결합.
4. 리포트 빌더 내용 단계 + G4·G15·G9·G7·G11(리드 10-14: 특징 층 설계 뒤 한 덩어리) — 밸류에이션·파생은 엔진 질의.
5. 반사실 라벨러 처치(퇴역 판 거름 + 영구 원인 프로세스당 1회 기록 후 제외, 리드 승인).
6. 시험: 대응표 §C 의 일치·골든 시험 전부 유지(기대값 낮추기 금지 — 바뀌는 값은 V 기록과 함께), 새 시험 = 레지스트리 로드 검사 · as-of(revision·정정·stale) · warmup 자동 · 원인 전파 · 열 = 스칼라(커널 직접 호출과 같은 값, 종목 표본) · 술어 열 = de 스칼라 평가.
7. 마지막 빌드 → §10 측정 → 리허설.

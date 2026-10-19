# 단계 경계 (STAGE-BOUNDARIES) — 구조 단순화의 공용 계약

> 소유 = 리드. 세 영역 설계를 서로 맞물리는 곳만 모은다 — 각 영역 안의 상세는 그 설계 문서가 정본이다.
> 근거: `docs/research/2026-10-14-architecture-simplification.md`(§2-4 다차원, §4-0 실행, §4-1 기능 보존) · 정민님 07:3x '뜰채' · 07:4x '지금 이 구조로, 마지막에 한 번 빌드' · 08:1x 전권 위임.
> 영역 설계: 판단 층 = de `docs/research/2026-10-14-judgment-layer-design.md` + `…-judgment-preservation-map.md`(wk/de-codemap) · 사유 코드 = 84 `docs/research/2026-10-14-reason-code-registry.md`(wk/84-desk) · 특징 층·리포트 = 8f(`stock_analysis::report::layout` report_layout.v1, 특징 층 설계 문서는 작성 중).
> 기준 태그: `pre-restructure-20261014` = 96f3731d4.

## 1. crate 와 의존 방향 (한 방향만)

```
stock-reasons  (의존 없음: serde)          ← 사유 코드 정본(TOML) → Rust Reason + 데스크 사전 JSON
stock-domain   (기존)
stock-strategy (기존 + 가드 언어 평가 Lane: 스칼라 폭·열 폭)   ← de 가 바꿈, 8f 는 소비
stock-position (기존 reducer — 원장·불변식 그대로, 단 사건 하나 추가: `LadderRevised`(D3, §6-1))
stock-judge    → domain · strategy · position · reasons          ← 판단 층(표·해석기·규칙 행렬·효과기 출력)
stock-features → domain · data(커널) · strategy(Lane) · reasons   ← 특징 층 새 crate(엔진·as-of·DAG·술어 열). 명세·TOML 읽기·검사 = stock-data::feature_registry(확장). 레지스트리 정본 = strategies/features/registry.toml(릴리스 트리, 매니페스트 schemas.feature_registry_sha256, 결정 지문에 다이제스트). 발행된 특징 이름은 그대로 id(패키지·deploy.toml·package_set_hash 불변). 새 외부 패키지 0(arrow-rs 위 자체 커널, 정확 정수 + 증분).
stock-host     → 위 전부 (스케줄러·입출력·영속만)
```
- 금지: judge·특징 층이 host·stream 을 import. 단계끼리 서로 import(지금의 plan↔manage 상호 의존 같은 것).
- 판단 층과 특징 층은 서로 모른다 — 둘 사이는 §3 의 술어 표(이름·타입)로만.

## 2. 단계와 기계 (누가 무엇을 쓰나)

| 단계 | 기계(de §3) | 상태 | 쓰는 자 |
|---|---|---|---|
| 발견 | (특징 층 쿼리) | — | 특징 층: 검색식·셋업 = 텐서 위 쿼리 → 발견 사건 |
| 후보 | `candidate` | Discovered · Observing · ScenarioReady · Closed(이유) | judge |
| 시나리오 | `scenario` | Own(rev) · BrkPb · Support(depth) · Closed — 머무는 Refused 없음(S7-7: 거절 → 같은 사건에서 지지 개정 1회 → 없으면 Closed `SCENARIO_REVISION_REFUSED:<사유>`) | judge — **시나리오를 쓰는 자는 이 기계 하나**(다른 기계는 결과만 내고 compose 가 개정을 유도) |
| 진입 | `entry` · `gate` · `arbitration` | Watch…Active / gate = Requested · HeldTruth · HeldQuote(30 s) · RefusedToday(거래소가 lot 자신의 진입 주문을 거절한 경우만 — 계획 거절은 머물지 않고 기록 + 해제 → 다음 트리거 재판정) / (순서 행렬: INSTRUMENT_TAKEN = 한 틱 한 종목) | judge — 한 종목 한 틱 한 요청, 등급→점수→진입 키 |
| 포지션 원장 | `position` | reducer(기존) | stock-position — `LadderRevised` 사건 하나만 추가(§6-1) |
| 관리·청산 | `pm` · `zone` · `invalid` · `exit` · `extended` · `ladder` | de §3 | judge → compose → 효과기 하나 → reducer 사건·테이프 링크·사이드카·no-trade |

- **compose(같은 lot 같은 틱)**: 0. 보호 행을 기계를 가로질러 먼저(`deadline_passed` 독립 최상위) · 1. 보호가 있으면 그것만 · 2. 재량 매도 중 최우선 하나 · 3. 손절 상향 = 최댓값(동점 = 구조 행) · 4. 불타기 틱당 하나, 상향 뒤(플레이북 lot 만, 축 매개변수 add_after_raise) · 5. 기록 전부. 같은 틱 매도 순서표 = de §3-1(10행).
- **보호 관문 사슬 하나**(de 대응표 §I: 7벌 → 20행). stock-execution preflight 는 브로커 직전 독립 안전망으로 **따로 둔다**(이중 방어, 코드 철자만 레지스트리와 맞춤).

## 3. 특징 층 → 판단 층: 술어 표

판단 표의 원자 = (술어 이름, 매개변수 참조). 술어 표 정본 = 8f `docs/research/2026-10-14-feature-predicates.md`(wk/5a-report 4f194d848 — 정의식·값 타입·TF·창·warmup·지식 시각·U 의미·제공·지금 file:line).
- 제공 종류 다섯: **F**(특징 텐서 열) · **F·닻**(host 가 개체마다 판단 층 값의 복사본 SubjectAnchors 를 넘김 — 두 층 서로 import 없음) · **F·커널**(순서 패턴만) · **S**(판단 층 내부 상태) · **P/L**(축 매개변수 능력·수준 함수).
- **보호 행의 U**(리드 결정 10-14): 보호 청산 원자(실패 돌파·악재 공시·연장 이탈)가 U 면 그 행은 **발화하지 않고 원인을 기록(skip+note)** 하되, 다른 보호 행을 막지 않는다 — 보호 행은 서로 독립 하위 기계로 평가(하나의 U 가 아래 보호 행을 UNJUDGED 로 막는 일 없음). 손절선 이탈 ③ 은 reducer 기계 부분이 따로 보장. 지금 동작('모름 = 발화 안 함')을 지키면서 보호끼리 막히는 구멍을 없앰.
- **보호 요청의 관문 U**(리드 결정 10-14 오후, F-1 대조에서): 보호 요청(손절·연장 이탈·시한·CA 청산·EXIT_BY_AVG 등 매도)에 걸리는 gate hold 행은 원자가 U 일 때 **태그가 막던 경우에만** 막는다. 태그가 거짓으로 통과시키던 자리는 U 여도 통과하고 원인만 기록(기록 열). 위험을 늘리는 요청(진입·불타기)은 U = 보류. 표 성질 시험(de 설계 §9)이 적재 때 검사: 보호 요청 class 의 hold 행 중 unknown=hold 인 행 = §7 에 적힌 것만.
- **reducer 가격 공급(MarketData)은 태그 조건 그대로**: 실행·무장 불가 품질(CONFLICTED·UNSUPPORTED·MISSING)과 매칭 창 밖 손절 이탈은 공급하지 않는다 — 공급하면 reducer 가 품질과 무관하게 시한을 무장해 거짓 이탈 전량 시장가 매도(manage.rs `arms()`)나, 다음 세션 첫 가격이 회복해도 대체 매도(mark_step M9)가 나간다. high water 는 공급이 아니라 관측 단계가 lot 기억에 갱신(태그 S10, 관리 창 ∧ 실행 가능 봉). 봉 위 x4·x5 는 `bar_judgeable`(관리 창 ∧ 실행 가능 봉) 원자로 태그 평가 조건을 지킨다 — J-S6-8 은 이것으로 차이 없음(de 10-14, 리드의 '무조건 공급' 안은 철회).
- 올림 수준(level 함수)이 U 인 행은 그 행의 다른 효과(record·freeze)도 취하지 않는다(F-3 — 태그 '조건 불성립 → 기억 없음'과 같게).

| 열 | 뜻 |
|---|---|
| 이름 | 술어 이름(점 없는 식별자, 가드 언어 문법) |
| 값 타입 | Bool 또는 비교되는 수치 타입(Fixed 열) |
| TF·창 | 계산 TF·창 길이 |
| warmup | 필요한 봉 수 — 모자라면 U, 원인 `INPUT_*` 가족 코드(§5) |
| 지식 시각 | 그 값을 알 수 있는 시각 규칙(이중 시간축: 사건 시각 × 지식 시각) |
| U 의미 | hold / skip / skip+note (de §4 `unknown` 유도 규칙의 입력) |
| 제공 | 특징 텐서 열 / 판단 층 내부 상태 / 축 매개변수 능력 술어 |

- 평가: stock-strategy 가드 언어의 **열 폭 Lane**(T/F 비트열 + Fixed 열 + U 원인 희소 맵) 하나만 — 두 번째 평가기 금지.
- 원자 행렬 `A[개체, 원자]` 는 재생 입력 기록: 개체마다 고른 행의 원자·원인·매개변수 출처만 저장, 전체 행렬은 해시(지문 = 표 해시 + 매개변수 표 해시 + 행렬 해시).

## 4. 판단 결과 → 데스크 (읽기 전용)

- `Decision { row, next, actions, code, truth: { atoms T/F/U + U 원인, params: (이름, 값, 값을 준 좌표) }, table }`.
- 데스크 문장은 판단 층이 만들지 않는다: `{code, args, detail}` 만(G1) — 한국어는 §5 레지스트리 사전.
- `JudgeView` = 기계 상태 + 마지막 행 + `waiting_for`(막힌 원자와 원인, 표·원자 행렬에서 기계적으로 유도 — 새 판정 아님)(G13). 저장 = runtime.sqlite `judge_view` 표(세대 26).
- 기업분석 리포트: 8f `report_layout.v1`(10절 36표, 칸 주소 `<표>.<행>.<열>`, 근거 id 하나에 하나) → 데스크가 그대로 그림(G4·G11·G12 열 포함). 리포트 밖 조회 모델(G6·G7·G15)도 같은 표 형식.

## 5. 사유 코드

- 정본 = `rust/stock-reasons/registry/<owner>.toml`. 식별 = **(소유 기계, 코드)**, 지금 철자 그대로 등록(`legacy`), 동의어는 `family` 로 묶음(철자 안 바꿈), 같은 소유 거울 정의만 삭제. `Reason` = 생성된 표의 u16 색인, match 가 전수여야 하는 곳은 닫힌 enum 생성.
- 판단 층 새 코드 = `<기계>_<사건>[_<세부>]`, 모름 원인 = `INPUT_*` 가족 × 입력 이름.
- 데스크 사전·측정 묶음(`measure`)·근거 칸(`evidence` = 술어·특징 이름)이 같은 파일을 읽는다.

## 6. 영속·이전·퇴역

- **live runtime.sqlite = 세대 21** → 설치 = 21→26 사슬(22–25 는 이미 코드에 있음, 26 = `judge_view`). 리허설은 이 사슬 전체를 live 사본으로(세대 올리기 함정: 트리거 재파싱·frozen DDL·golden_migrate 경로 목록).
- 열린 Shadow lot 4(KR-SHADOW-1, V4 판; open_positions 읽기 전용 확인 10-14) = **005830 S06 1.0.0 · 011780 S09 1.0.0 · 048410 S04_SWING_RETEST 1.0.0 · 090430 S03S 1.0.0** (position_state 8행은 닫힌 lot 포함 — 전부 stage INITIAL_RISK, 변환 거부 사유 0) → 사이드카 1회 변환 `stock_judge::migrate::from_manage_memory`(옛 사이드카 JSON 입력 — judge 는 host 를 import 하지 않음; 옛 바이트 보관, 되돌림 가능, 왕복 일치 시험) — 리허설에서 pm·exit·ladder 변환 확인.
- 병합 때 리드: stock-judge 가 ../stock-reasons 경로 의존 → 84 의 stock-reasons crate 를 함께 넣고 Cargo.lock 을 `cargo metadata --offline` 으로 다시 만들어 커밋(배포 스크립트 --locked).
- 퇴역 판: S04_SWING_BREAKOUT 1.0.0–1.3.0(V1–V3) — 등록부 상수 목록, 활성화·되돌리기 = PACKAGE_RETIRED 거절, 디렉터리는 그대로(package_set_hash 불변), 옛 기록 읽기 경로는 패키지 적재 없음(de 확인).

### 6-1. reducer 확장 `LadderRevised` (D3, 리드 승인 10-14)
- 보유 중 개정 = 새 E·새 다리(명세 §7-3)를 내려면 지금 불변식(PLANNED_LADDER_ONLY)으로는 길이 없다 → 새 사건 `LadderRevised { scenario_revision_link, rungs }`.
- 조건(모두 reducer 가 검사): 남은 계획 다리 전부 버림 · 새 다리는 새 E 아래 엄격 하강 · H′ ≥ 지금 손절(상향만) · Σq·(p−H′) ≤ 남은 위험 예산(처음 1R, RISK_BUDGET_FIXED) · 종목 30 % 상한 · 개정 링크 필수.
- 불변식 재정의: "사다리는 진입 계획 또는 LadderRevised 로만 바뀐다" — 검사는 그대로, 출처만 하나 추가. 골든(golden_reducer·golden_starter_ladder)에 계약 사례. 원장 확장 = de(b6).

## 7. 의도된 동작 변경 (재생 비교에서 차이를 설명하는 목록)

- 표 첫 열 = id 하나(중복 없음). 재생 비교기(`scripts/research/replay_compare.py --boundaries <이 파일>`, 설계 wk/6e-replay `docs/research/2026-10-14-replay-compare-design.md`)가 이 열을 읽어 라벨 규칙의 id 를 검사한다 — 새 줄은 이 형식으로만.

| id | 바뀜 | 근거 |
|---|---|---|
| D1 | 존 거부는 터치 먼저 | 정민님 원문 "저항선 닿고 하락" |
| D2 | 존 기계 시작 = 다리 다 참 ∨ res1 돌파 | 명세 |
| D3 | 보유 중 개정 = 새 E·새 다리: 다리 = plan_setup_ladder 의 기존 tranche 규칙을 E′(깨진 띠 hi)·X′·H′ 에 적용, 예산 = 동결 1R − 기존 보유분의 H′ 기준 위험, 30 % 명목·ADV 1 % 상한, 송신은 사다리 l9/l11. 옛 다리 주문이 살아 있거나 돌파 존 불타기가 대기·진행 중이면(zone.add Pending·PyramidBook.add_live) revise_pending → 그것이 끝난 첫 봉에 LadderRevised(돌파 불타기가 먼저, 새 다리 예산 = 1R − 그때까지 묶인 위험, 없으면 LADDER_REVISE_NO_ROOM) | 명세 §7-3 · 리드 10-14 · [결정] |
| I1 | 손절 > 강한 존 거부 익절(같은 틱) | 보호 우선 |
| I2 | 실패 돌파 > ⑥ 부분 익절 | 보호 우선 |
| I3 | 실패 돌파도 일하는 익절을 취소하고 보호 사슬로 | 보호 매도 6곳과 같게 |
| I4 | 모든 보호 경로 = CA 먼저(Judge::hold 방식) | 틈 제거, 불변식 시험 |
| K3 | V1–V3 판 퇴역, 그 판 전용 단 제거(옛 ③ CLOSE_CONFIRM_BREAK 포함 — K2 흡수) | 정민님 10-06 TP·시간 청산·giveback 폐지 + 미배포 |
| D4 | 불타기 기준선 = 플레이북 축 수준 함수 매개변수(PB-RET 지지 수준 · PB-EVT 갭 상단/ORH · 지지 개정 lot = 개정 X′). 태그에 없음 | owner-decisions 10-14 · 판단 층 설계 부록 B |
| D6 | 모의(KIS) 계좌 연장 이탈 → 시한 무장 안 함, 개장 뒤 매칭 가능한 첫 정규 체결가(의심 아님)에서 extended 표 재판정: e5 ≤ 손절선 → 같은 틱 x3 매도, e6 > 손절선 → EXT_BREACH_RECOVERED_AT_OPEN 기록·매도 없음. 태그 = 시한 무장 → 개장 clock 에서 PROTECTION_DEADLINE 대체 매도 | owner-decisions 10-14 · 부록 C · de 67c54e5aa(J-S6-9) · [결정 — extended e4/e5/e6, exit x3] |
| J-S6-10 | 보유 종목 집합이 바뀌면 모든 연장 bucket 재읽기 — 장중 새로 연 lot 의 연장 판단(e1–e4·x2e)이 생김. 태그 = 그 bucket CURRENT 가 다음에 움직일 때까지 그 lot 의 연장 분봉을 안 읽음(정적 lake 재생에선 끝내 안 읽음) | 태그 결함 · de 67c54e5aa · [결정 — 장중 개설 lot 의 연장 판단] |
| S7-7 | BRK→BRK_PB 개정 거절 = 지지 개정 1회 → 그래도 없으면 닫기(SCENARIO_REVISION_REFUSED) | owner-decisions 10-14 · 부록 E s4 |
| A7 | 트리거·스타터 한 종목 한 요청·한 중재(de E5): 같은 틱 같은 종목에 **관문·사이징을 통과한 트리거 요청**이 있으면 스타터는 STARTER_SUPERSEDED_BY_TRIGGER(a0, 자본 순서 앞뒤 무관) — 트리거가 관문에서 거부되면 스타터는 그 틱에 갈 수 있음. 스타터가 트리거와 **같은 자본 스냅숏**에서 경쟁(태그 = 트리거 배정 뒤의 남은 자본) → 둘 다 요청할 때 현금 배분이 바뀜. INSTRUMENT_TAKEN(a1)은 결함일 때만. 테이프 순번: 스타터 드래프트가 트리거 키보다 먼저·한 순서로 발급 → 양쪽 있는 틱의 정렬 키가 다름(정렬 키는 비교 제외). 스타터 배치의 건너뜀 목록 = 자본 순서(예산·거부가 섞임, 태그 = 예산 먼저) — 기록 열 | 6e-lead.md §3-2 · 리드 10-14(요청 기준) · [결정 — 자본 배분] |
| GATE-MERGE | 관문 합침 M1–M19: 두 관문이 동시에 막을 때 **남는 보류 코드만** 바뀜(보류/통과는 같음) — 비교기는 '양쪽 다 보류 ∧ 코드만 다름'을 이 id 로 | de 대응표 §I · [기록] |
| V-MERGE | 특징 층 '값 합침'(중복 구현 정본화)으로 값이 달라지는 곳 V1·V4·V6·V7·V12·V14·V15·V18·V22·V24·V25 — 연장 이탈 ext_low·소수 척도 ULP·등급/계획 ATR 창·평탄 RSI 50·점수 52주 1봉·US 저녁 봉 날짜(UTC 버그)·조기 폐장 세션 등. 자동 증명 불가 → 재생 비교의 수동 라벨(행 키 + V 번호 + 근거)로만. **V7(리드 10-14)**: M3·M5 롤업 = stock-data `minute_buckets` 하나(세션 개장 기준 — KR 09:00·US 09:30 은 3·5분 배수라 UTC 격자와 같음), 거래 없는 분이 빠진 끝난 버킷은 있는 분으로 만듦(태그 roll_minutes = 통째로 버림), 수신 범위 너머 버킷은 U + INPUT_STALE → 저유동 종목의 trail·되찾기 값이 달라짐. **'거래 없음' 판정 근거 = lake `bars_rest_coverage`**(수집기가 REST M1 과 같은 커밋에 레인별 through_end_ns 기록 — bars_rest 는 0거래량 분을 행으로 안 씀; health 스냅샷은 재생 불가라 판단 입력 아님; coverage 행은 0거래량 분 꼬리가 있을 때만 — 수신 범위 = **세션별** max(그 세션 최신 M1 bar 끝, 그 세션 최신 coverage through_end), 둘 다 pit ≤ t; 그 시장 coverage 에 진술이 하나도 없으면(수집기 기록 시작 전) None = 태그 규칙 — de 47fe70276·5f61b39da era gate; 8f 6bdfde7bb: lot 첫 체결 뒤 세션은 수신 너머 U, 첫 체결 전 세션은 받은 범위까지만 피벗 문맥(너머 버림) — 이전 세션 공백이 오늘 보호 trail 을 끄지 않음). coverage 없는 구간(옛 날·재생 10-12/13)은 태그 규칙 그대로 → 재생 차이 없음, 새 데이터부터 V7 | 8f 술어 표 §5 · 특징 층 설계 `docs/research/2026-10-14-feature-layer-design.md`(8e8420352) |
| G4 | 밸류에이션 하나(Rust valuation::basis, Python 은 바인딩으로 호출): 기준 가격 = pit_cutoff 기준 마지막 완료 종가+날짜(심층 생산자의 completed_daily_series 마지막 종가 MarketSnapshot.completed_close — 없으면 밸류에이션 안 만듦, missing=valuation_completed_close), EPS = 최근 회계연도 지배 EPS(eps_period 표기 — TTM 은 Q4 행이 0 이라 불가, RPT-N1 뒤), BPS = **최근 재무상태표(분기 포함)** 자본 ÷ 주식수 — KR = ifrs-full_Equity(자본총계, 비지배 포함), US = SEC StockholdersEquity(지배주주 자본), 각각 그렇게 표기. US PBR 출처 sec → self(Finnhub 연간 PBR 은 SEC 미덮음 폴백에서만). KR 1단 PER 정의가 시총÷순이익(비지배 포함) → 종가÷지배 EPS 로 바뀜(지주·슬리브 임계 ≤25·≤12 영향), 08-07 'KIS PBR 주값' 결정 뒤집음(KIS 는 참고 행). **RPT-N1(8f 1e3a03985) 뒤**: TTM 지배 EPS = 공시 기본 EPS 로 FY(N−1) + YTD(N,q) − YTD(N−1,q)(세 값 접수 가시·같은 scope·기간 맞물림, 아니면 최근 FY) — eps_period 표기; KR BPS 주식수 = 상장주식수 − 자기주식(DART tesstkAcqsDspsSttus, 없으면 '자기주식 포함' 표기), US = SEC dei 유통주식수(희석 가중평균은 없을 때만 — 8f 5d0215e10). 재생 비교 변경점(8f 63dba594c): ① 1단 PER FY → TTM ② 1단 PBR 비지배 포함 자본 ÷ 상장주식수 → 지배 자본 ÷ (상장주식수 − 자기주식) ③ US 주식수 희석 가중평균 → dei 유통주식수 · 리포트 PER·PBR·PSR 밴드 = 접수일별 PIT, EV/EBITDA = TTM 영업이익 + D&A(비지배 미차감 표기), 값 = 그 시각까지 접수된 값 중 '값을 실은 보고서 기간 → 접수일' 순위(재작성이 공시된 뒤엔 재작성이 그때 알려진 최선값, PIT). 한계: DART 캐시는 보고서 마지막 판만 → 정정된 보고서는 정정 접수일 전 재생에 안 보임(미래 정보 없음, 빈칸) · [결정 — 1단 PER → 지주·슬리브 임계 → 후보] | 8f 공백 설계 docs/research/2026-10-14-report-gaps-design.md · 리드 10-14 (a) |
| S9-HM | 패키지 집합에 HUMAN_MANUAL@1.0.0 추가(항상 ACTIVE, 발견 규칙 없음 — 후보를 만들지 않음): 패키지 집합 해시·레인 깊이·임계 레인 지문이 움직일 수 있음, 결정 열 불변 | §9-3 · de H2 X4 · [기록] |
| REC-ADD | 기록만 늘어남: ZONE_TP_GIVEN_UP · 불타기 거절 11 · Accumulate·ladder 보류 기록 · EXT_BREACH_RECOVERED_AT_OPEN · STARTER_SUPERSEDED_BY_TRIGGER · `<코드>_SUPERSEDED` | 결정 행동은 같음 |
| J-S6-1 | 체결가 사건의 묶인 lot(contradicted·UNKNOWN_RECOVERY) 기록: 보유·비청산 lot (LATTICE, 사유) 구간당 1회는 같음, EXIT_BY_AVG lot 재시도의 같은 사유 중복 기록(원인 EXIT_BY_AVG)은 없어짐 | 관문 합침 M1(de 대응표 A.3 M2) — 동결 lot 은 판단하지 않는 스케줄러 규칙 하나 |
| J-S6-2 | 손절 이탈 + LIVE-12 잠정 자본행위(매도 상한 0): 태그 = 격자에 가격이 먼저 들어가 lot EXITING → emit_exit 가 CORPORATE_ACTION_PENDING 보류(EXITING 인데 매도 없음), 새 = reducer 사건 전 gate g7 보류, lot OPEN + 시한 무장. 매도 없음은 같음 | 합침 M3(A1.3), 태그 쪽 '매도 없는 EXITING' 결함 |
| J-S6-3 | 1R 없는 lot(평단 ≤ 초기 손절)의 봉 위 손절 이탈: 태그 봉 경로 = 기록 없음, 새 = 매도 진행 중·물러남 관문을 먼저 지나 EXIT_WORKING·REISSUE_BACKOFF 기록·cancel_first 가능. 시한 무장은 같음 | 사건마다 다른 순서 → 체결가 경로 순서 하나(g20i 마지막). 해당 lot 사실상 없음 |
| J-S6-4 | LEDGER_BEHIND 확대를 다른 관문에 보류된 매도 요청에서도 기록(구간당 1회). 태그 = 다른 관문 통과 뒤에만 ledger_check | gate g20x 독립 행, 기록 시점만 |
| J-S6-5 | 재량 매도에서 broker truth·시장 사건 나이를 못 읽으면 UNJUDGED 보류(원인 명시). 태그 = TRUTH_NOT_FRESH·STALE_ESCALATION. 매도 안 함은 같음 | 모름을 정상으로 바꾸지 않음(AGENTS §3·10-13 원인 명시) |
| J-S6-6 | 같은 체결가에서 시작 lot 무효화 매도(x6)·EXIT_BY_AVG 재시도(x8)가 사다리 철회(withdraw_losing_add·withdraw_held_entry)보다 먼저 판단. 매도가 진행 중 매수를 회수하는 결과는 같음 | 기계별 판단 → compose 순서 |
| J-S6-7 | 조건이 바뀐 재발행 물러남을 lot 의 첫 보호 요청에서 해제(태그 = 앞 관문 통과 때만). 해제 조건은 같음 | backoff_holds 를 관문 입력으로 미리 읽음 |

| I5 | 손절 이탈 매도의 g20i: lot 기하를 모름(pm_inputs_ready U) → **통과** + `UNKNOWN_PASSED{gate: 원자=원인}` 기록. 태그 = 보류(1R 대기). 기하를 알고 양의 R 이 없으면(pm_no_positive_r 참) 태그처럼 보류 | §3 보호 요청의 관문 U(de 성질 12, 2e3fed866·c87656eeb) · [결정 — 보호 매도 쪽으로만] |
| J-S6-11 | 불타기(158332313): 봉 자기 가격 공급이 lot 을 Open/Reducing 밖으로 옮기면 g2o 가 EXIT_WORKING 보류를 기록(태그 = 조용히 반환, 사실상 도달 불가). 사이징 산술 거부·ScaleMismatch = g19r ADD_REFUSED 로 그 add 요청만 보류(bbf94cb7d) — 태그·초안은 lot 결정 롤백 + LOT_CONTRADICTION 동결 또는 호출 전체 거부였음(태그 결함 함께 닫힘). 호출·그 lot 의 다른 결정은 계속(보호 경로 불간섭) | [기록] |
| J-S6-12 | 존 돌파 봉: 돌파가 마지막 계획 다리를 폐기하면 pm b3 trail(legs_done)이 **그 봉에서** 발화 가능(태그 = 변형 제안을 zone_step 전에 계산해 한 봉 늦음) | 두 단계 판정(존 → invalid·exit·pm 한 compose), 태그 지연 = 순서 부산물 · 리드 10-14 · [결정 — 돌파 봉 trail 한 봉 빠름] |
| F-1 | 입력 없음 → U + `INPUT_*` 원인(무효 조건 9·fill_bar_low·gap_midpoint·mark 3종·VWAP·RVOL·시장 사건 나이). 태그 = 조용히 거짓 | AGENTS §3·10-13 원인 명시 · [기록] 단 조건이 긍정형으로만 쓰일 때 — 부정형(`NOT cond`) 행은 태그에서 거짓→발화, 새로는 U→건너뜀이라 결정 열이 바뀜(de 전수 확인) |
| F-2 | 창 부족 → 거짓 대신 U `FEATURE_WARMUP{have,need}`(P3 M15 2개 미만·R2 3세션 미만·M2·E2 체결 후 봉 없음) | 술어 표 §0 · [기록] |
| F-3 | B2·M2 조건이 수준 입력 없이도 참, 수준(brk_b2_raise·entry_bar_low)만 U. 태그 = 수준 없으면 조건 자체 없음 | 값 = 특징 층, 수준 = 판단 층 · [결정 가능: cushion·체결 M1 봉 없는 lot] 수준 U 인 올림 행이 `_taken` 기억을 남기지 않아야 태그와 같음(de 확인) |
| F-4 | mark·close_window_print·ext_low_session 의 거친 척도 값을 시장 척도로 올려 읽음. 태그 = lot 척도와 다르면 off_grid | MarketId::price_scale(올림만) · [결정 이론상] 태그 시세·봉 읽기도 이미 올려 읽어 off_grid 경로 없음 — 재생 off_grid 기록 0 이면 차이 0 |
| F-5 | truth_state 창 판정 시각 = 공급 as_of. 태그 = capital view 를 읽은 커밋 시각(틱당 1회) | 공급은 as_of 하나 · de S6 이 as_of = 그 커밋 시각으로 넘김 → 차이 없음 |
| F-6 | ext_low 분봉 = Sources 에 들어온 분봉을 as_of 까지. 태그 = 30초 재읽기 북(EXTENDED_REFRESH_NS)이라 최근 30초 커밋분이 빠질 수 있음 | **리드 결정: 매 틱 확인**(정민님 '판단 지연 0') — 연장 분봉은 수집기 REST → lake bars_rest_ext·bars_nxt 로만 옴(스트림 없음, de 확인: extended_tape.rs·runner extended_observations). 30초 북 삭제, 틱마다 bucket CURRENT stat 1회 → 바뀐 때만 재읽기. 지연 = 수집기 커밋 주기, 연장 이탈 보호 매도가 최대 30초 빨라짐 [결정 — 보호 쪽으로만] |
| F-7 | 커널 오류·SETUP_*·MOM_*·PLAYBOOK_*·GEOMETRY_REFUSED·BAR_STORE_UNFIT: 태그 = PlanFailure::Package 로 그 패키지 view 후보 **전부**의 결정을 버림(scan.rs:1795–1802), 새 = 그 개체 하나만 U. 패키지 전체가 못 쓰는 조건이면 각 개체 입력이 U + 패키지 단위 기록 한 줄 | 리드 결정 10-14(한 개체 오류가 다른 후보를 눈멀게 하지 않음) · [결정 — 오류가 난 날만]. warmup 도 같은 원칙: 층이 `FEATURE_WARMUP{have,need}`(warmup_<tf> = 패키지 선언 warmup_bars), host BarsUnavailable::Warmup 결정 관문은 진입 단위에서 빠짐 — 위험 늘리는 요청의 U = 보류라 진입 안 함은 같고 기록 코드만 다름 |
| F-8 | 플래너의 플레이북 승격(BRK→BrkPb) — 점수 카드 **와 추격 기준선(chase_anchor: PB-BRK-PB 터치선 E + ATR/2)·돌파 계열 폭 상한(draft_x_model 12 %)** 모두 하나의 정의(de d425cddb3 Prepared::playbook()): 태그 = plan::after_breakout 이 score_context.d1_recent(최근 BREAKOUT_CONTEXT 봉)만 봄, 새 = 층의 after_breakout_now 하나(완료 D1 전체) — 그 창보다 오래된 돌파는 태그 카드가 PB-BRK, 새는 트리거와 같은 PB-BRK-PB 로 채점 | 같은 입력의 같은 시험 하나(트리거와 점수 카드가 같은 정의, 리드 승인 10-14) · [결정 — 점수·등급·우선순위] |
| F-9 | 척도가 다른 띠: 태그 = 조용히 버림(None), 새 = U(price_scale) + 원인 | 8f 6a6f27510 · 부정형·배제 자리는 U 를 태그 결과와 같게(de 표 unknown 정책) · [기록] |
| F-10 | m5 reclaim 커널 오류: 태그 = false, 새 = U(reclaim_refused) + 원인 | 8f 6a6f27510 · r7/r8 배제 `NOT(support_awaiting_retest AND m5_reclaim_band)` 는 U 를 태그 false 와 같게 · [기록] |
| F-11 | 진입 관문 입력: 세션 달력이 없으면 U(INPUT_MISSING{sessions}). 태그 = session=None 으로 판정 | 모름을 정상으로 안 바꿈 · 운영엔 늘 달력 있음 · [결정 — 실무상 도달 안 함] |
| F-12 | 확인 레인(M5) 없는 PullReclaim·Rev·BrkPb·Ret: U(INPUT_MISSING{bars_m5}) → 위험 증가 요청 보류. 태그 = 빈 조각으로 판정 | 빈 데이터로 결정 = 지어내기 · [결정 — 레인 미수신 때만] |
| F-13 | tick_rvol 품질: Healthy/Degraded 밖이면 U. 태그 = 품질·세션 확인 없이 읽음(scan.rs:3375) | 8f 특징 층 input_state · [결정 — hold 압력 판정] |
| F-14 | hold 판정 레인 = trigger_tf 하나(태그 hold_of 는 M15 고정, slot 은 묶인 레인) | 한 정의 · S04/T4 는 M15 라 실무 차이 없음 · [기록] |
| F-15 | 비묶인 레인(D1·M15·확인)을 봉 저장소가 못 주면 특징 층 = 빈 레인 → MISSING(U). 태그 = 슬롯 안에서 패키지 거부(D1 unfit). 묶인 레인은 BAR_STORE_UNFIT 그대로. EVAL_REFUSED(가드 VM 산술 거부)도 F-7 처럼 그 개체만 | de E1 527569583 · [결정 — 달력 없을 때 등 실무 도달 드묾] |
| F-16 | ENTRY_CHASE_EXCEEDED 표지를 setup_fire 를 읽지 않는 셋업 패키지에서도 8f entry_chase_exceeded 로 기록(태그 = setup_fire/mom_fire 슬롯에서만) | [기록] |
| F-17 | S7-7 지지 개정의 상한 = min(ready 이후 마지막 D1 종가, X), ready 뒤 D1 봉이 없으면 X(빈 집합의 min). 태그엔 S7-7 자체가 없음 | 리드 10-14 — 개정 1회 기회를 소리 없이 없애지 않음, X 아래만 찾으니 보수적 · [결정] |
| F-18 | 셋업 범위에 짝이 없음(pair_of_scope None) = 설정 오류 → 패키지 거부 + 원인. 태그 = 영원히 대기 | 결정 5(설정 오류는 패키지 단위) · 매매 안 함은 같음 · [기록] |
| F-19 | 점수 입력 레인(FEAT-SCORE-READINGS) = 특징 층 `readable_bars` — 다른 가격 척도의 봉은 빼고 읽음, 호스트 `held()` 는 포함해 읽음 → 척도가 섞인 종목만 점수 읽기 값이 다를 수 있음(그 외엔 같은 봉·같은 거부). 비교기 라벨 = 점수 입력 행별(id 마다 값 또는 원인) | 8f FEAT-SCORE-READINGS · [기록] |
| F-20 | 점수 입력이 특징 층 `score_supply` 로(8f cd9865a83..043461e64, 전환 = de 단위): ① 섹터 선도 순위가 퍼센트로 비교(태그 = 분수) → 1 ulp 안 동률이 다르게 갈릴 수 있음, SectorId 확인 생략·회원 행 밖 종목은 SECTOR_UNKNOWN ② usable_fact 원인 MISSING(태그 NOT_USABLE — truth 뷰는 그 경우를 만들지 않음) ③ 문구 2: regular_days 거부의 `composition: ` 접두 없음·ToD 거부의 공백 줄어듦 ④ regime_index_vs_sma200_pct 생산 안 함(점수표·기록 행·데스크 소비자 없음, 뜰채) ⑤ 공급이 완전하면 0행인 층 자체 원인(CALENDAR_NOT_SUPPLIED·RVOL_TOD_BASELINE_*·RS_*·FEATURES_NOT_READ·NO_ENTRY·호가/흐름 미공급) ⑥ (de 전환 확인 10-15) D1/M5/M1 점수 행은 읽을 수 있는 봉만(발생·가용 ≤ now·실행 가능 품질·초안 가격 척도 — after_breakout_now 가 이미 읽던 D1 레인) — 태그 score_readings 는 완료봉 전부 → 레인에 실행 불가 봉이 있는 종목은 값이 달라질 수 있음(rs_inputs·섹터 회원은 태그처럼 거르지 않음) ⑦ 섹터 선도 순위·섹터 열기의 대상 섹터 = 시장 회원 표(universe_of)의 자기 행 — 태그는 sector_of(종목) 직접 → universe_of 밖에서 초안된 종목은 SECTOR_UNKNOWN(①의 근거) ⑧ 사실은 있으나 capability 상태가 없으면 REGIME_MISSING·BREADTH_MISSING …(태그 *_NOT_USABLE "<cap> None", FactSnapshot 의 Quality 관례 — 드묾, ②의 근거). 확인됨(같음): card_of 의 now = input.at.decision_at_ns() → ToD 기준선 (세션·컷오프·경과) 일치, manage 관문의 Sources 는 점수 입력 없음. ⑨ (3단계 시험 이관 2b6cf8b06·e331e5df3, de 추적 확인 10-15) 바뀐 단언 — 행 원인이 층 자기 원인으로: `score_missing_trend_d1_hh_hl__NO_PRODUCER` → `__NO_CONFLUENCE_FACT`(건강한 합류 사실 없음) · 존 행 원인엔 숫자 없음(NO_CONFLUENCE_FACT·HOLD_PRESSURE_UNSTATED) → D1_HISTORY_SHORT=37 단언은 high52w_nearness 로 · KRX_NOT_PUBLISHED → FLOW_NOT_PUBLISHED=1 · book_age_ms NO_PRODUCER → BOOK_UNREADABLE · 합류 사실이 있으면 next_resistance_r 가 늘 알려짐(NO_BAND_ABOVE) → `sparse` 범위 290,000 → 350,000·score_ppm 689,655 → 571,428(등급 B·qty 100 같음) · 시험 입력 trend_sma50_slope_pct 5.0 → 6.25(정확히 5.0 을 내는 SMA 쌍 없음, 정규화 f = 1 같음) · 기록 행 시험의 입력 = margin_balance_change_pct 1.25(섹터 지수 행은 장중 sector_return_today_pct 점수 행도 세움 — 층 문서 score_inputs.rs:45 확인). PB-PULL 카드 새 증거 행: rs_benchmark_krx:kospi=1·zone_hold_at_e_basis_side_band=1·NO_PRODUCER 자리에 층 원인. 등급·수량·거절은 그대로. 비교 라벨 = 점수 입력 행별(id 마다 값 또는 원인) | 8f 설계 §11 · [기록] |
| B4-TXT | 구조 정리 B4(de cf5087382): 상태 열 기록 문구를 그 결정을 내린 행렬과 특징 층 SubjectExplanation 으로(호스트 두 번째 판독·PLAN_GATE_PARITY 삭제) — ① DESIGNATION_BLOCK 의 (KRX designation observed at <ns>; …) 관측 시각 빠짐, 블록 순서 = kr_status 순 ② DESIGNATION_UNKNOWN 사유 = 특징 층 문구 3종(소스 없음 / 세션 시작 뒤 응답 없음 / 판정 불가: missing·outside) ③ 미결 DISCLOSURE_UNKNOWN = 원자 원인(예 disclosure_blocked=INPUT_MISSING{input=disclosures}) ④ 브로커 대조 미판독 = TRUTH_NOT_FRESH: … (truth_fresh=<cause>) ⑤ 시장 사건 없음 = 
o market event observed (market_fresh=<cause>) ⑥ PLAN_GATE_PARITY 폐기 → 설명 못 하는 기록은 PLAN_GATE_DEFECT{row=…}. 결정(보류/통과)은 같음 — 문구만 | de B4 · [기록] |
| V9 | vwap_turnover_session = 가격 척도 + 소수 6자리 Fixed(태그 f64 몫) | [결정 이론상] 종가가 VWAP 의 1e-6 틱 안쪽일 때만 M2 가 갈림 |
| V11 | ema20_d1 늘 계산(태그 = 불타기 분기 안에서만), 값은 같음 | [기록] OverheatUnknown 등 기록 시점만 |
| V10 | 연장 세션 판정은 아직 host 벽시계 판정 그대로 — 달력이 특징 층으로 올 때 적용 | 지금은 차이 없음 |
| T1-JUNK | 1차 필터에 잡주 하드 거르개 — 탈락 종목의 발견·후보 없음 | 정민님 10-18 #1 · 리드 확정 10-18 06:30 · [결정] |
| T1-SETUP-NEW | 새 쌍 C7·C8·D4·E5(E5_EARLY_UPTREND_BOS)·F4, 새 패키지 S12–S14 | 10-18 #2 · 리드 확정 10-18 06:30 · [결정] |
| T1-STORY | 등급·문턱·자본 순서가 결합 점수 C = w·S + (1−w)·P 를 읽음(coverage_S < 0.5 면 C = P) | 10-18 #3 · 리드 확정 10-18 06:30 · [결정] |
| T1-SIZE | 위험 = 유형 × 등급 × 섹터 역할 표(사다리 4 % → T-III 1 %, 돌파 0.5 % → T-I 1.5 %), 자본 순서에 역할 | 10-18 #4′ · 리드 확정 10-18 06:30 · [결정] |
| T1-ADV | warn 범주 공시 → 1/3 축소, 흡수 반등 추가 | 10-18 #5 · 리드 확정 10-18 06:30 · [결정] |
| T1-BE | 'MFE 1R 본절' 삭제 → 지지 확인 본절, M15 트레일은 진짜 본절 뒤 | 10-18 #6 · 리드 확정 10-18 06:30 · [결정] |
| T1-TP1 | TP1 닿음 = 매도 없이 같은 lot 에 TP1 guard(절반 수량 ⌊q/2⌋ 의 손절선 = TP1 − 쿠션, 위로만 · 그 수량의 유효 손절 = max(guard 선, 구조 손절)) — 로트 쪼개기 없음(리드 G1 보정 10-18 11:0x: 쪼갠 lot 은 체결 없이 실행 원장에 못 들어가고 1R 고정·복구 계약을 바꿔야 함) · guard 선 아래 = exit x3g → sell.guard(보호 부분 매도, x3 다음) · TP2 = guard 수량의 익절, 닿을 때만 거는 지정가 · 줄이기는 구조 몫부터 · 1R·열린 위험 = 주 손절 · 강한 띠 거부 = 기록만(zone.tp 삭제) · 약한 띠 조임 삭제 · 백업 손절 = 종목당 조건주문 여럿이면 선마다, 하나면 전체 수량을 가장 낮은 손절에 | 10-18 #7 · 06:2x 정정 · 리드 확정 · 11:0x 보정
| T1-PYR | 플레이북 lot 불타기 가드(TP1 뒤·눌림-재돌파·과열·본절 근처·추가 뒤 손절 ≥ 평단) · 과열 조임 | 10-18 #7 · 리드 확정 10-18 06:30 · [결정] |
| T1-HELD | 보유 중 셋업 신호 → 불타기 요청·지킬 존 후보·기록 | 10-18 #2 · 리드 확정 10-18 06:30 · [결정] |
| T1-US-LADDER | US 사다리 프로필 · T4 대기 전 쌍 | 10-14 parity · 리드 확정 10-18 06:30 · [결정] |

- 분석 출력(결정 아님): 1단 analysis_universe.v4 = fiscal_month 열 하나 + source 문자열("lake analysis_universe.v4")만 다름, 기존 값 불변. 결산월이 들어가 빈칸이던 리포트 값(심층 없는 KR·US 결산월·BPS 날짜·달력 정기보고서 행)만 채워짐. KR kis_value_master 참조 행 1회 개정(RPT-FYE).
- 차이 아님(8f 확인): VI 첫 CLEAR 60초 RESUMING(태그 vi_state_at·vi_hold 그대로) · d1_close 시장 척도(태그 lot 척도 = price_scale) · 재생 면제 quote·designation·vi(g15e1·g15p·g16e3·63c59ca06) · quote_state 5코드(runner 3상태의 세분).
- **재생 비교의 열 구분**: 결정 열(주문 방향·수량·지정가·세션, 손절선, 불타기, 청산, 시한 무장, lot 상태) vs 기록 열(보류·거절 사유 코드와 그 시점). J-S6-* 와 '기록만 늘어남'·관문 합침은 기록 열 차이만 설명한다 — 결정 열 차이를 이 줄들로 설명하면 안 된다(J-S6-2 의 lot 상태 EXITING→OPEN 은 예외로 명시).
- de 가 S6 에서 고친 표 초안 결함 3건(③ 0주·청산 중 lot 시한 무장, LIVE-12 의심 시세 때 ③·대체 매도, 세션 닫힘 vs 자료 불량 순서)은 태그대로 되돌린 것 — 재생 차이 없음.
- designation: 63c59ca06 designation_unknown = UNKNOWN ∨ NO_SOURCE ∨ NO_OBSERVATION, designation_unobserved = NO_SOURCE ∨ NO_OBSERVATION(옛 DesignationGate::Unknown{observed:false}), g13d·g13ed 재생 면제 = plan.rs gate 3·runner 불타기 차단과 같음 — 차이 없음.

- 이미 태그 96f3731d4 에 들어 있어 차이를 만들지 않는 것: A5·A6·A8·A9·A10·A11·A12·D7/NXT ⑦·D8·D9 (de 가 merge-base 로 확인). US 사다리(프로필 시장 목록)의 태그 포함 여부는 재생 준비 때 확인.

재생: 같은 실거래일(같은 lake)을 태그와 새 구조로 각각 → 같은 시각·개체의 결정(주문·손절·불타기·청산·보류 이유)을 행 단위 비교. 이 표로 설명 안 되는 차이 = 기능 손실.

## 8. 마지막 빌드 순서 (중간 빌드 없음)

1. 세 영역 구현 완료 + 각 기능 보존 대응표의 모든 줄 처리(대응 없는 옛 코드 = 남김).
2. 리드 병합(정적 검사: 배열 길이·구조체 리터럴·경계 위반 import) → 검수(영역별 독립 검토).
3. Windows 빌드·clippy -D·전체 시험·휠·pytest·데스크 vitest/svelte-check.
4. 실거래일 재생(태그 vs 새 구조, 행 단위) → 설명 안 되는 차이 0.
5. KOSDAQ 지수·af 데이터 적재(새 휠) → 리허설(live 사본: 세대 21→26, lot 변환, 부팅 메모리) → 설치 → Shadow·모의 전송.

## 9. 실거래·수동 주문 계약 (정민님 2026-10-14 14:5x — owner-decisions 맨 위)

목적: ① 토스 실계좌 자동매매를 계좌별 ON 하나로 켤 수 있게 짓는다(켜는 건 정민님) ② 종목분석 화면의 접고 펴는 주문 팝업에서 세 모드(Shadow·모의·실거래)로 사람이 주문 ③ 사람이 낸 주문도 체결되면 lot 으로 시스템이 관리. 판단·시나리오·사이징·관리 코드는 그대로, 바뀌는 건 venue·사람 명령·데스크.

### 9-1. 모드 = 계좌 (새 모드 개념 없음)
| 모드 | 계좌 | venue | 실전송 |
|---|---|---|---|
| Shadow | KR-SHADOW-1 · US-SHADOW-1 | SHADOW(반사실) | 0 |
| 모의 | KR-PAPER-1 | KIS_PAPER | `[[paper]] submit` |
| 실거래 | KR-LIVE-1 · US-LIVE-1 | **TOSS** | 그 계좌 ON(승인 이벤트) 뒤에만 |
- 팝업은 계좌를 고르고 execd 가 그 계좌의 venue 로 보낸다(계좌별 venue 는 이미 있음). 실거래 계좌 선언 = 운영 파일 `[[live]]`(account_id·market·currency·자격증명 env 파일 경로·opening 자본·주문당 명목 상한·일 신규 위험 상한) — 설치 때 정민님 확인. DB 에 계좌번호 열 없음(모의와 같은 규칙), 토스 `accountSeq` 는 부팅 때 `GET /api/v1/accounts` 로 해석.

### 9-2. ON / OFF
- **ON = 기존 `LIVE_ENABLE{account}` 사람 명령**(데스크 버튼, IMP-60 §4 다섯 축 + OS 운영자 SID, 리비전 이동이면 STALE 거부) → stock-human(human.sqlite 단독 기록자)이 그 명령이 APPLIED 되는 같은 트랜잭션에서 `human.sqlite` `live_account_approvals`(세대 3→4, 추가 전용) 에 durable 승인 행 → `ApprovalEvidence` 생산자(지금 `none()` 뿐) → preflight 5 `MODE_APPROVAL` 이 **그 계좌만** 통과. 승인은 OFF 까지 유지(재시작에도), 부팅·첫 1시간 점검·데스크에 ON 상태 표시.
- **OFF = 새 `LIVE_DISABLE{account}`(위험 축소, stale 에도 통과)** → 그 계좌 신규 위험 즉시 정지, 보호 매도는 계속(AGENTS §2). 킬은 별도·우선.
- ON 거부 사유를 정확히(코드): venue 미선언·feature 미빌드·자격증명 판독 불가·broker truth 미대조·대조 미정리·자격증명 소유 계약 불충족.
- **ON 판정의 출처(리드 10-14 21:xx, de 결정 1 = (a)+execd 관문)**: 위 사유는 실거래 execd 만 계산해 `live_venue_status.json` 에 쓴다. runtime 의 LIVE_ENABLE evaluate 는 그 파일을 **거부 쪽으로만** 읽는다 — 파일에 적힌 차단 코드를 그대로 거부 사유로 넘기고(고정 목록 없음), 없음·해석 불가·stale 이면 stale 계열 코드로 거부(실거래 execd 가 안 떠 있으면 ON 불가 — 의도). 파일이 '통과'라고 해서 승인이 생기지 않는다. execd 의 자체 관문이 최종. LIVE_DISABLE 은 파일을 읽지 않는다. **구현(de f2f55d9ab)**: `stock-host live_on.rs` — 코드 LIVE_ACCOUNT_UNDECLARED(호스트 미선언)·LIVE_STATUS_ABSENT·LIVE_STATUS_UNREADABLE·LIVE_STATUS_STALE(계좌 cash_validity 초과 또는 미래 시각)·LIVE_VENUE_UNDECLARED·venue 미개방 = 그 reason_code(없으면 LIVE_VENUE_DISABLED)·차단 = 첫 `on_blockers` 코드(전체는 detail). 승인 행은 `HumanStore::finish` 가 APPLIED 영수증과 같은 트랜잭션에서(ON = approved_at_ns + declaration sha256, OFF = revoked_at_ns, 시각은 영수증에서), 거부된 명령은 행 없음. 더 이상 선언되지 않은 계좌의 OFF 도 TOSS 로 기록(다시 선언될 때 ON 이 되살아나지 않게).

### 9-3. 사람 주문 (기존 명령 확장, 새 경로 없음)
- 명령: `NEW_ENTRY`·`ADD`(위험 증가) · `REDUCE`·`EXIT`(위험 축소 — 지금 HUMAN_REDUCE/HUMAN_PROTECT 효과). 페이로드 = {account_id, instrument_id, side, order_type MARKET|LIMIT, qty, limit_price(LIMIT), tif DAY(기본)|OPG(KR)|CLS(US LIMIT), **stop_line(NEW_ENTRY 필수)**, tp_line(선택), expected_revision, ttl}. 수량은 사람 값 — 한도는 현금(매수가능)·실거래 주문당·일 상한(통째 거절)·그 lot 의 1R·호가단위·가격띠(preflight 13)뿐. **종목 30 % 집중 한도는 자동 planner 의 자본 규칙이라 사람 주문엔 없다**(리드 10-15, 4차 검수 MED-2 — 옛 문구 "preflight 가 30 % 검사"는 사실이 아니었음). planner 전용 필터(VI·공시·지정 종목·SESSION_CLOSING)도 사람 주문엔 적용 안 됨 — 브레이크(킬·범위 킬·일시정지·drain·LIVE_OFF·시계)와 신선한 브로커 대조(truth)는 적용.
- 흐름: 데스크 → surface 명령(기존 보안 그대로) → human 파이프 → runtime evaluate → OrderIntent(origin HUMAN, purpose ENTRY/ADD/REDUCE/EXIT) → execd preflight 13 → 그 계좌 venue. **우회 없음** — 실거래 계좌는 ON 이어야 하고, Shadow 주문도 Shadow 체결 규칙을 탄다. 결과(PreflightDenied 사유 포함)는 명령 영수증으로 팝업에.
- 체결 → reducer lot(origin HUMAN). 관리 = V4 축 행: 초기 손절 = stop_line(= H, X = H), 손절 raise-only·본절·트레일·보호 청산 적용. **존 기계는 정민님이 고른 플레이북에만(리드 10-14 22:xx, owner-decisions 기록)**: NEW_ENTRY 선택 키 `playbook` = none(키 없음 = 기본, 비플레이북 — 열린 lot 4개와 같은 관리, 존 기계 없음) | PB_PULL | PB_BRK(stock-judge `Playbook` 코드 철자, 그 플레이북 존 기계, 스캔의 그 종목 존 — 못 읽으면 evaluate 에서 코드로 거부, 존 없는 플레이북 lot 은 열지 않음). 시스템이 사람 매매의 플레이북을 추정하지 않는다(AGENTS §3). lot 정체 = 내장 패키지 `HUMAN_MANUAL@1.0.0`(SWING_PM_V4, 항상 적재, 후보 id `<instr>:HUMAN_MANUAL@1.0.0:CMD-<id>:DAYS:1`, lot id 는 늘 `#account` — 스캔 후보를 움직이지 않음). 체결 때 이미 stop_line 아래면 lot 을 열고 첫 마크에 보호 청산 — 영수증·lot 메모에 그 사실. **H2 결정(리드 10-14 23:xx, de X1–X5)**: ① playbook none = 구조 바닥 없음(entry_structure_lo None — ScenarioCoordinates 는 손절 이하 바닥을 거부) → X 종가 확인·① 연속 끔, stop_line = H, 이탈 = 보호 청산. ② **사람 시장가 BUY = 상한 지정가**(예약가 × (1 + HUMAN_MANUAL chase_cap), 호가 격자로 내림) — reducer 의 1R 고정(RiskBudgetFixed: 약정 위험 ≤ 1R)이 시장가 체결가를 모르므로 1R 은 상한에서 고정, 본절·trail·MFE 의 주당 R 은 체결가(managed_risk). 상한을 넘으면 나머지는 상한가에 걸린 주문(정민님이 취소·정정). 팝업 표기 "시장가 (최대 체결가 = …, +…%)", 영수증·lot 메모에 상한. 매도(REDUCE/EXIT) 시장가는 진짜 시장가. 상한에서 고정한 1R 은 불타기 크기·사다리 여유 예산에 그대로 쓰여 체결가 기준보다 최대 cap%(3 %) 넓다(RiskBudgetFixed 안, lot 메모에 reservation·limit = 상한·chase_cap_ppm 기록 — de U5a 113ec7f52). ③ 플레이북 lot: HUMAN_MANUAL 은 발견 규칙 없이 id 로 플레이북 허가(EVT_PLAYBOOK_PM_PACKAGES 선례), support_playbook 은 개설 때 직접. PB_PULL X = 합류 지지 밴드 하단, PB_BRK X/E = 뚫고 산 밴드(피벗 = E), 둘 다 E = 지정가 또는 상한, X ≤ stop_line 이면 거부 — 시스템 자기 플레이북 정의를 정민님이 고른 플레이북에 적용(추정 아님). runner 가 틱마다 뷰가 있는 종목의 합류 사실을 호스트에 진술 → evaluate 동기 거부 HUMAN_PLAYBOOK_ZONES_UNREAD·HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP, 발주 때 재확인(뷰가 바뀌면 REFUSED, 주문 없음). ④ HUMAN_MANUAL = 레지스트리 패키지(정상 배포로 ACTIVE) — 그 버전에 묶인 lot 이 열려 있으면 인계가 은퇴시키지 않음(코드로 거부, §7 S9-HM). OPEN_LOTS 는 체결 전 관리 중 lot(position_state 의 CLOSED 아닌 행)까지 세므로 모든 전략의 activate·retire·**supersede**·인계 보고가 그 창도 막는다(스캔 전략은 열린 후보가 이미 막던 창 — 실제 변화 없음). ⑤ runtime gen 26: `human_handoff_resolutions` CHECK = FILL·RECONCILE·EXPIRY·ISSUED·REFUSED + code 열(ISSUED·REFUSED 필수), ISSUED 는 commit_tick 트랜잭션 안(예약과 같이) — 코드 MODIFY_CANCEL_REFUSED·MODIFY_REPLACE_REFUSED·MODIFY_REPLACED·MODIFY_FILLED_NO_REPLACE·HUMAN_ORDER_ISSUED.
- **사람의 추가 매수 = 무효화 범위 안이면 허용(정민님 10-15 "무효화 범위 안에서 물타기는 가능", 리드가 그 전에 정한 '수익 중·평단 위' 조건 철회)**: 같은 종목에 lot 이 있는 사람의 매수(ADD·두 번째 NEW_ENTRY·일부 체결 정정의 남은 수량)는 평단 아래도 허용 — 조건은 매수가 > 그 lot 의 현재 손절(무효화)이고 손절이 내려가지 않는 것(STOP_RAISE 는 올리기만). 손절 이하 매수 = BELOW_INVALIDATION 거부(정정이면 MODIFY_REPLACE_REFUSED: BELOW_INVALIDATION). 이것이 AGENTS §2 의 물타기 선 — 시스템 사다리(가격 엄격 하강, 모두 손절 위)와 같은 선. PYRAMID_WHILE_LOSING·수익 중·평단 위 조건은 **시스템 불타기에만**. 시스템 불타기의 크기 규칙(×0.5·최대 3회)도 사람 ADD 엔 없음. **위험 예산(owner-decision 9)**: 사람의 추가 매수는 명시적 예산 사건 — HumanAddRequested 가 그 lot 의 1R 을 수량 × (매수가 − 현재 손절)만큼 올리고 영수증·lot 메모에 "위험 예산 X → Y". 시스템 사건엔 RiskBudgetFixed 그대로. 바깥 한도 = 현금·실거래 상한(통째). 신선한 매수호가 공급·보호 기한(PROTECTION_DUE) 중 추가 금지는 유지. 시장가 ADD 도 상한 지정가. 사람 주문은 사람 몫을 자르거나 다른 주문을 취소하지 않는다(PLAN_LIVE·ADD_LIVE·SELL_WORKING 은 거부 사유).
- **익절선(HUMAN_TP) = 관리가 지켜보는 선, 브로커에 미리 걸지 않음(리드 10-15, 5차 검수 HIGH-2 — 10-14 의 '걸어 두는 지정가 매도' 설계 폐기)**: 걸어 둔 전량 지정가 매도는 백업 손절 수량(min(lot, 브로커) − 걸린 매도)을 0 으로 만들어, 실거래 execd 가 죽으면 하방 보호가 없어진다. 그래서 익절선은 lot 속성이고, 매수호가 ≥ 선인 마크에서 관리가 lot 전량 Reduce(LIMIT 선 가격·DAY·원인 HUMAN_TP·주체 HUMAN)를 **관문 표를 거쳐**(g4l·g5o·g11·g14·g15r 적용) 낸다. 안 체결되고 다음 마크에 매수호가 < 선이면 취소하고 다시 지켜본다 — 걸려 있는 시간은 한 번 닿은 동안뿐(세션 내내 아님). 보호 청산은 다른 걸린 매도처럼 취소 우선. 선 변경·해제 = 위험 축소 사람 명령 TP_LINE {tp: Option<가격>}(POSITION, stale 통과, 해소 APPLIED HUMAN_TP_MOVED / TP_RETIRED). 삭제: 비켜서기(yield)·청구(claim)·세션 6회 상한·g17t·매일 다시 걸기. **사람이 명시적으로 건 지정가 매도(REDUCE/EXIT LIMIT)** 는 그대로 걸리고, 토스 409 때문에 그 종목의 기계 BUY 는 보류(HUMAN_SELL_RESTING), 사람의 두 번째 BUY 는 대기 — 시스템이 사람 매도를 취소하지 않는다. 그 매도가 걸린 동안 백업 손절은 그만큼 줄어든다 — 팝업 확인 전·영수증에 그 문구.
- **사람 매수를 취소하는 것은 시스템 보호 청산뿐(리드 10-15 저녁, 7차 검수 F6 — 위임 범위 결정)**: 시스템 재량 청산(EXIT_BY_AVG·스타터 무효화 등, 보호 x1–x4 아님)은 같은 종목(계좌·종목 쌍)에 사람 BUY(ADD·NEW_ENTRY·남은 수량)가 걸린 동안 **관문에서 보류**(기록 1회) — 내보내지 않으므로 lot 의 걸린 매수 회수(reap)도 일어나지 않고 venue 왕복(OPPOSITE_BUY_KEPT)도 없다. 사람이 그 매수를 취소하거나 체결·만료되면 청산이 나간다. 시스템 자기 매수(불타기·사다리)는 재량 청산이 그대로 회수한다. 보호 청산(손절 이탈 등)은 사람 ADD 까지 lot 의 걸린 매수를 회수·취소한다 — 규칙대로. 손실은 손절선이 묶는다(보호 쪽은 건드리지 않음). venue 에서 사람 SELL 은 시스템 출처 BUY 만 취소한다(사람 BUY 는 OPPOSITE_BUY_KEPT).
- **ORDER_MODIFY = 취소 후 재주문(설계)**: 수량 감소 정정은 원주문의 시간 우선순위를 잃는다(가격 정정은 원래 잃고, 토스 정정도 새 orderId). 취소 확인 뒤 재주문이 거절되면 주문은 없어진 상태 — 영수증에 그대로. 취소와 확인 사이 부분 체결 = 재주문 수량 = 새 총량 − 체결분(≤ 0 이면 재주문 없음). 핸드오프 해소 어휘에 REFUSED 추가(runtime gen 26, 메모리 단위와 한 단계).
- **정정 대상별 재주문(리드 10-15, de U8)**: 걸린 REDUCE/EXIT 매도 → 새 가격 보호 매도 · 사람 ADD → 새 HumanAddRequested(수익 중·RISK_BUDGET 재판정, 거절이면 MODIFY_REPLACE_REFUSED = 주문 없어짐) · 진입 미체결 → 원 NEW_ENTRY 조건(stop_line·playbook·tp_line·confirm)으로 새 진입(새 시각·정정 자기 만료로 재판정) · **진입 일부 체결 → 남은 수량을 같은 조건의 새 lot 으로**(체결분은 기존 lot, 각 lot 자기 1R, 같은 CMD- 후보로 한 명령의 두 lot 표시, 영수증 "체결된 N주는 기존 포지션, 나머지 M주는 새 포지션(같은 손절선)") — 단 **무효화 선(AGENTS §2, 5차 검수 MED-2 → 정민님 정정)**: 같은 종목에 lot 이 있는 사람의 두 번째 NEW_ENTRY·남은 수량 lot 은 매수가 > 기존 lot 의 현재 손절이어야 하고 아니면 BELOW_INVALIDATION(정정이면 MODIFY_REPLACE_REFUSED: BELOW_INVALIDATION) — 평단 아래는 허용; 원 lot 이 청산 중·보호 기한·시나리오 청산이면 남은 수량 재주문 거부; 시스템이 회수한 이유가 정정 취소 뒤에 생겨도 기록해 정정 거부. 재판정(존 X/E·시장가 상한·실거래 상한 통째·브레이크) 거절이면 MODIFY_REPLACE_REFUSED. 사람 STOP_RAISE 결과 = 해소 APPLIED + HUMAN_STOP_RAISED(gen 26 같은 단계).
- **confirmHighValueOrder(스펙: 1억 이상은 방향 무관 필수, 30억 이상은 무조건 422)**: 위험 축소 주문·백업 조건주문 = 항상 true(청산이 막히면 안 됨) · 자동 신규 위험 = true(정민님 선언 주문당 상한이 금액 인지) · 사람 신규 위험 = 명령의 confirm_high_value(OrderIntent 로 운반, D7 재확인). `[[live]]` 주문당 상한은 30억 미만만. 30억 이상 위험 축소 주문은 고유 코드 + ESCALATION(주문 쪼개기 없음 — intent 당 브로커 주문 하나 불변식). **tp_line = 그 lot 에만 적용하는 사람 익절선** — 브로커에 미리 걸지 않고 관리가 지켜보다 매수호가가 닿으면 전량 지정가 매도(HUMAN_TP, 아래 \"익절선\" 항목 — 10-15 설계 변경). 자동 lot 의 '고정 익절 없음'(10-06)은 그대로.
- **명령 모양 확정(리드 10-14 15:3x, 84 제안 + 수정)**: NEW_ENTRY target SYSTEM=account, payload {instrument_id, side BUY, order_type, qty(lot 수량 척도), limit_price?(시장 가격 척도, LIMIT 만), tif, stop_line(필수), tp_line?, confirm_high_value?(Count 1 — 팝업 두 번째 확인만, 토스 venue 만 읽음)} · ADD target POSITION {order_type, qty, limit_price?, tif} · REDUCE/EXIT target POSITION, 선택 키 order_type·limit_price·tif(없으면 시장성 보호 매도) · LIVE_ENABLE target SYSTEM=account 빈 payload, 다섯 축 · LIVE_DISABLE 위험 축소(브레이크 class, stale 통과) · **ORDER_CANCEL·ORDER_MODIFY** target ORDER(MODIFY {qty?, limit_price?}), class 위험 증가(다섯 축·STALE 거부 — 보호 매도를 지울 수 있음), **사람 origin 주문만**. expected_revision·ttl 은 HumanCommand 쪽(데스크 TTL 60 s). 새 변형·runtime 팔·stock-human 정합 = de 한 주인, OFFERED·데스크 사전 = 84 가 그 뒤. lot 에 origin HUMAN|AUTO 기록(de) → 데스크 표시(84).
- **lot 출처 값(리드 10-14, 기존 `EconomicBook`·`ActionActor` 어휘)**: 실거래 계좌 자동 = AUTO_LIVE · 실거래 계좌 사람 주문 = MANUAL_LIVE + Human · Shadow·모의 계좌 사람 주문 = SHADOW + Human(모의 전용 장부 없음) · MANUAL_TOSS = 토스 앱에서 시스템 밖으로 연 포지션만(관찰).
- 팝업 미리보기는 계산하지 않는다 — 백엔드 사실만(호가·매수가능·판매가능 수량·수수료·호가단위·가격띠, 실거래는 토스 GET). 최종 판정은 영수증의 preflight 결과.

### 9-4. 토스 venue (`stock-broker-toss`, feature `toss-live-order`)
- 근거 = `docs/research/2026-10-14-toss-openapi/SOURCE.md`(공식 openapi.json 1.2.24). 주문 POST 재시도 0. 멱등 `clientOrderId`(≤36자) = 우리 intent 의 결정 키. **UNKNOWN**: 10분 안 = 같은 clientOrderId 재요청(스펙상 이전 결과 반환)만, 10분 뒤 = `GET /api/v1/orders?status=OPEN|CLOSED`·`/orders/{orderId}` 대조로만 — 맹목 재전송 금지. 정정·취소 = 새 orderId 사슬. 체결 = 웹소켓 `realtime-order` + GET 대조(5 s). 요율 = 그룹별 토큰 버킷 헤더(`X-RateLimit-*`·`Retry-After`) 준수. 1억 이상 `confirmHighValueOrder` 규칙은 9-3 끝(10-14 22:xx 정정 — 옛 '사람 명령에서만'은 보호 매도를 막으므로 폐기).
- 집행 스키마 세대 8→9: `mode` 에 LIVE, `venue` 에 TOSS, `real_submit_count` 는 PAPER·LIVE. live 거부 층 11개는 '승인 증거 없으면 거부'로 바꾸고 시험은 지우지 않는다(뜻을 바꿔 유지). 브로커 뷰(GET 전용 allowlist·`POST /api/v1/orders` 비허용 시험)는 그대로 — 주문은 다른 프로세스.
- **보호 공백(SB-48 C)**: 실거래 lot 은 토스 조건주문 SINGLE(시장가 매도)을 손절선 아래 버퍼에 백업으로 둔다 — 우리 손절 판단이 주(主), 스택이 죽었을 때만 브로커가 막음. 손절 상향마다 modify, lot 종료 뒤 취소. 우리 보호 매도는 조건주문을 기다리지 않는다(중복 체결은 판매 가능 수량에서 거절됨을 확인). 버퍼 값 [U]. **백업이 줄어드는 경우(10-15 명시)**: 백업 수량 = min(lot, 브로커 보유) − 우리가 건 매도 — 사람이 명시적으로 건 지정가 매도가 있으면 그만큼 줄고 전량이면 0(그동안 하방은 런타임 손절만). 익절선은 걸지 않으므로 백업을 줄이지 않는다. 취소 응답이 사라진 매도는 대조로 다시 살아나면 취소를 다시 묻고, 보호 기한을 넘겨 보류된 보호 매도는 ESCALATION(5차 HIGH-3). **만료 갱신(재검수 HIGH, 10-14)**: 보유 시간 제한이 없으므로 만료 임박 시 modify 로 갱신, 60 s 목록 대조에서 사라진 WATCHING 행 = Unknown → 운영자 알림 → lot 이 열려 있으면 다시 건다(종목당 조건주문 하나). 우리 것 채택은 종목·방향·수량·트리거 정확 일치만, 정민님이 앱에서 건 조건주문은 건드리지 않고 알림만.
- **실거래 상한(리드 10-14)**: `order_notional_cap`·`daily_new_risk_cap` = 정민님 선언값. venue(toss_venue admit)가 최종 판정(신규 위험 명목 = BUY 또는 신규 위험 목적 × 예약가, 일 = KST 날짜 송신 합). planner 는 같은 측정 함수 하나로 수량을 min(1R·현금 수량, 주문당 상한 ÷ 가격, (일 상한 − 오늘 실거래 신규 위험 명목) ÷ 가격) 로 잘라 intent 를 태우지 않는다(1주 미만이면 코드로 건너뜀, 잘림은 기록만 — 감액 곱수 아님).
- **실거래 링크 outbox 자리(L3, de; 8차 감사 I1-A, 리드 6e 10-15)**: 실거래 계좌의 청산·불타기·취소 프레임은 틱이 함께 쓰는 실거래 프레임 예산에서 나간다 — 러너가 관리 호출 전마다 `Rooms::live`(실거래 outbox 여유 − 이 틱이 이미 모은 실거래 프레임: 관리·사람 주문·진입)를 `ManageRuntime::set_live_room` 으로 알리고, 관리는 보내는 프레임마다 하나씩 뺀다. 남은 자리가 요청의 프레임(주문 — 작동 중인 청산에 묶이거나 그 뒤에서 기다리면 0 — 과 보호 매도가 먼저 청하는 걸린 매도 취소)보다 적으면 gate `g4l` hold(LIVE_OUTBOX_FULL): 그 요청만, 보호 매도도 hold 하되 보호 기한 무장·기한 넘기면 ESCALATION 한 번, 그동안 9-4 브로커 백업 손절. 자리가 안 되는 취소는 원하는 채로 첫 자리에 나간다. 열린 링크의 여유를 못 읽으면 자리 0; execd 가 없어도 자리가 있으면 프레임은 outbox 에 쌓이고 전달 시각의 실거래 execd preflight 가 다시 판정한다. commit_tick 의 실거래 검사는 최후 방어선. **구현(de 3a255c673, I1-A 96faff323)**: g4l(보호·재량·축소·불타기 ∧ `account_frames_held` = 실거래 링크 계좌 ∧ 남은 자리 < 요청 프레임), raise 는 프레임 없음, 진입은 Rooms 의 OUTBOX_BACKPRESSURE, 사람 주문은 러너 문, 기한 매도 hold 시 에피소드당 ESCALATION 한 번(`live_outbox_detail`).
- **연장 세션 [U]**: 실거래 `extended_orders = false`. 스펙(1.2.24)은 장 캘린더에 KRX·NXT 프리/정규/애프터·US 데이/프리/정규/애프터 세션을 두지만 주문 쪽은 "DAY: 정규장 종료까지 미체결분은 자동 취소"·소수점/금액 주문 "정규장 시작 ~ 종료 1시간 전" 만 적고, 수량 지정가 주문의 NXT·US 연장 세션 접수를 적지 않는다 → ON 뒤 실계좌로 확인할 때까지 연장 세션 이탈은 EXT_SESSION_ORDER_UNSUPPORTED hold(모의와 같음).

### 9-5. 자격증명·프로세스 (AGENTS §4)
- 모의 키와 실거래 키를 한 프로세스에 섞지 않는다 → **실거래 계좌는 별도 execd 인스턴스**(같은 바이너리, 실거래 계좌만 소유, 모의 키 0). runtime 은 계좌로 execd 를 고른다. 브로커 뷰의 토스 읽기 키와 같은 키를 실거래 execd 가 쓰는 것은 허용(모의/실전 혼합 아님) — 판독은 명시 경로 env 로더, 값 출력 금지.
- **토스 토큰 하나(스펙: client 당 유효 토큰 1개, 재발급 = 이전 즉시 무효)**: 브로커 뷰와 실거래 execd 가 같은 client 를 쓰면 서로 끊는다 → 토스 클라이언트는 `stock-broker-toss` 하나(브로커 뷰도 이 crate 위, 주문 feature 없이), 토큰 = 명시 token_cache_dir 의 캐시 파일 하나를 두 프로세스가 공유: 만료 전엔 캐시 사용, 401 이면 먼저 파일 재판독(다른 프로세스가 갱신했으면 그걸 씀), 아니면 프로세스 간 잠금 아래에서만 재발급. 설치 때 캐시 폴더 ACL = 두 실행 계정. 정민님이 토스에서 실거래용 client 를 따로 만들 수 있으면 공유 없이 분리(선택).
- `safety.rs` 자격증명 소유 계약(브로커 키를 가진 execd = 격리 서비스 계정, 모의만 예외)은 **완화하지 않는다** → 실거래 execd 는 격리 Windows 계정으로 실행 — 설치 때 정민님 단계(계정 만들기). 계약을 풀지는 정민님만 정함.
- **설치 경계(안전 재검수 CRIT, 10-14 21:xx)**: 이 PC 의 `C:\stock` 이하가 드라이브 루트 상속으로 `Authenticated Users:(M)` → 격리 계정이 무의미해짐(실행 파일·stockctl.toml·human.sqlite ON 위조 INSERT). 배포 step p 가 상속을 끊고 주체별 명시 ACE(SYSTEM·Administrators 전체, runtime/정민님 주체는 쓰는 곳만 수정, 실거래 SID 는 bin·deploy 읽기실행·공유 상태 읽기·자기 `live-execd`·토큰 캐시만 수정)를 건 뒤 다시 읽어 검증. 실거래 execd 는 venue 를 열기 전에 자기 실행 파일·폴더·stockctl.toml·shadow config·human.sqlite·runtime.sqlite(+폴더)에 허용 목록(SYSTEM·Administrators·TrustedInstaller·고정된 runtime SID) 밖 쓰기 권한이 있으면 코드로 거부. `host_deployment.json` 에 `live_execd_sid` 고정(명령줄·프로세스 SID 와 대조). 예약 작업 SDDL 은 Test-LiveTask 가 검증. 토큰 캐시 = 브로커 뷰가 실제로 뜨는 `--token-cache-dir` 과 같은 폴더 필수(env 경로가 아니라 client 지문 비교), 폴더 ACL 검사. 자격증명 = 승인 id 별 첫 venue 열기 때 client 지문 기록(TOFU) → 같은 승인에서 지문이 바뀌면 거부(OFF→ON 필요) — 선언 digest 는 runtime 이 계산하므로 자격증명에 의존하지 않는다.

### 9-6. 데스크 (84)
- 주문 팝업: 종목분석 화면에서 띄우는 떠 있는 창(접기/펴기, 차트와 같이 봄) — 계좌 선택(각 계좌 venue·ON 상태·매수가능), 매수/매도, 시장가/지정가, 수량, TIF, 차트 위 손절·익절·지정가 선(끌어서 조정), 백엔드 미리보기, 제출 = 명령, 영수증·미체결 주문·취소/정정.
- 자동매매 페이지: 계좌별 ON 패널(ON 전제 조건 목록·각 상태·ON/OFF 버튼), 실거래 계좌의 보유·주문·체결·손익, 사람 lot 과 자동 lot 구분, 판단 표 설명(judge_view, G13).
- 명령 표면(`surface_http/command.rs` OFFERED)에 NEW_ENTRY·ADD·REDUCE·EXIT·LIVE_ENABLE·LIVE_DISABLE 추가 — 보안 규칙(루프백·같은 출처·토큰·속도·멱등·operator SID)은 그대로.

### 9-7. 재생·시험
- 녹화된 날에는 사람 명령이 없다 → §7 줄 없음. 태그 팔 설정엔 실거래 계좌 없음. 새 venue 는 결정 쪽 코드에 닿지 않아야 함(재생 비교로 확인).
- 계약 시험: 토스 어댑터 = 공식 스펙 예시 응답 fixture(주문·정정·취소·409·422·429·UNKNOWN 10분 경계), ON/OFF·사람 주문 = human 명령 원장 시험, 실거래 거부 시험은 '승인 없으면 거부'로.

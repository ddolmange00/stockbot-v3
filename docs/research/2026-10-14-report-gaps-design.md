# 데스크 공백 G4·G6·G7·G9·G11·G12·G15 — 생산자·조회 모델 설계 (8f, 2026-10-14)

> 출처 = 84 종목분석 장면 명세 #gaps(리드 08 배정). 계약 = `report_layout.v1`(53213aa96, `plan/impl/COMPANY-REPORT.md` §1-1). 원칙: 화면은 표현만 — 값·판정은 생산자, KR/US 같은 깊이, 정본 하나(같은 계산 두 번 금지), 없는 생산자는 만든다.
> 실측은 live lake 읽기 전용(2026-10-14, `data/lake/analysis/analysis_deep` CURRENT).

## 한눈에

| id | 원인(실측) | 처치 | 소유 파일 |
|---|---|---|---|
| G4 | PER·PBR 정의가 셋: 1단(`stock-analysis` compute.rs:702–) = 시가총액 ÷ 연간 순이익(**비지배 포함**)·시가총액 ÷ 자본총계 → 32.4·2.5 / 심층(저장 분석 `valuation`) = 가격 231,000(10-13 12:30 KST 장중) ÷ 연간 EPS 6,605 → 34.97·PBR 3.61(KIS) / 리포트 R1 = 종가 ÷ 최근 연간 EPS | **밸류에이션 함수 하나**(`stock_analysis::valuation::basis`) — 기준 가격·EPS·BPS·주당 매출과 그 기간을 이름으로 담아 1단·심층·리포트(`valuation_basis` 표)·데스크가 모두 읽음. KIS PER·PBR 은 참고 행(`kis_reference_*`)만 | stock-analysis valuation · compute.rs · 심층 생산자 · report bundle |
| G6 | 5년 밴드는 리포트 묶음 안에만(요청 때 계산) | G15 조회 모델의 `valuation` 절이 같은 표(`multiples`·`valuation_basis`)를 리포트 없이 낸다 | G15 |
| G7 | KR 실적일 = 과거 패턴 추정(L3)·법정 기한(L4)뿐이고 그것도 보유·관심 종목 캐시(`kr_earnings_calendar.json`); 확정일 층 L1(KIND IR 일정)·L2(DART 기업설명회(IR)개최 본문) 미배선. 배당 기준일·주총·의무보호예수는 KSD `events.v1` 에 있는데 종목 화면이 안 읽음 | ① L2 = DART 'IR 개최' 공시 본문에서 개최 일시 추출(Rust `stock-filings`, 고정 입력 시험) ② L3·L4 를 **요청 때 그 종목 하나**로(내 `dart_list_receipts` 원장의 과거 실적 공시 접수일 — 캐시 범위 제약 제거) ③ `events.v1` 배당·주총·보호예수를 같은 `calendar`·`lockups` 표로. US = Finnhub 실적일 그대로 | stock-filings · report bundle calendar |
| G9 | **52/53주 회계연도**의 연간 YoY 가 비어 있음: NVDA FY 끝 2026-01-25 vs 전년 2025-01-26, AAPL 도 같음 → `compatible_yoy`(sec_edgar_client.py:960)가 정확히 1년 전 날짜를 요구해 `PRIOR_YEAR_DURATION_MISMATCH`. MSFT(6/30 고정)는 값 있음 | 같은 회계 기간 표지(SEC `fy`/`fp`)의 직전 해 ∧ 끝 날짜 ±7일 ∧ 기간 길이 차 ≤ 7일이면 비교 가능. **구현(2026-10-14)**: 영수증 규칙 판본을 `sec-financial-flow.v3.fiscal_calendar_yoy` 로 올리고 맞춤 함수 하나 `prior_year_match`(company_analysis.py, 생산자·계약 검사가 같이 씀) — 정확히 1년이면 `SAME_FLOW_DURATION_PRIOR_YEAR`, 달력 이동이면 `FISCAL_CALENDAR_PRIOR_YEAR`(별도 basis_note 필드 대신 method 가 기준을 말함, 영수증 모양 그대로). 저장된 v2 영수증은 v2 의 정확 규칙으로 계속 검증. 읽는 쪽 4곳이 v2·v3 모두 받음: Python 계약 `RULES`, Rust `staging::FLOW_RECEIPT_RULES`(PeriodReceipt·surface financials.rs), 데스크 financialComparison.ts(84). 리포트 YoY 칸은 52·53주 회계연도와 두 해 길이를 표기. 기존 lake 행은 US 재무 재적재 때 v3 로 바뀜(최종 휠 뒤 데이터 적재와 함께) | stockbot/markets/us/sources/sec_edgar_client.py |
| G11 | 행마다 '요지 미생성' — 공시 요지 작업(`semantic_disclosures`, 로컬 LLM)이 개발 기간 정지(정민님 10-05). 작업은 실행할 때만 산출에 행별 상태(NOT_ATTEMPTED·PENDING…)와 `llm` 블록을 쓰고, 멈춰 있으면 그 사실이 어디에도 없음 | 절 머리 한 줄 = report-data 응답의 `disclosure_digest` `{total, digested, pending, cause}`(84 데스크 파서와 같은 이름). 원인: 마지막 산출 시각이 작업 주기를 넘김 → `DIGEST_PRODUCER_IDLE{last_run_at}`; 산출의 `llm` 이 불가 → `DIGEST_LLM_UNAVAILABLE`; 정지 표지 파일(작업을 끌 때 운영 스크립트가 씀)이 있으면 `DIGEST_PAUSED{since, why}` — 개발 기간 정지를 정확히 말함. 행에는 요지가 있을 때만 줄 | report bundle disclosures · semantic 작업 산출 · ops LLM 끄기 스크립트(표지 한 줄) |
| G12 | 공시 행에 분류 없음 | 배치에 이미 넣음: `risk_disclosures` 열 `category`(공시 커널 범주)·`effect`(차단·청산·동결·경고·촉매·제외 — 합병 3분할 반영)·`digest`. 보유 종목 `corporate_action_unfollowed` 표지는 묶음 금지 키(holding)라 데스크가 자기 보유 뷰와 합침(84 확인) | report bundle risks (완료: 53213aa96 배치) |
| G15 | 희석·위험 요인 원문·이벤트 달력·서프라이즈가 리포트 묶음 안에만 | **조회 모델 `ui.company_report_data.v1`** — 리포트 빌더를 LLM 없이 절 단위로 부름(아래) | stock-host report bundle + surface_http |

## G15·G6 조회 모델 (`ui.company_report_data.v1`)

- 경로: `GET /api/v1/instrument/report-data?market=&symbol=&section=` (`section` ∈ 배치 10절, 여럿은 쉼표). 응답 = 그 절들의 **배치 표 그대로**(`tables` · 표가 인용한 `evidence` · `inputs` 상태) + `as_of` · `layout_revision` · `builder_revision`. 리포트 문서의 `bundle.tables` 와 같은 모양이라 데스크 파서가 하나다(D1 '가': 절마다 '지금 값' = 이것, '리포트 줄' = 리포트 문서).
- 만드는 곳: 리포트 빌더 하나(`report::bundle`) — 절 단위 진입점 `build_sections(root, market, symbol, now, &[section])` 를 추가하고 `build` 는 그 전체 호출. 빌더의 마지막 단계(`layout::shape`·`conform`)는 요청한 절의 표에만 적용. **계산은 두 번 생기지 않는다**(워커 = 전체 절 + LLM, 데스크 = 요청 절, 같은 함수).
- 프로세스: 데스크(`stock-surface serve`)는 키 없는 표면 그대로 — 묶음 만들기에 키가 필요 없다(lake·read model 읽기만). 상주 캐시 없음, `(종목, 절, 묶음 내용 id)` 로 짧은 응답 캐시(같은 요청 반복 방지). 요청 지연·RSS 증분은 마지막 빌드 때 실측(밴드 계산이 가장 무거움 — 수 초 넘으면 `valuation_history` 만 별도 캐시).
- 절별 지금 값: 실적(연·분기·컨센서스·서프라이즈) · 재무 3표·이익의 질 · 사업(개요·부문·관계) · 밸류에이션(기준·배수 밴드·피어; 민감도는 리포트 줄) · 주주(배당·주요 주주·내부자·13F) · 희석(오버행·CB/BW/EB·유증·보호예수) · 수급(수익률·투자자·공매도) · 달력 · 리스크(위험 요인·공시+분류+요지 상태).

## G4 밸류에이션 기준 하나 — 정의

- 기준 가격 = 마지막 **완료** 일봉 종가(날짜를 `price_on` 으로) — 장중 체결가를 섞지 않는다(심층 분석의 231,000 은 10-13 장중 값이었다). 데스크 머리의 실시간 가격과 다를 수 있음을 `price_on` 이 밝힌다.
- EPS = **지배주주** 순이익 기준. 기간 = 최근 4개 분기(3개월 기준)가 모두 있으면 TTM(`eps_period = "TTM 2026Q2"`), 없으면 최근 회계연도(`"FY2025"`). BPS = 최근 재무상태표 지배주주 자본 ÷ 그 날의 상장주식수(`bps_on`). 주당 매출 = 같은 기간 매출 ÷ 주식수.
- PER = 가격 ÷ EPS(EPS ≤ 0 이면 빈칸 `FEATURE_UNDEFINED{per, eps<=0}`), PBR·PSR 같은 방식. 리포트 `multiples` 의 현재값·밴드·피어가 모두 이 정의(밴드는 매 거래일 원주가 ÷ 그날까지 공시된 같은 기간 값).
- **구현(2026-10-14, 081150986·dcd565a2e·c6985d612·8dddc4fd9)**: `stock_analysis::valuation::basis` 하나. 1단 compute.rs 가 읽고(가드 전부 보존 — KIS 마스터·SEC compact/book 근사는 재무 없을 때만, 주식수 시계는 BPS 만 막음), 리포트 valuation_basis·현재 배수·PBR 밴드(그날까지 공시된 최근 재무상태표 자본), 심층 분석은 `stockcore.valuation_basis` 로(Python 계산 없음). 가격 = 생산자가 이미 pin 한 완료 일봉 시계열의 마지막 종가(`MarketSnapshot.completed_close` — 별도 bars 바인딩 불필요), 없으면 밸류에이션 없음 + `valuation_completed_close`. `merge_deep` 은 valuation 을 늘 1단 것으로(KIS 참고 PBR·레버리지는 심층에서 따라옴, 괴리는 보이는 PBR 대비 — `reference_deviation`). **실측 차이**: TTM 불가(Q4 행 KR 0·US 0, 지배 순이익 열 없음 — RPT-N1). US 자본은 SEC StockholdersEquity(지배), KR 은 ifrs-full_Equity(비지배 포함) — 시장마다 라벨로 밝힘. BPS 는 최근 재무상태표(분기 포함).
- **생산자 하나(2026-10-14, 리드 6e ②③)**: 밸류에이션 수치는 1단만 낸다. 심층 생산자의 `compute_valuation`·US `_valuation_builder`(Finnhub PBR 폴백 포함)·`stockcore.valuation_basis` 바인딩을 지웠고 심층 문서의 `valuation` = null. `merge_deep` 은 1단 valuation 만(1단이 안 내면 null), 1단에 없는 종목은 `deep_alone`(null + `valuation_stage1_missing`). 레버리지(순차입금·이자보상배율)도 1단 document 가 최신 연간 기간에서 낸다(SEC 기간은 자기 값만). 점수(analysis_scores)는 겹친 문서로 채점. 영수증 있는 valuation 의 검사는 Rust `read::document`(`valuation_inputs::decode`·`bps_denominator`) 한 곳.
- 1단(compute.rs)의 '시가총액 ÷ 순이익(비지배 포함)'은 같은 함수로 바뀐다 — 값이 달라지는 종목은 비지배지분이 큰 지주·자회사 많은 종목. 1단 점수·판정이 이 값을 읽으므로 **의도된 변경**(재생 비교 목록에 넣음).

## G7 KR 달력 — 구현

- **KSD 일정(4a2568319)**: `events.v1` `kis_ksd` 11 종류 → `calendar`(배당 기준일·주총·권리·상장 …, 원장 배당과 같은 날은 한 번) · `lockups` · `overhang` 의 다음 해제일.
- **다음 정기보고서 제출일(L3/L4, 요청 때 그 종목 하나)** = Rust `stock_analysis::fiscal_calendar`. 기간 끝은 시장 라벨대로 — DART 사업연도 = 기간이 끝나는 달력 연도(9월 결산 `2025 Q2` = 2025-03-31, 3월 결산 `2025 1Q` = 2025-06-30), SEC = 회계연도(AAPL `2026 Q1` = 2025-12). 기간별 첫 접수일(`fundamental_periods.available_date`, 1단 스냅샷의 모든 개정 중 가장 이른 날). 대상 = 마지막 접수 기간의 다음 기간(밀린 보고서는 행 대신 '기한 지남' 메모). 연간·분기 버킷 중앙값(최근 2년; 결산일 +120일 넘는 접수는 백필 날짜라 표본 제외 — 035720 의 2020–2022 연간이 모두 2024-03-20). 표본 2 미만·추정일 지남 → 법정 기한(`stock_data::event_windows` 상수). 등급 D(우리 추정), basis = '추정 (정기보고서 접수일 패턴, n표본)' / '추정 (법정 기한, 자본시장법 §159·§160)'. 실측: KR 결산 3월 22·6월 17·9월 15 종목 — 파이썬 `estimate_next_earnings` 의 달력 분기 규칙은 이들의 버킷·기한을 틀린다(옛 데스크 캐시 판으로 남김).
- 밸류에이션 재무상태표 날짜도 같은 `period_end` — 옛 host 사본은 비12월 KR 분기를 1년 이르게 셌다(삭제).
- **L2 IR 공시(afafb9cb7 · d0b488698)** = Rust `stock-filings ir-notices`. `dart_list_poll` 의 기업설명회(IR)개최 공시(정정 포함)를 읽고, OpenDART `document.xml`(zip — `zip =6.0.0`, 리드 승인)에서 거래소 서식 한 가지를 읽습니다(공개 원문 4건 fixture).
  - 읽는 행: `1. 일시 및 장소`(일시·시각, `--:--` = 시각 없음), `3. 개최목적`(실적 → 실적 IR), `7. 결정일자`, 정정 공시의 `정정관련 공시서류제출일`.
  - 파서는 표 스캐너입니다. DART XML 이 well-formed 가 아니어서 quick-xml 은 쓰지 않습니다.
  - 출력: `events.v1 market=KR/source=dart_ir IR_SCHEDULED`. EXACT = 원문 수신, payload 에 IR 일시·목적·stock_code 를 담습니다. 못 읽은 원문은 DEGRADED + 이유이고, 상태 응답·전송 실패는 쓰지 않고 다음 실행이 다시 묻습니다.
  - 키: `--env-file` 의 `DART_API_KEY` 하나만.
- **L1 잠정실적**: 원문이 필요 없습니다. 리포트가 `dart_list_poll` 의 영업(잠정)실적(공정공시) 접수일을 '직전 실적 발표'로 읽습니다.
- **리포트 calendar(5c76325b4)**: 실적 IR 은 '실적 발표 (IR)' 확정(A)이고, 그 밖의 IR 은 '기업설명회 (IR)'입니다. 정정은 원 공시를 대체합니다. 직전 잠정실적은 메모로 둡니다. 종목은 payload `stock_code` 로 맞춥니다.
- **남은 것**: 리드 설치 때 예약입니다(제안: 매일 08:00·19:00 KST, `--days 7 --max-calls 200`). 첫 실가동의 unread 원인 분포를 확인해야 합니다. 디코드는 UTF-8 → EUC-KR 순서이고, 대체 문자는 DISCLOSURE_DOCUMENT_DECODED_LOSSY 로 기록합니다(encoding_rs =0.8.35, 리드 승인). fixture 는 리드가 받은 OpenDART 실응답 zip 4건(zip 안은 거래소 서식 HTML, UTF-8)입니다. 정정 XML 에는 원 rcept_no 가 없어서, 정정 짝은 '정정관련 공시서류제출일'로 맞춥니다(알려진 한계: 같은 날 IR 공시가 둘인 종목).

## RPT-FYE 결산월 — 구현 (7d1d32dce · 935129bef)

- 1단 identity.fiscal_month 가 KR·US 모두 null 이라(read.rs) 심층 분석 없는 KR·US 전부에서 결산월·재무상태표 날짜(G4)·정기보고서 제출일 추정(G7-2)이 빈칸이던 것을 메움.
- KR = KIS 마스터 결산월(settle_month, 2,718/2,718) → 밸류 마스터 캐시(옛 12필드 행도 읽음, 결산월만 None) → kis_value_master 참조 행 `fiscal_month`(명시될 때만 revision 다이제스트에 포함) → `instrument_reference.v3`(Int32, 없는 세대는 관용 읽기).
- US = `fiscal_calendar::fiscal_month_of` — 참조가 말하면 그것, 아니면 연간 기간 SEC 영수증 종료월의 최빈값(SEC 정규화기 `_fye_month` 규칙, 동률은 최근 연도). 실측 US 5,153/5,379 종목에 연간 영수증 종료일 있음.
- 1단 → `analysis_universe.v4`(Int32) → read.rs identity. `merge_deep` 은 심층 identity 의 빈 결산월을 1단에서 늘 채움(US 생산자는 안 씀), 둘 다 있으면 심층(DART) 그대로.
- `read::fiscal_months_for`(84 데스크 kr_earnings) = 1단과 같은 입장 규칙(시장 날짜까지의 참조 행, select_periods_for).
- 설치 순서: KIS 마스터 갱신(두 시장 모두 성공해야 채택) → 유니버스 작업 → 1단 재계산. 1단 출력은 열 하나·버전 문자열만 달라짐(기존 값 불변).

## RPT-N1 재무 전 계정 `statements.v1` — 설계 (10-14)

**실측 (live lake 읽기 전용)**

KR 원천:
- analysis lake `provider_cache.v1`, `source=dart/kind=financial`. fnlttSinglAcntAll 응답이 그대로 들어 있고, 키는 `financial_<corp>_<year>_<reprt>_<CFS|OFS>` 입니다.
- 범위:
  - 연간(11011): 2,624 사, 2019–2025.
  - 분기(11013 1Q · 11012 반기 · 11014 3Q): 823 사, 2024–2026 뿐입니다.
- 행에는 기간 날짜가 없습니다. 있는 것은 `bsns_year`, `reprt_code`, 그리고 기수 라벨(`thstrm_nm` = `제 50 기 3분기말`, 연간은 `제 50 기`)입니다.

KR 기간 basis:
- 손익: `thstrm_amount` = 3개월, `thstrm_add_amount` = 누적.
- 현금흐름: `thstrm_amount` = 누적(1Q = 3개월).
- 재무상태: 기말.
- 연간 보고서에는 직전·전전 기(`frmtrm_*`·`bfefrmtrm_*`)도 함께 실립니다. 재작성된 비교 수치입니다.

US:
- companyfacts 원본을 보관하지 않습니다. 정규화한 뒤 버립니다.
- FSDS lake 는 132 종목, 핵심 태그만 있고 9개월 누적 사실을 버려 Q4 현금흐름을 만들 수 없습니다.
- US GAAP `NetIncomeLoss`·`StockholdersEquity` 는 지배주주 값입니다.

그래서 지금은:
- `fundamental_periods` 에 Q4 행이 KR 0 · US 0 입니다(US 는 sec_edgar_client.py:1309 가 Q4 를 명시적으로 뺍니다).
- 지배주주 순이익·자본 열이 없습니다.
- 리포트 statements 절의 27 줄이 `STATEMENT_LINE_NOT_PRODUCED` 입니다.
- G4 TTM 이 불가능합니다.

조사 중 결함 하나를 고쳤습니다(8896f8e36). KR 설비투자 계정 id 를 투자활동 꼬리 없이 읽어서 KR FCF 74,591 행이 전부 비어 있었습니다.

**데이터셋** — analysis lake `statements.v1`
- 파티션: `market=<M>/fiscal_year=<YYYY>`.
- 긴 형식입니다. 한 행 = 한 기간 × 한 계정 × 한 개정.
- 키와 기간:
  - `instrument_id`, `market`, `fiscal_year`, `fiscal_quarter`(1–4, 연간 null).
  - `period_start`·`period_end`(Date32). 기간 값이 아닌 잔액 행은 start 가 null 입니다.
  - `fiscal_year` 는 `fundamental_periods`(PeriodRow) 와 같은 라벨입니다. DART `bsns_year` 그대로이고, SEC 는 `fy` 입니다.
  - KR `period_end` = `stock_analysis::fiscal_calendar::period_end(market, fiscal_year, quarter, fiscal_month)`. 결산월은 RPT-FYE 입니다. 리포트·밸류에이션이 PeriodRow 와 맞추는 키가 이것입니다. 새로 계산하지 않고 같은 함수를 씁니다.
  - US 는 사실의 start·end 그대로입니다.
- `basis`:
  - `FILED_ANNUAL` · `FILED_3M` · `FILED_YTD` · `BALANCE`
  - `DERIVED_3M`: 손익 Q4, 현금흐름 Q2·Q3·Q4.
- `scope`: `CFS` · `OFS` · `US_GAAP`.
- 값: `line`(닫힌 코드 집합, 아래), `value`(Float64, 원·달러 원 단위), `currency`.
- 출처:
  - `source_account`: 쓴 계정 id. 코드 없는 행은 `name:<계정명>`, US 는 태그입니다.
  - `source_revision`: rcept_no · accession.
  - `derivation`: `DERIVED_3M` 일 때 `annual:<rcept>−ytd9m:<rcept>` 처럼 두 개정을 모두 적습니다.
  - `restated`: 뒤 보고서의 비교 수치이면 true.
  - `available_at_ns`: 그 보고서의 접수 시각.
  - `computed_at_ns`.
- 개정:
  - 원 공시 값(thstrm, `restated=false`)과 다음 해 보고서의 재작성 비교 수치(`frmtrm`·`bfefrmtrm`, `restated=true`, 그 보고서의 접수 시각)를 둘 다 둡니다.
  - 읽는 쪽은 자기 시각까지 공시된 것 가운데 최신 개정을 씁니다.
  - 리포트(지금 시각)는 재작성 값을 쓰고 칸에 '재작성' 표지를 붙입니다. 밸류에이션 밴드·재생은 그날 시각 기준이라 원 공시 값입니다.
- 규모: KR 약 2.6k 사 × 7년 × 5기간 × 30 계정 × 개정 ≈ 300만 행입니다. 사전 인코딩 열이라 작습니다.

**파생 규칙**
- 3개월(`DERIVED_3M`) = 누적(n) − 누적(n−1). 손익 Q4 = 연간 − 9개월 누적(`thstrm_add`). 현금흐름 Q2 = 반기 − 1Q, Q3 = 9M − 반기, Q4 = 연간 − 9M.
- 짝을 맞추는 조건(모두 만족해야 합니다):
  - 같은 회사, 같은 `scope`(CFS − OFS 는 Q4 가 아닙니다).
  - 같은 계정 id.
  - 같은 회계연도. KR 은 기수 라벨의 `제 N 기` 가 같아야 합니다. 비12월 결산은 연간과 3Q 의 `bsns_year` 가 다를 수 있어서(3월 결산 3Q = 12월) 연도로는 맞추지 않습니다. US 는 누적 사실의 start 가 연간 사실의 start 와 같아야 합니다(52/53주도 정확합니다).
  - 그리고 앞 기간 끝 + 3개월 = 이 기간 끝(±7일)이어야 합니다.
- 하나라도 없으면 행을 쓰지 않습니다. 읽는 쪽 사유가 어느 보고서가 빠졌는지 말합니다.
- 부호: 유출 계정(설비투자·배당·자사주·상환)은 절대값입니다. 법인세·활동별 현금흐름은 공시 부호 그대로입니다(법인세 환급 100건 실측).

**계정(line) 집합** — 리포트 빈 줄 27개와 valuation TTM·지배 기준.
- 흐름:
  - `revenue` · `cost_of_sales` · `sga` · `operating_profit`
  - `interest_expense`: `InterestExpense`·이름 '이자비용'만 씁니다.
  - `finance_costs`: 금융원가는 외환손실 등을 포함하므로 이자비용과 따로 둡니다. 리포트는 이자비용이 없으면 금융원가를 그 라벨로 냅니다.
  - `pretax_income` · `income_tax`
  - `net_income` · `net_income_controlling`: KR `ProfitLossAttributableToOwnersOfParent`, US `NetIncomeLoss`.
  - `eps_basic`
  - `depreciation` · `amortisation`: KR 은 현금흐름 조정 항목이고 약 20 % 회사만 공시합니다.
  - `operating_cash_flow` · `investing_cash_flow` · `financing_cash_flow`
  - `capex_ppe` · `capex_intangible` · `dividends_paid` · `buybacks`
  - `borrowing_proceeds` · `borrowing_repayments`(조달·상환 17+ id). 순증감은 읽는 쪽이 계산합니다.
- 잔액:
  - `cash` · `receivables` · `inventory` · `current_assets` · `ppe`
  - `intangibles`: 영업권 포함 여부를 `source_account` 로 남깁니다.
  - `total_assets` · `payables` · `current_liabilities`
  - `equity_total` · `equity_controlling`: KR `EquityAttributableToOwnersOfParent`, US `StockholdersEquity`.
- 매핑 표는 하나(Rust 상수)입니다. 계정마다 순서 있는 id 목록을 두고, 코드 없는 행은 이름 완전일치로 찾되 재무제표 구분(`sj_div`)을 한정합니다. Python `account_value` 규칙과 같습니다.
- 업종으로 '해당 없음'을 추정하지 않습니다(지주회사는 매출이 있기도 합니다). 없는 계정은 행을 쓰지 않고, 리포트가 `STATEMENT_LINE_NOT_FILED{line, 찾은 id 목록}` 을 씁니다. 0 으로 채우지 않습니다.

**생산자** (Rust, 최종 빌드 전에 코드 전부 — US 포함)
1. `stock-analysis statements --market KR|US`. 네트워크 없이 lake 만 읽습니다.
   - KR: provider_cache 의 financial 버킷 1024 개를 한 번씩 읽습니다. CFS 를 쓰고, 없으면 OFS(scope 표기). 매핑 → 공시 행 → 파생 → 재작성 개정 순으로 만들고, 시장·연도 파티션마다 원자 커밋합니다.
   - US: 아래 ③의 `sec_facts.v1` 을 읽습니다.
2. `stock-filings dart-statements --env-file --max-calls N`
   - 분기 보고서가 없는 (회사, 연도, 보고서)를 받아 provider_cache 에 같은 키로 `put` 합니다.
   - 순서: 최근 8분기(TTM·YoY) → 2019 까지.
   - 규모: 최근 8분기 ≈ 1,800 사 × 3 ≈ 5–14k 호출, 2019 까지 ≈ 38k 호출. 일 한도(20k) 안에서 커서로 며칠에 걸쳐 받습니다.
   - 응답 013(자료 없음)도 기록해서 다시 묻지 않습니다.
3. `stock-filings sec-facts --max-calls N`. 키 없이 SEC User-Agent 만 씁니다.
   - companyfacts 에서 대상 태그의 사실만 열 지향 `sec_facts.v1` 에 둡니다. 열: cik · instrument_id · tag · unit · start · end · value · fy · fp · form · filed · accn. 파티션은 cik 버킷 64 개이고, filer 하나를 다시 받으면 그 파티션만 다시 씁니다.
   - JSON 덩어리로는 두지 않습니다(provider_cache 기본 버킷 16 개로는 파티션 크기 계약도 깨집니다).
   - 새 10-K/10-Q 접수가 있는 filer 만 다시 받습니다(SB-54 영수증). 전체 재구축은 ≈5.4k 요청, 초당 10 이하로 약 10 분입니다.

**소비자**
- 리포트 statements 절:
  - 27 줄을 `statements.v1` 연간에서 채웁니다.
  - 파생은 같은 행으로 계산합니다: 회전일수(DSO·DIO·DPO·운전자본), EBITDA = 영업이익 + D&A(D&A 공시 회사만), 순차입금/EBITDA, ROIC = 영업이익 × (1 − 실효세율) ÷ (자본 + 이자부 차입금 − 현금), 설비투자/감가상각, 차입 순증감.
  - 칸 사유를 나눕니다:
    - `STATEMENT_LINE_NOT_FILED{line, ids}`
    - `STATEMENTS_QUARTER_NOT_FETCHED{periods}`: ② 실행 전 KR 분기
    - `STATEMENTS_NOT_FETCHED{market=US}`: ③ 실행 전
    - `STATEMENT_DERIVATION_UNPAIRED{line, missing=<보고서>}`
  - 새 코드는 84 레지스트리에 등록합니다.
- `stock_analysis::valuation::basis` 하나(G4):
  - EPS = 최근 4분기 3개월 지배 순이익 합 ÷ 그날 주식수(TTM).
  - 4분기가 다 없으면 최근 연간 지배 순이익이고, 기간 라벨로 밝힙니다.
  - BPS = 최근 재무상태표 `equity_controlling` ÷ 주식수.
  - EV/EBITDA 는 D&A 공시 회사만입니다.
  - 1단(compute.rs)·심층·리포트·데스크가 같은 함수를 부르므로, 1단 작업도 `statements.v1` 을 한 번 읽습니다. 1단 PER·PBR 이 지배 기준으로 바뀌는 것은 G4 에 적은 의도된 변경입니다(재생 비교 목록).
- 1단 `fundamental_periods` 는 그대로 둡니다. 스크리닝 스냅샷이고, FCF 고침만 들어갑니다.

**fixture** — 실응답 표본, provider_cache 에서 추출합니다.
- 12월 결산 CFS 제조업(1Q·반기·3Q·연간 다 있음 → Q2·Q3·Q4 파생)
- OFS 만 있는 회사
- 은행
- 비12월 결산(기수 짝)
- US 는 52/53주 filer(NVDA)와 6월 결산(MSFT)

**순서**
① KR 생산자·매핑 → ② 리포트·valuation 연결 → ③ DART 분기 받기 코드 → ④ SEC facts 받기 코드 + US 생산자.

**④ 구현(10-14, 미빌드)과 설계에서 바꾼 점**
- `sec_facts.v1`: 파티션은 cik 버킷이 아니라 `statements::bucket_of(instrument)` 64개입니다. US 생산자가 sec_facts 버킷 NN → statements 버킷 NN 으로 한 번에 1/64 만 읽게 하려는 것입니다. 클래스 둘인 filer(GOOG·GOOGL)는 두 종목 행에 사실이 중복됩니다(수십 filer).
- 다시 받을 filer: SB-54 영수증·`events.v1` 이 아니라 SEC 일별 form index(`daily-index/.../form.YYYYMMDD.idx`, 최근 10일, 하루 1요청)입니다. 실측(10-14) 결과 lake 에 영수증 데이터셋이 없고 2026 10-Q 이벤트는 3건뿐이었습니다(핫 수요 종목만). 순서: 새 정기보고서(10-K·10-Q·20-F·40-F와 정정, 마지막 읽기 날 이후 접수) → 한 번도 안 읽음 → 120일 지남 → 사실 없음(404) 30일 뒤 재시도. 읽을 때마다 provider_cache `source=sec` `asked_companyfacts_<cik>` 에 날짜·답을 남깁니다.
- 속도: Python SEC 클라이언트와 같은 잠금 파일·마지막 요청 기록(`%TEMP%/stockbot-sec-edgar-user/request-rate.{lock,json}`)을 써서 두 프로세스 합계가 초당 10 요청을 넘지 않습니다. 403·429 를 받으면 멈춥니다. User-Agent 는 env 파일의 `SEC_USER_AGENT` 에서 이름으로 읽고 출력하지 않습니다.
- 기간 라벨: filing 의 `fy`/`fp` 를 쓰지 않습니다. 기간 끝과 회계연말 월(연간 순이익·매출·영업현금흐름 기간의 최빈 종료월)로 Python `_fye_month`/`_fiscal_year`/`_fiscal_quarter` 와 똑같이 붙입니다. `fundamental_periods` 와 (fiscal_year, quarter) 로 맞추기 위해서입니다. 알려진 한계는 둘 다 같습니다: 52/53주 연도가 연말월 다음 달 첫 며칠에 끝나면 다음 해로 붙습니다.
- 계정: 태그 우선순위 병합(기간마다 앞 태그)을 씁니다. US 에 매핑하지 않은 줄은 `finance_costs`·`borrowing_net`·자기주식 수이고, 리포트는 이 줄을 미공시로 냅니다. IFRS 만 있는 filer 는 행을 만들지 않고 `ifrs_only` 로 셉니다.
- fixture: 실응답을 받지 않았고(네트워크 금지) 합성 사실로 시험합니다(12월 · 52/53주 1월 · 6월 결산 · 재작성 · YTD 차분 · 태그 우선). NVDA·MSFT 실응답 fixture 는 설치 때 한 번 받아야 생깁니다.
- 설치 때 실행: `stock-filings sec-facts --data-root <data> --env-file <SEC_USER_AGENT 가 든 env> --dry-run` → 실행(전체 처음 ≈5.4k 요청 · 초당 10 이하로 ≈10–15분) → `stock-analysis statements --market US --mode commit` → 1단.

전부 최종 빌드 전입니다. 설치 때 실행할 것은 받기 두 개(키·네트워크)와 생산자 실행뿐입니다.

**손대는 crate**:
- stock-lake: `analysis_schema` 에 `statements.v1`·`sec_facts.v1`.
- stock-analysis: 생산자·매핑·bin 하위 명령·valuation.
- stock-filings: 받기 두 개.
- stock-host: `Sources`·`Needs`·statements 절·valuation 절.

## RPT-N3–N8 리포트 생산자 — 설계 (10-14)

**실측 (읽기 전용, 10-14)**
- 리포트는 이미 칸을 잡아 두고 원인만 냅니다: `CONSENSUS_ESTIMATES/HISTORY_NOT_PRODUCED`·`SURPRISE_NOT_PRODUCED`(earnings.rs), `DILUTION_LEDGER_NOT_PRODUCED`(dilution.rs), `RISK_FACTORS_NOT_PRODUCED`(risks.rs), `FOREIGN_LIMIT/OWNERSHIP_NOT_PRODUCED`(market.rs·cover.rs), `SEGMENTS/RELATIONS_NOT_PRODUCED`(business.rs).
- 원 응답 보관:
  - KIS 의견(FHKST663300C0·663400C0)·추정실적(HHKST668300C0)은 원 응답이 어디에도 없습니다. 추정실적은 `features.v1 set=kr_est` 숫자 칸만 남고, 2026-10 부터라 약 2주치입니다. `dataN` 열이 어느 회계연도·계정인지는 아직 확인되지 않았습니다.
  - DART 지배구조 응답(`cvbdIsDecsn`·`bdwtIsDecsn`·`piicDecsn`·`elestock`·`majorstock`)은 provider_cache `kind=governance` 에 원문 그대로 있습니다. 다만 분석했던 종목만 있습니다(005930 elestock 3,371행 전체).
  - `filing_documents.v1`(KR 만) 1/8 표본 1,063건 중 전환가액 17·전환청구 4·최대주주 135·잠정 33·사업보고서 10건입니다. 공개 공시 원문이 파서 fixture 로 쓸 만큼 있습니다.
- 받는 곳이 없는 것:
  - 최대주주 현황(`hyslrSttus`)을 받는 코드는 없습니다.
  - 전환가액조정·전환청구권행사(거래소공시 I)는 API 가 없습니다. 제목만 `events.v1 source=dart_list_poll` 에 있습니다(전 종목은 10-14 부터).
  - US 10-K Item 1A 추출기가 없습니다(Item 1 의 끝 표지로만 씀).
  - inquire-price 의 외국인 소진율 필드(`hts_frgn_ehrt`·`frgn_hldn_qty`)는 어느 코드도 읽지 않습니다. fixture 는 잘려 있어 실응답 1회로 확인해야 합니다.
- 이미 있는 원천:
  - US Alpha Vantage `EARNINGS_ESTIMATES` 스냅숏이 `events.v1 source=alpha_vantage EARNINGS_ESTIMATE_SNAPSHOT` 에 원문 그대로 쌓입니다(7일 순환, 하루 약 20 호출). 응답 안에 `eps_estimate_average_*_days_ago` 가 있어(fixture 에서 30일 전 확인, 7·60·90일 전은 AV 문서 기준) 수정 추이를 그 자체로 압니다.
  - KSD 보호예수는 `events.v1 source=kis_ksd` 로 이미 리포트가 읽습니다.
  - relations.v1 은 5개 원천으로 live 입니다. kr-relations 브랜치(C:\t\krrel)는 Python 56c888ef(DART 매출처/매입처 표 → CUSTOMER/SUPPLIER)와 Rust bbb04af6(segments.v1 초안, 미컴파일)이 HEAD 에 병합되지 않았습니다.

**공통 규칙** (N1 과 같음)
- 생산자는 Rust 입니다(`stock-filings` 받기, `stock-analysis` 정규화·bin).
- 받은 원 응답은 provider_cache 에 키로 남기고, 정규화 행은 analysis lake 열 지향 데이터셋에 둡니다.
- 시각: `available_at`(그 공시·응답이 알려진 때)과 as-of 를 지킵니다. 이력은 받은 날마다 쌓이는 관찰입니다.
- 없는 값은 행을 쓰지 않습니다(0 금지). 리포트의 원인 코드가 무엇이 빠졌는지 말합니다.
- 받기마다 호출 상한·속도·다시 묻기(`asked_*`)를 둡니다. 비밀은 env 파일에서 이름으로만 읽습니다.
- fixture 는 provider_cache·filing_documents·events 의 실응답 표본(공개 자료)입니다. 원 응답이 없는 KIS 두 TR 은 설치 때 1회 받아서 넣습니다(예약 작업, 값 미출력).

**N3 `consensus.v1`** — 한 행 = 종목 × 관찰일 × 항목.
- 항목: `ESTIMATE`(회계기간 · 계정 · 평균/최고/최저/증권사 수), `TARGET`(증권사 · 목표가 · 의견 · 직전 의견), `RECOMMENDATION`(US 월별 매수/중립/매도 수), `SURPRISE`(분기 · 실적 · 발표 직전 컨센서스 · 차이율).
- KR:
  - (구현 — 리드 승인 ①②③) `stock-filings kis-consensus` 가 FHKST663300C0 종목투자의견을 종목마다 하루 1회, 1년 창으로 받습니다. 예약은 장 마감 뒤입니다. 키는 데이터용(`KIS_QUOTE_2_*` 가 있으면 그쪽, 없으면 `KIS_QUOTE_*`), 토큰은 수집기 공유 캐시, 페이싱은 `KisRest` 규칙입니다. 회원사별 TR(663400C0)은 뺐습니다(③).
  - 원문은 provider_cache `source=kis kind=opinions` 의 `opinions_<code>` 한 건입니다. 그 종목에서 본 의견 행의 합집합이고, 행마다 `first_seen_at_ns`(이 시스템이 처음 본 시각 = available_at)를 붙입니다. 읽을 때마다 새 행만 더하므로 크기가 의견 수를 따릅니다(날마다 1년치 원문을 복사하면 하루 수십 MB 씩 늘어 버렸습니다).
  - `stock-analysis consensus --market KR` 이 TARGET 행(증권사 · 목표가 · 의견, 관찰일 = 의견의 `stck_bsop_date`)을 씁니다.
  - 리포트의 목표가 평균·최고·최저 · 증권사 수 · 매수/중립/매도 수는 현재·1주·1개월·3개월 전 칸을 그날까지 180일 안 증권사별 최근 의견으로 채웁니다. 저장 분석의 `CONSENSUS_TARGET_RECENCY_WINDOW_DAYS` 규칙 그대로이며, 최근 의견에 목표가가 없는 증권사는 목표가 통계에서 빠집니다.
  - 추정실적(HHKST668300C0)은 새로 받지 않고 open-data 의 features `kr_est` 를 다시 씁니다(①). 열 의미는 설치 때 받을 필요 없이 lake 의 2026-10-03~13 스냅샷으로 확정했습니다.
    - `data<k>` = `o4` 의 `dt` 행 k 의 회계연도. DART 연간 실적(`fundamental_periods`, 196종목의 실적 연도 열)과 대조한 결과: 매출 `o2_r00`(억원, 527개 중 95 % 가 1 % 안), 영업이익 `o2_r02`(억원, 92 %), EPS `o3_r01`(0.1원 단위, 90 %), 부채비율 `o3_r06`(0.1 % 단위, 98 %). 순이익(43 %)·ROE·이자보상은 기준이 맞지 않아 읽지 않습니다.
    - 추정 연도의 `dt` 는 수가 아닌 표기라 버려지고 있었습니다(실적 연도 `2025.12` 만 남음). `kis_symbol_observe` 가 이제 `o4_r<k>_dt`(연.월)·`o4_r<k>_dt_e`(추정 표지 E = 1)를 남깁니다(646111552). 표지가 있는 스냅샷부터만 ESTIMATE 행을 씁니다. 옛 스냅샷은 추정일이 9일 동안 한 번도 바뀌지 않아 잃는 이력이 없습니다.
    - 컨센서스 평균이 아니라 한 곳의 추정입니다. 약 200종목이고, 추정일(`o1_estdate`)이 종목마다 자기 실적 발표 뒤(2025-04 ~ 2026-08)에 흩어져 있습니다. 그래서 stat 은 `VALUE`, 관찰일은 추정일, available 은 수신입니다. 리포트는 그날까지 180일 안에 작성된 최신 추정을 "단일 추정 · 작성일"로 보입니다.
  - KR 서프라이즈 = 잠정실적(공정공시) 접수 시각 직전 관찰일의 컨센서스 대비입니다. 잠정 수치는 dart_document_metrics 의 잠정실적 파서 결과(filing_documents)를 읽습니다.
- US:
  - ESTIMATE·수정 추이는 `events.v1` alpha_vantage 원문을 읽기만 합니다(새 호출 없음).
  - SURPRISE 는 Finnhub `/stock/earnings`(actual·estimate·surprise, 무료)를 종목 순환으로 받고 원문을 provider_cache `source=finnhub` 에 둡니다.
  - RECOMMENDATION 은 Finnhub `/stock/recommendation`(월별 이력 그 자체)입니다.
- 리포트:
  - earnings `revenue_fy1`·`operating_profit_fy1`·`eps_fy1·fy2` 는 최신 ESTIMATE 에서, 1주·1개월·3개월 전 칸은 그 시각 관찰에서 채웁니다.
  - US 는 AV 의 `*_days_ago` 를 씁니다.
  - surprise 표는 SURPRISE 행에서 채웁니다.

**N7 외국인 소진율·보유** (가장 작음)
- 실응답 1건으로 필드를 확인한 뒤 정합니다. 이미 inquire-price 를 매일 부르는 `kis_symbol_observe`(features `set=kr_status`, 20:10 KST)가 그 응답에서 `hts_frgn_ehrt`·`frgn_hldn_qty` 두 칸을 더 남깁니다. 호출이 늘지 않습니다.
- Rust 로 새로 받으면 같은 TR 을 하루 2.6k 번 더 부르게 됩니다. → **결정 필요 ①**: 기존 Python 일과에 두 칸을 더할지(권장), Rust 새 받기로 할지.
- 리포트 market·cover 칸은 그 feature 의 최신 값과 날짜로 채웁니다.

**N5 `ownership.v1`** (구현 — 리드 결정 ①②③, 9c9ae9d24 · 75392f8ca · b10f839df · 소각)
- 범위: 러너 관심 종목(보유 + 열린 후보)과 분석·리포트 요청 종목입니다. KR·US 가 같은 규칙입니다.
  - 규칙은 한 곳에서 읽습니다. `stock-surface interest-symbols`(84)가 시장별 종목 파일을 쓰고, 받기는 `--symbols-file` 만 받습니다.
  - `scripts/ops/data_jobs/ownership.py` 가 범위 → 받기 → 생산을 잇습니다. 범위 읽기가 실패하면 낡은 파일로 받지 않습니다. 요청 한 종목은 `--symbol` 로 받습니다.
- 이력 바닥은 상수 하나입니다: `stock_analysis::ownership::HISTORY_DAYS = 730`. Form 4 와 최대주주 현황이 함께 씁니다. 범위에 새로 든 종목도 그 바닥까지 한 번에 받습니다.
- KR (`stock-filings dart-ownership`):
  - `elestock`·`majorstock` 은 회사 전체 이력을 한 번에 받아 통째로 바꿉니다(하루 한 번).
  - `hyslrSttus`(최대주주·특수관계인)는 범위 종목의 정기보고서마다 받습니다(②a: 전 종목 순회는 첫 회 약 8만 호출이라 뺐습니다). 결산기준일이 보고서 기간 끝과 다르면 그 보고서가 아닌 것으로 봅니다.
  - 필드 이름은 OpenDART 개발가이드 DS004·DS002 에서 확인했습니다(2026-10-14).
- US (`stock-filings sec-form4`): 제출 목록 → 바닥 안의 4·4/A 중 없는 것만 XML 을 받습니다(제출은 바뀌지 않습니다). 최근 목록이 바닥에 못 미치면 옛 쪽(`filings.files`)도 읽습니다. XML 은 quick-xml 로 읽습니다(워크스페이스 의존성).
- `ownership.v1`: 한 행 = 공시 한 줄(INSIDER · MAJOR_HOLDER · LARGEST). KR 은 접수일 다음 00:00 UTC 부터, US 는 접수 시각부터 씁니다.
- 리포트:
  - KR 주요 주주 = 최근 정기보고서의 최대주주·특수관계인 + 그 보고서에 없는 5% 보유자의 최근 대량보유 보고입니다.
  - 임원·주요주주 거래 = 최근 20줄입니다(KR 소유 보고, US Form 4 거래마다).
  - 원장에 행이 없으면 저장 분석으로 돌아가고, 그것도 비면 원장의 원인(범위·다음 수집)을 먼저 씁니다. US 13D/G 는 이 단위 밖이라 저장 분석에 남습니다.
- 자기주식 소각: 사업보고서의 자기주식 표에서 보통주 총계의 `change_qy_incnr` 를 `statements.v1` `treasury_retired_common`(연간 수량, ISSUER)으로 씁니다.
  - 삼성전자 2025 실응답: 29,700,000 + 118,314,495 − 6,040,880 − 50,144,628 = 91,828,987.
  - 리포트의 소각 칸(금액)은 소각 수량 × 그해 마지막 종가입니다. 같은 표의 배당 총액(DPS × 연말 주식 수)과 같은 규칙이며, 소각 시점 가격이 아님을 칸 설명에 적습니다.
- `ownership_events.v1`(브리핑의 30일 시장 전체 레이더)은 목록 기반 그대로 둡니다(③). `ownership.v1` 은 범위 종목의 전체 이력이고 레이더는 시장 전체라, 범위가 다른 두 산출물이지 중복이 아닙니다.

**N4 `dilution.v1`** — 사채 회차마다 원장 (구현 — acbc282e2 · 23b05c35e · 5e557c6b7 · 리포트).
- 범위·일정은 N5 와 같습니다: `--symbols-file`, KR 지분 job 의 한 단계(dart-ownership → dart-dilution → ownership → dilution). 이 절의 옛 "회사·연도로" 문장은 범위 결정 전 것입니다.
- 발행 결정: DS005 `cvbdIsDecsn`·`bdwtIsDecsn`·`exbdIsDecsn` 을 회사마다 2015 부터 한 번씩(하루 한 번) 받습니다. 캐시는 Python 지배구조 로더와 같은 모양(`governance_<corp>_<endpoint>_20150101_latest`)이고, 생산은 두 모양의 창을 모두 읽어 접수번호로 한 번만 씁니다.
  - 필드 이름은 개발가이드(apiId 2020033–35)와 실응답으로 확인했습니다: 회차 `bd_tm`, 권면 `bd_fta`, 가격 `cv_prc`/`ex_prc`, 주식 수, 리픽싱 하한 `act_mktprcfl_cvprc_lwtrsprc`, 청구 기간, 만기 `bd_mtd`, 납입일 `pymd`. EB 는 교환대상을 함께 적습니다.
- 살아 있는 회차는 만기가 30일 넘게 지나지 않았거나 만기가 적혀 있지 않은 회차입니다.
  - 거래소공시 목록(`list.json` `pblntf_ty=I`, 모든 쪽)을 가장 이른 살아 있는 회차의 결정일부터 읽습니다. 마지막 공시가 몇 해 전일 수 있어 2년 바닥을 쓰지 않습니다.
  - 읽지 않은 공시는 `document.xml` 로 받아 `dilutiondoc_<rcept_no>` 에 둡니다(바뀌지 않음).
- 거래소공시 해석(라벨 기준, `stock_analysis::dart_tables` — IR 공지와 같은 스캐너):
  - 전환가액·신주인수권행사가액·교환가액의 조정(안내공시 포함) = REFIX: 조정 전·후 가액, 미행사 권면총액, 조정 후 가능 주식 수, 적용일.
  - 전환청구권·신주인수권·교환청구권 행사 = EXERCISE: 회차의 잔액 행(발행 때 권면, 신고일 현재 미전환 잔액, 전환가, 전환가능 주식 수)이 상태이고, 청구 행은 더하지 않고 그 공시의 청구 주식 수로만 씁니다.
  - 사채 발행후 만기전사채취득 = ACQUIRE: 취득한 권면, 취득일, 취득 후 권면총액·잔액이 그날부터의 잔액입니다(리드 확인 — 같은 I 목록에 있음).
  - 주요사항보고서(자기전환사채만기전취득결정, B 유형)는 계획이라 읽지 않습니다.
  - 만기전 취득 후 재매각(자율공시)은 형식이 자유라 읽지 않습니다. 다음 조정·청구 공시 전까지 재매각분이 잔액에 없음을 표에 적습니다.
  - 전환주식(전환우선주) 청구는 사채가 아니라 읽지 않습니다.
  - 고정자료는 lake 의 실공시 7건 + cvbdIsDecsn 실응답입니다. 청구 주식 수 합이 공시의 누계(126,244 · 246,385)와 맞습니다.
- 리포트:
  - 회차마다 발행 결정과 최근 공시의 상태를 씁니다: 미전환 잔액·현 전환가·전환 시 주식 수·희석률(상장주식수 대비). 만기전취득처럼 주식 수가 적혀 있지 않으면 잔액 ÷ 전환가이고, 칸 설명에 그렇게 적습니다.
  - 살아 있는 회차가 먼저입니다. 잔액이 발행 권면보다 크면 `DILUTION_BALANCE_INCONSISTENT` 로 비웁니다.
  - 오버행은 살아 있는 회차의 잠재 주식 합·희석률·다음 청구 시작일(이미 청구 기간이면 가장 이른 시작일)입니다.
  - 원장에 없는 종목은 저장 분석의 발행 결정 표로 돌아가고, 빈칸은 원장의 원인(범위·다음 수집)을 씁니다. 유상증자는 저장 분석 그대로입니다.

**N6 `risk_factors.v1`** — 회사가 공시에 스스로 적은 위험 (구현 — 3f9fbc1eb · 1b24b6141 · 리포트; 리드 결정 ①–⑤)
- 행 하나 = 공시가 이름 붙인 위험 하나: `kind`, 접수번호 + 순번, `category`(그 위의 머리), `title`, `excerpt`(900자까지, 문장 끝에서 자름), `document`(목록의 이름), 제출일, `available_at_ns`.
  - `INVESTMENT_RISK`: 1년 안 최신 증권신고서(지분·채무증권)의 「III. 투자위험요소」. 상자(한 행·한 칸 표)마다 한 행입니다. 상자의 첫 SPAN 또는 P 가 `가.`…`하.`·`가)` 또는 `[가. …]` 입니다. 구분은 SECTION-2 제목(사업위험·회사위험·기타위험)입니다. 칸에 바로 적힌 글(인용한 거래소 규정)·두 칸 주석은 상자가 아닙니다. 핵심투자위험 요약은 읽지 않습니다. 정정은 늦은 접수가 이깁니다.
  - `FINANCIAL_RISK_MANAGEMENT`: 1년 안 증권신고서가 없으면 최신 사업보고서의 「위험관리 및 파생거래」 머리 항목입니다. 머리 = 한 줄을 혼자 차지한 P, 또는 굵은 SPAN(USERMARK `B`)이 번호로 시작하는 것. 단계는 번호 모양이 처음 나온 순서입니다. 표는 발췌에 넣지 않습니다. **종류가 따로라서** 리포트가 재무위험 관리를 사업 위험으로 보이지 않습니다. 기타 참고사항 쪽은 버렸습니다(리드 ②).
  - `TENK_RISK_FACTOR`: 최신 10-K(·10-K/A)의 Item 1A. 강조 블록(글자 90 % 이상 굵게·기울임)이 짧고 마침표로 끝나지 않으면 구분, 아니면 위험 제목입니다. 문단 앞 강조 문장(20자 이상, 마침표 끝)도 위험 제목입니다. 문장 끝이 없는 블록(쪽 머리·바닥, 쪽 번호)은 건너뜁니다.
  - 항목이 없는 절(`기재를 생략합니다` 같은 안내, `Not applicable`)은 제목 없는 한 행입니다: 순번 0, 절의 글이 발췌. 투자위험요소에서 상자를 하나도 못 읽으면 쓰지 않고 `RISK_NO_ITEMS` 로 셉니다.
- 글: DART XML 의 줄바꿈은 서식입니다(문서 다섯 건의 줄바꿈 858개 중 글 가운데 있는 것 0) — 버리고, 인라인 태그는 띄우지 않고 잇습니다(`영향</SPAN><SPAN>을` → `영향을`). HTML 줄바꿈은 빈칸입니다.
- 받기 (`--symbols-file` 범위, 지분 job 의 시장마다 한 단계 — 리드 ⑤):
  - KR `stock-filings dart-risk`: list.json(최종 보고서만, 최신부터, 찾을 때까지 쪽마다, 20쪽까지) `C` 365일 → 최신 증권신고서, 없거나 절이 없으면 `A` 456일 → 최신 사업보고서. 캐시에 없을 때만 document.xml 을 받아 절만 잘라 `riskdoc_<rcept_no>` 에 둡니다(리드 ③).
  - US `stock-filings sec-10k`: submissions 의 550일 안 10-K·10-K/A, 최신부터. 캐시에 있으면 끝, 없으면 주 문서를 받아 Item 1A(목차가 아니라 글이 가장 많은 Item 1A ~ Item 1B·1C·2)를 잘라 `tenk_<cik>_<accession>` 에 둡니다. Item 1A 없는 10-K/A(Part III 만)는 다음 제출로, 셋까지. 20-F·40-F 제출사는 10-K 가 없어 받지 않습니다. SEC 속도 잠금 공유.
- 실문서 확인(5개 원문): 증권신고서 상자 33·22개(행 수 = 상자 수, 주석·인용 제외), 위험관리 머리 항목 3 + 안내 1, Apple 10-K 위험 27개(원문의 굵은 기울임 제목 27개).
- 리포트 표 `risk_factors`(구분 · 위험 요인 · 원문 발췌 · 출처 문서, 15행):
  - KR 은 1년 안 증권신고서의 투자위험요소, 없으면 사업보고서 위험관리 항목입니다. 이때는 줄마다 구분이 `재무위험 관리 · …` 이고, 주석이 "재무위험 관리 방법이며 사업 위험 요인 목록이 아님"이라고 말합니다. US 는 최신 10-K Item 1A 입니다.
  - 15개를 넘으면 구분마다 차례로 앞에서부터 고르고, 공시 순서로 보입니다. 주석에 'n개 중 15개'를 씁니다.
  - 빈 표의 원인: `RISK_SECTION_NO_ITEMS`(문서·절을 이름 대고 그 글을 인용), `RISK_FACTORS_STALE`(받기 창 — 증권신고서 365일·사업보고서 456일·10-K 550일 — 밖의 공시만 있음, 마지막 문서·날짜를 씀), `RISK_FACTORS_NOT_AVAILABLE`(그 시점까지 공시된 것 없음), `RISK_FACTORS_NOT_FETCHED`(범위 밖·다음 수집), `RISK_FACTORS_UNREADABLE`.
  - 배치 `report-layout.2026-10-15.1`: 구분 열을 넣고 표 제목을 고쳤습니다.

**N8 `segments.v1`·`relations.v1`** — 회사가 공시한 부문 실적과 거래처 (구현 — a72ed1053 · df24350ab · 79eb6db8e · 2e0a711e9 · 95f86d459 · bdc31e19b · 2716a170c · US 시장 전체·1차 공시 0b189254b · c4fb80c5d · d402b6dba · 51368c00d; 리드 결정 ④, 10-15 시장 전체·KR/US 같은 깊이)
- 계약: `segments.v1`(bbb04af6a 를 stock-py 없이 가져옴, 계약 항목 `arrow.segments`, KNOWN·골든 포함). `relations.v1` 은 있던 계약에 `source=dart_business_table` 로 씁니다.
- KR 받기 `stock-filings dart-business` — **시장 전체**(리드 10-15):
  - list.json 을 corp_code 없이 분기 창(3개월 상한)으로, 사업보고서(A001)·최종본·Y/K/N, 1년 3개월 뒤까지. 끝난 지 7일 지난 분기의 목록은 `bizlist_<YYYYQn>_<cls>` 로 두고 다시 묻지 않습니다.
  - 회사마다 최신 사업보고서를 최신 접수부터, 캐시에 `bizdoc_<rcept_no>` 가 없을 때만 document.xml 을 받습니다. 저장은 잘라 낸 조각만: II. 사업의 내용 2–4절, 모든 파일의 부문 XBRL 표 묶음, 표지. 같은 문서의 위험관리 절은 `riskdoc_<rcept_no>` 로도 둡니다(dart-risk 가 다시 받지 않음). 회사마다 무엇이 있었는지는 작은 `bizcorp_<corp_code>`(`relations_kr::Kept`)로 둡니다 — 리포트가 빈칸 원인을 한 번의 작은 읽기로 압니다.
  - 실행마다 상한: 호출 600·수신 600 MB(기본). 닿지 못한 회사는 다음 실행으로. 실행마다 받은 바이트를 정확히 기록합니다.
  - 캐시 버킷: `bizdoc` 1024 · `riskdoc` 256(쓰기는 버킷 통째 다시 쓰기라 16개면 20건마다 수백 MB). 생산자는 버킷 하나씩 읽습니다(`provider_cache::entries`).
  - 첫 회 추정: 회사 ≈ 2,660(corp_code 있는 KR 종목). 호출 ≈ 2,660 문서 + 목록 ≈ 45 + 고유번호 1 ≈ 2,706 → 하루 600 호출이면 **5회(5일)**. 바이트: 문서 zip 이 평균 1 MB 이하면 호출이 먼저 걸림(zip 크기는 미측정 — 압축 해제 XML 중앙값 2.26 MB·p90 7.2 MB, 저장 문서 42건 실측; 첫 실행 기록으로 확정). 저장(조각)은 문서당 ≈ 200 KB(고정자료 6건) → ≈ 0.5 GB.
- KR 거래처 `relations --market KR`(stock-analysis `relations_kr`): kr-relations 의 Python 규칙(`dart_business_tables`·`dart_business_relations`)을 그대로 옮김. II. 2–4절만 읽습니다(전체 II 를 읽으면 스왑 표의 은행이 공급사로 잡힘). 고정자료 4건(LG전자·디엘이앤씨·로킷헬스케어·지투파워)의 추출·정규화가 Python 결과와 같습니다(파서 표지만 다름). 상대 = DART 고유번호 사전의 정확한 정규화 이름 → 상장이면 접수일의 심볼 마스터 id. 익명(`A사`)은 `anonymous:`.
- KR 부문 `segments --market KR`(`segments_kr`): 영업부문 주석의 XBRL 태그(ACODE·ACONTEXT·ADECIMAL·ANEGATED) — 연결/별도 축 필수, SegmentsAxis 필수, 조정 축은 OperatingSegmentsMember 만. 추적 계정 11개. 같은 값의 반복은 하나, 다른 값의 반복은 버림. 저장 사업보고서 42건 중 주 문서에 부문 태그가 있는 것 14건.
- 부문 계보(segments_lake): 해마다 쌓이는 보고서가 지난해 값을 다시 적으므로, 한 논리 키의 초안을 공개 순서대로 받아 바뀐 값만 다음 판으로 씁니다. 옛 공시는 새 판을 덮지 않고, 실행은 멱등입니다(같은 실행 안 중복 판 번호·실행마다 값이 오가는 문제를 고침).
- US 받기 `stock-filings sec-10k --all` — **시장 전체**(리드 10-15, KR/US 같은 깊이):
  - 대상: `sec_company_tickers` CIK 5,904 제출사(종목 6,185).
  - 순서: 하루 양식 색인(10일)에 새 10-K 가 있는 곳 → 한 번도 묻지 않은 곳 → 180일 지난 곳.
  - 제출사마다: submissions → 최신 10-K → 주 문서.
  - 주 문서에 문맥은 있는데 사실이 50개 미만이면, 재무제표가 같은 inline XBRL 묶음의 다른 문서에 있습니다(Clorox 는 EX-99.1). 제출 헤더(`-index-headers.html`)가 EX-13*·같은 줄기 `_` 문서를 알려 주고, 그것도 읽습니다.
  - 남기는 것은 조각뿐입니다: Item 1A(없으면 null — 소규모 보고사)·부문 XBRL·고객/공급사 집중 XBRL.
  - 제출사마다 `tenkcik_<cik>` 물음 기록(결과·최신 접수번호·사실 수)을 남깁니다. 다음 계획과 리포트 원인이 읽습니다.
  - 상한: 실행마다 호출 4,000 · 3,000 MB. 상한 도달은 정상 종료입니다. `--symbols-file` 범위 실행은 요청 우선용으로 남깁니다.
- US 부문 `segments --market US`(`segments_us`, 공용 iXBRL 파서 `ixbrl`): 사업 부문·제품/서비스·지역 축, 추적 계정 10개. Apple 실측: 부문 매출 15·영업이익 15·원가 15, 제품 매출 21, 지역 9.
- US 1차 거래처 `relations --market US`(`customers_us`, `source=sec_xbrl_concentration`, 등급 A):
  - 대상: `ConcentrationRiskPercentage1/2` 중 문맥이 거래처를 이름 대는 것(MajorCustomers·CounterpartyName·공급사 축).
  - 거래처: 표 행의 첫 칸, 없으면 멤버 이름.
  - 익명: Customer A·Vendor One·Company·Undisclosed.
  - 묶음: 상위 n·복수 머리·A And B — 거래처가 아니라 간선이 없습니다.
  - 종류: 기준(매출 = 고객, 매입·원가 = 공급사) → 공급사 낱말 → 유형 순으로 정합니다.
  - 비중: 인쇄된 그대로, 관계 자신의 기준일 때만입니다. 매출채권 비중은 locator 에만 남깁니다.
  - 상대: SEC 종목 목록 정규화 이름과 정확히 같은 한 제출사면 `sec:<cik>`(종목·티커)입니다.
  - 근거: 공시 문장(값에 ⟦ ⟧)이나 표 행이 그대로 붙습니다.
  - 실측(2025–26 10-K 15건): 13건이 거래처를 이 방식으로 이름 댑니다(1건은 연차보고서 첨부). Mattel 은 상위 3사 합계만 태그합니다(본문 Item 1 에는 Walmart·Target·Amazon 이름). Exxon 은 없습니다.
  - 이름 연결(`named_by: SAME_FILING_PERCENT_MATCH`, 리드 10-15 — 같은 공시의 두 문장을 잇고 새로 지어내지 않음): 받기가 태그 사실 곁에 "비중 + 고객/공급사 낱말" 문장(`customer_statements`, 최대 200, 1–7 KB)을 남깁니다.
    - 이름 없는 태그 비중은 같은 인쇄 비중(문장에 연도가 있으면 그 회계연도)의 문장 중 이름이 정확히 하나일 때만 그 이름으로 잇습니다 — 정의어 `X (“Y”)` 또는 동사 바로 앞 주어. `respectively` 문장·`and` 로 묶인 주어·일반어는 안 씁니다. 둘 이상이면 익명 그대로, 후보를 `naming` 에 남깁니다. 태그 문장과 이름 문장을 둘 다 인용합니다(등급 A).
    - 합계만 태그된 묶음(Mattel 상위 3사 42%)은 수가 정확히 맞는 이름 목록 문장이 있으면 이름마다 가중치 없는 간선을 만들고, 합계는 `attrs.group` 에 그대로 둡니다(나누지 않음).
    - 실문서 고정(Python 거울): PLUG 2025 24.2% → Walmart, Inc. · MAT 2025 42% · 2024 44% → Walmart · Target · Amazon · MAT 2023 44% 는 그해 문장이 없어 없음. WDC · NVDA · SWKS · HAS · PG · CLX 에 잘못 붙는 이름 없음.
- `sampoq_sc`(Sampoq, 10-K 제3자 언어 모델 추출, DEGRADED, CC BY 4.0)는 등급 B 로 옆에 둡니다. 1차 공시에 없는 거래처만 보이고, 합치지 않습니다.
- 작업 `business_reports --market KR`(19:00 KST): dart-business → relations → segments → risk-factors. `--market US`(08:30 KST, 지분 job US 07:30 다음): sec-10k --all → relations → segments → risk-factors. 지분 job 의 정기 US 실행은 10-K 원장을 다시 읽지 않고, 요청 한 종목만 바로 만듭니다.
- US 첫 회 추정:
  - 이름: 5,904 제출사.
  - 문서: 550일 안 10-K 제출사 — 펀드·20-F/40-F 를 빼면 ≈ 3,800–4,800 (가정, 첫 실행 기록이 확정).
  - 호출: 색인 10 + submissions 5,904 + 주 문서 3,800–4,800 + 첨부 소수 ≈ 1만–1.1만.
  - 바이트: submissions 표본 ≈ 160 KB(긴 꼬리 — JPM 4.6 MB 넘음) ≈ 1–1.5 GB + 주 문서 표본 평균 2.7 MB(중앙 2.5, 최대 5.7, 15건) × 3,800–4,800 ≈ 10–13 GB → 합계 ≈ 11.5–14.5 GB.
  - 일수: 하루 한 번, 4,000 호출 · 3,000 MB 상한이면 바이트가 먼저 걸립니다 → 4–5회(4–5일).
  - 저장(조각): 미측정, ≈ 0.5–0.8 GB 로 추정합니다. tenk 1024 버킷이라 플러시마다 다시 쓰는 양이 작습니다.
- 리포트:
  - `segments`: 연결 먼저, 매출이 있는 최신 회계연도, 축 하나(KR 영업부문, US 사업 부문 → 제품 → 지역), 매출·영업이익 계정은 가장 많은 부문이 쓴 것(`segments_lake::REVENUE`·`OPERATING_PROFIT`). 영업이익이 있는 부문이 둘 이상이면 그 부문들만(LG 처럼 매출을 다른 부문 목록으로 한 번 더 적는 주석). 매출 큰 순 12개. 비중 = 부문 매출 합계 대비(내부거래 포함 가능 — 주석에 씀), YoY = 같은 부문 전년, 이익률 = 부문 영업이익 / 매출. 시장 통화가 아니면 칸을 비우고 원인을 씀.
  - `relations`: 회사 자신의 공시(src = 그 종목)만, 원천마다 최신 공시의 거래처입니다.
    - 순서: 1차 공시 먼저, 고객 먼저, 비중 큰 순, 12곳.
    - KR 은 등급 A 입니다(사업보고서 표, 비중은 공시가 한 거래처에 한 값을 적었을 때만).
    - US 1차 공시는 등급 A 입니다: 관계 칸에 10-K 문장·표 행 원문을 싣고, 매출·매입 비중을 보입니다.
    - Sampoq 는 등급 B 입니다: 1차 공시에 없는 거래처만이고, 모든 항목·주석에 출처 표기·`THIRD_PARTY_EXTRACTION`·품질을 붙입니다.
  - 빈 표의 원인(정확히): `SEGMENTS_NOT_FETCHED`/`RELATIONS_NOT_FETCHED`(고유번호 없음·수집이 아직 안 닿음·1년 3개월 안 보고서 없음 / US 10-K 범위 밖), `*_NOT_AVAILABLE`(받아 둔 최신 보고서가 그 시점 뒤 접수), `SEGMENTS_UNTAGGED`(부문 태그 표 없음 — KR 보고서·US 10-K 이름을 댐), `SEGMENTS_NOT_EXTRACTED`(태그 표는 있으나 행 없음), `SEGMENTS_NO_REVENUE`, `SEGMENTS_CURRENCY`(칸), `RELATIONS_SECTION_NOT_FOUND`, `RELATIONS_NONE_STATED`, `*_UNREADABLE`.
    - US 원인은 `tenkcik_<cik>` 물음 기록에서 옵니다: CIK 없음·아직 안 닿음·550일 안 10-K 없음·Part III 만, 공개 전, 부문/집중 사실 수.
    - 옛 `SEGMENTS_NOT_PRODUCED`·`RELATIONS_NOT_PRODUCED` 은 없어졌고, `RELATIONS_NOT_IN_SOURCE` 도 더 내지 않습니다.

**순서 (제안)**
N3 → N7 → N5(KR) → N4 → N6 → N8. N3·N4 가 리포트 빈칸이 가장 많고, N7 은 칸 둘입니다.

**설치 때 실행** (전부 받기 = 네트워크·키)
- KIS 두 TR 실응답 1건 캡처: fixture·열 매핑 확정
- kis-consensus 첫 실행(전 종목 ≈ 2.6k × 3 호출)
- dart-ownership(≈ 2.6k × 2 + 보고서)
- dilution 백필(DS005 회사·연도, list.json I 형 백필)
- Finnhub earnings 순환
- 생산자 commit

## 순서·완료

1. G9(작은 고침, Python 한 곳) → 2. G4 밸류에이션 함수 + 1단·심층·리포트 연결 → 3. 빌더 내용 단계(R1 절을 배치로, `COMPANY-REPORT.md` §8 — 최종 빌드 전 필수)와 함께 G15 진입점·데스크 경로 → 4. G7 L2 생산자·요청 때 L3/L4·KSD 일정 → 5. G11 요지 상태(정지 표지 포함) → 6. RPT-N1 재무 전 계정(위 절의 ①–④).
- 완료 = 005930·NVDA 고정 입력에서: 밸류에이션 값이 1단·심층·리포트·데스크 넷에서 같음 · NVDA·AAPL 연간 YoY 있음 · KR 달력에 확정/추정 표지 달린 실적일·배당 기준일·주총 · 공시 절 머리 요지 상태 한 줄 · `conform` 위반 0.

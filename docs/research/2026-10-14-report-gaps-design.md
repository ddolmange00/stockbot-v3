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

## 순서·완료

1. G9(작은 고침, Python 한 곳) → 2. G4 밸류에이션 함수 + 1단·심층·리포트 연결 → 3. 빌더 내용 단계(R1 절을 배치로, `COMPANY-REPORT.md` §8 — 최종 빌드 전 필수)와 함께 G15 진입점·데스크 경로 → 4. G7 L2 생산자·요청 때 L3/L4·KSD 일정 → 5. G11 요지 상태(정지 표지 포함) → 6. RPT-N1 재무 전 계정(위 절의 ①–④).
- 완료 = 005930·NVDA 고정 입력에서: 밸류에이션 값이 1단·심층·리포트·데스크 넷에서 같음 · NVDA·AAPL 연간 YoY 있음 · KR 달력에 확정/추정 표지 달린 실적일·배당 기준일·주총 · 공시 절 머리 요지 상태 한 줄 · `conform` 위반 0.

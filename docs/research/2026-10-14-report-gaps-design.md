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

## 순서·완료

1. G9(작은 고침, Python 한 곳) → 2. G4 밸류에이션 함수 + 1단·심층·리포트 연결 → 3. 빌더 내용 단계(R1 절을 배치로, `COMPANY-REPORT.md` §8 — 최종 빌드 전 필수)와 함께 G15 진입점·데스크 경로 → 4. G7 L2 생산자·요청 때 L3/L4·KSD 일정 → 5. G11 요지 상태(정지 표지 포함).
- 완료 = 005930·NVDA 고정 입력에서: 밸류에이션 값이 1단·심층·리포트·데스크 넷에서 같음 · NVDA·AAPL 연간 YoY 있음 · KR 달력에 확정/추정 표지 달린 실적일·배당 기준일·주총 · 공시 절 머리 요지 상태 한 줄 · `conform` 위반 0.

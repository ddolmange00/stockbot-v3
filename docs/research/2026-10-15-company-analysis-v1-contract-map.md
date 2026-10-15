# company_analysis.v1 (US) 계약 대응표 — 구획 → Rust 원천 → 읽는 곳 (8f, 2026-10-15)

리드 6e 결정(10-15): **C 순서 · B 끝 상태 · 이번 릴리스** — A(13F·FTD, 병합 78d1b34fc) → 이 대응표 → `stock-analysis company-us`
조립기 → 새 수집 → `analysis_requests`·`company_analysis` 작업의 Python 제거. 범위 표 = `2026-10-15-company-analysis-us-port-scope.md`.

근거: 읽기 전용 정적 조사(코드 경로·줄은 조사 파일 기준, 실행 없음). PUB = `stockbot/markets/us/analysis/produce_us_company_analysis.py`,
GEN = `stockbot/analysis/produce_company_analysis.py`, BUILD = `stockbot/analysis/build_company_analysis.py`, CON =
`stockbot/shared/contracts/company_analysis.py`.

## 0. 조립기가 지킬 공통 계약

- **저장**: Python 도 결국 `stock_analysis::deep::put`(문서 원문 그대로, (instrument, analysis_id) 키, 현재 = 최신 `pit_cutoff`)에
  쓴다. 조립기는 같은 함수로 쓴다 — 새 저장 API 없음. `deep::put` 은 계약을 검증하지 않으므로 **Python 계약
  (`CompanyAnalysis.from_dict`)을 조립기 출력에 대한 골든 검사로 쓴다**(pytest 가 Rust 골든 문서를 읽어 검증).
- **직렬화**: `pit_cutoff` = Python `isoformat()`(`+00:00`, 마이크로초는 0 이 아닐 때만). 저장 원문 = `json.dumps(indent=2,
  ensure_ascii=False)` 키 삽입 순서(CON:4882 순서표). `analysis_id = "analysis_" + sha256(compact·sort_keys·ensure_ascii=False
  내용)[:24]`(BUILD:285-293, 내용 = schema_version·analysis_id·reprocessing 뺀 전부). int/float 구분(`5` 대 `5.0`) — 도구는
  `stock_analysis::py_compat`(`PyValue`, `Dumps`, `py_round`, `py_sum`)에 이미 있다.
- **근거(evidence)**: 구획 순서 `identity, business, fundamentals, disclosures, price_bars, news, ownership, short, consensus,
  investor_flow, short_flow, derived_metrics, governance, credit_balance, institutional_ownership, earnings_event, us_research`
  (GEN:549-574). LIVE 는 as_of 필수, EMPTY/BROKEN/OFFLINE/UNSUPPORTED 는 blank_reason 또는 error_code 필수, coverage ∈ [0,1],
  `member_revisions` 고유. 모든 페이로드 revision 은 맞는 이름의 LIVE/STALE 구획 {revision, member_revisions} 에 묶여야 한다
  (CON:4677-4880 교차 검사 목록). `evidence_set_id` = GEN:161-173 해시.
- **missing_capabilities**(BUILD:369-410 순서·중복 제거): BROKEN/OFFLINE/STALE/UNSUPPORTED 구획(EMPTY 제외; `institutional_ownership`
  가 있으면 `ownership` 생략) → identity 의 sector·industry·market_cap_usd 공백 → supply·13F 둘 다 없으면 `ownership` →
  Piotroski 관문 실패 코드.
- **해시 문자열 재현은 목표가 아니다**: 조립기는 새 문서를 쓰고(재처리 아님), revision 문자열의 접두·모양은 계약 규칙
  (`sec:<cik>:<fy>:...:flow_v2=` 등)을 지키되 값은 Rust 원천의 것이다. 같은 입력 → 같은 문서(멱등 = `deep::put` 의 "unchanged").
- **PIT**: 조립기는 배치 작업이라 `pit_cutoff` = 실행 시각이지만 **모든 원천은 lake 의 available_at ≤ cutoff 로 읽는다** —
  Python 의 "지금 응답을 붙임"(300 s 가드) 대신 과거 시점 재조립도 정직해진다.

## 1. 대응표

상태: **READY** = Rust 원천이 있고 규칙이 같다 · **PORT** = 원천은 있고 규칙(계산·추출)을 옮겨야 한다 · **COLLECT** = 새 수집이 필요하다.

| 문서 키 (근거 구획) | 바이트 | Python 원천 (지금, 실행마다) | Rust 원천 (데이터셋 · 생산자) | 상태 | 몫 | 읽는 곳 |
|---|---|---|---|---|---|---|
| `identity` (identity) | <1 % | NASDAQ 디렉터리·스크리너 디스크 캐시 | `instrument_reference.v1`(1단, 같은 사실) | READY | 8f | overview · quick · analysis_scores · company_macro_context |
| `market_snapshot` (price_bars) | <1 % | KIS 시세·세션 체결·일봉(MODP=1)·분봉 REST — **매번 실시간** | lake `bars` D1(자본조정) + M1/`bars_rest`(수집 종목) + 현재가 = 컷오프 이전 최신 체결 | PORT(§2.2) | 8f | overview · report sources |
| `technicals` (price_bars) | <1 % | `compute_technicals` + 매물대 + Value Area + 스윙 + 베타 | `stock_data` 지표·스윙·베타 커널(이식본), 1단 `compute.rs` | PORT: `DailyAnalysisBasis`·매물대 구간·70 % Value Area(§2.2) | 8f | overview · horizon_scoring · investment_sleeves |
| `derived_metrics` (derived_metrics) | <1 % | 고점 대비 낙폭(완성 봉) | 1단 `compute.rs` 같은 규칙(동률 = 최근) | READY(가격 = 컷오프 가격) | 8f | overview · sleeves |
| `financial_periods` (fundamentals) | 22 % | SEC companyfacts 1회 → `normalize_sec_financials`(flow receipt) | `fundamental_periods.v1`(같은 `FinancialPeriod`·receipt 원문, US 행은 Python `analysis_universe.py` 가 씀) | PORT: 선택 규칙(§2.3) | 8f | overview · financials · report · horizon · fin_compare |
| `piotroski` (fundamentals) | <1 % | BUILD 계산 | `stock_analysis::piotroski`(규칙 이식본) | READY | 8f | overview · sleeves |
| `valuation` | — | 항상 None(1단이 유일 생산자, `merge_deep` 이 겹침) | — | READY(None) | — | — |
| `business_facts` (business) | <1 % | 최신 10-K Item 1 발췌 4 개(문서 매번 받음) / Finnhub 프로필 폴백 | **없음**: `sec-10k` 은 Item 1A·부문·거래처만 자름 · 프로필 = `provider_cache.v1` finnhub `profile`(84) | COLLECT: `sec-10k` 에 Item 1 발췌(§3) | 8f · 84 | overview · report business · company_macro_context |
| `disclosures` (disclosures) | 23 % | submissions 목록 + 1차 문서 ≤12 + 8-K 색인·EX-99 ≤24 + `filing_intelligence` 소견 | **없음**: `events.v1 sec_edgar`(8-K/10-K/10-Q/4 만, Python 수집) · `filing_documents.v1` 은 DART 접수번호 모양 | COLLECT + PORT(§2.4) | 8f | overview · report risks · horizon · sleeves · semantic |
| `news` (news) | <1 % | Finnhub company-news | `company_news.v1`(84) | COLLECT(진행) | 84 | overview · report risks · semantic |
| `consensus` (consensus) | <1 % | Finnhub 추천 | `consensus.v1` RECOMMENDATION(84) | COLLECT(진행) | 84 | overview · report earnings |
| `short_interest` (short) | <1 % | FINRA 반월 파일 매번 | `features.v1 us_shint`(84 Rust a705c1355) + SEC 주식수 | READY | 84 → 8f 읽기 | overview · report market |
| `short_flow` (short_flow) | <1 % | FINRA CNMS 일 파일 매번(≤5 개) | `features.v1 us_regsho`(84 Rust 27742761c) | READY | 84 → 8f 읽기 | overview · report market |
| `governance` (governance) | 4 % | Form 4 XML ≤20 · 13D/G XML ≤40 · companyfacts 자본 관측 | Form 4 = `ownership.v1`(더 넓은 규칙) · **13D/G 없음** · 자사주 금액만 `statements` | PORT(Form 4 거르기) + COLLECT(13D/G, 태그 확장) | 8f | overview · report dilution/shareholder · sleeves |
| `institutional_ownership` (institutional_ownership) | 3.4 % | (A 이후) lake | `sec_13f_*`(A) | READY | 8f | overview · report |
| `upcoming_earnings` (earnings_event) | <1 % | Finnhub `/calendar/earnings` 매번 | **없음** | COLLECT(§3, Finnhub 패스) | 84 | overview · report calendar |
| `us_research.capital_quality` | 2 % | companyfacts R&D·SBC·capex·배당·자사주·희석 주식수 | `sec_facts.v1` 일부 태그만(R&D·SBC·가중 희석 없음) | COLLECT(태그 확장) + PORT(`_period_fact`) | 8f | overview(context) · company_macro_context |
| `us_research.equity_supply` | 4 % | S-1/S-3/424B/144 문서 ≤18 | **없음** | COLLECT(SEC 목록·문서) + PORT(분류·144 XML) | 8f | 같음 |
| `us_research.segment_facts` | 24 % | 10-K/10-Q 최근 4 문서 inline XBRL 차원 사실 + `XbrlDimensionEvidence` | `segments.v1`(최신 10-K·3 축·10 지표 — 증거 모양 못 채움) | PORT(inline XBRL 추출, §2.5) | 8f | company_macro_context · business_comparison · report business |
| `us_research.earnings_history` | <1 % | Finnhub `/calendar/earnings` 과거 + 반응 계산 | **없음**(consensus SURPRISE 는 발표일 없음) | COLLECT(84 같은 패스) + PORT(반응) | 84 · 8f | 같음 |
| `us_research.fails_to_deliver` | 4 % | (A 이후) lake | `sec_ftd_balances.v1`(A) | READY | 8f | 같음 |
| `us_research.sector_official` | <1 % | ClinicalTrials·openFDA·USAspending 매번 | **없음**(LuxAlgo 이벤트도 lake 에 없음 — `events/market=US` 출처 = alpha_vantage·kis_us_rights·massive_ca·sec_edgar·tiingo_actions) | COLLECT | 84 제안(§4) | 같음 |
| `us_research.fund_holdings` | 6 % | (496e0f9ef 이후) lake | `nport_contributions.v1` | READY | 8f | 같음 |
| `supply_snapshot`·`investor_flow`·`credit_balance` | — | 계획 구획(UNSUPPORTED, PUB:180-204 사유문) | — | READY(같은 사유) | 8f | report market(null 처리) |

## 2. 구획별 결정과 규칙

### 2.1 identity
`instrument_reference.v1`(as-of ≤ 컷오프의 최신 행)에서 name·sector·industry·market_cap_usd·corp_class(= `board`; US 값이 NASDAQ/NYSE/AMEX
인지 첫 실행 표본으로 확인). 근거 STALE = 참조 행 as-of 날짜 ≠ 컷오프의 ET 날짜(Python 규칙). Python 문서에 없는 `fiscal_month` 는 계약
필드라 넣는다(1단도 넣음).

### 2.2 market_snapshot · technicals · derived_metrics — 가격 기준과 완성 봉
- **가격 기준 결정**: Python 문서는 KIS `MODP=1`(분할 **과 배당** 조정) 일봉 1,000 개를 매번 받는다. 정민님 10-11 가격 정책 = **자본조정만,
  배당은 접지 않음** — lake D1 이 그 정책이다. 조립기는 lake D1(자본조정) 을 쓴다: SMA·ATR·RSI·52주·낙폭이 배당만큼 Python 과 다르다
  (의도된 차이, 1단·데스크 차트와 같은 기준이 된다). 깊이 = lake 가 가진 만큼(최대 1,000 봉).
- **완성 봉(`DailyAnalysisBasis`)**: Rust 이식 없음 → 이식한다(`stock_data::calendar` US 규칙·조기 폐장 사용). 봉 상태 FORMING·PRE_SESSION·
  FUTURE·CLOSED_SESSION·CALENDAR_UNKNOWN, `calendar_source` = Rust 캘린더 판본 문자열(Python 의 exchange_calendars 판본 대신 — 계약은
  비어 있지 않은 문자열만 요구).
- **기준 표기(리드 확정)**: 근거 `price_bars` 의 source = `lake_bars_d1_capital_adjusted`, blank_reason 에 "가격 기준: 자본조정(분할·병합)
  일봉, 배당 미조정" — 읽는 쪽이 옛 MODP=1 문서와 같은 값으로 비교하지 않게(§6).
- **현재가(리드 확정)**: 컷오프 이전 lake 의 최신 정규장 체결(M1/`bars_rest`, 수집 종목) → 없으면 완성 일봉 종가. **LIVE 로 표시하지 않는다**:
  장중 저장 체결 = `price_status` REFERENCE, 종가 = CLOSE, 둘 다 `price_as_of` = 그 체결·봉의 시각, `price_source` = 출처(`lake_m1`·`lake_d1_close`).
  실시간 KIS REST 호출은 하지 않는다(조립기는 배치, 현재가는 데스크가 따로 보인다).
- **분봉 고정(1m·5m·15m `chart_series`) 제거(리드 확정)**: 데스크·리포트 차트는 lake `bars` 를 직접 읽는다 — 문서의 분봉 고정은 넣지 않는다
  (계약상 선택). 일봉 고정은 `charts::put_series` 로 `bars_<sha>` 시리즈를 함께 써 provenance 를 남긴다(`lake_d1:` 꼴은 `series_row` 가 거부).
  `chart_series`·`chart_latest` 를 읽는 곳 전부(10-15 grep):
  - `rust/stock-host/src/desk_collect/night.rs:431-470`(`resolve_regular_close`) · Python `stockbot/markets/kr/sources/night_market.py:772` —
    **KR 만**, `1d` 포인터의 마지막 봉, 없으면 KR 심층 문서의 `market_snapshot.price`. 분봉 고정 안 읽음 → 영향 없음.
  - `stockbot/analysis/refill_company_technicals.py:101,287` — 문서의 `technicals.bar_revision`(일봉 고정)으로 시리즈를 읽어 technicals 를 다시 만든다.
    조립기 문서는 technicals 를 항상 가지므로 대상 아님; 일봉 고정은 남는다.
  - `scripts/run_retention.py:134-` — 문서가 참조하는 bar_set_id 를 스윕에서 보호(일봉 고정 계속 참조됨).
  - Python 생산자 쪽(`daily_history_reuse.py`·`us_research_bundle.py`·`produce_*_company_analysis.py`·`chart_series_store.py`) — Python 생산자와 함께
    퇴역. stockcore `chart_series_put/get`·`chart_latest_all/point`(`rust/stock-py/src/analysis_io.rs:626-733`)는 그 Python 저장소의 바인딩.
  - 데스크 차트(`surface_http/analysis/chart.rs`)·리포트 차트(`report/bundle/chart.rs`)는 lake `bars`/`bars_ext`/`bars_rest` 직독 — chart_series 안 읽음.
- **매물대 구간·Value Area**: `stock_data` 의 `overhead_supply` 는 HEAVY/LIGHT/CLEAR 만, `volume_profile.rs` 는 다른 커널 → Python
  `compute_overhead_supply`(120 세션·빈 너비 max(0.5 ATR, 0.5 %)·현저도 1.5·강도 0.15) 와 `compute_value_area`(70 %) 를 이식한다.
- **베타**: 벤치마크 = lake D1 SPY(1단 `lake_benchmark` 와 같음), 최소 표본 30.
- derived_metrics: 1단과 같은 규칙, `drawdown.price` = 위 현재가, `market_cap` = None + Python 사유문(문서 계약; 1단의 시총 블록은 `merge_deep` 이 겹친다).

### 2.3 financial_periods · piotroski
- 원천 = `fundamental_periods.v1` 행의 `FinancialPeriod` 원문(flow receipt 포함 — receipt 검증기가 숫자를 다시 유도하므로 손으로 조립하지 않고
  저장된 receipt 를 통과시킨다). 선택 = 기간 라벨마다 `available_date` **< 컷오프 UTC 날짜**(Python 엄격 규칙; 1단 `select_periods_for` 는 `≤`)
  인 최선 행, 연간 3 + 분기 8(Python 기본; lake 행은 연간 7 년까지 있음 — 문서는 3).
- IFRS 신고자: lake 행은 `include_ifrs=True` 라 있음 — Python 문서는 Finnhub 폴백으로만 채웠다. 조립기는 lake 행을 쓴다(더 정확한 원천).
- US `fundamental_periods` 행의 생산자는 아직 Python(`analysis_universe.py` 1단 수집기) — 이 이관 범위 밖(1단 작업), 조립기는 소비자.
- piotroski = `stock_analysis::piotroski`(같은 규칙), `source` 문자열 = `financial_annual_pair`(문서 쪽 값).

### 2.4 disclosures (23 %)
- **목록**: 새 Rust 수집 `stock-filings sec-filings` → 데이터셋 `sec_filings.v1`(분석 lake): CIK 별 submissions(`recent` + 필요하면 `files` 페이지 —
  `sec_form4.rs` 의 `listed_forms`·`older_pages` 재사용), 행 = accession · form · filed_date · accepted_at(=available_at) · report_date ·
  primary_document · items. 폼 = 공시(8-K, 10-Q, 10-K, 20-F, 6-K, DEF 14A + /A) ∪ 공급(S-1, S-3, 424B3, 424B5, 144 + /A) ∪ 13D/13G. Python
  `poll_adverse_disclosures`(events.v1 sec_edgar, 4 폼만) 은 러너 8-K 판단의 원천이라 그대로 두고, 이 데이터셋은 분석 문서용이다
  (러너 쪽 이관은 별도 결정).
- **문서**: 같은 수집이 공시 최신 12 건의 1차 문서 + 8-K/6-K 색인의 EX-99 ≤2 개(200,000 자 상한)를 받아 `filing_documents` 에 둔다 —
  지금 스키마는 DART 14 자리 접수번호만 받으므로 SEC accession(`dddddddddd-dd-dddddd`)용 판을 넣는다(파티션 `market=US/bucket` 해시).
  불변 문서라 한 번 받으면 끝.
- **소견**: `filing_intelligence.py` 의 추출(`build_filing_findings`, `filing_analysis_lenses`, `findings_summary`) + `sec_8k_items.py`(32 항목
  표) + `extract_8k_item_sections` + 색인 EX-99 파서를 Rust 로 이식한다. 평가 쪽(`deterministic_filing_gate`, `filing_finding_assessment`,
  `filing_finding_risk_rank`) 은 7B 가 `filing_assessment.rs` 로 옮기는 중 — 추출 이식은 그 모듈을 쓰고 겹쳐 쓰지 않는다.
- `llm_digest` 는 조립 때 없음(Python 도 None) — 요지는 별도 작업.

### 2.5 us_research
- **capital_quality**: `sec_facts.v1` 태그 확장(R&D `ResearchAndDevelopmentExpense`, SBC `ShareBasedCompensation`·`AllocatedShareBasedCompensationExpense`,
  가중 희석 `WeightedAverageNumberOfDilutedSharesOutstanding`·`…BasicAndDiluted`, 기본 `…OutstandingBasic`, 자사주 주식수
  `StockRepurchasedAndRetiredDuringPeriodShares`, 반희석 `AntidilutiveSecurities…Amount`) — 지배구조 `dilution_proxies`·`repurchase_periods`
  도 같은 확장으로 채워진다. `_period_fact`(기간 길이 350–385 / 80–100 일, 365/91 에 가까운 것, 그다음 최신 filed) 이식.
- **equity_supply**: `sec_filings.v1` 의 공급 폼 + 그 1차 문서(≤18) → 분류(FORM_144 · OFFERING · ATM 문구) · 144 XML 필드 · `rule_10b5_1` 이식.
- **segment_facts(24 %)**: `segments.v1` 은 증거 모양(`XbrlDimensionEvidence`: 문서 sha256·context id·locator·unit·qname)을 못 채운다 →
  Python `extract_segment_records`(inline XBRL `ix:nonFraction`, 개념·축 문자열 거르기, 문서당 30·합 40, 엄격 namespace/unit/context 검사,
  OBSERVED/NOT_READY 사유 코드) 를 이식한다. 입력 = 최근 10-K/10-Q 4 개 1차 문서(`sec_filings` 문서 단계가 같이 받음).
- **earnings_history**: 84 의 Finnhub 패스에 `/calendar/earnings`(과거 550 일 + 미래 120 일, 종목별) 추가 → 반응(1·5·20 봉, BMO/AMC 기준 종가)은 조립기가
  lake D1 로 계산(가격 기준은 §2.2).
- fails_to_deliver · fund_holdings · sector_official: 위 표.

### 2.6 governance
- Form 4: `ownership.v1` US 행을 Python 규칙으로 다시 거른다 — 비파생, 거래 코드 P/S, **첫 보고자**, 최근 20 신고, 그 위에 접수 ≤ 컷오프.
  `ownership.v1` 의 보고자 순서 = XML 순서인지(`line_no`) 첫 실행 표본으로 확인(못 하면 보고자 열 추가가 맞다).
- 13D/G: 새 수집 — `sec_filings.v1` 의 13D/G 목록 + 구조화 XML(불변) → 데이터셋 또는 `ownership.v1` 의 `MAJOR_HOLDER` 종류(US)로. 13F 의
  CUSIP 연결(2순위)도 이것을 쓴다.
- 자본 관측: 위 태그 확장.

## 3. 새 수집 · 이식 목록 (몫)

| 일 | 종류 | 몫 | 비고 |
|---|---|---|---|
| Finnhub news → `company_news.v1` | 수집 | 84 | 진행(d) |
| Finnhub 추천 → `consensus.v1` · 프로필 → `provider_cache` | 수집 | 84 | 진행(c) |
| Finnhub `/calendar/earnings` → `provider_cache`(kind `calendar`) 또는 데이터셋 | 수집 | 84 제안 | 같은 패스·같은 키·간격 |
| FINRA shint · regsho | 수집 | 84 | 끝(a705c1355 · 27742761c) |
| 공식 섹터(ClinicalTrials·openFDA·USAspending) → `us_official_records.v1` | 수집 | 84 제안 | 키 없음, 산업 단어 관문, 회사명 정규화 일치 |
| SEC filings 목록 + 문서 → `sec_filings.v1` + US `filing_documents` | 수집 | 8f | 공시·공급·13D/G·10-K/10-Q 문서 |
| 13D/G 구조화 XML | 수집 | 8f | 위 목록 위 |
| `sec_facts` 태그 확장 | 수집 | 8f | `stock-filings sec-facts` 표 |
| `sec-10k` Item 1 발췌 | 수집 | 8f | `extract_item1_business` + `_bounded_excerpts` |
| `DailyAnalysisBasis` · 매물대 구간 · Value Area | 이식 | 8f | `stock_data` 커널 옆 |
| filing 소견 추출 · 8-K 항목 표 · EX-99 색인 | 이식 | 8f | 7B 평가 모듈과 나란히 |
| segment inline XBRL 추출 | 이식 | 8f | 가장 큰 단위 |
| capital_quality · equity_supply 규칙 | 이식 | 8f | |
| 7B 점수(horizon·sleeves·financial_comparison·filing 평가) | 이식 | 8f(위임 진행) | |

## 4. 조립기 순서

1. 뼈대: 공통 계약(§0) · 근거 · missing_capabilities · `deep::put` · 계약 골든 검사(pytest 로 Python `from_dict`).
2. READY 구획: identity · financial_periods · piotroski · institutional_ownership · fails_to_deliver · fund_holdings · short_interest · short_flow ·
   계획 구획 3. 
3. 가격 구획(§2.2 이식 포함): market_snapshot · technicals · derived_metrics.
4. 84 수집이 들어오는 대로: news · consensus · upcoming_earnings · earnings_history · sector_official · business 폴백.
5. SEC 수집·이식: disclosures · governance · capital_quality · equity_supply · segment_facts · business(Item 1).
6. 전환: 조립기가 모든 구획을 채우면 `company_analysis`·`analysis_requests` 작업을 Rust 로 돌리고 Python 생산자 제거.
   그 전까지는 Python 생산자가 계속 쓴다(구획이 빈 Rust 문서로 덮지 않는다).

## 5. 리드 결정 (10-15, 병합 54d44df3b)

1. 가격 기준 = lake D1 자본조정 — 확정, 근거에 기준 표기(§2.2).
2. 현재가 = 컷오프 이전 lake 정규장 체결, 없으면 종가(CLOSE) — 확정, as-of·상태를 싣고 LIVE 로 보이지 않는다.
3. 분봉 고정 제거 — 확정(읽는 곳 점검 §2.2: 분봉 고정을 읽는 곳 없음).
4. 몫 — Finnhub 실적 캘린더·공식 섹터 = 84, SEC 수집·이식·조립기 = 8f.

## 6. 옛 문서와 다른 점 (읽는 쪽 주의)

- technicals·derived_metrics: 자본조정 일봉(배당 미조정) — 옛 문서(KIS MODP=1, 분할·배당 조정)보다 배당락 이전 봉의 값이 배당만큼 높다 → SMA·볼린저·
  52주 고저·낙폭·ATR 이 그만큼 다르고, RSI·변동성은 배당락 날 하루치만 다르다. 근거 `price_bars` 의 source·blank_reason 이 기준을 말한다.
- market_snapshot.price: LIVE 없음(REFERENCE·CLOSE 만), as-of = 저장 체결·봉 시각.
- 분봉 고정(`intraday_bar_revisions`) 없음.
- financial_periods: `filed < 컷오프 UTC 날짜`(엄격)로 lake 행 선택, IFRS 신고자도 SEC 행(옛 문서는 Finnhub 폴백).
- 13F: 창이 제출 기한을 다 덮지 않은 분기 = `withheld_periods`(A).
- 과거 시점 재조립: 모든 원천이 available_at ≤ 컷오프 — 옛 문서의 "현재 응답만, 300 s 가드" 구획(실적 캘린더·공식 섹터)도 과거 컷오프에서 그 시점까지 받은 것만.

## 7. 처음 확인할 것(첫 실행 표본)

- `instrument_reference.v1.board` 의 US 값(NASDAQ/NYSE/AMEX?) — `corp_class` 원천.
- `ownership.v1` US 행의 보고자 순서(`line_no`) = Form 4 XML 순서인지 — "첫 보고자" 거르기.
- US 종목의 lake M1 범위(현재가 REFERENCE 가 몇 종목에 생기는지).

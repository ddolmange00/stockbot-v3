# company_analysis.v1 (KR) 계약 대응표 — 구획 → Rust 원천 → 읽는 곳 (84, 2026-10-15)

리드 6e 지시(10-15): company_analysis 이관의 KR 1단계 — US 대응표(`2026-10-15-company-analysis-v1-contract-map.md`, 8f)와 같은 형식.
조립기 몫이 8f 라 8f 가 검토하고, 그 뒤 KR 수집·이식을 나눈다. 아래 **몫은 모두 제안**이다.

근거: 읽기 전용 정적 조사 + 운영 lake 읽기 전용 실측(10-15, pyarrow 로 CURRENT 세대만 읽음, 쓰기·호출·키 0). 약어: KRP =
`stockbot/markets/kr/analysis/produce_kr_company_analysis.py`, DAL = `stockbot/markets/kr/analysis/dart_analysis_loaders.py`, AS =
`scripts/analyze_stock.py`(`analyze_once` — KR 입력 배선), GEN·BUILD·CON = US 표와 같음. 읽는 곳: **D** = 데스크 개요
(`surface_http/analysis/overview.rs` + `instrument.ts`·`view.ts`), **R** = 리포트 `report/bundle`(구획 파일), **S** = `stock_analysis::read::merge_deep`,
**P** = Python(파일명).

## 0. 공통 계약 — US §0 그대로, KR 차이만

- 저장·직렬화·`analysis_id`·근거 구획 순서·`missing_capabilities` 규칙·PIT(모든 원천 available_at ≤ 컷오프)는 US §0 과 같다.
- KR 문서의 근거 구획 = 14 개(identity … credit_balance). `institutional_ownership`·`upcoming_earnings`·`us_research` 는 키만 있고 null(GEN 이
  KR 에 loader 를 안 넘김) — 조립기도 같게.
- **우선주**(정민님 10-06, AS:526-541): OpenDART 는 보통주 코드에만 붙는다 → 우선주는 KRX 상장 이력의 ISIN 발행체
  (`state/symbol_master/kr_listing_history.json`, Python `stockbot_io.jobs.ingest_acc_inputs.issuer_links`)로 발행사 보통주의 corp_code 를 찾아
  공시·재무를 읽고, 시세·차트는 우선주 자신의 것. 연결이 없으면 분석하지 않고 사유(`PreferredShareNotAnalyzed`). Rust 에 이 연결을 읽는 곳은
  `stock-migrate` 뿐 → **PORT**.
- **후보 pin 경로가 사라진다**: 현재 문서 833 중 316(38 %)이 후보 pin 재분석(`candidate_pinned_chart_and_mark`) — KIS 시세 클라이언트가 없어
  consensus·investor_flow·short_flow·credit_balance 가 UNSUPPORTED("provider not configured"), ownership 은 pin 의 supply 를 쓴다. 조립기는 전부
  lake 에서 읽으므로 경로 구분이 없다 — 모든 문서가 같은 구획을 채운다(KR 이관의 가장 큰 개선).

## 1. 문서 구성 (운영 lake KR 현재 문서, 10-15 실측)

`analysis_deep/market=KR` 32 버킷 2,617 행 → 종목별 최신(`pit_cutoff_ns`, `imported_at_ns`) **833 건**, 합 138.9 MB, 평균 166.7 KB · 중앙 188.4 KB ·
최대 405 KB. 바이트 = 키 값의 저장 형식(indent=2 JSON) UTF-8. 컷오프 달: 08 월 6 · 09 월 319 · 10 월 508. 판본: `stock_analyze_once.v3.candidate_input_receipt`
508 · `v1+technicals_refill.v1` 316 · `v1` 9.

### 1.1 대응표

상태: **READY** = Rust 원천이 있고 규칙이 같다 · **PORT** = 원천은 있고 규칙을 옮긴다 · **COLLECT** = 새 수집(또는 수집 확장)이 필요하다. "미설치" =
코드는 본선에 있고 운영 lake 에는 아직 데이터셋이 없다(이번 릴리스 설치 대상).

| 문서 키 (근거 구획) | 비중 | Python 원천 (지금, 실행마다) | Rust 원천 (데이터셋 · 생산자) | 상태 | 몫(제안) | 읽는 곳 |
|---|---|---|---|---|---|---|
| `short_flow` (short_flow) | 21.5 % | KIS `FHPST04830000` 공매도 일별 + `HHPST074500C0` 대차 추이, 180 일, 매번 실시간(KRP:1550-1598) | features.v1 `kr_ssts`(2,718 종목, 최신 10-13) · `kr_loan`(2,656, 10-12 — 다음 날 07:00 확정 규칙) — Python `kis_symbol_observe` 매일, 2026-08 부터 | READY 데이터 · PORT(행 모양) · 깊이(§2.6) | 8f 조립 | D MarketFlowBlock·FlowSummary · R market.rs · S |
| `disclosures` (disclosures) | 17.9 % | 회사별 DART `list.json` 450 일(표시 90 일) + 표제 분류·섹터 포커스 + 위험도 상위 ≤12 건 원문(소견·공급계약·잠정실적 숫자) + 감사의견·hard event 4 종 + 요지(캐시만) | 목록: **시장 전체 KR 공시 목록 데이터셋 없음**(§2.4) · 원문 `filing_documents.v1` KR(1,024 버킷) · 요지 `filing_digests` KR · hard event = events.v1 `dart_ds005` | COLLECT(목록·감사의견·원문 선별) + PORT(분류·파서·소견) | 84 수집 · KR 파서 · 8f 소견 공유 | D · R risks.rs · S · P(semantic disclosures·horizon·sleeves·session_brief) |
| `investor_flow` (investor_flow) | 13.5 % | canonical `investor_flows` 완료 30 세션(KIS 0 콜, DAT-29) | 같은 데이터셋(세션당 ≈5,130 행) | READY(규칙 PORT: 30 완료 세션·연속 구간·STALE) | 8f | D InvestorFlowPanel·MarketFlowBlock · R market.rs · S · P(market_context_builder·horizon) |
| `financial_periods` (fundamentals) | 12.0 % | DART `fnlttSinglAcntAll` 연간 3 + 분기 8(CFS→OFS), 영구 캐시 | `fundamental_periods.v1` KR(1단 `analysis_universe`: provider_cache `financial` + `fnlttMultiAcnt`) · `statements.v1`(dart-statements RPT-N1, 미설치) | PORT: 선택·분기 현금흐름 3 개월 차분(§2.3) | 8f | D financials · R sources · S · P(financial_comparison·horizon·metric_evaluations·sleeves) |
| `governance` (governance) | 7.8 % | DART 7 엔드포인트(elestock·majorstock·tsstkAqDecsn·tsstkDpDecsn·cvbdIsDecsn·bdwtIsDecsn·piicDecsn), 3 년, 축별 실패 격리 | 내부자·5 % = `ownership.v1`(dart-ownership RPT-N5, 미설치, 종목 파일 범위) · 자사주·CB·유증 결정 = events.v1 `dart_ds005`(Python `ingest_kr_events`, 2015~) · 채권 조건 = `dilution.v1`(dart-dilution RPT-N4, 미설치) | PORT(행 모양·3 년 창) + 범위 확인(§2.5) | 84 | D OwnershipBlock·DilutionBlock · R shareholder.rs·dilution.rs · S · P(horizon·sleeves) |
| `credit_balance` (credit_balance) | 6.4 % | KIS `FHPST04760000` 30 행(결제일 기준) 매번 | `credit_balance.v1`(stock-stream `credit_balance.rs` SB-64, 같은 TR, KR 유니버스 매일, 미설치) | READY(설치 뒤) · PORT(30 행·STALE 7 일) | 8f | D · R market.rs · S |
| `evidence` | 4.5 % | 영수증 | 조립기 | — | 8f | D · S |
| `news` (news) | 3.4 % | 네이버 뉴스 검색(회사명 질의, `NAVER_CLIENT_ID`/`SECRET`) 매번 | **없음** — `desk_collect/kr_market_news.rs` 는 시장 주제 검색만, `company_news.v1` 은 US 만 | COLLECT(§2.8) | 84 | D NewsBlock · R risks.rs · S · P(semantic news) |
| `consensus` (consensus) | 1.9 % | KIS `FHKST663300C0` + `FHKST663400C0` 합집합 1 년(≤100 행), 비면 FnSpace | `consensus.v1` KR: TARGET = kis-consensus `opinions_<code>`(**663300C0 만**, provider_cache `source=kis`, 미설치) · ESTIMATE = features `kr_est`(2,719 종목) | COLLECT(663400C0 합집합) + PORT(스냅샷 규칙, §2.7) | 84 수집 · 8f 조립 | D ConsensusBlock · R earnings.rs(consensus.v1 직독) · S |
| `business_facts` (business) | 1.1 % | 550 일 안 최신 사업보고서 `document.xml` → 검증 문장 | dart-business(RPT-N8) `bizdoc_<rcept_no>`(시장 전체, II. 사업의 내용 2–4 절, 미설치) | PORT(문장 추출, §2.9) | 84 | D BusinessFacts · R business.rs · S · P(company_macro_context·horizon) |
| `technicals` (price_bars) | 0.8 % | BUILD `compute_technicals`(완료 일봉 750, KIS 수정주가) + 매물대·VA·스윙·베타 | 8f `eeb145ef5`(US 가격 구획: lake D1 view + 커널) 재사용 · 베타 = KOSPI lake 계열 / KOSDAQ `state/kosdaq_index_history.json`(1단과 같음) | PORT(KR 캘린더 `DailyAnalysisBasis`) | 8f | D · S · P(horizon·sleeves·metric_evaluations·refill_company_technicals) |
| `market_snapshot` (price_bars) | 0.6 % | KIS 현재가(+`lstn_stcn`·`cpfn`·`stck_fcam`·`pbr`) + 일봉 750(`FID_ORG_ADJ_PRC=0` 수정주가) + 분봉 1·5·15m(KIS 일자지정 + lake M1) + NXT 표시 파일 | lake D1 KR(+price_basis view) · M1/`bars_rest` 정규장 · 상장주식수 = `instrument_reference` `krx_openapi_daily` · **액면가·자본금·KIS PBR 원천 없음** | PORT(§2.2) + COLLECT 소(§5-2) | 8f | D · S · P(night_market·horizon) · Rust `night.rs` |
| `derived_metrics` (derived_metrics) | 0.6 % | 낙폭 + 우선주 괴리(우선주 KIS 현재가 1 콜) + 시총·동종 순위(밸류·업종 마스터 디스크) | 낙폭 = 1단 규칙 · 우선주 가격 = lake(우선주 자신) · 시총·순위 = `instrument_reference`(krx_openapi_daily·kis_value_master·kis_sector_master) | PORT(`build_sector_peer_standing`·우선주 짝 규칙) | 8f | D · S · P(sleeves·metric_evaluations) |
| `piotroski` (fundamentals) | 0.5 % | BUILD | `stock_analysis::piotroski` | READY | 8f | D · S · P |
| `valuation` | 0.3 % | 옛 문서에만 | 쓰지 않음 — 1단이 유일 생산자(리드 6e 10-14) | READY(None) | — | S(1단 겹침) |
| `identity` (identity) | 0.3 % | OpenDART `company.json` + KIS 업종 분류(`state/kis_sector_master.json`) + KIS 일봉 output1 시총 | `instrument_reference.v1` KR(이름·업종·보드 = kis_sector_master · issuer_code = opendart_corp_code · 상장주식수·시총 = krx_openapi_daily · 결산월 = kis_value_master) · DART 회사 개황 = provider_cache `dart/kind=company`(824 키, Python 생산자 부산물 — Rust 수집 없음) | PORT + COLLECT(회사 개황) | 84 수집 · 8f | D · R · S · P |
| `short_interest` (short) | 0.2 % | KRX 공매도 순보유잔고 원장(사람 손 CSV inbox) | **없음 — 원장 동결**(§1.3) | 결정 대기(§5-1) | — | D · R market.rs · S · P(screeners·enrich flow) |
| `supply_snapshot` (ownership) | 0.1 % | `investor_flows` 최근 실제 세션의 외국인·기관 순매수 | 같은 데이터셋 | READY(규칙 PORT) | 8f | D MarketFlowBlock · S |

### 1.2 근거 건강도 (833 문서)

| 구획 | LIVE | STALE | EMPTY | UNSUPPORTED | BROKEN | 주된 사유 |
|---|---|---|---|---|---|---|
| identity | 468 | 350 | | | 15 | STALE = KIS 업종 분류 asof ≠ 컷오프 KST 날짜 |
| business | 806 | | 12 | | 15 | DartApiError 11 |
| fundamentals | 830 | | | | 3 | |
| disclosures | 832 | | | | 1 | 828 문서 `감사의견 UNAVAILABLE`(§2.4) |
| price_bars | 486 | 316 | | | 31 | STALE = 후보 pin · 분봉 실패 45 |
| news | 833 | | | | | |
| ownership | 650 | 5 | | 177 | 1 | UNSUPPORTED = 후보 pin 경로 |
| short | 16 | 769 | | 48 | | 동결 원장(§1.3) |
| consensus | 245 | 87 | 184 | 317 | | EMPTY = KIS 의견 1 년 없음 · UNSUPPORTED = 후보 pin |
| investor_flow | 511 | 5 | | 316 | 1 | 후보 pin |
| short_flow | 517 | | | 316 | | 후보 pin · 대차 무응답 6 |
| derived_metrics | 802 | | | | 31 | 우선주 없음 761(정상) |
| governance | 832 | | | | 1 | 3 년 창에 자사주/희석 공시 없음(정상) |
| credit_balance | 505 | 9 | 2 | 316 | 1 | 후보 pin |

`missing_capabilities` 상위: `industry` 833(KR 신원은 KSIC 코드만, 업종명 안 채움) · `short` 817 · `consensus` 404 · `identity` 365 · `price_bars` 347 ·
`credit_balance` 326 · `investor_flow` 322 · `short_flow` 316 · `valuation_shares_outstanding` 313 · `ownership` 183 · `sector` 97 · `market_cap_krw` 46.

### 1.3 동결·수동 전용 캐시 (N-PORT·13F 와 같은 부류)

| 캐시 | 마지막 | 쓰는 곳 | 상태 · 처치 |
|---|---|---|---|
| `data/state/krx_supply_short/short_balance/KR_short_balance_<공표일>.json`(241 파일) | **20260902** | `short_interest` | **동결** — KRX MDC 세션 수동 CSV(`data/inbox/krx_mdc/short_balance/`), MDC 계정 폐기. 833 중 769 STALE. 대체 정본 없음(KIS/Open API 미제공, `kr_slb` 예탁원 대차·`kr_ssts` 공매도 거래량은 다른 사실). §5-1 |
| `observe/display_extended_charts/`(NXT 표시 분봉) | 생산자 실행마다 | **읽는 곳 없음**(rust·ui·Python grep) | 생산자 부산물 — Python 생산자와 함께 퇴역. NXT 분봉은 lake `bars_nxt` |
| `chart_series`·`chart_latest` KR 1m·5m·15m 고정 | 실행마다(분석당 영속 ≈560 KB, KRP:192-198) | 분봉 고정 읽는 곳 없음(US §2.2 점검: `night.rs` 는 KR 1d 포인터만) | US 와 같은 처치: 일봉 고정만, 분봉 고정 제거 |
| provider_cache `source=dart`(아래) | 10-14 | 대부분 구획 | **동결 예정** — 지금은 Python 생산자가 분석할 때만 채운다. 생산자를 내리면 회사별 목록·지배구조·구조화·회사 개황이 더 갱신되지 않는다 → §3 수집 |
| `observe/dart_analysis_cache` | — | — | 이미 provider_cache 로 옮김(`stockbot.shared.analysis_lake.cached_json`) — 디스크 파일 아님 |
| `state/kis_sector_master.json` · `kis_value_master.json` · `kospi/kosdaq_index_history.json` · `symbol_master/kr_listing_history.json` | 10-15 | identity·순위·베타·우선주 | 신선(매일). lake 밖 상태 파일이지만 1단이 이미 읽음(업종·밸류 = `instrument_reference`, KOSDAQ = 상태 파일 — lake 계열 없음) |

provider_cache `source=dart`(10-15 실측, 최신 기록 기준):

| kind | 키 | MB | 가장 오래 | 최신 | 7 일 안 기록 |
|---|---|---|---|---|---|
| financial | 22,110 | 2,507 | 08-08 | 10-14 | 287 |
| governance | 35,694 | 138.5 | 08-08 | 10-14 | 7,698 |
| disclosures | 11,500 | 102.1 | 08-08 | 10-14 | 1,099 |
| structured | 20,791 | 8.5 | 08-11 | 10-14 | 4,403 |
| business_report | 4,883 | 1.0 | 08-08 | 10-14 | 1,099 |
| business_document | 809 | 1.1 | 08-08 | 10-14 | 36 |
| company | 824 | 0.6 | 08-09 | 10-14 | 499 |
| corp_codes | 1 | 0.1 | 10-14 | 10-14 | 1 |

## 2. 구획별 결정과 규칙

### 2.1 identity
- `instrument_reference.v1` KR(as-of ≤ 컷오프의 최신, 1단 `source_order`: 이름 = kis_sector_master → kis_value_master → krx_openapi_daily, 업종·보드 =
  kis_sector_master) + DART 회사 개황(대표·법인구분·주소·설립일·홈페이지·IR·KSIC 업종코드 — DAL:84-117). 시총 = `krx_openapi_daily` market_cap
  (Python 은 KIS 일봉 output1 `hts_avls`×1억 — 같은 날 시총, 원천만 다름).
- 근거 STALE = 업종 분류 asof ≠ 컷오프 KST 날짜(Python 규칙 유지).
- 회사 개황은 Rust 수집이 없다 → COLLECT(드물게 바뀜: 분석 범위 종목 월 1 회, `company.json` 1 콜). provider_cache `kind=company` 키 그대로.
- `industry`: Python 이 한 번도 채우지 않음(833/833 missing). KSIC 코드 → 업종명 대응표가 있으면 채울 수 있다 — 이관 범위 밖, 기록만.

### 2.2 market_snapshot · technicals · derived_metrics — US §2.2 결정을 KR 에 적용
- **가격 기준(KR 이 다른 점)**: KR lake D1 = 거래소 가격(KIS MODP=0) + 1단 `price_basis` view(corporate_actions 원장의 분할·병합·무상·**유상 권리락**
  계수로 뒤로 조정, 설명 안 되는 단절에서 자름). Python 은 KIS 수정주가(`FID_ORG_ADJ_PRC=0`)였는데 KRX 수정주가 관행은 **현금배당을 조정하지 않는다**
  (가정 — §7 에서 배당락일 1 건 대조) → US 같은 "배당만큼의 차이"가 없다. 차이는 원장에 계수가 없는 사건(예: 유상증자 발행가 미기재 → 단절)에서 창이 짧아지는 것뿐. 근거 source 표기는 US 와 같게
  `lake_bars_d1_capital_adjusted` + blank_reason "가격 기준: 자본조정(분할·병합·권리락) 일봉, 배당 미조정".
- **깊이**: Python 750 봉 → lake 가 가진 만큼(KR D1 은 2010~ 이관 이력) 750 까지.
- **현재가(같은 결정)**: 컷오프 이전 lake 정규장 최신 체결(`bars_rest` → M1) → 없으면 완성 일봉 종가. LIVE 아님(REFERENCE·CLOSE). **NXT 제외**
  (`bars_nxt` 는 정규장이 아님 — lead 6e ↔ de 10-14; `night.rs` 가 NXT 를 따로 읽는다).
- **분봉 고정 제거(같은 결정)** + NXT 표시 파일(`display_extended_charts`) 제거(읽는 곳 없음). KR 분봉 승계 로직(KRP:286-447 — 저장 세션 재사용·기준 검사)도 함께 퇴역.
- **완성 봉**: `DailyAnalysisBasis` 를 KR 캘린더(`stock_data::calendar` KR 규칙)로 — 8f 의 US 이식과 같은 함수에 시장 인자.
- **베타**: KOSPI = lake `KOSPI` 계열, KOSDAQ = `state/kosdaq_index_history.json`(1단 `compute.rs` 와 같음 — 그 모듈 주석대로 lake 에 KOSDAQ 계열이 없다). 보드를 모르면 베타 없음(AS:234-262 규칙 유지 — 코스닥 종목을 코스피에 회귀시키지 않는다).
- **KR 만의 market_snapshot 칸**: `listed_shares`(+`shares_basis=COMMON_LISTED`) = `krx_openapi_daily` 상장주식수 — 정의 확인 필요(§7: 보통주만인지).
  `face_value`·`paid_in_capital_raw`·`reference_pbr` 는 lake 원천이 없다(D 만 읽음) → §5-2.
- **derived_metrics**: 낙폭 = 1단 규칙(가격 = 위 현재가). 우선주 괴리 = 우선주 자신의 lake 가격(같은 현재가 규칙, KIS 1 콜 없음), 짝 규칙(이름 + 앞 5 자리,
  KRP:209-228·1721-1739) 이식. 시총·동종 순위 = `instrument_reference` 의 시총·업종(중분류)으로 `build_sector_peer_standing` 이식 — 밸류 마스터 asof >
  컷오프면 순위를 만들지 않는 PIT 가드 유지.

### 2.3 financial_periods · piotroski
- 원천 = `fundamental_periods.v1` KR 행(1단이 provider_cache `financial_*` 와 `fnlttMultiAcnt` 로 적재). 선택 = US 와 같은 엄격 규칙(available_date < 컷오프
  날짜), 연간 3 + 분기 8.
- Python 은 같은 사업연도 형제 분기(1Q→반기→3Q)가 모이면 현금흐름을 3 개월로 차분하고, CFS 가 없으면 OFS(DAL `build_dart_fundamentals_load`). lake 행이
  같은 차분·연결구분을 담는지 첫 실행 표본으로 확인(§7) — 다르면 조립기가 아니라 1단 적재 규칙을 고친다(한 원천).
- 단위 = 원(unit=1). piotroski = `stock_analysis::piotroski`.

### 2.4 disclosures (17.9 %)
- **목록**: 시장 전체 KR 공시 목록 데이터셋이 없다. events.v1 `dart_list_poll` 은 러너 보유·후보(hot demand) 전용(운영 5 행, 10-13~), `dart_list_receipts.v1`
  은 I·B 형만 읽은 날의 영수증(미설치), dart-business 는 A001(사업보고서) 만 찾는다. → **COLLECT 제안**: `stock-filings dart-filings` → 분석 lake
  `dart_filings.v1`(market=KR/month): `list.json` 회사 코드 없이 모든 공시 유형 A–J, 매일(오늘·어제) + 첫 실행 450 일 백필(3 개월 창), 행 = rcept_no ·
  corp_code · stock_code · corp_cls · report_nm · rcept_dt · flr_nm · rm, available_at = 처음 본 순간. US 의 `sec_filings.v1`(8f) 과 같은 자리. 지금의 회사별
  provider_cache `kind=disclosures` 는 이 데이터셋으로 대체.
- **원문**: 위험도 우선 ≤12 건(표제 분류 `classify_disclosure`·`enrich_disclosure_title` → 위험 rank·접수일) — 조립기는 배치라 받지 않는다 → 같은 수집이 분석
  범위 종목의 90 일 안 상위 12 건 원문을 `filing_documents.v1` KR 에 둔다(이미 1,024 버킷, 같은 파서 판본).
- **소견**: `build_filing_findings`·`filing_analysis_lenses`·`findings_summary` 는 US §2.4 의 이식과 같은 함수 — 8f(7B `filing_assessment.rs` 옆)와 공유. KR 만의
  파서 `parse_supply_contract_html`·`parse_preliminary_earnings_html`(`dart_document_metrics.py`) + 표제 분류·섹터 포커스는 KR 이식.
- **구조화 위험**: hard event 4 종(`dfOcr`·`ctrcvsBgrq`·`bsnSp`·`dsRsOcr`)은 events.v1 `dart_ds005` 에 있다(2024–26 `bsnSp` 22 · `ctrcvsBgrq` 12 …) → READY. 감사의견
  (`accnutAdtorNmNdAdtOpinion`)은 회사별 호출 → COLLECT(사업보고서 접수 1 건당 1 회, 불변).
- **결함 기록(재현 대상 아님)**: 833 중 828 문서가 감사의견 `UNAVAILABLE`(`latest_periodic_report_not_found` — 450 일 목록에서 사업보고서를 못 찾음,
  `dart_structured_risk.py:311-326`). 이식 때 원인 확인.
- `llm_digest` 는 `filing_digests` 캐시만(지금과 같음).

### 2.5 governance
- 내부자(elestock)·5 %(majorstock) = `ownership.v1`(dart-ownership). 범위가 `--symbols-file`(관심 종목)이라 **분석 범위(아래 §4 범위) ⊇ 종목 파일**인지 확인.
- 자사주 취득·처분 결정(`tsstkAqDecsn` 112 · `tsstkDpDecsn` 82, 2024–26) · CB(`cvbdIsDecsn` 329) · 유증(`piicDecsn` 4,185) = events.v1 `dart_ds005` payload →
  `treasury_events`·`dilution_events` 행으로 이식, 3 년 창. BW(`bdwtIsDecsn`)는 2024–26 상위 30 종류 밖 — §7 확인. 채권 조건·리픽싱은 `dilution.v1`.
- 네 축 실패 격리·축별 blank_reason 규칙(KRP:1600-1655)은 "축 원천의 마지막 수신 시각"으로 바꾼다 — 조립기는 호출하지 않으므로 "조회 실패" 대신 "원천 행 없음/
  원천 정체".

### 2.6 short_flow (21.5 %) · investor_flow · supply_snapshot · credit_balance — 수급
- short_flow = `kr_ssts` + `kr_loan` 행(원문 칸 이름 `kr_ssts__<칸>`) → `ShortSaleRow`·`LoanRow` 대응(§7: 실응답 칸 대조). **깊이**: lake 는 2026-08 부터(≈2.5 개월),
  Python 창은 180 일 → §5-3.
- investor_flow·supply_snapshot = Python 이 이미 lake(`investor_flows`)를 읽는다 — 규칙(완료 30 세션, NO_TRADE, 모름 ≠ 0, STALE 사유문) 이식만.
- credit_balance = `credit_balance.v1`(같은 TR·같은 결제일 지연 표기 `basis`). 30 행 창·STALE 7 일 규칙 이식.
- 후보 pin 경로의 UNSUPPORTED 316 건이 모두 채워진다(§0).

### 2.7 consensus
- `consensus.v1` KR TARGET 행(kis-consensus) → `build_consensus_snapshot`(180 일 최근성·의견 점수·행 상한 표기) 이식, STALE = 최신 의견 90 일 초과.
- Python 은 `FHKST663400C0`(증권사별 의견)을 합집합한다 — kis-consensus 에 같은 날 1 콜 더해 합집합(COLLECT, 84).
- FnSpace 폴백: 현재 833 문서 중 사용 0 건 → 버림 제안(§5-5).
- 별도 축: KIS 컨센서스가 비면 `analyze_once` 가 네이버 리서치 PDF 발견(`report_discovery_fn`, AS:602-621)을 돈다 — 문서 밖 부수 작업이라 조립기에 넣지 않고
  기존 작업 단계로 남긴다(퇴역 범위 밖).

### 2.8 news
- **COLLECT 제안(84)**: `company_news.v1` 에 market=KR 파티션 — 네이버 뉴스 검색(회사명 = `instrument_reference` 이름, Python 은 DART `stock_name`),
  `build_naver_news_load`·`fetch_naver_news` 의 관련성 거르기·날짜 규칙 이식, 분석 범위 종목 매일, 키 = (ticker, item_key) 같은 규칙, source_id
  `naver_news_search`. Naver 클라이언트·키 이름은 `desk_collect/kr_market_news.rs` 와 같은 것(값 미출력).

### 2.9 business_facts
- 원천 = dart-business `bizdoc_<rcept_no>.business`(II. 사업의 내용 2–4). Python 은 문서 zip 전체에서 검증 문장을 뽑는다(`parse_business_document_zip`,
  `_PARSER_REVISION`) → 같은 검증 규칙을 절 텍스트 위에 이식(문장 = 원문 부분 문자열, 지어내지 않음). 근거 STALE/EMPTY 규칙 유지.

### 2.10 short_interest
- 원천 원장이 09-02 에서 멈췄다(§1.3). 조립기가 동결 원장을 읽으면 같은 옛 값이 STALE 로 영원히 남는다 → §5-1.

## 3. 새 수집 · 이식 목록 (몫 = 제안)

| 일 | 종류 | 몫 | 비고 |
|---|---|---|---|
| KR 공시 목록 `dart_filings.v1`(전 유형·매일·450 일 백필) + 원문 선별 ≤12 + 감사의견 | 수집 | 84 | US `sec_filings.v1` 짝 |
| 네이버 종목 뉴스 → `company_news.v1` market=KR | 수집 | 84 | (d) 데이터셋 확장 |
| kis-consensus 에 `FHKST663400C0` 합집합 | 수집 확장 | 84 | 같은 키·간격 |
| DART 회사 개황 `company.json`(월 1 회) | 수집 | 84 | provider_cache `kind=company` |
| `kr_status` 칸 확장(`lstn_stcn`·`cpfn`·`stck_fcam`·`pbr`) | 수집 확장(0 콜) | 84 | §5-2 결정 뒤 |
| `kr_ssts`·`kr_loan` 180 일 백필 | 수집 1 회 | 84 | §5-3 결정 뒤 |
| 표제 분류·섹터 포커스·공급계약/잠정실적 파서 | 이식 | 84 | KR 전용 |
| 사업 문장 추출 | 이식 | 84 | §2.9 |
| 지배구조 행 모양(ownership.v1 + dart_ds005) | 이식 | 84 | §2.5 |
| 우선주 발행사 연결(`issuer_links`) | 이식 | 84 | §0 |
| 공시 소견 추출 | 이식 | 8f(공유) | US §2.4 와 한 함수 |
| `DailyAnalysisBasis` KR · 매물대·VA·베타 | 이식 | 8f | eeb145ef5 위 시장 인자 |
| 수급 4 구획·consensus·derived 규칙 · 조립 | 이식 | 8f | 조립기 |

## 4. 조립기 순서 (KR)

1. 뼈대 재사용(US §4-1) + KR 구획 14 개 · 우선주 연결.
2. READY: identity(개황 없이) · financial_periods · piotroski · investor_flow · supply_snapshot · short_flow(lake 깊이) · credit_balance · governance(dart_ds005 + ownership).
3. 가격 구획(§2.2): market_snapshot · technicals · derived_metrics.
4. 84 수집이 들어오는 대로: news · consensus(663400) · disclosures(목록·원문·감사의견) · business · 회사 개황.
5. 전환: KR `company_analysis`·`analysis_requests` 작업을 Rust 로 — 범위 = 지금 작업의 범위(러너 보유·후보, 데스크 요청 30 일, 관심, KOSPI200+KOSDAQ150, 저장된
   분석 전부; `scripts/ops/data_jobs/company_analysis.py`). 그 전에는 Python 생산자가 계속 쓴다.

## 5. 리드 결정 대기

1. **short_interest**: (a) 원장 동결 뒤 컷오프는 UNSUPPORTED + 사유("KRX 공매도 순보유잔고 수집 중단 2026-09-02 — KRX MDC 계정 폐기, 대체 정본 없음"),
   그 전 컷오프의 재조립만 원장 값 / (b) KRX 수집 재개(정민님 결정). 84 권고 (a). 원장 241 파일은 보존(삭제 없음).
2. **액면가·자본금·KIS PBR**(데스크 개요만 읽음): (a) `kr_status` 칸 확장 — 같은 `FHKST01010100` 응답이라 추가 호출 0, 매일 2,767 종목 / (b) None + 사유. 84 권고 (a).
3. **short_flow 깊이**: (a) `kr_ssts`·`kr_loan` 180 일 1 회 백필(종목당 2 콜 ≈5,400 콜, 시세 키) / (b) lake 깊이 그대로 + coverage·사유. 84 권고 (a).
4. **KR 공시 목록**: 새 `dart_filings.v1`(§2.4) / events.v1 `dart_list_poll` 을 전 유형·전 종목으로 넓힘. 84 권고 새 데이터셋(러너 판단 원천과 분리 — US 와 같은 이유).
5. **FnSpace 폴백** 버림(833 문서 사용 0).
6. 몫(§3).

## 6. 옛 문서와 다른 점 (읽는 쪽 주의)

- 후보 pin 재분석 문서(316)에도 consensus·investor_flow·short_flow·credit_balance 가 찬다.
- 가격: lake D1 + 원장 조정 — KIS 수정주가와 거의 같고, 계수 없는 사건에서 창이 짧다(단절 날짜·비율이 근거에). 현재가 LIVE 없음(REFERENCE·CLOSE, NXT 제외).
- 분봉 고정·NXT 표시 파일 없음.
- short_flow 창 = lake 깊이(§5-3 전까지).
- short_interest: §5-1 (a) 면 09-02 이후 컷오프에서 UNSUPPORTED.
- 모든 원천이 available_at ≤ 컷오프 — 과거 컷오프 재조립이 정직해진다.

## 7. 처음 확인할 것(첫 실행 표본)

- `fundamental_periods.v1` KR 행 ↔ DAL `build_dart_fundamentals_load`: 분기 현금흐름 3 개월 차분 · CFS/OFS · 단위.
- `kr_ssts`·`kr_loan` 원문 칸 ↔ `ShortSaleRow`·`LoanRow` 필드(005930 실응답 대조).
- `krx_openapi_daily` 상장주식수 = 보통주만인지(`COMMON_LISTED` 표기 근거).
- dart-ownership 종목 파일 ⊇ 분석 범위.
- `dart_ds005` 의 BW(`bdwtIsDecsn`) 행 존재 · payload 에 결정 세부 칸.
- 감사의견 `UNAVAILABLE` 828 건의 원인.
- `credit_balance.v1` 설치 뒤 첫 행(결제일 지연 `basis`).
- 가격 기준: 배당락일이 낀 종목 1 건의 옛 문서(KIS 수정주가) 종가 ↔ lake D1 view 종가 — 현금배당 미조정 가정 확인(§2.2).

# us_flow/observe — 완료 시스템 설명 (U2 데이터/캘린더 + U3 스캐너 v1 · 2026-07-12)

> U2 산출: NYSE 규칙 캘린더 + KIS 해외 read-only 3TR provider + 세션 phase 배선. 검수 =
> quant-reviewer **MERGE-OK**(S0~S2 0·캘린더 규칙 2029~2039 독립 계산 반례 공격 전부 방어·latent
> 4건 중 L1 즉시 해소, L2~L4 research.md §4 귀속). verdict = `self-reviewed, no cross-model`
> (데이터/캘린더 계층 — Grok 고위험 예약 비대상). 코드가 SSOT.
> U3 산출(아래 두 번째 표): 스캐너 v1 — 유니버스(2축)→게이트→scout→후보 쓰기 + 수동 러너.

## 엔진 표

| 엔진 | 뭘 하나 | 원리·근거 | 구현 세부 | 위치 |
|---|---|---|---|---|
| **us_calendar** (커널 4호) | 임의 연도 NYSE 개장일·13:00 단축장 판정 — U1 us_session이 주입받는 캘린더의 소스(§3-b② 선결 해소) | 100% 규칙 계산(research §1 — Rule 7.2 관측 규칙·New Year's 토 미관측 특례·computus Good Friday·단축장 3조건). V2 정적 테이블(미커버 연도 = 빈 셋 → 전 평일 개장 오판)의 침묵 지뢰 제거 — 공표 캘린더 2026/2027/2028은 pin 테스트로 박제 | `us_market_holidays(year)`·`us_early_close_days(year)`(둘 다 cache)·`US_AD_HOC_CLOSURES` override(임시 휴장 — 공표 시 추가)·`UsTradingCalendar`: `is_open_day(yyyymmdd)->bool\|None`(**TradingDayCalendar Protocol 만족**·None=형식오류만)+가산 `is_early_close_day(date)`+`trading_days_between` | `trade/shared/us_calendar.py` |
| **kis_us_quote_feed** | KIS 해외 read-only 시세 3종 — 현재가 `HHDFS00000300`·일봉 `HHDFS76240000`·분봉 `HHDFS76950200` | 필드명·params 전부 공식 open-trading-api verbatim(research §2 — 원칙 A). EXCD = 시세계 정본 `NAS/NYS/AMS`(V2의 주문계 NASD류 혼용 비승계). 분봉 시각축 = xymd/xhms(현지 ET — V3 US는 ET 앵커) | `build_us_quote_client`(KR 빌더 미러 — KIS_QUOTE_* split 우선·계좌 없는 KisQuoteOnlyConfig=주문 구조 불가·**토큰 캐시 KR과 공유**=단일 발급으로 EGW00133 회피[검수 byte-identical 도출 실증])·`fetch_us_quote`(NAS→NYS→AMS 순회·honest-None)·`fetch_us_daily_bars`(shared `DailyBar` 계약 재사용·NEWEST-FIRST→오름차순·close≤0 필터)·`fetch_us_minute_bars`(단일 페이지 ≤120봉)·**`fetch_us_minute_history`**(SU-1 — probe 확정 커서 `NEXT="1"`+`KEYB`=直前 最古 −nmin분·중복 0)·**`fetch_us_daily_history`**(BYMD 커서 백필) | `us_trade/observe/providers/kis_us_quote_feed.py` |
| **us_market_clock** | "지금 phase가 뭔가·최근 완료 거래일이 언제인가" — 캘린더를 순수 세션 커널에 배선하는 glue | us_session(U1)은 의도적으로 캘린더-blind(주입식) — 이 모듈이 caller. Protocol 규약 준수: is_open_day None = 요일-only fallback(휴장 날조 금지)·가산 메서드 없는 캘린더 = 전일장 보수 가정 | `us_phase(now, calendar)`(ET date 산출→캘린더 판정→us_session_phase 위임)·`latest_completed_session(now, calendar)`(단축장 = 13:00 완료 — look-ahead 경계 검수 통과: KST 03:01 = ET 13:01 실증)·naive datetime = ValueError | `us_trade/observe/us_market_clock.py` |

재사용(신설 0): `TradingDayCalendar` Protocol·`us_session_phase`/`latest_completed_us_session`·
`DailyBar` 계약·KIS transport/auth/config/rate_limiter 전 스택. 테스트 39(캘린더 12·피드 11·clock 12·
경계 가드 기존 2 재통과) — stub은 공식 envelope verbatim 미러(원칙 D).

## 검증 (완료 게이트 증거)

- 전체 `pytest tests/` = **10165 passed·2 skipped·실패 0**(U1 재기준 대비 +35 = 신규분 일치).
- `ruff check` 전 대상 = **All checks passed**.
- KR 커널·코어 **diff 0**(검수 `git diff --stat HEAD -- trade/` 공란 실증 — 순수 additive).
- 캘린더 정확성 = pin(2025~2028 공표치) + 검수 독립 계산 2029~2039 대조(관측 특례·cross-year 12/31 포함).

## U3 엔진 표 — 스캐너 v1 (2026-07-12)

| 엔진 | 뭘 하나 | 원리·근거 | 구현 세부 | 위치 |
|---|---|---|---|---|
| **kis_us_screener** | KIS 해외 스크리닝 TR 2종 — 조건검색 `HHDFS76410000`·거래대금순위 `HHDFS76320010` | 공식 verbatim + **라이브 실측**(research §5-F): 조건검색 = 100행 가격내림 캡(필터 축), pbmn = 거래대금 top-100(유동성 주축). 단위 교차 실측(avol==tamt=USD·valx=천USD) | `fetch_us_screen`(crec/trec 절단 표면화)·`fetch_us_trade_pbmn`(NDAY=0·PRC1)·`UsScreenRow` 단위 정규화·`is_probable_fund`(ename 토큰 — SGOV 저변동 왕관 실측 차단·IVZ 오탐 1건 수용 문서화) | `us_trade/observe/providers/kis_us_screener.py` |
| ~~fetch_us_daily_bars_paged~~ → **fetch_us_daily_history** | 일봉 다페이지 백필 | **P-U2-1 probe 실측**: BYMD 자체가 커서·경계 포함(중복 1행) → date-dedupe 병합·no-progress 즉시 중단 | 스캔 경로가 yfinance 벌크로 전면 교체되며 구 함수는 은퇴(`yf_bar_provider` 주석)했고, **SU-1 온디맨드 분석**이 같은 커서 계약으로 재도입했다(750봉 목표·거래소는 1페이지 응답으로 고정) | `us_trade/observe/providers/kis_us_quote_feed.py` |
| **us_universe** | 2축 3거래소 유니버스 합집합 | pbmn 주축 ∪ 조건검색 보조(시총 유일 공급원 — mcap 정보 병합) → 펀드 제외 → 거래대금 내림차순 cut(V2 size-bias 교훈) | `UsUniverseParams` 검증·drop 전수 카운트(silent cap 0)·펀드 심볼은 조건검색 축 재유입 차단 | `us_trade/observe/us_universe.py` |
| **us_gates** | 데이터품질 + 유동성 게이트 | L3 해소(finite/positive·high≥low 전수)·**look-ahead 절단**(latest_completed 이후 봉 제거·최신 완료봉 일치 강제)·구멍 검출. 유동성 = $1 하한(상장유지 규칙)+ADV20 | 판정+사유 반환(무언 드롭 0)·하드컷 최소(soft-gate 철학 — 쓰레기/비유동만) | `us_trade/observe/us_gates.py` |
| **us_scout** | 통화중립 신호 5종 + 횡단면 결합 | 모멘텀 12-1(식 269 위험조정·skip월)·RVOL20·52w근접·저변동126·gap — **demeaned-rank 결합**(§3.6)·ordinal prior 가중(강2/중1/보조0.5 — §4 표·정밀수치 날조 금지)·**absent=중립 무벌점** | percentile(동순위 평균랭크)·SWING_BREAKOUT은 모멘텀 confluence 요구(평평계열 degenerate 차단)·votes provenance | `us_trade/observe/us_scout.py` |
| **us_intraday** (U7-a) | 일봉 shortlist의 실제 정규장 gap·momentum 증거 | 전 유니버스에 KIS 호출 금지: 일봉/유동성 통과 횡단면 상위 10종목만 최대 390개 1분봉 역페이지. 09:30 실제 시가 필수·형성 중 봉 제외·opening 15분 연속축 필수·경과시간 보정 RVOL | `GAP_FOLLOW`=actual gap≥2%+전일 고가/시가 유지, `INTRADAY_MOMENTUM`=시가 대비≥2%+projected RVOL≥2+고가 1% 이내. `eamt/evol`이 완결될 때만 VWAP 각인; 결손/오류는 무신호 fail-soft | `us_trade/observe/us_intraday.py` |
| **us_candidate_writer** | candidate.v1 계약 조립·쓰기 | KR writer 규율 2종 verbatim 승계(파일명 규약·**쓰기 직전 parse round-trip self-validate**)·PRE/INTRADAY expires = 당일 ET 20:00, CLOSE = **다음 NYSE 거래일** ET 20:00(DST·주말·휴일 안전)·`market_cap_krw` 절대 미주입(의미 오염 차단) | allowed_playbooks=()(U4 시드 소관)·run_id provenance·atomic write | `us_trade/observe/us_candidate_writer.py` |
| **us_scan + us_scan_runner** | 전 유니버스 일봉 오케스트레이터 + bounded 장중 보강 CLI | NASDAQ files 전 종목→yfinance 일봉 bulk→gate/scout→정규장만 상위 10 KIS 분봉→전략별 top-k→top 25 기록. KIS는 account-less read-only이며 전체 분봉 축 실패도 기존 일봉 후보를 보존 | `ScanRunEvidence.providers`에 yfinance/sector/KIS coverage를 분리 각인. PRE/CLOSE는 기존 일봉 byte 경로, INTRADAY만 장중 보강 | `us_trade/observe/us_scan.py`·`us_trade/infra/us_scan_runner.py` |

검증: 전체 pytest **10235 passed·2 skipped·실패 0**(+70 신규) · ruff clean · KR `trade/` diff 0 ·
라이브 read-only 스캔 스모크 → `data/us/observe/candidates/US_CLOSE_2026-07-12.json`(스키마 파서
round-trip 통과). probe 재현 수단 = `scripts/probe_kis_us_pagination.py`.

## SU-4 종목분석 정본 확장 (2026-08-05 · 코드·실데이터 검증)

| 엔진 | 구현 사실 | 정직한 경계 | 위치 |
|---|---|---|---|
| **finra_short** | FINRA Query API JSON 반월 short-interest position과 consolidated NMS RegSHO 일별 공개량을 정규화. position 비율은 producer가 SEC 주식수 분모와 기준일/basis를 함께 pin | 최신 완료일 파일의 미게시 403은 이전 거래일 공개분으로 복구하되 전부 403이면 BROKEN. RegSHO는 TRF/ADF 보고량이지 거래소 전체 공매도량이 아님 | `us_trade/observe/providers/finra_short.py` |
| **sec_form4** | issuer submissions의 acceptance timestamp를 PIT fence하고 XSL 렌더 경로가 아닌 raw ownership XML에서 **비파생 공개시장 P/S만** 투영 | award·option·tax·derivative를 매수/매도로 재분류하지 않음 | `us_trade/observe/providers/sec_form4.py` |
| **sec_schedule13** | modern structured Schedule 13D/G XML의 CUSIP·보고자·보유주식/비율·의결/처분권과 amendment chain을 정규화 | legacy unstructured filing은 값으로 추정하지 않음 | `us_trade/observe/providers/sec_schedule13.py` |
| **sec_companyfacts capital** | 실제 자사주 매입 금액/주식수와 basic↔diluted weighted-average 차이를 filing period·accession과 함께 보존 | 자사주는 authorization이 아닌 actual aggregate; 희석은 EPS 분모 proxy이지 CB·워런트·RSU 전량 잠재희석이 아님 | `us_trade/observe/providers/sec_edgar_client.py` |
| **sec_13f** | SEC 공식 분기 bulk ZIP을 SHA-256 manifest와 함께 캐시하고 CUSIP별 amendment semantics 적용 후 manager 보유를 집계 | 분기 보유 snapshot이지 일별 순매수/매매 flow가 아님. 종목별 신용잔고 공식 원장은 없어 별도 UNSUPPORTED | `us_trade/observe/providers/sec_13f.py`·`scripts/ingest_sec_13f.py` |

영향 테스트 605건과 005930/005380 경제값 무회귀 gate가 통과했다. AAPL 실호출은 Form 4 P/S 14건,
Schedule 13D/G 3건, 자사주·희석 proxy 각 8기간, 13F 2026-03-31 6,011 manager·9,359,437,941주를
durable 산출물에 남겼고 `governance/short/short_flow/institutional_ownership=LIVE`, 주문 호출 0이었다.

## SU-6a 미국 포지셔닝 α (2026-08-13 · 코드·공식 bulk·실데이터 검증)

- `scripts/ingest_sec_13f.py`는 고정 파일명을 버리고 SEC 공식 13F 데이터셋 목록에 실제 게시된 ZIP만
  종료일순으로 2개 선택한다. 각 ZIP·내부 TSV·병합 SQLite의 SHA-256을 immutable generation manifest에
  남기며 accession 중복을 제거한다. 현재 세대는 2개 ZIP 189,675,924 bytes, CUSIP 27,303개,
  보유행 4,959,803개, 중복 accession 0이다.
- 13F QoQ는 최신 두 `PERIODOFREPORT`의 amendment를 각각 재생한 뒤 **양 분기 모두 제출한 manager CIK**만
  비교한다. 직전 분기만 제출한 기관을 EXIT로, 최신 분기만 제출한 기관을 NEW로 만들지 않는다.
  현재 총보유와 비교가능 코호트 총보유·coverage·상위 증가/감소를 별도 계약으로 보존한다.
- `UpcomingEarningsEvent`는 기존 Finnhub 무료 earnings calendar를 symbol 필터·향후 120일로 조회해
  날짜/BMO·AMC·DMH/EPS·매출 예상과 관측 revision을 저장한다. 무행·실패는 값 대신 section 사유다.
- Desk의 US `가격·포지셔닝` 탭은 FINRA short pressure, 13F 분기 보유 변화, Form 4 공개시장 P/S 90일,
  Schedule 13D/G, 다음 실적을 본문 카드로 표시한다. 미국에 대응 원장이 없는 `ownership`,
  `investor_flow`, `credit_balance`의 내부 `UNSUPPORTED` 계약은 추정 합성을 막기 위해 보존하되 US
  화면의 카드·각주·증거표에서는 제거한다. KR 탭은 종전 수급·신용 렌더를 그대로 사용한다.
- 2026-08-13 AAPL 실분석: 13F `2026-03-31 vs 2025-12-31`, 현재 보유기관 6,011개,
  비교가능 제출기관 8,596개(직전 제출기관 대비 97.3279%), 비교 코호트 -207,596,028주(-2.5616%),
  다음 실적 2026-10-28 AMC. `institutional_ownership/earnings_event/FINRA/governance=LIVE`, 주문 호출 0.
  005930 실분석은 ownership/investor_flow/credit_balance 등 기존 KR 축이 모두 LIVE, 주문 호출 0이었다.

정직한 잔여 경계: 13F는 분기 보유 공시이지 매매 유량이 아니다. 종목↔CUSIP은 PIT-valid structured
Schedule 13D/G에서 단일 CUSIP을 확정한 경우만 연결하며, 정본 연결이 없으면 이름 유사매칭으로 채우지
않는다. SEC bulk에는 일중 acceptance timestamp가 없으므로 historical PIT에서 해당 filing은
`FILING_DATE` 다음 UTC 날짜부터만 사용한다. 이 보수 경계로 같은 날 나중에 제출된 공시의 시간 누출을 막는다.

## SU-7 미국 기업 리서치 7축 (2026-08-13 · 코드·공식 bulk·실데이터 검증)

- `UsResearchSnapshot`은 자본배분·공급 이벤트·segment XBRL·실적 surprise/주가반응·FTD·섹터
  공식 API·N-PORT의 7개 component를 고정 순서로 저장한다. 각 LIVE/STALE component revision과
  composite revision은 `SourceEvidence(section="us_research")`에 함께 pin되며, 옛 저장본은 additive
  optional 필드로 파싱된다.
- SEC FTD 최신 24개 반월 ZIP을 스트리밍한 현재 세대는 **1,367,184행**, 원본 **31,321,250 bytes**,
  SQLite **209,838,080 bytes**, content generation `ftd_5761e6893ef1bb609cd3f138`이다. settlement
  day의 값은 누적 미결제 잔고이며 신규 실패량·공매 원인·불법 공매 증거로 재분류하지 않는다.
- SEC 2026 Q2 N-PORT ZIP **440,699,889 bytes**를 풀지 않고 5개 관계 TSV만 스트리밍했다. 현재
  SQLite는 **1,419,837,440 bytes**이고 holdings 5,347,869행·identifiers 6,749,116행이다. 완료
  publication month와 series별 최신 amendment를 고른 뒤 CUSIP exact를 우선하며, 등록펀드 월말 보유를
  기관 순매수로 표현하지 않는다. 이전 parser generation도 immutable 감사본으로 보존돼 전체 디렉터리는
  약 3.19GB다.
- AAPL 실분석 `analysis_de5c6e012731c491984c5c84`는 적용 가능한 6축이 LIVE다: 자본품질 8기간,
  Form 144 등 공급 이벤트 18건, product/geography segment XBRL 40건, 실적 이력 1건, FTD 24일,
  N-PORT 상위 보유 20건. Apple에 비적용인 섹터 API 축은 값 없는 카드로 렌더하지 않는다.
- PFE 실분석 `analysis_df6d92d2a6f58521e401aae1`은 섹터 축도 LIVE이며 openFDA 19건과
  ClinicalTrials.gov 책임 스폰서 exact 11건을 저장했다. 거래소 종목명의 `Common Stock`·`Class A`·
  `Ordinary/ADS` 증권 접미사는 회사명 비교 전에만 제거한다. Lockheed Martin 표본은 USAspending
  recipient exact 연방 계약 20건을 반환했다.
- Desk는 US 전용 `심층 데이터` 탭에서 값 있는 component만 responsive card로 표시하고 source link,
  cadence, as-of, 단위, 해석 주의를 함께 보여준다. LLM 사실 시트는 47KB 계약 안에서 7축 상태와 축별
  대표행을 모두 유지하며 AAPL 실측 **46,813 bytes**였다. N-PORT·FTD 오독 금지는 시스템 프롬프트에도
  동일하게 고정했다.
- 두 bulk 적재기는 공식 파일명이 로컬에 있으면 재다운로드하지 않고 해시 검증과 기존 immutable
  generation을 재사용한다. SEC가 같은 이름으로 정정 게시한 경우에만 `--force-download`를 사용한다.
  Stock Desk worker의 별도 daemon이 UTC 날짜당 1회 실행하고 성공일을 원자적 매니페스트에 보존한다.
  실패 시 날짜를 완료 처리하지 않고 매시간 재시도한다. 따라서 느린 다운로드·색인은 분석 job과
  시세 폴을 막지 않는다.

Grok 검수는 xAI API 키 부재와 연결된 Chrome/브라우저 세션 부재로 아직 실행되지 않았다. 코드·테스트·
원천 검증은 완료했지만 이 외부 검수 항목만 대표님 브라우저 연결 후 별도 완료해야 한다.

## SU-3b 공시·사업·USD 동종 문맥 (2026-08-05 · 코드·실데이터 검증)

- `sec_submissions.py`가 acceptance-time PIT fence, accession archive URL, form/items를 한 번 파싱해
  Form 4·Schedule 13D/G·공시·latest 10-K 탐색에 공유된다.
- `sec_company_filing.py`는 10-K 목차의 Item 1을 버리고 본문 Item 1→Item 1A 전 구간에서 균등 발췌한다.
  8-K는 `sec_8k_items.py`의 32개 Item 레지스트리로 분류하고 primary document·첨부에서 Item별 최장
  본문을 분리한다. metadata Item과 BODY finding은 `evidence_basis`로 구분하며 미등록 Item도 노출한다.
  화면에는 원문 근거와 SEC 링크를 표시하고 입력에 없는 수치·방향을 만들지 않는다.
- NASDAQ screener 캐시의 동일 industry에서 양수 USD 시총만 순위화한다. 이는 `CAP_ONLY` 문맥이며
  E/P·ROE·S/P 등 캐시에 없는 비교값은 표시하지 않는다.
- AAPL `analysis_9ac6d105e684864fec35c33d`: business/disclosures LIVE, 공시 20건, Item 1 발췌 4건,
  동일 산업 시총 1/11, 주문 호출 0. 이전 수급 축도 LIVE를 유지했다. 의도적 UNSUPPORTED는 미국 공개
  종목별 등가 원장이 없는 일별 투자자 flow와 신용잔고다.
- 전체 검증: 14,587 tests collected 중 14,585 passed·2 skipped, ruff/diff/aibrain green. 데스크
  PID 72491→5824 재기동 후 세 HTTP endpoint 200, code stale=false, AAPL analysis ID parity, runner off.

## 자동 PRE/INTRADAY/CLOSE 스캔 운영 배선 (2026-08-06, U7-a 2026-08-27)

- 데스크 분석 워커가 ET `PRE`, 정규장 10:00 이후 `INTRADAY`, `AFTER/CLOSED` catch-up 슬롯을 판정해 기존
  `us_trade.infra.us_scan_runner`를 별도 daemon에서 실행한다. 유효 후보와 done marker가 함께 있으면
  중복 실행하지 않고, marker가 있어도 후보가 만료됐으면 재생성한다.
- `INTRADAY`는 하루 1회 marker를 쓰며 시가봉까지 KIS pagination한다. 현재 세션 실산출 검증은
  코드 재시작 승인이 아직 없어 미실행이고, offline provider-injection·worker-slot 회귀만 통과했다.
- 최초 실가동에서 CLOSE 후보도 당일 20:00 ET에 만료되어 생성 직후 `expired=true`가 되는 결함을
  확인했다. CLOSE 만료를 다음 NYSE 거래일 20:00 ET로 분리하고 금요일→월요일·독립기념일 휴장·만료
  marker 복구 테스트로 고정했다.
- 실제 복구 스캔은 6,164종목 중 6,160종목 봉을 받았고 quality 5,933·liquidity 2,570·typed 1,175·
  최종 25종목을 기록했다(`run_id=0055d07b2512`). 무료 yfinance 원천의 stale 196종목·누락 4종목 때문에
  품질은 `WARN`이며, 후보 API는 `available=true`, `expired=false`, 만료는
  `2026-08-06T20:00:00-04:00`로 확인했다.

## 잔여/미해결

- research.md §4: **P-U2-1 ✅**(U3 실측 해소 — 일봉 BYMD 커서·분봉 NEXT/KEYB ET축 정답지)·
  **P-U2-2 ✅**(실측 관측 — 완전 합산 아닌 정황·보수적 합산 가정 유지)·**P-U2-3**(임시 휴장 감지 →
  U5 무인 방어 + 연 1회 캘린더 대조)·L3/L4(일봉) ✅ U3 해소·L2(Protocol 서명 pin) = Protocol 확장 시.
- research.md §6: **P-U3-3 ✅**(USD 시총 스키마 additive 확장)·**P-U3-4 ✅**(1분 pagination 1회 →
  1·5·15분 immutable ChartSeries + exact API)·**P-U3-5**(펀드 휴리스틱 잔여 커버리지 → 마스터파일 통합·U4 하드닝)·**P-U3-6**(장중 phase
  스캔 실관측 → 평일 재가동).
- KIS 실키 라이브 스모크(현재가 1콜)는 평일 재가동 절차에 포함 — U3에서 스크리닝/일봉/스캔 풀 경로는
  주말 라이브 실측 완료(직전 세션 데이터 기준·장중 거동은 P-U3-6).
# 데스크 실시간 차트 소비 경로 (2026-08-06)

- 활성 분석 종목 마커 → `scripts/ops/stock_analysis_worker.py`의 별도 daemon thread
- KIS `HDFSCNT0`(미국 0분지연 무료) → `kis_live_chart_stream.parse_kis_trade_frame`
- 공통 `LiveChartBook`이 ET 정규장·중복·역순·부분봉·신선도를 검증하고
  `data/state/live_chart_bars.json`에 atomic 저장
- keyless dashboard `/api/stock/chart/live` → Lightweight Charts `series.update()`

2026-08-06 AAPL 정규장 bounded probe에서 `SUBSCRIBE SUCCESS` 및 `kis_ws` LIVE 부분 1분봉 저장을
확인했다. wire row는 공식 25컬럼 앞에 `DNASAAPL` 구독키가 붙은 **26필드**였으며 이 실측 계약을
테스트로 고정했다. 이 피드는 통합 SIP 정본이 아니므로 거래량 기반 신호의 유료 SIP 대체 판단은
`scripts/probe_kis_live_chart_quality.py`로 여러 세션을 측정한 뒤에만 한다.

과거봉은 별도 정본이다. 2026-08-06 AAPL 실분석에서 KIS NMIN=1 원천을 한 번 페이징해 1m 1,920봉,
5m 385봉, 15m 129봉을 저장했고 `MarketSnapshot.intraday_bar_revisions`와 evidence member가 세 id를
모두 pin했다. compact surface는 15분만 초기 내장하고 1·5분은 exact id 요청 때 저장소에서 읽는다.

# us_flow/observe — 자료조사 (U2 데이터/캘린더 · U3 스캐너 v1)

> 2026-07-12. 전역 `us_flow/research.md` 상속(§7 KIS 해외 API) — 여기는 observe 계층 확정 사실만.
> 외부 = 1차출처(nyse.com·SEC Federal Register·koreainvestment/open-trading-api 원문) ·
> 내부 = researcher 실사(file:line). 확신도 미달 항목은 §4 probe로 분리(사실로 박지 않음).
> §1~§4 = U2 · §5~§6 = U3(스캐너 v1) 가산.

## §1. NYSE 캘린더 — 규칙 기반 구현 가능 판정 (외부 1차출처)

- **관측 규칙 SSOT = NYSE Rule 7.2**(SEC Federal Register FR-2021-21740 verbatim): 고정일 휴일이
  **토요일 → 전 금요일 휴장 · 일요일 → 다음 월요일 휴장**. 예외 = "unusual business conditions"
  (월말/연말 회계) — 실무상 **New Year's(1/1)가 토요일인 해만 미관측**(nyse.com 2028 각주 verbatim
  "no New Year's Day holiday is observed" + 2000·2005·2011·2022 선례 4건 일치).
- **10개 정기 휴일**: New Year's(1/1)·MLK(1월 3째 월)·Washington's Birthday(2월 3째 월)·Good Friday
  (부활절−2일)·Memorial(5월 마지막 월)·Juneteenth(6/19)·Independence(7/4)·Labor(9월 1째 월)·
  Thanksgiving(11월 4째 목)·Christmas(12/25). 고정일 4종(1/1·6/19·7/4·12/25)만 관측 규칙 적용.
- **Good Friday = 결정적 계산 가능**: 서방 그레고리력 부활절 computus(Meeus/Jones/Butcher) −2일.
  검증 3/3: 2026 부활절 4/5→GF 4/3 · 2027 3/28→3/26 · 2028 4/16→4/14 = nyse.com 공표값 일치.
- **단축장(13:00 ET 마감) 3조건**(성문 아님 — 다년 실증 귀납·확신도 높음):
  ①Black Friday(추수감사절 다음 금) = **매년 무조건** ②7/3 = **7/3이 월~목 평일일 때만**(7/4=토면
  7/3 자체가 관측 휴장·7/4=일이면 7/2는 정규 전일장[2021 실증]) ③12/24 = **12/24가 월~목일 때만**
  (12/24=금이면 12/25 토 관측으로 12/24 휴장·12/24=토/일이면 없음[2022 실물 캘린더 확인]).
- **2026/2027/2028 확정치**(nyse.com + ICE 보도자료 교차): 2026 휴장 10일(7/3 포함)·단축장
  11/27·12/24 — 2027 휴장 10일(12/24 포함)·단축장 **11/26만** — 2028 휴장 9일(1/1 토 미관측)·단축장
  7/3·11/24. **V2 정적 테이블(`STOCKBOT_V2/utils/market_calendar.py:75-113`)과 전 항목 일치**
  (독립 2소스 교차 통과).
- **규칙 불가 항목 = 임시 휴장**(National Days of Mourning·재해 — 예: 2025-01-09 카터 장례,
  2012 Sandy 2일): 정적 override 테이블 + 연 1회 nyse.com 공표 캘린더 대조가 유일한 방어.

## §2. KIS 해외 read-only TR 3종 (open-trading-api 공식 샘플 verbatim — 2026-07-12 재확정)

| TR | 경로 | 요청 params | 응답 (파싱 대상) |
|---|---|---|---|
| **현재가 `HHDFS00000300`** | `/uapi/overseas-price/v1/quotations/price` | AUTH(빈값)·EXCD·SYMB | `output` 11필드: rsym·zdiv(소수점자리수)·base(전일종가)·pvol·last(현재가)·sign·diff·rate·tvol·tamt·ordy — probe ③ 실측(2026-07-06 3/3·마감 시 last-close)과 정합 |
| **일봉 `HHDFS76240000`** | `…/quotations/dailyprice` | AUTH·EXCD·SYMB·GUBN(0=일)·BYMD(기준일)·MODP(1=수정주가)·KEYB | `output2[]`(NEWEST-FIRST): xymd(일자)·open·high·low·clos·tvol·tamt(+pbid/pask 등) — V2 프로덕션 파싱(`kis_api.py:583-680`)과 동일 형상 |
| **분봉 `HHDFS76950200`** | `…/quotations/inquire-time-itemchartprice` | AUTH·EXCD·SYMB·NMIN·PINC(**전일포함여부** 0당일/1전일포함 — V2 주석 "현재가포함"은 오독·공식이 정본)·NEXT·NREC(최대 120)·FILL·KEYB(YYYYMMDDHHMMSS 커서) | `output1`: stim/etim(현지 장시작/종료)·next·more·nrec / `output2[]`: xymd·xhms(**현지=ET**)·kymd·khms(KST)·open·high·low·last(종가)·evol(체결량)·eamt |

- **EXCD(시세계) = `NAS`/`NYS`/`AMS`** — 공식 샘플 3종 전부 동일 열거. **V2의 `NASD/NYSE/AMEX`는
  주문계 코드 혼용**(프로덕션 작동은 실증됐으나 비정본 — V3는 정본 채택). probe ③도 NAS/NYS 사용.
- **분봉 시각 축**: xymd/xhms(현지 ET) vs kymd/khms(KST) 동시 제공 — V3 US는 ET 앵커(us_session)이므로
  **xymd/xhms 정본** 채택(V2는 kymd/khms 사용 — KST 봇 시계였기 때문).
- 인증·전송·rate-limit = KIS 국내와 동일 스택(아래 §3-C).

## §3. 내부 지형 (researcher 실사 — 재사용/신설 판정)

- **A. V2 캘린더 = 데이터만 재사용, 코드는 신설**: V2 `market_calendar.py`는 정적 frozenset
  (2026/2027만)·**미커버 연도 = 빈 셋 → 전 평일 개장 오판(침묵 지뢰)**. V3는 규칙 계산(§1)으로
  이 지뢰를 제거하고 V2 값은 pin 테스트 대조군으로만 쓴다.
- **B. Protocol·세션 커널 전부 재사용**: `TradingDayCalendar.is_open_day(yyyymmdd)->bool|None`
  (`trade/shared/market_session.py:36-44` — None=모름→요일 fallback 규약)·`us_session_phase(now,*,
  is_trading_day,early_close)`·`latest_completed_us_session(now,trading_days,*,early_close_days)`
  (`trade/shared/us_session.py:62·86`). **early_close 소스 공백(§3-b② 선결)** = US 캘린더 provider가
  `is_early_close_day(date)`를 Protocol **가산 메서드**로 노출해 해소(Protocol 자체는 무변경).
- **C. KIS 스택 재사용**: `KisReadOnlyClient.query(*, tr_id, path, params)`(client.py:73) seam이
  TR-agnostic — 해외 경로 구조적 통과. `KisQuoteOnlyConfig`(계좌 필드 없음=주문 구조 불가)·
  `from_trader_quote_settings`(KIS_QUOTE_* split 우선)→`from_quote_settings` fallback·
  `KisTokenManager`(디스크 토큰 캐시)·`KisRateLimiter` 전부 재사용. **신설 = US provider 모듈만**
  (TR 상수·params 빌더·파서). KR `build_quote_client`(trade/observe — KR 코어)는 경계상 import 불가
  → us_trade 쪽 **미러 빌더**(동일 shared 프리미티브 조립).
- **D. `DailyBar` 계약 재사용**: `trade/shared/contracts/daily_bar.py` — generic OHLCV
  (date=YYYYMMDD 거래소-로컬·"오늘 partial 봉 포함 가능" 소비자 책임 규약 그대로 승계).
  분봉은 KR `MinuteBar`가 trade/observe(KR 코어) 소속이라 재사용 불가 → US 전용 record 신설.
- **E. TraderEnvGuard 충돌 없음**(본문 직접 확인 env_loader.py:256-286): KIS_ENV/BASE_URL/
  ENABLE_TRADING만 검사 — US 프로세스 재사용 가능(plan §2 전제 성립).
- **F. 테스트 관행**: transport 레벨 = `httpx.MockTransport` 라우터(test_kis_client.py:22-48) ·
  client-소비 레벨 = duck-type `_StubClient`(test_holiday_calendar.py:34-45 — probe 실측 envelope
  충실 모사). US도 동일 2패턴.

## §4. probe 잔여 (미확인 — 설계에 사실로 박지 않은 것)

| # | 항목 | 왜 열림 | 닫힘 |
|---|---|---|---|
| P-U2-1 | ~~분봉 KEYB 커서 semantics~~ | ✅ **U3 실측 해소(2026-07-12·§5-C)** — 일봉 = BYMD 커서(경계 포함)·분봉 = NEXT="1"+KEYB(ET축·最古봉−nmin) | 해소 |
| P-U2-2 | ~~해외 rate-limit 합산 여부~~ | ✅ **U3 실측 관측(2026-07-12·§5-D)** — 완전 합산 아닌 정황·설계는 보수적 합산 가정 유지 | 해소(보수 설계) |
| P-U2-3 | 임시 휴장(mourning) 실시간 감지 | 규칙 불가(§1) — override 테이블은 사후 수동 | U5 심야 무인 방어(plan §6-5)의 "데이터 무수신 = 보수 처리" 게이트가 흡수 + 연 1회 캘린더 대조 |

### 검수 latent (quant-reviewer 2026-07-12 MERGE-OK — 전부 S3·귀속 확정)

| # | latent | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| L1 | ~~분봉 "completed" 워딩 과claim~~ | ✅ 즉시 정직화(UsMinuteBar docstring에 DailyBar 동형 partial caveat) | 해소 |
| L2 | `is_early_close_day` duck-check 서명 미강제 — 미래 2번째 US 캘린더 구현체가 다른 서명으로 동명 메서드 노출 시 오작동 | 2번째 구현체 등장 시 Protocol 확장(또는 서명 pin 테스트) — 현재 단일 구현체라 무해 | Protocol 확장 결정 시점 |
| L3 | ~~일/분봉 파서가 close≤0만 필터~~ | ✅ **U3 해소** — us_gates 데이터품질 게이트가 bars finite/positive·high≥low 전수 검증 소비 | 해소(U3) |
| L4 | ~~분봉 dedupe 부재~~ | ✅ **U3 해소(일봉)** — `fetch_us_daily_bars_paged`가 date-dedupe 병합(BYMD 경계 포함 실측 반영). 분봉 pagination 병합기는 U4(shadow 체결 모델링)에서 동일 규약으로 | 일봉 해소·분봉 U4 |

주: 구 probe ②(현재가 TR 정본)·③(국내 appkey 해외 도달) = **해소**(§2 — 2026-07-06 실측 + 공식 원문).

## §5. U3 자료조사 — 스캐너 v1 (2026-07-12 · 2트랙 + probe 실측)

### A. KIS 해외 스크리닝 TR (외부 — open-trading-api 원문 verbatim)

- **조건검색 `HHDFS76410000`** `/uapi/overseas-price/v1/quotations/inquire-search` = **유니버스 축 정본**.
  요청 = EXCD + 필터 8종 × 3필드 세트(`CO_YN_*` 사용시 "1" / `CO_ST_*` / `CO_EN_*`): PRICECUR(현재가·
  각국통화)·RATE(등락률 %)·**VALX(시가총액·단위 천)**·SHAR(발행주식·천)·VOLUME(거래량·주)·**AMT(거래대금·
  단위 천)**·EPS·PER + AUTH ""·KEYB "". 응답 output2[] = `symb·last·shar·valx·plow·phigh·popen·tvol·
  rate·diff·sign·avol(거래대금)·eps·per·rank·e_ordyn` / output1 = `zdiv·stat·crec(현재조회종목수)·
  trec(전체종목수)·nrec`. **crec<trec = 서버측 절단** → 스캐너는 로그로 표면화(silent cap 금지).
- **순위 TR 9종**(`/uapi/overseas-stock/v1/ranking/*`) 실존 확인: 가격급등락 76260000·거래량급증
  76270000·상승/하락률 76290000·신고/신저가 76300000·거래량순위 76310010·**거래대금순위 76320010**·
  거래증가율 76330000·회전율 76340000·시가총액 76350100. 공통 params = EXCD·NDAY(0당일~9=1년)·
  VOL_RANG(0전체~6=1000만주)·KEYB·AUTH(+일부 PRC1/PRC2·MINX·GUBN). ~~v1은 조건검색 단독~~ →
  **라이브 실측(§5-F)으로 뒤집힘: 거래대금순위 76320010이 유니버스 주축**(조건검색은 100행
  가격내림 캡이라 유동성 소스 불가 — 보조 필터 축으로만).
- ⚠️ 포털 파라미터 테이블은 SPA라 미확인 — 스펙은 저장소 샘플 원문 기준. 필드명은 U2 확정치와 교차
  일치했으나 **첫 라이브 응답으로 실측 재확인**(runner 스모크·평일).

### B. 유니버스 설계 판정 (V2 대조)

V2 `build_us_universe`(universe_builder.py:81) = yfinance screen 7종 + Finnhub mcap + 정적 지수 —
**비승계**(yfinance 비공식 스크레이핑·Finnhub 키 미발급). V3 v1 = **KIS 조건검색 NAS/NYS/AMS 3콜
합집합**(가격·시총·거래대금 서버측 필터) → 거래대금 내림차순 → target cut. V2에서 승계하는 prior =
**페니 컷 mcap ≥ $300M**(V2 실측 운용치)·mcap 내림차순 컷(size-bias 차단 교훈).

### C. probe 실측 — 이력봉 pagination (P-U2-1 해소 · scripts/probe_kis_us_pagination.py 2026-07-12)

- **일봉 `HHDFS76240000`**: 현행 공식 샘플에 KEYB 파라미터 자체가 없음(외부 조사 — 6 params 전수).
  **BYMD가 곧 커서**: page1(BYMD="")=100행, page2(BYMD=最古일자)=직전 100행·**경계 포함(중복 정확히
  1행 = 커서 일자)** → 병합은 date-dedupe. AAPL 실측 2페이지 = 20250924..20260710 연속.
- **분봉 `HHDFS76950200`**: 공식 legacy(get_ovsstk_chart_price.py) 정답지 실측 확인 —
  `NEXT="1"` + `PINC="1"` + `KEYB = 이전 페이지 最古봉의 xymd+xhms(ET축) − nmin분` → 직전 120행·중복 0.
  반례 실측: KEYB=最古봉 시각 그대로 = 그 봉 포함(중복 1) · NEXT="" = 커서 무시하고 최신 페이지 재반환 ·
  KST축 커서 = 오배치 페이지(채택 금지). **커서 축 = ET(xymd/xhms) 확정** — U2 ET-anchor 결정과 정합.
- 분봉 output1 실측: stim=040000·etim=200000(04:00~20:00 ET 프리+정규+애프터 전체가 한 축)·next·more.

### D. probe 실측 — rate-limit (P-U2-2 관측)

동일 앱키·재시도 0·로컬 캡 해제 버스트(2026-07-12 일요일·gateway 거동): US-only 30콜 @32.7/s →
7건 EGW00201 거절(통과 ≈23/0.92s) · KR/US 교차 30콜 @50.1/s → 3건 거절(통과 27/0.60s).
**판정: 교차 버스트가 US-only보다 덜 조여짐 = 시장별 완전 합산 카운트는 아닌 정황.** 단 단일 실측·
주말 게이트웨이라 단정하지 않고 **설계는 보수적 합산 가정 유지**: US 스캐너도 `KIS_CALLS_PER_SEC`
로컬 페이싱(기본 20/s 이하)을 그대로 쓰고, KR/US 세션 시간 직교(운영상 동시 버스트 없음)가 2차 방어.

### E. 내부 지형 판정 (researcher 실사 — 재사용/신설 경계)

- **경계 SSOT** = `tests/unit/test_us_layer_boundary.py:24-39`: us_trade는 `trade.shared`만 허용 —
  KR 퍼널 로직(trade.observe/trade.strategy 전부)은 소속이 FORBIDDEN → **미러 신설 불가피**.
- **재사용(그대로)**: `candidate_schema`(market="US" 기지원·`market_cap_krw` optional → US는 omit)·
  `strategy_catalog`(shared)·`atomic_json.write_json`·`provenance`(new_run_id·git_sha·hostname)·
  `market_trading_date("US")`(YYYY-MM-DD ET)·KIS 스택 전부·`us_trade/paths.py` 루트 상수.
- **미러 신설**(로직은 통화중립·소속만 금지): 유니버스(KR krx_universe 대응)·품질/유동성 게이트
  (data_quality_gate·universe_filter 대응 — KR 임계는 KRW-baked라 USD 임계 신설)·scout(run_scout 대응)·
  랭킹 결합(candidate_ranker는 KR 결합 심해 v1 축소 신설)·writer(KR writer는 learn/levels 결합 —
  얇은 조립 신설·파일명 `{market}_{scan_mode}_{trading_date}.json`·쓰기 직전 parse_candidate_file
  round-trip self-validate 패턴 승계).
- **의미 오염 차단**: KR `BarData.market_cap_krw`(required·scanner_models.py:23)에 USD 주입 금지 —
  US 퍼널은 **자체 row 타입**(UsUniverseRow 등)으로 관통, 최종 산출만 candidate 계약으로 수렴.
  CandidateItem의 USD 시총 필드는 부재 → **v1은 omit**(트레이더 tier "unknown" 보수 폴백)·추가는
  스키마 additive 확장 결정 시(§6 latent).

### F. 라이브 실측 (2026-07-12 read-only — 스크리닝 TR 3건 + 풀 스캔 스모크 2회)

- **조건검색 = 서버 ~100행 캡·가격 내림차순 정렬 실측**(crec=100 vs trec=1191/1347/626) →
  "top by liquidity" 소스로 사용 불가 판정 → **유니버스 재설계: 거래대금순위(HHDFS76320010) =
  주축**(top ~100/거래소·rank 정렬·NDAY=0 당일·PRC1 가격필터 — 실측 rows verbatim 파싱 확인),
  조건검색 = 보조 필터 축(시총 정보 유일 공급원). (P-U3-1 해소)
- **단위 교차 실측 확정**: 조건검색 `avol` == pbmn `tamt`(동일 심볼 SNDK 동일값) = **plain USD** ·
  `valx` = **천 USD**(FCNCA $22.1B 정합). (P-U3-2 해소 — turnover_usd/market_cap_usd로 정규화)
- **펀드/ETP 오염 실측**: 1차 스캔 상위가 ETF 도배(SGOV[T-bill ETF]가 저변동 랭크 100으로 종합 1위 —
  저변동 팩터의 계통 편향). → ename 토큰 휴리스틱 제외(기본 on·`US_SCAN_EXCLUDE_FUNDS`) —
  토큰은 실측 ename에서 채택(INVESCO/VANECK/FUND/FD/"EXCHANGE TRADED" 등)·bare TRUST 미포함
  (Northern Trust 은행 오탐)·**수용 오탐 1건 = IVZ**(자산운용사 본주). 재스캔 상위 25 = 전부 개별주.
- 풀 스캔 스모크: universe 390(pbmn 3축 + 조건검색 보강 − 펀드 115) → deep 150 → quality 148
  (short_history 2 = 신규상장) → typed 65 → 후보 25 기록·스키마 round-trip 통과·~110s(20/s 페이싱).

## §6. U3 열린 항목 (사실로 박지 않은 것)

| # | 항목 | 닫힘 |
|---|---|---|
| P-U3-1 | ~~조건검색 응답 규모/정렬~~ | ✅ 해소(§5-F — 100행 캡·가격내림 실측·pbmn 주축 재설계) |
| P-U3-2 | ~~avol/valx 응답 단위~~ | ✅ 해소(§5-F — 교차 실측: USD·천 USD) |
| P-U3-3 | CandidateItem에 USD 시총 필드 부재(omit 운용) | 스키마 additive 확장(market_cap_usd) — U4 sleeve/사이징이 실소비할 때 |
| P-U3-4 | 분봉 pagination 병합기(정답지 §5-C 확정·구현은 미배선) | U4 shadow 체결 모델링에서 date+time dedupe로 |
| P-U3-5 | 펀드/ETP 휴리스틱 잔여 커버리지(조건검색 축 ename 부재·미등재 발행사 토큰·SPAC/워런트 미분류) | KIS 해외 마스터파일(종목유형) 통합 — U4 유니버스 하드닝. 당장은 drop 카운트 관측(`universe_fund_etp`)으로 감시 |
| P-U3-6 | 장중(정규장) 스캔 거동 — 주말 스모크는 CLOSED phase·직전 세션 데이터 기준. **스크리닝 TR 2종 verbatim의 재확인도 여기 흡수**(검수 uncertain — 라이브 재현 수단 = `scripts/probe_kis_us_pagination.py`+이 세션 실측·평일 첫 스모크가 재확정) | 평일 재가동 절차에서 PRE/REGULAR phase 실관측(발화율과 함께) |

### 검수 latent — U3 (quant-reviewer 2026-07-12 MERGE-OK·S0~S2 0 — 전부 S3·귀속 확정)

| # | latent | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| U3-L1 | gap_pct as-of 불일치 — momentum/rvol/52w는 완료봉 기준인데 gap은 스캔시점 스냅샷(REGULAR phase 시 장중 partial). 스캐너엔 의도된 as-of이나 **학습 계층이 event 점수를 "종가 신호"로 소비하면 측정 오염** | us_flow/learn 설계 시 gap 축을 별도 as-of로 층화(신호별 as-of 스탬프) | U-learn 설계 |
| U3-L2 | ~~excd="?" 정크 핀 → 심볼 통째 드롭~~ | ✅ **즉시 해소** — 미상 venue는 NAS→NYS→AMS 재스캔 폴백 + pin 테스트(`test_unknown_venue_falls_back_to_exchange_scan`) | 해소 |
| U3-L3 | `_merge` 재조립 시 ename 소실(빈 문자열) — 펀드 필터는 _merge 이전이라 현재 무해 | ename 소비 하류(표시/분류) 등장 시 재조립에 필드 전달 | U4 진입 어댑터 |
| U3-L4 | 중립 50 vs 증거-없음 구분 불가(intraday/swing 점수) — KR family 규약 동형·신규 결함 아님 | 스코어 임계 소비 설계 시 signal-presence 마커 동반 검토 | U4 랭킹 소비 |

# us_flow — 자료조사 근거 (2026-07-05)

> 미장 독립 시스템 설계의 사실 기반. 2트랙 조사: ①V2/V2_1 내부 자산 인벤토리(실코드 file:line)
> ②외부 사실조사(공식 1차 소스 우선·2출처 검증). 설계 골격 = `flow/system_flow_map.md §9`,
> stage 계약 = `us_flow/plan.md`. 미검증 항목은 §4 probe 목록으로 — **설계에 사실로 박지 않는다**.

---

## §1. 브로커·API 사실 (외부 조사 — 공식 1차 소스)

### KIS 해외주식 API (1순위 채택)
- **주문 TR**: 미국 매수 `TTTT1002U` / 매도 `TTTT1006U` · **모의투자 `VTTT1002U`/`VTTT1006U` 실존**
  (해외주식 모의투자 지원). 정정취소·예약주문·미체결·잔고·체결내역 전 세트 존재.
- **✅ 공식 재확정(2026-07-06 · open-trading-api 원문 인용 조사)**: 위 매도 TR 정합 — **V2 실코드의
  `VTTT1001U` 는 오류 판정**(공식 order.py 주석 "미국 매도 [모의투자] VTTT1006U"·US 코드에 1001U 부재).
  V2 kis.py 를 참조할 때 이 TR 은 승계 금지. 추가 확정: **시세 REST `HHDFS00000300`**(실전·모의 공통 —
  `/uapi/overseas-price/v1/quotations/price`) · 체결내역 `TTTS3035R`/모의 `VTTS3035R` · 잔고
  `TTTS3012R`/모의 `VTTS3012R` · **rate limit = 실전 20건/초·모의 2건/초**(공식 kis_auth.py _smartSleep
  0.05/0.5 — 계좌 단위 단일 유량·초과 EGW00201) · **주간거래(daytime) 매수 `TTTS6036U`/매도 `TTTS6037U`
  = 지정가 only·모의 V-variant 없음(모의 미지원)** · 프리/애프터 전용 독립 TR 은 공식 코드 미발견
  (ORD_DVSN 확장세션 코드 원문 미확인 = 잔여 probe ①). 해외 모의 = 모의계좌 리그 구분에서 '해외주식'
  선택 필요(계좌 준비 = probe ①② 선결).
- **✅ probe ③ 도달성 실측(2026-07-06 10:5x KST·미장 마감 상태)**: 현 read-only 앱키(discord env)로
  `HHDFS00000300` 3/3 정상 응답(rt_cd=0·NAS AAPL/NVDA·NYS KO·output 11필드 last/base/tvol/…·마감
  last-close 값). 한도 스트레스는 공식 수치 확정으로 불요 판정(가동 중 봇 키 보호).
- **주문유형 제약(설계 강제)**: 미국 **매수 = 지정가 계열만**(00 지정가·32 LOO·34 LOC — 시장가 코드 없음).
  매도 = 00/31 MOO/32/33 MOC/34. **모의투자는 지정가만**. → limit-only 진입 설계 필수.
- **실시간 시세(WS)**: `HDFSCNT0` 체결가 — 공식 docstring "미국 - 실시간무료(0분지연)". 단 **축약 피드**
  (통합테이프 아님·업계 커버리지 ~50% — KB/미래에셋 안내 정합) → 체결량 과소계상 가능(probe ⑤).
  `HDFSASP0` 호가 — "미국 실시간 1호가 무료(유료시세 제공 X)" = **심도 1단계 상한**. 체결통보 WS 존재.
- **스크리닝**: 해외주식조건검색 + 시세분석(가격급등락·거래량급증·거래대금/시총 순위·신고저가) API 실존
  — 장전 모멘텀 스캔 축을 KIS만으로 구성 가능.
- **주간거래**: `/uapi/overseas-stock/v1/trading/daytime-order` 실존(대체거래소·10:00~16:00 KST·지정가만).
  시세 시장구분 `BAQ`(나스닥)/`BAY`(뉴욕)/`BAA`(아멕스).
- **KIS 세션(회사 매매안내·서머 기준)**: 정규 22:30~05:00 · 프리 17:00~22:30 · 애프터 05:00~07:00
  (신청 시 ~09:00 연장).
- 출처: apiportal.koreainvestment.com 카테고리 + github.com/koreainvestment/open-trading-api 샘플 원문
  (delayed_ccnl.py·asking_price.py·order.py·daytime_order.py) + truefriend.com 시장별 매매안내.

### ✅ US shadow 데이터 축 확정 (2026-07-06 저녁 조사 — 정본 OpenAPI/저장소 대조)
- **US 분봉 이력 TR 실존 = `HHDFS76950200`**(`/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice`
  — NMIN 1/2/5분·**120봉/콜**·KEYB 시각커서로 정규장 다일 소급·주간거래 BAY/BAQ 는 1일치만). 국내
  분봉(당일-only·30봉)보다 이력 접근 우수 → **US shadow 봉 데이터 축 단독 충족**. 일봉 = HHDFS76240000
  (~100건/콜·전 US 종목·지수용 FHKST03030100 은 Dow30/NDX100/SPX 구성종목 한정).
- **US shadow 시세원 판정 = KIS 해외 단독 주력**(rate 20건/초·방화벽 정합·이력봉). 토스 = 보조만
  (US warnings·달러금액 주문 — 실거래 전환 축).
- **⚠️ 토스 스코프 결함(S2·다출처)**: 단일 OAuth 토큰이 시세·잔고·**주문 전부** 개방 — KIS 의
  "계좌 미주입=구조적 주문불가" 분리가 불가능. → **TOSS_API_KEY discord 프로세스 주입 절대 금지**·
  trader 에서도 거래가능 키로 취급(현재 소비 코드 0 = dangling 무해·소비 배선 시 OrderGate 동형
  게이트 필수). rate = 그룹별 1~10회/초 추정(실측 8/10 거절 리포트·정확치 미확정).
- probe 편입 2건: KIS 해외 현재가 REST 지연 등급 · 토스 그룹별 정확 rate — 미장 개장 시 실측.

### 토스증권 Open API (실거래 승격 후보 — 단타 시세원 부적합)
- 미국주식 시세·주문 API 지원 확정(공식 llms.txt + 2026-05-21 보도 — "새벽 자동매매" 공식 사용례 홍보 =
  자동매매 허용 취지). 주문 생성/정정/취소 + 매수여력/수수료 조회.
- **WS 없음이 우세 판정**(공식 문서에 WS 엔드포인트 부재 + 2독립 출처 — 보도의 "웹소켓" 문구는 마케팅/
  로드맵 추정). REST 폴링 1초. **모의투자 API 없음**. → 2026-06-28 내부 평가(단타 부적합·스윙 OK) 유지.
- 미확인: rate limit 공식 수치·시세 실시간 등급·IOC/FOK.
- 출처: developers.tossinvest.com/llms.txt · 보도(2026-05-21) · tossinvest-cli README(비공식).

### 보조 데이터 소스
- **Alpaca**: 무료 실시간 WS(IEX 단일 거래소 피드)·계정만으로 데이터 무료 — KIS 축약피드 교차검증 유력.
  한국 거주자 실계좌 가능 여부 미확인(probe ④).
- Finnhub 무료 60 calls/min(실시간성 서술 출처 간 불일치 — 미검증) · Polygon 무료티어 존속 미확인 ·
  FMP 펀더멘털 · **IEX Cloud 2024-08 종료**(V2 레퍼런스 재사용 시 주의) · yfinance = ToS/안정성 리스크로
  프로덕션 부적합(V2에서 실사용했으나 승계 안 함).

## §2. 시장 구조 사실 (미국)

- **PDT 룰 사실상 소멸**: FINRA 26-10 — PDT 지정·$25k 최소자본·데이트레이드 카운트 **폐지**(발효
  2026-06-04·회원사 도입 ~2027-10). 종전에도 마진계좌 전용 + 한국 증권사 경유(현금 기반·비미국 브로커)라
  원래 미적용. → **당일 왕복 횟수는 설계 제약 아님**.
- **T+1 결제**(2024-05-28~): 매도대금 즉시 재사용 가능(국내 증권사 공통) — 회전 제약 아님. 원화 인출만 지연.
- **환전**: 통합증거금(KIS·신한·미래에셋 공통)으로 원화 증거금 매수→자동환전. 환리스크 = 성과와 별도 축
  (USD/KRW 노출 — 측정 스탬프에 환율 기록 필요).
- **공매도 불가**: 한국 개인의 증권사 해외주식 서비스에서 미국주식 공매도 불가(신한 유의사항 명시·KIS
  외화증권 설명서 보유분 매도만). → **미장도 롱온리 강제**(인버스 ETF만 대체 — 현 설계 제외).
- **세션 특성**(FINRA Rule 2265·SEC): 시간외 = 유동성↓·스프레드 확대/호가 부재·변동성↑·실적이 거래 중
  발표(프리/애프터에 과장 반응). 정규장 유동성은 개장/마감 30분 집중(통설·정량 미검증).

| 세션 | ET | KST(서머) | KST(표준) |
|---|---|---|---|
| 프리마켓 | 04:00~09:30 | 17:00~22:30 | 18:00~23:30 |
| **정규장** | 09:30~16:00 | **22:30~05:00** | 23:30~06:00 |
| 애프터 | 16:00~20:00 | 05:00~09:00 | 06:00~10:00 |

- 출처: finra.org(26-10·intraday margin·Rule 2265) · schwab.com · sec.gov · investor.gov ·
  miraeasset(T+1) · shinhansec(공매도·통합증거금) · truefriend(외화증권 설명서).

## §3. V2/V2_1 내부 자산 인벤토리 (실코드 확인 — 재사용 판정)

**총평**: V2(/Users/ljm/STOCKBOT_V2) = 실가동됐던 완성형 미장 시스템(2026-05 라이브까지·postmortem 존재).
V2_1 = 시장 1급 enum(KR/US) 스캐폴딩(스캐너 미구현·의도적 defer). **골격은 V2_1, 실동작 레퍼런스는 V2.**

### REUSE (그대로 이식 가치)
- `V2/utils/us_market_calendar.py`(170L) + `market_calendar.py` — NYSE 세션 SSOT(휴일표·13:00 단축장·
  zoneinfo ET로 DST 자동). 휴일표 연도만 갱신.
- `V2/data/providers/polygon_api.py`·`twelve_data_api.py`의 rate-limit 패턴 — 429→60s 재시도·일일 한도
  추적(`_DAILY_CALLS`)·**Lock 밖 sleep**(봇 freeze 차단)·negative cache. provider 골격으로.
- `V2_1/app/market/session.py`(61L) — ET zoneinfo 세션 phase 분류(정규장만·프리/애프터는 신설).
  `V2_1/app/candidates/schema.py` MARKETS={KR,US} enum · `V2_1/adapters/marketdata/kis_readonly.py` —
  KIS 해외 read-only 정제판(`/uapi/overseas-price/v1/quotations/price`·`_RateLimiter(qps)`·3s 캐시).

### ADAPT (구조/아이디어만)
- `V2/data/brokers/kis.py`(1693L) — KIS 해외 주문 페이로드·거래소코드 매핑(`_EXCG_NYSE/_EXCG_AMEX`·기본
  NASD)의 **1차 레퍼런스**(문서보다 정확). 단 V3 order-path 안전규율(OSM·reconciler·boot guard) 위에 재구축.
- `V2/data/providers/finnhub_api.py`(1197L) — 시총/어닝캘린더 부분만 발췌(캐시·유니버스 혼재).
- `V2/engine/universe_builder.build_us_universe` — 3단 합집합(스크리너→Finnhub mcap→정적 지수) 전략은
  유효·yf.screen 의존은 재검토. 페니주 $300M 컷.
- V2 미장 스캐너 11종 — **신호 아이디어 카탈로그**: gap-up continuation·52w-high pullback·volume/money
  surge(어닝 D-3 제외)·insider buy acceleration·intraday ORB·WSB buzz/velocity·KR↔US sentiment transfer·
  PEAD(SUE>2)·13F tracker. 코드 직이식 불가(V3 StrategySpec 3계층으로 재작성).
- `V2/data/providers/us_orderbook.py` — L2 부재 대응(1-level NBBO→microstructure 스키마 호환) 아이디어만
  (yfinance info 기반은 신뢰도 낮음 — KIS HDFSASP0 1호가로 대체).
- V2 세션인식 포맷터(프리 04:00 ET 표시·유동성 경고·진입존 재평가 강등) — 대시보드 참고.

### DISCARD
- V2 backtest_round*.py 40+ (yfinance·V2 오버피팅 산물 — prior-first 규율과 배치).
- alpha_vantage/simfin/stooq/cboe/gdelt/options 6종 provider(보조 신호·MVP 과다).

### env 변수명 (V2 .env.example — 값 제외)
`FINNHUB_API_KEY`·`POLYGON_API_KEY`·`TIINGO_API_KEY`·`TWELVE_DATA_API_KEY`·`ALPHA_VANTAGE_API_KEY`·
`FRED_API_KEY`·`US_CHANNEL_ID`·`USD_KRW_RATE`. 주문은 KIS 계좌키 공유(미장 별도 브로커키 없음).
Alpaca/IBKR/IEX 관련 env·import = **미발견**(inspected scope: V2·V2_1 전수 grep).

## §3.5 ★ V2 미장 자동매매 사고 (postmortem 승계 — 설계 1급 입력)

`V2/pipeline/docs/CLAUDE_HANDOFF_US_AUTOTRADE_POSTMORTEM_2026-05-15.md`:
2026-05-14 KIS 해외 모의투자 실매매에서 **주문 `PENDING` 상태를 실패로 오해석 → STUB 반복 매도/재매수
churn → daily DD -15.9% → FULL AUTOEXEC NO-GO 판정.**
→ us_flow 주문경로 요건(plan.md §4): KIS 해외 주문 상태 semantics 실측 → OSM 상태 전이표에 PENDING
합법 상태로 정의 → fill poller·ledger reconciliation을 V3 order-path 규율로 재구축. **V2 주문 코드
직이식 금지.**

## §4. probe 목록 (미확인 — 실측 전 설계에 사실로 박지 않는다)

> **⚡ 모의투자 트랙 전면 배제(owner 결정 2026-07-06 저녁)**: KR 과 동형의 **shadow-first** —
> 실거래환경 충실 shadow(read-only 시세 모델링) → 성과 → 실거래 전환. 모의계좌 발급·모의 주문
> probe 는 조사하지 않는다. probe ①② = "실거래 전환 시점" 게이트로 이월(모의 아닌 실계좌 소액).
> TOSS_API_KEY 사전발급분이 trader.paper.env 에 주입됨(owner 보고·값 미확인 — env 접근 금지 규칙).

| # | 질문 | 방법 | 상태 |
|---|---|---|---|
| ① | KIS API 프리/애프터마켓 주문 접수 가능 여부 | ~~해외 모의계좌 probe~~ → **실거래 전환 시점 소액 실측**(+ORD_DVSN 확장세션 코드 원문 확인) | ⏳ **이월(shadow-first 재정의)** — shadow 구현 비차단 |
| ② | ~~KIS 해외 모의투자 체결 충실도~~ → 실거래 체결 충실도 | 실거래 전환 시점 소액 왕복 | ⏳ **이월(동상)** — shadow 는 KR 동형 실시세 모델링이라 모의 체결 불필요 |
| ③ | ~~KIS 해외 rate limit 실측~~ | ~~transport 계측~~ | **✅ 해소(2026-07-06)**: 공식 kis_auth.py 로 확정(실전 20/s·모의 2/s) + 도달성 3/3 실측(§1). 스트레스 실측 불요 판정 |
| ④ | Alpaca 한국 거주자 계좌/무료 데이터 범위 | 가입 시도 | ⏳ owner 수동 액션(코드 아님) |
| ⑤ | HDFSCNT0 축약피드 커버리지가 RVOL류 신호에 주는 왜곡 | KIS vs Alpaca 병렬 기록 비교 | ⏳ 미장 정규장 + ④ 선결 |
| ⑥ | 토스 API rate limit·시세 등급(실거래 승격 검토 시) | 공식 문의/실측 | ⏳ R9 검토 시 |

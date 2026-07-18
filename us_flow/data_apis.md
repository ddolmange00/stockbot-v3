# 미장 데이터 API 5종 완전 분석 (owner 보유 키 기준)

> **작성 2026-07-18** · 조사 = investigate 하니스 3라운드(교차조사 + 뉴스·펀더멘털 보완·각 주장 공식 1차 출처)
> owner 보유 키 5종: POLYGON · FINNHUB · TIINGO · ALPHA_VANTAGE · TWELVE_DATA (전부 발급 완료·클라이언트 코드만 부재였음)
> 자매 문서 = [research.md](research.md) §9(키 목록)·§13(probe) · 소비 설계 = 상황인지 컨텍스트 workflow(별도)
> 검수: self-reviewed, no cross-model. 각 표 셀 출처 = §7. 미확인은 §6에 정직 표기.

---

## §0. 한눈 판정

| 용도 | 1순위 | 폴백 | 비고 |
|---|---|---|---|
| **전일 미장 지수** (국장 아침 컨텍스트) | **KIS `FHKST03030100`** (5종 밖 — `.DJI`/`COMP`/`SPX` 지수 직접·기존 스택·모의 지원) | Finnhub `/quote` ETF 우회 (SPY/DIA/QQQ — 1콜에 전일종가 `pc`+등락% `dp`) | 5종 무료 티어 중 **지수 직접 주는 곳 사실상 없음**(§1 대전제) |
| **미장 뉴스** (헤드라인·촉매) | **Finnhub** (무료 60콜/분·company+market news·1년 히스토리) | Massive Ticker News (감성+사유 무료·단 5콜/분) | AV NEWS_SENTIMENT 는 25req/일이라 봇 폴링 불가 |
| **경제지표 시계열** (CPI·금리·고용) | **Alpha Vantage** (전부 무료·25req/일이면 충분 — 지표는 월 1회 갱신) | Massive Economy API (국채수익률·인플레·노동 무료) | |
| **경제지표 발표 캘린더** ("곧 나올 발표") | **5종 중 무료 제공처 없음** | Finnhub Economic Calendar = Premium | BLS/BEA 고정 발표일정 등 별도 소스 필요(§6) |
| **어닝스 캘린더** | Finnhub (무료·US·과거 1개월+예정) | AV EARNINGS_CALENDAR (무료) | |
| **나중: 미장 실시간 트레이딩** | **Massive**(구 Polygon) Starter $29~ (WS·무제한 콜) → Advanced $199(실시간+재무제표) | Twelve Data (Grow $79·저가형) | 무료 실시간 WS 는 Finnhub(50심볼·trades)뿐 |

**지금 국장에 가져올 것 = Finnhub 1개** (5종 중 최고 판정 — 뉴스+ETF 지수 우회+어닝스 캘린더+무료 WS 를 한 키로). 클라이언트는 `us_trade/observe/providers/`에 구축(owner 지시 — 나중에 미장 트레이딩 이어서), 국장은 그걸 import 해 소비.

---

## §1. 대전제 — 왜 무료로 "진짜 지수"를 못 받나

다우(DJI)·S&P500(SPX)·나스닥(IXIC/NDX)은 S&P Dow Jones Indices / Nasdaq 이 소유한 **라이선스 지수**다. 실시간·직접 지수값은 라이선스 비용이 커서 무료 티어에서 주는 곳이 사실상 없다 → 표준 우회 = **ETF**(SPY→S&P500·DIA→다우·QQQ→나스닥100).

- ⚠️ QQQ = 나스닥**100**(NDX) 추종 — "나스닥 종합(IXIC)"과 미세하게 다름(등락률 상관은 매우 높음).
- **KIS 는 예외**: `FHKST03030100`(해외 기간별시세)이 `.DJI`/`COMP`(나스닥 종합)/`SPX`/`NDX`/`SOX` 지수를 직접 반환(`frgn_code.mst` 실측 — freshness 감사 KIS 조사). 모의투자도 지원. **`.IXIC` 표기는 KIS 에 없음(`COMP` 가 나스닥 종합)**.
- Twelve Data 만 무료 지수 직접의 불확실 후보(자사 indices 페이지 "coming soon"·`/indices` demo 키 빈 응답 — 실키 1회 검증 전까지 미확정 §6).

## §2. API 별 완전 프로필

### Finnhub ★ 선정

| 축 | 내용 |
|---|---|
| 무료 한도 | **60콜/분** (키 단위) |
| 실시간성 | quote 는 준실시간(무료·미세 지연 보고 있음) · **무료 WS = 실시간 trades 50심볼** |
| 전일 지수 | 직접 ❌(유료로 이동) → **`/quote?symbol=SPY` 1콜에 `pc`(전일종가)·`dp`(등락%)** — 아침 컨텍스트에 최적 |
| 뉴스 | **무료 최강**: company-news(1년 rolling+실시간)·market-news(general/merger). news-sentiment·press-releases 는 Premium |
| 펀더멘털 | Basic Financials(P/E·52주고저)·Financials As Reported·Company Profile2·Earnings Surprises(4분기) 전부 무료 |
| 경제지표 | Economic Data/Calendar = **Premium** |
| 캘린더 | **Earnings Calendar 무료**(US·과거 1개월+예정) |
| 유료 | 공식 페이지 실측 = Free($0) 와 All-In-One **$3,500/mo** 둘뿐(개인용 중간 플랜 현재 없음 — 제3자 "$11.99~" 서술은 공식과 불일치·미검증) |
| Python | 공식 `finnhub-python` 1.1k★·활발. 단 REST 단순해서 **httpx 직접 호출 권장**(V3 의존성 최소 관례) |
| 한국 접근 | 차단·지역 편차 보고 없음. 한국 블로그 언급 많음 |

### Massive (구 Polygon.io — 2025-10 리브랜딩·`api.polygon.io` 하위호환)

| 축 | 내용 |
|---|---|
| 무료 한도 | **5콜/분** (Basic) |
| 실시간성 | 무료 = EOD+15분지연·WS 없음. Starter $29 = 무제한 콜·15분지연·WS |
| 전일 지수 | `I:SPX`/`I:DJI`/`I:NDX` — **Indices 별도 구독**(무료 제외) → 무료는 ETF 우회 |
| 뉴스 | **Ticker News 무료**(전 Stocks 플랜) — Benzinga 제휴·`sentiment`+`sentiment_reasoning` 포함. 단 5콜/분이라 다종목 폴링 부적합 |
| 펀더멘털 | 재무제표 = **Advanced $199 전용** |
| 경제지표 | **Economy API 전 플랜 무료** — 국채수익률(1962~)·CPI/PCE·기대인플레·노동시장 |
| 유료 | Starter $29(WS·5년) → Developer $79(10년+trades) → Advanced $199(실시간+재무제표+20년) |
| Python | 공식 `massive`(구 polygon-api-client) 1.5k★·2026-05 릴리스·최활발 |
| 판정 | **나중 미장 실시간 트레이딩의 표준**. 지금 무료론 5콜/분이 병목 |

### Alpha Vantage

| 축 | 내용 |
|---|---|
| 무료 한도 | **25 req/일**·5/분 (전 엔드포인트 공용 — 실질 병목) |
| 전일 지수 | 지수 엔드포인트 없음(`^GSPC` 류 안정 미지원) → ETF `TIME_SERIES_DAILY` 우회 |
| 뉴스 | NEWS_SENTIMENT **무료**(감성+토픽) — 단 25req/일이라 봇 폴링 불가·스팟 조회만 |
| 펀더멘털 | 재무 3표·EARNINGS·COMPANY_OVERVIEW 전부 무료 |
| 경제지표 | **무료 최강**: REAL_GDP·CPI·FEDERAL_FUNDS_RATE·TREASURY_YIELD·UNEMPLOYMENT·NONFARM_PAYROLL·INFLATION·RETAIL_SALES |
| 캘린더 | EARNINGS_CALENDAR·IPO_CALENDAR 무료. 경제지표 **발표 일정**은 없음(시리즈만) |
| 유료 | $49.99/mo(75/분·15분지연) ~ $249.99(1200/분) |
| Python | 공식 없음. 커뮤니티 `alpha-vantage` 4.9k★(릴리스 느림) → httpx 직접 권장 |
| 판정 | **경제지표 시계열 전용으로 가치**(월 1회 갱신 데이터라 25req/일이면 충분) |

### Tiingo

| 축 | 내용 |
|---|---|
| 무료 한도 | EOD ~50심볼/시간 (정확 일일 상한 §6 미확인) |
| 전일 지수 | 지수 없음(주식·ETF·뮤추얼펀드만) → ETF 우회 |
| 뉴스 | 무료 Starter 에 포함 확인(3개월 히스토리) — Finnhub 대비 우위 없음 |
| 펀더멘털 | **별도 add-on**(무료 = DOW30 3년치 평가판·전종목 가격 비공개) |
| 경제지표·캘린더 | 없음 |
| 유료 | Power $30/mo(개인·한도 확대만) |
| Python | 커뮤니티 `tiingo` 315★. REST 단순(토큰 헤더 1줄) |
| 판정 | 이 프로젝트 니즈에 결정적 강점 없음 — **보류** |

### Twelve Data

| 축 | 내용 |
|---|---|
| 무료 한도 | **800콜/일·8콜/분** (크레딧제) |
| 전일 지수 | **불확실** — 자사 indices "coming soon"·`/indices` demo 빈 응답 vs 과거 2차자료 지원 주장 충돌 → 실키 1회 검증 필요(§6) |
| 뉴스 | 일반 뉴스 없음(press releases 만) |
| 펀더멘털 | Earnings·캘린더 = Grow $79부터 · 재무 3표 = Pro $229부터 |
| 경제지표·캘린더 | 없음 |
| 유료 | Grow $79 → Pro $229 → Ultra $999 |
| Python | 공식 `twelvedata` 760★·활발 |
| 판정 | 지수 직접이 실키로 확인되면 지수 폴백 승격 후보. 그 외 축은 열위 |

## §3. 스코프 밖이지만 알아둘 것

- **KIS 해외**(이미 us_trade 기반): 지수 직접(§1)·해외주식 시세/주문·미국 실시간 무료 0분지연(`HDFSCNT0` 웹소켓). **전일 지수의 1순위**. 발급 앱키 재사용·추가 비용 0.
- **FinanceDataReader**: 무키로 `DJI`/`IXIC` 지수 직접(한국 커뮤니티 표준). pykrx 와 같은 스크래핑 계열이라 안정성은 API 대비 열위 — 3순위 폴백.
- **yfinance**: `yf_bar_provider.py` 로 이미 us_trade 에 존재(U3 유니버스 바). 지수도 가능하나 비공식 스크래핑(차단 리스크) — 현행 용도 유지.

## §4. 국장 소비 아키텍처 (owner 확정 2026-07-18)

```
us_trade/observe/providers/finnhub_client.py   ← 클라이언트 구축(이번)
        ↑ import
trade/observe/market_context/…                 ← 국장 소비(상황인지 컨텍스트 설계와 합류)
```

- 클라이언트는 **us_trade 에** 둔다(owner: "나중에 미장 트레이딩 구축할 때 이어서 진행") — 국장은 소비자.
- 레이어 경계: us_trade → trade.shared 만 import(기존 규칙). 국장(trade/)이 us_trade provider 를 import 하는 방향은 **신규 경계** — test_layer_boundary 확장 시 명시 허용 필요(trade.observe → us_trade.observe.providers 읽기 전용).
- 키: `FINNHUB_API_KEY`(owner 가 trade.env 로 이동 예정 — NAVER·DART·KRX 와 함께).
- 소비 형태는 [[feedback-context-situational-not-fixed]] — 고정 가중치 금지·상황 의존 참조(별도 설계).

## §5. 봇 소비 우선순위 (국장 관점)

1. **전일 미장 지수** — KIS 1순위(월요일 아침 실측·모의 지원이라 주말도 probe 가능) · Finnhub ETF 폴백(지금 즉시 가능 — 외부 API 라 주말에도 살아있음).
2. **미장 뉴스 헤드라인** — Finnhub market-news. 국장 개장 전 "오늘의 판" 컨텍스트(트럼프 발언 등 매크로 촉매).
3. **경제지표 발표 임박** — 무료 캘린더 부재 → 후속(BLS/BEA 고정 일정 하드코딩 또는 별도 소스).
4. **경제지표 시계열** — Alpha Vantage(금리·CPI — 레짐 컨텍스트 보조).

## §6. 미확인 (probe 로 확정 — 사실로 박지 않음)

| # | 항목 | 확정 방법 |
|---|---|---|
| 1 | Twelve Data 무료 지수 직접(`GSPC`/`IXIC`/`DJI`) 반환 여부 | 실키 1콜 (owner 키 배선 후) |
| 2 | Tiingo 무료 정확 일일 상한·WS 유무 | 공식 문서 재확인 |
| 3 | Finnhub `/quote` 무료의 실제 지연(초) | 장중 실측 |
| 4 | 한국 IP 차단 부재 = "보고 없음"이지 증명 아님 | 각 클라이언트 첫 실호출로 자연 확정 |
| 5 | KIS `FHKST03030100` 실응답(freshness 감사 조사 = 문서 기반·probe 0) | 주말 probe 가능(일봉·모의 지원) |

## §7. 출처 (전 주장·3라운드 조사)

- Massive/Polygon: massive.com/pricing · massive.com/knowledge-base(Indices Basic 제외) · massive.com/docs/rest/stocks/news · massive.com/docs/rest/economy/treasury-yields · github.com/polygon-io/client-python
- Finnhub: finnhub.io/pricing · finnhub.io/docs/api/company-news · finnhub.io/docs/api/company-basic-financials · github.com/finnhubio/Finnhub-API/issues/331(지수 유료화) · github.com/Finnhub-Stock-API/finnhub-python
- Alpha Vantage: alphavantage.co/documentation · alphavantage.co/premium · macroption.com/alpha-vantage-symbols · github.com/RomelTorres/alpha_vantage
- Tiingo: tiingo.com/about/pricing · tiingo.com/documentation/news · tiingo.com/documentation/end-of-day · github.com/hydrosquall/tiingo-python
- Twelve Data: twelvedata.com/pricing · twelvedata.com/indices("coming soon") · api.twelvedata.com/indices?apikey=demo(빈 응답 실측) · github.com/twelvedata/twelvedata-python
- 지수 라이선스 일반: bogleheads.org/forum/viewtopic.php?t=321039 · 한국 커뮤니티: velog.io/@tasker_dev · wikidocs.net/165185 · github.com/FinanceData/FinanceDataReader

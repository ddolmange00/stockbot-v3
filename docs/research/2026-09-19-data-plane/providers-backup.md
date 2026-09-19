---
type: research
status: draft
date: 2026-09-19
owner_id: PLAN DAT-17 (백업 키 5종 배선)
source: 공식 가격 페이지 WebFetch(2026-09-19) + `inventory.md` 결손 목록 + lead 배정
---

# 백업·결손 보충 원천 5종 배정 초안 (NewsAPI · Massive(구 Polygon) · Tiingo · Twelve Data · SimFin)

> 대표님 2026-09-19: "저 키들 다 쓰일 것이 있어서 … 백업 키로 쓰거나 부족한 데이터는 저기서 호출". `env/trade.env` 에 5종 키가 있고 코드 소비자는 0(`inventory.md` §3). 대표님이 해두신 호출 테스트 결과는 저장소에 기록이 없어 **미확인** — 아래 한도·커버리지는 2026-09-19 공식 페이지 실독 값이며 실제 계정 등급은 다를 수 있다.
> 원칙: 새 원천은 자동으로 게이트가 되지 않는다(Minimum Gate). 백업은 **주 원천과 같은 축·같은 역할**을 물려받고, 결손 보충은 §9 가설이 있는 축에만 붙인다.

## 0. 우리 쪽 결손·단일 원천 목록 (배정 대상)

| # | 결손/취약 | 현재 | 출처 |
|---|---|---|---|
| G1 | US 일봉이 **yfinance 단일**(비공식 API, 구조적 WARN) | `yf_bar_provider` + 10년 원장 | `STRATEGY.md` §2·§9 |
| G2 | US **spread·RVOL 결정 시점 값 없음** → RiskEngine US 미적용 | KIS US 시세는 호가 없음 | PLAN DAT-12 |
| G3 | US **뉴스 원천 없음**(Alpha Vantage 감성 스냅샷만, 25콜/일) → S08 뉴스급증 축·Event Sentinel US 입력 부재 | — | `inventory.md` US 행 |
| G4 | US **배당·분할(corporate actions)** 생산자 없음 · KR 배당락 ABSENT | `holding_events.v1` 배당락 = ABSENT | PLAN DAT-13 |
| G5 | US 재무 = SEC companyfacts **단일**(파싱 품질 대조 불가) | `sec_facts_store` | `inventory.md` |
| G6 | US 분봉 = KIS US 시세 feed 단일(10s 폴) | `kis_us_quote_feed` | `inventory.md` |
| G7 | KR 뉴스 = Naver 단일(키 없으면 omit) | `naver_news` | `inventory.md` |

## 1. 원천별 사실 (2026-09-19 실독)

| 원천 | 무료 한도(원문) | 포함 | 미포함(무료) | 커버리지 | PIT 필드 | 출처 |
|---|---|---|---|---|---|---|
| **Twelve Data** (Basic) | "8 API (800 a day)" · WS 8 trial | 실시간 US 주식·ETF, forex·crypto, 참조 데이터, 기술지표, 배치 요청, "Global trial symbols" | 펀더멘털·뮤추얼펀드·채권 등 유료. 거래소 **3개**(Grow 27·Pro 76·Ultra 85) | KRX·KOSDAQ·KONEX 는 지원 거래소 목록에 있으나 **Basic 3거래소에 포함되는지 미확인** | `datetime` 필드(엔드포인트별) — 실독 필요 | [pricing](https://twelvedata.com/pricing) · [XKRX](https://twelvedata.com/exchanges/xkrx) |
| **Tiingo** (Starter) | 시간 50 · 일 1,000 · 월 고유 심볼 **500** · 월 1GB | EOD "Composite Prices"(US·중국·ETF·뮤추얼펀드) · **IEX 인트라데이** · **Tiingo News** · Crypto | **Fundamentals(유료 add-on)** · Firehose | US + 중국 중심, 110,035 증권. KR 미확인(목록에 없음) | EOD `date` · News `publishedDate`·`crawlDate`(문서 기준, 실독 필요) | [pricing](https://www.tiingo.com/about/pricing) · [News docs](https://www.tiingo.com/documentation/news) |
| **Massive**(구 Polygon.io, `polygon.io/pricing` → `massive.com` 301) (Basic) | "5 API Calls / Minute" · 2년 이력 | End of Day · 분봉 Aggregates · Reference · **Corporate Actions** · 기술지표 · 전 US 티커 | trades·NBBO 호가·스냅샷·뉴스·financials·WebSocket·flat files | **US 전용** | aggregates `t`(epoch ms) | [pricing](https://massive.com/pricing) |
| **SimFin** (Free) | 한도 수치 미기재(요청 속도는 유료가 빠름) | US ≈5,000 종목 **5년 재무**(BS/IS/CF·일별 지표), bulk CSV·Python API | SimFin+ 전용 데이터셋 일부 | US 핵심, 유럽·아시아는 로드맵 — **KR 없음** | `report_date`·`publish_date`(문서 기준, 실독 필요) | [prices](https://www.simfin.com/en/prices/) · [download](https://www.simfin.com/en/fundamental-data-download/) |
| **NewsAPI.org** (Developer) | **100 req/일** · **24시간 지연** · 1개월 아카이브 · dev/test 전용 · CORS localhost | 15만+ 소스 헤드라인, `country=kr` 톱헤드라인 페이지 존재 | 실시간·상업 사용 | 글로벌(한국 소스 있음, 언어 필터 `ko` 는 미확인) | `publishedAt` | [pricing](https://newsapi.org/pricing) · [South Korea](https://newsapi.org/s/south-korea-news-api) |

## 2. 배정 (결손 보충 = 주 원천 / 백업 = 2순위)

| 원천 | 붙일 결손 | 용도 | 온도 | 역할(주 원천 상속) | 일 호출 예산(무료 한도 안) | 판정 |
|---|---|---|---|---|---|---|
| **Tiingo News** | G3 US 뉴스 | US `news_velocity`·`catalyst_age` 생산자(주 원천) → S08 뉴스급증 축·Event Sentinel US triage 입력 | WARM 스캔 + HOT 보유 | CONTEXT_ONLY 기본 · S08 만 CONFIRMATORY(KR Naver 와 동일 규칙) | **시간당 50 이 구속 조건**(일 1,000 아님)이고 EOD·IEX·News 가 **같은 예산을 공유**: 뉴스 엔드포인트가 `tickers` 복수 지정을 지원하면(미확인) 1콜 = 여러 종목 → 시간당 ≤ 40 콜로 후보+보유 ≤ 30종목을 15분 주기(장중 6.5h × 4 = 26콜) + EOD 폴백 여유. 복수 지정 불가면 뉴스는 보유 종목만(≤ 10) | **1순위 배선(예산 재계산 후)** — 무료로 유일하게 뉴스 제공. 아스트라 ⑥ |
| **Tiingo EOD** | G1 US 일봉 백업 | yfinance 실패·WARN 세션의 **후보·보유 종목만** 재조회 + 월 1회 파리티 표본 검증 | COLD(폴백) | REQUIRED 상속 | 500 심볼/월 캡 → 전 유니버스 6,000 불가, 폴백 전용 | 2순위 |
| **Tiingo IEX** | G2 US spread 2순위 | Alpaca 스냅샷(1순위) 실패 시 IEX top-of-book 으로 `entry.spread_bps` | HOT(발화 틱) | REQUIRED 상속 | 발화 틱만(수십/일) | 대기(Alpaca 검증 뒤) |
| **Massive Corporate Actions** | G4 US 배당·분할 | `holding_events.v1` US 배당락·분할 축 생산자 + 일봉 조정 검증 | COLD 일 1회 | EVENT_TRIGGERED(보유 이벤트 캘린더) | 보유·후보만, 5/분 → 야간 배치 | **1순위 배선**(US 결손 축) |
| **Massive Minute Aggregates** | G6 US 분봉 백업 | KIS US 분봉 결측 **익일 백필**(Basic = End of Day 상품, 당일 라이브 아님) | **COLD**(익일) | REQUIRED 상속(리플레이·검증용) | 5/분 = 300/시 → 후보만, 야간 배치 | 2순위 — HOT 판단용 아님(아스트라 ⑥) |
| **SimFin Fundamentals** | G5 US 재무 대조 | SEC companyfacts 파싱 결과와 **월 1회 bulk 대조**(품질 축 HIDDEN_GEM ① 2원천 일치율) | COLD 월 1회 bulk CSV | CONFIRMATORY 상속(가중 0) | bulk 1회/월 | 3순위(검증용) |
| **Twelve Data US 실시간** | G6·G2 백업 | KIS US 시세 장애 시 후보·보유 현재가 폴백(호가는 미확인) | HOT(폴백) | REQUIRED 상속 | 800/일 → 보유 ≤ 20종목 × 40회 | 대기 — Capability Degradation 폴백 체인의 US 시세 2순위 |
| **Twelve Data KR** | G7·KR 일봉 백업 | 계정 = **Basic(무료) 확정**(대표님 2026-09-19). Basic 3거래소에 KRX 포함 여부는 미확인 — 미포함이면 KR 백업은 유료(Grow 27거래소) 사안 | — | — | — | **보류** — 배선 시점(S7 뒤)에 `exchanges` 엔드포인트 1회 호출로 확인 |
| **NewsAPI** | G7 KR 뉴스 백업 | 24h 지연이라 스캔·이벤트 용도 **불가**. 데스크 해설·주간 회고용 전날 헤드라인 백필만 | COLD 일 1회 | CONTEXT_ONLY | ≤ 100/일 | 4순위 — 매매 경로 OFF, 표면 전용 |

## 3. 배선 계약 (공통)

- 위치: `stockbot/markets/us/sources/{tiingo_client,massive_client,simfin_client,twelvedata_client}.py` + `markets/kr/sources/newsapi_client.py`(표면 전용). 폴백 체인은 `app/scan/live_providers.py` 의 기존 패턴(키 없으면 정직 omit, 1차 실패 시 2차) 그대로 — 새 게이트 0.
- 모든 응답에 PIT 시각을 **역할별로 분리** 스탬프: `occurred_at`(사건일 — 배당 `ex_date`·실적 발표일) · `available_at`(우리가 알 수 있었던 시각 — 뉴스 `publishedDate`·배당 `declaration_date`·공시 접수 시각) · `ingested_at`(수집) · `source`. 판단·리플레이는 `available_at ≤ decision_at` 만(아스트라 ④). 백업 값이 주 원천과 다르면 **덮어쓰지 않고 `source_mismatch` 관측** 기록(Cost/Data Truth).
- 예산 원장: Alpha Vantage 25콜/일 예산 원장 패턴을 5종에 복제(일·시간 카운터, 초과 = `BUDGET_EXHAUSTED` 상태, 0 대체 금지).
- 약관: NewsAPI Developer = 비상업·개발용 — 개인 데스크 비배포 범위 안. 상업 전환 시 재검토.
- 검증(E-후보, 각 1회): 백업 vs 주 원천 **파리티 표본**(일봉 100종목×20세션 OHLCV 일치율 · 뉴스 pubDate 정합 · 배당락 일자 vs KIS/EDGAR) → 일치율 < 99% 면 폴백 사용 금지·원인 기록.

## 4. 순서 제안 (대표님 2026-09-19: 배선은 S7 뒤 OWN-11 순서대로, 지금 착수 없음)

1. Tiingo News(G3) → US `news_velocity` 생산 · S08 US 축 살림
2. Massive Corporate Actions(G4) → US 배당락 축 채움(DAT-13 US 측)
3. Alpaca 스냅샷(DAT-12) 검증 → 실패 시 Tiingo IEX
4. SimFin 월 1회 대조 배치
5. Twelve Data: US 실시간 폴백 체인 등록 · KR 거래소 포함 여부 확인 후 KR 결정
6. NewsAPI: 표면 백필만, 매매 경로 OFF

## 5. 미확인

- 각 계정의 실제 등급(무료/유료)과 대표님 호출 테스트 결과 — 저장소에 기록 없음.
- Twelve Data Basic 의 3거래소 구성 · KRX 포함 여부 · 분당 한도.
- Tiingo News 의 소스 목록에 한국 매체 포함 여부(KR 백업 가능성) · IEX 호가 필드(bid/ask size).
- Massive Basic "Corporate Actions" 에 배당 `ex_date`·분할 비율이 포함되는지(요약이 dividends 미포함으로도 읽힘).
- SimFin free 의 요청 속도·일 한도 수치.
- NewsAPI `language=ko` 지원 여부.

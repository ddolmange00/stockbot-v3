---
type: research
status: draft
date: 2026-09-19
owner_id: PLAN DAT-17
source: researcher(opus) 인벤토리 `inventory.md`(read-only 조사, 코드 무수정) + lead 배정
---

# DAT-17 — KR+US 데이터 플레인 초안 (원천 × 온도 × 역할)

> 목적: Brain `DATA/00_DATA_PLANE.md` 의 온도 모델(COLD/WARM/HOT/ON-DEMAND)과 `01_SYSTEM_CONTRACT` 의 역할 6종(REQUIRED/CONFIRMATORY/RISK_ONLY/CONTEXT_ONLY/EVENT_TRIGGERED/OFF)을 **현재 코드에 실존하는 원천**에 배정한다. 사실(모듈·주기·PIT·상태)은 `inventory.md`(87행)에서 가져왔고 배정 판단만 이 문서가 한다. 규칙 정본은 `STRATEGY.md` §9 — 이 초안이 승인되면 §9 표의 "역할·온도" 열로 옮긴다.
> 상태 라벨 `LIVE(조립)` 은 코드 경로 조립까지만 확인한 것이다(실산출·채움률 = `data_completeness.v1` 소관, 미확인).

## 0. 배정 원칙 (STRATEGY §9 · §5-1 · §11 에서 도출)

1. **REQUIRED** = 없으면 그 판단 자체가 성립하지 않는 축(봉·유동성·종목 상태·구조 레벨·레짐 라벨). 결측 = `NA`(PASS 아님). **결손 행동은 축·전략별로 다르다** — 표의 "근거·조건" 열이 SWING / ACCUMULATE 각각의 행동을 적는다(예: RS 결측 → SWING 은 등급 축 분모 제외로 진행·ACCUMULATE 는 보류, 레짐 unknown → SWING 곱수 하한 0.5 로 진행·ACCUMULATE 보류, 봉·유동성·종목 상태 결측 → 둘 다 보류). (아스트라 감사 ② 2026-09-20)
2. **CONFIRMATORY** = 가설은 있으나 forward 유의 전(`[U]`)이라 **가중 0** 으로 관측만 하는 축(수급·재무·내부자·실적 서프라이즈). 통과 시 플레이북 점수 축으로 승격.
3. **RISK_ONLY** = 진입 점수에 더하지 않고 차단·보호 근거로만(공시 화이트리스트 7종·종목 상태).
4. **CONTEXT_ONLY** = 표시·해설·Research Gate 라우팅만, trading authority 0(뉴스·매크로·심리·예측시장·PoC 외부 데이터).
5. **EVENT_TRIGGERED** = 사건이 있을 때만 수집·평가(실적일·매크로 발표·공시 도착) — 이벤트 창 사이징 다이얼·재평가 의제. **주의: 이것은 판단 권한 축이 아니라 수집 계기 축**(SCHEDULED / EVENT)이다. 권한은 REQUIRED·CONFIRMATORY·RISK_ONLY·CONTEXT_ONLY·OFF 다섯 값 중 하나를 따로 가진다(예: 8-K 인덱스 = 수집 EVENT × 권한 CONTEXT_ONLY, 실적 캘린더 = 수집 SCHEDULED × 권한 RISK_ONLY(이벤트 창 다이얼)). 표에서 `EVENT_TRIGGERED` 로 적은 행은 이 두 축을 함께 읽는다.
6. 온도 = **관심도와 독립**. COLD = 전 유니버스 저비용 일 1회 · WARM = 스캔 통과 후보(일 1회~슬롯) · HOT = 후보 대기·보유·주문(초~분) · ON-DEMAND = 대시보드 검색·분석 큐(심볼별 1회, TTL 후 하향).
7. 같은 원천이 시장별로 역할이 다를 수 있다(예: 뉴스 급증은 S08 EVENT_CONTINUATION 에서만 CONFIRMATORY, 나머지 CONTEXT_ONLY).

## 1. KR 배정

| 원천(inventory 행) | 온도 | 역할 | 근거·조건 | 현재 상태 |
|---|---|---|---|---|
| KRX 일봉(OpenAPI → `krx_ohlcv` → 로컬 아카이브 폴백) · KIS 일봉 폴백 | COLD(전 유니버스 일 1회) → WARM(후보) | **REQUIRED** | 완료 세션 봉만(`FRESH_COMPLETED_SESSION`), `pit_cutoff` 가 PIT 기제 | LIVE(조립) |
| 전시장 per-date OHLCV 캐시 · KRX RS 레이팅 · 팩터 모멘텀 · 시장폭 | COLD → WARM | **REQUIRED**(등급 4축·레짐 스케일러 입력) | RS provider 파싱 실패 실측(STRATEGY §3-1 "꿀종목 5종 0발화") → 결측 `NA`: **SWING** = 등급 축 분모 제외로 진행(등급 하향) · **ACCUMULATE** = 편입 보류 | LIVE(조립) — DAT-2 잔여 |
| KIS 유니버스(시총·거래대금) · 유동성 바닥 원장 | COLD 일 1회 / 월 재교정 | **REQUIRED**(하드 필터) | 참여율 1%·5거래일 청산 가능 기준 | LIVE(조립) |
| KIS 종목 상태(정지·관리) | COLD → HOT(보유) | **RISK_ONLY** | A16 종목 상태 차단 | LIVE(조립) |
| KIS 분봉(`kis_quote_feed`·`kis_intraday_provider`) | **HOT**(후보 대기·보유·주문, TTL 90s) — 전 유니버스 금지 | **REQUIRED**(진입 확인 게이트 RVOL·VI·트리거) | 완료 분봉만, `fetched_at` 기준 확정 | LIVE(조립) |
| KIS 호가 | HOT(발화 틱) | **REQUIRED**(spread 게이트 A계열) | 각인 자리 없음 → `entry.spread_bps` 측정 불가(`EV_NONE`) → 각인 추가 = DAT-14 ③ | LIVE(조립) |
| KIS 순위(거래량·등락) | WARM 슬롯 | CONTEXT_ONLY(스카우트 후보 소스) | 순위 자체는 신호 아님 | LIVE(조립) |
| KIS 투자자 수급 · 외국계 회원사 · 브로커 플로우 | WARM 일 1회 | **CONFIRMATORY**(가중 0) | U1·U6 통과 전 랭킹·사이징 미반영(STRATEGY §9 DAT-1) | LIVE(조립) |
| KIS 신용잔고 | WARM 일 1회 | **CONFIRMATORY**(가중 0) → 통과 시 RISK 스케일러 | 반대매매 압력 가설 DAT-3 | LIVE(조립) |
| KIS 공매도 거래량 · KRX 공매도 잔고(인박스 CSV) | WARM 일 1회 / 이벤트(수동 투입) | **CONFIRMATORY**(가중 0) | 거래량 ≠ 잔고 별도 축 · 잔고는 수동 CSV 의존 → 자동화 여부 결정 필요(§4-b) | LIVE / PARTIAL |
| KIS 재무지표(SUE) · DART Piotroski | COLD 일 1회 | **CONFIRMATORY**(HIDDEN_GEM ① 품질·PEAD) | KR SUE [U] · Piotroski 커버리지 밖 honest omit | LIVE / PARTIAL(키) |
| DART 공시검색(`DISCLOSURE_*`) | WARM 스캔 + **HOT 보유 300s 폴** | **RISK_ONLY**(화이트리스트 7종 차단·경고) + **EVENT_TRIGGERED**(논지 재평가 의제) | `rcept_dt` 일자만 → 룩어헤드(DAT-11) — **available_at 도입 1순위 원천** | PARTIAL(키) |
| DART 지배구조 이벤트 | WARM(콜 예산 상한) | **CONFIRMATORY**(HIDDEN_GEM ③ 촉매: 자사주 직접취득·내부자) | KCMI [C] · 목적 필터 필수 · 일자 해상도 | PARTIAL(키) |
| Naver 뉴스(`news_velocity`·`catalyst_age`) | WARM 스캔 + 데스크 300s | **CONTEXT_ONLY** 기본 · S08 EVENT_CONTINUATION 만 **CONFIRMATORY**(뉴스급증 축) | STRATEGY §9 "기사 속도는 관측 라벨, 감성 오탐은 판정 제외" · `pubDate` 시각 보유 | PARTIAL(키) |
| KRX 섹터 마스터·보드 컨텍스트·시장 투자자 플로우 | COLD 일 1회 + 08:30 신선화 | **REQUIRED**(섹터 RS·레짐 입력) | 섹터→종목 전파 맵(DAT-15)의 노드 SSOT | LIVE(조립) |
| KOSPI 레짐 · 시장 컨텍스트 빌더 · 지수 히스토리 캐시 | WARM 60s cadence / 300s 폴백 | **REQUIRED**(레짐 곱수 §3-4 · ACCUMULATE 시장 방향 게이트) | unknown: **SWING** = 곱수 하한 0.5 로 진행 · **ACCUMULATE** = 신규 편입 보류(§7-2 진리표) | LIVE / PARTIAL(KRX 키) |
| KIS 실시간 지수·섹터(표면 `index_live`) | HOT 10s(표면 데몬) | CONTEXT_ONLY(표시) | 판단 입력은 레짐 캐시가 담당 | LIVE(조립) |
| 섹터 플로우(EOD) | COLD EOD 배치 | CONTEXT_ONLY → DAT-15 승격 후보 | 전파 맵의 KR 측 원자료 | LIVE(조립) |
| 한국 실적 캘린더 | WARM 300s + 08:30 강제 | **EVENT_TRIGGERED**(실적일 강제 재평가·이벤트 창 다이얼 0.5) | STR-10 | LIVE(조립) |
| 한국 매크로 캘린더 · ECOS · 관세청 | COLD 24h / 6h / 12h | **CONTEXT_ONLY**(매크로 캘린더만 EVENT_TRIGGERED 사이징 다이얼) | 관세청 → DAT-4 PIT 백테스트 전 보조 배점만 | PARTIAL(플래그·키) |
| 야간시장(야후·바이낸스·하이퍼리퀴드·KIS 야간선물) | HOT 90~900s(표면) | **CONTEXT_ONLY** | 갭 예보·표시. PIT 스탬프 가장 촘촘(모범) | LIVE(조립) |
| FnSpace 컨센서스 · KIS 리서치 축 · DART 기업 재무·사업보고서·문서 계량·구조화 위험 | **ON-DEMAND**(분석 큐·관심종목 폴) | CONTEXT_ONLY(데스크 해설) · 구조화 위험은 RISK_ONLY 후보 | `rcept_dt > as_of` 컷 있음(모범) | ON-DEMAND(큐) |
| DART 심층 재무(core screen) | COLD 배치 | CONFIRMATORY(HIDDEN_GEM ① · ACCUMULATE 편입 자격) | 스크립트 전용 | SCRIPT-ONLY |
| 네이버 리포트 수집(→ `data/inbox`) | ON-DEMAND | **CONFIRMATORY**(HIDDEN_GEM ② 소외 = 리포트 0건 판정) | 커버리지 유무만, 내용은 CONTEXT | PARTIAL |

## 2. US 배정

| 원천 | 온도 | 역할 | 근거·조건 | 현재 상태 |
|---|---|---|---|---|
| yfinance 일봉 벌크 · US 일봉 원장(10년) · 백필 | COLD 21:00 슬롯 → WARM | **REQUIRED** | 비공식 API 구조적 WARN · 미래 봉 컷 = 품질 관문 · `pit_cutoff` | LIVE / SCRIPT(백필) |
| NASDAQ 유니버스 · KIS 심볼 마스터 · US 섹터(12) | COLD 일 1회 | **REQUIRED**(하드 필터·섹터 SSOT) | 전파 맵 US 노드 | LIVE(조립) |
| US 팩터 모멘텀 · 시장폭 · 지수 히스토리 | COLD → WARM | **REQUIRED**(등급·레짐) | US 는 screener/support 축 부재 → A 등급 구조적 불가(§3-3) → `scan.us_screener_layer` MISSING 은 **OFF 확정**(미장에 검색식 층 없음) | LIVE(조립) |
| KIS 미국 시세(현재가·세션 체결·일/분봉) | **HOT** 10s(섀도우·주문 러너) · 스캔 REGULAR | **REQUIRED** | 정규장 관측만 판정, 장외는 평가가만 · **spread·RVOL 각인 없음 → RiskEngine US 미적용(DAT-12)** | LIVE(섀도우) |
| KIS 미국 실시간 지수·섹터(표면) | HOT 60/300s | CONTEXT_ONLY | | LIVE(조립) |
| US 마켓 클락·캘린더 · 틱·비용 모델 | 매 틱 | **REQUIRED**(세션 게이트·비용) | | LIVE(조립) |
| SEC EDGAR 8-K 인덱스 | COLD 일 1회(워커) → 후보 HOT | **EVENT_TRIGGERED**(가중 0, Research Gate `INFORMATION_EVENT` 트리거) | `filed_at`·`acceptance` 보유 = PIT 모범 | LIVE(조립) |
| SEC companyfacts · core screen | COLD 일 1회 | **CONFIRMATORY**(US HIDDEN_GEM ①·ACCUMULATE 자격) | | LIVE(조립) |
| SEC Form 4(내부자) | ON-DEMAND → 보유 종목은 WARM 승격 권장 | **CONFIRMATORY**(US HIDDEN_GEM ③, Cohen-Malloy-Pomorski [C]) | 루틴 매수 제외·정보 가용일 +3일 정렬 | ON-DEMAND(큐) |
| SEC 13F · N-PORT · FTD · 13D/G · 리서치 파생 · 공식 섹터 | ON-DEMAND(분석 큐·스크립트) | CONTEXT_ONLY(13F 지연 [U]) · FTD·13D 는 ACCUMULATE 예외 A(강제매도 판정) 재료 = EVENT_TRIGGERED 후보 | 가중 0 유지 | ON-DEMAND/SCRIPT |
| SEC 기업 공시·EDGAR 원문 | ON-DEMAND | CONTEXT_ONLY(해설) | | ON-DEMAND |
| FINRA 공매도 | ON-DEMAND → 일 1회 WARM 권장 | **CONFIRMATORY**(저공매도+고거래 롱 필터, Boehmer [C]) | 현재 분석 큐에만 — 스캔 경로 승격 = 가설 있음 | ON-DEMAND |
| Finnhub(실적 캘린더·지표) | WARM 300s + 큐 | **EVENT_TRIGGERED**(실적일) + **CONFIRMATORY**(PEAD S05 서프라이즈) | 발표 전 저장 추정치만 서프라이즈 계산 | PARTIAL(키) |
| FRED · 공식 매크로 발표 · 매크로 반응 · Polymarket · VIX 기간구조 | COLD 24h / 900s / 3600s | **CONTEXT_ONLY** · 매크로 발표만 EVENT_TRIGGERED(이벤트 창 다이얼) | Polymarket 코드에 CONTEXT_ONLY 명시 | LIVE / PARTIAL |
| Alpha Vantage(뉴스 감성·put/call) · AAII · SPDR 보유 | COLD 일 1회(플래그) | **CONTEXT_ONLY**(STRATEGY §9 제외 목록 — 표시 전용, 가중 0) | 무료 25콜/일 예산 | PARTIAL/SCRIPT |
| **Bigdata MCP**(실적 서프라이즈·애널리스트 타깃·뉴스 감성) | ON-DEMAND(Research Gate 라우팅 후) | **CONTEXT_ONLY** — 후보 삭제·순위·사이징 변경 0 | PoC 실측: 839 → DEEP 126/LIGHT 210/NO 503, VALID 432/UNKNOWN 354, 5배치 26~47s. analyst_revision 은 durable 스냅샷 축적 전 PENDING | **PoC-only**(코어 import 0) |
| **Alpaca**(스냅샷·옵션 체인) | HOT 후보(100종목 ≈1s) | 현재 CONTEXT_ONLY · **DAT-12 US spread/RVOL 생산자 후보**(스냅샷에 호가 포함) → 검증 시 REQUIRED 승격 | 옵션 축 역할은 U13 | **PoC-only** |

## 3. 공통 · PIT 계약

- 실질 PIT 기제 = **`pit_cutoff`**(55파일 308회): 스캔 1회당 1 컷오프 → 후보·증거 전파 → `bar_integrity.LOOKAHEAD` 판정. Brain 카탈로그가 전제한 **축별 `available_at` 은 현재 코드에 없다**(`shadow_lifecycle.py` 1회뿐).
- **권장 계약(결정 필요 §4-a)**: 봉·시세 = `pit_cutoff` 유지(완료봉 규칙으로 충분) · **이벤트성 원천(공시·뉴스·실적·매크로 발표·8-K)만 `available_at` 필드 도입** — KR DART 는 접수 시각이 없어 "시각 없는 당일 공시 = 다음 세션부터"(DAT-11), US SEC 는 `acceptance` 를 그대로 `available_at` 으로.
- KR/US 비대칭: US 공시는 접수 시각 보유(모범), KR 은 일자만. 전파 맵(DAT-15)·이벤트 인텔리전스는 이 차이를 시장별 `available_at` 해상도 메타로 실어야 한다.
- 측정 자리 없는 축(`EV_NONE`): `scan.turnover`·`scan.liquidity_floor`·`scan.us_universe`·`entry.rvol_band`·`entry.spread_bps`·`manage.*` 20축 — REQUIRED 로 배정된 축 중 `entry.spread_bps`·`entry.rvol_band` 는 각인 추가가 선행(DAT-14).

## 4. 결정 필요 (대표님)

| # | 결정 | 권장 |
|---|---|---|
| a | PIT 계약: 전 축 `available_at` 도입 vs `pit_cutoff` 유지 + 이벤트성 원천만 `available_at` | **후자** — 봉은 완료봉 규칙이 이미 PIT, 이벤트성 5원천만 필드 추가(DAT-11 수리와 같은 작업) |
| b | KRX 공매도 잔고 인박스(수동 CSV) 자동화 여부 | KRX 공표 시차 확인(U9) 뒤 결정. 그 전엔 CONFIRMATORY 가중 0 이라 수동 유지 무해 |
| c | `env/trade.env` 에 있으나 코드 소비자 0 인 키 5종(`NEWS_API_KEY`·`POLYGON_API_KEY`·`TIINGO_API_KEY`·`TWELVE_DATA_API_KEY`·`SIM_FIN_API_KEY`) | §9 "가설 없는 데이터 수집 금지" — 키별 가설을 적어 주시면 배정, 없으면 OFF 로 표기(키 삭제는 env 작업이라 대표님) |
| d | Alpaca 를 US spread/RVOL 생산자(DAT-12)로 승격 검증 시작 여부 | **시작** — PoC 실측 100종목 ≈1s 로 HOT 온도 충족, KIS US 시세의 호가 공백을 메움 |
| e | Form 4·FINRA 를 분석 큐(ON-DEMAND)에서 스캔 경로(WARM 일 1회)로 승격 | 승격 — 둘 다 [C] 근거 있는 CONFIRMATORY. 가중은 여전히 0 |
| f | Bigdata/Alpaca PoC 를 `stockbot/` 코어에 어느 시점에 들이나 | S7(Strategy Package)·Research Gate CONTEXT_ONLY 계약 확정 후. 그 전엔 PoC 폴더 유지 |

## 5. MISSING · OFF 확정

- `scan.us_screener_layer` → **OFF**(미장 검색식 층 없음, 등급 축 분모 제외 유지).
- `score.premarket_range` → S07 `absent` 선언 재판정은 STR-17/DAT-14 ④ 소관(실데이터 40% 채움과 선언 불일치).
- Brain `DATA/05` 옵션·`07` short flow·`09` 매크로 심화·`10` semantic 은 KR/US 모두 **가설 등록 전 OFF**(U13·DAT-16).

## 6. 미확인 (inventory §7 승계)

실산출·채움률 미probe · FnSpace 키 이름 · `us_index_history` PIT 필드 · `KOSDAQ_INDEX_ISCD`·`ARM_R` 소비처 · provider 별 rate limit 실측 · 공매도 잔고 CSV 최근 투입일.

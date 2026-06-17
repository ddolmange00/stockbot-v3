# V2 분석 기능 카탈로그 — V3 채택 평가

> 출처: V2(`/Users/ljm/STOCKBOT_V2`)·V2_1 전수 탐색(5 Explore 에이전트, 2026-05-31).
> ⚠️ 평가 기준 = **V3 제약**: KR 시장 · 반(反)과적합 · hard filter↔soft score 분리.
> ✅ **자격증명 승계(2026-05-31 확정)**: V3=V2 후속이므로 V2 `.env`의 키를 승계 사용. 실제 보유 확인(값 미출력): **`DART_API_KEY`(KR 재무)·`BOK_API_KEY`(KR 매크로)·`NEWS_API_KEY`·`FRED_API_KEY`·Discord 채널IDs·Telegram·KIS 실/모의키** 모두 존재. → DART/BOK 의존 기능이 "data-gated"에서 "가능"으로 상향.
> ⚠️ **단, V2 monolithic .env를 통째 복사 금지**: V3 존재 이유 자체가 "Discord/주문 키 혼합 → 분리"(boot guard). 키는 **프로세스별로 분류 주입** — discord=데이터읽기키(DART/BOK/NEWS/Discord)+KIS 읽기전용(계좌번호 없음), trader=KIS 모의/주문. 주문 가능 여부는 env 토글이 아니라 `TradingSystemMode`로만 결정한다.
> ⚠️ "키 있음 ≠ KR 유용": Finnhub/Polygon/Tiingo/AlphaVantage/NewsAPI(영문)=US 전용. KR 매크로는 BOK.
> ⚠️ V2의 alpha 수치는 **V2 자체 주장**이며 V3에서 재검증 전엔 운영 결정 근거로 쓰지 않음(원칙 G).
> 데이터 가용성 표기: 🟢 keyless 즉시 / 🟡 KIS키(실측 필요) / 🔴 외부키·미보유(DART/FRED/yfinance 등) / ⛔ US 전용.

---

## TIER 1 — 즉시 채택 후보 (V3 제약 통과 + 고차별성)

### 1. KRX 투자자 수급 (외국인/기관 순매수) 🟢 — **최우선**
- **무엇**: KRX 투자자별 일별 순매수(외인/기관/개인) → z-score + smart money signal(-3~+3). 외국인 N일 연속 순매수 streak + 가속.
- **데이터**: KRX MDCSTAT0210 / **pykrx keyless 무료**, T+1.
- **V2**: `data/providers/krx_investor_flow.py`, `pipeline/scanners/foreign_buying_streak.py`, `kr_foreign_inst_streak.py`
- **왜 최우선**: V3에 **전혀 없는** 신호축. KR 고유 alpha(외국인 수급=KR 시장 특성). keyless라 데이터 의존 0. 차트 신호와 직교(독립 정보).
- **V3 적용**: pykrx 어댑터 → BarData에 `foreign_net_streak`/`inst_net` 류 필드 추가 또는 별도 soft 신호. 진입 게이트 아닌 **soft 가점**으로(원칙: hard/soft 분리).

### 2. 시장 레짐 게이트 (VKOSPI) 🟢/🟡
- **무엇**: 지수 20MA 위치 + VKOSPI zone → bull/neutral/bear + 강도. VKOSPI≥30 패닉 시 신규진입 kill, <18 회복(히스테리시스).
- **데이터**: VKOSPI(fdr/KRX 🟢) + 지수(pykrx/KIS).
- **V2**: `engine/market_regime.py`(fetch_index_regime, fetch_vkospi), kill switch 연동.
- **왜**: V3 trader엔 kill_switch 있으나 **스캐너엔 레짐 게이트 없음**. 모든 스캔/진입의 기본 컨텍스트. 약세장 스캔 노이즈 차단.
- **V3 적용**: 스캔 컨텍스트로 regime 주입 → 아키타입 quota·soft 가중을 regime별로. trader kill과 중복 주의(단일 SSOT).

### 3. 섹터 로테이션 (5d Relative Strength) 🟡
- **무엇**: 섹터별 5일 상대강도 percentile → 주도 섹터 종목 가점, 약세 섹터 회피.
- **데이터**: KIS 업종지수(🟡 실측) 또는 섹터 ETF(fdr 🟢).
- **V2**: `engine/sector_rotation.py`, `kr_sector_rotation.py`, `pipeline/scanners/sector_macro.py`
- **왜**: 테마 주도주 선별. 차트+수급과 직교하는 맥락 축.
- **V3 적용**: soft 가점. KIS 업종 endpoint 실측 필요(probe 항목 추가).

### 4. 신호 엔진 = specialist 아키타입 (차트 only) 🟢 — **분석 엔진 설계의 답**
앞서 "specialist 엔진 설계 필요"라던 그 자리에 들어갈 **V2 검증 로직**(추정 아님):
- **VCP Pivot** (Minervini, 거래량 dryup+7일 고점 돌파): 순수 일봉 🟢. `microstructure.py`
- **Oversold Bounce** (Connors RSI(2)<10 반전): 순수 일봉 🟢. `mean_reversion.py`
- **Gapdown Recovery** (-5% gap + close>open 반전): 일봉 🟢, KR ±30% 가격제한 내. `mean_reversion.py`
- **ORB Breakout** (첫 30분 고점 돌파+거래량): **분봉 필요 🟡→월요일 probe 게이트**. `microstructure.py`, `orb_breakout.py`
- **VWAP Reclaim**: 분봉 필요 🟡, 시간대 제약. `microstructure.py`
- **왜**: V3 specialist는 liquidity/regime만 실구현·나머지 stub. 이 4~5개가 **stub을 채울 검증된 archetype 로직**. VCP/oversold/gapdown은 일봉이라 오늘도 가능, ORB/VWAP는 분봉 probe 후.

### 5. Confluence (RR≥3 다중신호 수렴) 🟢
- **무엇**: 2+ 카테고리 신호 교집합 + RR≥3 메타신호. **soft weighting**(매직넘버 회피).
- **데이터**: 타 신호 출력만(데이터 추가 0).
- **V2**: `pipeline/scanners/confluence.py`(G1)
- **왜**: V3의 "family score 집계" 철학과 정합. 단일 신호보다 교집합이 정밀. 랭킹 stage에 적합.

---

## TIER 2 — 개념은 채택, 데이터 경로 결정 후 (data-gated)

### 6. 펀더멘털 품질 (Piotroski F-Score / SUE-PEAD / CANSLIM) 🟢 (DART 키 승계로 가능)
- **무엇**: Piotroski 9항목 회계 품질 / 분기 어닝 서프라이즈 드리프트 / EPS YoY 성장.
- **데이터**: **DART API — V2 `DART_API_KEY` 승계로 즉시 가능**. V2에 `dart_api.py`+`dart_cache.py`(SQLite, 30일 TTL) 완비.
- **V2**: `engine/sue_pead.py`, `_kr_fundamentals_lib.py`, `pipeline/scanners/fundamentals.py`, `data/providers/dart_api.py`, `engine/dart_cache.py`
- **판단**: TIER1 승격 가능. 개념 최상급(중기 후보 품질 근간) + 데이터 경로 확보. 단 SUE는 consensus EPS 부재로 YoY proxy(Bartov-Krinsky 2002) 사용. DART 캐시 재사용 권장(rate-limit).
- **V3 적용 시**: F-Score를 binary gate(F≥7) 아닌 **soft decile 가중**으로(V2 안티패턴 회피).

### 7. 한국어 뉴스 감성 + 부정뉴스 차단 🟢(로직) / 🔴(뉴스 소스)
- **무엇**: 한국어 호재/악재 키워드 사전 → ±가점, 상장폐지/회계부정 등 부정뉴스 즉시 차단.
- **데이터**: 키워드 로직은 keyless 🟢. **뉴스 소스 수집(RSS/크롤/GDELT)은 미구축 🔴 + 노이즈 큼**.
- **V2**: `engine/kr_news_alpha.py`, `engine/reactive/news_integration.py`, V2_1 `catalyst.py`(N0~N5)
- **판단**: 부정뉴스 차단(상폐/감리)은 안전장치로 가치 높음. 호재 감성은 노이즈·과적합 위험. **뉴스 소스 파이프라인이 본 작업**(키워드는 쉬움). 우선순위 중. 한국어라 FinBERT(영문) 무관.

### 8. 변동성 기반 동적 SL/TP 🟢/🟡
- **무엇**: VKOSPI/종목 변동성 percentile → SL/TP 거리 ×0.8~×2.0.
- **데이터**: VKOSPI 🟢 + 종목 OHLC.
- **V2**: `engine/volatility_regime.py`
- **판단**: 스캐너 아닌 **trader 포지션 관리** 영역(V3 RiskSizer/stop_manager와 겹침). 스캐너 listup엔 부차. trader 쪽에서 별도 검토.

---

## TIER 3 — 보류/기각 (V3 제약 불통과)

| 기능 | 사유 |
|---|---|
| 13F 펀드 추적 | ⛔ US 전용(SEC 13F). KR 동등자료 없음. |
| SEC Form4 내부자 클러스터(US) | ⛔ US 전용. (KR 내부자는 DART elestock, 🔴 키+스크래핑) |
| FinBERT 감성 | 영문 전용. KR 뉴스엔 무용. |
| Mohanram G-Score / Beneish M / Sloan | 🔴 yfinance·정밀 현금흐름 의존. KR 데이터 난이도 높음, 한계효용 낮음. |
| Macro Regime SSOT (FRED) | FRED(US)는 글로벌 리스크온/오프만. **단 `BOK_API_KEY` 승계로 KR 매크로(기준금리·CPI·yield) 신규 구현 가능** → TIER2 후보로 상향(BOK ECOS 어댑터 신규). |
| Pullback MA20(B2) | **V2 자체 폐기권장**(Sharpe 음수). 채택 금지. |
| 월가식 100점 QualityScore | V3 철학과 정면 충돌(단일 100점·매직넘버). 기각. |

---

## V2 스코어링 안티패턴 — V3가 **절대 답습 금지** (가드레일)

V2의 신호 엔진은 풍부하나 스코어링은 매직넘버 중심. 이미 V3 방침이지만 카탈로그로 못박음:
1. **매직넘버 binary gate**(F≥7, bonus ±5pt 고정) → V3는 soft decile/percentile 가중.
2. **단일 100점 종합점수**(축 간 상충 은폐) → family별 독립 계산.
3. **hard/soft 혼동**(품질 gate + bonus 혼용) → hard=거래불가만, soft=나머지 전부 rank.
4. **N/A→0 동일화**(결손과 "정말 0" 구분 불가) → N/A flag 분리 + 결손 많으면 confidence 하향.
5. **과넓은 parameter grid**(과최적화/PBO) → grid 크기 vs train/test 자동 점검.

---

## 종합 우선순위 (V3 관점, 제 판단)

1. **KRX 수급(외국인/기관)** 🟢 — keyless·KR고유·V3 부재축. 가성비 최고.
2. **신호 엔진 4종(VCP/oversold/gapdown/confluence)** 🟢 — specialist stub을 채울 검증 로직. 일봉이라 오늘도 가능.
3. **시장 레짐(VKOSPI) 게이트** 🟢 — 스캔 컨텍스트.
4. **섹터 로테이션** 🟡 — KIS 업종 probe 후.
5. **펀더멘털(Piotroski/SUE)** — 데이터 경로(DART vs KIS재무) **대표님 결정 후**.
6. **한국어 부정뉴스 차단** — 뉴스 소스 파이프라인이 본 작업.

ORB/VWAP/섹터/KIS재무 = 월요일 KIS probe에 데이터 실측 항목 추가 대상.

---

## 추가 데이터 소스 후보 (V2 외 신규, 무료/저비용 ₩10k/월 한도)

> 결론 먼저: **KR은 무료 스택(KIS+DART+KRX+pykrx+BOK+Naver)이 거의 완비. ₩10k/월로 새로 살 만한 KR 알파 데이터는 사실상 없음**(컨센서스·기관 펀더멘털은 ₩10k 훨씬 초과). → 무료 KR 소스부터 최대화하고, 유료는 보류 권장.
> ⚠️ 원칙: 데이터 추가 ≠ 품질 향상. 소스마다 과적합/노이즈 위험. **reject_tracker로 "이 소스가 놓친 기회를 실제 회수하나" 측정 후 채택**(원칙 G).

### 🟢 무료 — 추가 가치 높음 (지금 당장 후보)

| 소스 | 제공 데이터 | 비용 | KR 가치 | 비고 |
|---|---|---|---|---|
| **KRX 공매도/대차잔고** | 종목별 공매도 잔고·대차잔고 추이 | 무료(data.krx.co.kr / pykrx 추정) | **HIGH** | short squeeze 신호 + 공매도 급증=리스크. V2도 약함. **impl 시 pykrx 함수명 확인** |
| **KRX 투자경고/위험/관리종목/단기과열 지정** | 거래소 제재·경고 지정 종목 | 무료(KRX) | **HIGH(필수 risk filter)** | 관리종목·투자위험 = 후보서 hard 제외. 싸고 강력. |
| **Naver 검색 API (뉴스)** | 한국어 뉴스 검색(종목명 쿼리) | 무료(Naver Developers 등록, rate-limit) | **HIGH** | V2의 "KR 뉴스 소스 부재" 정확히 해결. kr_news_alpha 키워드와 결합. |
| **pykrx 투자자 수급** | 외국인/기관/개인 일별 순매수 | 무료 | **HIGH** | TIER1 #1의 데이터 경로. keyless. |
| **Google Trends (pytrends)** | 종목/테마 검색 관심도 | 무료 | LOW-MED | 리테일 관심 proxy. 노이즈 큼. 보조만. |

### 🟡 유료지만 ₩10k 내 가능성 (확인 필요)

| 소스 | 제공 | 추정 비용 | 판단 |
|---|---|---|---|
| deepsearch / 뉴스 sentiment API | 한국어 뉴스+감성 정제 | 변동(확인 필요) | Naver 무료로 대체 가능하면 불필요. 가격 확인 후. |
| 데이터 API 유료 티어(reliability/rate-limit) | 기존 무료 API의 상위 한도 | ~₩10k대 | 새 알파 아님(안정성만). 운영 단계서 검토. |

### 🔴 ₩10k 초과 (KR 알파의 진짜 유료 영역 — 현재 보류)

- **컨센서스 EPS/목표주가** (FnGuide·WiseReport·Quantiwise): SUE numerator 갭을 메우는 유일한 데이터지만 **기관용, 월 수십~수백만원**. ₩10k 불가 → SUE는 YoY proxy로 우회(TIER2 #6).
- **기관 펀더멘털·퀀트 팩터 DB**: 동일하게 기관 가격대.

### US 측 (V2 키로 이미 커버)
- Finnhub(어닝)·Polygon·Tiingo·AlphaVantage·FRED — 보유. US→KR 전이 신호에만 보조 사용. 신규 구매 불필요.

### 권고
1. **돈 쓰지 말 것** — KR ₩10k 티어에 살 만한 알파 데이터 없음. 무료 KRX(공매도·관리종목)+Naver 뉴스부터.
2. 신규 무료 소스도 **reject_tracker 검증 통과분만** 본채택(노이즈·과적합 차단).
3. 컨센서스 EPS가 정말 필요해지면 그때 기관 데이터 비용을 별도 의사결정(현 단계 아님).

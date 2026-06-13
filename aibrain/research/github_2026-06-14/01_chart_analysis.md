# 차트분석 · 패턴인식 · 기술적 분석 — GitHub 핫 리포 (2026-06-14 수집)

> 수집 도구: `gh search repos` (실제 메타데이터 직접 추출). 모든 수치는 gh 출력 복붙.
> STOCKBOT V3 차트패턴 16종 비교·개선 목적.
> 수집 키워드: "chart pattern recognition", "candlestick pattern", "technical analysis python",
> "chart pattern detection", "harmonic patterns trading", "support resistance detection",
> "technical indicators library", topic:technical-analysis, "zigzag swing high low",
> "vcp volatility contraction pattern"

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ | 언어 | 최근활동 | 한줄 설명 | V3 관련성 |
|---|---|---|---|---|---|
| [wilsonfreitas/awesome-quant](https://github.com/wilsonfreitas/awesome-quant) | 26,760 | HTML | 2026-06-13 | 퀀트 라이브러리 큐레이션 목록 | 도구 탐색 인덱스 |
| [AI4Finance-Foundation/FinGPT](https://github.com/AI4Finance-Foundation/FinGPT) | 20,484 | Jupyter | 2026-06-13 | 금융 LLM 오픈소스 | LLM 브리핑 참고 |
| [TA-Lib/ta-lib-python](https://github.com/TA-Lib/ta-lib-python) | 12,037 | Cython | 2026-06-13 | TA-Lib C 코어 Python 래퍼, 150+ 지표+캔들 패턴 | 캔들스틱 60종 rule-based |
| [CryptoSignal/Crypto-Signal](https://github.com/CryptoSignal/Crypto-Signal) | 5,577 | Python | 2026-06-13 | 기술분석 자동매매 봇 | 크립토 중심, 아키텍처 참고 |
| [bukosabino/ta](https://github.com/bukosabino/ta) | 5,095 | Jupyter | 2026-06-13 | Pandas/Numpy 43종 지표 라이브러리 | VWAP·MFI·RSI 등 지표 단일소스 참고 |
| [JerBouma/FinanceToolkit](https://github.com/JerBouma/FinanceToolkit) | 4,959 | Python | 2026-06-13 | 투명한 금융분석 툴킷 | 측정·지표 설계 참고 |
| [zvtvz/zvt](https://github.com/zvtvz/zvt) | 4,173 | Python | 2026-06-13 | 모듈형 퀀트 프레임워크 | 스캐너 파이프라인 구조 참고 |
| [ta4j/ta4j](https://github.com/ta4j/ta4j) | 2,444 | Java | 2026-06-11 | Java 기술분석 라이브러리 | 지표·룰 설계 참고 (언어 다름) |
| [anandanand84/technicalindicators](https://github.com/anandanand84/technicalindicators) | 2,441 | JavaScript | 2026-06-12 | TypeScript 기술지표+패턴인식, 브라우저 실행 가능 | v2에 패턴인식(v3에서 제거) |
| [peerchemist/finta](https://github.com/peerchemist/finta) | 2,257 | Python | 2026-06-10 | Pandas 기반 일반 기술지표 | 지표 구현 참고 |
| [kieran-mackle/AutoTrader](https://github.com/kieran-mackle/AutoTrader) | 1,266 | Python | 2026-06-12 | 자동매매 시스템 (백테스트→라이브) | 전체 시스템 아키텍처 참고 |
| [cinar/indicator](https://github.com/cinar/indicator) | 1,152 | Go | 2026-06-13 | Go 80+ 지표+백테스팅+AI(MCP) 통합 | Connors RSI·Chandelier Exit 구현 참고 |
| [freqtrade/technical](https://github.com/freqtrade/technical) | 1,011 | Python | 2026-06-11 | Freqtrade용 지표 컬렉션 | 지표 커스텀 확장 패턴 참고 |
| [atilaahmettaner/tradingview-mcp](https://github.com/atilaahmettaner/tradingview-mcp) | 3,099 | Python | 2026-06-13 | TradingView 실시간 스크리닝+캔들 패턴+Claude 통합 | MCP 패턴 스크리닝 아키텍처 참고 |
| [stockalgo/stolgo](https://github.com/stockalgo/stolgo) | 328 | Python | 2026-06-13 | 가격행동(Price Action) 백테스팅 API, no look-ahead | 지지/저항 API 설계 직접 참고 |
| [hackingthemarkets/candlestick-screener](https://github.com/hackingthemarkets/candlestick-screener) | 652 | Python | 2026-06-13 | TA-Lib+Flask 캔들 패턴 웹 스크리너 | 스크리너 파이프라인 구조 참고 |
| [SpiralDevelopment/candlestick-patterns](https://github.com/SpiralDevelopment/candlestick-patterns) | 530 | Python | 2026-06-02 | 일본식 캔들스틱 18종 순수 Python 검출기 | 캔들 rule-based 비교 |
| [Omar-Karimov/ChartScanAI](https://github.com/Omar-Karimov/ChartScanAI) | 159 | Python | 2026-06-06 | YOLOv8로 차트 이미지에서 Buy/Sell 패턴 검출 | DL 접근법 비교 |
| [BennyThadikaran/precise-patterns](https://github.com/BennyThadikaran/precise-patterns) | 18 | Python | 2026-06-02 | 실시간 차트패턴 검출, 이벤트 드리븐 pivot 파이프라인 | pivot 검출 아키텍처 직접 참고 |
| [laclance/go-sr](https://github.com/laclance/go-sr) | 0 | Go | 2026-05-20 | 결정론적 지지/저항 검출 (look-ahead-safe, ATR zone, 멀티타임프레임) | S/R 구현 철학 직접 참고 |

---

## 2. 주목 리포 심층 (top 8)

### TA-Lib/ta-lib-python (⭐12,037)
- **무엇**: 산업 표준 C 라이브러리(ta-lib)의 Python Cython 래퍼. 150+ 지표와 **캔들스틱 패턴 60종** (Doji, Hammer, Engulfing, Morning Star 등) 제공.
- **검출 방식**: 완전 rule-based. C 코어가 OHLCV 배열을 받아 integer signal(`-100`=bearish, `0`=없음, `+100`=bullish)을 반환. 룩어헤드: 각 함수는 `lookback` 값을 반환해 필요 최소 기간 명시 — 이론적으로 look-ahead-safe하나 사용자가 슬라이싱을 잘못하면 누수 가능.
- **V3 적용 포인트**: V3는 현재 _swings.py 기반 구조적 패턴(더블탑·H&S 등)에 집중하고 있어 캔들스틱 단봉/복합봉 패턴(망치·잉걸핑·모닝스타)은 미구현 상태. TA-Lib의 캔들 패턴 60종을 `specialists/candlestick_patterns.py`로 래핑하면 단기 반전/계속 신호를 vote로 추가할 수 있음. **직접 의존성 추가 없이** TA-Lib함수를 `_context_vote` 패턴으로 참고 가능.

### bukosabino/ta (⭐5,095)
- **무엇**: Pandas/Numpy 순수 Python 기술분석 라이브러리, 43종 지표 (Volume/Volatility/Trend/Momentum/Others).
- **검출 방식**: 각 지표를 클래스·함수 두 형태로 제공. VWAP·Bollinger·ATR·RSI·MACD·Ichimoku 등 표준 지표 전부 포함. Pandas 시리즈 반환으로 V3 파이프라인과 자연 통합.
- **V3 적용 포인트**: V3의 `KisIndicatorFeed`가 현재 KIS REST에서 ATR/VWAP을 직접 계산하는데, 이 라이브러리의 구현과 공식 대조해 계산 정확성 검증 가능. 특히 `AverageTrueRange`·`VolumeWeightedAveragePrice` 구현이 V3 ATR sizer의 look-ahead-safe 여부를 교차 검증하는 기준으로 활용 가능.

### stockalgo/stolgo (⭐328)
- **무엇**: "가격행동 퍼스트" 백테스팅 API. `pa.resistance(21)`, `pa.crosses_above()` 같은 선언적 API로 지지/저항·브레이크아웃·캔들 행동을 서술하고 백테스팅.
- **검출 방식**: rule-based, `ctx.data`가 현재 봉까지만 노출 → **구조적 look-ahead 차단**. `fill_on="close"` 또는 `next_open` 선택으로 체결 시점 명시. `pa.preset.consolidation_breakout(7)` 같은 사전 정의 셋업 제공.
- **V3 적용 포인트**: V3 워치리스트 풀백 진입(`PULLBACK_LIMIT`) 설계와 직접 대응. 특히 **"가격이 지지선에 닿으면 진입"을 `pa.crosses_above(pa.support(N))`으로 표현**하는 선언적 접근법은 V3의 `_watcher.py` 트리거 조건 가독성 개선에 참고 가능. 단 V3는 KIS 라이브 피드 기반이라 직접 의존 불가 — 설계 철학 참고.

### atilaahmettaner/tradingview-mcp (⭐3,099)
- **무엇**: TradingView 실시간 스크리닝+캔들 패턴+Bollinger Bands 지능화. Claude Desktop MCP 통합. 멀티 거래소(Binance/KuCoin/Bybit+) 지원.
- **검출 방식**: TradingView API 래핑 + rule-based 캔들 패턴. 실시간 스크리닝 파이프라인.
- **V3 적용 포인트**: V3의 Discord bot + MCP 구조와 유사. 캔들 패턴 스크리닝을 MCP 도구로 노출하는 아키텍처가 V3의 `P8-4 /brief` 커맨드 확장에 참고 가능. **단 TradingView 의존은 V3 KIS 아키텍처와 충돌 — 아키텍처 참고만**.

### SpiralDevelopment/candlestick-patterns (⭐530)
- **무엇**: 일본식 캔들스틱 패턴 18종(Hammer, Doji, Engulfing, Morning Star 등) 순수 Python 검출.
- **검출 방식**: OHLCV DataFrame에 함수 1줄 호출 → bool 컬럼 반환. `is_reversed` 옵션으로 역순 DataFrame도 지원. TA-Lib 비의존, 설치 단순.
- **V3 적용 포인트**: V3가 차트패턴 16종을 _swings.py 기반으로 구현했으나 **단봉·복합봉 캔들스틱 패턴은 완전히 미구현**. 이 라이브러리의 18종 구현 로직(open/close/high/low 비율 조건)을 참고해 `specialists/candlestick_micro.py`를 추가하거나, 기존 패턴 검출의 entry 정밀화(예: 더블바텀 저점에서 Hammer 확인)에 활용 가능.

### BennyThadikaran/precise-patterns (⭐18)
- **무엇**: 실시간 차트패턴 검출 Python 라이브러리. 이벤트 드리븐 아키텍처: `candle.close` 이벤트 → PivotDetector → PatternDetector.
- **검출 방식**: `PivotDetector`가 local high/low를 닫힌 봉 기준으로 emit → `PatternDetector`가 pivot 시퀀스로 패턴 인식. `CandleBuilder`·`MinuteAggregator`·`EODAggregator`로 멀티타임프레임 집계. 타입 안전 `TypedDict` 모델.
- **V3 적용 포인트**: V3 `_swings.py`의 pivot 검출 구조와 직접 비교 대상. 주요 차이: precise-patterns는 **이벤트 드리븐**으로 라이브 스트림에 최적화됐고, V3 `_swings.py`는 **배치 기반 causal ATR zigzag**. V3의 현재 배치 접근이 KIS REST 기반에 맞지만, 라이브 스트리밍으로 전환 시 이 이벤트 버스 구조가 참고 모델. 현재 WIP(early stage) 상태.

### cinar/indicator (⭐1,152)
- **무엇**: Go 기술분석 라이브러리. 80+ 지표, 백테스팅, **MCP 통합** (AI 도구와 연동). 스트리밍(Go channels) 기반, Connors RSI·Chandelier Exit·Super Trend 포함.
- **검출 방식**: 스트림 기반 처리(Go channels). 각 지표는 설정 가능한 파라미터, 전용 CSV 테스트 데이터로 검증. 90%+ 커버리지, fuzz 테스트 포함.
- **V3 적용 포인트**: V3가 이미 `ConnorsRSI2` 합성을 구현했으나, cinar/indicator의 `ConnorsRsi` 구현과 공식 대조해 계산 정확성 교차 검증 가능. 특히 **`ChandelierExit`(V3 chandelier look-ahead-safe 구현 대조)**, **`SuperTrend`(추세 추적 신호, V3 trend_state.py 비교)** 구현이 참고 가치 높음. 언어는 Go이나 알고리즘 로직은 Python 포팅 가능.

### laclance/go-sr (⭐0, 신규·설계 우수)
- **무엇**: 결정론적 지지/저항 검출 Go 모듈. `ModeLegacy`(선 기반)와 `ModeZones`(ATR 기반 구간) 두 모드, look-ahead-safe, 멀티타임프레임 집계 헬퍼.
- **검출 방식**: `Compute(candles, opts)` → 닫힌 봉 기준 S/R 검출. Zone 모드는 pivot 확인 기반, 미래 봉 미사용(계약 명시). `NearSupport`/`NearResistance`: Zone 모드는 `2×zone 폭`·Legacy 모드는 `Tolerance×close` 임계로 "근접" 판단. `Tolerance <= 0`이면 fallback `0.002`.
- **V3 적용 포인트**: V3의 `level_confluence.py`(S3, `646b331`)가 지지선을 단일점→구간 zone으로 이미 전환했는데, `go-sr`의 ATR-aware zone 모드가 동일 설계 철학. **`NearSupport/NearResistance` 임계 기준**(`zone 폭 ×2`)은 V3 `compute_proximity`의 `ARMED/HOT` 등급 임계 검토에 직접 참고 가능. look-ahead-safe 계약 명시 방식(behavioral contract 문서화)은 V3 `_swings.py` 계약 문서화에 그대로 적용 가능.

---

## 3. V3 적용 아이디어 (측정 전제 — 원칙 G)

> 모든 아이디어는 **"측정 후 가중(measure-then-weight)"** 원칙 하에 제안됨.
> family 비운 상태로 forward verdict 측정 → DSR/PBO/purged-CPCV 통과 후에만 가중.

### 아이디어 1: 캔들스틱 단봉 패턴을 구조적 패턴의 Entry Trigger로 활용
V3 차트패턴 16종은 모두 멀티봉 구조적 패턴(더블탑·H&S·삼각형 등). 그러나 **패턴 완성 + 캔들스틱 확인봉(Hammer·Bullish Engulfing·Morning Star)이 동시에 나타나면 false breakout 필터 효과**가 있다는 것이 실무 컨센서스. 구현: `SpiralDevelopment/candlestick-patterns` 방식(OHLCV 비율 rule-based)으로 top-5 캔들 확인봉을 `specialists/candlestick_confirm.py`에 추가 → 기존 패턴 detector의 `additional_checks`에 opt-in으로 연결. **측정 전제**: 기존 패턴 vote와 독립 cohort로 forward lift 측정 후 채택.

### 아이디어 2: ATR 기반 지지/저항 구간(Zone) 임계 정교화
V3 `compute_proximity`의 HOT/WARM/COLD 등급이 현재 가격-레벨 단순 거리 비율 기반. `laclance/go-sr`의 `ModeZones`: NearSupport = 거리 ≤ `2 × zone 폭`(ATR 기반)은 **변동성 정규화된 근접도**를 제공. 구현: `classify_tier`에서 `zone_width = ATR_N × factor`를 명시적으로 사용하도록 수정 → 변동성 높은 종목이 ARMED 등급에 더 오래 머무는 문제 해소. **측정 전제**: 개정 전·후 proximity 분포와 forward outcome 비교.

### 아이디어 3: Connors RSI 공식 교차 검증
V3가 `Connors RSI2`를 이미 구현(`adf59fe`)했으나, `cinar/indicator`의 `ConnorsRsi` 구현(Go, 90%+ 커버리지, CSV 테스트 데이터)과 공식 수치 대조 검증이 미수행 상태. `/codex-quant`로 두 구현의 수식 일치 여부를 독립 검증할 때 cinar의 CSV 테스트 데이터를 황금표준으로 활용 가능. **즉시 실행 가능 — 추가 코드 없이 검증 가치만**.

### 아이디어 4: 다이아몬드 패턴(Diamond Top/Bottom) 검출 추가
Bulkowski 통계에서 Diamond Top은 하락반전 신뢰도 높은 패턴이나 V3 16종 미포함. 구조: 브로드닝 패턴(상하 확장) + 대칭삼각형(수렴) 조합 = Diamond. V3의 `_swings.py` + 기존 `ascending_triangle`·`broadening` 알고리즘을 조합해 구현 가능. **측정 전제**: 단독 forward verdict 코호트로 먼저 lift 측정.

### 아이디어 5: 이벤트 드리븐 Pivot 검출로 라이브 스트리밍 전환 대비
V3 현재 `_swings.py`는 배치 기반(전체 OHLCV → zigzag). `BennyThadikaran/precise-patterns`의 이벤트 드리븐 아키텍처(`candle.close` emit → PivotDetector → PatternDetector)는 KIS 분봉 스트리밍 환경에서 봉 마감마다 incremental 패턴 검출이 가능. 현재 스캐너가 정시 배치이나, 장중 라이브 피드(DASH-3 ATR 피드 이후)로 전환 시 이벤트 버스 구조가 **incremental 업데이트로 CPU/메모리 효율 대폭 개선** 가능. **현재는 설계 참고, 라이브 피드 구현 이후 재검토**.

---

## 4. 제외·주의 항목

| 리포 | 제외 이유 |
|---|---|
| Omar-Karimov/ChartScanAI (YOLOv8) | 이미지 분류 DL 접근 — OHLCV rule-based V3와 근본 다름. 학습 데이터 과적합 위험, KR 주식 비특화. 참고 가치 낮음 |
| tysoncung/crypto-chart-patterns | 크립토 전용, DL(Jupyter), 라이브 사용 불가 |
| CryptoSignal/Crypto-Signal | 크립토 전용 봇. KIS·KR 주식 구조와 무관 |
| anandanand84/technicalindicators v3 | 패턴인식이 v3에서 **제거됨**(v2에만 있음). README 명시 |
| AI4Finance-Foundation/FinGPT | LLM 금융 모델 — V3 LLM은 ollama advisor(주문권 0)로 이미 설계 완료, 추가 통합 불필요 |
| peerchemist/finta | 2026-06-10 활동 있으나 일반 지표만, V3 이미 필요 지표 구현 완료 |
| 선형회귀 기반 패턴 repos | srdeotarse/Linear-Regression-for-Stock-Chart-Pattern-Recognition 등 — Jupyter 실험, 비실무 |

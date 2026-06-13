# 시장분석 · 레짐감지 · 스크리너 — GitHub 핫 리포 (2026-06-14 수집)

> STOCKBOT V3 `breadth_health` · `RG-M1` regime cohort · 스캐너 funnel · regime별 안정수익 강화 목적.
> 수집 방법: `gh search repos` 키워드 9종 + `--topic stock-market` 병렬 검색 → dedupe → README 실측.
> **환각 0 원칙**: 아래 모든 수치·이름·URL은 `gh` 출력 원문에서 복붙. 미확인 항목 제외.

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ | 언어 | 최근활동 | 한줄 설명 | V3 관련성 |
|---|---|---|---|---|---|
| [bankrollhunter/market-breadth](https://github.com/bankrollhunter/market-breadth) | 227 | Python | 2026-06-11 | 미국주/A주 시장 폭(MA cross·breakout 전수 계산, MySQL+TA-Lib) | 높음 — 종목별 MA 돌파율 계산이 V3 breadth_health와 직접 동형 |
| [jeffreyrdcs/stock-vcpscreener](https://github.com/jeffreyrdcs/stock-vcpscreener) | 79 | Python | 2026-05-15 | VCP 패턴 스크리너 + 일별 시장 breadth 보고서 (yfinance) | 높음 — VCP 탐지 로직 + breadth 지표 파이프라인 참고 |
| [ajeeshworkspace/indian-trading-skills](https://github.com/ajeeshworkspace/indian-trading-skills) | 43 | Python | 2026-06-12 | NSE/BSE 10개 스킬: VCP 스크리너·FII/DII 플로우·시장 폭·시나리오 분석 | 높음 — 아시아 주식시장 breadth + VCP 5요소 스코어링 구조 |
| [cyhzzz/market-breadth-heatmap-skill](https://github.com/cyhzzz/market-breadth-heatmap-skill) | 42 | Python | 2026-05-20 | A주 86개 섹터 MA20 스탠딩비율 열지도(sckd.dapanyuntu.com API) | 중간 — 섹터별 MA20 돌파율 집계 방식이 V3 regime axis 아이디어 |
| [morristai/breadth.me](https://github.com/morristai/breadth.me) | 41 | Rust | 2026-01-18 | 섹터·팩터별 breadth 스코어 + 표준편차로 "시장 리스크 vs 섹터 로테이션" 분리 | 높음 — 스코어 분산(σ)으로 systemic risk vs rotation 구분 = V3 regime 분기에 직접 활용 |
| [tubakhxn/Market-Regime-Detection-System](https://github.com/tubakhxn/Market-Regime-Detection-System) | 106 | Python | 2026-06-12 | KMeans/HMM으로 Bull·Bear·Sideways 3-state 분류 (rolling vol + RSI + MA) | 중간 — 피처 구성(수익률+변동성+모멘텀)이 V3 regime 특성 엔지니어링 참고 |
| [LSEG-API-Samples/Article...MLBased](https://github.com/LSEG-API-Samples/Article.RD.Python.MarketRegimeDetectionUsingStatisticalAndMLBasedApproaches) | 61 | Jupyter | 2026-05-04 | Gaussian HMM + KMeans + GMM 비교, S&P500 성장/폭락 2-state, Refinitiv 데이터 | 중간 — GMM이 HMM보다 레짐 경계 부드러움, 단순 룰과 병행 비교 근거 |
| [issaz/signature-regime-detection](https://github.com/issaz/signature-regime-detection) | 40 | Jupyter | 2026-06-08 | Path signature(CWT 기반 비모수·비-Markov) 온라인 레짐 탐지, 논문 코드 | 낮음/참고 — 학술 frontier, 프로덕션 적용 어려우나 look-ahead-free 비모수 방법론 |
| [mina-fahim/FE800-Market-Regime-Detection](https://github.com/mina-fahim/FE800-Market-Regime-Detection) | 2 | Python | 2026-05-18 | HMM + Semi-Markov + Jump Model + ML(DeePM) 4종 비교 + 포트폴리오 배분 + walk-forward | 높음 — 모델 비교 구조 + walk-forward backtest engine이 V3 purged-CPCV와 설계 유사 |
| [euriska/opentrader](https://github.com/euriska/opentrader) | 7 | Python | 2026-06-13 | OVTLYR breadth + FRED 매크로 레짐(확장/둔화/수축/회복 4-state) + LLM 신호 + 멀티브로커 | 중간 — 4-state 매크로 레짐 + circuit breaker 설계, V3 RG 로드맵 참고 |

---

## 2. 주목 리포 심층 (top 7)

### 2-1. bankrollhunter/market-breadth (⭐227, Python)
**URL**: https://github.com/bankrollhunter/market-breadth

**레짐 감지 방식**: 룰 기반 (MA cross·breakout 이진 플래그 → 전체 종목 집계).

**구조**:
- 미국주: yfinance로 S&P500 전종목 일봉 → `us_get_daily.py`
- A주: Tushare API → `zh_get_daily.py`, MA20/60/120 돌파 여부 이진 계산
- MySQL에 `破线(MA하향)·交叉(크로스)·拐头(방향전환)` 3종 이벤트 플래그 저장
- SQL 집계로 섹터별·전체 시장 "몇 % 종목이 MA20 위" 시계열 출력

**breadth 산출 방식**: `COUNT(종목 close > MA20) / COUNT(전체)` → 0~100% 비율. 26섹터 분류(申万行业) 기반 섹터 breadth 분리.

**V3 관련성**: V3 `breadth_health`는 현재 KOSPI 지수 MA20 단일 시그널. 이 repo의 "종목별 MA20 돌파율 집계" 방식을 KOSPI 구성 종목 전체로 확장하면 지수가 아닌 **종목 수준의 진정한 breadth**(Advance/Decline 동형)를 얻을 수 있음.

---

### 2-2. jeffreyrdcs/stock-vcpscreener (⭐79, Python)
**URL**: https://github.com/jeffreyrdcs/stock-vcpscreener

**레짐 감지 방식**: 스크리너 자체는 VCP 패턴(Minervini 기준) 탐지. breadth는 지수 MA 기반 시장 필터로 사용.

**구조**:
- `StockVCPScreener` 클래스: `select_stock()` → `generate_report()` → Dash 앱 연결
- VCP 조건: 고점 대비 하락폭, 변동성 수축(Volatility Contraction), 볼륨 감소 연속 확인
- 시장 breadth 레포트를 일별 생성해 Dash에 노출 (https://jeffreyrdcs.pythonanywhere.com)

**V3 관련성**: V3 `specialists/cup_handle.py`(O'Neil), `_swings.py` 기반 차트패턴과 같은 계열. VCP 스코어 산출 파이프라인 구조(수축 횟수·깊이·볼륨드라이업·Pivot 근접도·RS) 참고 가능.

---

### 2-3. ajeeshworkspace/indian-trading-skills (⭐43, Python)
**URL**: https://github.com/ajeeshworkspace/indian-trading-skills

**레짐 감지 방식**: FII/DII 플로우 + 섹터 breadth + 시나리오(RBI금리/예산/유가/선거) 조합으로 시장 상태 판단.

**구조 (10개 스킬)**:
- **NSE VCP Screener**: 5요소 복합 스코어 = Trend Template(25%) + Contraction Quality(25%) + Volume Dry-Up(20%) + Pivot Proximity(15%) + Relative Strength(15%)
- **Market Breadth**: 종목수 기반 breadth + 섹터 강도
- **FII/DII Flow Tracker**: 외국인/기관 수급 방향 → regime 색채
- **Scenario Analyzer**: 18개월 확률 시나리오 (기준/강세/약세 3개) — 2008~2024 historical pattern DB 내장

**V3 관련성**:
- VCP 5요소 가중치 구성이 V3 measure-then-weight(family 비움 후 측정)를 적용할 때 가중치 설계 참고.
- FII/DII 플로우가 한국의 외국인/기관 매매 동향(신용잔고·broker_flow)과 구조적으로 동형 → `AB-0002 T4 KR 미시구조` 구현 시 참고.

---

### 2-4. morristai/breadth.me (⭐41, Rust)
**URL**: https://github.com/morristai/breadth.me (라이브: https://breadth.me)

**레짐 감지 방식**: 섹터·팩터별 breadth 스코어 + **표준편차(σ)**로 두 가지 시장 상태를 분리:
- σ 낮음 → **시장 전체 리스크** (모든 섹터 동반 하락/상승)
- σ 높음 → **섹터 로테이션** (일부 섹터만 강/약)

**추가 지표**:
- Fear & Greed Index 연계
- CBOE Put/Call Ratio
- AAII Investor Sentiment Survey
- Smart Money vs Dumb Money Confidence

**사용 규칙**: "Bull market에서 breadth < 20 → 매수 적기. Bull·Bear 무관하게 breadth > 85 → 매도 적기."

**V3 관련성**: **가장 직접 적용 가능한 아이디어**. V3 `breadth_health`가 현재 이진(OK/FAIL)인데, 이 repo처럼 **섹터별 breadth + 전체 σ**를 계산하면:
- σ 낮고 breadth < 30 → systemic bear(전 섹터 기피, V3 노출 0)
- σ 높고 breadth < 30 → 섹터 로테이션(일부 섹터 진입 가능 = VALUE_PULLBACK 아키타입 활용)
- breadth > 70 → bull(기존 kospi_trend_ok 동형)

---

### 2-5. tubakhxn/Market-Regime-Detection-System (⭐106, Python)
**URL**: https://github.com/tubakhxn/Market-Regime-Detection-System

**레짐 감지 방식**: KMeans 클러스터링 (기본) 또는 HMM (옵션).

**피처 엔지니어링**:
- Rolling volatility (20일 수익률 표준편차)
- Moving averages (50일, 200일)
- RSI 모멘텀 지표
- 입력: 수익률 + 변동성 2차원

**출력**: Bull / Bear / Sideways 3-state + 배경 음영 시각화.

**V3 관련성**: 피처 구성이 V3 `breadth_health` 확장 시 참고. KMeans는 look-ahead 없이 unsupervised로 온라인 적용 가능하나 **K값 선택이 과적합 위험** → measure-first 원칙 적용 필수.

---

### 2-6. LSEG/Article...MLBased (⭐61, Jupyter)
**URL**: https://github.com/LSEG-API-Samples/Article.RD.Python.MarketRegimeDetectionUsingStatisticalAndMLBasedApproaches

**레짐 감지 방식**: 3종 비교:
1. **Gaussian HMM** (hmmlearn) — 잠재 상태 추론, 수렴 느림, 해석 어려움
2. **KMeans** — 빠르고 결정론적, K 선택 민감
3. **Gaussian Mixture Models (GMM)** — 소프트 확률 배정, 경계 부드러움

**타겟**: S&P500 Normal(성장) / Crash(급락) 2-state.

**전략 비교**: 감지된 레짐에서 Bear 회피 → Buy&Hold 대비 성과 비교.

**V3 관련성**: GMM의 소프트 확률 배정이 V3의 soft-gate 철학(원칙: 하드 차단은 안전+쓰레기 종목만)과 정합. HMM 대비 GMM이 잘못된 경계에서 더 점진적으로 신호를 바꾸므로 over-trading 억제 가능.

---

### 2-7. mina-fahim/FE800-Market-Regime-Detection (⭐2, Python)
**URL**: https://github.com/mina-fahim/FE800-Market-Regime-Detection

**레짐 감지 방식**: 4종 모델 비교:
- `hmm_model.py` — Gaussian HMM (hmmlearn)
- `semi_markov_model.py` — HSMM (HMM vs HSMM 2024 논문 기반)
- `jump_model.py` — Regularized Jump Models (Continuous Jump Model, CJM 2024)
- `ml_regime_model.py` — DeePM(딥러닝 확률 모델, 2026)

**인프라**: walk-forward backtesting engine (`backtest/backtest_engine.py`), 포트폴리오 배분기 (`portfolio/portfolio_allocator.py`, CVXPY), Shiny for Python 대시보드.

**V3 관련성**: 구조 설계 참고 가치 높음. V3 `run_overfitting_analysis` + purged-CPCV walk-forward와 동형 구조. Jump Model은 **이산 급격 전환**(crash)을 HMM보다 잘 잡음 → KOSPI 갑작스러운 급락 레짐 탐지에 유리할 수 있음.

---

## 3. 레짐 감지 기법 카탈로그

V3 measure-first regime router에 차용 가능한 기법 분류 (실측 repo 기반, 환각 0):

### 3-1. 룰 기반 (Rule-Based)
| 기법 | 핵심 지표 | 특성 | 과적합 위험 |
|---|---|---|---|
| MA Cross | 지수 50/200일 MA | 결정론적, 해석 쉬움 | 낮음 |
| Breadth % above MA | 전종목 MA20 돌파율 | 시장 폭 직접 측정 | 낮음 |
| Breadth σ (sectoral) | 섹터별 breadth 표준편차 | systemic risk vs rotation 분리 | 낮음 |
| VIX 레벨 | VIX < 20 / 20~30 / >30 | 변동성 regime | 낮음 |

### 3-2. 통계/확률 모델 (Statistical)
| 기법 | 도구 | 특성 | 과적합 위험 |
|---|---|---|---|
| Gaussian HMM | hmmlearn | 잠재 상태, 비선형 전환 포착 | 중간 (K 고정 필요) |
| Gaussian Mixture Model | scikit-learn | 소프트 확률 배정, 경계 부드러움 | 중간 |
| Semi-Markov (HSMM) | 맞춤 구현 | 상태 체류 시간 모델링 | 높음 |
| Jump Model (CJM) | 논문 패키지 | 이산 급락 포착 | 높음 |

### 3-3. ML/딥러닝
| 기법 | 도구 | 특성 | 과적합 위험 |
|---|---|---|---|
| KMeans | scikit-learn | 빠름, 결정론, K 선택 민감 | 중간 |
| Path Signature + MMD | higherOrderKME | 비모수, 비-Markov, look-ahead 없음 | 낮음 (학술 frontier) |
| LSTM + HMM 하이브리드 | PyTorch + hmmlearn | 시계열 패턴 + 상태 전환 결합 | 매우 높음 |
| Transformer 기반 | PyTorch | 장기 의존성 | 매우 높음 |

### 3-4. 센티먼트/수급 기반
| 기법 | 소스 | 특성 |
|---|---|---|
| FII/DII 플로우 | 증권사 API(한국=외국인/기관 순매수) | 수급 방향성 선행지표 |
| Put/Call Ratio | CBOE (미국), KRX 옵션 (한국) | 옵션 시장 공포 척도 |
| Fear & Greed | CNN (미국), VIX 파생 (한국) | 종합 센티먼트 |
| AAII 투자자 설문 | AAII (미국) | 개인투자자 sentiment contrarian |

---

## 4. V3 적용 아이디어

> 모두 **measure-first 원칙(원칙 G)**: 아래 아이디어를 family 또는 가중치에 반영하기 전에 DSR/PBO + ≥2 disjoint cohort probation 통과 필수. 아래는 측정 substrate 설계이지 가중치 결정이 아님.

### 아이디어 1: KOSPI 종목 수준 breadth (breadth_health 고도화)
**출처**: bankrollhunter/market-breadth, jeffreyrdcs/stock-vcpscreener

현재 V3 `breadth_health`는 KOSPI 지수 단일값 비교(price > MA20). 제안: KOSPI 구성 종목(~800종) 전체의 `close > MA20` 비율을 매일 계산 → 0~100% 스펙트럼.

구현 포인트:
- 기존 `market_breadth.py` producer 확장
- KRX 일봉 유니버스(이미 `scan_runner`가 보유) → 종목별 MA20 플래그 → 집계
- 출력: `kospi_breadth_pct`(0~100) → 현재 이진 `breadth_health` 대체 또는 병행
- 측정 axis: `RG-M1` cohort를 `breadth_pct < 30`, `30~60`, `60~80`, `>80` 4구간으로 분리 → 구간별 forward edge 측정

**측정 전 가중 금지**: 4구간 중 어느 구간에서 edge가 있는지 DSR/PBO로 먼저 확인.

---

### 아이디어 2: 섹터별 breadth σ — systemic risk vs rotation 분리
**출처**: morristai/breadth.me

V3는 현재 시장 전체 단일 레짐만 존재. 제안: KOSPI 섹터별(KRX GICS 또는 KIS 섹터) MA20 돌파율 계산 후 σ 계산.

- σ 낮고 breadth 낮음 → systemic bear → VALUE_PULLBACK도 리스크 높음, 전체 노출 축소
- σ 높고 breadth 낮음 → 섹터 로테이션 → VALUE_PULLBACK 아키타입의 핵심 사냥터 (일부 섹터만 강)
- breadth 높음 → bull → 기존 kospi_trend_ok 동형

RG-M2 gross exposure cap과 연결: σ 낮은 bear에서는 cap을 더 낮게 (예: 80%→50%).

**선행 작업**: KRX/KIS 섹터 분류 API probe 필요.

---

### 아이디어 3: 외국인/기관 순매수 방향 → regime 보완 입력
**출처**: ajeeshworkspace/indian-trading-skills FII/DII Flow Tracker

V3 `AB-0002 T4 KR 미시구조`(backlog P2)에서 broker_flow가 이미 후보로 존재. 제안: 외국인 순매수 3일 누적 방향을 regime cohort axis 중 하나로 추가.

- 3일 연속 외국인 순매도 + breadth 하락 → 레짐 악화 선행 신호
- 기관 순매수 + 개인 순매도 → contrarian 강세 신호 (다음날 forward 측정)

**측정 방식**: `RG-M1` 동형으로 candidate provenance에 `broker_flow_regime` cohort axis 각인 → tag_verdict에서 lift 측정.

---

### 아이디어 4: VCP 5요소 가중치 체계 → V3 specialist 스코어링 참고
**출처**: ajeeshworkspace/indian-trading-skills NSE VCP Screener

현재 V3 `specialists/vcp_breakout.py`는 family={} (measure-first). Indian-trading-skills의 5요소 분배:
- Trend Template 25%, Contraction Quality 25%, Volume Dry-Up 20%, Pivot Proximity 15%, Relative Strength 15%

이 비율은 아직 측정 전 임의 가중치이므로 직접 적용 금지. 단, **피처 선택**(어떤 5개 축을 측정할지) 참고 가능:
- V3가 측정해야 할 축: 추세 강도 / 수축 품질(ATR 감소) / 거래량 드라이업 / 피벗 근접도 / RS
- 각 축별 forward edge 측정 후 가중치 결정 (measure-then-weight)

---

### 아이디어 5: Jump Model로 급락 레짐 탐지 — circuit-breaker 선행 경고
**출처**: mina-fahim/FE800-Market-Regime-Detection (`jump_model.py`, CJM 2024)

HMM은 점진적 상태 전환을 가정하지만 KOSPI는 급격한 충격(외부 이벤트)이 잦음. Jump Model은 이산 점프를 명시적으로 모델링 → 급락 시작 1~2일 내 감지 속도가 HMM보다 빠를 수 있음.

적용 아이디어:
- 별도 `jump_regime_detector.py` (순수 측정·trade-inert)
- KOSPI 일봉 수익률 + 거래량 변화율 입력 → normal / crash 2-state
- crash 감지 시 → `gross_exposure_cap`을 즉시 50%로 낮추는 RG-M2 연동 (단, 측정 통과 후)

**경고**: Jump Model 구현은 `src/models/jump_models/` 별도 패키지 의존 → 프로덕션 의존성 추가 부담. 먼저 단순 룰(breadth < 20 + 지수 3일 연속 -1% 이상)로 동일 cohort에서 lift 비교 후 복잡 모델 도입 결정.

---

## 5. 제외/주의 사항

### 5-1. look-ahead 위험 높은 기법
- **HMM/GMM 후행 스무딩(backward pass)**: Viterbi 알고리즘의 backward step은 미래 관측값을 사용 → 백테스트에서 regime 레이블이 look-ahead 오염. 프로덕션에서는 **online forward pass 전용** (filtered probability, backward 금지) 필수.
- **KMeans를 전체 기간 피팅**: 전체 기간으로 클러스터 중심을 구한 후 과거를 레이블링하면 look-ahead. 반드시 **expanding window** 또는 **walk-forward** 재피팅.

### 5-2. 과적합 레짐 분류
- **K 과다 (4개 이상 레짐)**: 데이터가 적으면 각 레짐의 sample 수가 부족 → DSR/PBO 통과 불가. V3는 먼저 2~3 state로 시작 후 측정으로 분기 결정.
- **LSTM + HMM 하이브리드**: 파라미터 수가 많아 단기 이익이 noise fitting 가능성. `mina-fahim` FE800에서도 ML_regime_model은 Walk-forward 밖에서는 과적합 경고를 명시.
- **센티먼트 신호 단독 레짐 정의**: AAII·Fear&Greed 단독 사용은 contrarian 타이밍 불확실 → 반드시 breadth + 가격 action 조합.

### 5-3. 아시아/한국 시장 적용 시 주의
- `bankrollhunter/market-breadth`는 A주(중국) 기반이며 Tushare(유료 포인트) 의존. KR 적용 시 데이터 소스를 KIS/KRX로 교체 필요.
- `ajeeshworkspace/indian-trading-skills`는 NSE/BSE 기반 → KRX 섹터 분류·거래세·수급 기관 체계 다름(FII≠외국인 매매 직접 동형 아님).
- breadth.me의 "breadth < 20 = bull market buy" 규칙은 미국 시장 경험칙 → KOSPI에서 measure-first로 검증 필요 (원칙 G).

---

*수집: 2026-06-14 / gh search repos + README 실측 / repo 수 수집: 50+ dedupe 후 상위 10개 심층 분석*

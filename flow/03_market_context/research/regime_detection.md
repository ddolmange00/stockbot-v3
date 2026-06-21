# 시장 국면(Regime) 분류·탐지 방법론 — market_context 레이어 설계 리서치

> 작성: 2026-06-20 · 트랙: flow/03 market_context
> 목적: KOSPI/KOSDAQ 자동매매 봇의 `market_context` 레이어 설계 — 시장을 bull/bear/sideways/high-vol 국면으로
> 측정·정량화해 **cohort 축 + soft ranking/진입 입력**으로 활용. "이 시장맥락 신호가 수익률을 올리는가"를 forward
> verdict로 검증하는 measure-first 전제(원칙 G).
> 규율(원칙 A): 모든 비자명 주장에 출처(URL/저자/핸들/영상ID) 인용. 미확인은 "미확인/synthesis"로 표기.
> 조사 도구: Twitter(X) 실전 트레이더 / YouTube / WebSearch+WebFetch / Codex(GPT-5.5 xhigh) 2회 심층정리.

---

## 0. 핵심 결론 (V3 적용 형태) — measure-first

`market_context`는 **단일 regime 라벨**보다 **분해된 feature bundle**이 안전하다. 단일 라벨 하나로 hard-gate하면
"bear인데도 강한 mean-reversion/이벤트/소형주 기회"를 통째로 막아 measure-first 자기모순(과거 kospi_trend_ok 영구
제거 교훈, memory [[project-shadow-default-trading-20260615]])을 재발시킨다.

```text
MarketContext =
  trend_state:      bull | bear | sideways            # MA stacking + slope + 200d
  volatility_state: calm | normal | elevated | panic  # VKOSPI + realized vol + ATR/BBWidth
  breadth_state:    broad_strength | narrow_strength | broad_weakness | washout_rebound
  kr_flow_state:    foreign_accum | foreign_distrib | neutral   # 외국인 순매수 z-score
  macro_fx_state:   risk_on | risk_off | neutral       # USD/KRW 모멘텀
  microstructure:   normal | VI_cluster | sidecar | circuit_breaker  # 거래소 이벤트(검증된 hard)
  composite_regime: bull | bear | range | high_vol | panic  # 후처리 라벨 only
  confidence:       0.0~1.0
```

**적용 원칙**:
- 기본 = `hard=false`, `cohort=true`, `soft_score_delta`만. → 각 신호를 독립 생산하고 forward edge 측정 후 가중.
- **hard block 허용 = 거래소가 객관적으로 거래불가/패닉을 선언한 경우만**: circuit breaker(서킷브레이커)·
  market closed·data quality 실패·확인된 panic(VKOSPI + realized vol + breadth 중 2개 이상 동시 confirm).
- HMM/Markov-switching은 **초기부터 주문결정에 넣지 말 것** — Track2에서 "regime별 후보 성과가 실제로 다른가"를
  먼저 측정한 뒤 soft weight로 승격. (Source: Codex GPT-5.5 종합 + V3 hard/soft 분리 원칙)

---

## 1. 추세 필터 (rule-based regime) — 작동 원리

### 1.1 이동평균 기반 (가장 검증된 1차 신호)

| 방법 | 결정 규칙 | 파라미터 후보 | 출처 |
|---|---|---|---|
| 200일선 risk on/off | `close > SMA200` → bull bias / `close < SMA200` → bear bias | 일/월봉, whipsaw 완화 위해 2연속 종가 또는 월말 확인 | Faber GTAA (mebfaber.com SSRN id962461) |
| 10개월 SMA (월봉) | 월말종가 > 10개월 SMA → risk-on / 미만 → cash | 월봉, total-return index | Faber 2007 |
| MA 기울기(slope) | `slope = SMA_N(t)/SMA_N(t-k) - 1`, >0 bull / <0 bear | N=200, k=20 또는 63 | synthesis (Faber 파생) |
| MA 정배열(stacking) | bull: `close>SMA50>SMA150>SMA200 ∧ SMA200_slope20>0`; bear 역순 | 50/150/200일 (또는 KR 60/120/240) | Minervini trend-template |
| 골든/데드크로스 | golden: SMA50↑cross SMA200; death: ↓cross | **후행 확인용**, 빠른 전환 신호 아님 | 표준 TA 관행 |
| MA 거리 | `dist200 = close/SMA200 - 1` | bull >+5%, 중립 ±3%, bear <-3% (절대값은 calibration 필요→rolling percentile 권장) | synthesis |

**핵심 실증(Faber 200일 타이밍)** — rule-based 중 가장 강한 인용 가능 증거:
- S&P500 1900–2005, 200일 SMA 타이밍 vs buy-and-hold: **CAGR 10.02% vs 9.75%**, **최대낙폭(MDD) -44.65% vs -83.66%**,
  시장 노출 약 **70%**, 연 **1회 미만 round-trip**(저회전).
  (Source: Faber 2007 "A Quantitative Approach to Tactical Asset Allocation", trendfollowing.com/whitepaper/CMT-Simple.pdf;
  수치 재인용 quantifiedstrategies.com substack / smartretirement.com.au PDF)
- 파라미터 견고성: 3~12개월 MA 길이 모두 유사하게 작동 → "단일 최적 lookback" 과적합 우려 완화. (Source: Faber)
- ⚠️ 더 최근 기간 백테스트는 MDD ~26–28%로 다르게 나옴(기간 의존성). (Source: bogleheads/quantifiedstrategies)

### 1.2 Donchian / 52주 고저 근접

| 방법 | 규칙 | 파라미터 | 출처 |
|---|---|---|---|
| Donchian 돌파 | `close >= max(high, N)` | N=55(터틀 중기), N=252(연간) | Donchian/Turtle 계보 |
| 52주 고가 근접 | `prox52 = close / max(close,252)` | leadership ≥0.90, breakout ≥0.98, weak <0.70 | George & Hwang "52-Week High and Momentum" (임계는 synthesis) |
| 52주 저가 리스크 | `close / min(close,252)`, drawdown from high | bear stress: 52주저 ×1.05 이하 또는 고점대비 -20% | synthesis |

### 1.3 모멘텀 기반 (time-series momentum)

| 방법 | 규칙 | 파라미터 | 출처 |
|---|---|---|---|
| TSMOM | `mom12 = close_t/close_{t-252} - 1`, >0 bull / <0 bear | 월/주봉, 완료봉만 | Moskowitz, Ooi & Pedersen "Time Series Momentum" (2012) |
| 12-1 모멘텀 | `mom12_1 = close_{t-21}/close_{t-252} - 1` | 최근 1개월 제외(반전 노이즈 회피) | Jegadeesh-Titman 관행 |
| Dual momentum | absolute mom>0 ∧ relative mom이 cash/bond 능가 | KOSPI vs 국채ETF; KOSDAQ 별도 | Antonacci "Dual Momentum" |
| Triple momentum | 1/3/12m(또는 3/6/12m) 부호 다수결 | 2/3 양수 → bull | Faber relative-strength 확장 |

**TSMOM 실증**: 58개 선물 전부 1년 TSMOM 수익 양수, 52개가 5% 유의. (Source: Moskowitz/Ooi/Pedersen 2012)

---

## 2. 변동성 국면 (volatility regime)

### 2.1 실현 변동성 (realized vol)
```text
r_t = ln(close_t / close_{t-1})
RV_N = sqrt(252) * stdev(r_{t-N+1:t})
```
규칙 후보: `RV20_pctile_3y > 80` elevated, `>90` high-vol, `>95` panic; `RV20/RV252 > 1.5` 단기 변동성 쇼크.
**고정 임계 대신 rolling percentile 권장**(시장별 절대수준 차이 회피). (Source: Codex synthesis)

### 2.2 내재 변동성 (VIX/VKOSPI)
- VIX = S&P500 옵션가 기반 30일 기대 변동성. S&P500과 **역상관** (Source: Cboe VIX overview, cboe.com/tradable_products/vix/).
- VIX 실무 해석: **<12 low, >20 high, 그 사이 normal**(미국 샘플). VIX는 실현변동성을 trailing 평균 **4–5%p 과대**.
  (Source: Edwards & Preston, S&P DJI/Cboe "A Practitioner's Guide to Reading VIX")
- **VKOSPI**(§5 KR-특화 상세): KRX가 **2009년 4월** 출시, Jiang-Tian(2005) 방법론, KOSPI200 옵션의 **30일 기대 변동성**.
  (Source: WebSearch — sciencedirect S1566014114000752 / 학술 재인용)

### 2.3 GARCH(1,1) — 변동성 군집(clustering)
```text
sigma_t^2 = omega + alpha*epsilon_{t-1}^2 + beta*sigma_{t-1}^2
```
규칙: 연율 `sigma_t`가 rolling 80/90/95 percentile 초과 → elevated/high/panic; `alpha+beta > 0.95` → 변동성 지속성 높음.
(Source: Bollerslev 1986; 임계는 synthesis)

### 2.4 ATR / Bollinger Bandwidth
```text
ATR14 = WilderEMA(TR, 14);  ATR_pct = ATR14 / close
BBWidth20 = 4 * stdev20(close) / SMA20
```
규칙: `ATR_pct_pctile_3y > 80` high-vol; `BBWidth20_pctile < 10` squeeze/range, `>90` 변동성 확대.
(Source: Wilder ATR, Bollinger; percentile 임계는 synthesis)

### 2.5 변동성 term structure / vol-of-vol
- 미국: `VIX9D/VIX > 1` 또는 `VIX/VIX3M > 1` → 전단 스트레스/backwardation; contango=정상 risk-on.
- vol-of-vol: `stdev(diff(IV), 20)`의 percentile, >80 불안정 / >90 panic 확인. KR은 VKOSPI 차분으로 대용(소스 검증 후).
- ⚠️ KR은 KOSPI200 옵션 tenor 데이터 실소싱 전엔 term-structure 가정 금지. (Source: Cboe + synthesis)

---

## 3. 통계/ML 국면 모델

### 3.1 Hidden Markov Model (Gaussian HMM)
- 특징벡터: `X_t = [r_t, RV20, drawdown63, breadth50, USDKRW_20d, foreign_flow_z]` (표준화, `t-1`까지 데이터만).
- 상태 수: k=2(bull/bear), k=3(bull/bear/sideways-highvol), k=4(bull/bear/range/panic).
- **상태 라벨은 post-fit**: `(mean_return, vol, drawdown)`로 정렬. 숫자 state ID 신뢰 금지.
- transition matrix 대각 `P_ii` = 지속성, 기대 지속기간 ≈ `1/(1-P_ii)`.
- (Source: hmmlearn GaussianHMM `transmat`/state means/posteriors; quantifiedstrategies HMM regimes 글)
- **MA crossover × HMM 게이팅 예시**: 10일 MA가 30일 MA 상향돌파 시 long, 단 **HMM이 bull일 때만** 진입 허용,
  bear/volatile면 skip. (Source: quantifiedstrategies.com HMM market regimes article via WebSearch)

> ⚠️ **look-ahead 함정**: `t-1`까지 학습 → 종가 `t` 후 추론 → `t+1`부터 거래 적용. **smoothed(full-sample)
> 확률은 미래정보 사용 → live 금지, filtered 확률만.** (Source: HMM 방법론 + synthesis)

### 3.2 Markov regime-switching (Hamilton 1989)
```text
y_t = mu_{S_t} + beta_{S_t} y_{t-1} + eps_t;  eps_t ~ N(0, sigma^2_{S_t})
P(S_t=j | S_{t-1}=i) = p_ij
```
switching intercept/variance/transition prob/smoothed prob/expected duration. (Source: statsmodels Markov regression 예제; Hamilton 1989)

### 3.3 Clustering (k-means/GMM)
`[return, vol, breadth, drawdown, FX, flow]`에 k=4 rolling 3-5y fit, centroid로 라벨. 단 시간순서 무시 → live 지속성 약함
→ persistence 규칙(2-3봉 유지) 추가. (Source: synthesis)

### 3.4 Change-point detection
- CUSUM: `S±_t = max(0, S±_{t-1} ± (x_t - mu0) - k)`, alarm if `>h`. `x_t=r_t/RV20`, k=0.5σ, h=4-5σ.
- PELT(Killick-Fearnhead-Eckley)·Bayesian online changepoint(Adams-MacKay)는 offline 분절에 우수, live는 detection lag 고려.
- (Source: Page CUSUM, Adams-MacKay BOCPD, PELT; 파라미터 synthesis)

### 3.5 Trend vs mean-reversion 판별
- Variance ratio: `VR(q) = Var(Σr,q) / (q·Var(r))`. >1 추세 / <1 평균회귀. q=5,10,20. (Source: Lo-MacKinlay variance-ratio test)
- Hurst: H>0.55 추세 / H<0.45 평균회귀 / 0.45-0.55 random. (heuristic·표본크기 민감, synthesis)

### 3.6 Jump / 지속 regime 모델
Jump-penalized regime model / Hidden Semi-Markov(HSMM)는 HMM whipsaw를 상태변경 패널티 또는 명시적 duration 모델링으로 완화.
HSMM은 transition이 상수가 아니라 **경과시간 의존**. (Source: Bulla 등 HSMM 계보; Nystrup jump models)

---

## 4. 시장 폭(market breadth) — 국면 신호

| 신호 | 공식 | KR 활용 임계 후보 | 출처 |
|---|---|---|---|
| A/D line | `AD_t = AD_{t-1} + (#adv - #dec)` | KOSPI/KOSDAQ/전체 KRX 별도 | 표준 breadth |
| % above MA | `count(close>SMA200)/N` | bull >60, bear <40, washout <20, recovery >30 재돌파 | 관행 (임계 synthesis) |
| McClellan oscillator | `EMA19(adv-dec) - EMA39(adv-dec)`, 조정판은 `(adv-dec)/(adv+dec)` | KR universe 변동 → 조정판 사용 | McClellan |
| McClellan summation | oscillator 누적 | 추세확인 | McClellan |
| New high/low | `HighLowIndex = NH/(NH+NL)` | risk-on >70, risk-off <30 | 관행 (임계 synthesis) |
| Up/down volume | `UVDR = up_vol/down_vol` | intraday breadth 확인 | 관행 |
| **Zweig breadth thrust** | `adv/(adv+dec)`의 10일 EMA가 10거래일 내 `<0.40 → >0.615` | 강한 반등 cohort (KR hard gate 아님, 측정 후) | Martin Zweig |

**Zweig breadth thrust 실증**(미국, 강하나 희귀):
- 1950년 이후 **83% 발생에서 상승 선행, 12개월 평균 +22.4%**; 트리거 시 S&P500 6-12개월 평균 +20%대.
- 1945년 이후 약 16-18회만 발생(매우 희귀). (Source: WebSearch — quantifiedstrategies / stockcharts / ainvest 재인용)

---

## 5. 한국 시장(KOSPI/KOSDAQ) 특성 — 핵심 (V3 차별점)

### 5.1 VKOSPI (한국판 공포지수)
- KRX **2009년 4월** 출시, Jiang-Tian(2005) 방법론, KOSPI200 옵션의 **30일 기대 변동성**, 아시아 최초 변동성지수.
  (Source: sciencedirect S1566014114000752; ScienceDirect/EconStor 학술)
- 실전 트레이더 용법: "코스피 하락 시 VKOSPI 상승, 상승 시 하락(디커플링)" = 공포·탐욕 게이지로 사용.
  단 2025년 10월부터 동반상승(상관 붕괴) 관찰 보고. (Source: X @casefirefree, id 2068145337940988316)
- 외국인 콜매수+풋헤지 동시유입이면 KOSPI-VKOSPI 동반상승 → skew로 대중공포 vs 기관헤지 분리 가능.
  (Source: X @stingray_agent, id 2068147140149248196)

**VKOSPI regime band (calibration prior — synthesis/uncertain, 운영 전 재확인 필수)**:

| VKOSPI | 라벨 | 의미 |
|---|---|---|
| <15 | calm | 낮은 변동성, 공격형 모멘텀 허용 가능 |
| 15–22 | normal | 대형주 일반 변동성 |
| 22–30 | elevated | 신규진입 score haircut 시작 |
| 30–45 | fear/stress | 신규진입 강하게 축소, breakout 실패율↑ 가정 |
| 45–60 | panic-lite | gap/VI/sidecar 빈도↑ |
| >60 | crisis panic | 코로나/GFC급, 신규 long hard block 후보 |

- 역사적 anchor: GFC 2008 backfill peak **~89**, COVID 2020-03 peak **~69**, calm floor **10–13**, 장기 mean **~20-22**/median **~17-19**.
  KOSPI 일간수익률 vs ΔVKOSPI corr ≈ **-0.6 ~ -0.8** prior. **전부 synthesis/uncertain — 운영 전 KRX/Investing 실데이터로 재계산.**
  (Source: Codex GPT-5.5 종합; investing.com KOSPI Volatility historical 52주 레인지 18.03–94.25 = live sanity check 필요)
- ⚠️ **데이터 정직성**: VKOSPI 미가용 시 `None` 반환(`0` 금지), VIX 무단 폴백 금지. (V3 원칙 A)

### 5.2 외국인 수급 (KOSPI 지배적 동인)
- **외국인 비중**: 2026년 코스피 시총의 **38.3% (역대최고, 25년 6월 이후 +7%p)**.
  (Source: X @Techni_ssu id 2068247729273516398, @Jackie10billion id 2068087950966235351)
  — 다른 핸들은 보유비율 40.92%, IT버블 고점 44.12% 근접 주장(Source: X @miwoo2505 id 2067806310205476981).
  → 정확수치는 핸들마다 상이(보유액 기준 vs 시총 기준 차이), **운영 전 KRX 일별 투자자 데이터 검증 필요.**
- **삼성전자 외국인 지분 약 49-53%**(보통주), 우선주 ~70%. (Source: X @Livermore_LM id 2068133551045071066;
  Codex 인용 Samsung/MarketScreener end-2023 ~53%)
- "코스피 최대변수는 외국인" — 외국인 19거래일 연속 매도 등 streak가 지수 방향 좌우. (Source: X @Livermore_LM)
- **학술 증거**:
  - Choe, Kho & Stulz (JFE 1999, NBER w6661) "Do Foreign Investors Destabilize...Korean Experience 1997":
    위기 전 외국인 **positive-feedback/herding** 증거 강함, 단 위기 중엔 약화되고 **시장 불안정화 증거는 없음**
    (시장이 대량매도에 빠르고 효율적으로 적응). (Source: WebSearch — papers.ssrn.com abstract 103288 / NBER w6661)
  - Kim & Wei (J. Int. Economics 2002): 비거주 외국인이 거주 외국인보다 herding/feedback 강함.
  - → **함의: 외국인 flow는 단순 선형 예측이 아니라 regime-dependent.** 2026 한국 order-flow Markov-switching 연구는
    외국인 예측력이 **bull보다 crisis regime에서 훨씬 강함**을 보고. (Source: Codex 인용 Kang 2026 arXiv preprint — peer-review 전, V3 replication 전엔 production 증거 아님)
- **flow feature 후보**: `foreign_net_krw / market_cap`의 20/60d z-score, 연속 streak count.
- **프로그램매매/베이시스**: `basis = KOSPI200_선물 - 이론선도가(spot·exp((r-div)·T))`. positive basis=프로그램 매수압력,
  negative=매도압력. (KIS/KRX 필드 검증 후 soft context로만)

### 5.3 KOSPI vs KOSDAQ 국면 괴리 (★ 매우 중요)
- **하나의 broad regime을 둘 다에 쓰지 말 것.** KOSDAQ = SME/성장/바이오/IT 중심, 고베타·고변동.
  KOSDAQ 일간 실현변동성 ≈ KOSPI의 **1.3-1.7x (prior 1.5x, synthesis/uncertain)**, 소형주 fat-tail.
  (Source: Codex 인용 Eom/Kaizoji/Scalas 2019)
- **"지수는 오르는데 내 종목은 손실"(쏠림 narrow leadership)**: KOSPI는 시총가중, KOSPI200이 코스피 시총 **70%+** →
  삼성전자·SK하이닉스 반도체 주도 랠리가 지수를 올리는 동안 equal-weight/소형주는 하락.
  (Source: X 다수 — @jk_sats id 2053658184473293260 "국장 2/3 손실구간", @ginipigi id 2067915071527993522
  "코스피 9000·삼전닉스 신고가인데 코스닥 1000선 붕괴", @mad_dogdebt id 2060882945985175749 1153 likes
  "8500 가는데 돈 못번 사람 많은 이유")
- **breadth divergence 측정**:
  ```text
  divergence = KOSDAQ_20d_return - KOSPI_20d_return
  EW_minus_CW = equal_weight_return - cap_weight_return     # 지수 vs 동일가중 괴리
  topN_contrib_share = Σ(top N 양수기여) / Σ(전체 양수기여)  # 쏠림도
  effective_leaders = 1 / Σ(contribution_share_i^2)         # 유효 주도종목 수(HHI 역수)
  index_up_breadth_down = (index_ret>0) and (AD_line<0)     # 쏠림장 플래그
  ```
- KOSDAQ risk-on: divergence > +3% (20d) ∧ breadth >50%; KOSDAQ stress: divergence < -5% ∧ KOSDAQ RV20_pctile >80.
  (synthesis/uncertain — 측정 필요)
- 소형주 사이즈 작아 작은 모멘텀에도 업사이드 큼(외국인 자금 대비). (Source: X @576ANnLpKWRSKta id 2024436111561675010)

### 5.4 USD/KRW ↔ KOSPI
- 원화 약세(USD/KRW↑) → 외국인 USD환산 손실 확대 → 매도 → 환전압력 피드백 루프. 1997 위기 시 800→1700원.
- `corr(ΔUSD/KRW, KOSPI_ret)` 스트레스 구간 **-0.4 ~ -0.6**, +1% USD/KRW ↔ -0.5~-1.0% KOSPI prior (synthesis/uncertain).
- risk-off 확인: `USDKRW_20d_return > +2%` ∧ (`close < SMA200` 또는 `%Above50 < 40`).
  panic 확인: `USDKRW_63d_return > +5%` ∧ `RV20_pctile > 90`. (단 원화약세가 일부 수출주엔 호재 → calibration)
- (Source: Codex 종합 synthesis)

### 5.5 거래소 패닉 규칙 (검증된 hard — KRX guide PDF)
> Source: KRX "Guide to Trading in the Korean Stock Market" (global.krx.co.kr/.../guide_to_trading...pdf)

- **가격제한폭**: 기준가 ±30%.
- **서킷브레이커(CB)**:
  - 1단계: KOSPI/KOSDAQ -8% 1분 지속 → 전 시장 20분 정지 + 10분 단일가.
  - 2단계: -15% (+1단계 대비 추가 -1%) 1분 → 정지.
  - 3단계: -20% (+추가 -1%) 1분 → 당일 장 종료(시간외 거래 불가).
- **사이드카(sidecar)**: 1일 1회, 09:05부터. KOSPI=KOSPI200 선물 ±5% 1분 → 프로그램 호가효력 5분 정지.
  KOSDAQ=KOSDAQ150 선물 ±6% ∧ KOSDAQ150 지수 ±3% 1분.
- **VI(변동성완화장치)**: 연속경쟁→단일가 2분 전환. 동적VI: KOSPI200 종목 ±3%, 기타 ±6%(종가무렵 강화).
- **실전 패닉 사례**(2026): 매도 사이드카 후 V자 반등 매수 사이드카(코스피 +8.18% 하루 612p, Source: X @kelly_xjj
  id 2064243004152713683), 2시간 만에 400조 증발 변동성(Source: X @Luna18876087653 id 2067825749332234269),
  코스피 -6.12%·코스닥 -5.14% 급락(Source: X @TeslaZoa id 2055189413064544544).
- **regime 함의**: CB/sidecar = `PANIC_MICROSTRUCTURE` hard 후보. broad VI cluster = soft→hard 에스컬레이션.
  **단일종목 VI ≠ 시장 패닉**(혼동 금지).

### 5.6 거래시간 / NXT(넥스트레이드)
- **KRX**: 정규 09:00–15:30, 장전 07:30–09:00, 시간외 15:40–18:00.
- **NXT**: 프리마켓 08:00–08:50, 메인 09:00:30–15:20, 애프터 15:40–20:00, "12시간" 거래.
  (Source: nextrade.co.kr 공식 + V3 memory 직전 결정 NXT read-only 측정만)
- **regime 측정 함의**: 바를 venue/session별로 버킷팅(`KRX_regular`, `NXT_pre`, `NXT_after`). **NXT 프리/애프터 prints를
  KRX 정규세션 ORB/VWAP에 혼입 금지**(왜곡). 공식 일별 regime엔 liquidity/coverage 플래그 없이 NXT 시간외 미혼입.

---

## 6. 실전 트레이더 관행 (KR practitioner)

- **정배열/역배열**: `정배열 = price > 단기MA > 중기MA > 장기MA`, 역배열 역순. 흔한 스택 **5/20/60/120/240일선**.
  스윙 단순화 `5>20>60`, 구조추세 `20>60>120` 또는 Minervini `50>150>200`.
  (Source: X @Livermore_LM id 2066866874311147882 "이평선 정배열인 강세장인데 차트 한가운데 헤드앤숄더" — 정배열을 강세장 판단 기준으로 실사용)
- **한국 이평선 관용**: 5일=심리선, 20일=생명선(월선), 60일=수급선(분기), 120일=경기선(반기), 240일=대세선(연간).
  (Source: Codex — KR 관행, brokerage별 용어 상이 synthesis/uncertain)
- **Minervini SEPA / O'Neil CANSLIM**: trend template(price>MA150·MA200, MA150>MA200, MA200 ~1개월 상승, MA50>MA150,
  price≥1.30×52주저, 52주고 25%내, RS rank ≥70/80). KR은 50/150/200 또는 60/120/240으로 적응.
  IBD RS line이 가격보다 먼저 신고가 = 강한 leadership. (Source: IBD RS guide; X @NDUTradeDiary id 2060972529401876563 미너비니 소개)
- **박스권(Darvas box)**: box_high 돌파(거래량 동반) 진입, box 하단 손절, 상위 box 형성·돌파 시 추가. 횡보=range regime.
  (Source: X @PeterLeejoa 볼린저밴드 상단/하단 박스 매매 id 2068307382170714450; @CraftYour10K 더블탑/소형주 분석 id 1953211039723798624)
- **주도주/주도섹터 RS**: `sector_rs = sector_return - market_return`, rank_pct ≥70/80 = 주도섹터 태그. regime **확인용**(hard 아님).
  "삼전·하이닉스·마이크론 꺾이면 강세장 사이클 끝" = 주도주가 regime 자체. (Source: X @euphoria_707 id 2066648696167485906 151 likes)
- **보조지표 분류 관행**: ①추세(이평선/MACD/DMI-ADX) ②모멘텀·변동성(RSI/스토캐스틱/볼린저) ③거래량.
  (Source: X @CENT_eco id 1989879243007037846, 512 likes)

---

## 7. 실증 edge 증거 요약 (정직 표기)

**강한 증거**:
- Faber 200일 타이밍: MDD -83.66%→-44.65%, CAGR 유지(10.02 vs 9.75%), 저회전. 파라미터 견고(3-12개월 유사). (Faber 2007)
- TSMOM: 58선물 양수, 52개 유의. (Moskowitz 2012)
- Choe-Kho-Stulz: 외국인 feedback/herding 실증(단 불안정화는 부정). (JFE 1999)

**약/조건부 증거**:
- Zweig breadth thrust: 미국 강하나 희귀·미국특화. KR은 측정 후 cohort. (Zweig)
- HMM/Markov: state 라벨링·persistence엔 유용하나 live edge는 파라미터 불안정·look-ahead 오용으로 열화 가능. (Hamilton + synthesis)
- ML clustering/changepoint: 진단용, 자동 alpha 아님 → Track2 forward lift로 측정.

**과적합 경고**: 중국 지수 기술적 룰 연구는 거래비용 반영 시 수익성 소멸(White Reality Check 보정 후에도). data-snooping 실재.
(Source: Codex 인용 Zhu/Jiang/Li/Zhou 2015 arXiv)

---

## 8. 구현 함정 (look-ahead·whipsaw·비용)

1. **look-ahead**: 오늘 종가로 오늘 regime을 만들어 오늘 종가 전 거래 결정에 쓰지 말 것. 일간 regime은 **완료 KRX 세션 후
   계산→다음 세션 적용**. (V3 원칙 A·G 정합)
2. **smoothed HMM 확률 = 미래정보 → live 금지, filtered만.**
3. **whipsaw**: 200일 cross·HMM 라벨이 경계에서 깜빡임 → 히스테리시스(2연속 종가/2-3봉 지속/`p>0.60-0.70`).
4. **거래비용 침식**: regime flip은 저회전이어야. Faber 월봉=저회전, 일간 hard-gating=churn↑.
5. **hard gate 위험**: bear regime에도 강한 mean-reversion/이벤트/소형주 기회 존재 → hard는 거래불가/확인된 panic에만,
   나머지는 cohort/ranking. (V3 measure-first, kospi_trend_ok 영구제거 교훈)
6. **KR 세션 오염**: NXT 프리/애프터 바를 KRX 정규 ORB/VWAP에 누출 금지.
7. **VKOSPI 데이터 정직**: 미가용 시 `None`(0 금지), VIX 폴백 금지.

---

## 9. V3 적용 시사점 (1차 구현 권고)

**1차 = rule-based + data-honest, 각 신호 독립 생산** (composite는 후처리 라벨 only):
1. `KOSPI_trend` / `KOSDAQ_trend` 별도 (정배열 + 200일 + slope).
2. `volatility_state` (VKOSPI band + RV20 percentile + ATR/BBWidth).
3. `breadth_state` (%above MA + AD line + 쏠림도 effective_leaders/topN_contrib).
4. `foreign_flow_state` (외국인 순매수 z-score + streak).
5. `macro_fx_state` (USD/KRW 모멘텀).
6. `microstructure` (VI/sidecar/CB — 검증된 거래소 이벤트).

**measure-first 순서**(원칙 G): 위를 전부 `family={}` cohort 축으로 stamp → Track2 forward verdict로 "regime별 후보 성과가
실제 다른가" 측정 → DSR/PBO/≥2 disjoint cohort 통과 시에만 soft weight 승격. **HMM/Markov는 measure 단계 후 도입.**

**hard block은 거래소 객관 패닉(CB/market-closed/data-fail/confirmed-panic 2+신호)에만.** 나머지는 soft_score_delta + cohort.

---

## 부록: 출처 인덱스

**학술/백서**:
- Faber, M. (2007) "A Quantitative Approach to Tactical Asset Allocation" — trendfollowing.com/whitepaper/CMT-Simple.pdf, mebfaber.com SSRN id962461
- Moskowitz, Ooi & Pedersen (2012) "Time Series Momentum"
- Choe, Kho & Stulz (1999) JFE / NBER w6661 — papers.ssrn.com/abstract=103288
- Kim & Wei (2002) J. Int. Economics
- Lo & MacKinlay variance-ratio test; Hamilton (1989) Markov-switching; Bollerslev (1986) GARCH
- George & Hwang "52-Week High and Momentum"; Zweig breadth thrust
- VKOSPI 학술: sciencedirect S1566014114000752 (Jiang-Tian 2005 방법론)
- Eom/Kaizoji/Scalas (2019) KR fat-tail; Kang (2026) arXiv KR order-flow Markov-switching (preprint, 미검증)
- Zhu/Jiang/Li/Zhou (2015) arXiv 기술룰 과적합

**거래소/기관**:
- KRX "Guide to Trading in the Korean Stock Market" (global.krx.co.kr PDF) — CB/sidecar/VI/가격제한/세션
- NXT 넥스트레이드 공식 (nextrade.co.kr) — 12시간 세션
- Cboe VIX overview (cboe.com/tradable_products/vix/); Edwards & Preston "Practitioner's Guide to Reading VIX"
- hmmlearn / statsmodels Markov regression 문서; quantifiedstrategies.com HMM regimes·200d·Zweig 글

**X(실전 트레이더, 핸들·ID 인용)**:
- @Livermore_LM (2068133551045071066 외국인 최대변수, 2066866874311147882 정배열+헤드앤숄더)
- @casefirefree (2068145337940988316 VKOSPI 디커플링), @stingray_agent (2068147140149248196 skew 분리)
- @Techni_ssu (2068247729273516398 외국인 38.3%), @miwoo2505 (2067806310205476981 보유비율)
- @jk_sats (2053629572751736895 국장 2/3 손실), @ginipigi (2067915071527993522 코스피9000/코스닥붕괴), @mad_dogdebt (2060882945985175749)
- @euphoria_707 (2066648696167485906 주도주=사이클), @CENT_eco (1989879243007037846 보조지표 분류)
- @kelly_xjj (2064243004152713683 V자반등 사이드카), @Luna18876087653 (2067825749332234269), @TeslaZoa (2055189413064544544 급락)
- @PeterLeejoa (2068307382170714450 볼린저 박스), @NDUTradeDiary (2060972529401876563 미너비니)

**YouTube(탐색됨, 영문 자막은 SABR 차단으로 미추출 — 제목/채널/ID만)**:
- "3 Market Regime Indicators (Backtest And Rules)" | Quantified Strategies | JuvpHrSN5Ss
- "Using Market Regime Filters in Systematic Trading Strategies" | Darwinex | SMigFDjlRx8
- "Build Alpha - Market Regimes and Switching Models" | Build Alpha | cLjN4bzMc4Q
- "이틀 연속 오른 코스피, 반등의 시작일까? 박스권일까?" (박병창) | KBS 경제한방 | LlI3bcttkXI
- "개미들은 왜 3년만에 또 곱버스에 몰릴까?" | 박중사 | y-NPa8zmraI

> ⚠️ 도구 한계 정직 표기: OLLAMA_API_KEY 미설정으로 ollama_web_search 미사용. YouTube 영문 자막은 YouTube SABR
> 스트리밍 강제로 자막 파일 추출 실패(제목/ID만 확보). 핵심 정량 증거는 Codex(GPT-5.5 xhigh) 2회 + WebSearch 교차검증 +
> X 실전 데이터로 충당.

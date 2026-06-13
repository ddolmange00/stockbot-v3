# 포지션·리스크 관리 · 자금관리 — GitHub 핫 리포 (2026-06-14 수집)

> STOCKBOT V3 risk_sizer·RiskEngine·drawdown breaker·anti-martingale 분할진입 강화 목적.
> gh search repos 다중 키워드로 수집 후 dedupe. 환각 0 원칙 — 이름·star·URL 전부 gh 실출력에서 복붙.

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ | 언어 | 최근활동 | 한줄 설명 | V3 관련성 |
|---|---|---|---|---|---|
| [PyPortfolio/PyPortfolioOpt](https://github.com/PyPortfolio/PyPortfolioOpt) | 5,782 | Jupyter/Python | 2026-06-13 | Mean-Variance·HRP·Black-Litterman·Mean-CVaR 최적화 라이브러리 | 포지션 상한·Mean-CVaR·HRP 가중치 |
| [dcajasn/Riskfolio-Lib](https://github.com/dcajasn/Riskfolio-Lib) | 4,273 | C++/Python | 2026-06-13 | 26종 볼록 리스크 측도(CVaR·CDaR·MaxDD 포함) 포폴 최적화 | CDaR·MaxDD 리스크 측도, Kelly 로그최적화 |
| [skfolio/skfolio](https://github.com/skfolio/skfolio) | 2,026 | Python | 2026-06-12 | scikit-learn 호환 포폴 최적화·CVaR·CDaR·리스크 예산화 | CVaR 리스크 패리티·CDaR·분산 리스크 예산 |
| [cvxgrp/cvxportfolio](https://github.com/cvxgrp/cvxportfolio) | 1,226 | Python | 2026-06-12 | Stanford CVXPY 기반 OPO(온라인 포폴 최적화) + 백테스트 | 전환비용 제약·롤링 리밸런싱 |
| [convexfi/riskparity.py](https://github.com/convexfi/riskparity.py) | 322 | Python | 2026-05-13 | 고차원 리스크 패리티 빠른 솔버 (Spinu·SCA 방법론) | 종목별 동일 리스크 기여도 사이징 |
| [jcrichard/pyrb](https://github.com/jcrichard/pyrb) | 130 | Python | 2026-03-16 | 제약 있는 리스크 예산화 (ERC, CVaR/VaR 일반화) | 종목별 리스크 버짓 배분 |
| [fortitudo-tech/fortitudo.tech](https://github.com/fortitudo-tech/fortitudo.tech) | 298 | Python | 2026-05-27 | Entropy Pooling + CVaR 최적화 + 스트레스 테스트 | CVaR 연산 레퍼런스·시나리오 뷰 반영 |
| [deltaray-io/kelly-criterion](https://github.com/deltaray-io/kelly-criterion) | 115 | Python | 2026-05-25 | Kelly 공식 `f_i = m_i / s_i^2` 다자산 레버리지 산출 | Kelly 사이징 참조 구현 |
| [1kc2/The-Kelly-Criterion](https://github.com/1kc2/The-Kelly-Criterion) | 47 | Jupyter Notebook | 2026-06-05 | 연속 시간 Kelly 노트북, 주식 시장 적용 심화 | fractional Kelly 이론·실증 레퍼런스 |
| [EarnForex/PositionSizer](https://github.com/EarnForex/PositionSizer) | 571 | MQL5 | 2026-06-11 | MT5 EA 기반 계좌사이즈×리스크% → 포지션 사이즈 자동 산출 | V3 risk_sizer 로직 비교(1R 고정 방식 확인) |

---

## 2. 주목 리포 심층 (top 8)

### 2-1. PyPortfolioOpt (⭐5,782) — `PyPortfolio/PyPortfolioOpt`

**언어:** Python (Jupyter Notebook) | **라이선스:** MIT | **최근 활동:** 2026-06-13

**핵심 기능:**
- Efficient Frontier (최소 분산·최대 Sharpe·최소 CVaR 목적함수)
- Black-Litterman 뷰 통합
- Hierarchical Risk Parity (HRP) — 클러스터링 기반 비상관 자산 가중
- 포지션 상·하한 제약: `weight_bounds=(0, 0.10)` 한 줄로 종목당 10% 캡

**V3 관련 코드 패턴:**
```python
ef = EfficientFrontier(mu, S, weight_bounds=(0, 0.1))  # 종목당 최대 10%
ef.add_constraint(lambda w: w <= 0.20)                 # 개별 hard cap
ef.min_cvar()  # CVaR 최소화 포트폴리오
```

**V3 시사점:** V3 RiskEngine `MAX_POSITION_SIZE_PCT`(20%)·`MAX_GROSS_EXPOSURE_PCT`(100%)가 이 라이브러리의 `weight_bounds` + 전체 레버리지 제약과 구조적으로 동일. CVaR 최소화 목적함수가 V3의 CDaR/CVaR 측정 레이어와 비교할 레퍼런스.

---

### 2-2. Riskfolio-Lib (⭐4,273) — `dcajasn/Riskfolio-Lib`

**언어:** C++/Python | **라이선스:** BSD | **최근 활동:** 2026-06-13

**핵심 기능 (26종 볼록 리스크 측도):**
- Downside: CVaR, EVaR(Entropic VaR), 최악케이스 실현값
- Drawdown: CDaR(Conditional Drawdown at Risk), EDaR, MaxDD(Calmar Ratio), Ulcer Index
- 분산: MAD, Gini Mean Difference
- Kelly 로그-최적 포폴: `Logarithmic Mean Risk` 목적함수(= full Kelly 연속시간 형태)
- Hierarchical Clustering: HRP + HERC(Hierarchical Equal Risk Contribution)

**V3 시사점:**
- V3는 CVaR/VaR를 **측정**으로 보유. Riskfolio의 CDaR(= 드로다운의 CVaR 아날로그)은 V3 drawdown circuit-breaker를 **확률적 임계값**으로 설정할 때 이론 근거가 됨.
- Kelly 로그-최적이 full Kelly이면 파산 리스크가 줄어도 변동성 극심 → 한국 소형주에 fractional Kelly(0.25~0.5 스케일) 권장.

---

### 2-3. skfolio (⭐2,026) — `skfolio/skfolio`

**언어:** Python | **라이선스:** BSD-3 | **최근 활동:** 2026-06-12

**핵심 기능:**
- scikit-learn Pipeline 호환 → `GridSearchCV`로 리스크 측도 자체를 하이퍼파라미터 탐색 가능
- `RiskBudgeting(risk_measure=RiskMeasure.CVAR)` 한 줄로 CVaR 리스크 패리티
- CDaR·EDaR·MaxDD·Average Drawdown 포함 전체 Drawdown 리스크 측도
- Entropy Pooling + CVaR 결합 (`EntropyPooling(cvar_views=["GE == 0.08"])`)
- 교차검증 포폴 최적화 (`KFold` walk-forward 내장)

**V3 시사점:** 종목별 CVaR 기여도를 **동일화**하는 RiskBudgeting이 V3 anti-martingale TranchePlan(총리스크 1R 고정)의 포트폴리오 확장판. 다중 포지션일 때 각 종목 CVaR 기여를 추적하면 gross exposure cap보다 정교한 제어가 가능.

---

### 2-4. cvxportfolio (⭐1,226) — `cvxgrp/cvxportfolio`

**언어:** Python | **라이선스:** GPL-3.0 | **최근 활동:** 2026-06-12 | **저자:** Stanford Boyd Lab

**핵심 기능:**
- 온라인 포폴 최적화(OPO) — 매일 목표 가중치를 CVXPY로 산출
- 전환비용(거래세·슬리피지) 명시적 제약 포함
- 매일 예제 전략을 cron으로 실행하고 결과를 레포에 커밋 (라이브 운용 레퍼런스)
- `Holding Cost`·`Transaction Cost`를 목적함수에 직접 반영

**V3 시사점:** V3 A2 size-aware 비용 단일소스와 동형. cvxportfolio의 전환비용 페널티 방식을 V3 verdict VerdictParams에 quadratic 슬리피지 항으로 추가하면 비용 민감 포지션 크기 결정에 이론적 근거 확보.

---

### 2-5. convexfi/riskparity.py (⭐322) — `convexfi/riskparity.py`

**언어:** Python/Rust | **라이선스:** MIT | **최근 활동:** 2026-05-13

**핵심 기능:**
- Spinu(2013) 볼록 정식화 + Griveau-Billion 사이클 방법 (빠름)
- 비볼록 일반 케이스: SCA(Successive Convex Approximation, Feng&Palomar 2015)
- 경계 제약·부등식 제약 지원 (포지션 상한과 결합 가능)
- JAX 기반 고차원 가속 (GPU 지원)

**V3 시사점:** V3가 MAX_POSITIONS=5개 포지션을 운용할 때 각 종목 변동성(ATR)에 반비례 사이징 → Equal Risk Contribution과 동치. riskparity.py로 수식 검증 가능.

---

### 2-6. jcrichard/pyrb (⭐130) — `jcrichard/pyrb`

**언어:** Python | **라이선스:** MIT | **최근 활동:** 2026-03-16

**핵심 기능:**
- 일반화 리스크 측도 `R(x) = -π^T x + c * sqrt(x^T Σ x)` (Gaussian VaR/ES, 변동성 포함)
- 경계 제약 ERC·리스크 예산화·기대수익 포함 리스크 패리티
- Roncalli(2015)·Richard-Roncalli(2019) 학술 구현

**V3 시사점:** 종목별 리스크 예산을 명시 (`risk_budget=[0.3, 0.3, 0.2, 0.2]`) — V3 TranchePlan이 "총리스크 1R"을 고정하는 것과 달리 이 방식은 종목별 할당 비율을 지정 가능. 멀티 포지션 확장 시 참조.

---

### 2-7. deltaray-io/kelly-criterion (⭐115) — `deltaray-io/kelly-criterion`

**언어:** Python | **라이선스:** MIT | **최근 활동:** 2026-05-25

**핵심 공식:**
```
f_i = m_i / s_i^2
```
- `m_i` = i번째 자산 수익률 평균
- `s_i` = i번째 자산 수익률 표준편차
- 자산 독립 가정 시 최적 레버리지

**한계:** 자산 독립 가정이 상관 있는 주식 포폴엔 과레버리지 위험. **Fractional Kelly (0.25~0.5배)** 실무 표준.

**V3 시사점:** Ernie Chan 책 참조 구현. V3 risk_sizer(1R 고정, ATR 기반)는 사실상 **변동성 정규화 사이징**(= 변동성역수 비례)으로 Kelly 근사. 차이: Kelly는 기대수익률 `m_i` 입력 필요 → V3 forward edge 측정(M1)이 성숙하면 Kelly 레이어 추가 가능.

---

### 2-8. fortitudo-tech/fortitudo.tech (⭐298) — `fortitudo-tech/fortitudo.tech`

**언어:** Python | **라이선스:** (상용 라이브러리 오픈소스 subset) | **최근 활동:** 2026-05-27

**핵심 기능:**
- Sequential Entropy Pooling (SeqEP) — 뷰 충돌 없이 복수 시나리오 반영
- CVaR 최적화 (CVXPY 기반, 참조 구현 명확)
- Fully Flexible Resampling (FFR) — 부트스트랩 불확실성 정량화

**V3 시사점:** V3 CVaR 측정 레이어에 Entropy Pooling을 결합하면 "하락 regime에서의 시나리오 뷰"를 CVaR에 통합 가능. fortitudo의 CVaR 연산 코드는 V3 common/quant 레이어 CVaR 정식화 교차 검증 레퍼런스.

---

## 3. V3 적용 아이디어 (측정 전제·원칙 G)

> 모두 "측정 먼저, 가중은 측정 통과 후"(원칙 G). 아래 아이디어는 구현 전 forward verdict로 edge 확인 필수.

### 아이디어 1 — CDaR 기반 drawdown circuit-breaker 임계값 보정
**현황:** V3 A3 circuit-breaker는 HWM 대비 8% 고정 임계값.
**강화 방향:** Riskfolio-Lib의 CDaR(Conditional Drawdown at Risk, 95%) 개념 적용 — 히스토리컬 드로다운 분포에서 상위 5% worst 드로다운의 평균을 임계값으로 동적 산출. 드로다운이 CDaR를 초과하면 사이즈 축소 or circuit-breaker 발동.
**구현 위치:** `v3_trader/risk/risk_engine.py` `_chk_drawdown` → `CDaR` 동적 임계값으로 교체 (측정 통과 후).

### 아이디어 2 — 변동성 정규화 ATR 사이징 → 명시적 Risk Parity 검증
**현황:** `risk_sizer`가 `stop_distance / ATR` 비율로 수량 산출 = 사실상 변동성 역수 비례.
**강화 방향:** `convexfi/riskparity.py` ERC 공식으로 **현재 사이징이 ERC에 얼마나 근접한가** 사후 측정. 근사 오차가 크면 공분산 항 추가 (다중 포지션 상관관계 반영).
**구현 위치:** `common/quant/` 측정 프리미티브로 추가, 생산 경로 무영향.

### 아이디어 3 — Fractional Kelly 사이징 레이어 (측정 후)
**현황:** V3 forward edge 측정(M1)이 신호별 `edge_pct` 산출 중.
**강화 방향:** `edge_pct`와 `σ_signal` 확보 시 `f = edge_pct / σ^2 * 0.25` (quarter Kelly) 산출 → 현재 ATR 사이징과 min() 취해 상위 캡. 단, M1 데이터 누적(`≥2 disjoint cohort`) 확보 전 도입 금지(원칙 G).
**구현 위치:** `v3_discord/scanner/reject_tracker/verdict.py` → RejectVerdict에 kelly_f_fraction 필드 추가.

### 아이디어 4 — TranchePlan anti-martingale + 종목별 CVaR 리스크 예산 결합
**현황:** TranchePlan은 분할진입 시 "가격 strict 내림차순·수량 non-increasing·총리스크 1R 고정"으로 anti-martingale 보장.
**강화 방향:** 분할 1차·2차·3차 tranche의 CVaR 기여도를 skfolio `RiskBudgeting` 공식으로 사전 검증. tranche별 CVaR가 단조 증가(2차가 1차보다 크면 물타기 구조)이면 plan 거부 로직 추가.
**구현 위치:** `v3_trader/entry/tranche_plan.py` `__post_init__` 확장.

### 아이디어 5 — 거래비용 명시 페널티 (cvxportfolio 방식)
**현황:** V3 A2에서 size-aware 비용이 single source로 verdict에 반영. 단 진입 결정 시 비용 페널티는 soft signal.
**강화 방향:** cvxportfolio의 `Transaction Cost` 명시 반영 방식 — 매회 진입 결정 시 `turnover_krw × cost_pct` 페널티를 `net_expected_edge`에서 차감, 페널티 후 net edge < 0이면 REJECT. 현재는 verdict 단계에서만 반영.
**구현 위치:** `v3_trader/entry/entry_decider.py` → REJECT 분기에 net_edge 조건 추가.

---

## 4. 제외·주의 사항

| 리포 / 패턴 | 이유 | V3 철학 위반 여부 |
|---|---|---|
| `aronkiptoo/DerivProBotv6` | README 본문에 "Martingale risk management" 명시 — 손실 후 사이즈 증가 | **V3 철학 위반 (물타기 금지·anti-martingale 원칙)** |
| Full Kelly (미스케일 적용) | `f = m/σ^2` 그대로 주식에 쓰면 레버리지 3~4배 일상 — 파산 경로 | **과레버리지 위험, 반드시 fractional(0.25~0.5)으로만** |
| ML 예측 기반 포지션 최적화 (deepdow, CFMTech/Deep-RL) | 모델 예측 과적합 리스크 + look-ahead bias 가능성 높음 | **원칙 G 위반 가능 (백테스트 ≠ 봇 로직)** |
| `bsaw2019/Crypto_Trader` (Q-Learning) | RL 에이전트가 crypto 전용, KR 주식 시장구조와 무관 | V3 적용 부적합 |
| Leveraged portfolio (Riskfolio 내 `short positions + leveraged` 기능) | KR 주식 숏·레버리지는 V3 scope 외 | 사용 금지 (Phase 6 이전) |

---

*수집: 2026-06-14, gh search repos 다중 키워드 (position sizing / kelly criterion / portfolio optimization / risk parity) + README 확인 실시.*

# 매매 알고리즘 · 퀀트 · 백테스팅 — GitHub 핫 리포 (2026-06-14 수집)

> STOCKBOT V3 measure-then-weight / 반과적합(DSR·PBO·purged-CPCV) 강화 목적.
> 수집: 2026-06-14. star 수는 gh CLI 실측값. 모든 정보는 gh search/api 출력에서 직접 발췌.

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ (수집: 2026-06-14) | 언어 | 최근활동 | 한줄 설명 | V3 관련성 |
|---|---|---|---|---|---|
| [mementum/backtrader](https://github.com/mementum/backtrader) | 21,964 | Python | 2026-06-13 | 이벤트 기반 백테스트+라이브 트레이딩 프레임워크, 122개 지표 내장 | 중 — 이벤트 루프 구조·비용 모델 참조 가능, 룩어헤드 내장 가드 없음 |
| [microsoft/qlib](https://github.com/microsoft/qlib) | 44,356 | Python | 2026-06-13 | MS AI 퀀트 플랫폼: 데이터→모델→백테스트→실행 전 파이프라인, Point-in-Time DB | **높음** — purged CV·IC/ICIR 측정·포트폴리오 최적화·regime 모델링 포함 |
| [polakowo/vectorbt](https://github.com/polakowo/vectorbt) | 7,906 | Python | 2026-06-13 | NumPy+Numba 벡터화 백테스트, 수천 파라미터 조합 동시 실행, walk-forward 내장 | **높음** — 대규모 파라미터 스윕·walk-forward·ML 라벨 생성·QuantStats 통합 |
| [kernc/backtesting.py](https://github.com/kernc/backtesting.py) | 8,514 | Python | 2026-06-13 | 경량 백테스팅: Sharpe/Sortino/Calmar/SQN 등 상세 통계, 내장 옵티마이저 | 중 — 단순 전략 빠른 검증, 통계 출력 참조 가능 |
| [ranaroussi/quantstats](https://github.com/ranaroussi/quantstats) | 7,283 | Python | 2026-06-13 | 포트폴리오 성과 분석: Sharpe/Sortino/Calmar/Monte Carlo, HTML 티어시트 | **높음** — 전략 성과 리포트·Monte Carlo 부도 확률·drawdown 분석이 V3 측정 consumer로 직결 |
| [hudson-and-thames/mlfinlab](https://github.com/hudson-and-thames/mlfinlab) | 4,834 | Python | 2026-06-13 | López de Prado 기반 ML 금융 툴박스: 백테스트 과적합 도구·CPCV·DSR·labeling | **최고** — V3가 이미 구현한 DSR/PBO/purged-CPCV의 레퍼런스 구현체. 비교·갭 파악 핵심 |
| [edtechre/pybroker](https://github.com/edtechre/pybroker) | 3,421 | Python | 2026-06-13 | ML 기반 알고트레이딩: Walkforward Analysis, bootstrapping 신뢰구간, Numba 엔진 | **높음** — walk-forward + bootstrapping 신뢰구간이 V3 DSR/PBO 보완 가능 |
| [quantopian/alphalens](https://github.com/quantopian/alphalens) | 4,323 | Jupyter | 2026-06-13 | 알파 팩터 분석: IC·ICIR·분위수 수익률·turnover·그룹별 분석 tear sheet | **높음** — V3 신호별 IC/ICIR 측정 파이프라인과 직접 비교 가능, get_clean_factor_and_forward_returns 구조 참조 |
| [wilsonfreitas/awesome-quant](https://github.com/wilsonfreitas/awesome-quant) | 26,760 | HTML | 2026-06-13 | 퀀트 파이낸스 라이브러리·도구 큐레이션 목록 | 중 — 도구 탐색용 인덱스 |
| [PyPortfolio/PyPortfolioOpt](https://github.com/PyPortfolio/PyPortfolioOpt) | 5,782 | Jupyter | 2026-06-13 | 포트폴리오 최적화: Mean-Variance·Black-Litterman·HRP·공분산 추정 | 중 — 포트폴리오 레벨 리스크 배분, 다중 포지션 확장 시 참조 가능 |

---

## 2. 백테스트 프레임워크 심층 (top 7)

### 2-1. mementum/backtrader — ⭐21,964

**룩어헤드 방지**: Cerebro 이벤트 루프가 `next()` 호출 시 "당시까지의 데이터"만 노출하나, 사용자가 데이터를 직접 참조하면 누수 가능. 내장 `Cheat-on-Close/Cheat-on-Open` 모드는 **의도적 룩어헤드**이므로 V3에서는 OFF 필수.

**비용 모델**: `Commission` 클래스로 퍼센트·절대·슬리피지·거래세 별도 지정 가능. KR 0.20% 세율은 직접 구성 필요.

**통계**: TimeReturn·Sharpe·SQN Analyzer 내장. DSR/PBO·walk-forward는 별도 구성 필요.

**V3 관련**: 이벤트 루프·비용 모델 설계 참조용. V3의 measure-then-weight에 필요한 forward verdict 구조는 직접 구현해야 함.

---

### 2-2. polakowo/vectorbt — ⭐7,906

**핵심 강점**:
- NumPy 배열에 수천 개 파라미터 조합을 패킹해 동시 실행 → 대규모 파라미터 스윕이 시간 단위에서 초 단위로 단축
- Optional Rust 엔진(JIT 오버헤드 없음)
- **Walk-forward optimization 내장** (`Splitter`, 슬라이딩/확장형 윈도우)
- **ML 라벨 생성**(triple-barrier, fixed-time-horizon) 포함
- QuantStats 통합으로 성과 분석 원스톱

**룩어헤드**: 벡터화 특성상 미래 데이터가 배열에 함께 있어 사용자 부주의 시 누수 위험. V3의 `detect_swings(base[:-1])` 같은 명시적 경계 설정 패턴이 필요.

**비용 모델**: `fees`, `slippage`, `fixed_fees` 파라미터로 구성. size-aware impact(Bouchaud sqrt-impact)는 사용자 정의 함수로 구현 가능.

**V3 관련**: DSR 측정을 위한 대규모 strategy sweep에 직접 활용 가능. V3의 `run_overfitting_analysis`를 vectorbt 기반으로 가속하는 경로 검토 가치 있음.

---

### 2-3. kernc/backtesting.py — ⭐8,514

**출력 통계**(실제 README 예시):
```
Sharpe Ratio: 0.66 / Sortino Ratio: 1.30 / Calmar Ratio: 0.77
SQN: 1.78 / Kelly Criterion: 0.6134 / Profit Factor: 2.13
Max Drawdown: -33.08% / Max Drawdown Duration: 688 days
```

**룩어헤드**: `Strategy.next()` 호출 구조상 당시 봉까지만 접근. `self.data.Close[-1]` 이전 봉 접근 패턴 제공.

**비용 모델**: `commission` 퍼센트 단일값. 복합 비용(세금+슬리피지+impact) 조합은 직접 구현.

**walk-forward**: 내장 없음. `bt.optimize()` 그리드 서치만 제공 (과적합 조장 위험 있음).

**V3 관련**: 단순 전략 빠른 검증·KellyC 사이징 참조. SQN이 V3 DSR/PBO와 비교 지점.

---

### 2-4. edtechre/pybroker — ⭐3,421

**핵심 강점**:
- **Walkforward Analysis**: 훈련 윈도우→테스트 윈도우 롤링 자동화, "훈련 데이터로 학습한 모델이 실제 거래에서 어떻게 작동하는지" 시뮬레이션
- **Bootstrapping 신뢰구간**: 무작위 부트스트래핑으로 거래 지표의 신뢰구간 제공 → 단일 sharpe 숫자보다 신뢰성 높음
- Numba 기반 빠른 실행
- AKShare 연동(A주 데이터) → KR 데이터 어댑터 구현 시 한국 주식 적용 가능

**룩어헤드**: `WalkForward` 클래스가 훈련/테스트 경계를 관리하나, 사용자가 지표를 직접 계산할 때 누수 주의 필요.

**V3 관련**: V3의 `walk_forward_purged_cv`와 직접 비교 가능. Bootstrapping 신뢰구간이 V3 DSR의 분모(시뮬레이션 분포) 보완책으로 검토 가치 있음.

---

### 2-5. microsoft/qlib — ⭐44,356

**핵심 강점**:
- **Point-in-Time 데이터베이스**: 공시 시점 기준 데이터 저장 → 스러바이버십 편향·룩어헤드 구조적 차단
- Alpha seeking → Risk modeling → Portfolio optimization → Order execution 전 체인
- **IC/ICIR 측정** 내장, 팩터 분석 파이프라인
- Nested Decision Framework(인트라데이 고빈도 포함)
- RD-Agent: LLM 기반 자동 팩터 마이닝(2024 출시)
- 감독학습·시장 동적 모델링·강화학습 지원

**룩어헤드**: Point-in-Time DB가 근본 차단. 단, 사용자 정의 피처에서는 별도 주의 필요.

**V3 관련**: V3 IC/ICIR 구현과 비교·벤치마크 적합. 전체 파이프라인 설계 참조. KR 시장 커버리지는 사용자가 데이터 어댑터 추가 필요.

---

### 2-6. quantopian/alphalens — ⭐4,323

**핵심 기능**:
- `get_clean_factor_and_forward_returns`: forward return 계산을 **factor date 기준**으로 정렬하고 look-ahead 경계 명시
- IC·ICIR·분위수 수익률·turnover 분석 tear sheet 자동 생성
- 그룹별(섹터 등) 분석 지원

**V3 관련**: V3의 `thesis_cohort.py`(M1 측정)와 직접 비교 가능. `get_clean_factor_and_forward_returns`의 **look-ahead 경계 처리 방식** 이 V3 `anchor=last_seen` 고정 결정과 동일 문제를 어떻게 해결하는지 참조 가치 높음. ⚠️ Quantopian 서비스 종료로 PyPI 버전은 유지보수 한계 있음.

---

### 2-7. ranaroussi/quantstats — ⭐7,283

**핵심 기능**:
- `quantstats.stats`: Sharpe/Sortino/Calmar/VaR/CVaR/max_drawdown/CAGR 등 30+ 지표
- `quantstats.plots`: drawdown curve, monthly returns heatmap, rolling stats
- `quantstats.reports`: HTML 티어시트(benchmark 비교 포함)
- **Monte Carlo 시뮬레이션**: `montecarlo(returns, sims=1000, bust=-0.20, goal=0.50)` → 부도·목표달성 확률

**V3 관련**: V3 성과 리포트 consumer로 바로 사용 가능. `qs.stats.sharpe(returns)` 한 줄이 V3 rejection/acceptance 측정 결과를 빠르게 시각화. Monte Carlo는 V3의 DSR 분포 시뮬레이션 보완책.

---

## 3. 반과적합·검증 도구

### 3-1. hudson-and-thames/mlfinlab — ⭐4,834 (최고 관련성)

López de Prado 저서 "Advances in Financial Machine Learning"의 **공식 구현 레포지토리**. V3가 이미 구현한 개념들의 레퍼런스 코드.

**포함 모듈**:
- **Backtest Overfitting Tools**: Probability of Backtest Overfitting(PBO), Minimum Backtest Length(MinBL), Deflated Sharpe Ratio(DSR)
- **Cross-Validation**: Purged K-Fold CV, Combinatorial Purged CV(CPCV)
- **Sampling**: Sequential Bootstrap, Event-based sampling(triple-barrier)
- **Feature Importance**: MDI, MDA, SFI(orthogonal features)
- **Bet Sizing**: Kelly, Fractional Kelly, Bet sizing from ML predictions
- **Data Structures**: Dollar/Volume/Tick bars(정보 기반 바)

**V3 비교 포인트**:
- V3 `common/quant/`: `deflated_sharpe_ratio`, `prob_backtest_overfitting`, `purged_combinatorial_cv` → mlfinlab 동명 모듈과 수식·파라미터 비교 권장
- V3는 "세션 단위 n_obs" 정의를 명시적으로 선택했는데, mlfinlab이 어떻게 처리하는지 참조 가능
- ⚠️ 라이선스: All Rights Reserved (유료 구독). 공개 README로 구조 파악 후 V3 자체 구현과 비교만 허용.

---

### 3-2. vectorbt walk-forward 기능 (polakowo/vectorbt 내)

`vbt.splitters.RollingSplitter` / `ExpandingSplitter`:
- 슬라이딩 윈도우: 고정 훈련 기간을 이동
- 확장 윈도우: 훈련 기간을 점진적 확장
- `n_splits`, `window_len`, `set_lens` 등 세밀한 제어

V3의 walk-forward 구현과 비교 시, 특히 **embargo 기간**(훈련→테스트 사이 gap) 처리 방식을 확인할 것.

---

### 3-3. freqtrade lookahead-analysis 도구 — ⭐51,413

```
freqtrade lookahead-analysis --strategy MyStrategy
```

전략 코드에서 룩어헤드 편향을 **자동 탐지**하는 서브커맨드. `recursive-analysis`도 내장.

**V3 관련**: V3는 detect_swings(base[:-1]) 같은 수동 가드를 사용하는데, freqtrade의 자동 탐지 방식(백테스트 결과를 반복 실행해 미래 데이터 참조 여부 검사) 아이디어를 V3 CI 게이트에 응용 가능.

---

### 3-4. pybroker Walkforward + Bootstrapping

```python
strategy.backtest(
    start_date='1/1/2020', end_date='1/1/2023',
    walkforward=WalkForward(windows=[(365, 90)])  # 1년 훈련, 90일 테스트
)
# 결과에 bootstrapping 신뢰구간 포함
```

V3의 `purged_combinatorial_cv`(CPCV)가 더 엄격하나, pybroker bootstrapping의 **신뢰구간 표현** 방식이 성과 리포트 시각화에 보완 가능.

---

## 4. V3 적용 아이디어 (측정 전제·원칙 G)

> **전제**: 아래는 모두 측정 게이트 후 적용 아이디어. 적용 전 DSR/PBO/purged-CPCV 통과 필수(원칙 G).

### 아이디어 1 — vectorbt 기반 DSR/PBO sweep 가속

**현황**: V3 `run_overfitting_analysis`는 strategy config 조합을 순차 실행.
**제안**: vectorbt의 NumPy 배열 패킹을 활용해 수백~수천 파라미터 조합을 동시 백테스트 → DSR 분모인 "시뮬레이션 분포" 표본 수를 대폭 확대. 현재 소규모 n_trials 문제(데이터 부족)를 커버할 수 있음.
**측정 게이트**: vectorbt sweep → 결과 분포 → V3 `deflated_sharpe_ratio(trials_n=실제_스윕수)`로 검증.

### 아이디어 2 — alphalens IC/ICIR 파이프라인 통합

**현황**: V3 `thesis_cohort.py`가 forward_outcome·velocity·maturation_lift 측정.
**제안**: alphalens `get_clean_factor_and_forward_returns` API를 V3 신호별 IC 측정의 벤치마크로 활용. 특히 **look-ahead 경계 처리** 코드를 실코드 grep으로 확인해 V3 `anchor=last_seen` 정합성 검증.
**측정 게이트**: alphalens IC lift > 0 → V3 family 비우고 forward edge 누적 후 비교.

### 아이디어 3 — quantstats HTML 티어시트를 V3 측정 consumer로

**현황**: V3 성과 측정 결과(reject_tracker, tag_verdict, thesis_cohort)가 JSON으로 영속되나 시각화 없음.
**제안**: `qs.reports.html(strategy_returns, "KOSPI")` 패턴으로 V3 paper trading 수익률을 시장 대비 성과로 시각화. Monte Carlo `bust=-0.10`(최대 허용 drawdown)→부도 확률 정기 모니터링.
**측정 게이트**: paper 수익률 ≥ 3개월 누적 후 리포트 생성.

### 아이디어 4 — pybroker bootstrapping 신뢰구간을 V3 DSR 리포트에 추가

**현황**: V3 DSR은 단일 수치. 소표본에서 신뢰구간 표현 없음.
**제안**: pybroker 스타일의 bootstrapping으로 V3 per-signal edge 지표에 95% CI 추가. "이 신호의 Sharpe = 0.8 [0.3, 1.2]" 형태로 과신 방지.
**측정 게이트**: bootstrap CI 하단이 DSR 임계값을 넘을 때만 신호 promote.

### 아이디어 5 — freqtrade `lookahead-analysis` 방식의 자동 룩어헤드 탐지 CI 게이트

**현황**: V3는 detect_swings(base[:-1]), Codex /codex-quant로 수동 검증.
**제안**: "동일 전략을 실제 날짜 순서와 역순으로 실행해 결과 차이를 비교"하는 freqtrade 방식을 V3 pytest suite에 추가. 특정 신호를 forward-only 모드와 full-data 모드로 실행해 Sharpe 차이가 임계값 이상이면 CI 실패.
**측정 게이트**: 신규 specialist 추가 시 의무 실행 → 룩어헤드 회귀 자동 차단.

---

## 5. 제외/주의

| 리포 | 제외 이유 |
|---|---|
| [freqtrade/freqtrade](https://github.com/freqtrade/freqtrade) ⭐51,413 | 크립토 전용(지원 거래소 전부 Binance/Bybit/OKX 등). KR 주식 데이터 어댑터 없음. 단, lookahead-analysis CLI는 방법론 참조 가능 |
| [hummingbot/hummingbot](https://github.com/hummingbot/hummingbot) ⭐18,875 | 크립토 HFT 마켓메이킹 전용 |
| [scrtlabs/catalyst](https://github.com/scrtlabs/catalyst) ⭐2,563 | 크립토 전용 Zipline fork, 유지보수 사실상 중단 |
| [Superalgos/Superalgos](https://github.com/Superalgos/Superalgos) ⭐5,511 | 크립토 전용, JavaScript 기반 |
| [nkaz001/hftbacktest](https://github.com/nkaz001/hftbacktest) ⭐4,178 | Rust 기반 크립토 HFT. Level-2/3 주문서 특화, KR 주식 무관 |
| [quantopian/zipline](https://github.com/quantopian/zipline) ⭐19,869 | Quantopian 서비스 종료로 사실상 고아 프로젝트. 유지보수 불활성 |
| [brokermr810/QuantDinger](https://github.com/brokermr810/QuantDinger) ⭐7,954 | 크립토/Forex/주식 혼합이나 최신 star 급등이 수상함. 과적합 조장(AI trading agent 무비판 적용) 위험 |
| [HKUDS/Vibe-Trading](https://github.com/HKUDS/Vibe-Trading) ⭐12,036 | LLM "Vibe Trading" 개념 — 측정 없는 AI 직접 매매. V3 원칙G(측정 전 행동변경 금지)와 정면 충돌 |
| [enzoampil/fastquant](https://github.com/enzoampil/fastquant) ⭐1,751 | "3줄 코드" 홍보로 과적합 조장 우려. 측정·검증 레이어 없음 |
| `jesse-ai/jesse` ⭐8,034 | JavaScript 런타임, 크립토 전용 |

---

> 작성: STOCKBOT V3 GitHub 리서치 에이전트 (2026-06-14)
> gh CLI 수집 기준. 라이센스·유지보수 상태는 각 리포 직접 확인 필요.

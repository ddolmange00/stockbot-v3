# S00 자료조사 ① — 크립토 자매봇 graded conviction 구현 레퍼런스 (내부)

> 조사일 2026-07-02 · researcher 서브에이전트(read-only) · 리포 = `/Users/ljm/CRYPTO_PROJECT`
> 모든 수치 = 크립토 실코드 file:line 직접 인용. **수치 복사 금지 — 구조 패턴만 이식, 값은 KR 재도출.**

## ① 크립토 구현 사실 (file:line)

### 1. Conviction/Grade 산출 — 점수 하나(analysis_score) → 4등급

- **입력**: 각 신호엔진(trend_pullback·fibonacci·cvd_divergence·elliott·breakdown·donchian 등 20+)이
  confluence 분석 점수 + 엔진별 보너스로 `TradeSignal.analysis_score`(0~100)를 산정.
  예: `engine/decide/signal/fibonacci_pullback_signal.py:134` `analysis_score=analysis.score + 3`.
  confluence 점수 = multi-TF weighted score·market bias·ichimoku 보너스·intraday 패턴·micro score 합성
  (`engine/observe/analysis/confluence.py:9-20,143-160`).
- **등급 분류**: `engine/decide/grade/grade.py:31-33,83-91` — **A+ ≥80 / A ≥70 / B ≥cutoff / C <cutoff**.
  cutoff 기본 60, symbol 주어지면 **YAML tier×style×regime `grade_min` 셀**로 대체(`grade.py:73-81`).
- **grade_min 매트릭스**(`config/profiles/tier_thresholds.yaml`, 3 tier×2 style×3 regime=18셀):
  btc/scalp on=48·neutral=50·off=65 … small_alt/swing off=**75**. 설계 원칙(yaml:29-34):
  변동성 낮은 tier=완화, regime off=보수.
- **핵심 정책 전환(P1a, 2026-06-29)**: `grade.py:9-13` — 구 "C=진입 차단" **폐기**. 절대 cutoff 차단이
  방향-편향 score와 스케일 미스매치(실측 score 6~34 vs cutoff 64)로 **전건 0-fill** →
  전 등급 `allow_entry=True`, **등급=사이즈 tier**. -EV 차단은 RR<1·coord·risk_engine·kill_switch
  하드플로어가 별도 담당.
- grade는 style을 결정하지 않음(직교): `grade.py:93-96` — "style은 신호엔진 소유, grade는 leverage/risk_pct만".

### 2. 등급→사이징 매핑

- **grade 배수** `engine/execute/execution/grade_sizing.py:33-35,58-74`:
  **A+ 1.20 / A 1.00 / B 0.75 / C 0.25(scout)**. env 튜닝 가능, soft cap 2.0(:55).
- **Kelly 층** `engine/risk/risk/kelly_sizing.py`: Half Kelly 기본(fraction 0.5, :73-84),
  **hard cap 5%**(:87-89), min_sample **20**(:92-94), fallback=`settings.max_risk_per_trade_pct`.
  **scout floor = base×0.125**(eighth-Kelly, :97-113) — 음수 edge/zero-win이라도 no-entry 대신 scout
  (:286-296,313-322). 0.125 근거 = MacLean-Thorp-Ziemba 문헌 prior + MC(spec §a: quarter=ruin 0.6%,
  eighth=**ruin 0%**).
- **Kelly 입력(학습 폐회로)**: `engine/learn/review/trade_logger.py:674-693` — **(engine, trade_style)
  cell별 net-R 이력**(수수료 후, IMP-347), fill-artifact 가드, venue 분리(IMP-354, paper↔실 미혼입),
  cell 표본<min이면 engine-pool 폴백(starve 회피).
- **합성 지점** `engine/execute/execution/executor.py:2114-2120`:
  `combined_mult = ev×seq×kelly_factor×damper×grade_factor×lves×confluence×vol_target×style_regime×trend_phase`
  후 clamp(IMP-378).
- **레버리지 층** `engine/risk/risk/leverage_policy.py:33-52`: (style,grade) 테이블 —
  scalp A+10x/A7x/B5x · swing 5/4/3 × 심볼계수(BTC 1.0/ETH 0.8/…).

### 3. 전략별 관리 차등

- **grade→관리 차등은 없음**(직교 설계). 관리 차등 축 = **trade_style(scalp/day/swing) + tier×regime
  + vol_state + persona**:
  - YAML 셀이 ATR geometry(atr_sl_mult 1.2~1.8 / tp1 / tp2)를 style×regime별 제공 +
    vol_state factor(calm: sl×0.85 / panic: 넓힘, `threshold_resolver.py:72-80`).
  - `engine/manage/manage/` **19모듈**: chandelier_stop·breakeven_r·dynamic_tp_reanchor·
    adaptive_time_stop·partial_exit·pyramiding_engine·reverse_exit·triple_barrier·persona_classifier·
    pre_tp_* 3종·style_manager 등 — memory "크립토 18 manage"의 실체.
  - `style_manager.py:14-17`: SWING SL=scalp×**1.5**, TP1=**1.5R**, TP2=**3.5R**(승격 시 재계산).

### 4. Shadow/실측으로 prior 조정한 이력

- 2026-05-24: BTC 2y 백테스트 OOS PF 0.80 실측 → ema_pullback 가중 0.30~0.50→0.7~1.5 수정(yaml:38-41).
- IMP-347: net-R(수수료 후) 전환 → zero-win 검증손실=no-entry 도입 → **P1a(2026-06-29)가 재대체**:
  실가동 0-fill(死의 나선: 음수 이력→risk_pct 0→영구동결) 실측 → scout floor 전환.
- **Stage-2 계획**(flow/GRADED_ENTRY_LIFECYCLE_DEEP_SPEC.md §a): 절대 임계→**분위수 등급**(상위
  10%/30%/60%), 등급별 n으로 Kelly 분수 조절(n≥300→quarter, <300→eighth), shrinkage —
  수치는 실데이터 정합 후 확정("design-first-data-last").
- 자동 폐회로 인프라: `engine_params_store.py:1-17`(walk-forward 채택 파라미터 소비, default OFF·승인
  게이트). `adaptive_grade.py:1-12`(expectancy 동적 cutoff)는 DEAD·live 미배선 명시.

## ② V3와의 구조 차이

| 축 | 크립토 | V3 현재 |
|---|---|---|
| conviction | 단일 analysis_score(0~100)→4등급, YAML 18셀 cutoff | playbook 문자열 테이블, 등급 개념 없음 |
| 진입 철학 | **차단 최소화**: 등급=사이즈, -EV 하드플로어 4종만 컷 | 동일 철학 이미 존재(soft-gate) — 정합 좋음 |
| 사이징 | base risk_pct × 곱셈 체인(grade×kelly×damper×…) + clamp | ATR sizer 고정 R(차등 없음·rr_ratio 버그로 상시 반토막) |
| 관리 | style×regime×vol_state 차등 + 19 manage 모듈 | 글로벌 1개 관리(단일 ManageParams) |
| 학습 | (engine,style) cell net-R → Kelly 폐회로(가동) | shadow cohort 수집 중, 폐회로 미배선 |

## ③ 이식 가능 vs 부적합

**이식 가능(구조 패턴 4)**:
1. **등급=사이즈 tier, 차단은 하드플로어만** — V3 soft-gate 철학·AB-0009와 정확히 동형.
   0-fill 사고 교훈(절대 cutoff가 실분포와 미스매치→전건 차단)은 V3 진입게이트 0 사고와 동일 패턴.
2. **scout floor(eighth-Kelly 0.125×)** — 死의 나선 차단 논리는 시장 무관.
3. **Kelly 곱셈 factor 구조**(base 대비 비율 환산 곱) + hard cap + min_sample 폴백 + **net-R·venue
   분리·cell 폴백 학습 위생** — V3 shadow net-R(D2 완료)이 입력으로 준비됨.
4. **분위수 등급(Stage-2) + prior→실측 2-Stage 규율**(모듈마다 근거·TBD 명시 관행 포함).

**부적합/각색 필요**:
- 레버리지 테이블 — KR 현물엔 레버리지 축 없음 → (grade→risk_pct 배수) 단일 축으로 접기.
- tier 축(btc/major_alt/small_alt) — KR 시총/유동성 tier로 재정의(셀 수치 전부 무효).
- 24/7 전제 — KR 세션 갭(오버나이트)·상하한가는 사이징 상한 별도 층 필요.
- 수수료 구조 — 크립토 taker/funding vs KR 수수료+거래세(V3 D2가 KR식 구현) — 수치 이식 금지.

## ④ 핵심 수치 요약 (전부 크립토 출처 — KR 재도출 대상)

| 항목 | 수치 | 출처 |
|---|---|---|
| 등급 임계 | A+≥80 / A≥70 / B≥cutoff / C<cutoff | grade.py:31-33 |
| cutoff(grade_min) | 48~75 (tier×style×regime 18셀) | tier_thresholds.yaml:47-311 |
| grade 사이즈 배수 | A+ 1.20 / A 1.00 / B 0.75 / C 0.25 | grade_sizing.py:33-35,74 |
| Kelly fraction | 0.5(half) 기본, scout=base×0.125 | kelly_sizing.py:77,104-113 |
| Kelly hard cap / min_sample | 5% / 20건 | kelly_sizing.py:89,94 |
| swing 관리 | SL×1.5, TP1 1.5R, TP2 3.5R | style_manager.py:14-17 |
| RR 하드플로어 | abs_min 1.0 / live_min 1.3 / enter_now 2.0 | seq_thresholds.py:23-25 |
| Stage-2 분위수 | 상위 10%/30%/60%, n≥300→quarter Kelly | flow/GRADED_ENTRY_LIFECYCLE_DEEP_SPEC.md §a |

**신뢰도**: 전부 실코드/실문서 직접 Read 인용(researcher). unverified: 크립토 봇의 현재 라이브 가동
여부·실성과 수치(스펙 헤더 "봇 OFF·testnet/paper", 2026-06-28 시점). "실측 prior 조정"의 실체는
대부분 백테스트+0-fill 실가동 진단 — 장기 shadow 성과 정합(Stage-2)은 크립토도 미완.

**V3 채택 후보(plan 입력)**: ①등급=사이즈 tier ②scout floor ③net-R cell Kelly 위생 ④2-Stage prior
규율 — 구조 채택, 수치는 KR 재도출 표기.

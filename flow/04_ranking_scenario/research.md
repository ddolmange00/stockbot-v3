# flow/04 ranking_scenario — research (근거·prior·출처)

> day/swing 스코어링 포크(§2-②)의 자료조사·이론 prior·박사토론 박제. plan.md 설계의 근거 SSOT.
> 출처: codex thread 019ef292(방법론)·검증 agent(qlib/alphalens/arxiv/DOI 9/9)·박사토론 wf_3c069c20·
> wf_328cc79e(5렌즈+github OSS agent)·내부 engine/signals 전수 인벤토리. ⛔Codex 중단 후 = 자체 스택.

## 1. edge 자료조사 (검증완료)
- **DAY edge 순위**: OFI/체결강도(Cont 2010 arxiv 1011.6402·분 decay) > intraday momentum(Heston 2010
  arxiv 1005.3535) > RVOL(Gervais 2001) > VWAP/ORB/gap(학술 약함·낮은 신뢰).
- **SWING edge 순위**: 12-1 momentum/RS(Jegadeesh-Titman 1993 ~1%/월) > 52주고점(George-Hwang 2004) >
  SUE/PEAD(Bernard-Thomas) > 수급 streak > MA/ADX(품질확인) > Piotroski(부실회피).
- **부호반전**: 단기급등 DAY`+`/SWING`0~-`; connors/oversold SWING`+`/DAY`-`; gapup DAY`+`/SWING`-`.
- **정규화 골격(qlib/alphalens 9/9)**: winsorize p1/p99 → rank pct(z보다 안정)·log1p(비율형)·robust z
  median/MAD cap[-3,3]·available-weight renorm·None-not-zero. rank-then-weighted-sum.
- ⚠️ **맹신금지 적발**: codex가 Choi-Choi-Kang(1211.6517)을 "KR reversal" 출처로 환각 오부착. KR reversal
  우세는 별도 근거(KOSPI200 weekly contrarian)로 **low-confidence**·방향만·V3 forward 검증(원칙 G).

## 2. 내부 인벤토리 (prior 주입점 — *Params frozen)
- **DAY**: intraday_signals·execution_strength·obi·foreign_member_trend·broker_flow.
- **SWING**: trend_state·rs_rating·factor_momentum·weekly_bars·pullback·vcp·connors_rsi·htf_support·차트16·
  supply_flow·piotroski·sue_pead.
- **both**: news·dart·volume_surge·gapup.

## 3. day/swing profile prior (equal-within-family + 부호/카테고리)
> prior가 인코딩하는 것 = (a) DAY/SWING 소속 (b) 부호(+/penalty) (c) 카테고리뿐. **크기는 family 내 균등**.
> 차등 weight는 forward IC가 FDR-significant∧sign-stable로 측정한 뒤에만. cardinal 22수치(v1) 폐기(curve-fit).
- **day_profile(+, equal-within-family)**: intraday_momentum·rvol_pace·execution_strength·volume_turnover(log1p)·
  news_velocity·institutional_flow(외인/기관·KR 최강 단기 alpha·volume서 분리). 보류: order_book_imbalance
  (static OBI≠signed-OFI·KR bid-wall 부호 미검증→prior 0/shadow). gapup 3분리(normal_gap+/limit_lock→limit_up축/
  VI_release 제외). penalty: negative_disclosure(bounded subtraction).
- **swing_profile(equal-within-family)**: momentum(rs_rating·factor_momentum·52w breakout, block↓)·reversion
  (connors·oversold·tail·pullback, block↑·KR 방향)·trend_quality(trend_state·weekly MTF)·value_quality
  (piotroski·sue_pead)·accumulation(supply_flow·short_cover·credit)·support_structure(htf_support hold+/broken−).
  penalty: negative_disclosure·overextension.

## 4. swing 스코어링 방법 (신호 성격별 — codex 자료조사 + 박사토론 확정)
- **monotonic percentile(linear)**: momentum(rs_rating affine `((r-1)/98)*100`·**normalize_batch BYPASS**·provider
  top-N liquid universe·재rank 금지)·SUE positive rank. 근거 JT1993·GH2004·Blitz residual.
- **coarse band(hump 방향만·LIVE)**: reversion(connors half-open·pullback closed·frozen params 재사용·신규 4점 상수
  금지). trapezoid 4경계 = pre-registered shadow(hump 타당성은 quantile-bucket forward로 earn).
- **equal-step ordinal(순서/부호만)**: trend_state{UP>SIDE>DOWN}·htf_support{RECLAIM>HOLD>NEAR>BROKEN}·piotroski
  bucket·value 2-level grade. cardinal(UP:100·SIDE:50)=거리 날조 금지. DOWNTREND hard-exclude 금지(reversion 생존).
- **saturating/cohort(측정 전용)**: supply streak `100*(1-exp(-streak/3))`·level_confluence count saturation.
  decay 미검증 → shadow/measurement만(LIVE 금지).
- **합성**: `swing_context_score = mean_available_family_scores(6 family)` → `apply_bounded_penalties`.

## 4-b. 외부 차용 prior (forward A/B·pre-register·LIVE 가중 0·`~/aibrain` stocks 도메인)
- **ibd_recency_rs(momentum 대체-입력 가설)**: `rs_raw=(cum_ret×2 + cum_ret_{t-63d})/3` → KRX 안정 universe
  percentile. A/B vs 현 rs_rating(동일 universe·purged). frozen `{recent_mult:2, lookback_d:252, recent_anchor_d:63}`.
  ⚠️KR-adapt: KOSPI/KOSDAQ 상대·survivorship 가드. 현 rs_rating affine LIVE 불변.
- **minervini_trend_template(trend_quality sub-signal)**: 8-point stage-2 boolean(close>SMA150>SMA200 등)·sign-only(+)·
  frozen 경계·equal-within-family. ⚠️KR-adapt: 252영업일 SMA·관리종목 제외. boolean ordinal만(trapezoid/cardinal 금지).
- 둘 다 BUILD 게이트 = S4 forward IC primitive(봇-off·정의 등록만).

## 5. 박사토론 박제
- **CRITICAL(wf_3c069c20)**: ①family_scores 통로 비구현(frozen 8필드 whitelist drop·max 뭉갬·음수 소멸)
  ②forward-IC per-factor substrate 부재 ③0.7-anchor 잠금(죽은 prior가 live reversion 능가).
- **owner 결정**: D1=신규 필드(`raw_factors`·family 위에 얹지 않음·round-trip 소실 회피) · D2=글로벌/KR 2-prior
  pre-register·방향만 · D3=ranker batch 단일 정규화 SSOT·안정 universe·N≥30 · 구현순서 역전(측정 snapshot 먼저).
- **scope contract(HARD code·selection-bias 차단)**: momentum=provider top-N liquid / reversion·accumulation=
  scout_survivors / DAY 미시구조=intraday_top_cap. clean_ohlcv_universe는 별 레이어.
- **과적합 가드 7**: equal-within-family/sign-only·frozen params 재사용·equal-step ordinal·quantile-bucket 측정
  (BUILD·DoF pre-register)·forward IC joint gate(FDR/DSR)·unconditional raw emit·cardinal-averaging 금지.
- **owner #1(load-bearing)**: quantile-bucket forward 측정 primitive 부재 → build now vs coarse-only ship·defer
  (봇-off·forward 없어 defer 자연). **owner #5**: flow/OBI cohort-only defer(KR 최강 alpha 오부호 방지).

## 6. 출처 URL
Cont 2010(arxiv 1011.6402)·Heston 2010(arxiv 1005.3535)·Jegadeesh-Titman 1993·George-Hwang 2004·
Bernard-Thomas(PEAD)·Gervais 2001(RVOL)·Harvey-Liu-Zhu(data-snooping)·Bailey-López de Prado(DSR/PBO)·
qlib processor.py·alphalens performance.py. codex thread 019ef292·박사토론 wf_3c069c20·wf_328cc79e.

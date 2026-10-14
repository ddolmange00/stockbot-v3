# 특징 층 기능 보존 대응표 — 현재 계산 전수 (8f, 2026-10-14)

> 특징 층 설계(`2026-10-14-feature-layer-design.md`)의 부록. 리드 08 "기능 보존 대응표 — 지금 있는 모든 지표·특징·구조 계산을 '지금 위치 → 레지스트리 특징 이름'으로, 값이 다른 중복은 정본과 차이를 적어라".
> 범위 = 태그 `pre-restructure-20261014`(96f3731d4) 병합 트리(C:\t\5a-brief 25434017a)의 `rust/`: stock-host composition(derive*, score_*, forecast_inputs, regime_basis, kr_flow, quotes 등), stock-data(indicators, intraday*, resample, regime, breadth, factor, volume_basis, structure/*, screen/*, kr_derive/*, quant 중 시장 특징), 그리고 같은 값을 따로 계산하는 바깥 소비처. 조사 = 줄 대조 전수(조사 보조), 주요 불일치 주장(평탄 RSI 100 · key_levels n−2 · 등록부 warmup 200 vs 커널 264 · `roll_minutes` epoch 고정·온전 버킷만 등)은 원문에서 직접 확인. **UNCONFIRMED** 표시는 줄을 직접 못 본 것.
> 첫 열 = 레지스트리 이름 제안(`<tf>_<measure>[_<param>]`), 괄호 = 지금 발행 키. 각 행은 구현 때 '정본으로 옮김 / 유지(커널) / 뜻이 달라 이름을 나눔 / 값 합침(V — 설계 §9)' 중 하나로 닫힌다 — 대응 없는 옛 코드는 지우지 않는다.

**경로 약어**: `SD:` = rust/stock-data/src/ · `SH:` = rust/stock-host/src/composition/ · `SS:` = rust/stock-strategy/src/ · `SU:` = rust/stock-host/src/surface_http/ · `TD:` = rust/stock-data/tests/ · `TH:` = rust/stock-host/tests/.
**반올림**: FS = `fixed_from_stat`(최단 십진, ≤ 6자리, half-even, 뒤 0 제거; SH:derive.rs:5136) · HE = half-even · HA = `f64::round`(반은 0 에서 멀리) · Floor/Ceil.
**가격 기준**: PB = 레인의 가격 기준(SH:derive.rs:4629 `DailyLane::of` → SH:derive_basis.rs:428 `series`, 마지막 절단 뒤 수정 봉) · RAW = 저장 봉. **거래량 기준** VB = SH:derive.rs:2357–2372(창의 모든 세션이 알려져 있으면 KR 정규장 거래량, 아니면 일봉; 사실에 `volume_basis` 코드).

## 1. 이동평균·기울기

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 발행·소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| d1_sma_{5,20,60,120,240} (`sma_5`…`sma_240`) | SD:indicators.rs:sma:360 | D1 종가, 뒤로 w | f64, 단순 합/w, 평균 ≤ 0 → None | w → `Ok(None)` | 등록부 SD:feature_registry.rs:574–583. **러너 사실 없음**. SU:analysis/chart.rs:1802(5/20/60/120), SH:invalid.rs:212(PB-PULL L1 SMA50), level_engine `ma_evidence`, stock-py `sma` | key_levels ExactMean [5,20,60,120,**224**] · regime `sma_local` · pyf::sma(Neumaier) · setups `S::sma` · score_geometry 인라인 · trend_template/trend_state/derive_acc 정수 합 |
| d1_ema_{10,21} · d1_sma_{50,150,200} · w1_sma_{10,30} (CONFLUENCE MA 띠 구성 `D1:EMA21` …) | SD:structure/level_engine.rs:ma_evidence:996 (`MA_SET`:983) | D1/W1 종가(PB, VB 레인), EMA = `ema_series`, SMA = `indicators::sma` | Price, 봉 척도로 HE(:1031) | 기간별, 모자라면 근거 없음 | CONFLUENCE 띠(SH:derive.rs:3042) | — |
| 이동평균 기울기 ppm (`trend_slope_d1_ema10`·`_d1_ema21`·`_d1_sma50`·`_d1_sma150`·`_d1_sma200`·`_w1_sma10`·`_w1_sma30`) | SD:level_engine.rs:1048–1050, 키 SH:derive.rs:692·3111 | 지금 vs 5 봉 전(`MA_SLOPE_BARS`) | i64 ppm **HA**, 척도 0 | 기간+5 → 없음 | CONFLUENCE, `trend_quality` 상승 비중 | tiers 기울기(EMA20, 같은 HA) |
| EMA 계열 | SD:indicators.rs:ema_series:428, `ema_series_values`:458 | 종가, 첫 w 의 SMA 씨앗, α = 2/(w+1), 첫 ≤ 0 에서 끝 | f64 | w − 1 | tiers, level_engine, SH:manage.rs:4973(D1 EMA20 → `to_price` HA), :5091(PM 전환 EMA), SH:counterfactual.rs:607, SU 차트 EMA·MACD(oscillators.rs:101–110, 12/26/9) | setups `S::ema_c`(setups.rs:703, 계열 처음에서 씨앗, 단순 합) |
| d1_ma_level_{support,resistance} (KeyLevels `ma_support`/`ma_resistance`) | SD:structure/key_levels.rs:ma_levels:280 | D1 종가, [5,20,60,120,224], \|가격 − MA\| ≤ 2 ATR | `ExactMean` 정수 합, 지지 **Down**/저항 **Up**, `value_stat` f64 보존 | 기간별 | key levels → ZONES, 스타터 사다리(SH:derive.rs:1793) | 224 vs 등록부 240 |
| bench_sma50/200·bench_close (`benchmark_sma50`·`benchmark_sma200`·`benchmark_close`·`market_direction_gate`) | SH:derive_acc.rs:market_direction:260 | 기준 지수 D1(RAW) 50/200 | 정확: Σ×2 척도+2, Σ×5 척도+3, 정수 비교 | 200 → 사실 없음 | BENCHMARK.MA50_MA200(ACC 관문) | trend_state·setups `uptrend()` 와 같은 술어 계열 |
| idx_ma200_dist_pct (`ma200_dist_pct`)·`ma50_200_spread_pct`·`ma200_slope_20d_pct`·`ma20_dist_pct`·`ma50_dist_pct` | SD:regime.rs:829–837, 919–922 (`sma_local`:643) | 지수·보드 지수 D1 f64 | f64 → FS(SH:derive_regime.rs:733) | 추세 264 / 자세 61 → `벤치마크 일봉 n/264` | REGIME.COMPOSITE, 점수 `regime_index_vs_sma200_pct`(SH:score_inputs.rs:615) | `sma_local` 은 평균 ≤ 0 을 거부하지 않음(의도, :630–639) · **FEAT-SCORE-READINGS: 점수 읽음 `regime_index_vs_sma200_pct` 는 옮기지 않음 — 어느 점수표·기록 행도 읽지 않음(가중 사전 §4-0-2, 카드 `unrecognized` 로만 갔음), 리드 6e 10-15 뜰채** |
| d1_sma50_slope_pct_20 (`trend_sma50_slope_pct`) | SH:score_geometry.rs:sma50_slope:180 | SMA50 지금 vs 20 세션 전 | f64 인라인 평균 | 70 → `D1_HISTORY_SHORT` | 점수 행(SS:playbook/score.rs:282) | 따로 된 SMA · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| d1_trend_template (TREND_TEMPLATE_PASS/NEAR/FAIL, `criteria[7]`) | SD:screen/trend_template.rs:94 | 마지막 252 D1, MA50/150/200, MA200 vs 22 전, 52주 고저(마지막 포함) | 정수 교차곱 | 252 → None | 등급 엔진, setups C2/C4/C5 관문 | SS:accumulate/chart.rs:54(`chart_condition`·`cond_chart`) 같은 기준 |
| d1_trend_state (STOCK_TREND_*) | SD:screen/trend_state.rs:51 | 마지막 200 D1, 종가 vs MA50/MA200, MA50 vs MA200 | 정수 | 200 → None | §3-3 등급 | derive_acc 관문, setups `uptrend()`(setups.rs:782, f64) |
| setups 안 이동평균(C2 EMA10/21, C3 SMA50, uptrend/downtrend) | SD:screen/setups.rs:695–713, 782–795 | 판정 창(≤ 310), pyf f64 | 단순 합 | 규칙별 | SETUPS/SETUPS_M15 | 위 |
| d1_rect_ma_trend_50 | SD:structure/breakout.rs:753 | 판정 봉 포함 마지막 50 종가 | ExactMean 정확 비교 | 50 → None | 사각형 판정 | — |
| d1_bb_{lower,mid,upper}_20_2 (`bb_*_20_2`) | SD:indicators.rs:bollinger_bands:382 | 종가, 모집단 σ | f64 | 20 | 등록부만, SU chart.rs:1825, stock-py `bollinger` | 스크린 BB·TTM 스퀴즈(SD:screen/patterns/daily.rs:267·301, 인자 UNCONFIRMED) |

## 2. 변동성 (ATR·범위·σ)

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 발행·소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| d1_atr14 (`atr_14`) | SD:indicators.rs:wilder_atr:139, 발행 SH:derive.rs:2375–2386 | PB D1 레인(마지막 절단 뒤) 전체 이력: 첫 14 정확 정수 TR 의 SMA 씨앗 → Wilder RMA | f64 `AtrValue` → FS, `bar_input_digest` | 15 → 사실 없음(등록부 15) | FEATURE.atr_14, 존·레벨·CONFLUENCE·tiers, 스타터 `key_levels()` | pyf::wilder_atr(f64 TR, py_sum 씨앗) · setups `S::atr_n`(≤ 310 창, 단순 f64) · SH:derive_grade.rs:281 `scan_bar`(**25 봉 창만**) · SH:plan.rs:3931(80 봉 `d1_recent`) · SH:manage.rs:4955(→ 가격 HA) · SH:discovery.rs:2166(저장 레인, PB 없음) · SU scenario.rs:1267/1352, desk_pattern.rs:292, chart.rs:2365, news_late.rs:262 — **씨앗 창·가격 기준이 달라 값이 다름** |
| d1_atr14_prefix | SD:indicators.rs:wilder_atr_prefixes:190 | 같음 | 접두마다 비트 같음 | — | swings, zones, fvg, market_structure | pyf::wilder_atr_prefixes(pyf.rs:155) |
| d1_true_range | SD:indicators.rs:true_range:105 | H, L, 전 C(정확) | Fixed | 2 | ATR | regime `adx` f64 TR(regime.rs:761), pyf/setups f64 TR |
| {w1,d1,h1,m15}_atr14_zone (근거 `tf_atr`) | SD:structure/zones.rs:572, 659 | 그 TF 봉, `pivot_params(tf).atr_period` 14 | f64 | 15 | 띠 허용 `BandWidth::PER_TF`(level_engine.rs:346, raw Ceil, ≥ 3 틱, ≤ 1 × D1 ATR) | — |
| w1_atr14 (MA 허용) | SD:level_engine.rs:690 | 완료 W1 | f64 | 15 | W1 MA 근거 | — |
| m15_atr14 (장중 tf_atr) | SH:derive.rs:4057 | 레인 첫 봉부터 `through_ns` 까지 M15 | f64 | 15 → None | 장중 근거 | — |
| m5_atr14·m5_reclaim_strength_atr | SH:score_geometry.rs:139–153 | 마지막 15+ M5 | (종가 − 전 고가)/ATR f64 | 15 → `M5_HISTORY_SHORT` | 점수 행 | — · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| m3_atr14 | SD:intraday_momentum.rs:m3_atr:385 | M3 버킷(전·현 세션) | `AtrValue` | 15 → D1 대체(SH:discovery.rs:2167 `MOM_ATR_D1_FALLBACK`) | PB-MOM `stop_atr` | — |
| tier_atr14 → `<p>_s1_atr`·`<p>_r1_atr` | SD:structure/tiers.rs:157–183, SH:derive_tiers.rs:127–129 | tier 봉, 가장 가까운 안 깨진 존 아래·위 | f64 → HE 척도 3(`distance_value`:153) | 15 | STRUCTURE.TIERS | — |
| d1_pullback_depth_atr (`pullback_depth_atr`) | SH:score_geometry.rs:155 | 마지막 10 D1 최고 − 종가, ÷ ATR14 | f64 | 15 → `D1_HISTORY_SHORT` | 점수 행, SH:invalid.rs `pull_l2` | — · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| conf 가장자리 (`conf_generation` 올림) | SH:derive.rs:3063 | 0.25 × D1 ATR | raw Ceil | — | CONFLUENCE `conf_generation` | — |
| vp_m5_band_half | SH:derive.rs:2981 | 0.5 × 0.057 × D1 ATR | raw Ceil | — | M5 원천 VP 레벨 넓힘 | — |
| vp_bin | SD:structure/volume_profile.rs:for_window:151 | `ATR.to_price_delta(Up)`/20 → 틱 배수 | 정수 Ceil | — | 저장 프로파일 창 | — |
| idx_rv20/rv60 (`rv20_annual_pct`·`rv60_annual_pct`) | SD:regime.rs:realized_vol_f64:1011 | 지수 종가 **로그** 수익률, ddof 1, 단순 합, × √252 × 100 | f64 → FS | 61 → None | REGIME.COMPOSITE | SH:forecast_inputs.rs:141 `realized_vol_annual_pct`(**단순** 수익률, fsum, 21 종가) → vol_mult · SD:factor.rs:804 `annualized_std` · rust/stock-host/src/execution/market_feed.rs:925 |
| idx_rv20_pctile (`rv20_percentile`, 등록부 `market_rv20_pctile`) | SD:regime.rs:1174–1184 (`percentile_rank`:1063 중간 순위) | rv20 ≥ 252 표본, 분산 > 1e-9 | f64 → FS | ≈ 272 종가 | REGIME.COMPOSITE, `regime_volatility` | 등록부 min_obs 264(불일치 1) |
| idx_atr_pct·atr_percentile·vol_of_vol_z | SD:regime.rs:1163–1207 (`atr_pct_series`:1075) | ATR14/종가 × 100, rv20 20개의 z | f64 → FS | 29 / 252 | REGIME.COMPOSITE | — |
| idx_adx14 (`adx_14`) | SD:regime.rs:adx:742 | f64 TR/DM, `wilder_smooth` 합 씨앗 | f64 → FS | 2p+1 → None | REGIME.COMPOSITE, setups C1 `adx(…,14)`(setups.rs:2039) | — |
| idx_donchian60_pos (`donchian_60_pos`) | SD:regime.rs:681 | 마지막 60 H/L | f64 → FS | 60 | REGIME.COMPOSITE | setups A6/A7 Donchian 20/55(본문 UNCONFIRMED) |
| 국면 라벨 (`regime_volatility` calm/normal/elevated/panic) | SD:regime.rs:classify_vol:1103 | 분위 95/75/20, ATR 분위 80/30, vov 2, KOSPI 절대 12/22/35 | 코드 | — | REGIME.COMPOSITE, `regime_bucket` HIGH_VOL(SH:score_inputs.rs:530) | — |
| vol_mult | SH:regime_basis.rs:22(설명) | `clamp(목표/rv_단순, 1.0, 1.5)`, SPY 12.4·QQQ 16.2 | f64 | 21 봉 하한, 420 일 창 | 사이징(계산 줄 UNCONFIRMED: plan.rs) | — |

## 3. 거래량·활동

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 발행·소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| d1_avg_volume20 (`avg_volume_20`) | SD:indicators.rs:avg_volume:239, SH:derive.rs:2389–2433 | 마지막 20 D1 거래량, 20개 다 알려지면 정규 거래량 레인 아니면 일봉, PB 거래량 ÷ 계수 | 정확 합/20 f64 → FS, `volume_basis` | 20 → 없음, 평균 ≤ 0 → None | FEATURE.avg_volume_20 | pyf::avg_volume(py_sum) · SH:derive.rs:3437–3440 인라인(`/ len`, ≤ 0 거부 없음) · SD:swings.rs:382(≤ 20 부분, 피벗 제외) · 점수 50 세션 평균 |
| rvol_baseline_mean20 (`rvol_baseline_basis` = regular_session) | SH:regular_sessions.rs:rvol_baseline_on:465–526 | 60 안 가장 새 20 알려진 정규 세션 × `share_rebase` | f64/20 → FS(`BaselineTerms`, SH:derive.rs:885) | < 20 → `regular_basis_not_ready` | SESSION.ACTIVITY 분모 | — · **1-b: SH:regular_sessions.rs 몫(책·답·개장 기준 세대 선택·합계 규칙)은 `stock_features::regular_sessions` 로 옮김(시험 그대로), lake 읽기·캐시 파일은 host(`RegularSessionSource`·`absorb`/`sessions`), host 전환은 de B 뒤 따로 된 단위** |
| session_volume·session_turnover·`session_start_ns` | SD:intraday.rs:SessionAccumulator:184–345, SH:derive.rs:2150–2222 | S1(또는 M1) 테이프, 연속 매매만, D1 구간 안 | Qty 척도 0, Money → 시장 척도 **Floor**(`at_money_scale`:5113) | — (짝 규칙 → 0) | SESSION.ACTIVITY | 일봉(애프터 포함) · `kr_kernel_day`(동시호가 포함) |
| rvol_session_pace (`tick_rvol`) | SD:intraday.rs:rvol_pace:613 | 거래량/기준/max(0.05, 경과 비율) | Fixed 척도 4 **HE** 정확 | 기준 미완 → 없음 | SESSION.ACTIVITY, `rvol_band`(≥ 1.5/≥ 1.2/> 0, :739) | `tod_rvol`(다른 정의) |
| session_fraction | SD:intraday.rs:session_elapsed_fraction:573 | 달력 D1 구간 | ns 비 | 닫힌 날 → None | rvol_pace | — |
| turnover_floor (`turnover_floor`·`turnover_floor_basis`) | SH:derive.rs:889–903(`stock_strategy::x1_floor`) | KR 월 기준 코호트 / US 정규 비중 중앙값 × 1천만 USD | 돈 척도 **Ceil** | 미완 → 코드 | SESSION.ACTIVITY X-1 | KR 유니버스 하한(SH:liquidity_floor.rs) · **1-b: SH:regular_sessions.rs 몫(책·답·개장 기준 세대 선택·합계 규칙)은 `stock_features::regular_sessions` 로 옮김(시험 그대로), lake 읽기·캐시 파일은 host(`RegularSessionSource`·`absorb`/`sessions`), host 전환은 de B 뒤 따로 된 단위** |
| regular_day 합계·profile30m (`RegularDay`) | SD:intraday.rs:regular_session_totals:396, `PROFILE_STEP_NS` 30분 | 날별 M1, 누적 규칙 `regular_sessions.v2` | 30분 단계 누적 i64(14 단계) | — | RVOL 기준, ToD | `volume_basis::day_volumes`(동시호가 포함) · **1-b: SH:regular_sessions.rs 몫(책·답·개장 기준 세대 선택·합계 규칙)은 `stock_features::regular_sessions` 로 옮김(시험 그대로), lake 읽기·캐시 파일은 host(`RegularSessionSource`·`absorb`/`sessions`), host 전환은 de B 뒤 따로 된 단위** |
| profile_at | SD:intraday.rs:468 | 단계 안 선형 | i128 버림 나눗셈 | — | ToD 기준 | — |
| rvol_tod (`tod_rvol`, 점수 `rvol_tod`) | SD:intraday_levels.rs:rvol_time_of_day:68 | 누적/같은 경과 시점 과거 20 평균, 하한 5분 | Fixed 척도 4 HE | < 20 세션/< 5분 → INTRADAY_VOLUME_PARTIAL:* | SH:derive.rs:3385(SETUPS_M15), SH:runner.rs:8591(점수 행 f64) | 과거 경과 시점 재기준 `.round()` HA(SH:regular_sessions.rs:374·437) · **1-b: SH:regular_sessions.rs 몫(책·답·개장 기준 세대 선택·합계 규칙)은 `stock_features::regular_sessions` 로 옮김(시험 그대로), lake 읽기·캐시 파일은 host(`RegularSessionSource`·`absorb`/`sessions`), host 전환은 de B 뒤 따로 된 단위** · **FEAT-SCORE-READINGS ③-iii: 점수 읽음 `rvol_tod` 는 `stock_features::score_inputs::rvol_tod`(SESSION.ACTIVITY 사실 + host 책 답 `TodBaseline`(세션·컷오프·경과와 함께, 층이 자기 시점과 대조) — de 합의 10-15)** |
| m15_partial_day_volume (합성 세션 봉) | SH:derive.rs:3418–3443 | 개장부터 오늘 M15, 거래량 = round(tod_rvol × 평균20) | i64 **HA** | — | SETUPS_M15 판정 입력 | — |
| d1_hold_approach_rvol_5_20 (`hold_approach_rvol`) | SD:level_engine.rs:hold_inputs:1222 | avg_volume(5)/avg_volume(앞 20) | f64 → HE 척도 3(SH:derive.rs:4270) | 25 → 제외(`hold_excluded`) | CONFLUENCE | — |
| d1_breakout_vrat20 | SD:breakout.rs:444–467 | 판정 거래량/앞 20 평균 | 정확 비교 ≥ 2.0, f64 보고 | 21 | 돌파 판정 | ScanBar.rvol(SH:derive_grade.rs:293, pyf) |
| d1_scan_rvol20 (ScanBar.rvol) | SH:derive_grade.rs:scan_bar:276 | 마지막 거래량/앞 20 pyf avg_volume(25 봉 창) | f64 | 25 → None | §3-3 등급, 후보 유형 | — |
| d1_{pullback_volume_ratio, base_volume_dryup_ratio, capitulation_volume_multiple} | SH:score_inputs.rs:313–376 | 창 평균/앞 50 세션 평균 | f64 단순 | 50 → `D1_HISTORY_SHORT` | 점수 행 | — · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| d1_breakout_volume_multiple | SH:score_geometry.rs:383 | 돌파일 거래량/앞 50 평균 | f64 | 50 | 점수 행 | — · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| kr_kernel_day_volume (`KernelDay`) | SD:volume_basis.rs:kr_kernel_day:868, SH:derive.rs:kernel_volumes:1734 | 2026-09-14 부터 KR: 정규 M1 합(09:00–15:30 동시호가 포함) 아니면 일봉 − 애프터 | i64 | 모름 → `REGULAR_VOLUME_UNKNOWN` | setups·평균·돌파·존 레인 | `regular_session_totals`(동시호가 제외)와 다름 |
| d1_adv20_turnover (참여 ADV) | SH:forecast_inputs.rs:indicator_adv:502(`average_daily_turnover`) | 80 일 기준, 공식 값 채움 아니면 종가 × 거래량 | f64 | < 20 → None | §6 참여 | SH:derive_grade.rs:268 `traded_value` |
| m1_volume_climax (`volume_climax` 기록) | SD:confirm.rs(volume_climax), SD:structure/playbook_entry.rs:climax_at:337 | 세션 안 순위 | bool | — | PB-REV | — |

## 4. VWAP·밴드

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| m1_session_vwap·sigma·±1σ·±2σ (`VWAP@M1`·`VWAP±kσ@M1`) | SD:intraday_levels.rs:session_vwap:125 → SD:structure/intraday_bands.rs:166–188 | 가장 고운 레인 M1 > M5 > M15, 개장부터, 대표가 (H+L+C)/3, 거래량 가중 σ | f64 → Price HE(`price_of`:118) | 거래량 0 → `VWAP_NO_VOLUME` | CONFLUENCE 재접힘, 점수 `vwap_position_sigma`(SH:score_inputs.rs:442) | VWAP 넷(이 행과 아래 셋) |
| m1_vwap_prefix | SD:intraday_momentum.rs:vwap_prefixes:196 | 개장부터 M1, 대표가 | f64 | 거래량 0 접두 → None | PB-MOM 트리거, VWAP 선 = floor(vwap × (1 − 30 bp))(:443–448) | — |
| d1_anchored_vwap (대표가, 정확) | SD:level_engine.rs:anchored_vwap:770 | (H+L+C)/3, i128 HE | Price | 거래량 없음 → None | composition 호출자 **없음**(UNCONFIRMED) | — |
| avwap_{swing_low_d1, swing_high_d1, swing_low_w1, swing_high_w1, gap_day, breakout_day, disclosure} (`avwap:<label>`, `avwap_anchors`·`avwap_missing`) | SD:structure/intraday_bands.rs:VwapSums:323, vwap_anchors:414, SH:derive.rs:vwap_anchors_of:2787, anchored_vwap_evidence:3919 | (H+L)/2 × 거래량(**중간값**, 대표가 아님), 저장 세션 합(절단) 아니면 D1 봉 | 정확 i128 → Price **HE** | lake 없음 → `AVWAP_NO_LAKE` | CONFLUENCE | SD:screen/patterns/daily.rs:anchored_vwap_from:744(f64, 엔진) |
| 개장 범위 OR{5,15,30}{H,L} | SD:intraday_levels.rs:opening_range:178 → intraday_bands.rs:215–243 | `[개장, 개장+w)` 에 시작한 봉, 완성만 | Price | 형성 중 → `OR_FORMING` | CONFLUENCE | SD:intraday_momentum.rs:245(ORH 5분) · SD:structure/setup_entry.rs:t1_fire:238(ORH 5분, 정확) |
| us_premarket_{high,low} (`pm_high`·`pm_low`) | SH:derive.rs:4025–4042 | `[개장 − 5.5 h, 개장)` M1/M5 | Price | 없음 → `PREMARKET_NO_PRINTS` | CONFLUENCE | — |

## 5. 구조 (스윙·피벗·레벨·존·CONFLUENCE·VP·돌파·셋업)

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 발행·소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| {m3,m15,h1,d1,w1}_swing_{high,low} (확정) | SD:structure/swings.rs:detect_confirmed_swings:258, `pivot_params`:136(하한 0.3/0.6/1.5/4/6 %, k = 2, 다리 3, W1 다리 2) | H/L/C, 문턱 max(하한, 2 × ATR/종가) | Price | 2, ATR 미완 → 하한만 | zones, tiers, level_engine, intraday_momentum, score_inputs, SH:invalid.rs:196 | SD:screen/pyf.rs:detect_swings:297(f64, 기본 인자) · `fractal_pivots`(market_structure.rs:371, SH:manage.rs:4885·4960·5083 사용) |
| 피벗 vol_strength | SD:swings.rs:382 | 피벗 거래량/앞 ≤ 20 평균 | f64 | — | stock-py | — |
| {tf}_zones (lo/hi/touches/state/strength) | SD:structure/zones.rs:build_zones:545 | 피벗, 폭 = 꼬리를 [0.25, 0.5] × ATR 로 자름(최소 Ceil/최대 Floor 틱), 합침 0.25 ATR | Price, u32 | 빈 → 없음 | `tf_zone_evidence` → CONFLUENCE, setups 존 짝, tiers s1/r1 | — |
| key levels `prior_high`·`prior_low`·`prior_close` | SD:key_levels.rs:prior_levels:102 | **봉 n − 2** | Price | < 2 | KeyLevels → ZONES, `vi_static_up` = prior_close × 1.10(level_map.rs:1199) | level_engine `prior_day_*` = **봉 n − 1** |
| `weekly_support`·`weekly_resistance` | SD:key_levels.rs:weekly_swing_levels:166 | W1 지그재그 기본 인자, ≥ 20 W1 ∧ ≥ 60 D1 | Price | → None | KeyLevels | — |
| `trendline_support`·`trendline_resistance` | SD:structure/trendline.rs:compute_trendlines:382(돌아보기 120, 허용 0.25 ATR, ≥ 3 터치, Nearest) | D1 | Price(`value_stat` 보존) | 20 | KeyLevels | — |
| `support`·`resistance`(탐지기 합침) | SD:key_levels.rs:425–437 | min base_low / max breakout_level | Price | — | KeyLevels | SH:derive.rs:merge:5060(같은 규칙) |
| d1_support_zone (`zone_anchor`·`zone_lo`·`zone_hi`·`zone_role`) | SD:level_map.rs:nearest_support_zone:1271 via SH:derive.rs:zones:3001 | D1 + 주의 KeyLevels, 앵커 = D1 종가 또는 **H1 종가**(SH:derive.rs:3129) | Price, 바깥쪽 여유 | ATR 필요, 존 없음 → `zone_anchor` 만 | STRUCTURE.ZONES | `resolve_base_low`(key_levels.rs:519) |
| CONFLUENCE 띠 (`conf_anchor`, `sup<k>`/`res<k>`/`in`_{`lo`,`hi`,`strength`,`evidence_n`,`state`,`tfs`,`kinds`,`id`,`intraday_only`,`hold`}, k = 1..5) | SD:level_engine.rs:build_bands:464 + SH:derive.rs:confluence:3025, confluence_datum:4164, band_keys:4327 | 근거 W1/D1 존·기간·MA·VP(60 세션)·AVWAP, 재접힘 때 + H1/M15 존·장중 항목 | 강도 = 가중 합 f64 → **HE 척도 3**, `hold` HE 척도 3 | ATR·틱 필요 | STRUCTURE.CONFLUENCE, SH:discovery.rs(`level_input_of`:1164, HE 척도 3), 점수 `zone_*`·`next_resistance_r` | — |
| CONFLUENCE 메타 (`conf_width`·`conf_rule`·`conf_sources`·`conf_as_of_ns`·`conf_generation`·`conf_history`·`conf_degraded`·`intra_resolution`·`intra_sources`·`intra_missing`) | SH:derive.rs:3063–3107, 3652–3676, 4422 | — | 코드/척도 0 | — | CONFLUENCE | — |
| 기간 레벨 (`prior_day_{high,low,close}`, `prior_{week,month}_{high,low,close}`, `gap_{up,down}_<date>_{lower,upper}`, `high_52w`, `high_all_time`) | SD:level_engine.rs:period_evidence:819 | D1, 봉의 ISO 주·달, 갭 = 저가 > 전 고가, `[i+1..]` 로 안 메워짐, 52주 = 마지막 252 **포함** | Price | high_52w 252 | CONFLUENCE | 갭: vwap_anchors(시가 > 전 고가, `[i..]` 메움)·fvg 3 봉, 52주: §불일치 3 |
| VP 창 (`vp_evidence`·`vp_evidence_cause`·`vp_bar_source`·`vp_sessions`·`vp_window_sessions`·`vp_off_basis`·`vp_m5`·`vp_basis`) + POC/VAH/VAL/HVN/LVN `:60s` | SH:derive.rs:session_profiles:2888, fold:3849, SD:volume_profile.rs:profile_levels:715(VA 70 %, 평활 2, HVN ≥ 20 %, LVN ≤ 50 %) | 마지막 60 D1 의 저장 `volume_profiles.v1` 세션, 레인 위 ± 1 칸 확인 | 정수, strength_ppm floor | 없음 → NOT_READY + 원인 | CONFLUENCE | — |
| 형성 중 프로파일 (`POC/VAH/VAL:dev@<src>`) | SD:intraday_bands.rs:195–213(`session_profile`:603, 틱 격자) | 오늘 봉 | Price | 거래량 없음 → `DEV_PROFILE_NO_VOLUME` | CONFLUENCE | — |
| m15_structure_break (`BOS_UP@M15` …) | SD:intraday_bands.rs:structure_breaks:284(`build_market_structure`, M15 피벗) | 레인 시작부터 M15 | Price | 없음 → `M15_NO_LIVE_BREAK` | CONFLUENCE | tiers `last_break` |
| 시장 구조 (BOS/CHoCH, 주문 블록, EQH/EQL, 스윕, 추세선 이탈) | SD:structure/market_structure.rs:676, fvg.rs:230·336 | — | Price/f64 | — | 관측 전용, tiers, intraday_bands | — |
| 추세 구조 (`trend_d1`·`trend_w1`: HH_HL/HH_LL/LH_HL/LH_LL 또는 `피벗 부족`) | SD:level_engine.rs:swing_structure:1106, SH:derive.rs:700 | 마지막 두 확정 H/L | 코드 | 2+2 피벗 | CONFLUENCE, 점수 `trend_d1_hh_hl`·`trend_w1_hh_hl`(SH:score_geometry.rs:198) | 같은 피벗 위 tiers 상태(UP/DOWN/RANGE) · **FEAT-SCORE-READINGS ②: 이 사실의 점수 읽음(국면 구간·폭·추세 hh/hl·tiers 순위·E 주변 띠와 NO_BAND_* 상태)은 `stock_features::score_inputs` 로 옮김(정의 그대로, 사실은 FactSnapshot), host 전환은 따로 된 단위** |
| d1_trend_quality (`trend_quality`) | SD:level_engine.rs:trend_quality:1155, SH:derive.rs:3114–3121 | mean(D1 점수, W1 점수, 상승 MA 기울기 비중) | f64 × 1000 **HE** 척도 3 | 하나도 없음 → 없음 | CONFLUENCE, 보유 압력 | — |
| hold 항 (`hold_momentum_atr`·`hold_pressure_down`·`hold_pressure_up`·`hold_rule`·`hold_excluded`) | SD:level_engine.rs:1215–1287 | 5 봉 움직임/D1 ATR, 압력 [0,1] 자름 | HE 척도 3 | 6/25 봉 → 제외 | CONFLUENCE, 점수 `zone_hold_at_e` | — |
| tiers (`<p>_structure`·`<p>_pivot_run`·`<p>_slope_ppm`·`<p>_s1_atr`·`<p>_r1_atr`·`<p>_last_break` w1/d1/h1/m15, `tiers_alignment`·`tiers_basis`·`tiers_rule`) | SD:structure/tiers.rs:tier:103, alignment:241, SH:derive_tiers.rs:tiers_keys:90 | TF 마다 레인, H1/M15 는 D1 레인 시작부터 `through_ns` 까지 | 기울기 HA ppm, 거리 HE 척도 3 | 피벗 모자람 → 코드 | STRUCTURE.TIERS, 점수 `tiers_alignment_rank`(SH:score_geometry.rs:210) | — · **FEAT-SCORE-READINGS ②: 이 사실의 점수 읽음(국면 구간·폭·추세 hh/hl·tiers 순위·E 주변 띠와 NO_BAND_* 상태)은 `stock_features::score_inputs` 로 옮김(정의 그대로, 사실은 FactSnapshot), host 전환은 따로 된 단위** |
| d1_breakout (`breakout_level`·`base_low`·`detected_at_ns`·`breakout_detector`·`breakout_detected`) | SD:breakout.rs:momentum_52w_facts:414(52주 고가 = `[n−252, n−1)` 최고 H, 베이스 30 종가 cv < 6 % 정확, vrat ≥ 2, 종가 ≥ 0.99 H, 종가 > 시가) · rectangle_facts:737(80 봉 베이스, ExactMean 레일, 상단 Nearest/하단 Down, MA50, 확인 50 bp) · SH:derive.rs:live_detection:5021(`QUEUE_TTL_TRADING_DAYS`) | PB VB 레인 | Price | `BREAKOUT_WARMUP` = min(60, 252) | STRUCTURE.BREAKOUT, key levels, AVWAP `breakout_day`, SH:derive.rs:lane_breakout:4827(표면) | `breakout_is_stale`(10 %, :1001) |
| 셋업 (`setups_judged`·`setups_as_of`·`setups_unjudged`·`<id>__{entry,invalidation,detected_at_ns,fired,bucket_ready,proximity_ok}`·`watch__<id>__{entry,d_atr}`) | SD:screen/setups.rs:scan:1266(`SETUP_TIMINGS` 33 짝:207), judge:1382, SH:derive.rs:setups_datum:4850 | 커널 레인(정규 거래량, PB), 절단 뒤 마지막 min(N, 310), ATR `S::atr` | E/X f64 → FS, H = X − 0.5 ATR | `JUDGE_MIN_BARS` 60 = `SETUPS_WARMUP` → `BARS_SHORT_FOR_SETUP:n/60` 등 | STRUCTURE.SETUPS, 발견, 러너 SETUP_WATCH | — |
| 셋업 M15 (같은 키 + `tod_rvol`, `volume_basis` = `TOD_RVOL`) | SH:derive.rs:intraday_judgment:3324 | 일봉 창 + 오늘 M15 합성 봉 | 위와 같음 | `D1_UNJUDGED`·`D1_WINDOW_STALE`·`EX_DATE_TODAY`·`M15_NOT_FROM_OPEN`·`M15_PRICE_SCALE`·`INTRADAY_VOLUME_PARTIAL:*` | STRUCTURE.SETUPS_M15 | — |
| 진입·확인 판정 (T1–T6 arm/fire, `x_broken`, `hold_pressure`, reclaim, higher_low, failed_breakout, retest_hold, `close_location_ppm`, `chase_exceeded`) | SD:structure/setup_entry.rs:170–420, SD:structure/playbook_entry.rs:137·286·342, SD:confirm.rs, SD:structure/breakout_geometry.rs:65–157 | 후보 선 + 트리거/확인 레인 | 정확 정수, ppm Floor(:350) | Unknown → MISSING | 러너 가드(SH:scan.rs, SH:discovery.rs) | close location: SH:score_geometry.rs:128(`breakout_close_location`, f64) |
| PB-MOM 트리거·무효 | SD:intraday_momentum.rs:first_trigger_with:229, invalidation_with:410 | 개장부터 M1, M3 스윙 | Price, VWAP 선 Floor | `MOM_NO_BARS`·`MOM_M1_NOT_FROM_OPEN`·`MOM_VWAP_DEGRADED` | SH:discovery.rs:2110–2190 | — |
| A3 베이스 (`base_contractions`·`base_last_contraction_pct`·`base_volume_dryup_ratio`) | SD:screen/patterns/bases_v2.rs(VCP 2–6, 깊이 ≤ 10 %, 컵 35 봉 12–33 %, 평평 ≥ 25 봉 ≤ 15 %, 마름 ≤ 0.85, 앞 상승 1.30) | 판정 봉 전 D1, pyf 스윙 | f64 | → NO_BASE | setups A3, 점수 행(SH:score_geometry.rs:101, SH:score_inputs.rs:336) | 옛 bases.rs(VCP/컵/둥근 바닥, 일치) · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| 일봉 패턴 엔진 (차트 패턴 17, 52주 모멘텀, BB/TTM 스퀴즈, 과매도, 갭 하락 되찾기, 자금 급증 ≥ 100억, 마름, MPL 단계, 와이코프 스프링, 반전 캔들, Connors RSI, CRR, AVWAP) | SD:screen/engines.rs:run_engines:159 + patterns/{bases,daily,flags,lines,reversals}.rs | D1 pyf f64 | 태그, f64 레벨 | 탐지기별(본문 UNCONFIRMED) | §3-3 등급(SH:derive_grade.rs:118), 스크리너 | — |
| 맥락 태그 (위 매물 120일 칸 0.5 ATR, 상한가 거리, 종가 강도) | SD:screen/context.rs:54·216·265 | D1 f64 | 구간 | 60 | 등급·스크리너·점수 | — |
| 레벨 합류·후보 유형 | SD:screen/confluence.rs:31(0.5 ATR, 최소 2), 102(2 ATR 폭), `round2`:121 | ScanBar | f64 | — | 등급 | — |
| 점수 기하 (`high52w_nearness`·`pullback_holds_breakout_low`·`next_resistance_r`·`entry_pivot_distance_pct`·`zone_evidence_count`·`zone_timeframe_count`·`zone_hold_at_e`·`breakout_close_location`) | SH:score_geometry.rs:128, 261–422 | D1(52주 = `[n−1−252, n−1)`), CONFLUENCE 띠, 호가 | f64 | 253 → `D1_HISTORY_SHORT`, `NO_BAND_AT_E` f = 0, `NO_BAND_ABOVE` f = 1 | 점수 행(SS:playbook/score.rs:244–321) | — · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |

## 6. 모멘텀·오실레이터·수익률

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| d1_rsi14 (`rsi_14`) | SD:indicators.rs:wilder_rsi:265 | 종가 Wilder, avg_loss ≤ 0 → 100 / 평탄 **50** | f64 | 15 | 등록부만(러너 사실 없음), stock-py `rsi` | SH:forecast_inputs.rs:indicator_rsi:465(**80 달력일 기준**, 오늘 제외, 품질·PIT·척도 거름, 6일 넘으면 stale) → 예보 모멘텀·overheat_mult · SD:pyf.rs:wilder_rsi:202(py_sum) · SD:setups.rs:S::rsi:736(**손실 0 이면 평탄이어도 100**) · SD:indicators.rs:wilder_rsi_series:310(SU oscillators.rs:71) · SD:patterns/daily.rs RSI 14/2/5, connors_rsi:603 |
| macd_12_26_9 | SU:analysis/chart/oscillators.rs:101–110 | ema_series + ema_series_values | f64 | — | 차트만 | — |
| idx_ret63_pct·ret20·dd60 (`ret_63d_pct`·`ret_20d_pct`·`dd_from_high_60d_pct`), `trend_vote`·`regime_trend`·`regime_posture`·`regime_short`·`regime_composite` | SD:regime.rs:compute_trend_state:809, compute_market_posture:885, compute_composite_regime:1230 | 지수 D1 | f64 → FS | 264/61 → `벤치마크 일봉 n/264` | REGIME.COMPOSITE, `regime_bucket`, 예보 국면(`effective_manage_regime`:957) | 예보 창 420 일, 하한 21(SH:forecast_inputs.rs:239) |
| d1_rs_rating (1–99, RS_LEADER/LAGGARD) | SD:screen/rs_rating.rs:weighted_return:45(2·Q1+Q2+Q3+Q4, 63/126/189/252), rs_ratings:100(분위 HE, 자름) | 유동성 상위 500 | u32 | 252/20 종목 | §3-3 등급(SH:derive_grade.rs:120) | — |
| d1_residual_mom·down_residual_mom·dynamic_mom·시장 베타 | SD:factor.rs:1060·1179·1261·1328·1392(252/21/126, 변동성 목표 12 %, Neumaier `py_sum`, `percentile_rank` HE:833) | 기준 지수에 날짜 맞춘 종가 | f64, 등급 u32 | 401 세션, 20 종목 | §3-3 등급 | — |
| d1_rs_3m_vs_market_pp (`rs_3m_vs_market_pp`) | SH:score_geometry.rs:rs_vs_market:464, rs_window:440(63 세션, 끝 여유 3) | 수정 연속 D1 vs 보드 지수 | f64 %p | 64 → `D1_HISTORY_SHORT` | 점수 행 | 섹터판 아래 · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** · **FEAT-SCORE-READINGS ③-iv: 연결(`score_inputs::rs_readings`)도 층으로 — 원천 = Sources `set_rs`(조정 연속 D1·지수 id 와 D1 또는 원인·섹터 동료(창과 함께, 층이 자기 창과 대조)), de 합의 10-15** |
| d1_rs_3m_vs_sector_pp (`rs_3m_vs_sector_pp`) | SH:score_geometry.rs:rs_vs_sector:488(시총 가중 동료 ≥ 3) 또는 SH:derive_sector.rs(지수, 줄 UNCONFIRMED) | — | f64 | `SECTOR_TOO_SMALL` 등 | 점수 행 | 표지 `sector_rows_basis_index` · **FEAT-SCORE-READINGS ①: 커널(`score_geometry::rs_vs_sector`)만 층으로 옮김, 지수판·동료 행은 ③(host 가 동료 행·지수 레인을 넘김 — 리드 6e 10-15)** · **FEAT-SCORE-READINGS ③-iv: 연결(`score_inputs::rs_readings`)도 층으로 — 원천 = Sources `set_rs`(조정 연속 D1·지수 id 와 D1 또는 원인·섹터 동료(창과 함께, 층이 자기 창과 대조)), de 합의 10-15** · **FEAT-SCORE-READINGS ③-v: 지수판(SH:derive_sector.rs·SH:sector_index.rs 기록 행·오늘 변화, 러너 접착 `sector_pick`·`last_return_pct`·`sector_stamps`·`today_phase`)은 `stock_features::sector_context`, 창·stale 규칙은 `stock_features::regime_window`(host forecast_inputs·regime_basis 는 전환 때 이것을 씀), 원천 = Sources `set_sector_indexes`·`set_sector_pick`·`set_calendar`(de 합의 10-15)** |
| d1_return20·sector_leader_rank | SH:score_inputs.rs:sector_return:475, sector_leader_rank:485 | 20 세션 수익률 | f64 순위 | 21 | 점수 행 | — · **FEAT-SCORE-READINGS ①: `stock_features::score_inputs`·`score_geometry` 로 옮김(규칙·정의·시험 그대로), host 전환은 따로 된 단위** |
| intraday_change_pct·intraday_rank | SH:score_inputs.rs:381–431 | 순위 `prdy_ctrt` 아니면 M1 종가/전 D1 종가 | f64 | `NO_SESSION_M1`·`RANK_*` | 점수 행 | — · **FEAT-SCORE-READINGS ③-i: 점수 읽음 커널은 `stock_features::score_inputs` 로 옮김(정의·시험 그대로), 원천 = Sources `set_ranks`·`set_book_flow`·`set_quote_ask`·`set_sector_members`(de 합의 10-15), 지수판·host 채움은 뒤** |

## 7. 상대강도·국면·섹터·시장 폭·팩터

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| 시장 폭 내부 (`member_count`·`advances`·`declines`·`unchanged`·`advance_decline_ratio`·`net_advance_pct`·`net_advance_pct_ma`·`smoothing_sessions(_used)`·`above_ma{20,50,200}_pct`/`_counted`·`high_low_window`·`new_high_count`·`new_low_count`·`new_high_low_counted`·`new_high_pct`·`new_low_pct`·`net_new_high_pct`·`nh_nl_ratio`·`symbols_seen`·`absent_at_session`·`ad_missing_prior`·`ad_corporate_action_suspect`·`corporate_action_suspect`, 코드 `breadth_session`·`breadth_coverage`·`breadth_guard`·`breadth_blank_reasons`·`breadth_refused`·`breadth_cause`) | SD:breadth.rs:BreadthInternalsAccumulator:647, to_flat_dict:521, SH:derive_regime.rs:breadth_payload:824(인자 20/50/200, 252, 10, 최소 20, 범위 0.9, KR `kr_limit_jump`, US \|ln r\| ≥ 0.4) | 기준 세션 축 위 유니버스 D1, 신고가 = 고가 > **앞** 252 세션 최고 | `round_py` 3/4 자리(breadth.rs:1243) → FS, 개수 척도 0 | < 20 종목 → MISSING + `breadth_cause` | BREADTH.INTERNALS, 점수 `breadth_above_sma50_pct`(SH:score_inputs.rs:632) | SD:market_breadth.rs(한 세션 A/D + HHI, 표면) · SD:kr_derive/highs_lows.rs(364 달력일) · **FEAT-SCORE-READINGS ②: 이 사실의 점수 읽음(국면 구간·폭·추세 hh/hl·tiers 순위·E 주변 띠와 NO_BAND_* 상태)은 `stock_features::score_inputs` 로 옮김(정의 그대로, 사실은 FactSnapshot), host 전환은 따로 된 단위** |
| 국면 구간 (UPTREND/RANGE/DOWNTREND/HIGH_VOL) | SH:score_inputs.rs:regime_bucket:530 | REGIME.COMPOSITE 코드 | 코드 | `REGIME_*` | 점수표 선택 | — · **FEAT-SCORE-READINGS ②: 이 사실의 점수 읽음(국면 구간·폭·추세 hh/hl·tiers 순위·E 주변 띠와 NO_BAND_* 상태)은 `stock_features::score_inputs` 로 옮김(정의 그대로, 사실은 FactSnapshot), host 전환은 따로 된 단위** |
| 섹터 RS (SectorReading 순위, LEADING/LAGGING) | SD:sector_rs.rs:compute_sector_rs_map:251(최소 3 종목·3 섹터, 분위 0.33 HE:345), SH:derive_grade.rs(21 세션) | 시총 가중 21 세션 수익 − 시장 | f64, 순위 | NoMap | §3-3 등급, SH:forecast_inputs.rs:sector_strength:527 | `normalize_rank_strength`(sector_rs.rs:417) 공유 |
| 섹터 열기 (`sector_return_today_pct`·`sector_hot_count`·`sector_rs_strength`) | SH:score_inputs.rs:sector_heat_readings:663(상한 근접 25 %), 지수판 SH:sector_index.rs·SH:derive_sector.rs | 종목 등락/시총 | f64 | < 3 | 점수 행 | `sector_rs_strength` 종목 vs 지수(표지) · **FEAT-SCORE-READINGS ③-i: 점수 읽음 커널은 `stock_features::score_inputs` 로 옮김(정의·시험 그대로), 원천 = Sources `set_ranks`·`set_book_flow`·`set_quote_ask`·`set_sector_members`(de 합의 10-15), 지수판·host 채움은 뒤** · **FEAT-SCORE-READINGS ③-v: 지수판(SH:derive_sector.rs·SH:sector_index.rs 기록 행·오늘 변화, 러너 접착 `sector_pick`·`last_return_pct`·`sector_stamps`·`today_phase`)은 `stock_features::sector_context`, 창·stale 규칙은 `stock_features::regime_window`(host forecast_inputs·regime_basis 는 전환 때 이것을 씀), 원천 = Sources `set_sector_indexes`·`set_sector_pick`·`set_calendar`(de 합의 10-15)** |
| 섹터 지수 기록 행 (`sector_index_intraday_pct`·`_vs_market_pp`·`_age_s`·`_advance_pct`·`_limit_up`) | SH:sector_index.rs(줄 UNCONFIRMED) | `sector_index_snap` 알 수 있는 시각 | f64 | `SECTOR_INDEX_*` | 점수 기록 행 | — |
| 섹터 맥락 표지 (`sector_trend_<state>`·`sector_index_vs_sma200_pct` ppm·`sector_vs_market_pp` ppm·`sector_index_<id>`) | SH:derive_sector.rs(설명, 줄 UNCONFIRMED) | 지수 레인(커밋 후 15분, 오늘 전 세션) | ppm | `SECTOR_BASIS_*` | 결정 링크 표지 | SMA200 한 곳 더 |
| 공포·탐욕 구성, KOSPI 52주 신고·신저 | SD:kr_derive/fear_greed.rs, SD:kr_derive/highs_lows.rs | lake MKT:KR 특징(125/250/50 창, 중간 순위 분위) | f64 | 120/225 | lake 파생 작업(소비 UNCONFIRMED) | 분위 식 ≈ regime `percentile_rank` |
| HHI·시장 폭 건강 | SD:market_breadth.rs:204·261 | 한 세션 | f64 | 최소 종목 | 표면(composition 밖) | — |
| 창 수익률·그룹 수익률·위치 | SD:relative_strength.rs:63·114·158 | 세션 축 끝 | f64 | `WindowMiss` | 아틀라스(표면) | — |

## 8. 수급 (투자자·프로그램·공매도·신용·체결·호가)

| 이름 (키) | 위치 | 입력 | 출력·반올림 | warmup → 모자람 | 소비 | 중복(차이) |
|---|---|---|---|---|---|---|
| `foreign_net_value`·`institution_net_value`·`retail_net_value`·`foreign_net_ratio`·`institution_net_ratio` | SH:kr_flow.rs:investor_rows:464 | `investor_flows`(Live 읽기, 마지막 3 중 가장 새로 덮인 세션), 비율은 D1 봉 거래대금 대비 | f64 | `FLOW_NO_TRADE`·`FLOW_NOT_INGESTED` | 점수 기록 행(가중 0) | — · **FEAT-SCORE-READINGS ③-ii: `stock_features::kr_flow` 로 옮김(행·창·원인·시험 그대로), 원천 = Sources `set_kr_flows`(창의 가장 새 덮인 세션·칸, 특징 행 답, 신용 잔고 수신점 — de 합의 10-15), host 채움은 뒤** |
| `program_net_value`·`program_net_ratio` | SH:kr_flow.rs:560 | `kr_pgm_stk` 특징 | f64 | 없음 → 원인 | 기록 행 | — · **FEAT-SCORE-READINGS ③-ii: `stock_features::kr_flow` 로 옮김(행·창·원인·시험 그대로), 원천 = Sources `set_kr_flows`(창의 가장 새 덮인 세션·칸, 특징 행 답, 신용 잔고 수신점 — de 합의 10-15), host 채움은 뒤** |
| `short_volume_ratio` | SH:kr_flow.rs:589 | `kr_ssts` | f64 | — | 기록 행 | — · **FEAT-SCORE-READINGS ③-ii: `stock_features::kr_flow` 로 옮김(행·창·원인·시험 그대로), 원천 = Sources `set_kr_flows`(창의 가장 새 덮인 세션·칸, 특징 행 답, 신용 잔고 수신점 — de 합의 10-15), host 채움은 뒤** |
| `margin_balance_change_pct` | SH:kr_flow.rs:margin_reading:337 | 신용 잔고, available ≤ at 인 최고 revision, 가장 새 거래일 2 | f64 % | `MARGIN_STALE` | 기록 행 | — · **FEAT-SCORE-READINGS ③-ii: `stock_features::kr_flow` 로 옮김(행·창·원인·시험 그대로), 원천 = Sources `set_kr_flows`(창의 가장 새 덮인 세션·칸, 특징 행 답, 신용 잔고 수신점 — de 합의 10-15), host 채움은 뒤** |
| 시장 수급 z (`foreign_net_z20`·`inst_net_z20`·`foreign_cum5_krw`·`foreign_cum20_krw`, FlowState) | SD:regime.rs:compute_kr_flow_state:1305(z ddof 1, 20) | 시장 순매수 | f64 | 20 | **composition 소비 없음**(예보는 수급 축 없음) | — |
| 수급·공매도 태그 (FOREIGN_INST_STREAK ≥ 3, ACCELERATING, SHORT_COVER −30 %, SHORT_SURGE +30 %, SHORT_SURGE_PROXY ≥ 0.15) | SD:screen/inputs.rs:326·352·396–439·542 | 호출자가 PIT 로 고른 행 | TagVerdict | stale 6/12 일 | 스크리너 | — |
| 체결 흐름 (`flow_cttr_last` 척도 2, `flow_cttr_m1_mean` HE 척도 2, `flow_buy_vol_m1`, `flow_sell_vol_m1`, `flow_buy_ratio_session` HE 척도 6, `flow_side_from_delta`, `flow_age_ms`) | SH:quotes.rs:session_flow:382, SH:score_inputs.rs:book_flow_readings:200 | `trade_flow` 행, pit ≤ at, 초마다 최고 revision, 마지막 완료 분 | Fixed | `FLOW_*` | 점수 기록 행 | — · **FEAT-SCORE-READINGS ③-i: 점수 읽음 커널은 `stock_features::score_inputs` 로 옮김(정의·시험 그대로), 원천 = Sources `set_ranks`·`set_book_flow`·`set_quote_ask`·`set_sector_members`(de 합의 10-15), 지수판·host 채움은 뒤** |
| 호가 깊이 (`book_imbalance5`/`10` HE 척도 6, `book_spread_ticks` Floor 나눗셈, `book_age_ms`, `bid_sum5/10`·`ask_sum5/10`) | SH:quotes.rs:book_depth:601 | 호가 행, as_of = 수신(REST) 또는 사건 시각(ws) | Fixed | `BOOK_*` | 점수 기록 행, `pivot_sell_depth`(SH:score_inputs.rs:275, E + 0.5 ATR) | SD:order_book.rs:compute_obi:124/obi_from_depth:133(f64, 5 단, 문턱 0.3) · **FEAT-SCORE-READINGS ③-i: 점수 읽음 커널은 `stock_features::score_inputs` 로 옮김(정의·시험 그대로), 원천 = Sources `set_ranks`·`set_book_flow`·`set_quote_ask`·`set_sector_members`(de 합의 10-15), 지수판·host 채움은 뒤** |

## 9. 세션·달력 분류

| 이름 (키) | 위치 | 규칙 | 소비 |
|---|---|---|---|
| d1/w1 세션 구간 | SD:resample.rs:session_interval:985 | D1 = 정규 개장 → 완료(조기 폐장 포함), W1 = ISO 월–일 개장일 | 전부 |
| 세션 상태·정책 | SD:resample.rs:policy_admits:1205, SD:intraday.rs:282 | RegularOnly = 연속 매매 | 누적기, 레인 |
| 분 세션 (PRE/REGULAR/AFTER) | SD:volume_basis.rs:minute_session:593, extended_session_of:611 | KR NXT 08:00/09:00/20:00, US 04:00/09:30/20:00 | 거래량 부분 |
| 세션 경과 ns·비율 | SD:intraday.rs:499·573 | 세션 안 시간 | rvol_pace, C12 |
| M15 경계 | SH:derive.rs:latest_boundary:5095 | 세션 시작 + k × 15분, 완료 셈 | SESSION.ACTIVITY 재측정 |
| 정규 개장·세션 길이 상수 | SH:derive.rs:regular_open_ns:3966(하드코딩 KR 09:00/US 09:30), `REGULAR_SESSION_NS`:667(23,400 s) | 조기 폐장 무시(문서화) | 장중 입력, 공시 앵커 |
| CALENDAR.TRADING_DAYS (`session_date`·`previous_session_date`·`next_session_date`·`trading_day`·`calendar_revision`) | SH:derive_acc.rs:axis_datum:1181 | 부팅 달력 | 패키지 |
| ACCUMULATION.TRANCHE_DUE (`next_tranche_due`·`tranche_index`·`plan_state`·`tranche_week`) | SH:derive_acc.rs:954 | 주간 일정 | ACC 패키지 |
| 가격 기준 (`next_rebase`·`forward_factor`·구간·`after_last_cut`·`factors_known_at`) | SH:derive_basis.rs:series:428, forward_factor:594 | now 에 알 수 있는 원장 | 모든 일봉 사실 |
| KR 가격 제한·급변 가드 | SD:price_limit.rs:kr_within_limit:135, SD:breadth.rs:91·119·141 | 날짜별 ±15 %/±30 % + 여유 | 시장 폭, setups 구간 |
| 사건·거시 창, VI 상태 | SD:event_windows.rs, SD:macro_window.rs:124, SH:vi.rs | 포함 창, VI 30 s 나이, 60 s 재개 | 러너 관문 |
| 예보 국면 stale | SH:forecast_inputs.rs:stale:310 | 개장일 1 넘게 빠짐, 아니면 > 11 달력일 | 국면 읽기 |

## 10. 그 밖의 파생 봉 사실

`bar_input_digest`·`bar_input_version`(SH:derive.rs:3837) · `volume_basis` 코드(SH:derive.rs:3821–3835) · KeyLevels `vi_static_up`(SD:level_map.rs:1199) · HIDDEN_GEM.GRADE `cond_chart`(SH:derive_acc.rs:chart_of:765 → SS:accumulate/chart.rs:54) · §3-3 ScanBar `prior_high`/`prior_low`/`prior_close` = 봉 n − 1(SH:derive_grade.rs:283–293, 세 번째 'prior' 정의) · `traded_value`(SH:derive_grade.rs:268) · 연장 테이프 `ext_low`·`ext_low_ns`·마지막 종가·거래량(SH:extended_tape.rs) · `catalyst_today`·`no_news_window`(SH:score_geometry.rs:247·362, SH:disclosure.rs) · `intraday_rank`(SH:ranks.rs:278 + SH:score_inputs.rs:90).

## A. 지식 시각 거름 (하나의 이중 시간축 as-of 보기로 바뀜)

| 규칙 | 위치 → 정확한 규칙 |
|---|---|
| PIT-4 검증 | rust/stock-stream/src/facts.rs:120 `Pit4::new(occurred ≤ available ≤ ingested ≤ decision)` · SH:bars.rs:792(`fact.validate(decision_at_ns)`) · SH:lake_intraday.rs:727 · SH:truth.rs:163–173·1294–1308·1426–1427(≤ `captured_at_ns`) · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| 특징 stale | SD:feature_registry.rs:397–421(`available_at > decision` → PitOrderViolation, 나이 > `max_staleness_ms` → Stale) |
| 품질 관문(Healthy·Degraded 만) | SH:bars.rs:797·1493·1522·1558 · SH:derive.rs:2098·3141·3272·3508·3560 · SH:derive_acc.rs:795 · SH:forecast_inputs.rs:446 · SH:manage.rs:6295(`actionable`) · SH:score_inputs.rs:586–604(능력 Healthy·Degraded 아니면 STALE/MISSING) · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| revision 선택 | SH:bars.rs:849–867(낮음 → Superseded, 같음+같은 값 → Duplicate, 같음+다름 → RevisionConflict, 높음 → 교체) · SH:derive.rs:2101–2106·3144–3145(`(occurred, revision) ≤ last` 건너뜀) · SH:derive.rs:stamp:3790(더 옛 occurred 발행 안 함, 같으면 revision + 1) · SH:quotes.rs:393–396(초마다 최고 revision) · SD:volume_basis.rs:latest:711(분마다 최고 revision, 동점은 처음 읽은 것) · SH:kr_flow.rs:349–352(`available_ns ≤ at` 인 최고 revision) · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| 거부 세션·구멍·용량 (BarStore) | SH:bars.rs `refuse_session`(그 세션 뒤만 읽음, W1 은 그 ISO 주 뒤) · `note_hole`(봉을 숨기지 않고 걸친 창 DEGRADED·`holes_in`) · `from_capabilities`(TF 별 용량 = 그 TF 능력 warmup 최대, 없으면 `CapacityUnset`) · 달력 경계 D1/W1(`with_calendar`)  · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| ingested ≤ decision | SH:derive.rs:2283·2309·2564 · SH:derive_regime.rs:710·880·971 · SH:derive_acc.rs:402·420·758·788 |
| available ≤ now (± occurred) | SH:derive_grade.rs:223·599·896(available 만) · SH:forecast_inputs.rs:403·444–445(occurred·available) · SH:manage.rs:6293–6294 · SH:discovery.rs:1487·1615·1708 · SH:liquidity_floor.rs:184 · SH:universe_gate.rs:123 · SH:us_universe_gate.rs:96 · SH:runner.rs:2742·4807·5920 |
| `pit_available_at_ns ≤ at` | SH:quotes.rs:170·391 · SH:ranks.rs:278 · SH:sector_index.rs:112 · SH:runner.rs:7901 · SH:vi.rs(설명) |
| `knowable_ns ≤ at`(적재 + 허용 지연) | SH:derive_reference.rs:404·428 · SH:runner_inputs.rs:1142·1190·1303·1392·1476·1493·1512 · SH:disclosure.rs:172·208·558·620·633·650·689·698·734·746·827·846 · 일별 값(SH:daily_values.rs 설명) · 거시 일정 `known_at_ns`(SD:macro_window.rs 설명) |
| 커밋 시계 절단 | SH:regular_sessions.rs:290·555·766(`committed_at_ns ≤ cutoff`, 정규 개장 때 세대) · SH:regime_basis.rs:756·783–785(occurred·available·ingested ≤ now)·886–892·907(+ `SECTOR_READ_LAG_NS` 15분) · SH:lake_intraday.rs:592–594(커밋 ≥ 종가 ∧ ≤ now)·667 · SH:lake_daily.rs:636·1245·1641·1692–1697·1751·1764 · SH:lake_tail.rs:612 · SH:source.rs:513 · **1-b: SH:regular_sessions.rs 몫(책·답·개장 기준 세대 선택·합계 규칙)은 `stock_features::regular_sessions` 로 옮김(시험 그대로), lake 읽기·캐시 파일은 host(`RegularSessionSource`·`absorb`/`sessions`), host 전환은 de B 뒤 따로 된 단위** |
| lake 장부 절단 읽기 | SH:derive.rs:1758(`regular.day(…, cutoff)`)·2850(`vp.session_sum`)·2917(`vp.session`)·2819(공시 `at ≤ cutoff`)·3956(`event_stamp`) · SH:derive_basis.rs:331(now 에 알 수 있는 행 표지)·485(`price_basis::as_of(now)`)·498(`knowable_from`) |
| through 시각 자름 | SH:derive.rs:3352·3617·4400(`take_while(occurred ≤ through)`)·4019·4053(봉 시작 + 폭 ≤ through) |
| 역 거름(반사실) | SH:counterfactual.rs:469–472(`available > decided`) |

## B. 다른 TF 로 롤업

| 경로 | 위치 | 버킷 기준 |
|---|---|---|
| S1 → M1 → M5/M15/M30/H1 (실시간) | SH:bars.rs:BarLanes(설명 :96–161), derive:2309–2368 → SD:resample.rs:resample_until:909/`ResampleSpec::for_trading_day`:380 | 기준 = 날마다 시장 정규 개장(`floor((ts − 기준)/주기)`, 개장 전 자기 버킷), 왼쪽 닫힘, 라벨 = 시작, S1 봉 ≥ 끝(여유 0) 또는 세션 종료면 확정(KR H1 15:00–15:30 자름), RegularOnly, 받아들인 구성원 중 가장 나쁜 품질 · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| M1 받기 → 넓은 TF | SH:bars.rs `push_minute`(설명 :163–175) | 증인 = 그 분의 끝 · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| M1/S1 → D1 | SD:resample.rs:resample_sessions:1110 | 달력 D1 구간, RegularOnly 만 |
| D1 → W1 (공급 레인) | SH:bars.rs WeeklyLane(설명 :177–205) | 개장일의 ISO 주, 그 주 마지막 거래일 봉 또는 다음 주로 닫힘 · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| D1 보기 → W1 | SH:derive.rs:weeks_of_view:4763 | resample_sessions, 첫 부분 주 버림, 마지막 봉의 주 전 주들 |
| D1 → W1 (setups, 달력 없음) | SD:screen/setups.rs:completed_week_spans:3562, completed_weeks:3588 | Date32 월요일 `(d + 3).div_euclid(7)`, 마지막 주·첫 부분 주 버림 |
| D1 → W1/MN1 (차트) | SU:analysis/chart.rs:387 `ROLLUP_RULE`, 3865 | ISO 주/달력 달 |
| M1 → M3 | SD:intraday_momentum.rs:m3_bars:313 | 세션 개장 기준, through 이하로 끝난 버킷, 부분 버킷 허용 |
| M1 → M3 (관리) | SH:manage.rs:roll_minutes:6458 | **epoch 기준** `ts.div_euclid(width)`, 정확히 3 봉인 버킷만 |
| lake M1 씨앗 → 레인 | SH:lake_intraday.rs:roll_up:730 | 같은 BarLanes · **1-b: SH:bars.rs 몫은 `stock_features::lanes` 로 옮김(규칙·시험 그대로), host 읽기 전환은 de B 뒤 따로 된 단위** |
| M15 합성 세션 봉 | SH:derive.rs:3418–3443 | 오늘 M15 개장→지금 합침 |
| 30분 누적 프로파일 | SD:intraday.rs:437–452 | 정규 개장부터 30분 단계 |

## C. 이 값들을 고정하는 일치·골든 시험 (전부 유지)

stock-data(TD:): golden_indicators(daily_indicators.py) · golden_feature_registry · golden_regime(market_regime.py) · golden_breadth(breadth_internals.py) · golden_kr_breadth(kr_breadth_parity.json + gen) · golden_kr_derive(kr_derive_parity.json; kr_fear_greed.py, kr_highs_lows.py) · golden_factor(factor_momentum.py) · golden_sector_rs(sector_rs.py) · golden_relative_strength · golden_intraday(intraday_parity.json; intraday_signals.py) · golden_intraday_bands · golden_resample(resample.py, market_session.py) · golden_structure(swings.py, cluster.py) · golden_zones · golden_trendline(trendline.py) · golden_level_map(level_map.py) · golden_key_levels(key_levels_parity.json; candidate_ranker.py) · golden_level_engine · golden_level_engine_real(level_engine_real(_golden).json, gen_level_engine_real.py) · golden_volume_profile · golden_market_structure · golden_tiers · golden_breakout(breakout_parity.json; rectangle_breakout.py) · golden_breakout_geometry(breakout_geometry_parity.json) · golden_scan_setups · golden_setup_entry · golden_setup_hold · golden_confirm(confirm_parity.json) · golden_pattern_geometry · golden_screen_engines(screen_engines_parity.json) · golden_screen_inputs(screen_inputs_parity.json) · golden_short_surge_proxy(short_surge_proxy_parity.json) · golden_order_book(order_book_parity.json) · golden_tick(kr_tick.py, us_tick.py) · golden_quant_core(_numeric.py, risk_metrics.py, setup_geometry.py) · golden_event_windows(event_windows.py) · golden_day_states(day_states_parity.json) · golden_bars_ingest(bars_ingest/scan_parity.json) · golden_quality(data_quality_gate.py, us_gates.py).
stock-host(TH:): derive.rs(fixtures/derive/unreached_lanes.json, gen_breakout_parity.py 봉) · forecast_inputs.rs(fixtures/forecast_inputs/parity.json) · setup_parity.rs(lake 셋업 판정) · regular_sessions · liquidity_floor · derive_grade · derive_sector · regime_basis · bars · bar_lanes · lake_intraday · quotes · vi · runner_setups · fixtures/legacy/python_expected.json(gen_python_expected.py).
그 밖: stock-strategy golden_playbook_score · golden_x1_floor · golden_accumulate · golden_candidate_grade · golden_setup_packages · golden_setup_rules · golden_universe · golden_us_universe · stock-analysis parity_golden(parity_golden.json, gen_parity_golden.py) · tag_edge_parity. Python 노출: rust/stock-py/src/kernel.rs:244–725(`atr`·`avg_volume`·`rsi`·`sma`·`bollinger`·`true_range`·`resample`·`detect_swings`·`nearest_swing_levels`·`contraction_depths`·`cluster_levels`). `rust/` 밖 Python 쪽 시험은 범위 밖(UNCONFIRMED).

## D. 불일치·확인 안 된 것

1. 등록부 warmup: `market_trend_vote` 200(SD:feature_registry.rs:596–603) vs 커널 `MIN_TREND_BARS` 264(regime.rs:42) · `market_rv20_pctile` 264 vs 커널 rv20 252 표본(≈ 272 종가).
2. 러너 사실 없는 등록부 특징: `rsi_14`·`sma_*`·`bb_*`. MA 레벨 기간: 등록부 240 · key_levels 224 · 차트 5/20/60/120.
3. 52주 고가 창 다섯: `[n−252, n−1)` SD:breakout.rs:430 · `[n−253, n−1)` SH:score_geometry.rs:330 · 마지막 252 포함 SD:level_engine.rs:954·trend_template·accumulate chart · 판정 세션 앞 252 SD:breadth.rs · D − 364 달력일 SD:kr_derive/highs_lows.rs.
4. 'prior' 레벨 봉 둘: key levels `prior_*` = n − 2, level_engine `prior_day_*`·ScanBar `prior_*` = n − 1.
5. 평탄 RSI: setups `S::rsi`(setups.rs:753) 100 vs indicators·pyf 50.
6. 같아 보이지만 다른 값: ATR(derive_grade 25 봉, plan 80 봉 vs 전체 이력) · 실현 변동성(로그 vs 단순 vs `annualized_std`) · VWAP(대표가 vs 중간값, f64 vs 정확) · 갭(저가 > 전 고가 vs 시가 > 전 고가, 메움 창 다름) · 정규 거래량(동시호가 제외 vs 포함).
7. 날짜·버킷 기준: SH:derive_grade.rs:238 `day_of` **UTC** 날짜(쓰임 UNCONFIRMED) — 나머지는 시장 현지 날짜. `roll_minutes` epoch 기준·온전 버킷만 vs `m3_bars` 개장 기준·부분 허용.
8. 쓰이는 반올림: HE(FS ≤ 6 자리, 척도 3, rvol 척도 4, 불균형 척도 6) · HA(level_engine·tiers 기울기 ppm, manage `to_price`, 합성 거래량, ToD 재기준, ATR `to_price_delta(Nearest)`, `ExactMean::to_price(Nearest)`) · Ceil(M5 띠 반폭, `conf_generation` 가장자리, X-1 하한, 띠 허용, 존 최소 폭) · Floor(거래대금 `RoundMode::Down`, 존 최대 폭, VWAP 버퍼 선, `close_location_ppm`, MA 지지 레벨).
9. UNCONFIRMED: `vol_mult` 계산 줄(아마 plan.rs) · SH:derive_sector.rs·SH:sector_index.rs 안 줄 · 스크린 패턴 탐지기 본문 · `level_engine::anchored_vwap`·`compute_kr_flow_state`·`kr_derive` 소비처 · `regular.day`·`vp.session`·`investor_flows`·`daily_values` 뒤 stock-lake 내부.

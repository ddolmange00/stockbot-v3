# market_context 2단계 sub-state — trend/volatility 구현 자료조사 (flow/03)

> 자료조사: GPT Pro(codex gpt-5.5 xhigh, read-only repo + 방법론 종합, 2026-06-21). 핵심 사실은 메인이
> grep 1차 대조 검증(맹신 금지·원칙 A/E). 방법론 배경 = `regime_detection.md`(1단계) 참조 — 이 문서는
> **구현 특화**(repo 가용성·초기 임계값·신규 provider 갭).
> 목표: index(KOSPI/KOSDAQ 지수) OHLCV + 보조로 BoardContext의 `trend_state`(bull/sideways/bear)·
> `volatility_state`(calm/normal/elevated/panic)를 board별 산출. breadth_state는 1단계 완료, kr_flow_state는
> 외인/기관 수급(후속).

## 0. repo 가용성 (grep 1차 검증 완료)

| 항목 | 사실(검증) |
|---|---|
| index OHLCV history provider | **부재.** `krx_ohlcv.py`는 종목 snapshot + 종목 history 전용. trend/vol용 지수 OHLCV provider 없음 → 신규 필요. |
| KOSPI index ticker `1001` | **사용 입증.** `krx_factor_provider.py:78 _KOSPI_INDEX="1001"`(시장 수익률 베타)·`krx_bar_provider.py:43`(거래일 캘린더). pykrx `get_index_ohlcv_by_date` 호출 경로 존재. |
| KOSDAQ index ticker | repo에 확정 근거 없음 → **live probe로 확정**(pykrx `get_index_ticker_list`). 표준은 `2001`(코스닥 종합)이나 추정 금지·구현 시 probe. |
| 재사용 지표 | `common/indicators/daily_indicators.py`: `wilder_atr`·`avg_volume`·`wilder_rsi` 존재. **realized vol·ADX·Donchian은 부재 → 신규 pure 함수**(검증). |
| 입력 모델 | `common/market_data/daily_bar.py` `DailyBar(date/open/high/low/close/volume)` — index OHLCV에 그대로 재사용. |
| 기존 trend cohort | `v3_trader/activation/kospi_regime.py` = KOSPI 20MA/20d return cohort **label**(trader-side, scanner market_context 아님). VKOSPI·KOSDAQ·volatility 미포함. |
| 계약 | `common/contracts/market_context.py:52-53` `trend_state`·`volatility_state` 이미 허용(str|None). 하락장/panic은 `hard_block` 아님(거래소 4종만). |
| VKOSPI live source | **부재.** `docs/v2_migration/01_engine.md:136` "KRX direct/yfinance/FDR/pykrx 전멸". → VKOSPI threshold는 live source 확보 전 미사용(web/live-unverified). |

## 1. trend_state 분류 (completed daily bars only, look-ahead-safe)

초기 robust = **rule-based MA/Donchian/ADX vote**(HMM 아님 — 과적합·원칙 G). 근거: Faber TAA(SSRN 962461)
단순 MA 타이밍의 risk-adjusted 개선. ADX는 방향 아닌 **추세 강도**(실무 <20 range, >25 strong).

| metric | 산식 | 초기 threshold (튜닝 전) |
|---|---|---|
| `ma200_dist_pct` | `close/SMA200 - 1` | `>+1%` bull vote · `<-1%` bear vote |
| `ma50_200_spread_pct` | `SMA50/SMA200 - 1` | `>+0.5%` bull · `<-0.5%` bear |
| `ma200_slope_20d_pct` | `SMA200/SMA200[-20] - 1` | `>+0.5%` bull · `<-0.5%` bear |
| `ret_63d_pct` | `close/close[-63] - 1` | `>+3%` bull · `<-3%` bear |
| `donchian_60_pos` | `(close-low60)/(high60-low60)` | `>0.66` bull · `<0.34` bear |

분류: `bull` = vote ≥ +3 ∧ ADX14 not weak; `bear` = vote ≤ -3 ∧ ADX14 not weak; `sideways` = 그 외
(특히 ADX14 <20 또는 vote ∈ [-2,+2]). **dwell**: 같은 raw state가 **2 completed sessions** 연속 시 확정
(whipsaw 차단). SMA200 필요 → 최소 ~200+63 완료봉(부족 시 honest None).

## 2. volatility_state 분류

기본 = index **realized vol + ATR percentile**(VKOSPI 아님 — live source 없음). board별 rolling 3~5년 percentile.

| state | percentile rule (board별) | 보조 |
|---|---|---|
| `calm` | `rv20_pctile ≤ 20` ∧ `atr_pctile ≤ 30` | vol 하락추세 |
| `normal` | `20 < rv20_pctile < 75` | 기본 |
| `elevated` | `rv20_pctile ≥ 75` 또는 `atr_pctile ≥ 80` | `rv20 > 1.5·rv60` 강화 |
| `panic` | `rv20_pctile ≥ 95` 또는 `vol_of_vol_z20 ≥ 2` (high RV 동반) | circuit/sidecar/VI cluster는 별도 microstructure |

`rv20` = 20일 log-return 표준편차 annualize(√252). 절대값 fallback은 history 부족 시만(KOSPI rv20: <12% calm,
12~22 normal, 22~35 elevated, ≥35 panic). **KOSDAQ은 구조적 고변동 → 같은 절대값 금지·board별 percentile 우선.**

## 3. KR 특화

- 정규장 09:00–15:30, 가격제한폭 ±30%(KRX 가이드). circuit breaker = 지수 -8/-15/-20% 단계.
- **`volatility_state=panic`은 regime label**이지 차단 아님 — `hard_block`은 `circuit_breaker/sidecar/
  market_closed/data_quality_fail`만(현 계약 정합). panic을 hard_block에 섞지 말 것.
- 시각: premarket/장중 = 직전 완료봉, close-review = 정산 안정 시간 둔 완료봉(look-ahead-safe).

## 4. composite_regime (trend × vol) — soft only

| trend × vol | 해석 | 봇 행동 원칙(가중 실험축, hard gate 금지) |
|---|---|---|
| bull + calm/normal | risk-on | 후보 품질/랭킹 soft 가중 |
| bull + elevated | 강세+추격리스크 | breakout 허용·chase/size 보수화 |
| sideways + calm | range | 지지/저항·mean-reversion 우대 |
| sideways + elevated/panic | whipsaw | 좁은 stop·무근거 추격 감점 |
| **bear + calm** | **대표님 지침 핵심: 장기지지 분할매수 기회** | 우량주·장기지지(htf_support)·washout/reversal 태그 우대 |
| **bear + panic** | 회피/방어 | 신규 chase 감점·support 확인강도 ↑. **blanket 매수차단 금지** |

→ 이미 구현된 하락장 1단계(`htf_support`·`compute_bear_accumulate` BEAR_ACCUMULATE_NEAR)가 **bear+calm cohort의
Mode B 가중 트리거**가 된다(composite_regime 존재 시).

## 5. 과적합 차단 (원칙 G)

- raw metrics(ma200_dist·rv20_pctile 등) **전부 provenance 저장** → state별 forward verdict 측정 후 가중.
- 임계값은 **측정 후 튜닝**(초기값=학술/실무 표준). HMM/GARCH는 연구축으로만(state수·feature·재학습 과적합).
- composite_regime은 **절대 hard gate 금지** — cohort/soft exposure/ranking 실험축(family={} 정합).

## 6. 신규 provider 갭 (구현 대상)

1. `v3_discord/scanner/datasources/krx_index_ohlcv.py` — `fetch_index_ohlcv_history(start,end,index_ticker)`,
   파서는 기존 `parse_ohlcv_history_frame()` 재사용. KOSPI `1001` repo-verified·KOSDAQ live probe.
2. **trend/vol pure 계산 함수**(`common/quant/` 또는 scanner) — `compute_trend_state(index_bars)`·
   `compute_volatility_state(index_bars, history)`. completed-bar-only·honest None·realized vol/ADX/Donchian 신규.
3. `KrxMarketRegimeProvider` — board별 completed index bars → trend/vol state + raw metrics.
4. `build_market_context` 확장 — BoardContext.trend_state/volatility_state 채우기(현재 None) + composite.
5. (후속) `KrxMarketInvestorFlowProvider` — pykrx `get_market_trading_value_by_date("KOSPI"/"KOSDAQ")` →
   `foreign_net_z20`·`inst_net_z20` → kr_flow_state.

**구현 우선순위(원칙 G·pure부터)**: ①trend/vol pure 계산 함수(index_bars 입력·테스트 합성봉) → ②index OHLCV
provider(라이브 fetch·probe 게이트) → ③build_market_context 배선 → ④forward 측정 후 가중. ①이 substrate
(즉시·trade-inert), ②는 라이브 데이터(probe). board sub-state는 raw metrics를 provenance에 동결.

## 7. 출처

- Faber, *A Quantitative Approach to Tactical Asset Allocation* (SSRN 962461) — MA timing.
- ADX/Donchian/realized-vol = 기술적분석 표준(Wilder ADX·Donchian channel·annualized realized vol).
- VIX 해석(투기/calm 경계) = Investopedia VIX — **VKOSPI는 KR 등가물이나 V3 live source 부재(미사용)**.
- KRX 정규장·±30%·circuit breaker = KRX 공식 트레이딩 가이드.
- ⚠️ 초기 임계값은 **학술/실무 표준 기본값**(web-unverified 일부) → 측정 후 튜닝(원칙 G). 라이브 배선 전
  KOSDAQ index ticker·VKOSPI source는 1차 probe 재확인 필수.

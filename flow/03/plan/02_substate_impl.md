# flow/03 2단계 — trend/volatility sub-state 구현계획

> 자료조사 SSOT = `research/market_regime_substate.md`(provider 가용성·초기 임계·composite). 이 문서 =
> 함수 명세·구현 순서·불변식. 1단계(레이어) = `00_layer_design.md`.

## 파일: common/quant/market_regime.py (신규, pure·trade-inert)

### ① trend_state (이번 slice)
- `_sma(closes, n)` · `_adx(bars, period=14)`(Wilder ADX) · `_donchian_pos(bars, n)` — 신규 pure 지표.
- `TrendMetrics(ma200_dist_pct, ma50_200_spread_pct, ma200_slope_20d_pct, ret_63d_pct, donchian_60_pos,
  adx_14, vote)` frozen + to_dict (provenance 동결 — forward 측정용 raw).
- `compute_trend_state(bars: Sequence[DailyBar]) -> tuple[str, TrendMetrics] | None`:
  5-metric vote 조합 → `bull`/`sideways`/`bear`. bars < ~264(SMA200+ret63+slope20) → None(honest).

### ② volatility_state (다음 slice)
- `_realized_vol(closes, window)`(log-ret std × √252) · percentile 헬퍼.
- `VolMetrics` + `compute_volatility_state(bars, *, board) -> tuple[str, VolMetrics] | None`.

### ③ 배선 (라이브 게이트, 후속)
- `krx_index_ohlcv` provider(KOSPI 1001·KOSDAQ probe) + `KrxMarketRegimeProvider`(board별 dwell) +
  `build_market_context` 확장(trend_state/volatility_state 채우기 + composite).

## 불변식 (원칙 A/G)
- **completed-bar-only**(look-ahead-safe — 미완료봉 미포함은 호출자 보장).
- **honest None**(bars 부족·non-finite·degenerate range).
- **raw metrics 전부 보존**(TrendMetrics — provenance 동결, state별 forward verdict 후 가중).
- **family={} measure-first**: 랭킹 무영향·composite hard gate 금지. dwell(2일 연속)·composite는 ③ provider
  책임(pure 함수는 단일 완료봉 raw state).

## 초기 임계 (research §1, 측정 후 튜닝)
- vote: ma200_dist `±1%` · ma50_200_spread `±0.5%` · slope20 `±0.5%` · ret63 `±3%` · donchian60 `0.66/0.34`.
- 분류: `bull` = vote ≥ +3 ∧ ADX14 ≥ 20; `bear` = vote ≤ -3 ∧ ADX14 ≥ 20; `sideways` = 그 외(ADX<20 포함).
  ADX는 방향이 아닌 추세 강도 게이트(약하면 sideways).

## 구현 순서
1. ① 지표(_sma·_adx·_donchian_pos) + compute_trend_state + 테스트(합성 추세봉·ADX 알려진값·부족봉 None) → Codex.
2. ② volatility(percentile) → Codex.
3. ③ provider·배선(probe 게이트)·forward 측정.

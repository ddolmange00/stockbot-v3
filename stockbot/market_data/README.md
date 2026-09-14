# stockbot/market_data — 시장 무관 봉·게이트·시장 상태

원시 시세를 받아 **"이 데이터를 믿고 판단해도 되는가"** 와 **"지금 시장이 어떤 상태인가"** 를 값으로 내놓는다.
시장별 소스(KIS·KRX·yfinance·SEC)는 `stockbot/markets` 가 소유하고, 여기는 **시장 중립 커널**만 둔다.

```
원시 봉·체결 ─▶ 봉 집계·리샘플 ─▶ 무결성/품질 게이트(STALE·CORRUPT·누락봉)
   ─▶ 지표(ATR·RSI·MA·볼린저) ─▶ 시장 상태(레짐·breadth·섹터 RS·테마·이벤트 창) ─▶ 스캔·진입·측정
```

- 입력: 일봉/분봉 OHLCV · 실시간 체결 프레임 · 전시장 일봉 패널
- 출력: 무결성/품질 판정, 지표 스칼라, 레짐·breadth·RS 스냅샷
- 소비자: `app`(러너 루프) · `strategies` · `markets` · `position` · `learning` · `surface` · `analysis` · `scripts`

## 모듈

| 파일 | 진입 함수/클래스 | 하는 일 | 소비자 |
|---|---|---|---|
| **봉 무결성·품질 게이트** | | | |
| `bar_integrity.py` | `daily_series_integrity` · `intraday_series_integrity` · `expected_sessions_between` · `session_last_close` | "있어야 할 봉이 실제로 있나"를 판정하는 순수 커널(KR/US 공용·무IO) | `app`, `markets`, `surface`, `scripts` |
| `gates/data_quality_gate.py` | `check_quality` · `QualityResult` | STALE / CORRUPT 시세 탐지 | `app` |
| `us_gates.py` | `check_us_bars_quality` · `check_us_liquidity` | 미장 펀넬 게이트(룩어헤드 컷·봉 무결성·유동성) | `strategies` |
| **봉 집계·리샘플·피드** | | | |
| `bars/kis_live_chart_stream.py` | `KisLiveChartStream` · `parse_kis_trade_frame` · `resolve_live_targets` | KIS KR/US 실시간 체결 프레임의 검증·정규화 경계(WebSocket) | `scripts` |
| `bars/live_chart_bars.py` | `LiveChartBook` · `TradeTick` · `LiveMinuteBar` · `project_live_series_freshness` | 시장 중립 실시간 1분봉 집계(현지 시각·정규장·순서·중복 정합) | `surface` |
| `bars/resample.py` | `resample_minute_bars` | 1분봉 → 60m/240m 상위 intraday TF | tests |
| `feed/replay_feed.py` | `ReplayFeed` · `ReplayTick` · `NullIndicatorFeed` | 결정론적 리플레이 / null 피드(라이브 루프의 seam 구현체) | `app` |
| **지표** | | | |
| `indicators/daily_indicators.py` | `wilder_atr` · `avg_volume` · `wilder_rsi` · `simple_moving_average` · `bollinger_bands` | 일봉 위 순수 지표 수학(무IO) | `markets`, `position`, `strategies`, `structure` |
| **시장 상태·횡단면** | | | |
| `market_regime.py` | `compute_composite_regime` · `compute_trend_state` · `compute_market_posture` · `compute_volatility_state` | 지수 OHLCV 기반 추세/변동성 레짐 분류 | `app`, `markets`, `strategies`, `surface` |
| `breadth_internals.py` | `compute_breadth_internals` · `BreadthInternalsAccumulator` | 전시장 일봉 패널 → A/D·이평 상회 비율·52주 신고가/신저가 | `markets` |
| `market_context/market_breadth.py` | `compute_market_breadth` · `MarketBreadthSnapshot` | 스캔당 1개 값의 시장 전체 내부지표 레짐 | `markets`, `learning` |
| `market_context/breadth.py` | `MarketBreadthProvider` | breadth 의 스캔 레벨 seam(종목별 vote 아님) | `strategies` |
| `market_context/board_context.py` | `BoardContextProvider` | 시장(보드)별 지수 봉 + 투자자 수급 seam | `app` |
| `market_context/theme_cluster.py` | `detect_theme_clusters` · `assign_theme_membership` · `tokenize_title` | 뉴스 제목 기반 테마/이벤트 클러스터(랭킹 비개입) | `app`, `strategies`, `learning`, `analysis` |
| `sector_rs.py` | `compute_sector_rs_map` · `SectorRsLookup` · `normalize_sector_strength` | 섹터 상대강도(횡단면 컨텍스트 신호) | `app`, `markets`, `strategies` |
| `factor_momentum.py` | `compute_residual_momentum_value` · `compute_residual_momentum_map` · `compute_dynamic_momentum_value` | 잔차·동적 모멘텀 횡단면 팩터 | `markets`, `strategies`, `analysis` |
| `event_windows.py` | `active_event_windows` · `event_window_tag` · `msci_rebalance_session` | 결정 시각이 일정 이벤트 창 안인지 판정(순수) | `app`, `markets`, `learning`, `analysis` |
| `macro_release_store.py` | `MacroReleaseStore` | 공식 매크로 릴리즈 관측 append-only 스토어 | `app`, `surface`, `analysis` |

## 계약·불변식

- **판정과 값객체 분리** — 계산은 `bar_integrity.py`, 값·어휘는 `shared/contracts/bar_integrity.py`.
- STALE·CORRUPT·누락봉을 **0·빈 상태로 강등하지 않는다**. 게이트는 사유 코드를 싣는다.
- 지표·레짐·팩터 모듈은 **순수 함수**다(무IO·무네트워크). 네트워크 소스는 `../markets`.
- `macro_release_store` 는 append-only point-in-time — 관측 시점 이후 값으로 과거를 덮어쓰지 않는다.
- breadth 는 **스캔당 1개** 시장 전체 값이며 종목별 점수(vote)가 아니다.

## 상태 파일 (`stockbot/shared/paths.py`)

실시간 1분봉 북 `live_chart_bars_path()` → `data/state`. 그 밖의 모듈은 파일을 직접 잡지 않고 경로를 호출자가 주입한다.

## 테스트

`tests/unit/` — `test_bar_integrity.py`, `test_data_quality_gate.py`, `test_us_gates.py`, `test_live_chart_bars.py`, `test_resample.py`, `test_daily_indicators.py`, `test_quant_market_regime.py`, `test_market_breadth.py`, `test_breadth_internals.py`, `test_sector_rs.py`, `test_factor_momentum.py`, `test_event_windows.py`, `test_historical_replay.py`

## 알려진 한계

- `bars/resample.py` 는 KIS 가 1h/4h 네이티브 봉을 주지 않아 1분봉에서 합성한다 — 상위 TF 는 분봉 커버리지에 종속.
- `bars/kis_live_chart_stream.py` 의 현재 확인된 소비자는 `scripts` 와 테스트뿐이다(러너 상시 배선 여부 `미확인`).
- `factor_momentum.py` 가 커널 SSOT 다. 같은 이름의 `../strategies/signals/factors/factor_momentum.py` 는 경로 호환 재수출 셔틀이다.

## 관련 문서

`../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`

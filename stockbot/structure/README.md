# stockbot/structure — 가격 구조(스윙·레벨·추세선)

일봉·주봉 OHLCV 를 받아 **"이 종목의 지지·저항이 어디인가"** 를 좌표로 내놓는 계층이다.
판정(진입 가부)은 하지 않는다 — 좌표만 만든다.

```
일/주봉 OHLCV ─▶ swings(스윙 확정) ─▶ producers(주봉·이평·피보·매물대·합류) ─▶ LevelMap(존 병합) ─▶ 시나리오 좌표·패턴 엔진
```

- 입력: 확정 봉(causal — 미확정 마지막 봉은 디텍터가 배제), ATR
- 출력: 레벨 존(`LevelZone`), 스윙 목록(`Swing`), 추세선 적합(`TrendlineFit`)
- 소비자: `stockbot.scenario`(진입·손절 좌표), `stockbot.entry`, `stockbot.strategies`(패턴 스페셜리스트), `stockbot.app`, `stockbot.analysis`, `stockbot.learning`

## 모듈

| 파일 | 진입 함수/클래스 | 하는 일 | 소비자(실측) |
|---|---|---|---|
| `swings.py` | `detect_swings` · `nearest_swing_levels` · `contraction_depths` · `reversal_threshold` | ATR 정규화 causal 지그재그 스윙 확정. KR/US 공용 | `app`, `strategies` |
| `cluster.py` | `cluster_levels` | 단일 greedy 레벨 클러스터 프리미티브(존 병합의 공통 커널) | tests |
| `level_map.py` | `LevelMap` · `build_structures_below` · `nearest_support_zone_below` · `select_pullback_support_zone` · `zone_entry_price` | 멀티TF 레벨 스칼라들을 confluence 존으로 병합하고 현재가 아래 지지 존을 고른다 | `app`, `entry`, `scenario` |
| `trendline.py` | `compute_trendlines` (`TrendlineParams`/`TrendlineFit`/`TrendlineResult`) | 빗각(대각) 추세선 지지·저항 적합 | `strategies` |
| `producers/_swings.py` | (재수출 표면) | 공용 causal 지그재그 디텍터를 패턴 디텍터에 노출 | `analysis`, `strategies` |
| `producers/weekly_levels.py` | `compute_weekly_levels` | 주봉 스윙 지지/저항(현재가 아래 최근접 우선) | `strategies` |
| `producers/ma_levels.py` | `compute_ma_levels` | 이동평균 동적 지지/저항(HTS 표준 이평 집합) | `strategies` |
| `producers/fibonacci_levels.py` | `compute_fibonacci_levels` | 최근 확정 임펄스 기준 되돌림/확장 레벨 | `strategies` |
| `producers/overhead_supply.py` | `compute_overhead_supply` · `compute_value_area` | 일봉 OHLCV 로 추정한 매물대 천장·밸류에어리어 | `analysis`, `learning`, `strategies` |
| `producers/level_confluence.py` | `compute_level_confluence` | 여러 출처 레벨이 겹치는 구간을 하나의 존(range)으로 클러스터 | `strategies` |

## 계약·불변식

- **지지는 점이 아니라 존(range)** 이다. 단일 이평선·단일 피보 값을 그대로 손절 좌표로 쓰지 않고 `level_confluence`/`LevelMap` 이 병합한 존을 쓴다.
- **causal** — 스윙·레벨 디텍터는 미확정(진행 중) 봉을 확정 구조로 쓰지 않는다. 룩어헤드 금지.
- 클러스터 로직은 `cluster.py` 한 곳이 소유한다(`level_map` 과 `level_confluence` 가 같은 커널을 쓴다).
- 이 패키지는 **무IO·무네트워크**다. 상태 파일을 읽거나 쓰지 않고, 상위 레이어(entry·execution·risk)를 import 하지 않는다.

## 상태 파일

없음. 이 패키지는 상태를 영속하지 않는다(`stockbot/shared/paths.py` 참조 0).

## 테스트

`tests/unit/` — `test_swings.py`, `test_cluster.py`, `test_level_map.py`, `test_level_confluence.py`, `test_ma_levels.py`, `test_fibonacci_levels.py`, `test_weekly_levels.py`, `test_overhead_supply.py`, `test_trendline.py`, `test_multitf_level_adapters.py`, `test_level_touches.py`

## 알려진 한계

- `producers/overhead_supply.py` 의 매물대는 실제 체결 가격대 분포가 아니라 **일봉 OHLCV 로 추정(imputed)** 한 volume-at-price 다.
- 레벨 품질은 입력 봉의 무결성에 종속된다. 봉 누락 판정은 이 패키지가 아니라 `stockbot/market_data/bar_integrity.py` 가 소유한다.
- 각 producer 의 파라미터 기본값 근거(문헌·probe)는 이 README 범위에서 `미확인` — 전략 임계의 정본은 `../../STRATEGY.md`.

## 관련 문서

`../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`

# trade/levels — 가격 좌표(지지·저항) 생산

**역할 한 줄**: 종목 하나의 확정 봉(주봉·일봉·분봉)에서 지지/저항 후보 레벨을 뽑아 하나의 멀티TF 존 맵으로 병합한다.

```
입력  확정 OHLCV 봉 + 후보의 KeyLevels(candidate_schema)
결정  소스별 레벨 산출 → greedy 클러스터 병합 → strength = Σ TF가중 + 다양성 보너스
출력  LevelZone 목록 · 진입 앵커가격 · limit_up(하드 천장) · vi_static_up(안내 레벨)
```

흐름 위치: `observe`(관측) → **`levels`(좌표)** → `strategy`(전략 부착) → `entry`(진입). 이 패키지는 순수 계산이며 네트워크·파일 IO가 없다.

## 모듈

| 파일 | 역할 | 주요 진입 | 소비자 |
|---|---|---|---|
| `level_map.py` | 멀티TF confluence 존 병합기 + 풀백 지지존 선택 | `build_level_map` · `build_structures_below` · `select_pullback_support_zone` · `zone_entry_price` | entry·infra·observe·strategy |
| `cluster.py` | 단일 greedy 레벨 클러스터 프리미티브(병합 SSOT) | `cluster_levels` | level_map · level_confluence |
| `trendline.py` | 빗각(대각) 추세선 지지·저항 | `compute_trendlines` | strategy |
| `producers/weekly_levels.py` | 주봉 스윙 지지/저항 | `compute_weekly_levels` | strategy |
| `producers/ma_levels.py` | 이동평균 동적 지지/저항 | `compute_ma_levels` | strategy |
| `producers/fibonacci_levels.py` | 피보나치 되돌림·확장 레벨 | `compute_fibonacci_levels` | strategy |
| `producers/level_confluence.py` | 지지선 합류 클러스터(단일선이 아니라 zone) | `compute_level_confluence` | strategy |
| `producers/overhead_supply.py` | 매물대 천장 추정(일봉 VP 근사) + value area | `compute_overhead_supply` · `compute_value_area` | strategy·application·learn |
| `producers/_swings.py` | 공용 zigzag 스윙 탐지 재수출 셔틀 | (`trade.shared.quant.swings` 재수출) | strategy·application·levels |

`strategy` 쪽 소비 지점은 두 곳이다 — 엔진 어댑터 `trade/strategy/signals/specialists/adapters/cohort.py`(`weekly_levels_engine`·`ma_levels_engine`·`fibonacci_levels_engine`·`trendline_levels_engine`·`overhead_supply_engine`)와 랭커 `trade/strategy/ranking/candidate_ranker.py`(`compute_level_confluence`).

## 계약·불변식

- **순수·결정론**: 입력 정렬 후 greedy 병합이라 dict 순서에 무관하고, look-ahead가 구조적으로 불가능하다(입력이 이미 확정 레벨).
- **정직한 빈 결과**: 수집 레벨이 0개면 빈 zone 리스트를 낸다. 임의 대체 레벨을 만들지 않는다.
- **하드 천장은 zone이 아니다**: KR ±30% 상한가(`limit_up_price`)와 정적 VI 상방 트리거(`vi_static_up`)는 존 병합에 섞지 않고 별도 필드로 반환한다.
- **의존 방향**: `trade.shared`(주로 `contracts.candidate_schema.KeyLevels`)만 import한다. 상위 레이어(observe·strategy·entry) import 금지 — `tests/unit/test_layer_boundary.py`가 강제하는 base 규칙의 아래쪽에 있다.
- **파라미터는 문헌 prior**: TF 가중치·병합 톨러런스·다양성 보너스는 `LevelMapParams` 필드로 전부 노출되어 있고 매직넘버가 없다.

## 상태 파일·원장

없다. 이 패키지는 `data/` 아래 어떤 경로도 읽거나 쓰지 않는다(`trade/shared/paths.py` import 0). 레벨 값은 호출자(`candidate_writer` → 후보 파일, `trade_plan` → 시나리오 좌표)가 영속한다.

## 테스트

`tests/unit/` 평면 구조에 모듈명으로 대응한다 — `test_level_map.py` · `test_level_confluence.py` · `test_ma_levels.py` · `test_fibonacci_levels.py` · `test_weekly_levels.py` · `test_overhead_supply.py` · `test_trendline.py` · `test_swings.py` · `test_multitf_level_adapters.py` · `test_level_touches.py`.

## 알려진 한계

- **`LEVELMAP_*` env 로더는 의도적으로 미배선**이다. `build_level_map`의 프로덕션 소비자가 스캐너 경로(`trade_plan` ← `thesis_classifier` ← `candidate_writer`) 단독이고 그 경로에 `Settings`가 전파되지 않아, `LevelMapParams` 기본값이 곧 SSOT다(`level_map.py` `LevelMapParams` docstring). 트레이더 경로 소비자가 생기면 그때 배선해야 한다.
- `producers/_swings.py`는 호환 표면일 뿐이고 실제 스윙 탐지 SSOT는 `trade/shared/quant/swings.py`다.
- 다양성 보너스는 선형 근사다(문헌의 "3소스=strong, 5+=exceptional" 급증 곡선을 직선으로 대체). 정확한 곡선은 `미확인` — forward 관측으로 보정 대상이다.

구조 전체 지도는 `../../ARCHITECTURE.md`.

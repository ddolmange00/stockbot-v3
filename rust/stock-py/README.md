# stock-py

`stock-domain`(도메인 계약)·`stock-data`(순수 커널)·`stock-strategy`(전략 컴파일러 계약)를 Python
모듈 `stockcore` 로 노출하는 PyO3(abi3-py312) cdylib 이며 `rust/` workspace 멤버다. 계산 의미의
정본은 Rust 쪽이고 이 crate 는 규칙을 다시 구현하지 않으며 `DomainError`·`KernelError` 는 전부
`ValueError` 로 올린다
(`ARCHITECTURE.md` §2-b · `STRATEGY.md` §3-5). 결측은 `None` 으로 올라오고 절대 `0` 이 되지 않는다.

## 계약 노출 (`src/lib.rs`, `stock-domain` + `stock-strategy`)

ABI 버전 · 계약 enum 19종(목록 = `enum_item_ids`) · `contract_items` · candidate identity 분해 · lake 파티션 ·
decision semantic fingerprint · strategy package 정규화/해시 · 틱 반올림(고정소수점 scale 상한 =
`max_scale()`) · Arrow schema 4종. Arrow `DataType` 은 계약 8종(`Utf8·Int64·Int32·UInt8·UInt32·
UInt64·Float64·Boolean`)으로만 명시 매핑하고 그 밖의 타입은 오류다.

`contract_items` 는 **crate 별 `abi::contract_items()` 의 id 순 합집합**이다(`CONTRACT_CRATES`) —
도메인 어휘는 `stock-domain`, 컴파일러 계약(`capability_manifest`·`strategy_ir`)은 `stock-strategy` 가
선언하고, 같은 id 를 두 crate 가 선언하면 `ValueError` 다. `contract_items_by_crate` 는 같은 행에
선언 crate 를 붙여 추적행렬(`strategies/schema/contract_trace.v1.json` 의 `crate`)과 대조하게 한다.

함수(19): `abi_version · families · qualities · enum_values · enum_item_ids ·
contract_items · contract_items_by_crate · fingerprint · normalize_source ·
normalizer_version · package_hash · round_to_tick · max_scale · bars_schema_json · arrow_schema_json · bars_partition ·
bars_partition_bucketed · lake_constants · candidate_id_parts`.

## 커널 노출 (`src/kernel.rs`, `stock-data`)

**1차 = 소형 리스트 인터페이스**다. 대형 프레임의 Arrow C Data Interface 경로
(`plan/impl/IMP-20-KERNEL.md` §10)는 S8 E 몫이며 아직 없다.

값 변환 규약:

- 가격 = `(raw, scale)` 튜플 또는 `{"raw", "scale"}` dict → `Fixed::new` 검증 경유. 반환 가격도
  `(raw, scale)` 튜플이다(f64 환산은 소비자 결정).
- 봉 = `{"ts_ns", "open", "high", "low", "close", "volume", "turnover"?}` dict — 가격은 raw 정수이고
  scale 은 공통 인자 `price_scale` 로 한 번만 받는다 → `Bar::new` 검증 경유.
- 캘린더 = spec dict. `{"market": "US", "revision": ...}` = 규칙 계산 NYSE, `{"market", "revision",
  "open_days", "range", "early_close_days"?, "ad_hoc_closures"?}` = 주입 세션표(범위 밖 = 미상).

함수(38):

| 묶음 | 함수 |
|---|---|
| indicators | `atr · avg_volume · rsi · sma · bollinger · true_range` |
| tick grid | `tick_size · round_to_market_tick · is_tick_aligned` |
| cost | `kr_cost_round_trip_pct · us_cost_round_trip_pct · realized_costs_kr · realized_costs_us` (`model` 생략 = `KR-CASH-2026-01`/`US-CASH-2026-04` 기본 스케줄) |
| resample | `resample` — 세션 정책 인자 `session_policy`(`REGULAR_ONLY`\|`REGULAR_WITH_AUCTIONS`\|`EXTENDED`; `Explicit` 임의 조합은 Rust 전용) + 달력 사실 `market`·`is_trading_day`·`early_close`. 반환 = `{"bars": [...], "excluded_by_policy": int}` — 정책이 거부한 봉은 0 이 아니라 개수로 센다 |
| structure | `detect_swings · nearest_swing_levels · contraction_depths · cluster_levels` |
| calendar/session | `us_market_holidays · us_early_close_days · kr_session_phase · us_session_phase · trading_days_between · add_trading_days` |
| quant | `norm_ppf · value_at_risk · cvar · max_drawdown · square_root_impact_bps · size_aware_slippage_bps · apply_stop_atr_floor · compute_mfe_mae · compute_candidate_grade` |
| regime | `compute_trend_state · compute_volatility_state · compute_composite_regime` |
| sector RS | `compute_sector_rs_map` |
| integrity | `daily_series_integrity` |

Python 원본과 의도적으로 다른 지점(전부 "조용한 값" 대신 거부·명시):
`is_tick_aligned` 는 `price <= 0` 에서 Python 의 `False` 가 아니라 오류이고,
`compute_mfe_mae` 의 `mfe_bar`/`mae_bar` 는 `-1` 센티널이 아니라 `None` 이며,
`compute_candidate_grade` 의 컷은 env 가 아니라 인자로만 들어온다.

## 빌드·검증

빌드 = `cd rust/stock-py && <repo>/.venv/Scripts/python.exe -m maturin develop --release`(`.venv` 에
maturin 이 없으면 `VIRTUAL_ENV` 를 `.venv` 로 두고 PATH 의 `maturin develop --release`).
대조 = `tests/unit/test_stockcore_conformance.py`(계약) ·
`tests/unit/test_stockcore_kernel_parity.py`(커널 parity — 미설치는 skip 이 아니라 실패).
`stock-domain`·`stock-data`·`stock-strategy` 를 고친 뒤에는 `maturin develop` 을 다시 돌려야 테스트가
현행을 본다.

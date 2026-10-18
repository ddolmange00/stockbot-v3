# stock-py

`stock-domain`(도메인 계약)·`stock-data`(순수 커널)·`stock-strategy`(전략 컴파일러 계약)·
`stock-lake`(Parquet 원자 커밋)를 Python 모듈 `stockcore` 로 노출하는 PyO3(abi3-py312) cdylib 이며
`rust/` workspace 멤버다. 계산 의미의 정본은 Rust 쪽이고 이 crate 는 규칙을 다시 구현하지 않으며
`DomainError`·`KernelError` 는 전부 `ValueError` 로 올린다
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

## lake 노출 (`src/lake_io.rs`, `stock-lake`)

Python one-shot provider job(`python/stockbot_io`)이 **pyarrow 없이** canonical Parquet 을 쓰게
하는 층이다(`ARCHITECTURE.md`:56~57). 정규화된 행 dict 목록을 받아 RecordBatch·커밋은 Rust 가
한다. 모듈 이름이 `lake` 가 아닌 것은 `src/lib.rs` 가 계약 쪽 `stock_domain::lake` 를 같은
이름으로 쓰기 때문이다.

함수(16):

| 함수 | 답하는 질문 |
|---|---|
| `lake_commit_bars(root, market, tf, date_iso, rows, *, writer_id, source_revisions, expected_prev, buckets=None, extended=False)` (`extended` = 연장 시간 분봉 `bars_ext` 파티션) | 이 행들을 다음 generation 으로 커밋해라 (반환 = manifest 요약: `generation·partition·rows·bytes·files[{path,sha256,rows,bytes}]·source_revisions·manifest_sha256·writer_id·schema_version·committed_at_ns`) |
| `lake_read_bars(root, market, tf, date_iso, *, buckets=None, bucket_of=None, verify="sha256", extended=False)` | 지금 커밋된 행은 무엇이고 신뢰할 수 없는 파일은 무엇인가 (`{generation, rows, quarantined, source_revisions}`) |
| `lake_read_bars_instrument(root, market, tf, date_iso, instrument_id, *, verify="sha256", extended=False)` | 커밋된 세대에서 한 종목 행만 읽어라 (반환 = `lake_read_bars` 와 같은 꼴, 파일 검증 같음, 그 종목을 담을 수 없는 row group 은 풀지 않는다 — `stock_lake::read_partition_where`) |
| `lake_commit_rows(root, dataset, partition, rows, *, writer_id, source_revisions, expected_prev)` | canonical source 3종(`fundamentals·events·corporate_actions`) 커밋 (S8 E-5c, 반환 = bars 와 같은 manifest 요약) |
| `lake_validate_rows(dataset, partition, rows)` | 이 행들을 커밋과 같은 규칙(접기 뒤 `validate_rows`)으로 검증만 해라 — 쓰기 0, 반환 = 접힌 뒤 행 수, 거부 = `ValueError`(job dry-run 이 커밋이 거부할 행을 녹색으로 보고하지 않게, 2026-10-11) |
| `lake_read_rows(root, dataset, partition, *, verify="sha256")` | 같은 3종 읽기 (`lake_read_bars` 와 같은 모양, 날짜 = ISO 문자열·다이제스트 = hex) |
| `canonical_partition(dataset, date_iso, *, market=None)` | 그 3종의 파티션 경로 (`market=None` = 시장 전체 공지, `events` 전용) |
| `market_features_partition(market, ts_ns)` | 시장 범위 feature(`MKT:KR`·`MKT:US`) 행의 파티션 — `market=<M>/scope=MARKET/period=<ts_ns 의 UTC 달>` (`plan/DAT.md` DAT-22) |
| `instrument_features_partition(market, set, ts_ns)` | 종목 범위 feature(symbol master 영구 id, `feature_id` = `<set>__<이름>`) 행의 파티션 — `market=<M>/scope=INSTRUMENT/set=<set>/period=<ts_ns 의 UTC 달>` (`plan/DAT.md` DAT-24) |
| `lake_commit_features(root, partition, rows, *, writer_id, source_revisions, expected_prev)` | `features.v1` 커밋 (반환 = bars 와 같은 manifest 요약). 한 커밋 = 그 달 파티션 전체 스냅샷이고 **추가만 허용** — 커밋된 행을 빠뜨리거나 바꾼 커밋은 `ValueError` |
| `lake_read_features(root, partition, *, verify="sha256")` | 같은 파티션 읽기 (`lake_read_rows` 와 같은 모양) |
| `lake_current_generation(root, dataset, partition)` | 이 파티션에 커밋된 generation (없으면 `None`) |
| `lake_recover(root, dataset, partition, stale_lock_after_ns)` | 재기동 후 `CURRENT` 가 도달할 수 없게 된 것 (`RecoveryReport` dict) |
| `lake_gc(root, dataset, partition, *, grace_ns, quarantine_grace_ns, now_ns, evidence_json, binding_sha256, exported_json=None)` | 이제 아무도 도달할 수 없는 generation·격리물을 지워라 (`GcReport` dict 1:1: `current·collected·retained_in_grace·retained_pinned·skipped_uncommitted·skipped_corrupt·collected_quarantine·retained_quarantine` + `pinned·pin_binding_sha256`) |
| `lake_pins(root, evidence_json)` | 이 증거 문서가 pin 하는 세대는 무엇인가 (`(lake_pins.v1 JSON, root-bound SHA-256)`) |
| `lake_gc_from_authority(root, dataset, partition, *, runtime_db, grace_ns, quarantine_grace_ns, now_ns)` | 권위 데이터베이스가 지금 pin 하는 세대만 남기고 지워라 — `runtime.sqlite` 의 쓰기 잠금 아래에서 `trial_registry`·`repro_capsules` 전량 읽기 → pin 생산 → 수거를 한 트랜잭션·한 호출로 (반환 = `lake_gc` 와 같은 dict, lease 미취득, 다른 스키마 세대 거부) |
| `record_trial(runtime_db, spec_json, *, recorded_at_ns)` | 이 `TrialSpec` 을 권위에 등록해라 (`"INSERTED"`\|`"ALREADY_RECORDED"`, 러너가 lease 를 쥐고 있으면 `RuntimeError`) |
| `record_capsule(runtime_db, capsule_json, *, recorded_at_ns)` | 이 `ReproCapsule` 을 등록된 trial 에 붙여라 (같은 반환·같은 lease 규약, 미등록 trial 은 거부) |
| `symbol_resolve(root, market, symbols, *, provider, at_ns, venue=None)` | 이 provider 심볼들은 그 시각에 어느 종목인가 (입력 순서 리스트, 각 `{symbol, status(RESOLVED\|AMBIGUOUS\|UNKNOWN), instrument_id, candidates[], reason}`) — UNKNOWN·AMBIGUOUS 는 오류가 아니라 판정이고 발급은 하지 않는다 |
| `symbol_listing_states(root, market, queries, *, provider, known_at_ns)` | 이 `(심볼, 시각)` 들은 `known_at_ns` 에 알려진 원장으로 상장 중인가·닫혔는가 (입력 순서 리스트, 각 `{symbol, at_ns, state(OPEN\|CLOSED\|CONTINUED\|ENDED_UNSTATED\|AMBIGUOUS\|UNKNOWN), instrument_id, venue, valid_from_ns, valid_to_ns, evidence{kind, source_id, source_revision, available_at_ns …}, successors[], candidates[], reason}`) — `CLOSED`·`CONTINUED` 만 원장이 닫힘을 말한 것, 사건은 `available_at`·`ingested_at` ≤ `known_at` 일 때만 센다(T4.6, 분봉 수집의 닫힌 종목) |

- `bars_schema_json(tf, *, schema_version=None)` 기본값 = `bars.v1`(14 열). `"bars.v2"` 를 주면 v1 +
  `ingested_at_ns`(Int64 NOT NULL) 15 열이다 — 두 판본은 공존하고 파티션은 커밋된 판본을 유지한다.
  쓰기(`lake_commit_bars`)는 v1 고정이고, 읽기(`lake_read_bars`)는 파일에 그 열이 있으면(= v2 파티션)
  행 dict 에 그대로 담는다(없으면 키 자체가 없다 — 0 으로 채우지 않는다).
- `rows` 의 dict 키는 `bars_schema` 14 열과 **정확히** 같다. 누락·타입 불일치(bool 포함)·미지 키·
  계약 밖 `quality`·파티션과 다른 `market`·불가능한 봉 기하는 전부 `ValueError` 이고 메시지에
  **리스트 위치**(`rows[7]: …`)가 들어간다. 기본값으로 채우지 않는다.
- 봉 기하·scale 상한은 `stock_data::bar::Bar::with_turnover` 와 `Fixed::new` 가 판정한다(재구현 없음).
- `stock_lake::LakeError` 는 `RuntimeError` 로 올라온다(`Display` 전문). 호출자가 "행이 틀렸다"와
  "lake 가 거부했다"를 종료코드로 구분할 수 있어야 한다.
- 파티션은 `stock_domain::lake::bars_partition`/`bars_partition_bucketed` 가 정한다. `buckets` 는
  버킷 **개수**이며 커밋 하나는 파티션 하나이므로 모든 행이 같은 버킷이어야 하고(아니면 위치를
  담은 거부), 읽기는 `bucket_of`(instrument_id)로 그 종목이 있는 버킷을 찾는다.
- `lake_gc` 에 **raw `pinned=[]` 탈출구는 없다**. pin 은 `evidence_json`(전체 `TrialSpec` ·
  `ReproCapsule` 스냅샷)에서 Rust 가 다시 생산하고, 권위 소유자가 준 `binding_sha256` 을
  검증한 뒤에만 I/O 가 일어난다. 증거의 출처는 운영자 파일(`lake_pins` + `lake_gc`)이거나 권위
  데이터베이스(`lake_gc_from_authority` 단일 호출)이고, 어느 쪽이든 알 수 없는 partition 은
  `{"skipped": "no_pin_entry"}` 로 보존된다 — "pin 없음"으로 읽지 않는다. 반대로 빈 pin 목록이
  **있는** partition 은 판정이다: 그 세대를 읽은 모든 trial 의 capsule 이 복원 위치·checksum 을
  들고 있다는 뜻이고(`IN-0098`), 그때만 로컬 원본이 수거 대상이 된다.
- 권위 경로가 두 호출이 아닌 이유: 증거를 돌려받아 다음 줄에서 GC 를 부르면 그 사이에 등록된
  trial 의 pin 이 스냅샷에 없다. `lake_gc_from_authority` 는 읽기·판정·삭제를 같은
  `BEGIN IMMEDIATE` 안에 두고, 같은 잠금을 쓰는 `record_trial` 은 기다렸다가 그 뒤에 커밋한다
  (`plan/OPS.md` OPS-17 — 운영자 수동 정지를 전제하지 않는다).
- `lake_gc` 의 reader-safety 바닥은 `stock_lake::DEFAULT_MIN_GRACE_NS`(60s) **고정**이고 호출자가
  낮출 수 없다 — 그 아래 `grace_ns` 는 `ValueError`. 세대 수거 조건 다섯 가지(`CURRENT` 아님 ·
  `CURRENT` 보다 오래됨 · grace 경과 · `pinned` 아님 · 가격 기준 계보가 읽지 않음 — 이관 세대와
  그 직전 세대는 `retained_lineage`)와 tombstone-then-delete 순서는 전부
  `stock_lake::compaction::gc` 소유이고, 파티션 락도 그쪽이 owner `"gc"` 로 직접 잡는다(살아 있는
  writer 가 쥐고 있으면 `RuntimeError`). 읽을 수 없는 manifest 는 나이를 알 수 없으므로 지우지
  않고 `skipped_corrupt` 로 드러난다.
- 디스크 I/O 는 `Python::detach`(GIL 해제) 안에서 한다.
- `features.v1` 행 규칙은 `stock_domain::feature_rows` 가 소유한다 — kind 별 값 열, 쓰기 쪽 품질(값 있음
  HEALTHY·DEGRADED / 없음 MISSING·UNSUPPORTED), 시각(2000~2100 ns, `available_at_ns >= ts_ns`), 한 커밋 안
  같은 키 다른 값·같은 판본 다른 kind 금지, id 의 시장 = 파티션 시장. 거부 위치는 호출자가 보낸 순서다
  (완전 동일 행을 접기 **전**에 검증한다). 값 열은 정확히 Python `float`, 또는 ±2^53 안의 정확히 `int` 만
  받는다(`bool`·`numpy` 스칼라·`Decimal` 거부). 같은 순간의 정정(잠정 → 확정)은 표현하지 못한다 — 첫
  수신이 남고, 호출자(수집 job)가 지금 generation 을 읽어 병합한 뒤 커밋한다.
- 이 함수들은 `contract_items` 합집합·conformance 대상이 아니다(`stock-lake` 는 계약 id 를 선언하지
  않는다). 대조 = `tests/unit/test_stockbot_io_lake_bindings.py`.

## 봉 적재·KR 파생 노출 (`src/bars_io.rs`, `stock_data::bars_ingest`·`stock_data::kr_derive`)

STR-25 S6: 수집 job 의 계산부. 파이썬은 원천 호출·원문 파싱(`decimal_of` → `str(Decimal)` 으로 넘긴다)·거래소
달력만 하고, 규칙은 전부 `stock-data` 다. 커널 실패는 `ValueError((종류, 메시지))` — 종류 =
`NormalizeError`·`BarConflictError`·`RuntimeError`·`InvalidOperation` — 이고 `normalize/bars.py`
`call_kernel` 이 원래 예외 클래스·메시지로 되돌린다(lake I/O 실패는 `lake_io` 와 같은 `RuntimeError`).

| 함수 | 파이썬 쪽 |
|---|---|
| `bars_ticks(instrument_id, prices, turnover=None)` | `bars_row` 의 scale·정수 틱 |
| `bars_merge(committed, fetched)` | `merge_with_committed`(반환 행 = 호출자 dict 사본, 정정은 revision 교체) |
| `bars_coverage_marker` · `bars_listed_scope` · `bars_status_marker` · `bars_coverage_of` · `bars_id_scheme_of` | 계보 표지·해석 |
| `bars_snapshot(root, market, tf, date_iso, rows, revisions, current, *, day_ts, id_scheme, coverage, statuses, extra_markers, extended=False)` | `ingest_bars.snapshot_for_commit` — 커밋된 세대를 Rust 가 직접 읽는다 |
| `bars_snapshot_commit(root, market, tf, date_iso, rows, revisions, current, *, day_ts, id_scheme, writer_id, coverage, statuses, extra_markers, extended=False)` | `ingest_bars.commit_snapshot` — 같은 계획을 세우고 그 세대를 바로 커밋한다. 파티션 행은 파이썬으로 오지 않는다(반환 = 계획 수치·계보·`partition_rows`·`commit` = `lake_commit_bars` 의 manifest 요약 또는 `None`) |
| `bars_turnover_ranking` · `bars_instruments`(`extended=`, `with_no_trade=`) · `bars_last_ts_of_other_sources` · `bars_bar_sources` | 백필 파티션 스캔(`backfill_minute_bars`·`backfill_us_daily`) |
| `bars_minute_volume(root, market, date_iso)` | 그날 종목별 분 거래량 — `regular`(`bars`, 마감 분 포함) · `pre`/`after`/`extended`(`bars_ext`) · `full_day`, 분마다 최신 revision, 모르는 쪽 = `None`(0 이 아니다), `basis` = 행 원천의 거래량 기준(`stock_data::volume_basis::day_volumes`) |
| `bars_ext_partition(market, tf, date_iso)` · `minute_session(market, hhmmss, close_hhmmss)` · `volume_basis(market, source_id)` · `effective_bar_quality(market, source_id, label, low, high, volume, turnover)` | 연장 시간 분봉 파티션 · 분봉 시작 라벨의 장(`PRE`/`REGULAR`/`AFTER`, 마감 분 = 정규장) · 원천의 거래량 기준(`EXCHANGE_PRINTS_ONLY`/`CONSOLIDATED`/`None`) · reader 가 받아들일 행 품질(US `kis-rest`·`kis_overseas_minute` = 값으로 재판정) — `stock_data::volume_basis` |
| `bars_first_ts_of_other_sources` · `bars_sources` | 일자별 JSON 원장 이관(`scripts/ops/migrate_us_ledgers.py` — 원장 이력은 다른 원천의 첫 봉 앞에만; 원가 행이 있는 달도 이관한다 — 이관 세대가 실어 나른 원가 행은 계보가 원가로 읽는다, `stock_lake::price_basis`) · `bars_sources` = 한 파티션의 원천 목록(일반 읽기) |
| `events_merge(existing, incoming, *, regress)` · `features_merge` · `immutable_events_merge` · `fundamentals_merge` (`src/merge_io.rs`) | `normalize/events.py` `merge_events` · `ingest_market_context.merge_rows`(+ `_open_commit`·`ingest_symbol_features`) · `ingest_events.merge_rows` · `ingest_fundamentals.merge_rows` — `stock_data::rows_merge`(CLEAN-4), 대조 = `rust/stock-data/tests/golden_rows_merge.rs` · `tests/unit/test_rows_merge_parity.py` |
| `bars_day_states(root, market, days, *, expected, benchmark)` · `bars_held_bars(root, market, tf, date_iso)` (`src/merge_io.rs`) | `scripts/ops/ingest_daily.py` `day_states` · `scripts/ops/backfill_krx_board.py` 파티션 판독 — 월 파티션을 Rust 가 읽는다(`golden_day_states.rs`) |
| `bars_daily_panel(root, market, start, end, *, symbols, known_at_ns)` (`src/panel_io.rs`) | `stockbot/markets/us/sources/us_lake_daily.py` — D1 구간을 알려진 시각의 최고 revision 으로 열 단위 반환(+ 세션별 종목 수·수집 표지), 월 파티션은 Rust 가 읽는다 |
| `bars_breadth_internals(root, market, sessions, *, symbols, known_at_ns, ca_log_return_limit, …)` (`src/panel_io.rs`) | `derive/us_breadth.py` — 같은 패널을 `stock_data::breadth` 누산기에 접는다(파이썬 커널과의 동일성 = `tests/unit/test_us_lake_daily.py`) |
| `bars_view_panel(root, market, start, end, *, known_at_ns, symbols)` (`src/panel_io.rs`) | `stockbot/markets/kr/sources/kr_lake_daily.py` — 종목마다 기업행위 view(`stock_analysis::price_basis`, 아는 인자로 수정 · 설명 못 하는 단절 = `cuts`)로 읽은 D1 패널. KR per-date JSON 원장(`market_ohlcv_history`)을 대체(CLEAN-5) |
| `bars_kr_breadth(root, analysis_root, sessions, *, known_at_ns, membership_date, …)` (`src/panel_io.rs`) | `derive/kr_breadth.py` — `stock_analysis::market_breadth::kr_breadth`: 보드별 내부지표(종목 자신의 cut 이 가드) · KR 전체 1세션 스냅샷 · 보드별 시총 HHI. 구 Python 경로와의 동일성 = `rust/stock-data/tests/golden_kr_breadth.rs` · `tests/unit/test_kr_breadth_lake.py` |
| `analysis_kr_reference(analysis_root, date, *, known_at_ns)` · `analysis_reference_ingest(analysis_root, staging, market)` (`src/reference_io.rs`) | KR 보드 소속(`kis_sector_master`)·시총(`krx_openapi_daily` → `kis_value_master`)을 그 날짜 기준으로 · 스테이징 참조 행 커밋(`stock-analysis ingest` 의 참조 절반) |
| `core_screen_put(analysis_root, document)` · `core_screen_get(analysis_root, market, trading_date)` · `core_screen_dates(analysis_root, market)` (`src/screen_io.rs`) | `stockbot/shared/contracts/core_screen.py` — core 스크린 = 분석 lake `core_screen` + `core_screen_rows`(거래일별 JSON 파일을 대체, CLEAN-5) |
| `kis_minute_day(records, cumulative)` | `providers/kis_minute.py` 봉 조립(KR 누적 거래대금 사슬 · 품질 = 거래대금 검사 하나, 2026-10-05 전 US 는 전부 DEGRADED) |
| `kr_highs_lows(lake_root, quotes_by_day)` · `kr_highs_lows_constants()` | `derive/kr_highs_lows.py` |
| `kr_fear_greed(committed, incoming, session_open)` · `kr_fear_greed_scores` · `kr_fear_greed_index` · `kr_fear_greed_constants()` | `derive/kr_fear_greed.py` |

대조 = `rust/stock-data/tests/golden_bars_ingest.rs`·`golden_kr_derive.rs`(파이썬 원본이 만든 fixture) ·
`tests/unit/test_bars_ingest_parity.py`(바인딩 변환·오류 클래스).

## 빌드·검증

빌드 = `cd rust/stock-py && <repo>/.venv/Scripts/python.exe -m maturin develop --release`(`.venv` 에
maturin 이 없으면 `VIRTUAL_ENV` 를 `.venv` 로 두고 PATH 의 `maturin develop --release`).
대조 = `tests/unit/test_stockcore_conformance.py`(계약) ·
`tests/unit/test_stockcore_kernel_parity.py`(커널 parity — 미설치는 skip 이 아니라 실패) ·
`tests/unit/test_stockbot_io_lake_bindings.py`(lake 경계).
`stock-domain`·`stock-data`·`stock-strategy`·`stock-lake` 를 고친 뒤에는 `maturin develop` 을 다시
돌려야 테스트가 현행을 본다.

# stockbot/strategies — 전략 선언·탐지 엔진·랭킹

**"이 종목에서 무엇이 보이는가"**(탐지)와 **"어떤 전략으로 접근하는가"**(부착·랭킹)를 소유한다.
주문도 진입 결정도 하지 않는다 — 후보와 라벨까지가 끝이다.

```
유니버스 봉 ─▶ 스카우트(경량 전수) ─▶ 타입 분류 ─▶ 라우터 ─▶ 스페셜리스트(상위 후보만)
   ─▶ **플레이북별 채점**(셋업이 선언한 축) ─▶ 랭킹·등급(A/B/C) ─▶ 2단 라벨(스캔 전략 / 유력 진입 전략) ─▶ Candidate
```

- 입력: 일/분봉 · 수급·공시·뉴스(`../markets`) · 지표·레짐(`../market_data`) · 레벨(`../structure`)
- 출력: `RankedCandidate`·`CandidateItem` · 전략 라벨 · 진입 게이트 프로파일
- 소비자: `app`(스캔) · `scenario` · `entry` · `risk` · `position` · `portfolio` · `learning` · `surface` · `analysis`

## 전략 선언·부착 (루트 13 + classify 1)

| 파일 | 진입 | 하는 일 |
|---|---|---|
| `strategy_spec.py` | `resolve_strategy` · `StrategySpec` · `resolve_horizon` · `derive_watcher_spec` | 전략 1급 선언 단위 + 레지스트리(지평 = SWING 단일) · **채점 축 선언 `score_axes`**(STR-17) |
| `matrix.py` | `resolve_row` · `resolve_entry_strategy` · `granted_playbooks` | 스캔→진입 정합 매트릭스(전략 부착 **단일 SSOT**) |
| `engine_registry.py` | `get_engine_spec` · `all_engine_names` | 어떤 엔진이 있고 무엇을 탐지하는지의 SSOT |
| `entry_gate.py` | `resolve_entry_gate` · `EntryGateProfile` | 전략별 진입 게이트 정책 |
| `labels.py` | `derive_scan_strategy` · `derive_entry_strategy_v0` | 2단 라벨 파생 |

그 밖에 `signal_contract.py`(`Signal` — 엔진 출력 공통 형상). 후보 유형 분류기 `classify/candidate_type_classifier.py` 는 소비자(구 스캔)와 함께 삭제됐다(STR-25 2026-10-04 — Rust `stock_data::screen::confluence::candidate_types` 이식).
구 스캔 랭킹·라우팅(`ranking/candidate_ranker.py`·`engine_registry.py`·`signals/route/*`·`signals/enrich/enrich_runner.py`)은 가동 진입점에서 닿지 않지만 Rust 에 같은 선정 규칙이 없어 남긴다(ARCHITECTURE §3 `strategies` → Rust Package Runtime 이관 대상).

| US 1종 | `us_scout.py` | 미장 스카우트 신호(미장 core 스크린은 2026-10-14 Rust `stock-analysis core-screen` 으로 이관 · 미장 표시 스캔 `us_scan`·장중 증거 `us_intraday`·후보 파일 `us_candidate_writer` 는 STR-25 S4 에서 삭제) |

## ranking/ — 점수 통합·랭킹 (9)

`candidate_ranker.py`(`rank`·`compute_candidate_grade`), `playbook_score.py`(`score_playbook`·`ScoreAxis`), `factor_normalize.py`, `swing_score.py`, `screeners.py`(`matches_swing_quality`·`matches_sepa_stage2` 등 검색식), `approach_router.py`(`classify_approach`), `core_screen.py`(core 편입 스크린), `quality_reversal_cohort.py`, `sector_peers.py` (투자 슬리브 분류 `investment_sleeves.py` 는 점수 작업과 함께 Rust `stock_analysis::score_formulas::sleeves` 로 이관·삭제 — `stock-analysis scores`, 2026-10-18)

### 플레이북별 채점 (STR-17, 2026-09-15)

셋업마다 "좋은 후보"의 기준이 다르다 — 돌파는 베이스 형상·돌파 레벨 유의성·거래량, 눌림은 지지
상태·되돌림 깊이·거래량 수축. 그래서 **채점 규칙은 셋업이 선언**(`StrategySpec.score_axes`)하고
**채점기는 하나**(`playbook_score.score_playbook`)다.

| playbook | 채점 축(전부 가중 1.0 등가중 `[U]`) |
|---|---|
| `SWING_BREAKOUT` | base_structure · level_strength · level_distance · rvol · trend_template · leadership · overhead_room · sector_rs |
| `SWING_PULLBACK_BUY` | support_state · level_strength · level_distance · pullback_depth · volume_dryup · trend · leadership |
| `SWING_TREND_FOLLOW` | money_surge · rvol · level_strength · level_distance · trend · leadership · sector_rs |
| `VALUE_PULLBACK_BUY` | oversold_reversion · reversal_confirm · support_state · level_strength · level_distance · rvol |
| `WYCKOFF_SPRING` | spring_shape · support_state · level_strength · level_distance · reversal_confirm · rvol |
| `EVENT_GAP_FILL` | gap_reclaim · level_strength · level_distance · rvol · *premarket_range = `absent`(생산자 부재)* |
| `EVENT_CONTINUATION` | catalyst_freshness · news_velocity · level_strength · level_distance · rvol · overhead_room |

- 산식 = available-weight 가중평균. 입력이 없는 축은 `absent_data`, 생산자 자체가 없는 축은
  `absent_producer` 로 **분모에서 빠진다**(0 점 강등 금지 — 원칙 D). 채점 가능한 축이 0 이면
  점수는 `None`(날조 금지).
- 임계·정규화 상수는 전부 기존 코드값이다: RVOL cap 10x·레벨 근접 2 ATR(`cheap_scout_runner`) ·
  confluence 인정 2 개(`ConfluenceParams`) · Connors band 5~15 · pullback band 0.90~0.95 ·
  촉매 윈도우 23,400 s. **가중치는 미검증 등가중 prior** → 재교정은 `PLAN.md` MEA-12.
- 산출은 후보 파일 `playbook_score`(0~100) + `score_breakdown`(축·가중·점수·상태)로 영속되고,
  ①랭킹 정렬키의 주축(`_selection_scores` — 공통 `context_score` 는 보조) ②등급 5 번째 축
  (`shared/quant/candidate_grade.GRADE_AXIS_PLAYBOOK_SCORE`) ③진입 확신 등급 ⑥축
  (`../entry/conviction.py` → 사이징 `grade_mult`)이 소비한다.
- US 표시 스캔(`us_scan.py`, STR-25 S4 삭제)도 같은 채점기·같은 축 어휘를 썼다.
- family 8 축 집계(`family_score_aggregator`)는 **삭제**됐다 — 전 엔진이 `family_scores={}` 를
  emit 해 KR 후보 파일의 8 축이 항상 0.0 이었고 소비자가 0 이었다. US 는 `us_scout` 의 실 percentile
  을 계속 `engine_family_scores` 로 싣는다.

## signals/ — 탐지·증거 (66)

- **route/ (3)** — `cheap_scout_runner.py`(`run_scout`), `engine_router.py`(`route`), `specialist_runner.py`(`run_all_specialists`)
- **specialists/ 패턴·모멘텀 디텍터 (38)** — vcp, cup_handle, bull_flag, bull_pennant, ascending_triangle, descending_triangle, symmetrical_triangle, rectangle_breakout, falling_wedge, price_channel, double_bottom, double_top, triple_bottom, island_bottom, rounding_bottom, head_shoulders_top, inverse_head_shoulders, wyckoff_spring, momentum, momentum_pullback, pullback, oversold, gapdown, gapup_continuation, squeeze, volume_surge, volume_dryup, crr, tail_reversion, connors_rsi, anchored_vwap, reversal_confirmation, trend_state, trend_template, htf_support, weekly_bars, swing_measurement, intraday_signals(ORB·VWAP·프리마켓 저가)
- **specialists/adapters/ (5)** — `_helpers`, `breakout_volume`, `chart_patterns`, `cohort`, `reversion`: 디텍터를 엔진 레지스트리 규약으로 감싸는 `*_engine` 어댑터
- **specialists/_util.py** — `bars_finite_valid`·`sma` 공용 헬퍼
- **enrich/ (6)** — `enrich_runner.py`(`run_enrichers`) + `flow`, `fundamentals`, `intraday`, `momentum`, `news`: 상위 후보에만 붙이는 vote 층
- **flow_signals/ (7)** — `supply_flow`(투자자 수급), `broker_flow`, `foreign_member_trend`, `credit_balance`, `short_interest`, `execution_strength`, `close_strength` (호가 OBI `order_book_imbalance` 는 Rust `stock_data::order_book` + 수집기 `quotes.v2` 깊이로 이관, STR-25 (C) 삭제)
- **fundamentals/ (2)** — `piotroski.py`(F-Score), `sue_pead.py`(어닝 서프라이즈)
- **factors/ (2)** — `rs_rating.py`(`compute_rs_ratings`), `factor_momentum.py`(재수출 셔틀 — 실체는 `../market_data/factor_momentum.py`)
- **event/ (1)** — `news_velocity.py`(`compute_news_velocity`)

## 계약·불변식

- 엔진 역할: FILTER(품질·유동성) → SCOUT(경량 전수) → SPECIALIST(상위 후보만) → REALTIME_ENTRY.
- 점수는 **전체 평균 금지** — 셋업이 선언한 축만, available-weight 로 통합(결측 축은 분모에서 제외).
- 후보 표시는 **2단 라벨**(스캔 전략 / 유력 진입 전략), 정합 SSOT 는 `matrix.py` 하나다.
- 후보는 매수 신호가 아니다 — candidate.v1 금지 필드(`action`·`buy`·`sell`·`trade_eligible`)는 `../shared/contracts/candidate_schema.py` 가 강제한다.
- 디텍터는 확정 봉만 쓴다(룩어헤드 금지). 대부분 순수 함수이고 IO 는 러너·프로바이더가 맡는다.
- 진입 게이트는 전략별로 다르다(`entry_gate.py`) — 일률 적용 금지.
- **손절 기준은 셋업이 소유한다(STR-6)**: `StrategySpec.stop_source`(KeyLevels 필드명) + `stop_structure`
  (`base_low` = 진입 앵커 아래 멀티TF confluence 존 하단 — `stop_source` 가 자기 트리거 레벨일 때의 대체 구조).
  ATR 은 **하한(widen-only)** 으로만 남고 구조를 대체하지 않는다. 해석 SSOT =
  `../scenario/trade_plan.resolve_structure_stop_floor` → `resolve_plan_stop_floor`.
  스윙 7행 전수 완전성은 `../scenario/trade_plan._validate_swing_coordinate_completeness()` 가 import-time
  에 강제한다(구조 스톱 선언 + 진입 앵커 분리 + 구조 이탈 무효화 토큰 1개 이상).
  대체 구조를 선언하는 셋업 = S04_swing_breakout · S08_event_continuation · S06_trend_follow ·
  S07_gap_fill(뒤 2개는 2026-09-15 STR-6 신규 — `stop_source="support"` 가 자기 트리거라
  기준선이 진입 앵커와 겹쳐 ATR 이 구조를 대체하던 형상을 해소).
- **전략 카탈로그 = 스윙 7행**(`STRATEGY.md` §3-2b): S04_swing_breakout · S03s_pullback_swing ·
  S06_trend_follow · S09_crr_dip_buy · S10_wyckoff_spring · S07_gap_fill · S08_event_continuation.
  단타 4행(S01 ORB · S02 VWAP_RECLAIM · S03d PULLBACK_RETEST · S05 MOMENTUM_CHASE)과 단타 검색식 2종
  (`DAY_SCALP_VOLATILITY`·`CLOSE_BET_WHIPLASH`)은 STR-3(2026-09-15)으로 **삭제**됐다. 검색식은 13종.
  `signals/enrich/intraday.py` 의 분봉 태그(`INTRADAY_ORB_*`·`INTRADAY_VWAP_RECLAIM`·
  `INTRADAY_ABOVE_VWAP`)는 **진입권한을 부여하지 않는** 관측 태그로 남고, 구조 레벨
  (`orb_*`·`vwap`·`intraday_swing_low`·`premarket_low`) 생산만 계속한다.

## 상태 파일 (`../shared/paths.py`)

후보 `candidates_dir()` · 미장 루트 `../shared/us_paths.py` · 미장 장중 증거 `us_intraday_evidence_log_path()` · 스크린 `core_screen_dir()`·`core_screen_deep_dir()` · 리젝트·팩터 `reject_records_dir()`·`factor_snapshots_dir()`

## 테스트

`tests/unit/` — 디텍터별 `test_<detector>_specialist.py`(예: `test_vcp_specialist.py`), `test_matrix.py`, `test_engine_registry.py`, `test_ranking_honesty.py`, `test_playbook_score.py`, `test_screeners.py`, `test_approach_router.py`, `test_entry_gate_profile.py`, `test_strategy_spec.py`, `test_us_scan.py`, `test_us_scout.py`, `test_kr_strategy_e2e_matrix.py`

## 알려진 한계

- `signals/specialists/adapters/*` 의 확인된 직접 소비자는 테스트와 `position` 뿐이다(러너는 `engine_registry` 경유라 역-import 로 드러나지 않는다).
- `ranking/` 의 `factor_normalize`·`swing_score`·`quality_reversal_cohort` 는 확인된 소비자가 테스트뿐이다(러너 경유 여부 `미확인`).
- 플레이북 채점 축의 **가중치는 전부 1.0 등가중 미검증 prior**다(`[U]`). 축 선택은 STRATEGY §3-2b
  셋업 성격 + 실재 생산자로 골랐고, 어느 축이 실제 edge 를 갖는지는 forward 측정 전이다(MEA-12).
- `sector_rs` 축은 KR 에서 provider 상태에 따라 비어 있을 수 있다(`STRATEGY.md` §9 섹터 RS =
  MISSING / PLAN DAT-2). 그때는 `absent_data` 로 빠지고 벌점이 되지 않는다.

## 관련 문서

`../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`

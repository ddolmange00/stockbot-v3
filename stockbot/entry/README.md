# stockbot/entry — 진입 판정

시나리오 큐에 올라온 후보를 **활성화 → 감시 → 확인 → 등급 → 밴드/사다리 → 결정**으로 좁혀 `EntryDecision` 한 건을 만든다.
입력 = 시나리오 + 가격 틱 + 활성화 컨텍스트 · 출력 = `EntryDecision`(+ 사이징 바인딩) → `stockbot/risk` 판정 뒤 `stockbot/execution`.

## 1. 활성화 (`activation/`)

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `activation/models.py` | `ActivationState`·`ActivationContext`·`ActivationResult`·`ActivationCondition` | entry 내부·`app.runtime` |
| `activation/activation_engine.py` | `ActivationEngine` | `app.runtime.observe_loop`·`order_loop` |
| `activation/conditions.py` | 8개 비-RVOL 조건(`SpreadOk`·`VwapControl`·`SectorAlignment`·`LevelRespect`·`OrbHold`·`PreRangeHold`·`CatalystConfirm`) + `build_default_conditions()` | engine |
| `activation/rvol_band.py` | `RvolBandClassifier`·`RvolBandParams` | engine·`watch` |
| `activation/activation_policy.py` | `ActivationPolicy`·`baseline_conditions()`·`merge_activation_conditions()` | `stockbot.strategies` |
| `activation/defaults.py` | 기본 임계 상수 | engine |

## 2. 감시·확인 (`watch/`)

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `watch/watcher.py` | `Watcher`(후보+`PriceSnapshot` → `WatchResult`)·`resolve_chase_cap_pct()`·`atr_normalized_cap()` | `app.runtime` 양 루프 |
| `watch/models.py` | `WatchResult`·`Archetype` | entry·scenario·app |
| `watch/entry_confirm.py` | `evaluate_entry_confirm()`·`EntryConfirmParams`·`ViResumeTracker` | `observe_loop`·`order_loop` |
| `watch/engine_lens.py` | `lenses_for()`·`lens_labels()` | 표면 표시용 |

## 3. 밴드·사다리·등급

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `band_advance.py` | `decide_band_advance()`·`evaluate_setup_phase_guard()`·`resolve_entry_zone()` | `scenario` |
| `entry_band.py` | `EntryBand`·`resolve_leg_band()`·`size_bands_worst_case_1r()`·`rescale_qty_for_scenario_leg()` | `scenario`·`app` |
| `tranche_plan.py` | `build_tranche_plan()`·`TranchePlan`·`solve_ladder_base()`·`plan_reap_targets()` | `scenario`·`app` |
| `loose_entry.py` | `decide_loose_entry()`·`build_entry_geometry()`·`build_loose_tranche_plan()` | `app.runtime` |
| `retest.py` | `break_observed()`·`retest_confirmed()`·`break_failed()` | `app`·`scenario` |
| `wait_better.py` | `evaluate_wait_better()`·`policy_for_family()` | entry·strategies·scenario |
| `wait_features.py` | `build_wait_features()`·`ideal_entry_level()` | `app.runtime` |
| `conviction.py` | `grade_entry()`(**6축** → A/B/C + 리스크 배수) | app·analysis·learning |
| `us_entry_band.py` | US 밴드 상태기계 — `decide_band_advance()`·`evaluate_wait_better()`·`UsBandTransitionRecord` | `app.us_shadow_runner`·`execution` |

## 4. 결정·조립

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `entry_decider.py` | `EntryDecider`(활성화+트리거+`RiskResult`+사이징 → `EntryDecision`)·`decide_external_context_entry()`·`evaluate_exit_with_external_context()` | `app.runtime` 양 루프 |
| `assembly/position_factory.py` | `build_position()`(체결 → `Position`) | `order_loop` |
| `assembly/signals_assembler.py` | `assemble_signals()` | `app.runtime` |

## 5. 계약·불변식

- **주문 능력 0**: 이 패키지는 브로커 클라이언트를 만들지도 부르지도 않는다. 발주는 `stockbot/execution` 한 곳.
- **리스크 초크포인트 우선**: `EntryDecider` 는 이미 판정된 `RiskResult` 를 입력으로 받는다. hard block 을 자체 판단으로 우회하지 않는다.
- **순수 판정 층**: `band_advance`·`entry_band`·`tranche_plan`·`wait_better`·`retest`·`us_entry_band` 는 I/O 없는 순수 함수(docstring `pure / trade-inert`).
- **경로 비의존**: `stockbot.shared.paths` 를 import 하지 않는다 — 파일 경로는 전부 호출자(`app`)가 주입한다.
- **US 규약**: 미장 전용 판정은 `us_*` 접두 모듈에 두고 KR 모듈과 섞지 않는다(`us_entry_band.py`).
- `EntryDecision.action` = ENTER_NOW / ENTER_SMALL / ENTER_LIMIT_PULLBACK / WATCH_TRIGGER / QUEUE_PULLBACK / REJECT / BLOCK.
- **스타터 라벨(STR-4)**: `ENTER_SMALL` = 계획 1R 의 1/3 만 담그는 스타터 트랜치(`STRATEGY.md` §5-2 leg 0).
  판정 입력은 사이저가 찍은 `SizingResult.capped_by == entry_decider.STARTER_CAPPED_BY`("loose_first_tranche")
  단일 각인이며 `EntryDecider` 가 그 각인 + `TriggerIntent.IMMEDIATE` 일 때만 이 액션을 낸다. 수량·가격·
  리스크는 `ENTER_NOW` 와 동일 경로(라벨만 구분 — 원장에서 스타터와 전량 진입을 분리 집계하기 위함).
  생산자 = `loose_entry.apply_loose_entry` + `build_loose_tranche_plan`(1차 = `first_tranche_fraction` 1/3).
- **확신 등급 6축(STR-17, 2026-09-15)**: `grade_entry` 는 ①confluence ②rvol 밴드 ③종목 추세
  ④확장도 ⑤섹터 + ⑥**플레이북 점수**(후보 파일 `playbook_score` ≥
  `shared/quant/candidate_grade.playbook_score_cut()`)를 더한다. ⑥축이 여기 있는 이유는 플레이북
  점수가 사이징에 닿는 경로를 **등급 하나**로 묶기 위해서다(등급 → `risk_multiplier` →
  `final_size_multiplier` 의 `grade_mult`). 별도 곱수로 또 태우면 같은 사실이 이중 계상된다.
  점수 결측(구파일·채점 불가)은 0 점이지 벌점이 아니다.

## 6. 상태 파일·원장

자체 영속이 없다. 관련 원장은 호출자가 `stockbot/shared/paths.py` 로 해석해 쓴다 —
`band_transition_log_path()`(밴드 전이) · `entry_deny_log_path()`(armed-but-denied) · `gate_funnel_log_path()`(게이트 유지율) · `watch_marks_path()` · `scenario_queue_path()`.

## 7. 테스트

`tests/unit/` — `test_activation_engine.py`·`test_activation_conditions.py`·`test_activation_policy.py`·`test_watcher.py`·`test_entry_confirm.py`·`test_entry_decider.py`·`test_entry_band.py`·`test_band_advance.py`·`test_tranche_plan.py`·`test_loose_entry.py`·`test_retest.py`·`test_wait_better.py`·`test_wait_features.py`·`test_conviction.py`·`test_entry_authority_firewall.py`.

## 8. 알려진 한계 (코드 주석에서 확인된 것만)

- `conviction.py` sideways floor 값은 **미검증** prior.
- 확신 등급 ⑥축의 컷(플레이북 점수 50.0)은 기존 4 축 등급 B 컷 비율(2/4)에서 옮긴 값이고
  forward 검증 전이다(`[U]` · `PLAN.md` MEA-12).
- `activation_engine.py:26` — RVOL 측정 불가 시의 hard-block 여부는 "결손 = 미확인"으로 남아 있다.
- `retest.py:94` — 레벨·저가·종가가 None/비유한/≤0 이면 확인을 **False**(보수) 로 떨어뜨린다.

관련 문서: `../../ARCHITECTURE.md` §1·§3 · `../../STRATEGY.md`(임계·사이징 정본) · `../../PLAN.md`.

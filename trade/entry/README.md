# trade/entry — 진입 판정

후보(candidate)를 **진입 좌표**로 바꾸고, 실시간 틱마다 "지금 쏠 것인가"를 판정한다. 주문은 하지 않는다.

```
스캔 candidate 파일 → scenario_intake → 시나리오 큐(권위 원장)
                        ↓ 매 틱
  watcher(트리거) → activation(활성화) → entry_confirm(발화 확인)
                        ↓
  conviction·entry_band·loose_entry(사이징·구간) → entry_decider
                        ↓ EntryDecision
            observe_loop(shadow) / order_loop(live)
```

## 모듈

| 파일 | 역할 | 주요 진입점 | 소비자 |
|---|---|---|---|
| `scenario_queue.py` | 시나리오 상태의 crash-only 영속 + 전이 합법성 | `ScenarioQueueStore`, `ScenarioRecord`, `is_legal_transition` | runner, observe/order_loop, surface_export/intake, shadow_approval |
| `scenario_intake.py` | candidate → 시나리오 좌표 변환·재적재 | `candidate_to_scenario`, `reintake_latest_candidate_file` | runner, observe_loop, surface_export, scan_orchestrator |
| `scenario_rescue.py` | 장중 stop 재산출로 시나리오 없는 후보 구제 | `rescue_scenarioless_candidate` | scenario_intake |
| `entry_band.py` | leg 진입 구간 + worst-case 1R 사이징 | `resolve_leg_band`, `size_bands_worst_case_1r` | scenario_intake/queue, order_loop |
| `band_advance.py` | 밴드 상태기계(IN_BAND/FORCE/ABORT) + 셋업 국면 가드 | `decide_band_advance`, `evaluate_setup_phase_guard` | scenario_queue, preentry_rescenario |
| `loose_entry.py` | "널널한 1차 진입" 결정 + 계획 사다리(tranche) 조립 | `decide_loose_entry`, `build_loose_tranche_plan` | observe_loop, order_loop, shadow_lifecycle |
| `retest.py` | 돌파 관측 → 리테스트 확인 2단 순수 판정 | `break_observed`, `retest_confirmed`, `break_failed` | scenario_queue, observe/order_loop |
| `conviction.py` | 5축 점수 → A/B/C 등급 + 리스크 배수 | `grade_entry`, `context_multipliers` | entry_decider, observe/order_loop, desk_methodology |
| `wait_better.py` | "더 좋은 자리를 기다릴까" 가중합 판정 + family별 정책 | `evaluate_wait_better`, `policy_for_family` | band_advance, scenario_queue, strategy/entry_gate |
| `wait_features.py` | wait_better 입력 틱 피처 조립 | `build_wait_features` | observe/order_loop |
| `preentry_rescenario.py` | 포지션 없는 레코드 좌표 재작성 / 붕괴 ABORT | `decide_preentry_rescenario` | scenario_queue, surface_export |
| `entry_decider.py` | (활성화+트리거+리스크+사이징) → `EntryDecision` | `EntryDecider`, `decide_external_context_entry` | observe/order_loop, shadow_lifecycle, external_context_stamp |
| `activation/models.py` | 활성화 상태·조건 인터페이스 모델 | `ActivationState`, `ActivationCondition` | activation_engine, entry_decider, observe/order_loop |
| `activation/activation_engine.py` | 워치 후보 → ACTIVATED 승격 상태 전이 | `ActivationEngine` | observe_loop |
| `activation/conditions.py` | 비-RVOL 활성화 조건 8종 | `build_default_conditions`, `ActivationParams` | observe/order_loop |
| `activation/defaults.py` | candidate_type별 기본 보강(corroboration) 매핑 | `DEFAULT_CORROBORATION_MAP` | activation_engine, observe_loop |
| `activation/rvol_band.py` | RVOL 3밴드 레짐 인지 분류기 | `RvolBandClassifier` | activation_engine, conviction, observe_loop |
| `watch/models.py` | 워치 결과 모델 + archetype | `WatchResult`, `Archetype` | watcher, loose_entry, scenario_queue, observe/order_loop |
| `watch/watcher.py` | (후보 + PriceSnapshot) → `TriggerIntent` 매퍼 | `Watcher`, `resolve_chase_cap_pct` | observe/order_loop, observe_scheduler |
| `watch/entry_confirm.py` | 발화 틱 소프트 보류 게이트(RVOL·거래대금·VI) | `evaluate_entry_confirm` | observe/order_loop, shadow_lifecycle, watcher |
| `watch/invalidation.py` | 대기 후보 thesis 붕괴 tri-state 판정 | `evaluate_invalidation`, `setup_invalidation_tokens` | observe/order_loop, shadow_lifecycle, scenario_queue |
| `watch/engine_lens.py` | engine_votes → 관찰 렌즈 라벨 | `lenses_for`, `lens_labels` | observe_loop |
| `assembly/position_factory.py` | 체결(fill) → `Position` 조립(체결가 기준 재계산) | `build_position` | order_loop |
| `assembly/signals_assembler.py` | 활성화 조건이 읽는 flat `signals` 맵 조립 | `assemble_signals` | observe/order_loop |

## 계약·불변식

- **진입 권위 = 시나리오 큐 in-process**. candidate 파일은 표시·측정용이며 매수 신호가 아니다.
- `scenario_queue`는 crash-only 영속: 합법 전이만 허용하고 불법 전이는 `ScenarioStateError`로 거부한다.
- `scenario_matcher`가 REJECTED 한 셋업은 장중 rescue 대상에서 제외된다(`scenario_rescue`).
- 지원하지 않는 셋업 projection 실패는 `UnsupportedScenarioSetup` 으로 좁혀 후보 단위 skip — 루프 전체를 죽이지 않는다.
- 이 패키지는 브로커를 부르지 않는다. `EntryDecision`까지만 만들고 제출은 `trade/execute`가 한다.
- 사이징은 worst-case 1R 예산 고정(`entry_band`) — 스톱 폭이 넓으면 수량이 줄어든다.

## 상태 파일 (`trade/shared/paths.py`)

| 함수 | 용도 |
|---|---|
| `scenario_queue_path` | 시나리오 큐 영속(읽기·쓰기) |
| `candidates_dir` | 스캔 candidate.v1 입력(읽기) |
| `intake_summary_path` | 후보→시나리오 전환 요약(쓰기) |

## 테스트

`tests/unit/` 중 `trade.entry` 를 import 하는 파일 83개 — `test_scenario_queue.py`, `test_entry_decider.py`, `test_watcher.py`, `test_activation_engine.py`, `test_invalidation.py` 계열.

## 알려진 한계

- `scenario_queue.ScenarioRecord.invalidation_fired`: 주입 `invalidation_fn` 경로에서는 발화 토큰이 `None`(미확인)으로만 남는다 — bool 만 돌려주기 때문.
- 장중 재스캔의 `bar_revision` 드리프트는 오류가 아니라 warning(`SCENARIO_FROM_EARLIER_BARS`)으로 기록된다.
- `activation`의 RVOL 결손은 "약함"이 아니라 "미확인"으로 취급된다(하드 블록 아님).

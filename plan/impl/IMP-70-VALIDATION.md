# IMP-70-VALIDATION — VALIDATION ENGINE 구현 사양

## 목적

수익이 좋아 보이는 전략을 찾는 도구가 아니라, 데이터 누설·과적합·공유자본 왜곡·체결 환상을 제거하는 검증 엔진을 만든다.

## 1. TrialSpec

모든 실행은 먼저 immutable TrialSpec으로 등록한다.

    pub struct TrialSpec {
        pub trial_id: TrialId,
        pub hypothesis_id: HypothesisId,
        pub parent_strategy_version: Option<StrategyVersion>,
        pub strategy_package: PackagePin,
        pub universe_snapshot: UniverseSnapshotId,
        pub data_generations: Vec<DatasetGenerationId>,
        pub calendar_revision: CalendarRevision,
        pub corporate_action_revision: RevisionId,
        pub feature_revision: FeatureRevision,
        pub pm_policy_version: PolicyVersion,
        pub capital_policy_version: PolicyVersion,
        pub execution_model_version: ExecutionModelVersion,
        pub cost_model_version: CostModelVersion,
        pub random_seed: Option<u64>,
        pub data_window: TimeRange,
        pub holdout_id: Option<HoldoutId>,
        pub preregistered_change_axis: String,
        pub variants_tested: u32,
    }

같은 TrialSpec hash 재실행은 새로운 독립 trial count가 아니다.

## 2. 데이터 구간 역할

최소:
- DEV: 탐색/개발
- VALIDATION: 후보 비교
- FINAL_UNTOUCHED: 승격 직전 제한 개봉

holdout usage ledger:

    HoldoutAccess {
      holdout_id,
      opened_at,
      actor,
      strategy_version,
      purpose,
      result_ref,
    }

FINAL_UNTOUCHED 본 뒤 코드/feature/PM/cost가 바뀌면 더 이상 untouched라고 부르지 않는다.

## 3. 학습 row availability

모든 row:

    feature_available_at_max
    label_window_start
    label_window_end
    label_available_at
    training_cutoff

조건:

    feature_available_at_max <= training_cutoff
    label_available_at <= training_cutoff

위반 row 학습 금지.

## 4. purge / embargo

forward horizon이 겹치는 train/test는 interval metadata 기준 purge.
embargo는 고정 %가 아니라 horizon/시장 구조에 맞춘 spec으로 version 관리.

## 5. L1 Micro

질문:
- 개별 feature/context가 forward outcome에 증분 정보가 있는가?
- 구조/전이/근거가 의도대로 계산되는가?

출력:
- n/raw n/effective n
- median
- p10/p90
- MFE/MAE
- time-to-target
- invalidation rate
- ablation delta
- data coverage

## 6. L2 Weapon

Discovery→Candidate→Scenario→Entry→PM→Exit→Outcome 전체 수명.

단순 scanner hit rate로 통과 금지.

비교:
- weapon 전체
- entry disabled
- PM variant
- cost/fill stressed
- random entry control

## 7. L3 Portfolio

같은 account snapshot과 자본을 공유.

예시 event loop:

    for event in tape {
        let intents = engine.on_event(event)?;
        let requests = capital_requests(intents)?;
        let allocation = capital_brain.allocate_batch(requests, account_snapshot)?;
        apply(allocation)?;
    }

전략 독립 equity curve 단순 합산 금지.

## 8. deterministic capital arbitration

동시 request:
- stable ordering
- account snapshot 하나
- concentration/pending exposure 반영
- one transaction commit

permutation test:
- input request 순서를 랜덤하게 바꿔도 allocation hash 동일

## 9. Replay modes

    IdealPitReplay
    DeliveryReplay
    ShadowReplay

Ideal:
- available_at 기준
- provider/network delay 제거

Delivery:
- 실제 ingest/delivery sequence

Shadow:
- scheduler/deadline/adapter shape 재현
- broker side effect 0

mode를 결과와 manifest에 각인.

## 10. Golden Decision Tape

각 step:

    market_fact_ids
      -> candidate transition
      -> scenario revision
      -> entry/pm intent
      -> capital decision
      -> order intent
      -> fill
      -> position mutation
      -> outcome

검사:
- event count
- exact causal order
- semantic fingerprint
- allowed numeric tolerance
- terminal accounting invariant

## 11. Replay hash

포함:
- event tape ids
- semantic fingerprint
- seed
- ordering rule
- engine build/ReleaseBundle
- numeric mode
- fill model
- cost model
- corporate-action revision
- calendar revision
- initial account state
- adapter capability profile
- RuntimeConfig hash

같은 replay hash인데 결과가 다르면 determinism failure.

## 12. Reproducibility capsule

    ReproCapsule {
      release_bundle_id,
      trial_spec_hash,
      package_set_hash,
      config_hash,
      dataset_generation_ids,
      universe_snapshot_id,
      calendar_revision,
      corporate_action_revision,
      fill_model_version,
      cost_model_version,
      seed,
      decision_tape_hash,
      terminal_accounting_hash,
    }

fresh temp workspace에서 capsule 하나로 재실행 가능해야 한다.

## 13. label

target-before-stop:
- bar 안 target/stop 동시 도달 -> ambiguous
- data end/delist/halt -> censored 가능
- 강제로 win/loss 만들지 않음

## 14. statistical uncertainty

raw n뿐 아니라:
- effective n
- overlapping holding
- same-symbol repeats
- sector clustering
- top trade share
- CI
- DSR
- PBO
를 같이 본다.

## 15. No-Trade memory

stable reason:
- DATA_NOT_READY
- FAMILY_MISMATCH
- ENTRY_NOT_TRIGGERED
- SAFETY_DENY
- CAPITAL_DENY
- LIQUIDITY_DENY
- EXPIRED
- COMPETING_OPPORTUNITY
- THESIS_INVALIDATED (진입 전 시나리오 무효화 — POLICY_COUNTERFACTUAL 만; 대표님 결정 2026-09-24, 끝에 추가해 기존 8종 순서 불변)

미진입도 forward outcome을 나중에 연구할 수 있게 timestamp/evidence 보존.

## 16. promotion evidence

    PromotionEvidence {
      package,
      trial_lineage,
      failed_siblings,
      untouched_result,
      realistic_shadow_result,
      stressed_shadow_result,
      fill_model_calibration,
      data_coverage,
      effective_n,
      risk_metrics,
      release_bundle_id,
    }

## 17. champion/challenger

새 버전:
- replay
- validation
- untouched
- shadow
통과 전 champion 대체 금지.

promotion 후 old champion:
- NO_NEW
- open position pin 유지

## Acceptance

- look-ahead injection test FAIL correctly
- same trial hash reproducible
- holdout ledger immutable
- purge/embargo test
- shared-capital permutation test
- disable-one-strategy branch replay
- no-trade memory populated
- full vs snapshot+tail replay 동일
- capsule fresh restore 동일 decision hash

## 금지

- current universe로 과거 backtest
- shadow 기간을 다시 OOS라고 부름
- holdout 본 뒤 같은 version 그대로 "untouched"
- independent strategy equity 합산
- terminal equity만 parity 기준으로 사용

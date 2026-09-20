# IMP-30-STRATEGY — STRATEGY PLUG-IN 구현 사양

## 목적

전략 추가가 core source 수정이 아니라 package compile/register로 끝나게 한다.
기존 primitive로 표현 가능한 전략은 Tier A package-only다.

## 1. authoring layout

    strategies/packages/S04/1.0.0/
      strategy.toml

예시:

    [identity]
    strategy_id = "S04"
    version = "1.0.0"
    family = "F02_BREAKOUT_CONTINUATION"
    discovery_axis = "STRUCTURAL"

    [data]
    primary_tf = "H1"
    context_tf = ["D1", "W1"]
    trigger_tf = ["M15", "M30"]

    [[data.required]]
    capability = "OHLCV.H1"
    max_staleness_ms = 5400000

    [[data.required]]
    capability = "STRUCTURE.ZONES"
    version = "^1"

    [entry]
    policy = "BREAKOUT_CONFIRM_V1"

    [capital]
    mode = "RISK_BASED"
    loss_definition = "STRUCTURAL_INVALIDATION"
    tranche_policy = "SWING_3_TRANCHE_V1"

    [position]
    policy = "SWING_PM_V1"

    [exit]
    policy = "STRUCTURE_FIRST_V1"

실제 policy 이름은 STRATEGY 정본과 registry에 맞춘다.

## 2. compiler pipeline

    pub fn compile(source: &str, ctx: &CompileContext)
        -> Result<CompiledPackage, CompileError>
    {
        let ast = parse_toml(source)?;
        schema_validate(&ast, ctx.schema)?;
        let resolved = resolve_refs(ast, ctx.registries)?;
        capability_check(&resolved, ctx.capabilities)?;
        type_check(&resolved, ctx.features)?;
        semantic_invariants(&resolved)?;
        let expanded = expand_defaults(resolved)?;
        let normalized = normalize_units(expanded)?;
        let frozen = freeze_versions(normalized, ctx)?;
        let fingerprint = semantic_fingerprint(&frozen)?;
        let artifact = lower_to_protobuf(&frozen)?;
        Ok(CompiledPackage { frozen, artifact, fingerprint })
    }

각 단계 에러 code를 분리한다.
ParseError 하나로 전부 뭉개지 않는다.

## 3. hidden default 금지

authoring에 default가 있더라도 Normalized IR에는 완전 전개.

    NormalizedStrategyIr {
        entry_policy_version: "1.3.0",
        pm_policy_version: "2.1.0",
        capital_policy_version: "1.0.2",
        ...
    }

runtime이 "없으면 3%" 같은 default를 다시 적용하면 안 된다.

## 4. CapitalPolicy vs CapitalRequest

Package:

    pub enum CapitalPolicy {
        RiskBased {
            loss_definition: LossDefinitionRef,
            tranche_policy: TranchePolicyRef,
            risk_budget_policy: RiskBudgetPolicyRef,
        },
        TargetWeight {
            target_weight_policy: TargetWeightPolicyRef,
            accumulation_plan: AccumulationPlanRef,
        },
    }

Runtime instance:

    pub struct CapitalRequest {
        pub scenario_revision: ScenarioRevision,
        pub requested_qty: Qty,
        pub planned_loss_at_invalidation: Money,
        pub pending_notional: Money,
        pub policy_pin: PolicyPin,
    }

정의와 실제 금액을 섞지 않는다.

## 5. registry

immutable Package와 mutable ActiveSet 분리.

    pub struct PackageRecord {
        pub package_id: PackageId,
        pub hash: Sha256,
        pub manifest: PackageManifest,
        pub artifact_path: PathBuf,
    }

    pub struct DeploymentSet {
        pub revision: u64,
        pub active: BTreeMap<StrategyId, PackageId>,
    }

activation:

    BEGIN IMMEDIATE
    assert current_revision == expected_revision
    validate all packages
    INSERT new deployment_set
    COMMIT

중간 일부만 바꾸지 않는다.

## 6. strategy lifecycle

정본 상태:
- ACTIVE: 신규 candidate/entry 허용
- NO_NEW: 신규 금지, 기존 position 계속
- RETIRED: 신규 0, 잔여 owner 0일 때 terminal

연구 상태는 별도:
- COMPILED
- VALIDATED
- SHADOW_ACTIVE
- PROMOTABLE

연구 상태와 runtime 활성상태를 한 enum으로 억지로 합치지 않아도 된다.

## 7. Scenario revision

    pub struct ScenarioRevision {
        pub scenario_id: ScenarioId,
        pub revision: u32,
        pub predecessor: Option<u32>,
        pub candidate_id: CandidateId,
        pub invalidation: NonEmptyVec<Invalidation>,
        pub evidence: Vec<EvidenceRef>,
        pub policy_refs: FrozenPolicyRefs,
    }

새 revision은 immutable.
invalidated scenario revive 금지.
새 기회는 새 candidate/discovery_epoch.

## 8. Candidate Registry

    Candidate {
      id,
      instrument_id,
      strategy_package,
      discovery_epoch,
      state,
      scenario_ref,
      horizon,
      created_at,
      terminal_reason,
    }

Candidate export JSON/Parquet는 view일 뿐 authority가 아니다.

## 9. Tier A/B/C

Tier A:
- existing FeatureSpec
- existing Policy trait
- existing Provider capability
=> strategy.toml만

Tier B:
- 새 FeatureProducer / Policy / Provider extension
=> extension crate/module 추가, core orchestrator 수정 0

예시 trait:

    pub trait FeatureProducer: Send + Sync {
        fn spec(&self) -> &'static FeatureSpec;
        fn compute(&self, input: FeatureInput<'_>)
            -> Result<FeatureDatum, FeatureError>;
    }

    pub trait PositionPolicy: Send + Sync {
        fn id(&self) -> PolicyId;
        fn reduce(
            &self,
            state: &PositionState,
            event: &PositionEvent,
            ctx: &PolicyContext,
        ) -> Result<PositionIntent, PolicyError>;
    }

Tier C:
- 새 broker semantics
- 새 execution primitive
- 새 market model
=> PlatformRevision

## 10. static reject corpus

compiler는 다음을 거부:
- unknown TF
- unknown feature
- unit mismatch
- missing required capability
- cyclic policy refs
- unresolved ref
- negative tranche
- risk-based인데 loss definition 없음
- target-weight인데 R-only field 강제
- unsupported order type
- invalid enum
- duplicate strategy id/version with different hash

## 11. artifact

출력:
- normalized_ir.json or binary IR
- strategy.spkg.pb
- strategy.spkg.json
- manifest.json

manifest:
- source_hash
- normalized_hash
- compiler_version
- dependency versions
- feature contract versions
- runtime compatibility
- created_at
- package_hash

## Acceptance

- S04 표현
- ACCUMULATE 표현
- unseen S08 fixture
- 같은 source semantic normalization 동일 hash
- comment/key order 변화 hash 불변
- incompatible package compile fail
- ActiveSet CAS test
- rollback revision test
- existing position pin unchanged
- plugin registration order permutation invariant

## 금지

- strategy별 if/else를 Scanner Core에 추가
- KR/US 별도 strategy class 복제
- package load 실패 시 default strategy 사용
- runtime에서 unresolved string policy lookup
- active package 교체로 open position PM 자동 변경

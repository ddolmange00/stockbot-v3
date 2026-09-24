//! Stage-specific refusals. Wrappers have fixed ownership: Domain belongs to
//! semantic invariants and Kernel to type checking. Other passes must translate
//! dependency errors into their own variant to preserve diagnostic provenance.
//!
//! There is no `NotImplemented` variant: it existed while [`Stage::Lower`] was
//! unbuilt, and every stage now owns real diagnostics
//! ([`CompileError::ProtoEncode`], [`CompileError::ArtifactSerialize`],
//! [`CompileError::ArtifactHashMismatch`],
//! [`CompileError::SourceProjectionMismatch`]). Keeping a placeholder that no
//! pass can return would let a future stage ship as a stub and still typecheck.

use thiserror::Error;

/// Canonical compiler order, all eleven stages implemented.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Stage {
    #[serde(rename = "PARSE")]
    Parse,
    #[serde(rename = "SCHEMA_VALIDATE")]
    SchemaValidate,
    #[serde(rename = "RESOLVE_REFS")]
    ResolveRefs,
    #[serde(rename = "CAPABILITY_CHECK")]
    CapabilityCheck,
    #[serde(rename = "TYPE_CHECK")]
    TypeCheck,
    #[serde(rename = "SEMANTIC_INVARIANTS")]
    SemanticInvariants,
    #[serde(rename = "EXPAND_DEFAULTS")]
    ExpandDefaults,
    #[serde(rename = "NORMALIZE_UNITS")]
    NormalizeUnits,
    #[serde(rename = "FREEZE_VERSIONS")]
    FreezeVersions,
    #[serde(rename = "FINGERPRINT")]
    Fingerprint,
    #[serde(rename = "LOWER")]
    Lower,
}

impl Stage {
    pub const ALL: [Self; 11] = [
        Self::Parse,
        Self::SchemaValidate,
        Self::ResolveRefs,
        Self::CapabilityCheck,
        Self::TypeCheck,
        Self::SemanticInvariants,
        Self::ExpandDefaults,
        Self::NormalizeUnits,
        Self::FreezeVersions,
        Self::Fingerprint,
        Self::Lower,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Parse => "PARSE",
            Self::SchemaValidate => "SCHEMA_VALIDATE",
            Self::ResolveRefs => "RESOLVE_REFS",
            Self::CapabilityCheck => "CAPABILITY_CHECK",
            Self::TypeCheck => "TYPE_CHECK",
            Self::SemanticInvariants => "SEMANTIC_INVARIANTS",
            Self::ExpandDefaults => "EXPAND_DEFAULTS",
            Self::NormalizeUnits => "NORMALIZE_UNITS",
            Self::FreezeVersions => "FREEZE_VERSIONS",
            Self::Fingerprint => "FINGERPRINT",
            Self::Lower => "LOWER",
        }
    }

    pub fn from_code(code: &str) -> Result<Self, stock_domain::error::DomainError> {
        match code {
            "PARSE" => Ok(Self::Parse),
            "SCHEMA_VALIDATE" => Ok(Self::SchemaValidate),
            "RESOLVE_REFS" => Ok(Self::ResolveRefs),
            "CAPABILITY_CHECK" => Ok(Self::CapabilityCheck),
            "TYPE_CHECK" => Ok(Self::TypeCheck),
            "SEMANTIC_INVARIANTS" => Ok(Self::SemanticInvariants),
            "EXPAND_DEFAULTS" => Ok(Self::ExpandDefaults),
            "NORMALIZE_UNITS" => Ok(Self::NormalizeUnits),
            "FREEZE_VERSIONS" => Ok(Self::FreezeVersions),
            "FINGERPRINT" => Ok(Self::Fingerprint),
            "LOWER" => Ok(Self::Lower),
            other => Err(stock_domain::error::DomainError::UnknownCode(
                other.to_owned(),
            )),
        }
    }
}

impl core::fmt::Display for Stage {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Distinct diagnostics shared by all compiler workers.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompileError {
    #[error("parse at {line}:{col}: {msg}")]
    Parse {
        line: usize,
        col: usize,
        msg: String,
    },
    #[error("source is not UTF-8")]
    SourceNotUtf8,
    #[error("missing section: {0}")]
    MissingSection(String),
    #[error("unknown key {section}.{key}")]
    UnknownKey { section: String, key: String },
    #[error("invalid enum {field}: {value}")]
    InvalidEnum { field: String, value: String },
    #[error("invalid value {section}.{field}: {value} ({constraint})")]
    InvalidValue {
        section: String,
        field: String,
        value: String,
        constraint: String,
    },
    #[error("open section has no body: {0}")]
    OpenSectionEmptyBody(String),
    #[error("{section}.{field} requires at least {min} items, got {actual}")]
    CardinalityViolation {
        section: String,
        field: String,
        min: usize,
        actual: usize,
    },
    #[error("missing required field {section}.{field}")]
    MissingRequiredField { section: String, field: String },
    #[error("open section lacks a version: {0}")]
    OpenSectionMissingVersion(String),
    #[error("unresolved {kind} policy: {reference}")]
    UnresolvedRef { kind: String, reference: String },
    #[error("cyclic policy references: {chain:?}")]
    CyclicPolicyRef { chain: Vec<String> },
    #[error("policy version missing: {reference}")]
    PolicyVersionMissing { reference: String },
    #[error("policy {reference}: expected {expected}, got {actual}")]
    PolicyKindMismatch {
        reference: String,
        expected: String,
        actual: String,
    },
    #[error("unknown capability: {0}")]
    UnknownCapability(String),
    #[error("required capability not declared: {capability}")]
    CapabilityMissingRequired { capability: String },
    #[error("forbidden capability requested: {capability}")]
    ForbiddenCapabilityRequested { capability: String },
    /// A guard expression reads a name no registered producer answers to
    /// (`STRATEGY.md:155` 미선언 capability 사용). `field` is the authoring path
    /// of the expression, `identifier` the word inside it.
    #[error("undeclared input {field}: {identifier} names no registered capability or feature")]
    UndeclaredInput { field: String, identifier: String },
    /// Reserved for a declared bound the compiler can refuse on its own.
    ///
    /// Currently **unreachable**: the only such bound the compiler used to own
    /// was `max_staleness_ms == 0`, and that refusal was removed because
    /// `strategies/schema/strategy_package.v1.json` types the field with
    /// `minimum: 0` and the schema is the frozen contract
    /// (`GPT-AUTO-CHECK-0005` P1). Every other numeric bound in
    /// `data_contract` is enforced by `SCHEMA_VALIDATE`
    /// ([`Self::InvalidValue`]). The variant stays so that a future bound with
    /// a frozen source has a stage-4 diagnostic to use.
    #[error("invalid capability bound {capability}.{field}: {reason}")]
    InvalidCapabilityBound {
        capability: String,
        field: String,
        reason: String,
    },
    #[error("capability {capability}: requested {requested}, ceiling {ceiling}")]
    AuthorityAboveCeiling {
        capability: String,
        requested: String,
        ceiling: String,
    },
    #[error("unknown timeframe: {0}")]
    UnknownTimeframe(String),
    #[error("unknown feature: {id}@{version}")]
    UnknownFeature { id: String, version: String },
    #[error("feature {feature}: expected {expected}, got {actual}")]
    FeatureKindMismatch {
        feature: String,
        expected: String,
        actual: String,
    },
    #[error("feature {feature}: expected timeframe {expected}, got {actual}")]
    FeatureTimeframeMismatch {
        feature: String,
        expected: String,
        actual: String,
    },
    #[error("feature {feature}: expected unit {expected}, got {actual}")]
    FeatureUnitMismatch {
        feature: String,
        expected: String,
        actual: String,
    },
    #[error("feature {feature}: warmup needs {needed}, available {available}")]
    WarmupUnsatisfiable {
        feature: String,
        needed: u32,
        available: u32,
    },
    #[error("at least one invalidation is required")]
    EmptyInvalidation,
    #[error("RISK_BASED requires a loss definition")]
    RiskBasedWithoutLossDefinition,
    #[error("RISK_BASED requires a tranche policy")]
    RiskBasedWithoutTranchePolicy,
    #[error("TARGET_WEIGHT cannot use R-unit field: {0}")]
    TargetWeightWithRUnitField(String),
    #[error("absent stop requires non-price invalidation")]
    StopNoneWithoutNonPriceInvalidation,
    #[error("tranche must not be negative")]
    NegativeTranche,
    #[error("scenario horizon is required")]
    MissingHorizon,
    #[error("position management owner is required")]
    MissingPmOwner,
    #[error("unsupported execution semantic: {0}")]
    UnsupportedExecutionSemantic(String),
    /// A `position_policy` / `exit_policy` body key outside the closed grammar
    /// of the policy its `policy_ref` pins ([`crate::policy_params`]).
    #[error("{section}.{key} is not a parameter of {policy}")]
    PolicyParamUnknown {
        section: String,
        policy: String,
        key: String,
    },
    /// A closed-grammar parameter, or the `policy_ref` that selects the
    /// grammar, that is not of the declared type, not in the declared range,
    /// against a cross-key rule, finer than the exact representation holds, or
    /// missing where no default can supply it — an expanded IR body, a
    /// definition's own defaults ([`crate::policy_params`]). Also a
    /// `discovery.policy_ref` whose pin no discovery rule of this build
    /// implements ([`crate::registry::policy::check_discovery_fit`]).
    #[error("invalid policy parameter {section}.{key} = {value} ({constraint})")]
    PolicyParamInvalid {
        section: String,
        key: String,
        value: String,
        constraint: String,
    },
    /// An exit policy whose `priority_order` is not its canonical branch order
    /// ([`crate::policy_params::ExitPriority::order`]).
    #[error("exit_policy.priority_order of {policy} is not its canonical order")]
    ExitPriorityMismatch {
        policy: String,
        expected: Vec<String>,
        actual: Vec<String>,
    },
    /// A position policy paired with a capital kind, a stop coordinate or an
    /// exit policy its grammar does not manage (the compatibility table of
    /// [`crate::policy_params`]), or a discovery policy paired with a discovery
    /// axis, timeframes or a scenario horizon its rule does not detect for
    /// ([`crate::registry::policy::check_discovery_fit`]). `position` names the
    /// pinned policy; `axis` is the authoring path that disagrees.
    #[error("{position} requires {axis} = {expected}, the package has {actual}")]
    PolicyIncompatible {
        position: String,
        axis: String,
        expected: String,
        actual: String,
    },
    #[error("ambiguous default expansion: {0}")]
    DefaultExpansionAmbiguous(String),
    #[error("unit mismatch for {field}: {from} to {to}")]
    UnitMismatch {
        field: String,
        from: String,
        to: String,
    },
    #[error("rescale failed for {field}: {reason}")]
    RescaleFailed {
        field: String,
        reason: stock_domain::error::DomainError,
    },
    #[error("version must be exact for {field}: {spec}")]
    AmbiguousVersionSpec { field: String, spec: String },
    #[error("engine requires {required}, available {available}")]
    EngineIncompatible { required: String, available: String },
    #[error("duplicate strategy with different hash: {strategy_id}@{version}")]
    DuplicateIdDifferentHash {
        strategy_id: String,
        version: String,
    },
    #[error("ABI field missing: {0}")]
    AbiFieldMissing(String),
    #[error(transparent)]
    Domain(#[from] stock_domain::error::DomainError),
    #[error(transparent)]
    Kernel(#[from] stock_data::error::KernelError),
    /// `prost` refused to encode `strategy.spkg.pb`.
    #[error("protobuf encoding failed: {0}")]
    ProtoEncode(String),
    /// An artifact could not be produced in, or read back from, its declared
    /// format: `serde_json` for the three JSON artifacts, `prost` decoding for
    /// `strategy.spkg.pb`, and a decoded package missing a message the
    /// verification needs (proto3 has no required fields).
    #[error("artifact {artifact} could not be serialized: {reason}")]
    ArtifactSerialize { artifact: String, reason: String },
    /// A loaded artifact's stored identity disagrees with the value recomputed
    /// from the artifact's own content. This is **transport integrity**: it
    /// catches a corrupted or half-updated `strategy.spkg.pb`, and nothing
    /// more, because every input it reads is carried by the artifact being
    /// checked ([`crate::lower::decode_spkg`]).
    #[error("artifact field {field} does not match the value recomputed from the artifact")]
    ArtifactHashMismatch { field: String },
    /// The artifact's executable body is not what recompiling the
    /// `canonical_source` it carries produces, under the caller's registries
    /// and versions.
    ///
    /// This is the refusal a resealed artifact earns: a writer who edits a
    /// runtime field and recomputes `ir_hash` satisfies every self-carried
    /// digest ([`Self::ArtifactHashMismatch`] passes) but cannot make the
    /// compiler produce that body from that source (`GPT-AUTO-CHECK-0008`).
    /// `field` names the first projected value that disagreed, so
    /// `dependency_versions` points at an incompatible registry/engine while
    /// `ir_hash` points at the body itself.
    #[error("artifact field {field} is not what recompiling its canonical_source produces")]
    SourceProjectionMismatch { field: String },
}

impl CompileError {
    /// Exactly one owning stage for every diagnostic; no catch-all arm.
    pub const fn stage(&self) -> Stage {
        match self {
            Self::Parse { .. } => Stage::Parse,
            Self::SourceNotUtf8 => Stage::Parse,
            Self::MissingSection(_) => Stage::SchemaValidate,
            Self::UnknownKey { .. } => Stage::SchemaValidate,
            Self::InvalidEnum { .. } => Stage::SchemaValidate,
            Self::InvalidValue { .. } => Stage::SchemaValidate,
            Self::OpenSectionEmptyBody(_) => Stage::SchemaValidate,
            Self::CardinalityViolation { .. } => Stage::SchemaValidate,
            Self::MissingRequiredField { .. } => Stage::SchemaValidate,
            Self::OpenSectionMissingVersion(_) => Stage::SchemaValidate,
            Self::UnresolvedRef { .. } => Stage::ResolveRefs,
            Self::CyclicPolicyRef { .. } => Stage::ResolveRefs,
            Self::PolicyVersionMissing { .. } => Stage::ResolveRefs,
            Self::PolicyKindMismatch { .. } => Stage::ResolveRefs,
            Self::UnknownCapability(_) => Stage::CapabilityCheck,
            Self::CapabilityMissingRequired { .. } => Stage::CapabilityCheck,
            Self::ForbiddenCapabilityRequested { .. } => Stage::CapabilityCheck,
            Self::UndeclaredInput { .. } => Stage::CapabilityCheck,
            Self::InvalidCapabilityBound { .. } => Stage::CapabilityCheck,
            Self::AuthorityAboveCeiling { .. } => Stage::CapabilityCheck,
            Self::UnknownTimeframe(_) => Stage::CapabilityCheck,
            Self::UnknownFeature { .. } => Stage::TypeCheck,
            Self::FeatureKindMismatch { .. } => Stage::TypeCheck,
            Self::FeatureTimeframeMismatch { .. } => Stage::TypeCheck,
            Self::FeatureUnitMismatch { .. } => Stage::TypeCheck,
            Self::WarmupUnsatisfiable { .. } => Stage::TypeCheck,
            Self::EmptyInvalidation => Stage::SemanticInvariants,
            Self::RiskBasedWithoutLossDefinition => Stage::SemanticInvariants,
            Self::RiskBasedWithoutTranchePolicy => Stage::SemanticInvariants,
            Self::TargetWeightWithRUnitField(_) => Stage::SemanticInvariants,
            Self::StopNoneWithoutNonPriceInvalidation => Stage::SemanticInvariants,
            Self::NegativeTranche => Stage::SemanticInvariants,
            Self::MissingHorizon => Stage::SemanticInvariants,
            Self::MissingPmOwner => Stage::SemanticInvariants,
            Self::UnsupportedExecutionSemantic(_) => Stage::SemanticInvariants,
            Self::PolicyParamUnknown { .. } => Stage::SemanticInvariants,
            Self::PolicyParamInvalid { .. } => Stage::SemanticInvariants,
            Self::ExitPriorityMismatch { .. } => Stage::SemanticInvariants,
            Self::PolicyIncompatible { .. } => Stage::SemanticInvariants,
            Self::DefaultExpansionAmbiguous(_) => Stage::ExpandDefaults,
            Self::UnitMismatch { .. } => Stage::NormalizeUnits,
            Self::RescaleFailed { .. } => Stage::NormalizeUnits,
            Self::AmbiguousVersionSpec { .. } => Stage::FreezeVersions,
            Self::EngineIncompatible { .. } => Stage::FreezeVersions,
            Self::DuplicateIdDifferentHash { .. } => Stage::FreezeVersions,
            Self::AbiFieldMissing(_) => Stage::Fingerprint,
            Self::Domain(_) => Stage::SemanticInvariants,
            Self::Kernel(_) => Stage::TypeCheck,
            Self::ProtoEncode(_) => Stage::Lower,
            Self::ArtifactSerialize { .. } => Stage::Lower,
            Self::ArtifactHashMismatch { .. } => Stage::Lower,
            Self::SourceProjectionMismatch { .. } => Stage::Lower,
        }
    }

    /// Stable diagnostic code, distinct from the owning stage's code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Parse { .. } => "PARSE",
            Self::SourceNotUtf8 => "SOURCE_NOT_UTF8",
            Self::MissingSection(_) => "MISSING_SECTION",
            Self::UnknownKey { .. } => "UNKNOWN_KEY",
            Self::InvalidEnum { .. } => "INVALID_ENUM",
            Self::InvalidValue { .. } => "INVALID_VALUE",
            Self::OpenSectionEmptyBody(_) => "OPEN_SECTION_EMPTY_BODY",
            Self::CardinalityViolation { .. } => "CARDINALITY_VIOLATION",
            Self::MissingRequiredField { .. } => "MISSING_REQUIRED_FIELD",
            Self::OpenSectionMissingVersion(_) => "OPEN_SECTION_MISSING_VERSION",
            Self::UnresolvedRef { .. } => "UNRESOLVED_REF",
            Self::CyclicPolicyRef { .. } => "CYCLIC_POLICY_REF",
            Self::PolicyVersionMissing { .. } => "POLICY_VERSION_MISSING",
            Self::PolicyKindMismatch { .. } => "POLICY_KIND_MISMATCH",
            Self::UnknownCapability(_) => "UNKNOWN_CAPABILITY",
            Self::CapabilityMissingRequired { .. } => "CAPABILITY_MISSING_REQUIRED",
            Self::ForbiddenCapabilityRequested { .. } => "FORBIDDEN_CAPABILITY_REQUESTED",
            Self::UndeclaredInput { .. } => "UNDECLARED_INPUT",
            Self::InvalidCapabilityBound { .. } => "INVALID_CAPABILITY_BOUND",
            Self::AuthorityAboveCeiling { .. } => "AUTHORITY_ABOVE_CEILING",
            Self::UnknownTimeframe(_) => "UNKNOWN_TIMEFRAME",
            Self::UnknownFeature { .. } => "UNKNOWN_FEATURE",
            Self::FeatureKindMismatch { .. } => "FEATURE_KIND_MISMATCH",
            Self::FeatureTimeframeMismatch { .. } => "FEATURE_TIMEFRAME_MISMATCH",
            Self::FeatureUnitMismatch { .. } => "FEATURE_UNIT_MISMATCH",
            Self::WarmupUnsatisfiable { .. } => "WARMUP_UNSATISFIABLE",
            Self::EmptyInvalidation => "EMPTY_INVALIDATION",
            Self::RiskBasedWithoutLossDefinition => "RISK_BASED_WITHOUT_LOSS_DEFINITION",
            Self::RiskBasedWithoutTranchePolicy => "RISK_BASED_WITHOUT_TRANCHE_POLICY",
            Self::TargetWeightWithRUnitField(_) => "TARGET_WEIGHT_WITH_R_UNIT_FIELD",
            Self::StopNoneWithoutNonPriceInvalidation => "STOP_NONE_WITHOUT_NON_PRICE_INVALIDATION",
            Self::NegativeTranche => "NEGATIVE_TRANCHE",
            Self::MissingHorizon => "MISSING_HORIZON",
            Self::MissingPmOwner => "MISSING_PM_OWNER",
            Self::UnsupportedExecutionSemantic(_) => "UNSUPPORTED_EXECUTION_SEMANTIC",
            Self::PolicyParamUnknown { .. } => "POLICY_PARAM_UNKNOWN",
            Self::PolicyParamInvalid { .. } => "POLICY_PARAM_INVALID",
            Self::ExitPriorityMismatch { .. } => "EXIT_PRIORITY_MISMATCH",
            Self::PolicyIncompatible { .. } => "POLICY_INCOMPATIBLE",
            Self::DefaultExpansionAmbiguous(_) => "DEFAULT_EXPANSION_AMBIGUOUS",
            Self::UnitMismatch { .. } => "UNIT_MISMATCH",
            Self::RescaleFailed { .. } => "RESCALE_FAILED",
            Self::AmbiguousVersionSpec { .. } => "AMBIGUOUS_VERSION_SPEC",
            Self::EngineIncompatible { .. } => "ENGINE_INCOMPATIBLE",
            Self::DuplicateIdDifferentHash { .. } => "DUPLICATE_ID_DIFFERENT_HASH",
            Self::AbiFieldMissing(_) => "ABI_FIELD_MISSING",
            Self::Domain(_) => "DOMAIN",
            Self::Kernel(_) => "KERNEL",
            Self::ProtoEncode(_) => "PROTO_ENCODE",
            Self::ArtifactSerialize { .. } => "ARTIFACT_SERIALIZE",
            Self::ArtifactHashMismatch { .. } => "ARTIFACT_HASH_MISMATCH",
            Self::SourceProjectionMismatch { .. } => "SOURCE_PROJECTION_MISMATCH",
        }
    }
}

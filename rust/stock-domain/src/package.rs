//! Strategy package contract (`STRATEGY.md` §3-5, `IN-0011.md` §5).
//!
//! Layer 1 of the package pipeline only: the authoring source is carried here as
//! raw TOML section text plus identity, and the *normalization + hash* rules that
//! make a package addressable. Parsing into a normalized IR, capability checks
//! and lowering to `strategy.spkg.pb` are the compiler's job (S8 C) and are
//! deliberately absent.

use sha2::{Digest, Sha256};
use toml::{Table, Value};

use crate::error::DomainError;

/// `strategy_id` + `version` of one package.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct PackageIdentity {
    /// Stable strategy id, e.g. `S04_SWING_BREAKOUT`.
    pub strategy_id: String,
    /// Package version.
    pub version: String,
}

/// The ten declared sections of `strategy.toml`.
///
/// At this layer each section is the **raw TOML table text** exactly as authored.
/// Nothing is expanded, inherited or defaulted yet — doing that here would hide
/// values the compiler is required to print in full.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct StrategyPackageV1 {
    /// `[identity]`.
    pub identity: PackageIdentity,
    /// `[data_contract]` — capability manifest source text.
    pub data_contract: String,
    /// `[discovery]`.
    pub discovery: String,
    /// `[scenario]`.
    pub scenario: String,
    /// `[entry]`.
    pub entry: String,
    /// `[capital_policy]` — sizing *references* only.
    ///
    /// A package cannot name a loss amount: that depends on entry price,
    /// invalidation geometry, quantity and account state, so it exists only per
    /// scenario instance as [`crate::capital::CapitalRequest`].
    pub capital_policy: String,
    /// `[position_policy]`.
    pub position_policy: String,
    /// `[exit_policy]`.
    pub exit_policy: String,
    /// `[execution_requirements]`.
    pub execution_requirements: String,
    /// `[validation_contract]`.
    pub validation_contract: String,
}

/// `manifest.json` emitted next to a compiled package.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct PackageManifest {
    /// Content address of the package.
    pub package_id: String,
    /// Strategy id.
    pub strategy_id: String,
    /// Package version.
    pub version: String,
    /// Compiler that produced the artifact.
    pub compiler_version: String,
    /// Hash of the normalized authoring source.
    pub source_hash: String,
    /// Hash of the resolved configuration.
    pub config_hash: String,
    /// Feature contract revision the package was compiled against.
    pub feature_revision: String,
    /// Engine compatibility token.
    pub engine_compatibility: String,
    /// Creation time (ns since unix epoch).
    pub created_at_ns: i64,
}

/// What a position is pinned to at entry time.
///
/// Deploying a new package never mutates an open position: the position keeps
/// this pin until an explicit migration event is recorded.
///
/// `STRATEGY.md:150` also fixes exactly one `management_owner_strategy` per
/// lot/tranche, attributed to `originating_scenario_id/revision`. Without the
/// owner on the pin, "two position managers editing the same lot" is only
/// prevented by convention; with it, a lot that has no single owner cannot be
/// constructed or deserialized.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "PositionPinWire")]
pub struct PositionPin {
    /// Package id at entry.
    pub strategy_package_id: String,
    /// Package hash at entry.
    pub package_hash: String,
    /// Package version at entry.
    pub package_version: String,
    /// Scenario that produced the entry.
    pub scenario_id: String,
    /// Immutable scenario revision at entry.
    pub scenario_revision: u32,
    /// Position-management policy version at entry.
    pub position_policy_version: String,
    /// Entry decision id.
    pub entry_decision_id: String,
    /// The single strategy allowed to manage this lot. Other strategies may only
    /// emit `ADVISORY_INTENT`.
    pub management_owner_strategy: String,
}

/// Untrusted shape of [`PositionPin`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionPinWire {
    strategy_package_id: String,
    package_hash: String,
    package_version: String,
    scenario_id: String,
    scenario_revision: u32,
    position_policy_version: String,
    entry_decision_id: String,
    management_owner_strategy: String,
}

impl TryFrom<PositionPinWire> for PositionPin {
    type Error = DomainError;

    fn try_from(wire: PositionPinWire) -> Result<Self, Self::Error> {
        PositionPin::new(
            wire.strategy_package_id,
            wire.package_hash,
            wire.package_version,
            wire.scenario_id,
            wire.scenario_revision,
            wire.position_policy_version,
            wire.entry_decision_id,
            wire.management_owner_strategy,
        )
    }
}

impl PositionPin {
    /// Builds a pin, requiring a named management owner.
    ///
    /// The eight parameters are the pin's own fields; it exists precisely to
    /// carry them verbatim into the position ledger.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        strategy_package_id: String,
        package_hash: String,
        package_version: String,
        scenario_id: String,
        scenario_revision: u32,
        position_policy_version: String,
        entry_decision_id: String,
        management_owner_strategy: String,
    ) -> Result<PositionPin, DomainError> {
        if management_owner_strategy.trim().is_empty() {
            return Err(DomainError::MissingField(
                "position_pin.management_owner_strategy".to_string(),
            ));
        }
        Ok(PositionPin {
            strategy_package_id,
            package_hash,
            package_version,
            scenario_id,
            scenario_revision,
            position_policy_version,
            entry_decision_id,
            management_owner_strategy,
        })
    }

    /// Scenario revision the lot is attributed to.
    pub const fn originating_scenario_revision(&self) -> u32 {
        self.scenario_revision
    }
}

/// Identifies the exact normalization rule, including the serializer whose
/// output becomes the hash input.
///
/// Upgrading the `toml` crate can change spacing or quoting, which would change
/// every package hash. That is only safe if the change is visible, so the
/// version is pinned exactly in `rust/Cargo.toml` and named here.
pub const NORMALIZER_VERSION: &str = "toml-1.1.6/sorted-keys/v1";

/// Appends `<byte length>:<value>` — the framing that keeps a value containing
/// a separator from impersonating the next field.
pub(crate) fn framed(buf: &mut String, value: &str) {
    buf.push_str(&value.len().to_string());
    buf.push(':');
    buf.push_str(value);
}

/// Canonicalizes authoring TOML: normalize line endings, parse, sort every
/// table key, re-serialize.
///
/// Comments, whitespace, key order and CRLF/LF checkouts are authoring
/// conveniences and must not change a package's identity. Array order *is*
/// preserved because it is semantically meaningful (tranche ladders, retest
/// sequences).
pub fn normalize_source(toml_text: &str) -> Result<String, DomainError> {
    // Before parsing, so CRLF inside multi-line `"""` values is normalized too;
    // TOML keeps those bytes verbatim, so a Windows checkout would otherwise
    // hash differently from a Linux one.
    let unified = toml_text.replace("\r\n", "\n");
    // `Table` (document), not `Value` — `Value::from_str` parses a bare value
    // expression and would reject a whole strategy.toml.
    let parsed: Table = toml::from_str(&unified)
        .map_err(|err: toml::de::Error| DomainError::Toml(err.to_string()))?;
    let canonical = canonicalize_table(parsed);
    toml::to_string(&canonical).map_err(|err| DomainError::Toml(err.to_string()))
}

fn canonicalize_table(table: Table) -> Table {
    let mut entries: Vec<(String, Value)> = table.into_iter().collect();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut sorted = Table::new();
    for (key, item) in entries {
        sorted.insert(key, canonicalize_value(item));
    }
    sorted
}

fn canonicalize_value(value: Value) -> Value {
    match value {
        Value::Table(table) => Value::Table(canonicalize_table(table)),
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_value).collect()),
        other => other,
    }
}

/// Lower-case sha256 hex over:
///
/// ```text
/// "normalizer=<NORMALIZER_VERSION>\n"
/// "source=<len>:<normalized_source>\n"
/// "dep=<len>:<name>=<len>:<version>\n"   sorted by (name, version)
/// "compiler=<len>:<compiler_version>"    (no trailing newline)
/// ```
///
/// Every variable value is length-prefixed so a dependency named
/// `"a=1\ndep=b"` cannot forge a second dependency. The normalizer version
/// leads the input because the same source normalized by a different serializer
/// is a different artifact. Dependency versions are part of the identity
/// because the same source compiled against a different engine is a different
/// experiment.
pub fn package_hash(
    normalized_source: &str,
    dependency_versions: &[(String, String)],
    compiler_version: &str,
) -> String {
    let mut deps: Vec<&(String, String)> = dependency_versions.iter().collect();
    deps.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

    let mut buf = String::new();
    buf.push_str("normalizer=");
    buf.push_str(NORMALIZER_VERSION);
    buf.push('\n');
    buf.push_str("source=");
    framed(&mut buf, normalized_source);
    buf.push('\n');
    for (name, version) in deps {
        buf.push_str("dep=");
        framed(&mut buf, name);
        buf.push('=');
        framed(&mut buf, version);
        buf.push('\n');
    }
    buf.push_str("compiler=");
    framed(&mut buf, compiler_version);
    hex::encode(Sha256::digest(buf.as_bytes()))
}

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

/// Names of the eight [`PositionPin`] axes, in declaration order.
///
/// The order is the one [`PositionPin::differences`] reports and the one
/// `strategies/schema/strategy_package.v1.json` `$defs.position_pin` lists, so
/// a refusal, a wire document and this array all name the same axis by the same
/// word. The storage-column spelling of the same eight axes is
/// [`crate::sqlite::OPEN_POSITION_PIN_COLUMNS`] (`scenario_id/revision` are
/// `originating_*` there).
pub const POSITION_PIN_FIELDS: [&str; 8] = [
    "strategy_package_id",
    "package_hash",
    "package_version",
    "scenario_id",
    "scenario_revision",
    "position_policy_version",
    "entry_decision_id",
    "management_owner_strategy",
];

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
///
/// # Canonical value
///
/// The fields are private and [`PositionPin::new`] is the only way to build
/// one — including from serde, which routes through it. Netting, fill
/// attribution and the lot book carry this pin verbatim into persistent lot
/// provenance (`IMP-40` §9/§14: the provenance is immutable), so a pin with a
/// blank policy version or a package hash that is not a content address would
/// become an unfixable ledger fact. A public field would also mean a struct
/// literal outside this crate, which is a pin a caller chose rather than one a
/// package produced (`GPT-AUTO-CHECK-8c-0006` P1-3).
///
/// ```compile_fail,E0451
/// # use stock_domain::package::PositionPin;
/// // No literal: every field is private outside the crate.
/// let forged = PositionPin {
///     scenario_revision: 1,
///     ..todo!()
/// };
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "PositionPinWire")]
pub struct PositionPin {
    /// Package id at entry.
    strategy_package_id: String,
    /// Package hash at entry.
    package_hash: String,
    /// Package version at entry.
    package_version: String,
    /// Scenario that produced the entry.
    scenario_id: String,
    /// Immutable scenario revision at entry.
    scenario_revision: u32,
    /// Position-management policy version at entry.
    position_policy_version: String,
    /// Entry decision id.
    entry_decision_id: String,
    /// The single strategy allowed to manage this lot. Other strategies may only
    /// emit `ADVISORY_INTENT`.
    management_owner_strategy: String,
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

/// 64 lower-case hex characters — the shape every sha256 in this system has,
/// and exactly what [`package_hash`] emits.
///
/// One definition for the crate: [`crate::ipc_domain`] checks the same field on
/// the wire, and two copies could drift into accepting different digests for
/// the same fact.
pub(crate) fn required_sha256_hex(field: &str, value: String) -> Result<String, DomainError> {
    let looks_right = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !looks_right {
        return Err(DomainError::InvalidField {
            field: field.to_string(),
            reason: "must be 64 lower-case hex characters".to_string(),
        });
    }
    Ok(value)
}

/// Rejects a blank pin axis as `position_pin.<field>`.
fn required_pin_text(field: &str, value: String) -> Result<String, DomainError> {
    if value.trim().is_empty() {
        return Err(DomainError::MissingField(format!("position_pin.{field}")));
    }
    Ok(value)
}

/// The strategy id of the package every lot a person opens is pinned to
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-3): such a lot's management owner. The system adds no
/// risk to it — its adds are the person's own (lead 2026-10-18).
pub const HUMAN_MANUAL_STRATEGY_ID: &str = "HUMAN_MANUAL";

impl PositionPin {
    /// The one construction path: every axis validated, nothing defaulted.
    ///
    /// The eight parameters are the pin's own fields; it exists precisely to
    /// carry them verbatim into the position ledger, which is why they are
    /// checked here and nowhere later.
    ///
    /// | field | rule | why |
    /// |---|---|---|
    /// | `package_hash` | 64 lower-case hex (`required_sha256_hex`) | the package is a content address ([`package_hash`], `STRATEGY.md` §3-5); the registry stores `package_id = package_hash` (`migrations/registry.sql`) |
    /// | `strategy_package_id` | non-blank | `strategies/schema/strategy_package.v1.json` `$defs.position_pin` types it `non_empty_string`, not `sha256_hex`, and `crate::sqlite` `open_positions` carries no equality CHECK for it; the compiler happens to emit the hash as the id, but the frozen contract does not require the pin to assert that |
    /// | `package_version`, `position_policy_version` | non-blank | `stock-strategy` validates versions as *exact* (no ranges, no `x`) and never as semver, and that check belongs to the compiler that reads the authoring source — the pin only refuses the empty string |
    /// | `scenario_id`, `entry_decision_id` | non-blank | `IMP-40` §9/§14 immutable provenance: an unnamed origin cannot be reconstructed later |
    /// | `scenario_revision` | `u32`, taken as given | `0` is a legitimate first revision, so there is nothing to reject |
    /// | `management_owner_strategy` | non-blank | `STRATEGY.md` §3-5: exactly one manager per lot |
    ///
    /// # Errors
    ///
    /// [`DomainError::MissingField`] naming the blank axis, or
    /// [`DomainError::InvalidField`] for a `package_hash` that is not a sha256
    /// hex digest.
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
        Ok(PositionPin {
            strategy_package_id: required_pin_text("strategy_package_id", strategy_package_id)?,
            package_hash: required_sha256_hex("position_pin.package_hash", package_hash)?,
            package_version: required_pin_text("package_version", package_version)?,
            scenario_id: required_pin_text("scenario_id", scenario_id)?,
            scenario_revision,
            position_policy_version: required_pin_text(
                "position_policy_version",
                position_policy_version,
            )?,
            entry_decision_id: required_pin_text("entry_decision_id", entry_decision_id)?,
            management_owner_strategy: required_pin_text(
                "management_owner_strategy",
                management_owner_strategy,
            )?,
        })
    }

    /// Package id at entry.
    pub fn strategy_package_id(&self) -> &str {
        &self.strategy_package_id
    }

    /// Content address of the package build at entry.
    pub fn package_hash(&self) -> &str {
        &self.package_hash
    }

    /// Package version at entry.
    pub fn package_version(&self) -> &str {
        &self.package_version
    }

    /// Scenario that produced the entry.
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }

    /// Scenario revision the lot is attributed to.
    pub const fn originating_scenario_revision(&self) -> u32 {
        self.scenario_revision
    }

    /// Position-management policy version at entry.
    pub fn position_policy_version(&self) -> &str {
        &self.position_policy_version
    }

    /// Entry decision id.
    pub fn entry_decision_id(&self) -> &str {
        &self.entry_decision_id
    }

    /// The single strategy allowed to manage this lot.
    pub fn management_owner_strategy(&self) -> &str {
        &self.management_owner_strategy
    }

    /// A person's lot: managed by [`HUMAN_MANUAL_STRATEGY_ID`].
    pub fn is_human_manual(&self) -> bool {
        self.management_owner_strategy == HUMAN_MANUAL_STRATEGY_ID
    }

    /// The axes on which `self` and `other` disagree, in
    /// [`POSITION_PIN_FIELDS`] order. Empty means the two pins are the same
    /// fact.
    ///
    /// It lives here, not at the caller, because it destructures the pin: an
    /// axis added to the struct and forgotten here stops the build, whereas the
    /// same comparison written over the accessors would silently declare a new
    /// axis equal and therefore migratable — the exact failure `IMP-40` §14
    /// forbids.
    pub fn differences(&self, other: &PositionPin) -> Vec<&'static str> {
        let PositionPin {
            strategy_package_id,
            package_hash,
            package_version,
            scenario_id,
            scenario_revision,
            position_policy_version,
            entry_decision_id,
            management_owner_strategy,
        } = self;

        let same = [
            *strategy_package_id == other.strategy_package_id,
            *package_hash == other.package_hash,
            *package_version == other.package_version,
            *scenario_id == other.scenario_id,
            *scenario_revision == other.scenario_revision,
            *position_policy_version == other.position_policy_version,
            *entry_decision_id == other.entry_decision_id,
            *management_owner_strategy == other.management_owner_strategy,
        ];
        same.into_iter()
            .enumerate()
            .filter(|(_, same)| !same)
            .map(|(index, _)| POSITION_PIN_FIELDS[index])
            .collect()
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

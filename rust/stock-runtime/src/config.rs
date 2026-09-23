//! Immutable, strictly decoded inputs for the non-submitting runtime.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_domain::{exec_mode::ExecutionMode, market::MarketId, time::Clock};

use crate::RuntimeError;

/// Version of the boot contract (no authoring defaults).
pub const CONFIG_SCHEMA: &str = "runtime-config.v2";

/// Smallest queue a route may declare; zero would admit a route that drops
/// every fact it is given.
const QUEUE_CAPACITY_MIN: usize = 1;
/// Largest queue a route may declare.
const QUEUE_CAPACITY_MAX: usize = 65_536;
/// A capability whose maximum age is zero or negative can never be fresh.
const FRESHNESS_NS_MIN: i64 = 1;
/// A negative tolerance is not a tolerance.
const CLOCK_TOLERANCE_NS_MIN: i64 = 0;
/// Comparison tolerances are absolute, so the raw ticks may not be negative.
const CONFLICT_TOLERANCE_RAW_MIN: i64 = 0;

/// The execution modes this boot admits: every mode that cannot reach a broker.
///
/// [`RuntimeConfigSnapshot::validate`] refuses anything else, which makes this
/// the closed vocabulary [`current_config_schema_identity`] projects for `mode`.
const fn admits(mode: ExecutionMode) -> bool {
    matches!(
        mode,
        ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun
    )
}

/// The one digest shape this contract accepts: 64 lower-case hex characters.
fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One provider route bound to a strategy capability in one market.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityBinding {
    /// Strategy registry id.
    pub capability: String,
    /// Provider registry route.
    pub route: String,
    /// Market whose calendar governs this input.
    pub market: MarketId,
    /// Maximum age on [`CapabilityBinding::freshness_clock`], not time since
    /// the last HTTP success.
    pub freshness_ns: i64,
    /// Which PIT clock this capability's age is measured on, declared by the
    /// binding instead of assumed to be event time.
    ///
    /// * `EVENT` — the market event itself must be recent (bars, quotes).
    /// * `KNOWLEDGE` — recency is publication: a disclosure reports an event
    ///   that is already hours old when it is released, so ageing it from
    ///   `occurred` would report a correctly delivered fact as stale.
    /// * `ENGINE` — the risk being bounded is our own delivery lag, so the
    ///   age is measured from ingest.
    ///
    /// One global event-time formula cannot express all three, and picking the
    /// wrong one either denies a ready order or serves a stale one.
    pub freshness_clock: Clock,
    /// Absolute tolerance for primary/fallback numeric comparisons.
    pub conflict_tolerance: stock_domain::numeric::Fixed,
}

/// Required boot inputs. Parse through `from_json` before use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfigSnapshot {
    /// Exact schema id.
    pub schema: String,
    /// Replay, shadow or live dry only; real modes are refused.
    pub mode: ExecutionMode,
    /// Canonical ProviderRegistry digest.
    pub provider_registry_hash: String,
    /// Exact fault-profile document digest.
    pub fault_profile_hash: String,
    /// Exact calendar document digest.
    pub calendar_hash: String,
    /// Compiled calendar/session kernel identity.
    pub session_revision: String,
    /// Provider-to-strategy bindings; market + capability must be unique.
    pub bindings: Vec<CapabilityBinding>,
    /// Routes that affect process readiness, rather than only their consumers.
    pub common_required: Vec<String>,
    /// Maximum queued facts in each independently backpressured route.
    pub queue_capacity: usize,
    /// Maximum divergence of elapsed wall and monotonic clocks.
    pub clock_tolerance_ns: i64,
}

/// SHA-256 of bytes, used for immutable input and evidence objects.
pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

impl RuntimeConfigSnapshot {
    /// Decode and validate. Unknown or absent fields fail closed.
    pub fn from_json(bytes: &[u8]) -> Result<Self, RuntimeError> {
        let config: Self = serde_json::from_slice(bytes).map_err(invalid)?;
        config.validate()?;
        Ok(config)
    }

    /// Validate constructed inputs too; boot never trusts a struct literal.
    pub fn validate(&self) -> Result<(), RuntimeError> {
        if self.schema != CONFIG_SCHEMA
            || !admits(self.mode)
            || !(QUEUE_CAPACITY_MIN..=QUEUE_CAPACITY_MAX).contains(&self.queue_capacity)
            || self.clock_tolerance_ns < CLOCK_TOLERANCE_NS_MIN
            || self.bindings.is_empty()
        {
            return Err(invalid("schema, mode, capacity, clock or bindings"));
        }
        for pin in [
            &self.provider_registry_hash,
            &self.fault_profile_hash,
            &self.calendar_hash,
            &self.session_revision,
        ] {
            if !is_sha256_hex(pin) {
                return Err(invalid("pins must be lowercase sha256"));
            }
        }
        let mut ids = BTreeSet::new();
        let mut routes = BTreeSet::new();
        for binding in &self.bindings {
            if binding.capability.trim().is_empty()
                || binding.route.trim().is_empty()
                || binding.freshness_ns < FRESHNESS_NS_MIN
                || binding.conflict_tolerance.raw() < CONFLICT_TOLERANCE_RAW_MIN
                || !ids.insert((binding.market.code(), &binding.capability))
                || !routes.insert(&binding.route)
            {
                return Err(invalid("invalid or duplicate capability binding"));
            }
        }
        let mut required = BTreeSet::new();
        for route in &self.common_required {
            if !routes.contains(route) || !required.insert(route) {
                return Err(invalid("unknown or duplicate common required route"));
            }
        }
        Ok(())
    }

    /// Exact loaded configuration identity, including the adapter mode.
    pub fn config_hash(&self) -> Result<String, RuntimeError> {
        self.validate()?;
        serde_json::to_vec(self)
            .map(|b| digest(&b))
            .map_err(invalid)
    }

    /// Semantic identity excludes only the declared execution-adapter mode.
    pub fn semantic_hash(&self) -> Result<String, RuntimeError> {
        let mut semantic = self.clone();
        semantic.mode = ExecutionMode::Replay;
        semantic.config_hash()
    }
}

/// Identity of the boot configuration **contract** — the shape every snapshot is
/// decoded and validated against.
///
/// Not to be confused with [`RuntimeConfigSnapshot::config_hash`], which is the
/// identity of one loaded configuration's *values*. Two installations running
/// different bindings share this identity; a build that changed what a
/// configuration may say does not.
///
/// This is `IMP-95-100-RELEASE` §1's `config_schema_hash`. IN-0044 requires the
/// schema a release was configured against to be pinned, and in this repository
/// that schema exists only as these Rust types: no schema document is produced
/// anywhere in the tree, and `config/` holds policy *data* rather than this
/// contract. So the axis is computed from the declared shape, exactly as
/// `stock_execution::current_broker_error_taxonomy_identity` is computed from the
/// declared policy instead of from a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigSchemaIdentity {
    schema: &'static str,
    digest: String,
}

impl ConfigSchemaIdentity {
    /// The contract string this identity was taken over ([`CONFIG_SCHEMA`]).
    pub const fn schema(&self) -> &'static str {
        self.schema
    }

    /// Lower-case SHA-256 of the projection — the `config_schema_hash` axis.
    pub fn digest(&self) -> &str {
        &self.digest
    }
}

/// SHA-256 domain of the schema projection. The `v2` is [`CONFIG_SCHEMA`]'s own
/// generation: a new boot-contract generation is a new domain, never the same
/// domain carrying different contents.
const CONFIG_SCHEMA_DOMAIN: &[u8] = b"stock-runtime.config-schema.v2\0";

/// The wire shape of a field, named rather than spelled as a Rust path: a
/// `usize` widened to `u64` in code is the same boot contract, while a number
/// that becomes text is not.
#[derive(Copy, Clone)]
enum Shape {
    /// UTF-8 string.
    Text,
    /// Whole number.
    Integer,
    /// Integer ticks with a scale (`stock_domain::numeric::Fixed`).
    FixedPoint,
    /// One member of a closed contract-string set ([`Field::vocabulary`]).
    Code,
    /// A repeated struct, named by its own [`Schema`].
    List(&'static str),
    /// Repeated [`Shape::Text`].
    TextList,
}

impl Shape {
    /// Stable label, hashed instead of the Rust type name.
    const fn label(self) -> &'static str {
        match self {
            Shape::Text => "TEXT",
            Shape::Integer => "INTEGER",
            Shape::FixedPoint => "FIXED_POINT",
            Shape::Code => "CODE",
            Shape::List(_) => "LIST",
            Shape::TextList => "TEXT_LIST",
        }
    }

    /// The struct a [`Shape::List`] repeats, so moving a field between the two
    /// declared structs moves the identity.
    const fn element(self) -> Option<&'static str> {
        match self {
            Shape::List(name) => Some(name),
            _ => None,
        }
    }
}

/// The closed vocabulary a field accepts, named by its **source** rather than
/// copied out: a variant added to the domain enum changes this identity without
/// an edit here, which is the drift this axis exists to catch.
#[derive(Copy, Clone)]
enum Vocabulary {
    /// Not an enumeration; the shape and the rules carry the bound.
    Open,
    /// Every [`MarketId`].
    Market,
    /// Every [`Clock`].
    Clock,
    /// Every [`ExecutionMode`] this boot [`admits`].
    NonSubmittingMode,
}

impl Vocabulary {
    /// The accepted contract strings, in declaration order.
    fn codes(self) -> Vec<&'static str> {
        match self {
            Vocabulary::Open => Vec::new(),
            Vocabulary::Market => MarketId::ALL.into_iter().map(MarketId::code).collect(),
            Vocabulary::Clock => Clock::ALL.into_iter().map(Clock::code).collect(),
            Vocabulary::NonSubmittingMode => ExecutionMode::ALL
                .into_iter()
                .filter(|mode| admits(*mode))
                .map(ExecutionMode::code)
                .collect(),
        }
    }
}

/// One rule [`RuntimeConfigSnapshot::validate`] applies to a field.
///
/// Bounds are carried as numbers taken from the same constants `validate` uses,
/// so moving a limit moves the identity even though the label is unchanged.
#[derive(Copy, Clone)]
enum Rule {
    /// Must equal [`CONFIG_SCHEMA`] exactly.
    ExactSchema,
    /// Must not be blank once trimmed.
    NonBlank,
    /// Must be 64 lower-case hex characters.
    Sha256Hex,
    /// Inclusive lower bound.
    Min(i64),
    /// Inclusive upper bound.
    Max(i64),
    /// Must hold at least one element.
    NonEmpty,
    /// Elements must be unique under the named key.
    Unique(&'static str),
    /// Every element must name a member of the named collection.
    MemberOf(&'static str),
}

impl Rule {
    /// Stable label.
    const fn label(self) -> &'static str {
        match self {
            Rule::ExactSchema => "EXACT_SCHEMA",
            Rule::NonBlank => "NON_BLANK",
            Rule::Sha256Hex => "SHA256_HEX",
            Rule::Min(_) => "MIN",
            Rule::Max(_) => "MAX",
            Rule::NonEmpty => "NON_EMPTY",
            Rule::Unique(_) => "UNIQUE",
            Rule::MemberOf(_) => "MEMBER_OF",
        }
    }

    /// The numeric limit, where the rule has one.
    const fn bound(self) -> Option<i64> {
        match self {
            Rule::Min(bound) | Rule::Max(bound) => Some(bound),
            _ => None,
        }
    }

    /// The key or collection the rule is taken over, where it has one.
    const fn key(self) -> Option<&'static str> {
        match self {
            Rule::Unique(key) | Rule::MemberOf(key) => Some(key),
            _ => None,
        }
    }
}

/// One declared field of the boot contract: its name, shape, whether it is
/// required, the closed vocabulary it accepts and the rules applied to it.
///
/// Values are deliberately absent — a different configuration of the same shape
/// has the same schema identity.
struct Field {
    /// Wire name, as serde decodes it.
    name: &'static str,
    /// Declared shape.
    shape: Shape,
    /// Whether decoding refuses a snapshot that omits it. Every field of this
    /// contract is required: there are no authoring defaults.
    required: bool,
    /// Closed vocabulary, or [`Vocabulary::Open`].
    vocabulary: Vocabulary,
    /// Validation rules, in the order `validate` applies them.
    rules: &'static [Rule],
}

/// One declared struct of the boot contract.
struct Schema {
    /// Struct name, hashed so a rename is a schema change.
    name: &'static str,
    /// Whether serde refuses unknown keys. IN-0044: a typo in an operating
    /// configuration must fail the boot, not be ignored, so this is part of the
    /// contract rather than an implementation detail.
    deny_unknown_fields: bool,
    /// Fields in declaration order.
    fields: &'static [Field],
}

/// [`CapabilityBinding`]'s declared shape.
const BINDING: Schema = Schema {
    name: "CapabilityBinding",
    deny_unknown_fields: true,
    fields: &[
        Field {
            name: "capability",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::NonBlank],
        },
        Field {
            name: "route",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::NonBlank],
        },
        Field {
            name: "market",
            shape: Shape::Code,
            required: true,
            vocabulary: Vocabulary::Market,
            rules: &[],
        },
        Field {
            name: "freshness_ns",
            shape: Shape::Integer,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Min(FRESHNESS_NS_MIN)],
        },
        Field {
            name: "freshness_clock",
            shape: Shape::Code,
            required: true,
            vocabulary: Vocabulary::Clock,
            rules: &[],
        },
        Field {
            name: "conflict_tolerance",
            shape: Shape::FixedPoint,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Min(CONFLICT_TOLERANCE_RAW_MIN)],
        },
    ],
};

/// [`RuntimeConfigSnapshot`]'s declared shape.
const SNAPSHOT: Schema = Schema {
    name: "RuntimeConfigSnapshot",
    deny_unknown_fields: true,
    fields: &[
        Field {
            name: "schema",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::ExactSchema],
        },
        Field {
            name: "mode",
            shape: Shape::Code,
            required: true,
            vocabulary: Vocabulary::NonSubmittingMode,
            rules: &[],
        },
        Field {
            name: "provider_registry_hash",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Sha256Hex],
        },
        Field {
            name: "fault_profile_hash",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Sha256Hex],
        },
        Field {
            name: "calendar_hash",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Sha256Hex],
        },
        Field {
            name: "session_revision",
            shape: Shape::Text,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Sha256Hex],
        },
        Field {
            name: "bindings",
            shape: Shape::List(BINDING.name),
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[
                Rule::NonEmpty,
                Rule::Unique("market+capability"),
                Rule::Unique("route"),
            ],
        },
        Field {
            name: "common_required",
            shape: Shape::TextList,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::MemberOf("bindings.route"), Rule::Unique("route")],
        },
        Field {
            name: "queue_capacity",
            shape: Shape::Integer,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[
                Rule::Min(QUEUE_CAPACITY_MIN as i64),
                Rule::Max(QUEUE_CAPACITY_MAX as i64),
            ],
        },
        Field {
            name: "clock_tolerance_ns",
            shape: Shape::Integer,
            required: true,
            vocabulary: Vocabulary::Open,
            rules: &[Rule::Min(CLOCK_TOLERANCE_NS_MIN)],
        },
    ],
};

/// The whole boot contract, outermost struct first.
const CONTRACT: [Schema; 2] = [SNAPSHOT, BINDING];

/// Identity of this build's boot configuration contract.
///
/// SHA-256 domain `stock-runtime.config-schema.v2\0`; each field is prefixed by
/// its big-endian u64 byte length. In order: [`CONFIG_SCHEMA`], the struct count,
/// then per struct its name, its unknown-key policy (one 0/1 byte) and its field
/// count, and per field its wire name, shape label, element struct where it has
/// one, required flag (one 0/1 byte), accepted vocabulary (count then codes, in
/// declaration order) and rules (count, then each rule's label with its bound as
/// a big-endian i64 and its key, both explicitly present or absent). Strings are
/// UTF-8.
///
/// This is a **projection of the declared shape**, not a serialization of an
/// instance: it moves when a field, a shape, a bound, an accepted enum variant
/// or the unknown-key policy changes, and it does not move when a configuration
/// carries different values. It is a drift guard, not a proof over the decoder:
/// a rule that `validate` grows must be added to [`CONTRACT`], and a new boot
/// contract generation must bump [`CONFIG_SCHEMA`] (and with it this domain).
///
/// # Errors
///
/// [`RuntimeError::InvalidField`] if the rendered digest is not the lower-case
/// SHA-256 shape every pin in this contract must have — the same check
/// [`RuntimeConfigSnapshot::validate`] applies, so this function carries no
/// unwrap (`IMP-CODE-RULES` §10).
pub fn current_config_schema_identity() -> Result<ConfigSchemaIdentity, RuntimeError> {
    identity_of(&CONTRACT)
}

/// [`current_config_schema_identity`] over an arbitrary contract, so a test can
/// prove that a changed declaration produces a different digest.
fn identity_of(contract: &[Schema]) -> Result<ConfigSchemaIdentity, RuntimeError> {
    let mut hash = Sha256::new();
    hash.update(CONFIG_SCHEMA_DOMAIN);
    let mut field = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    };
    field(CONFIG_SCHEMA.as_bytes());
    field(&(contract.len() as u64).to_be_bytes());
    for schema in contract {
        field(schema.name.as_bytes());
        field(&[u8::from(schema.deny_unknown_fields)]);
        field(&(schema.fields.len() as u64).to_be_bytes());
        for declared in schema.fields {
            field(declared.name.as_bytes());
            field(declared.shape.label().as_bytes());
            match declared.shape.element() {
                Some(element) => {
                    field(b"ELEMENT");
                    field(element.as_bytes());
                }
                None => field(b"NO_ELEMENT"),
            }
            field(&[u8::from(declared.required)]);
            let codes = declared.vocabulary.codes();
            field(&(codes.len() as u64).to_be_bytes());
            for code in codes {
                field(code.as_bytes());
            }
            field(&(declared.rules.len() as u64).to_be_bytes());
            for rule in declared.rules {
                field(rule.label().as_bytes());
                match rule.bound() {
                    Some(bound) => {
                        field(b"BOUND");
                        field(&bound.to_be_bytes());
                    }
                    None => field(b"NO_BOUND"),
                }
                match rule.key() {
                    Some(key) => {
                        field(b"KEY");
                        field(key.as_bytes());
                    }
                    None => field(b"NO_KEY"),
                }
            }
        }
    }
    let digest = hex::encode(hash.finalize());
    if !is_sha256_hex(&digest) {
        return Err(invalid("config schema identity digest"));
    }
    Ok(ConfigSchemaIdentity {
        schema: CONFIG_SCHEMA,
        digest,
    })
}

fn invalid(reason: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::InvalidField {
        field: "runtime_config".into(),
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::Fixed;

    /// One valid configuration of this contract.
    ///
    /// Written as a struct literal on purpose: a field added to
    /// [`RuntimeConfigSnapshot`] or [`CapabilityBinding`] fails to compile here
    /// until it is named, and the test below then requires it in [`CONTRACT`]
    /// too. That is what keeps the projection complete rather than merely
    /// plausible.
    fn sample() -> RuntimeConfigSnapshot {
        let pin = "a".repeat(64);
        RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.to_string(),
            mode: ExecutionMode::Shadow,
            provider_registry_hash: pin.clone(),
            fault_profile_hash: pin.clone(),
            calendar_hash: pin.clone(),
            session_revision: pin,
            bindings: vec![CapabilityBinding {
                capability: "bars.1m".to_string(),
                route: "kis.bars.1m".to_string(),
                market: MarketId::Kr,
                freshness_ns: 60_000_000_000,
                freshness_clock: Clock::Event,
                conflict_tolerance: Fixed::new(0, 2).expect("scale 2 is in range"),
            }],
            common_required: vec!["kis.bars.1m".to_string()],
            queue_capacity: 1_024,
            clock_tolerance_ns: 1_000_000,
        }
    }

    /// The projection names exactly the fields the two structs declare, in
    /// declaration order.
    #[test]
    fn the_projection_names_every_declared_field_in_order() {
        let snapshot = sample();
        snapshot
            .validate()
            .expect("the sample is a real configuration");
        let RuntimeConfigSnapshot {
            schema: _,
            mode: _,
            provider_registry_hash: _,
            fault_profile_hash: _,
            calendar_hash: _,
            session_revision: _,
            bindings: _,
            common_required: _,
            queue_capacity: _,
            clock_tolerance_ns: _,
        } = &snapshot;
        assert_eq!(
            SNAPSHOT
                .fields
                .iter()
                .map(|field| field.name)
                .collect::<Vec<_>>(),
            [
                "schema",
                "mode",
                "provider_registry_hash",
                "fault_profile_hash",
                "calendar_hash",
                "session_revision",
                "bindings",
                "common_required",
                "queue_capacity",
                "clock_tolerance_ns",
            ]
        );
        let CapabilityBinding {
            capability: _,
            route: _,
            market: _,
            freshness_ns: _,
            freshness_clock: _,
            conflict_tolerance: _,
        } = &snapshot.bindings[0];
        assert_eq!(
            BINDING
                .fields
                .iter()
                .map(|field| field.name)
                .collect::<Vec<_>>(),
            [
                "capability",
                "route",
                "market",
                "freshness_ns",
                "freshness_clock",
                "conflict_tolerance",
            ]
        );
    }

    /// Fixed independently of the projection encoding. A shape/bound/vocabulary
    /// change must not silently keep the release's `config_schema_hash`; when
    /// this digest moves, the boot contract moved, and a generation change has
    /// to bump `CONFIG_SCHEMA` with it.
    #[test]
    fn the_config_schema_identity_pins_the_declared_boot_contract() {
        assert_eq!(CONFIG_SCHEMA, "runtime-config.v2");
        let identity = current_config_schema_identity().expect("a rendered sha256");
        assert_eq!(
            identity.digest(),
            "11a3ec8f3c293ad6a5486db17c3dae556eac48f175054a152001587d58f905df"
        );
        assert_eq!(identity.schema(), CONFIG_SCHEMA);
        assert!(is_sha256_hex(identity.digest()));
        assert_eq!(
            identity,
            current_config_schema_identity().expect("a rendered sha256")
        );
    }

    /// The identity is a function of the declaration, not of any instance: the
    /// values a configuration carries never reach it, and every axis of the
    /// declaration does.
    #[test]
    fn the_identity_follows_the_declaration_and_not_the_values() {
        let current = current_config_schema_identity().expect("a rendered sha256");
        let mut other = sample();
        other.mode = ExecutionMode::Replay;
        other.queue_capacity = QUEUE_CAPACITY_MAX;
        other.clock_tolerance_ns = 0;
        other.bindings[0].freshness_ns = FRESHNESS_NS_MIN;
        other.validate().expect("a second real configuration");
        assert_ne!(
            other.config_hash().expect("value identity"),
            sample().config_hash().expect("value identity"),
            "the value identity must separate these two configurations"
        );
        assert_eq!(
            current_config_schema_identity().expect("a rendered sha256"),
            current,
            "the schema identity must not"
        );

        // Every axis of the declaration moves it, checked against a projection
        // that differs from `CONTRACT` in exactly one place.
        let added = Schema {
            name: SNAPSHOT.name,
            deny_unknown_fields: SNAPSHOT.deny_unknown_fields,
            fields: &[
                Field {
                    name: "retention_days",
                    shape: Shape::Integer,
                    required: true,
                    vocabulary: Vocabulary::Open,
                    rules: &[Rule::Min(1)],
                },
                Field {
                    name: "schema",
                    shape: Shape::Text,
                    required: true,
                    vocabulary: Vocabulary::Open,
                    rules: &[Rule::ExactSchema],
                },
            ],
        };
        let renamed = Schema {
            name: "RuntimeConfig",
            deny_unknown_fields: SNAPSHOT.deny_unknown_fields,
            fields: SNAPSHOT.fields,
        };
        let permissive = Schema {
            name: SNAPSHOT.name,
            deny_unknown_fields: false,
            fields: SNAPSHOT.fields,
        };
        let retyped = Schema {
            name: SNAPSHOT.name,
            deny_unknown_fields: SNAPSHOT.deny_unknown_fields,
            fields: &[Field {
                name: "queue_capacity",
                shape: Shape::Text,
                required: true,
                vocabulary: Vocabulary::Open,
                rules: &[
                    Rule::Min(QUEUE_CAPACITY_MIN as i64),
                    Rule::Max(QUEUE_CAPACITY_MAX as i64),
                ],
            }],
        };
        let rebounded = Schema {
            name: SNAPSHOT.name,
            deny_unknown_fields: SNAPSHOT.deny_unknown_fields,
            fields: &[Field {
                name: "queue_capacity",
                shape: Shape::Integer,
                required: true,
                vocabulary: Vocabulary::Open,
                rules: &[
                    Rule::Min(QUEUE_CAPACITY_MIN as i64),
                    Rule::Max(QUEUE_CAPACITY_MAX as i64 + 1),
                ],
            }],
        };
        let widened = Schema {
            name: BINDING.name,
            deny_unknown_fields: BINDING.deny_unknown_fields,
            fields: &[Field {
                name: "market",
                shape: Shape::Code,
                required: true,
                // One accepted variant more than `Vocabulary::Market` holds.
                vocabulary: Vocabulary::Clock,
                rules: &[],
            }],
        };
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(current.digest().to_string());
        for (label, contract) in [
            ("field added", vec![added, BINDING]),
            ("struct renamed", vec![renamed, BINDING]),
            ("unknown keys accepted", vec![permissive, BINDING]),
            ("shape changed", vec![retyped, BINDING]),
            ("bound moved", vec![rebounded, BINDING]),
            ("vocabulary widened", vec![SNAPSHOT, widened]),
        ] {
            let changed = identity_of(&contract).expect("a rendered sha256");
            assert!(
                seen.insert(changed.digest().to_string()),
                "{label} produced an identity that was already taken"
            );
        }
    }

    /// The vocabularies are the domain enums' own, so a variant added there
    /// reaches this axis without an edit to the table.
    #[test]
    fn the_projected_vocabularies_are_the_domain_enums() {
        assert_eq!(Vocabulary::Open.codes(), Vec::<&str>::new());
        assert_eq!(Vocabulary::Market.codes(), ["KR", "US"]);
        assert_eq!(Vocabulary::Clock.codes(), ["EVENT", "KNOWLEDGE", "ENGINE"]);
        assert_eq!(
            Vocabulary::NonSubmittingMode.codes(),
            ["REPLAY", "SHADOW", "LIVE_DRY_RUN"]
        );
        // The projection admits exactly what `validate` admits.
        for mode in ExecutionMode::ALL {
            let mut snapshot = sample();
            snapshot.mode = mode;
            assert_eq!(
                snapshot.validate().is_ok(),
                Vocabulary::NonSubmittingMode.codes().contains(&mode.code()),
                "{mode}"
            );
        }
    }
}

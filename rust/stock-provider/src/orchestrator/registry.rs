//! Provider registry: which provider serves a canonical capability, with what
//! semantics, under what budget and at what budget priority
//! (`plan/DAT.md` IN-0018·IN-0046, `plan/impl/IMP-50-DATA.md` §3,
//! `STRATEGY.md` §9).
//!
//! The registry is the only place that says a fallback exists, and the only
//! place that says whether that fallback means the same thing. A value being
//! present is not equivalence — IN-0018 is explicit about it — so
//! [`Equivalence`] is a required field with no default, and declaring
//! fallbacks at `NONE` equivalence is a contradiction the loader refuses.
//!
//! Loading is strict on purpose: every route goes through
//! [`CapabilityRouteWire`], so `deny_unknown_fields`, blank checks, repeated
//! provider references and the equivalence contradiction are all rejected
//! during deserialization rather than by a second pass someone can forget to
//! call. The registry then adds the cross-references: duplicate capability
//! refused, every routed provider must have a budget, every budget must be
//! routed.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::error::ProviderError;
use crate::orchestrator::budget::{Budget, BudgetPriority};

/// Identifier of a data provider (`DART`, `KIS_WS`, `SEC_EDGAR`, ...).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct ProviderId(String);

impl ProviderId {
    /// Rejects a blank id — an unnamed provider cannot be budgeted, health
    /// tracked or attributed in provenance.
    pub fn new(id: impl Into<String>) -> Result<ProviderId, ProviderError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(ProviderError::BlankRegistryField {
                capability: "<provider>".to_string(),
                field: "provider_id",
            });
        }
        Ok(ProviderId(id))
    }

    /// Stand-in used when a [`Budget`] validates itself during
    /// deserialization, before the map key that names its provider is known.
    /// Only ever appears in an error message.
    pub(crate) fn wire_placeholder() -> ProviderId {
        ProviderId("<budget document>".to_string())
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for ProviderId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for ProviderId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        ProviderId::new(raw).map_err(serde::de::Error::custom)
    }
}

provider_enum! {
    /// How closely a fallback reproduces the primary's meaning (IN-0018).
    pub enum Equivalence {
        /// Same definition, same units, same timestamp semantics. A verified
        /// `EXACT` fallback may carry the capability at full health.
        Exact => "EXACT",
        /// Overlapping but not identical (different vendor definition, coarser
        /// coverage). It can serve, but it cannot restore `HEALTHY`.
        Partial => "PARTIAL",
        /// Not a substitute at all, so the route may not list one.
        None => "NONE",
    }
}

provider_enum! {
    /// What the capability is allowed to gate.
    ///
    /// The orchestrator publishes per-capability state only — there is no
    /// `protective_paths_alive` flag, because a single boolean invites callers
    /// to stop protecting positions when it flips. This tag lets the caller
    /// (S8 D) apply the rule itself: a `PROTECTION` capability going
    /// `STALE`/`MISSING` must never be turned into "stop managing the
    /// position", while a `NEW_ENTRY` capability doing so blocks new risk.
    pub enum CapabilityClass {
        /// Gates opening new risk.
        NewEntry => "NEW_ENTRY",
        /// Feeds stop, exit, kill and reconciliation paths.
        Protection => "PROTECTION",
        /// Explanation and display; zero decision authority.
        Context => "CONTEXT",
    }
}

/// One canonical capability and the providers that serve it.
///
/// Fields stay public, but serde routes through [`CapabilityRouteWire`]: a
/// route that contradicts itself cannot arrive from a document.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CapabilityRouteWire")]
pub struct CapabilityRoute {
    /// Canonical capability name (`FUNDAMENTALS.EPS_TTM`, `QUOTE.KRX.L2`, ...).
    pub capability: String,
    /// Provider consulted first.
    pub primary: ProviderId,
    /// Ordered fallbacks. Write `[]` explicitly; there is no default, so a
    /// missing key is a config error rather than a silent "no fallback".
    pub fallback: Vec<ProviderId>,
    /// How equivalent the fallbacks are to the primary.
    pub semantic_equivalence: Equivalence,
    /// What the provider's timestamp means (`filing_acceptance`,
    /// `exchange_event_time`, ...). Free text by contract: it is a statement
    /// about the source, and normalizing it would erase the distinction.
    pub timestamp_semantics: String,
    /// How corrections arrive (`append_revision`, `overwrite_forbidden`, ...).
    pub revision_policy: String,
    /// Unit of the canonical value (`USD_PER_SHARE`, `KRW`, `SHARES`, ...).
    pub unit: String,
    /// What the capability is allowed to gate.
    pub class: CapabilityClass,
    /// Which share of the provider budget this capability may spend
    /// (IN-0046 budget priority).
    pub budget_priority: BudgetPriority,
    /// Entitlement / retention note carried from the provider contract
    /// (`plan/impl/IMP-50-DATA.md` §3). Absent means none was declared, which
    /// is not the same as an empty one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<String>,
}

/// Untrusted on-the-wire shape of [`CapabilityRoute`].
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRouteWire {
    /// Canonical capability name.
    pub capability: String,
    /// Provider consulted first.
    pub primary: ProviderId,
    /// Ordered fallbacks.
    pub fallback: Vec<ProviderId>,
    /// Equivalence grade of the fallbacks.
    pub semantic_equivalence: Equivalence,
    /// Meaning of the provider timestamp.
    pub timestamp_semantics: String,
    /// How corrections arrive.
    pub revision_policy: String,
    /// Unit of the canonical value.
    pub unit: String,
    /// What the capability may gate.
    pub class: CapabilityClass,
    /// Budget priority class.
    pub budget_priority: BudgetPriority,
    /// Entitlement / retention note.
    #[serde(default)]
    pub retention: Option<String>,
}

impl TryFrom<CapabilityRouteWire> for CapabilityRoute {
    type Error = ProviderError;

    fn try_from(wire: CapabilityRouteWire) -> Result<Self, Self::Error> {
        for (value, field) in [
            (&wire.capability, "capability"),
            (&wire.timestamp_semantics, "timestamp_semantics"),
            (&wire.revision_policy, "revision_policy"),
            (&wire.unit, "unit"),
        ] {
            if value.trim().is_empty() {
                return Err(ProviderError::BlankRegistryField {
                    capability: wire.capability.clone(),
                    field,
                });
            }
        }

        let mut seen: BTreeSet<&ProviderId> = BTreeSet::new();
        seen.insert(&wire.primary);
        for provider in &wire.fallback {
            if !seen.insert(provider) {
                return Err(ProviderError::DuplicateProviderRef {
                    capability: wire.capability.clone(),
                    provider: provider.to_string(),
                });
            }
        }

        // "Not a substitute at all" and "here are the substitutes" cannot both
        // be true. Allowing it would leave a list that looks like a fallback
        // chain but is never consulted.
        if wire.semantic_equivalence == Equivalence::None && !wire.fallback.is_empty() {
            return Err(ProviderError::ContradictoryEquivalence {
                capability: wire.capability.clone(),
                fallbacks: wire.fallback.len(),
            });
        }

        Ok(CapabilityRoute {
            capability: wire.capability,
            primary: wire.primary,
            fallback: wire.fallback,
            semantic_equivalence: wire.semantic_equivalence,
            timestamp_semantics: wire.timestamp_semantics,
            revision_policy: wire.revision_policy,
            unit: wire.unit,
            class: wire.class,
            budget_priority: wire.budget_priority,
            retention: wire.retention,
        })
    }
}

/// Wire shape of a registry document.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryDoc {
    route: Vec<CapabilityRoute>,
    budget: BTreeMap<ProviderId, Budget>,
}

/// A validated provider registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderRegistry {
    routes: BTreeMap<String, CapabilityRoute>,
    budgets: BTreeMap<ProviderId, Budget>,
}

impl ProviderRegistry {
    /// Loads and validates a TOML document.
    pub fn from_toml(source: &str) -> Result<ProviderRegistry, ProviderError> {
        let doc: RegistryDoc =
            toml::from_str(source).map_err(|err| ProviderError::ConfigParse(err.to_string()))?;
        ProviderRegistry::build(doc)
    }

    /// Loads and validates a JSON document.
    pub fn from_json(source: &str) -> Result<ProviderRegistry, ProviderError> {
        let doc: RegistryDoc = serde_json::from_str(source)
            .map_err(|err| ProviderError::ConfigParse(err.to_string()))?;
        ProviderRegistry::build(doc)
    }

    fn build(doc: RegistryDoc) -> Result<ProviderRegistry, ProviderError> {
        let mut routes: BTreeMap<String, CapabilityRoute> = BTreeMap::new();
        let mut referenced: BTreeSet<ProviderId> = BTreeSet::new();

        for route in doc.route {
            referenced.insert(route.primary.clone());
            referenced.extend(route.fallback.iter().cloned());
            if routes.contains_key(&route.capability) {
                return Err(ProviderError::DuplicateCapability(route.capability));
            }
            routes.insert(route.capability.clone(), route);
        }

        for (capability, route) in &routes {
            for provider in std::iter::once(&route.primary).chain(route.fallback.iter()) {
                let budget =
                    doc.budget
                        .get(provider)
                        .ok_or_else(|| ProviderError::UnbudgetedProvider {
                            capability: capability.clone(),
                            provider: provider.to_string(),
                        })?;
                budget.validate(provider)?;
            }
        }
        for provider in doc.budget.keys() {
            if !referenced.contains(provider) {
                return Err(ProviderError::OrphanBudget(provider.to_string()));
            }
        }

        Ok(ProviderRegistry {
            routes,
            budgets: doc.budget,
        })
    }

    /// Route for `capability`, or [`ProviderError::UnknownCapability`].
    pub fn route(&self, capability: &str) -> Result<&CapabilityRoute, ProviderError> {
        self.routes
            .get(capability)
            .ok_or_else(|| ProviderError::UnknownCapability(capability.to_string()))
    }

    /// Every route, in capability order.
    pub fn routes(&self) -> impl Iterator<Item = &CapabilityRoute> {
        self.routes.values()
    }

    /// Restrict health tracking to one route. The caller must retain the parent
    /// orchestrator for shared call budgets; this projection is for pushed facts.
    pub fn health_route(&self, capability: &str) -> Result<Self, ProviderError> {
        let route = self.route(capability)?.clone();
        let budgets = std::iter::once(&route.primary)
            .chain(route.fallback.iter())
            .map(|p| Ok((p.clone(), *self.budget(p)?)))
            .collect::<Result<_, ProviderError>>()?;
        Ok(Self {
            routes: BTreeMap::from([(route.capability.clone(), route)]),
            budgets,
        })
    }

    /// Budget for `provider`, or [`ProviderError::UnknownProvider`].
    pub fn budget(&self, provider: &ProviderId) -> Result<&Budget, ProviderError> {
        self.budgets
            .get(provider)
            .ok_or_else(|| ProviderError::UnknownProvider(provider.to_string()))
    }

    /// Every budget, in provider order.
    pub fn budgets(&self) -> &BTreeMap<ProviderId, Budget> {
        &self.budgets
    }

    /// Deterministic `sha256` of the canonical form of this registry.
    ///
    /// Config hash is a required log field (`plan/impl/IMP-CODE-RULES.md` §9)
    /// and part of the cache key rule of IN-0068, so it must not depend on key
    /// order or whitespace in the source file. `BTreeMap` ordering plus
    /// `serde_json` gives that.
    pub fn config_hash(&self) -> Result<String, ProviderError> {
        let canonical = serde_json::to_vec(&CanonicalRegistry {
            route: self.routes.values().collect(),
            budget: &self.budgets,
        })
        .map_err(|err| ProviderError::ConfigParse(err.to_string()))?;
        let mut hasher = Sha256::new();
        hasher.update(&canonical);
        Ok(hex::encode(hasher.finalize()))
    }
}

#[derive(serde::Serialize)]
struct CanonicalRegistry<'a> {
    route: Vec<&'a CapabilityRoute>,
    budget: &'a BTreeMap<ProviderId, Budget>,
}

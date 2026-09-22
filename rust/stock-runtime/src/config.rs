//! Immutable, strictly decoded inputs for the non-submitting runtime.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_domain::{exec_mode::ExecutionMode, market::MarketId, time::Clock};

use crate::RuntimeError;

/// Version of the boot contract (no authoring defaults).
pub const CONFIG_SCHEMA: &str = "runtime-config.v2";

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
            || !matches!(
                self.mode,
                ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun
            )
            || self.queue_capacity == 0
            || self.queue_capacity > 65_536
            || self.clock_tolerance_ns < 0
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
            if pin.len() != 64
                || !pin
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(invalid("pins must be lowercase sha256"));
            }
        }
        let mut ids = BTreeSet::new();
        let mut routes = BTreeSet::new();
        for binding in &self.bindings {
            if binding.capability.trim().is_empty()
                || binding.route.trim().is_empty()
                || binding.freshness_ns <= 0
                || binding.conflict_tolerance.raw() < 0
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

fn invalid(reason: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::InvalidField {
        field: "runtime_config".into(),
        reason: reason.to_string(),
    }
}

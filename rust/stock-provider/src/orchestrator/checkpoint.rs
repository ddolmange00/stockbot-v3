//! Provider-health projection for durable common-truth checkpoints. No quota
//! counters, in-flight permits, credential material or provider response bodies.
use super::Orchestrator;
use super::fault_profile::FaultKind;
use super::health::ProviderHealthCheckpoint;
use crate::error::ProviderError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const SCHEMA: &str = "provider_health.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthCheckpoint {
    schema: String,
    configuration: String,
    captured_at_ns: i64,
    providers: Vec<ProviderHealthCheckpoint>,
    conflicted: BTreeSet<String>,
    uncomparable: BTreeSet<String>,
}

impl HealthCheckpoint {
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }
}

impl Orchestrator {
    /// Snapshot actual observations/latches; the fixed provider set is bounded
    /// by this validated registry. Persistence belongs to the runtime writer.
    pub fn health_checkpoint(
        &self,
        captured_at_ns: i64,
    ) -> Result<HealthCheckpoint, ProviderError> {
        if captured_at_ns < 0 {
            return Err(invalid("negative capture instant"));
        }
        Ok(HealthCheckpoint {
            schema: SCHEMA.into(),
            configuration: self.health_configuration()?,
            captured_at_ns,
            providers: self
                .health
                .values()
                .map(|fsm| fsm.checkpoint(captured_at_ns))
                .collect::<Result<_, _>>()?,
            conflicted: self.conflicted.clone(),
            uncomparable: self.uncomparable.clone(),
        })
    }

    /// Validate the entire projection before replacing anything. Applying this
    /// health projection never releases a permit or resets the budget ledger.
    pub fn restore_health_checkpoint(
        &mut self,
        saved: &HealthCheckpoint,
        now_ns: i64,
    ) -> Result<(), ProviderError> {
        if saved.schema != SCHEMA || saved.configuration != self.health_configuration()? {
            return Err(invalid(
                "schema/registry/fault outcomes/recovery policy changed",
            ));
        }
        if saved.captured_at_ns < 0 || saved.captured_at_ns > now_ns {
            return Err(invalid("capture instant is negative or after recovery"));
        }
        if saved.providers.len() != self.health.len() {
            return Err(invalid("provider coverage is incomplete"));
        }
        if (!self.conflicted.is_empty() || !self.uncomparable.is_empty())
            && (self.conflicted != saved.conflicted || self.uncomparable != saved.uncomparable)
        {
            return Err(invalid("restore cannot replace a live comparison latch"));
        }
        for route in saved.conflicted.iter().chain(&saved.uncomparable) {
            if self.registry.route(route).is_err() {
                return Err(invalid("an unknown capability claims a comparison state"));
            }
        }
        let mut fresh = self.health.clone();
        let mut seen = BTreeSet::new();
        for recorded in &saved.providers {
            if !seen.insert(recorded.provider().clone()) {
                return Err(invalid("a provider is recorded twice"));
            }
            fresh
                .get_mut(recorded.provider())
                .ok_or_else(|| invalid("a saved provider is not routed"))?
                .restore_checkpoint(recorded, saved.captured_at_ns)?;
        }
        self.health = fresh;
        self.conflicted = saved.conflicted.clone();
        self.uncomparable = saved.uncomparable.clone();
        Ok(())
    }

    fn health_configuration(&self) -> Result<String, ProviderError> {
        let mut rows = Vec::new();
        for provider in self.health.keys() {
            let row = self.profile.row(provider)?;
            let outcomes = FaultKind::ALL
                .into_iter()
                .map(|kind| row.outcome(provider, kind).map(|outcome| (kind, outcome)))
                .collect::<Result<Vec<_>, _>>()?;
            rows.push((
                provider,
                row.hysteresis_n(),
                row.requires_resync(),
                outcomes,
            ));
        }
        let bytes = serde_json::to_vec(&(SCHEMA, self.registry.config_hash()?, rows))
            .map_err(|_| invalid("health configuration cannot be encoded"))?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }
}

fn invalid(reason: &str) -> ProviderError {
    ProviderError::InvalidHealthCheckpoint {
        reason: reason.into(),
    }
}

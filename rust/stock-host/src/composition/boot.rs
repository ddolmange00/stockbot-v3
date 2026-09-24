use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_domain::market::MarketId;
use stock_provider::orchestrator::{fault_profile::FaultProfile, registry::ProviderRegistry};
use stock_runtime::config::{RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::{CapabilityId, CapabilityRegistry, builtin};

use super::{CompositionError, Result};

/// Revision covers the canonical kernels AND locked timezone/dependency data.
pub fn session_revision() -> String {
    let mut bytes = Vec::new();
    for part in [
        include_bytes!("../../../stock-data/src/calendar/session.rs").as_slice(),
        include_bytes!("../../../stock-data/src/calendar/trading_days.rs").as_slice(),
        include_bytes!("../../../stock-data/src/calendar/us_rules.rs").as_slice(),
        include_bytes!("../../../Cargo.lock").as_slice(),
    ] {
        bytes.extend_from_slice(part);
    }
    digest(&bytes)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KrCalendarInput {
    pub revision: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub open_days: BTreeSet<NaiveDate>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarInput {
    pub kr: KrCalendarInput,
    pub us_revision: String,
}

/// One immutable boot artifact; its bytes are pinned by the process launcher.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootDocument {
    pub runtime: RuntimeConfigSnapshot,
    pub provider_registry: serde_json::Value,
    pub fault_profile: serde_json::Value,
    pub calendar: CalendarInput,
}

pub struct BootInputs {
    pub(super) config: RuntimeConfigSnapshot,
    pub(super) registry: ProviderRegistry,
    pub(super) profile: FaultProfile,
    pub(super) capabilities: CapabilityRegistry,
    pub(super) kr: TradingDaySet,
    pub(super) us: UsRuleCalendar,
}

impl BootInputs {
    pub fn load(bytes: &[u8], expected_sha256: &str) -> Result<Self> {
        if digest(bytes) != expected_sha256 {
            return Err(CompositionError::Contract("boot digest mismatch".into()));
        }
        let doc: BootDocument = serde_json::from_slice(bytes)?;
        doc.runtime.validate()?;
        let registry =
            ProviderRegistry::from_json(&serde_json::to_string(&doc.provider_registry)?)?;
        let profile_bytes = serde_json::to_vec(&doc.fault_profile)?;
        let calendar_bytes = serde_json::to_vec(&doc.calendar)?;
        if registry.config_hash()? != doc.runtime.provider_registry_hash
            || digest(&profile_bytes) != doc.runtime.fault_profile_hash
            || digest(&calendar_bytes) != doc.runtime.calendar_hash
            || session_revision() != doc.runtime.session_revision
        {
            return Err(CompositionError::Contract(
                "input or session revision pin mismatch".into(),
            ));
        }
        let profile = FaultProfile::from_json(&serde_json::to_string(&doc.fault_profile)?)?;
        let capabilities = builtin();
        for binding in &doc.runtime.bindings {
            registry.route(&binding.route)?;
            let id = CapabilityId(binding.capability.clone());
            if capabilities.get(&id).is_none() || CapabilityRegistry::is_platform_forbidden(&id) {
                return Err(CompositionError::Contract(format!(
                    "unknown strategy capability: {id}"
                )));
            }
        }
        if registry.routes().count() != doc.runtime.bindings.len()
            || registry.budgets().keys().ne(profile.providers())
        {
            return Err(CompositionError::Contract(
                "unbound route or fault profile provider".into(),
            ));
        }
        for provider in profile.providers() {
            if profile.row(provider)?.hysteresis_n() < 2 {
                return Err(CompositionError::Contract(
                    "runtime recovery requires at least two clean facts".into(),
                ));
            }
        }
        if doc.calendar.kr.revision.trim().is_empty() || doc.calendar.us_revision.trim().is_empty()
        {
            return Err(CompositionError::Contract(
                "missing calendar revision".into(),
            ));
        }
        let kr = TradingDaySet::kr(
            doc.calendar.kr.open_days,
            (doc.calendar.kr.start, doc.calendar.kr.end),
            &doc.calendar.kr.revision,
        )?;
        let us = UsRuleCalendar::nyse(&doc.calendar.us_revision)?;
        Ok(Self {
            config: doc.runtime,
            registry,
            profile,
            capabilities,
            kr,
            us,
        })
    }

    pub fn config(&self) -> &RuntimeConfigSnapshot {
        &self.config
    }

    pub(super) fn calendar(&self, market: MarketId) -> &dyn MarketCalendar {
        match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => &self.us,
        }
    }

    /// The same calendar, owned and shareable — for a bar store that must read
    /// its `D1`/`W1` lanes against the boot table and no other.
    pub(super) fn calendar_handle(
        &self,
        market: MarketId,
    ) -> Arc<dyn MarketCalendar + Send + Sync> {
        match market {
            MarketId::Kr => Arc::new(self.kr.clone()),
            MarketId::Us => Arc::new(self.us.clone()),
        }
    }
}

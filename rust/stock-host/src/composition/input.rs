use serde::{Deserialize, Serialize};
use stock_provider::orchestrator::{fault_profile::FaultKind, registry::ProviderId};
use stock_stream::facts::NormalizedFact;

use super::{Admission, Result, RuntimeComposition};
use crate::service::Time;

/// The only data-plane input vocabulary, shared by process, replay and drills.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum RuntimeInput {
    Fact {
        fact: NormalizedFact,
    },
    Frame {
        route: String,
        provider: ProviderId,
        line: String,
    },
    ProviderFault {
        provider: ProviderId,
        fault: FaultKind,
    },
    Reconnect {
        provider: ProviderId,
    },
    ResyncComplete {
        provider: ProviderId,
    },
    Tick,
}

/// Journal time is captured at the adapter boundary, never reconstructed from
/// file mtime or replay speed. Replaying the prefix rebuilds dedup and health.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedInput {
    pub now: Time,
    pub input: RuntimeInput,
}

impl RuntimeComposition {
    /// Returned facts remain the producer's responsibility under backpressure.
    /// This entry point grants no strategy or broker authority to a data source.
    pub fn apply(&mut self, input: RuntimeInput, now: Time) -> Result<Vec<NormalizedFact>> {
        let admissions = match input {
            RuntimeInput::Fact { fact } => vec![self.enqueue(fact, now)?],
            RuntimeInput::Frame {
                route,
                provider,
                line,
            } => self.frame(&route, provider, &line, now)?,
            RuntimeInput::ProviderFault { provider, fault } => {
                self.provider_fault(&provider, fault, now)?;
                Vec::new()
            }
            RuntimeInput::Reconnect { provider } => {
                self.reconnect(&provider, now)?;
                Vec::new()
            }
            RuntimeInput::ResyncComplete { provider } => {
                self.resync_complete(&provider, now)?;
                Vec::new()
            }
            RuntimeInput::Tick => {
                self.tick(now)?;
                Vec::new()
            }
        };
        Ok(admissions
            .into_iter()
            .filter_map(|a| match a {
                Admission::Queued => None,
                Admission::Backpressured(fact) => Some(fact),
            })
            .collect())
    }
}

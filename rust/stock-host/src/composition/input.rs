use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;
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
    /// Explicit resolution of a latched `CONFLICTED` capability.
    ///
    /// Journalled like every other input so the correction — and the moment it
    /// was accepted — replays. There is deliberately no path that derives this
    /// from a successful poll: recovering from a disagreement requires someone
    /// to state which revision settled it.
    ConflictResolved {
        /// Provider registry route whose comparison disagreed.
        route: String,
        /// Instrument lane holding the latch.
        instrument: String,
        /// Source revision of the correction that settled the disagreement.
        resolved_revision: u32,
        /// Provenance of the resolution (correction notice, operator record).
        resolution_id: String,
    },
    /// A market's trading session is over
    /// ([`RuntimeComposition::close_session`]).
    ///
    /// Built by the runner from the calendar and its clock, and journalled so
    /// that a replay closes the session's last bars exactly where the run did
    /// instead of reading a wall clock or waiting for the next session's first
    /// print.
    SessionClose {
        /// Market whose session closed.
        market: MarketId,
        /// The session's completion on the boot calendar.
        session_close_ns: i64,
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
            RuntimeInput::ConflictResolved {
                route,
                instrument,
                resolved_revision,
                resolution_id,
            } => {
                self.resolve_conflict(&route, &instrument, resolved_revision, &resolution_id, now)?;
                Vec::new()
            }
            RuntimeInput::SessionClose {
                market,
                session_close_ns,
            } => self.close_session(market, session_close_ns, now)?,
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

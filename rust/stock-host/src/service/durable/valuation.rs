//! The runner's display facts on the runtime's single writer (`plan/UI.md` §16 · §18 · §19):
//! the heartbeat row and the NAV history (generation 20). The display valuation, the No-Trade
//! forward outcomes, the counterfactual arms and the candidate tags went in generation 29
//! (`plan/FIX-1025.md` B1, B7).
//!
//! Like telemetry (`telemetry.rs`), these ride the writer's own
//! `write_transaction`, so a row commits under the same lease check and fencing
//! token as the state it describes, and a fenced process writes none. None of
//! these tables is read back by a decision.

use std::collections::BTreeMap;

use rusqlite::params;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::sqlite::WriterId;
use stock_execution::OrderEvent;
use stock_runtime::lifecycle::ServiceState;

use super::DurableExecution;
use crate::composition::nav_history::NavPoint;
use crate::execution::ExecutionUpdate;
use crate::service::{HostError, Result};

fn invalid(field: &str, reason: impl std::fmt::Display) -> DomainError {
    DomainError::InvalidField {
        field: field.into(),
        reason: reason.to_string(),
    }
}

impl DurableExecution {
    /// Records one NAV point (`runtime_nav_point`, generation 20): written
    /// once; the identical point handed in again is a retry and writes
    /// nothing; another point for the same account and session is refused —
    /// the history is append-only. Returns whether a row was written.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller or a conflicting
    /// point; [`HostError::Domain`] for a lost lease or a refused row.
    pub fn record_nav_point(&mut self, point: &NavPoint) -> Result<bool> {
        self.runtime_seam()?;
        let session = point.session_date.to_string();
        let row = (
            point.closed_at_ns,
            point.recorded_at_ns,
            point.book_at_cost_raw,
            point.flow_adjusted_raw,
            point.valuation_nav.clone(),
        );
        let written = self.writer.write_transaction(|tx| {
            let stored: Option<(i64, i64, i64, i64, Option<String>)> = tx
                .query_row(
                    "SELECT closed_at_ns, recorded_at_ns, book_at_cost_raw, flow_adjusted_raw, valuation_nav FROM runtime_nav_point WHERE account_id = ?1 AND session_date = ?2",
                    params![point.account_id, session],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            if let Some(stored) = stored {
                return Ok(Some(stored == row));
            }
            tx.execute(
                "INSERT INTO runtime_nav_point (account_id, market, session_date, closed_at_ns, recorded_at_ns, currency, scale, account_revision, book_at_cost_raw, flow_raw, cumulative_flow_raw, flow_adjusted_raw, flow_basis, valuation_nav, valuation_reason) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
                params![
                    point.account_id,
                    point.market,
                    session,
                    point.closed_at_ns,
                    point.recorded_at_ns,
                    point.currency,
                    i64::from(point.scale),
                    i64::try_from(point.account_revision).unwrap_or(i64::MAX),
                    point.book_at_cost_raw,
                    point.flow_raw,
                    point.cumulative_flow_raw,
                    point.flow_adjusted_raw,
                    point.flow_basis,
                    point.valuation_nav,
                    point.valuation_reason,
                ],
            )?;
            Ok(None)
        })?;
        match written {
            None => Ok(true),
            Some(true) => Ok(false),
            Some(false) => Err(HostError::Contract(
                "a NAV point conflicts with the one on record for its account and session",
            )),
        }
    }

    /// The account's latest recorded NAV point: its session date and
    /// cumulative flow (`None` before the first).
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a read the store refuses.
    pub fn latest_nav_point(&self, account_id: &str) -> Result<Option<(String, i64)>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            conn.query_row(
                "SELECT session_date, cumulative_flow_raw FROM runtime_nav_point WHERE account_id = ?1 ORDER BY session_date DESC LIMIT 1",
                params![account_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.into()),
            })
        })?)
    }

    /// The account's last NAV point before `session_date` (ISO): its marked value
    /// (`valuation_nav`, a decimal at the account's currency, `None` when the close was not
    /// valued), its book at cost — the day's opening the daily loss limit measures from
    /// (owner 2026-10-21) — and the corrections applied to that close since it was recorded
    /// (`runtime_nav_restatement`, generation 30: Σ `delta_raw` at the account's scale, 0 for
    /// none), which both the value and the book counted. `None` before the first.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a read the store refuses.
    pub fn nav_close_before(
        &self,
        account_id: &str,
        session_date: &str,
    ) -> Result<Option<(Option<String>, i64, i64)>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            conn.query_row(
                "SELECT p.valuation_nav, p.book_at_cost_raw, \
                 (SELECT COALESCE(SUM(r.delta_raw), 0) FROM runtime_nav_restatement r \
                  WHERE r.account_id = p.account_id AND r.session_date = p.session_date) \
                 FROM runtime_nav_point p WHERE p.account_id = ?1 AND p.session_date < ?2 \
                 ORDER BY p.session_date DESC LIMIT 1",
                params![account_id, session_date],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.into()),
            })
        })?)
    }

    /// The broker's close of the session [`Self::nav_close_before`] reads (`account_day`, its
    /// first complete broker read after the close; the newest `account_day_restatement` of it
    /// when one was approved): its 총평가금액 and scale. `None` when the broker states no close
    /// of that session (no NAV point yet, or no complete read of it).
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a read the store refuses.
    pub fn broker_close_before(
        &self,
        account_id: &str,
        session_date: &str,
    ) -> Result<Option<(i64, u8)>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            conn.query_row(
                "SELECT COALESCE((SELECT r.total_eval_raw FROM account_day_restatement r \
                   WHERE r.session = d.session AND r.account_id = d.account_id AND r.market = d.market \
                   ORDER BY r.restatement_no DESC LIMIT 1), d.total_eval_raw), \
                 COALESCE((SELECT r.scale FROM account_day_restatement r \
                   WHERE r.session = d.session AND r.account_id = d.account_id AND r.market = d.market \
                   ORDER BY r.restatement_no DESC LIMIT 1), d.scale) \
                 FROM account_day d WHERE d.account_id = ?1 AND d.session = \
                 (SELECT MAX(p.session_date) FROM runtime_nav_point p \
                  WHERE p.account_id = ?1 AND p.session_date < ?2)",
                params![account_id, session_date],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.into()),
            })
        })?)
    }

    /// When a person last changed the account's control row (`human_account_control`
    /// `updated_at_ns`: a pause, a resume, a reconcile request), and whether it is paused now;
    /// `None` when no command ever reached it.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a read the store refuses.
    pub fn control_changed_at(&self, account_id: &str) -> Result<Option<(i64, bool)>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            conn.query_row(
                "SELECT updated_at_ns, paused FROM human_account_control WHERE account_id = ?1",
                params![account_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.into()),
            })
        })?)
    }

    /// Restates this runtime's `runtime_heartbeat` row.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a lost lease or a refused row.
    pub fn write_heartbeat(
        &mut self,
        pid: u32,
        sequence: u64,
        mode: ExecutionMode,
        phase: ServiceState,
        sent_at_ns: i64,
    ) -> Result<()> {
        self.runtime_seam()?;
        let sequence = i64::try_from(sequence)
            .map_err(|_| HostError::Contract("heartbeat sequence is exhausted"))?;
        self.writer.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO runtime_heartbeat
                   (writer, pid, sequence, execution_mode, sent_at_ns, phase)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (writer) DO UPDATE SET
                   pid = excluded.pid, sequence = excluded.sequence,
                   execution_mode = excluded.execution_mode,
                   sent_at_ns = excluded.sent_at_ns, phase = excluded.phase",
                params![
                    WriterId::StockRuntime.code(),
                    i64::from(pid),
                    sequence,
                    mode.code(),
                    sent_at_ns,
                    phase.code(),
                ],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// The instant execd reported each fill of the runtime's intents
    /// `intent_ids` (`execution_events`, the `Fill` events' `occurred_at_ns`),
    /// by fill id. Read-only; never fences.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a failed read or an event document that does not parse.
    pub fn fill_instants(&self, intent_ids: &[String]) -> Result<BTreeMap<String, i64>> {
        self.runtime_seam()?;
        let bodies: Vec<String> = self.writer.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT event_json FROM execution_events WHERE intent_id = ?1 ORDER BY causal_seq",
            )?;
            let mut bodies = Vec::new();
            for intent in intent_ids {
                let rows = statement
                    .query_map(params![intent], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()?;
                bodies.extend(rows);
            }
            Ok(bodies)
        })?;
        let mut instants = BTreeMap::new();
        for body in bodies {
            let update: ExecutionUpdate = serde_json::from_str(&body)
                .map_err(|e| invalid("execution_events.event_json", e))?;
            if let OrderEvent::Fill { fill_id, .. } = &update.event {
                instants
                    .entry(fill_id.as_str().to_owned())
                    .or_insert(update.occurred_at_ns);
            }
        }
        Ok(instants)
    }
}

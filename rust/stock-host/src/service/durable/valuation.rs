//! The runner's display facts on the runtime's single writer (`runtime.sqlite`
//! generation 10, `plan/UI.md` §16 · §18 · §19): the valuation snapshot, the
//! heartbeat row, the No-Trade forward outcomes, the counterfactual arms
//! (generation 14) and the candidate tags (generation 15).
//!
//! Like telemetry (`telemetry.rs`), these ride the writer's own
//! `write_transaction`, so a row commits under the same lease check and fencing
//! token as the state it describes, and a fenced process writes none. None of
//! these tables is read back by a decision.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::params;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::sqlite::WriterId;
use stock_execution::OrderEvent;
use stock_runtime::lifecycle::ServiceState;

use super::DurableExecution;
use crate::composition::counterfactual::{ARMS_GENERATOR_VERSION, ArmKind, ArmRow};
use crate::composition::nav_history::NavPoint;
use crate::composition::valuation::{NoTradeLabel, ValuationSnapshot};
use crate::execution::ExecutionUpdate;
use crate::service::{HostError, Result};
use stock_strategy::candidate_tags::{CANDIDATE_TAGS_SCHEMA, CandidateTagsDoc};

fn invalid(field: &str, reason: impl std::fmt::Display) -> DomainError {
    DomainError::InvalidField {
        field: field.into(),
        reason: reason.to_string(),
    }
}

impl DurableExecution {
    /// Replaces the published valuation with `snapshot`, both tables, in one
    /// transaction: a reader sees one snapshot or the other, never a mix, and
    /// an instrument no longer tracked is gone rather than aging in place.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a document that does not serialise, a lost lease, or a row the
    /// table's checks refuse.
    pub fn publish_valuation(&mut self, snapshot: &ValuationSnapshot) -> Result<()> {
        self.runtime_seam()?;
        let marks = snapshot
            .marks
            .iter()
            .map(|mark| {
                serde_json::to_string(mark)
                    .map(|text| (mark, text))
                    .map_err(|e| invalid("runtime_mark.mark_json", e))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let rows = snapshot
            .rows
            .iter()
            .map(|row| {
                serde_json::to_string(&row.doc)
                    .map(|text| (row, text))
                    .map_err(|e| invalid("runtime_valuation.valuation_json", e))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let at = snapshot.published_at_ns;
        self.writer.write_transaction(|tx| {
            tx.execute("DELETE FROM runtime_mark", [])?;
            tx.execute("DELETE FROM runtime_valuation", [])?;
            let mut mark = tx.prepare(
                "INSERT INTO runtime_mark
                   (instrument_id, market, source, as_of_ns, stale, published_at_ns, mark_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for (doc, text) in &marks {
                mark.execute(params![
                    doc.instrument_id,
                    doc.market,
                    doc.source.code(),
                    doc.as_of_ns,
                    i64::from(doc.stale),
                    doc.published_at_ns,
                    text,
                ])?;
            }
            let mut valuation = tx.prepare(
                "INSERT INTO runtime_valuation
                   (scope, subject_id, market, published_at_ns, valuation_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (row, text) in &rows {
                valuation.execute(params![
                    row.scope,
                    row.subject_id,
                    row.market.code(),
                    at,
                    text
                ])?;
            }
            Ok(())
        })?;
        Ok(())
    }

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
    /// valued) and its book at cost — the day's opening the daily loss limit measures from
    /// (owner 2026-10-21). `None` before the first.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a read the store refuses.
    pub fn nav_close_before(
        &self,
        account_id: &str,
        session_date: &str,
    ) -> Result<Option<(Option<String>, i64)>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            conn.query_row(
                "SELECT valuation_nav, book_at_cost_raw FROM runtime_nav_point WHERE account_id = ?1 AND session_date < ?2 ORDER BY session_date DESC LIMIT 1",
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

    /// No-Trade records without a forward outcome, decided at or after
    /// `since_ns`, whose candidate carried a scenario ready no later than the
    /// decision — the only ones the generator can follow — oldest first, at
    /// most `limit`. Read-only; never fences.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a failed read.
    pub fn unlabeled_no_trades(&self, since_ns: i64, limit: usize) -> Result<Vec<(String, i64)>> {
        self.runtime_seam()?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        Ok(self.writer.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT r.candidate_id, r.decided_at_ns
                   FROM no_trade_record AS r
                   JOIN candidate_record AS c ON c.candidate_id = r.candidate_id
                   LEFT JOIN no_trade_outcome AS o
                     ON o.candidate_id = r.candidate_id AND o.decided_at_ns = r.decided_at_ns
                  WHERE o.candidate_id IS NULL
                    AND r.decided_at_ns >= ?1
                    AND json_extract(c.record_json, '$.ready_at_ns') IS NOT NULL
                    AND json_extract(c.record_json, '$.ready_at_ns') <= r.decided_at_ns
                  ORDER BY r.decided_at_ns, r.candidate_id
                  LIMIT ?2",
            )?;
            let rows = statement
                .query_map(params![since_ns, limit], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
            Ok(rows)
        })?)
    }

    /// Attaches each label to its record, once: a record already labelled is
    /// skipped (the table refuses a rewrite), and a label that is not strictly
    /// after its decision is refused before the transaction. Returns how many
    /// were written.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller or a label not after
    /// its decision; [`HostError::Domain`] for a lost lease or a refused row.
    pub fn record_no_trade_outcomes(&mut self, labels: &[NoTradeLabel]) -> Result<usize> {
        self.runtime_seam()?;
        let mut prepared = Vec::with_capacity(labels.len());
        for label in labels {
            if label.outcome.observed_at_ns() <= label.decided_at_ns
                || label.labeled_at_ns <= label.decided_at_ns
            {
                return Err(HostError::Contract(
                    "a forward outcome must be observed and labelled after its decision",
                ));
            }
            let text = serde_json::to_string(&label.outcome)
                .map_err(|e| invalid("no_trade_outcome.label_json", e))?;
            prepared.push((label, text));
        }
        Ok(self.writer.write_transaction(|tx| {
            let mut insert = tx.prepare(
                "INSERT INTO no_trade_outcome
                   (candidate_id, decided_at_ns, generator_version, labeled_at_ns, label_json)
                 SELECT ?1, ?2, ?3, ?4, ?5
                  WHERE NOT EXISTS (SELECT 1 FROM no_trade_outcome
                                     WHERE candidate_id = ?1 AND decided_at_ns = ?2)",
            )?;
            let mut written = 0;
            for (label, text) in &prepared {
                written += insert.execute(params![
                    label.candidate_id,
                    label.decided_at_ns,
                    label.generator_version,
                    label.labeled_at_ns,
                    text,
                ])?;
            }
            Ok(written)
        })?)
    }

    /// The arms already written per candidate decided at or after
    /// `since_ns` (`counterfactual_arm`, generation 14). Read-only; never
    /// fences.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a failed read or an arm code the table's check should have refused.
    pub fn counterfactual_arms_written(
        &self,
        since_ns: i64,
    ) -> Result<BTreeMap<String, BTreeSet<ArmKind>>> {
        self.runtime_seam()?;
        let rows: Vec<(String, String)> = self.writer.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT candidate_id, arm FROM counterfactual_arm WHERE decided_at_ns >= ?1",
            )?;
            let rows = statement
                .query_map(params![since_ns], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
            Ok(rows)
        })?;
        let mut written: BTreeMap<String, BTreeSet<ArmKind>> = BTreeMap::new();
        for (candidate, arm) in rows {
            let arm = ArmKind::from_code(&arm)
                .ok_or_else(|| invalid("counterfactual_arm.arm", format!("unknown arm {arm}")))?;
            written.entry(candidate).or_default().insert(arm);
        }
        Ok(written)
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

    /// Writes each decided arm once: an arm already written is skipped (the
    /// table refuses a rewrite), and a row not observed strictly after its
    /// decision is refused before the transaction. Returns how many were
    /// written.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller or a row observed at
    /// or before its decision; [`HostError::Domain`] for a lost lease or a row
    /// the table's checks refuse.
    pub fn record_counterfactual_arms(&mut self, rows: &[ArmRow]) -> Result<usize> {
        self.runtime_seam()?;
        let mut prepared = Vec::with_capacity(rows.len());
        for row in rows {
            if row.observed_at_ns <= row.decided_at_ns || row.labeled_at_ns < row.observed_at_ns {
                return Err(HostError::Contract(
                    "a counterfactual arm is observed and labelled after its decision",
                ));
            }
            let text = serde_json::to_string(&row.doc)
                .map_err(|e| invalid("counterfactual_arm.arm_json", e))?;
            prepared.push((row, text));
        }
        Ok(self.writer.write_transaction(|tx| {
            let mut insert = tx.prepare(
                "INSERT INTO counterfactual_arm
                   (candidate_id, arm, market, strategy_id, status, decided_at_ns,
                    observed_at_ns, labeled_at_ns, generator_version, arm_json)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
                  WHERE NOT EXISTS (SELECT 1 FROM counterfactual_arm
                                     WHERE candidate_id = ?1 AND arm = ?2)",
            )?;
            let mut written = 0;
            for (row, text) in &prepared {
                written += insert.execute(params![
                    row.candidate_id,
                    row.arm.code(),
                    row.market.code(),
                    row.strategy_id,
                    row.status.code(),
                    row.decided_at_ns,
                    row.observed_at_ns,
                    row.labeled_at_ns,
                    ARMS_GENERATOR_VERSION,
                    text,
                ])?;
            }
            Ok(written)
        })?)
    }

    /// The candidates that already have a `candidate_tag` row, among those
    /// discovered at or after `since_ns` (generation 15). Read-only; never
    /// fences.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// for a failed read.
    pub fn candidate_tags_written(&self, since_ns: i64) -> Result<BTreeSet<String>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut statement =
                conn.prepare("SELECT candidate_id FROM candidate_tag WHERE decided_at_ns >= ?1")?;
            let rows = statement
                .query_map(params![since_ns], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<BTreeSet<String>>>()?;
            Ok(rows)
        })?)
    }

    /// Writes each candidate's tag row once: a candidate that already has one
    /// is skipped (the table refuses a rewrite). A row screened before its
    /// discovery, or of another document schema, is refused before the
    /// transaction. Returns how many were written.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller or such a row;
    /// [`HostError::Domain`] for a lost lease or a row the table's checks
    /// refuse.
    pub fn record_candidate_tags(&mut self, rows: &[CandidateTagsDoc]) -> Result<usize> {
        self.runtime_seam()?;
        let mut prepared = Vec::with_capacity(rows.len());
        for row in rows {
            if row.screened_at_ns < row.decided_at_ns || row.schema != CANDIDATE_TAGS_SCHEMA {
                return Err(HostError::Contract(
                    "a candidate tag row is a candidate_tags.v1 document screened at or after its discovery",
                ));
            }
            let text =
                serde_json::to_string(row).map_err(|e| invalid("candidate_tag.tags_json", e))?;
            prepared.push((row, text));
        }
        Ok(self.writer.write_transaction(|tx| {
            let mut insert = tx.prepare(
                "INSERT INTO candidate_tag
                   (candidate_id, instrument_id, market, strategy_id, status, decided_at_ns,
                    screened_at_ns, rule, tags_json)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
                  WHERE NOT EXISTS (SELECT 1 FROM candidate_tag WHERE candidate_id = ?1)",
            )?;
            let mut written = 0;
            for (row, text) in &prepared {
                written += insert.execute(params![
                    row.candidate_id,
                    row.instrument_id,
                    row.market,
                    row.strategy_id,
                    row.status.code(),
                    row.decided_at_ns,
                    row.screened_at_ns,
                    row.rule,
                    text,
                ])?;
            }
            Ok(written)
        })?)
    }
}

//! The runner's display facts on the runtime's single writer (`runtime.sqlite`
//! generation 10, `plan/UI.md` §16 · §18 · §19): the valuation snapshot, the
//! heartbeat row and the No-Trade forward outcomes.
//!
//! Like telemetry (`telemetry.rs`), these ride the writer's own
//! `write_transaction`, so a row commits under the same lease check and fencing
//! token as the state it describes, and a fenced process writes none. None of
//! these tables is read back by a decision.

use rusqlite::params;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::sqlite::WriterId;
use stock_runtime::lifecycle::ServiceState;

use super::DurableExecution;
use crate::composition::valuation::{NoTradeLabel, ValuationSnapshot};
use crate::service::{HostError, Result};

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
}

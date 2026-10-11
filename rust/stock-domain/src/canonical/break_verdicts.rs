//! `break_verdicts.v1` — a fact-checked verdict on one session's close-ratio
//! break of one instrument, or on the session its ticker's lane changed
//! security (`IDENTITY_CHANGE`, "What a verdict is") (owner decision 2026-10-10,
//! `docs/research/2026-10-05-owner-decisions.md`: a US close-ratio break the
//! corporate-action ledger does not explain is never cut by rule; it is flagged
//! pending, checked per symbol against filings, exchange notices and news, and
//! the result is recorded here with its evidence).
//!
//! # Keyed by the permanent id
//!
//! `instrument_id` is the symbol master's permanent id (`^(KR|US)-[0-9]{9}$`)
//! the checked ticker resolved to — a verdict follows the instrument through a
//! later rename. `id_resolved_at` says at which instant
//! ([`BREAK_VERDICT_RESOLUTIONS`]): `SESSION` (the master names the ticker on
//! the session judged), `CHECK` (the master's history does not reach the
//! session — the US master begins 2026-10-02 — and the ticker resolved at the
//! check instant, the existing event-then-receipt rule of the US action
//! sources) or `LANE` (neither instant resolves it, and the ticker resolved at
//! the last bar of the D1 lane named by it — the instant the price view maps
//! that lane to an id at; a provider's history stored under a later ticker,
//! e.g. FLZH's UGRO-era bars, 2026-10-11). A writer never guesses: a ticker no
//! instant resolves, or two instants resolve to different ids, is no row. `ticker` keeps the spelling that was
//! checked (evidence, not a key). One logical verdict = (market, instrument,
//! session); a re-check is the next revision with `supersedes`, never an edit.
//!
//! # What a verdict is
//!
//! [`BREAK_VERDICT_KINDS`]: `REAL_MOVE` (a dated market event moved the price —
//! the series stays continuous), `DATA_ERROR` (a stored bar is wrong — the
//! price view cuts there until the bar is corrected), the corporate-action
//! kinds the check found (`SPLIT`, `REVERSE_SPLIT`, `SPINOFF`, `OTHER_ACTION`)
//! — those belong in `corporate_actions.v1` with their own evidence; the
//! verdict only records that the break was checked — and `IDENTITY_CHANGE`.
//!
//! `IDENTITY_CHANGE` (5a lane identity survey, lead 2026-10-11) says the bars
//! of the ticker's lane before this session are not this security's price
//! series: another company's prints under a reused ticker, or the old shares a
//! reorganization cancelled. The row's `ticker` is the lane, `session_date` is
//! the new security's first session in it, and `instrument_id` is the security
//! that took the lane over there (the lane's id now). Unlike the other kinds it
//! does not answer a close-ratio break: a lane can change company across an
//! ordinary-looking ratio (ARIS 2026-02-19, ×0.84).
//!
//! What each kind does to a series is the price view's rule
//! (`stock_data::adjust::view`), not this dataset's.
//!
//! # Clocks
//!
//! `checked_at_ns` = when the evidence was read; `available_at_ns` = when the
//! verdict became public to this system (the check instant: a fact-check is our
//! own statement); `ingested_at_ns` = our commit. A view reads a verdict only
//! from its availability (and, on the `DELIVERY` clock, its receipt) — a replay
//! of an instant before the check sees the break as pending.
//!
//! # Partitioned by year
//!
//! `market=<M>/period=<YYYY of session_date>` (`crate::lake::break_verdicts_partition`).

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray, UInt32Array};

use super::{
    Lineage, at_row, batch, codes, column, date32, date32_to_iso, i64, invalid,
    local_day_of_instant, logical_key, market_id_of, number, opt_text, opt_utf8,
    require_instrument_id, require_rows, require_text, require_ticker, text, u32, utf8,
    validate_revision,
};
use crate::arrow_schema::break_verdicts_schema;
use crate::error::DomainError;
use crate::market::MarketId;

/// Dataset name of `break_verdicts.v1`.
pub const BREAK_VERDICTS_DATASET: &str = "break_verdicts";
/// The verdicts a row may state (module doc, "What a verdict is").
pub const BREAK_VERDICT_KINDS: [&str; 7] = [
    "REAL_MOVE",
    "DATA_ERROR",
    "SPLIT",
    "REVERSE_SPLIT",
    "SPINOFF",
    "OTHER_ACTION",
    "IDENTITY_CHANGE",
];
/// How sure the checker is of the evidence.
pub const BREAK_VERDICT_CONFIDENCE: [&str; 3] = ["HIGH", "MEDIUM", "LOW"];
/// The instant the ticker was resolved to the permanent id at (module doc).
pub const BREAK_VERDICT_RESOLUTIONS: [&str; 3] = ["SESSION", "CHECK", "LANE"];

/// One verdict (`break_verdicts.v1`, [`BREAK_VERDICTS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakVerdictRow<'a> {
    /// Immutable row identity ([`break_verdict_id`]).
    pub verdict_id: &'a str,
    /// `KR` · `US`.
    pub market: &'a str,
    /// Permanent id the checked ticker resolved to as of the session.
    pub instrument_id: &'a str,
    /// The ticker as checked.
    pub ticker: &'a str,
    /// One of [`BREAK_VERDICT_RESOLUTIONS`].
    pub id_resolved_at: &'a str,
    /// The market-local session of the bar after the break.
    pub session_date: i32,
    /// One of [`BREAK_VERDICT_KINDS`].
    pub verdict: &'a str,
    /// Where the evidence is (`http(s)://…`).
    pub evidence_url: &'a str,
    /// What the evidence is (`SEC_filing`, `exchange_notice`, `news`, …).
    pub evidence_kind: &'a str,
    /// One-paragraph statement of what the evidence says.
    pub evidence_summary: &'a str,
    /// One of [`BREAK_VERDICT_CONFIDENCE`].
    pub confidence: &'a str,
    /// Who checked.
    pub checker: &'a str,
    /// Free notes of the check (the cross-checks made).
    pub notes: Option<&'a str>,
    /// Provider id (`fact_check`).
    pub source_id: &'a str,
    /// The input the row was read from (file and digest).
    pub source_revision: &'a str,
    /// When the evidence was read.
    pub checked_at_ns: i64,
    /// When the verdict became knowable (the check instant).
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `verdict_id` this row restates.
    pub supersedes: Option<&'a str>,
}

/// The `verdict_id` of a row: market, instrument, session and revision.
pub fn break_verdict_id(
    market: &str,
    instrument_id: &str,
    session_iso: &str,
    revision: u32,
) -> String {
    format!("{market}:{instrument_id}:{session_iso}:r{revision}")
}

/// Validates one `break_verdicts.v1` row.
pub fn validate_break_verdict_row(row: &BreakVerdictRow<'_>) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    require_instrument_id("instrument_id", row.instrument_id)?;
    if market_id_of(row.instrument_id)? != market {
        return Err(invalid(
            "instrument_id",
            format!(
                "{:?} is not an id of market {}",
                row.instrument_id, row.market
            ),
        ));
    }
    require_ticker("ticker", row.ticker)?;
    if !BREAK_VERDICT_RESOLUTIONS.contains(&row.id_resolved_at) {
        return Err(invalid(
            "id_resolved_at",
            format!(
                "unknown resolution instant {:?} (one of {})",
                row.id_resolved_at,
                codes(&BREAK_VERDICT_RESOLUTIONS)
            ),
        ));
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    if !BREAK_VERDICT_KINDS.contains(&row.verdict) {
        return Err(invalid(
            "verdict",
            format!(
                "unknown verdict {:?} (one of {})",
                row.verdict,
                codes(&BREAK_VERDICT_KINDS)
            ),
        ));
    }
    require_text("evidence_url", row.evidence_url)?;
    if !(row.evidence_url.starts_with("https://") || row.evidence_url.starts_with("http://"))
        || row.evidence_url.chars().any(char::is_whitespace)
    {
        return Err(invalid(
            "evidence_url",
            format!(
                "{:?} is not an http(s) URL — a verdict without a reachable source is not a \
                 verdict",
                row.evidence_url
            ),
        ));
    }
    require_text("evidence_kind", row.evidence_kind)?;
    require_text("evidence_summary", row.evidence_summary)?;
    if !BREAK_VERDICT_CONFIDENCE.contains(&row.confidence) {
        return Err(invalid(
            "confidence",
            format!(
                "unknown confidence {:?} (one of {})",
                row.confidence,
                codes(&BREAK_VERDICT_CONFIDENCE)
            ),
        ));
    }
    require_text("checker", row.checker)?;
    if let Some(notes) = row.notes {
        require_text("notes", notes)?;
    }
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    if row.checked_at_ns <= 0 {
        return Err(invalid("checked_at_ns", "not an instant"));
    }
    if local_day_of_instant(market, row.checked_at_ns) < i64::from(row.session_date) {
        return Err(invalid(
            "checked_at_ns",
            format!("is before the session {session_iso} (market-local) it judges"),
        ));
    }
    if row.available_at_ns < row.checked_at_ns {
        return Err(invalid(
            "available_at_ns",
            "knowable before the evidence was read",
        ));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    validate_revision(row.verdict_id, row.revision, row.supersedes)?;
    let expected = break_verdict_id(row.market, row.instrument_id, &session_iso, row.revision);
    if row.verdict_id != expected {
        return Err(invalid(
            "verdict_id",
            format!(
                "{:?} — the row's own fields make {expected:?}",
                row.verdict_id
            ),
        ));
    }
    Ok(())
}

/// One verdict on one instrument's session, without the revision.
pub(super) fn break_verdict_logical_key(row: &BreakVerdictRow<'_>) -> String {
    logical_key(&[row.market, row.instrument_id, &row.session_date.to_string()])
}

pub(super) struct BreakVerdictColumns<'a> {
    verdict_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    ticker: &'a StringArray,
    id_resolved_at: &'a StringArray,
    session_date: &'a Date32Array,
    verdict: &'a StringArray,
    evidence_url: &'a StringArray,
    evidence_kind: &'a StringArray,
    evidence_summary: &'a StringArray,
    confidence: &'a StringArray,
    checker: &'a StringArray,
    notes: &'a StringArray,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    checked_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> BreakVerdictColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(BreakVerdictColumns {
            verdict_id: column(batch, "verdict_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            ticker: column(batch, "ticker")?,
            id_resolved_at: column(batch, "id_resolved_at")?,
            session_date: column(batch, "session_date")?,
            verdict: column(batch, "verdict")?,
            evidence_url: column(batch, "evidence_url")?,
            evidence_kind: column(batch, "evidence_kind")?,
            evidence_summary: column(batch, "evidence_summary")?,
            confidence: column(batch, "confidence")?,
            checker: column(batch, "checker")?,
            notes: column(batch, "notes")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            checked_at_ns: column(batch, "checked_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    pub(super) fn row(&self, index: usize) -> Result<BreakVerdictRow<'a>, DomainError> {
        Ok(BreakVerdictRow {
            verdict_id: text(self.verdict_id, index, "verdict_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            ticker: text(self.ticker, index, "ticker")?,
            id_resolved_at: text(self.id_resolved_at, index, "id_resolved_at")?,
            session_date: number(self.session_date, index, "session_date")?,
            verdict: text(self.verdict, index, "verdict")?,
            evidence_url: text(self.evidence_url, index, "evidence_url")?,
            evidence_kind: text(self.evidence_kind, index, "evidence_kind")?,
            evidence_summary: text(self.evidence_summary, index, "evidence_summary")?,
            confidence: text(self.confidence, index, "confidence")?,
            checker: text(self.checker, index, "checker")?,
            notes: opt_text(self.notes, index),
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            checked_at_ns: number(self.checked_at_ns, index, "checked_at_ns")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
        })
    }
}

/// Hands every row of a committed `break_verdicts.v1` batch to `visit`, in
/// batch order, after the same per-row validation a commit runs — the
/// reader's side (a row that no longer validates is an error, never skipped).
pub fn visit_break_verdict_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&BreakVerdictRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = BreakVerdictColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_break_verdict_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of a `break_verdicts.v1` batch.
pub fn validate_break_verdicts_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_break_verdicts_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `break_verdicts.v1` batch of one commit
/// request, plus one row per (logical verdict, revision) and in-request
/// lineage.
pub fn validate_break_verdicts_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = BreakVerdictColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_break_verdict_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.verdict_id,
                break_verdict_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("verdict_id")
}

/// Encodes `break_verdicts.v1` rows (validated first, then as a batch).
pub fn break_verdicts_batch(rows: &[BreakVerdictRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_break_verdict_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns = vec![
        utf8(rows.iter().map(|row| row.verdict_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.ticker)),
        utf8(rows.iter().map(|row| row.id_resolved_at)),
        date32(rows.iter().map(|row| row.session_date)),
        utf8(rows.iter().map(|row| row.verdict)),
        utf8(rows.iter().map(|row| row.evidence_url)),
        utf8(rows.iter().map(|row| row.evidence_kind)),
        utf8(rows.iter().map(|row| row.evidence_summary)),
        utf8(rows.iter().map(|row| row.confidence)),
        utf8(rows.iter().map(|row| row.checker)),
        opt_utf8(rows.iter().map(|row| row.notes)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        i64(rows.iter().map(|row| row.checked_at_ns)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
    ];
    let encoded = batch(break_verdicts_schema(), columns)?;
    validate_break_verdicts_batch(&encoded)?;
    Ok(encoded)
}

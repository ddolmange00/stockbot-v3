//! `stockctl paper restate-day` — a paper account's recorded session close corrected, append-only,
//! while the platform is stopped (정민님 2026-10-28 08:1x KST 승인, runtime generation 31: the
//! US-PAPER-1 close of 2026-10-27 was read at 05:00 KST, before KIS's overnight batch handed the
//! cash its expired and cancelled buys held back to 주문가능현금 — 97,655.19 recorded, 98,281.29
//! once the batch had run).
//!
//! ```text
//! stockctl paper restate-day <state-dir> --file <restate.json> [--check]
//! ```
//!
//! The file ([`RESTATE_DAY_SCHEMA`]) names each close by its session, account and market, with
//! the figures the recorded row holds (`original` — the guard: the row must still say exactly
//! that, scale included, or nothing is written), the figures it should have held (`restated`),
//! who approved it and why. In **one** transaction under the runtime's writer lease
//! (`runtime.sqlite` of `<state-dir>`, this build's generation only, a held lease refused —
//! `stockctl packages`' rules) each close gets one `account_day_restatement` row
//! (`day_records::restate_account_day`); `account_day` keeps what was recorded. A close whose
//! newest correction already states the file's figures, approval and cause writes nothing
//! (`UNCHANGED`), so a second run — an install resumed — is a no-op. A close the file's guard
//! does not match refuses the whole file. `--check` runs the same in a transaction that is rolled
//! back and prints what it would have written.
//!
//! One JSON line is printed: `{"verb":"paper.restate-day","ok":true,…}` or
//! `{"verb":"paper.restate-day","ok":false,"reason":<code>,"detail":…}`.

use std::path::Path;

use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_domain::error::DomainError;
use stock_domain::sqlite::day_records::{self, AccountDayCorrection, Written};
use stock_domain::sqlite::{self, LeaseClock};

use crate::packages::{self, PackagesError};

/// The verb `stockctl` prints.
pub const VERB: &str = "paper.restate-day";

/// The file's `schema`.
pub const RESTATE_DAY_SCHEMA: &str = "stock_account_day_restatement.v1";

/// The file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestateDayFile {
    /// [`RESTATE_DAY_SCHEMA`].
    pub schema: String,
    /// The closes, in order.
    pub days: Vec<DayDecl>,
}

/// A close's figures, `raw × 10^-scale` at the declaration's `scale`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DayFigures {
    /// 총평가금액.
    pub total_eval_raw: i64,
    /// The row's cash.
    pub cash_raw: i64,
    /// 주문가능현금, when the row states one.
    pub orderable_raw: Option<i64>,
}

/// One close of the file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayDecl {
    /// The account.
    pub account_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// The session, `YYYY-MM-DD`.
    pub session: String,
    /// The recorded row's money scale.
    pub scale: u8,
    /// What the recorded row says (the guard).
    pub original: DayFigures,
    /// What it should have said.
    pub restated: DayFigures,
    /// Who approved the correction, and when — one line.
    pub approval: String,
    /// Why the recorded close was wrong — one line.
    pub cause: String,
}

/// What one close came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DayOutcome {
    /// The account.
    pub account_id: String,
    /// Its market.
    pub market: String,
    /// The session.
    pub session: String,
    /// `RESTATED` or `UNCHANGED`.
    pub outcome: &'static str,
    /// The correction's number (1, 2, … per close).
    pub restatement_no: i64,
    /// The close's total before (the recorded row's, or its newest correction's), as a decimal.
    pub total_before: String,
    /// The close's total now, as a decimal.
    pub total_after: String,
}

/// What `stockctl paper restate-day` did, or — with `--check` — would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestateDayReport {
    /// The file.
    pub runtime: String,
    /// Its generation (this build's).
    pub generation: i64,
    /// `--check`: nothing written.
    pub check: bool,
    /// The instant the rows carry.
    pub at_ns: i64,
    /// Every close of the file.
    pub days: Vec<DayOutcome>,
}

/// Why `stockctl paper restate-day` did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum RestateDayError {
    /// The command line.
    #[error("{0}")]
    Usage(String),
    /// The restate file.
    #[error("{0}")]
    File(String),
    /// The file, its generation, the lease, the clock or the storage (`stockctl packages`' rules).
    #[error(transparent)]
    Runtime(#[from] PackagesError),
    /// A close the file names is not as its guard says, or the store refused the correction:
    /// nothing was written.
    #[error("{0}; nothing was written")]
    Refused(String),
    /// A storage failure under the lease.
    #[error("runtime.sqlite: {0}")]
    Storage(DomainError),
    /// The command finished, but the lease was not released.
    #[error("{outcome}, but runtime.sqlite's writer lease was not released: {error}")]
    LeaseRelease {
        /// What the command did.
        outcome: String,
        /// Why the release failed.
        error: DomainError,
    },
}

impl RestateDayError {
    /// The stable code printed as `reason`.
    pub fn code(&self) -> &'static str {
        match self {
            RestateDayError::Usage(_) => "USAGE",
            RestateDayError::File(_) => "FILE",
            RestateDayError::Runtime(error) => error.code(),
            RestateDayError::Refused(_) => "DAY_RESTATE_REFUSED",
            RestateDayError::Storage(_) => "STORAGE",
            RestateDayError::LeaseRelease { .. } => "LEASE_RELEASE",
        }
    }
}

/// `stockctl paper restate-day` (module doc).
///
/// # Errors
///
/// [`RestateDayError`]: a file that does not read or validate; a `runtime.sqlite` that is
/// missing, of another generation or whose lease is held; a close whose recorded row is not as
/// the file's guard says, or a correction the store refuses (nothing written); a storage
/// failure; the lease not released.
pub fn restate_day(
    state_dir: &Path,
    file: &Path,
    check: bool,
    clock: &dyn LeaseClock,
) -> Result<RestateDayReport, RestateDayError> {
    let planned = read_file(file)?;
    let runtime = state_dir.join("runtime.sqlite");
    if !runtime.is_file() {
        return Err(PackagesError::RuntimeDbMissing {
            path: runtime.display().to_string(),
            detail: "does not exist",
        }
        .into());
    }
    let (mut claim, at_ns) = packages::claim_runtime_writer(&runtime, clock)?;
    let outcome = write(&mut claim.writer, &runtime, &planned, check, at_ns);
    match claim.release() {
        Ok(()) => outcome,
        Err(error) => Err(RestateDayError::LeaseRelease {
            outcome: match &outcome {
                Ok(report) if report.check => "checked, nothing written".to_owned(),
                Ok(report) => format!(
                    "{} close(s) restated and committed",
                    report
                        .days
                        .iter()
                        .filter(|day| day.outcome == "RESTATED")
                        .count()
                ),
                Err(refusal) => format!("the command was refused ({}): {refusal}", refusal.code()),
            },
            error,
        }),
    }
}

/// Reads and checks the file before the lease is claimed.
///
/// # Errors
///
/// [`RestateDayError::File`] for a file that does not read, parse or validate.
pub fn read_file(path: &Path) -> Result<Vec<DayDecl>, RestateDayError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| RestateDayError::File(format!("read {}: {error}", path.display())))?;
    let file: RestateDayFile = serde_json::from_str(&text)
        .map_err(|error| RestateDayError::File(format!("{}: {error}", path.display())))?;
    if file.schema != RESTATE_DAY_SCHEMA {
        return Err(RestateDayError::File(format!(
            "{}: schema `{}`, this build reads `{RESTATE_DAY_SCHEMA}`",
            path.display(),
            file.schema
        )));
    }
    if file.days.is_empty() {
        return Err(RestateDayError::File(format!(
            "{}: no close to restate",
            path.display()
        )));
    }
    for day in &file.days {
        let refuse = |why: &str| {
            RestateDayError::File(format!(
                "{} {} {}: {why}",
                day.account_id, day.market, day.session
            ))
        };
        if day.scale > 18 {
            return Err(refuse("scale must be 0..=18"));
        }
        if day.approval.trim().is_empty() || day.approval.chars().count() > 256 {
            return Err(refuse(
                "approval must say who approved it and when, in at most 256 characters",
            ));
        }
        if day.cause.trim().is_empty() || day.cause.chars().count() > 1000 {
            return Err(refuse("cause must say why, in at most 1,000 characters"));
        }
        if day.original == day.restated {
            return Err(refuse("the restated figures are the original's"));
        }
    }
    Ok(file.days)
}

/// Under the lease: every close in one transaction — committed, or with `check` rolled back.
fn write(
    db: &mut sqlite::WriterConnection,
    runtime: &Path,
    planned: &[DayDecl],
    check: bool,
    at_ns: i64,
) -> Result<RestateDayReport, RestateDayError> {
    let mut outcome: Option<Result<Vec<DayOutcome>, RestateDayError>> = None;
    let written = db.write_transaction(|tx| {
        let mut days = Vec::new();
        for day in planned {
            match restate_one(tx, day, at_ns) {
                Ok(done) => days.push(done),
                Err(error) => {
                    outcome = Some(Err(error));
                    return Err(rolled_back());
                }
            }
        }
        if check {
            outcome = Some(Ok(days));
            return Err(rolled_back());
        }
        Ok(days)
    });
    let days = match (written, outcome) {
        (Ok(days), _) | (Err(_), Some(Ok(days))) => days,
        (Err(_), Some(Err(error))) => return Err(error),
        (Err(error), None) => return Err(RestateDayError::Storage(error)),
    };
    Ok(RestateDayReport {
        runtime: runtime.display().to_string(),
        generation: sqlite::RUNTIME_SCHEMA_VERSION,
        check,
        at_ns,
        days,
    })
}

/// The error a transaction is rolled back with on purpose (a refusal, or `--check`).
fn rolled_back() -> DomainError {
    DomainError::InvalidField {
        field: VERB.to_owned(),
        reason: "rolled back".to_owned(),
    }
}

/// One close: its recorded row checked against the guard, the correction appended.
fn restate_one(
    tx: &Transaction<'_>,
    day: &DayDecl,
    at_ns: i64,
) -> Result<DayOutcome, RestateDayError> {
    let name = format!("{} {} {}", day.account_id, day.market, day.session);
    let recorded = day_records::account_day(tx, &day.session, &day.account_id, &day.market)
        .map_err(RestateDayError::Storage)?
        .ok_or_else(|| RestateDayError::Refused(format!("{name}: no recorded close")))?;
    let stored = DayFigures {
        total_eval_raw: recorded.total_eval_raw,
        cash_raw: recorded.cash_raw,
        orderable_raw: recorded.orderable_raw,
    };
    if recorded.scale != day.scale || stored != day.original {
        return Err(RestateDayError::Refused(format!(
            "{name}: the recorded close is not the file's original — recorded {} (scale {}), \
             the file's {} (scale {})",
            json!(stored),
            recorded.scale,
            json!(day.original),
            day.scale
        )));
    }
    let before =
        day_records::account_day_restatements(tx, &day.session, &day.account_id, &day.market)
            .map_err(RestateDayError::Storage)?
            .pop()
            .map_or(recorded.total_eval_raw, |newest| {
                newest.correction.total_eval_raw
            });
    let (written, restatement_no) = day_records::restate_account_day(
        tx,
        &AccountDayCorrection {
            session: day.session.clone(),
            account_id: day.account_id.clone(),
            market: day.market.clone(),
            scale: day.scale,
            total_eval_raw: day.restated.total_eval_raw,
            cash_raw: day.restated.cash_raw,
            orderable_raw: day.restated.orderable_raw,
            approval: day.approval.clone(),
            cause: day.cause.clone(),
            applied_at_ns: at_ns,
        },
    )
    .map_err(|error| RestateDayError::Refused(format!("{name}: {error}")))?;
    Ok(DayOutcome {
        account_id: day.account_id.clone(),
        market: day.market.clone(),
        session: day.session.clone(),
        outcome: match written {
            Written::Unchanged => "UNCHANGED",
            Written::Inserted | Written::Updated => "RESTATED",
        },
        restatement_no,
        total_before: shown(before, day.scale),
        total_after: shown(day.restated.total_eval_raw, day.scale),
    })
}

/// `(982812890, 4)` → `"98281.2890"`.
fn shown(raw: i64, scale: u8) -> String {
    let sign = if raw < 0 { "-" } else { "" };
    let digits = raw.unsigned_abs().to_string();
    let scale = usize::from(scale);
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{sign}{whole}.{fraction}")
}

/// The command's one JSON line.
///
/// # Errors
///
/// A report that does not serialize (none does).
pub fn render(
    outcome: &Result<RestateDayReport, RestateDayError>,
) -> Result<String, serde_json::Error> {
    let line = match outcome {
        Ok(report) => {
            let mut line = json!({ "verb": VERB, "ok": true });
            if let (Value::Object(line), Value::Object(fields)) =
                (&mut line, serde_json::to_value(report)?)
            {
                line.extend(fields);
            }
            line
        }
        Err(error) => json!({
            "verb": VERB,
            "ok": false,
            "reason": error.code(),
            "detail": error.to_string(),
        }),
    };
    serde_json::to_string(&line)
}

#[cfg(test)]
mod tests {
    use super::shown;

    #[test]
    fn figures_print_exactly() {
        assert_eq!(shown(982_812_890, 4), "98281.2890");
        assert_eq!(shown(976_551_890, 4), "97655.1890");
        assert_eq!(shown(-5, 4), "-0.0005");
        assert_eq!(shown(96_657_962, 0), "96657962");
    }
}

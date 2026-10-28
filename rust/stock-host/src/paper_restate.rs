//! `stockctl paper restate-fill` — a fill the runtime's ledger took at a wrong price, set to the
//! price and fee it filled at, while the platform is stopped (정민님 2026-10-27, runtime
//! generation 30: the 10-26 US paper notice's point-less `CNTG_UNPR` was read without its four
//! implied places, so PAX's protective sell of 288 entered the ledger at 100,000.0000 instead of
//! 10.0000 — ledger cash $28.77M, realized +$28.72M, the 10-26 close $28.82M).
//!
//! ```text
//! stockctl paper restate-fill <state-dir> --file <restate.json> [--check]
//! ```
//!
//! The file ([`RESTATE_SCHEMA`]) names each fill by its lot event's id, with the price and the
//! fee it filled at and the evidence (`source`) — a named fill, or an unnamed step
//! (`unnamed:<order>:<cumulative>`: shares only the broker's daily-order row counted, booked
//! with the plan's fee budget for a fee; KR-PAPER-1 2026-10-22·23, 정민님 2026-10-28). For each,
//! in **one** transaction under the runtime's writer lease (`runtime.sqlite` of `<state-dir>`,
//! this build's generation only, a held lease refused — `stockctl packages`' rules):
//!
//! * the price: a `FILL_PRICE` restatement ([`Restatement::FillPrice`]) — every rebuild of the
//!   lot book replays the fill at it;
//! * the fee: a `LOT_FEE` restatement of the fill on its lot ([`Restatement::LotFee`]);
//! * the account's capital columns replayed from the books (cash and realized P&L move by the
//!   change; the broker's restatement term does not);
//! * every session close of the account at or after the fill's instant that counted the fill
//!   otherwise gets one `runtime_nav_restatement` row: what it counted of the fill set to what
//!   it is now — the fill's restatements applied after the close was recorded (and after an
//!   earlier run's correction of it), replayed out ([`close_changes`]). A close that already
//!   counted the fill as restated (KR-PAPER-1 10-27: a fee given back that the runner zeroed
//!   after that close) gets none. The close itself stays as recorded (`runtime_nav_point` is
//!   immutable); its reader adds the rows (`nav_close_before`, the daily loss limit's opening).
//!
//! The lot event, execd's fill row and the order's record keep what was received. A fill whose
//! price and fee are already the file's writes nothing (`UNCHANGED`), so a second run — an
//! install resumed — is a no-op. A statement the ledger refuses refuses the whole file, nothing
//! written. `--check` runs the same in a transaction that is rolled back and prints what it
//! would have written.
//!
//! One JSON line is printed: `{"verb":"paper.restate-fill","ok":true,…}` or
//! `{"verb":"paper.restate-fill","ok":false,"reason":<code>,"detail":…}`.

use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price};
use stock_domain::sqlite::{self, LeaseClock};
use stock_execution::{FillAllocator, LotId};
use stock_position::FillId;

use crate::execution::{Restatement, restated_prices};
use crate::packages::{self, PackagesError};

/// The verb `stockctl` prints.
pub const VERB: &str = "paper.restate-fill";

/// The file's `schema`.
pub const RESTATE_SCHEMA: &str = "stock_fill_restatement.v1";

/// The file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestateFile {
    /// [`RESTATE_SCHEMA`].
    pub schema: String,
    /// The fills, in order.
    pub fills: Vec<FillDecl>,
}

/// One fill of the file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FillDecl {
    /// The account whose ledger took it.
    pub account_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// The lot event's fill id (`execution_lot_events.fill_id`).
    pub fill_id: String,
    /// The price it filled at, a decimal at the lot event's price scale.
    pub price: String,
    /// Its fee at that price, a decimal at the account's money scale.
    pub fee: String,
    /// Why: the broker's record and anything else the price is read from.
    pub source: String,
}

/// What one fill came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FillOutcome {
    /// The account.
    pub account_id: String,
    /// The fill.
    pub fill_id: String,
    /// `RESTATED` or `UNCHANGED`.
    pub outcome: &'static str,
    /// The price the book replayed the fill at before.
    pub price_before: String,
    /// The price it replays it at now.
    pub price_after: String,
    /// The account's realized P&L change, at its money scale.
    pub realized_change: String,
    /// The session closes corrected, by date.
    pub closes: Vec<String>,
}

/// What `stockctl paper restate-fill` did, or — with `--check` — would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestateReport {
    /// The file.
    pub runtime: String,
    /// Its generation (this build's).
    pub generation: i64,
    /// `--check`: nothing written.
    pub check: bool,
    /// The instant the rows carry.
    pub at_ns: i64,
    /// Every fill of the file.
    pub fills: Vec<FillOutcome>,
}

/// Why `stockctl paper restate-fill` did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum RestateError {
    /// The command line.
    #[error("{0}")]
    Usage(String),
    /// The restate file.
    #[error("{0}")]
    File(String),
    /// The file, its generation, the lease, the clock or the storage (`stockctl packages`' rules).
    #[error(transparent)]
    Runtime(#[from] PackagesError),
    /// The ledger refused a statement: nothing was written.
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

impl RestateError {
    /// The stable code printed as `reason`.
    pub fn code(&self) -> &'static str {
        match self {
            RestateError::Usage(_) => "USAGE",
            RestateError::File(_) => "FILE",
            RestateError::Runtime(error) => error.code(),
            RestateError::Refused(_) => "FILL_RESTATE_REFUSED",
            RestateError::Storage(_) => "STORAGE",
            RestateError::LeaseRelease { .. } => "LEASE_RELEASE",
        }
    }
}

/// One fill, read and checked before the lease is claimed.
struct Planned {
    account: String,
    instrument: InstrumentId,
    fill_id: FillId,
    price: Price,
    fee: Money,
    source: String,
}

/// `stockctl paper restate-fill` (module doc).
///
/// # Errors
///
/// [`RestateError`]: a file that does not read or validate; a `runtime.sqlite` that is missing,
/// of another generation or whose lease is held; a statement the ledger refuses (nothing
/// written); a storage failure; the lease not released.
pub fn restate_fill(
    state_dir: &Path,
    file: &Path,
    check: bool,
    clock: &dyn LeaseClock,
) -> Result<RestateReport, RestateError> {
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
        Err(error) => Err(RestateError::LeaseRelease {
            outcome: match &outcome {
                Ok(report) if report.check => "checked, nothing written".to_owned(),
                Ok(report) => format!("{} fill(s) restated and committed", restated(report)),
                Err(refusal) => format!("the command was refused ({}): {refusal}", refusal.code()),
            },
            error,
        }),
    }
}

fn restated(report: &RestateReport) -> usize {
    report
        .fills
        .iter()
        .filter(|fill| fill.outcome == "RESTATED")
        .count()
}

fn read_file(path: &Path) -> Result<Vec<Planned>, RestateError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| RestateError::File(format!("read {}: {error}", path.display())))?;
    let file: RestateFile = serde_json::from_str(&text)
        .map_err(|error| RestateError::File(format!("{}: {error}", path.display())))?;
    if file.schema != RESTATE_SCHEMA {
        return Err(RestateError::File(format!(
            "{}: schema `{}`, this build reads `{RESTATE_SCHEMA}`",
            path.display(),
            file.schema
        )));
    }
    if file.fills.is_empty() {
        return Err(RestateError::File(format!(
            "{}: no fill to restate",
            path.display()
        )));
    }
    file.fills
        .into_iter()
        .map(|fill| {
            let refuse = |why: String| RestateError::File(format!("{}: {why}", fill.fill_id));
            let (price_raw, price_scale) =
                decimal(&fill.price).ok_or_else(|| refuse(format!("price `{}`", fill.price)))?;
            let (fee_raw, fee_scale) =
                decimal(&fill.fee).ok_or_else(|| refuse(format!("fee `{}`", fill.fee)))?;
            if price_raw <= 0 || fee_raw < 0 {
                return Err(refuse(
                    "a price must be positive, a fee not negative".to_owned(),
                ));
            }
            if fill.source.trim().is_empty() || fill.source.len() > 1000 {
                return Err(refuse(
                    "source must say why, in at most 1,000 bytes".to_owned(),
                ));
            }
            Ok(Planned {
                account: fill.account_id.clone(),
                instrument: InstrumentId::new(fill.instrument_id.clone())
                    .map_err(|error| refuse(error.to_string()))?,
                fill_id: FillId::new(fill.fill_id.clone())
                    .map_err(|error| refuse(error.to_string()))?,
                price: Price::new(price_raw, price_scale)
                    .map_err(|error| refuse(error.to_string()))?,
                fee: Money::new(fee_raw, fee_scale).map_err(|error| refuse(error.to_string()))?,
                source: fill.source.clone(),
            })
        })
        .collect()
}

/// Under the lease: every fill in one transaction — committed, or with `check` rolled back.
fn write(
    db: &mut sqlite::WriterConnection,
    runtime: &Path,
    planned: &[Planned],
    check: bool,
    at_ns: i64,
) -> Result<RestateReport, RestateError> {
    let mut outcome: Option<Result<Vec<FillOutcome>, RestateError>> = None;
    let written = db.write_transaction(|tx| {
        let mut fills = Vec::new();
        for fill in planned {
            match restate_one(tx, fill, at_ns) {
                Ok(done) => fills.push(done),
                Err(error) => {
                    outcome = Some(Err(error));
                    return Err(rolled_back());
                }
            }
        }
        if check {
            outcome = Some(Ok(fills));
            return Err(rolled_back());
        }
        Ok(fills)
    });
    let fills = match (written, outcome) {
        (Ok(fills), _) => fills,
        (Err(_), Some(Ok(fills))) => fills,
        (Err(_), Some(Err(error))) => return Err(error),
        (Err(error), None) => return Err(RestateError::Storage(error)),
    };
    Ok(RestateReport {
        runtime: runtime.display().to_string(),
        generation: sqlite::RUNTIME_SCHEMA_VERSION,
        check,
        at_ns,
        fills,
    })
}

/// The error a transaction is rolled back with on purpose (a refusal, or `--check`).
fn rolled_back() -> DomainError {
    DomainError::InvalidField {
        field: "paper.restate-fill".to_owned(),
        reason: "rolled back".to_owned(),
    }
}

fn storage(error: impl std::fmt::Display) -> RestateError {
    RestateError::Storage(DomainError::InvalidField {
        field: "runtime.sqlite".to_owned(),
        reason: error.to_string(),
    })
}

/// One fill: its price and fee restated, the account replayed, its later closes corrected.
fn restate_one(
    tx: &Transaction<'_>,
    fill: &Planned,
    at_ns: i64,
) -> Result<FillOutcome, RestateError> {
    let account = fill.account.as_str();
    let refuse = |why: String| RestateError::Refused(format!("{account} {}: {why}", fill.fill_id));
    let (scale, realized_before): (u8, i64) = tx
        .query_row(
            "SELECT scale, realized_pnl_raw FROM execution_accounts WHERE account_id=?1",
            [account],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(storage)?
        .ok_or_else(|| refuse("no capital account".to_owned()))?;
    if fill.fee.scale() != scale {
        return Err(refuse(format!(
            "fee at scale {}, the account's is {scale}",
            fill.fee.scale()
        )));
    }
    let event: Option<(String, i64, u8)> = tx
        .query_row(
            "SELECT allocator_json, price_raw, price_scale FROM execution_lot_events \
             WHERE account_id=?1 AND instrument_id=?2 AND fill_id=?3",
            params![account, fill.instrument.as_str(), fill.fill_id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(storage)?;
    let Some((allocator, recorded_raw, recorded_scale)) = event else {
        return Err(refuse(format!(
            "no lot event of {} names the fill",
            fill.instrument
        )));
    };
    let allocator: FillAllocator = serde_json::from_str(&allocator).map_err(storage)?;
    let lots: Vec<LotId> = allocator
        .applied(&fill.fill_id)
        .unwrap_or_default()
        .iter()
        .filter_map(|row| row.lot_id().cloned())
        .collect();
    let [lot_id] = lots.as_slice() else {
        return Err(refuse(format!(
            "the fill is on {} lots; its fee names one",
            lots.len()
        )));
    };
    let before = match restated_prices(tx, account)
        .map_err(storage)?
        .remove(fill.fill_id.as_str())
    {
        Some(restated) => restated,
        None => Price::new(recorded_raw, recorded_scale).map_err(storage)?,
    };
    // When the fill reached the runtime: the closes recorded from then on counted it. A named
    // fill: its Fill event. An unnamed step (`unnamed:<order>:<cumulative>` — shares only the
    // broker's daily-order row counted, no fill notice, so no Fill event names it; KR-PAPER-1
    // 2026-10-22·23): the event whose broker row booked it, the instant execd observed that row
    // (`execution::unnamed_step_instants`, the instant the desk dates the step by).
    let filled_at: Option<i64> = tx
        .query_row(
            "SELECT min(e.occurred_at_ns) FROM execution_events e \
             JOIN execution_intents i ON i.intent_id = e.intent_id \
             WHERE i.account_id = ?1 AND json_extract(e.event_json, '$.event.Fill.fill_id') = ?2",
            params![account, fill.fill_id.as_str()],
            |r| r.get(0),
        )
        .map_err(storage)?;
    let filled_at = match filled_at {
        Some(at) => at,
        None if fill
            .fill_id
            .as_str()
            .starts_with(stock_execution::UNNAMED_FILL_PREFIX) =>
        {
            crate::execution::unnamed_step_instants(tx, account)
                .map_err(storage)?
                .get(fill.fill_id.as_str())
                .copied()
                .ok_or_else(|| {
                    refuse("no broker row of its order booked the unnamed step".to_owned())
                })?
        }
        None => return Err(refuse("no Fill event names the fill".to_owned())),
    };
    let done = crate::execution::restate(
        tx,
        account,
        &[
            Restatement::FillPrice {
                instrument: fill.instrument.clone(),
                fill_id: fill.fill_id.clone(),
                price: fill.price,
            },
            Restatement::LotFee {
                instrument: fill.instrument.clone(),
                lot_id: lot_id.clone(),
                fill_id: fill.fill_id.clone(),
                fee: fill.fee,
            },
        ],
        at_ns,
        &fill.source,
        at_ns,
    )
    .map_err(|error| refuse(error.to_string()))?;
    if !done.refused.is_empty() {
        return Err(refuse(done.refused.join("; ")));
    }
    let realized_after: i64 = tx
        .query_row(
            "SELECT realized_pnl_raw FROM execution_accounts WHERE account_id=?1",
            [account],
            |r| r.get(0),
        )
        .map_err(storage)?;
    let change = realized_after
        .checked_sub(realized_before)
        .ok_or_else(|| refuse("the realized change overflows".to_owned()))?;
    let mut closes = Vec::new();
    if done.written > 0 {
        let seq: i64 = tx
            .query_row(
                "SELECT max(restatement_seq) FROM execution_restatements WHERE account_id=?1",
                [account],
                |r| r.get(0),
            )
            .map_err(storage)?;
        for (session_date, delta) in close_changes(tx, fill, scale, filled_at)? {
            tx.execute(
                "INSERT INTO runtime_nav_restatement (restatement_seq, account_id, session_date, \
                 scale, delta_raw, applied_at_ns, source) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![seq, account, session_date, scale, delta, at_ns, fill.source],
            )
            .map_err(storage)?;
            closes.push(session_date);
        }
    }
    Ok(FillOutcome {
        account_id: fill.account.clone(),
        fill_id: fill.fill_id.as_str().to_owned(),
        outcome: if done.written > 0 {
            "RESTATED"
        } else {
            "UNCHANGED"
        },
        price_before: shown(before.raw(), before.scale()),
        price_after: shown(fill.price.raw(), fill.price.scale()),
        realized_change: shown(change, scale),
        closes,
    })
}

/// What each session close of the account at or after the fill's instant counted of the fill,
/// set to what it is now: `(session_date, delta)` at the account's money `scale`, for each close
/// the change moves. A close counted the fill as its restatements stood when the close was
/// recorded (`recorded_at_ns`) and as an earlier run's correction of that close for this fill
/// (a `runtime_nav_restatement` row naming one of its restatements) set it since — so what it
/// did not count is the fill's rows applied after both: this run's, and any the runner wrote
/// after the close without correcting it. Its count is the instrument's books replayed without
/// those rows ([`crate::execution::realized_skipping`]). KR-PAPER-1 2026-10-27: the 10-27 close
/// counted 028670's fee-table fees, the runner's zero corrections came 3.5 h after it, so giving
/// the fees back moves that close by nothing.
fn close_changes(
    tx: &Transaction<'_>,
    fill: &Planned,
    scale: u8,
    filled_at: i64,
) -> Result<Vec<(String, i64)>, RestateError> {
    let account = fill.account.as_str();
    let refuse = |why: String| RestateError::Refused(format!("{account} {}: {why}", fill.fill_id));
    let rows: Vec<(i64, i64)> = tx
        .prepare(
            "SELECT restatement_seq, applied_at_ns FROM execution_restatements \
             WHERE account_id=?1 AND fill_id=?2 AND kind IN ('FILL_PRICE','LOT_FEE')",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![account, fill.fill_id.as_str()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect()
        })
        .map_err(storage)?;
    let closes: Vec<(String, i64)> = tx
        .prepare(
            "SELECT session_date, recorded_at_ns FROM runtime_nav_point \
             WHERE account_id=?1 AND closed_at_ns >= ?2 ORDER BY session_date",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![account, filled_at], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .map_err(storage)?;
    let (now, now_scale) = crate::execution::realized_skipping(
        tx,
        account,
        &fill.instrument,
        &std::collections::BTreeSet::new(),
    )
    .map_err(storage)?;
    let now = at_scale(now, now_scale, scale)
        .ok_or_else(|| refuse(format!("realized P&L off the account's scale {scale}")))?;
    let mut changes = Vec::new();
    for (session_date, recorded_at) in closes {
        let corrected: Option<i64> = tx
            .query_row(
                "SELECT max(r.applied_at_ns) FROM runtime_nav_restatement n \
                 JOIN execution_restatements r ON r.restatement_seq = n.restatement_seq \
                 WHERE n.account_id=?1 AND n.session_date=?2 AND r.account_id=?1 \
                 AND r.fill_id=?3",
                params![account, session_date, fill.fill_id.as_str()],
                |r| r.get(0),
            )
            .map_err(storage)?;
        let counted_at = corrected.map_or(recorded_at, |at| at.max(recorded_at));
        let skip: std::collections::BTreeSet<i64> = rows
            .iter()
            .filter(|(_, applied_at)| *applied_at > counted_at)
            .map(|(seq, _)| *seq)
            .collect();
        if skip.is_empty() {
            continue;
        }
        let (counted, counted_scale) =
            crate::execution::realized_skipping(tx, account, &fill.instrument, &skip)
                .map_err(storage)?;
        let counted = at_scale(counted, counted_scale, scale)
            .ok_or_else(|| refuse(format!("realized P&L off the account's scale {scale}")))?;
        let delta = i64::try_from(now - counted)
            .map_err(|_| refuse("the close's change overflows".to_owned()))?;
        if delta != 0 {
            changes.push((session_date, delta));
        }
    }
    Ok(changes)
}

/// `raw` at scale `from` restated at `to`: exact, `None` when it is not (or overflows).
fn at_scale(raw: i128, from: u8, to: u8) -> Option<i128> {
    if from <= to {
        raw.checked_mul(10_i128.checked_pow(u32::from(to - from))?)
    } else {
        let divisor = 10_i128.checked_pow(u32::from(from - to))?;
        (raw % divisor == 0).then(|| raw / divisor)
    }
}

/// `"10.0000"` → `(100000, 4)`: an optional sign, digits, an optional point and digits — the
/// scale is the digits after the point. `None` for anything else.
fn decimal(text: &str) -> Option<(i64, u8)> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (body.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let scale = u8::try_from(fraction.len())
        .ok()
        .filter(|scale| *scale <= 18)?;
    let raw: i64 = format!("{whole}{fraction}").parse().ok()?;
    Some((if negative { -raw } else { raw }, scale))
}

/// `(100000, 4)` → `"10.0000"`.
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
pub fn render(outcome: &Result<RestateReport, RestateError>) -> Result<String, serde_json::Error> {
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
    use super::{decimal, shown};

    #[test]
    fn decimals_read_and_print_exactly() {
        assert_eq!(decimal("10.0000"), Some((100_000, 4)));
        assert_eq!(decimal("7.3155"), Some((73_155, 4)));
        assert_eq!(decimal("-0.5"), Some((-5, 1)));
        assert_eq!(decimal("288"), Some((288, 0)));
        for bad in ["", ".5", "5.", "1e3", "1.2.3", "+1", "1,000"] {
            assert_eq!(decimal(bad), None, "{bad}");
        }
        assert_eq!(shown(100_000, 4), "10.0000");
        assert_eq!(shown(-287_966_885, 4), "-28796.6885");
        assert_eq!(shown(5, 4), "0.0005");
        assert_eq!(shown(-5, 1), "-0.5");
        assert_eq!(shown(288, 0), "288");
    }
}

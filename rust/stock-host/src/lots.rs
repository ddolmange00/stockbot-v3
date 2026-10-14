//! `stockctl lots` — the held lots' stored state in `runtime.sqlite`, while the platform is stopped.
//!
//! ```text
//! stockctl lots migrate-memory --runtime <runtime.sqlite> [--check] [--at-ns <ns>]
//! ```
//!
//! `migrate-memory` is the install's one conversion of every lot's management sidecar
//! (`position_state.sidecar_json`) into the judgment layer's shape (judgment-layer design §12-1 C,
//! [`convert_sidecar`]): `{judge, …the effector's and the ledger's fields, legacy}`, the old
//! document kept as `legacy`. Every row — open lots and closed ones — is converted in memory and
//! checked both ways first (the split rebuilds to exactly the stored document; the new document
//! reads back to the same memory); then
//!
//! * `--check` reports and writes nothing (the rehearsal over a live copy);
//! * otherwise every converted row is written in **one** transaction under the runtime's writer
//!   lease (`row_version` + 1, `updated_at_ns` = the conversion instant), or — when any row does
//!   not convert — nothing is written at all;
//! * a row already in the shape is `ALREADY_CONVERTED` and left as it is, so a second run writes
//!   nothing (idempotent);
//! * `--at-ns` is the conversion instant (replay's prepare step pins it); by default the clock
//!   reading the lease is claimed at.
//!
//! The file is the runtime's, as for `stockctl packages` (`crate::packages`, "The file is the
//! runtime's"): never created, never migrated — a file of a generation other than this build's
//! ([`sqlite::RUNTIME_SCHEMA_VERSION`]) is refused — and written only under a released writer
//! lease, which is released again whatever happened.
//!
//! The command prints one JSON line ([`render`]):
//! `{"verb":"lots.migrate-memory","ok":true,"runtime":…,"generation":27,"check":…,"at_ns":…,
//! "written":n,"lots":[{"position_id":…,"outcome":"CONVERTED"|"ALREADY_CONVERTED","machines":[…]}]}`,
//! or `{"verb":…,"ok":false,"reason":<code>,"detail":…}` — with `lots` when rows did not convert,
//! each refused one's `outcome` its code (`SIDECAR_SHAPE`, `SIDECAR_UNREPRESENTABLE`,
//! `SIDECAR_UNREADABLE`, `SIDECAR_ROUND_TRIP`) and `detail` why.

use std::path::Path;

use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, LeaseClock};

use crate::composition::manage::{SidecarConversion, SidecarRefusal, convert_sidecar};
use crate::packages::{self, PackagesError};

/// The verb `stockctl` prints.
pub const MIGRATE_MEMORY_VERB: &str = "lots.migrate-memory";

/// One lot's row in a [`MigrateMemoryReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LotConversion {
    /// `position_state.position_id`.
    pub position_id: String,
    /// `CONVERTED`, `ALREADY_CONVERTED`, or the refusal's code.
    pub outcome: String,
    /// The machines its judgment part holds, by id (none for a refused row).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<String>,
    /// Why a refused row does not convert.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// What `stockctl lots migrate-memory` did, or — with `--check` — would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MigrateMemoryReport {
    /// The file.
    pub runtime: String,
    /// Its generation (this build's).
    pub generation: i64,
    /// `--check`: nothing written.
    pub check: bool,
    /// The conversion instant (`--at-ns`, or the clock's).
    pub at_ns: i64,
    /// Rows written (0 with `--check`, or when every row was converted already).
    pub written: usize,
    /// Every lot, by position id.
    pub lots: Vec<LotConversion>,
}

impl MigrateMemoryReport {
    fn refused(&self) -> usize {
        self.lots.iter().filter(|lot| lot.detail.is_some()).count()
    }
}

/// Why `stockctl lots migrate-memory` did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum LotsError {
    /// The command line.
    #[error("{0}")]
    Usage(String),
    /// The file, its generation, the lease, the clock or the storage (`stockctl packages`' rules).
    #[error(transparent)]
    Runtime(#[from] PackagesError),
    /// A storage failure under the lease.
    #[error("runtime.sqlite: {0}")]
    Storage(#[from] DomainError),
    /// A row does not convert: nothing was written (the report names each).
    #[error("{refused} lot sidecar(s) do not convert; nothing was written")]
    Unconvertible {
        /// How many.
        refused: usize,
        /// Every lot's outcome.
        report: Box<MigrateMemoryReport>,
    },
    /// The command finished, but the lease was not released.
    #[error("{outcome}, but runtime.sqlite's writer lease was not released: {error}")]
    LeaseRelease {
        /// What the command did.
        outcome: String,
        /// Why the release failed.
        error: DomainError,
    },
}

impl LotsError {
    /// The stable code `stockctl` prints as `reason`.
    pub fn code(&self) -> &'static str {
        match self {
            LotsError::Usage(_) => "USAGE",
            LotsError::Runtime(error) => error.code(),
            LotsError::Storage(_) => "STORAGE",
            LotsError::Unconvertible { .. } => "SIDECAR_UNCONVERTIBLE",
            LotsError::LeaseRelease { .. } => "LEASE_RELEASE",
        }
    }
}

/// One stored row, planned.
struct Planned {
    position_id: String,
    row_version: i64,
    conversion: Result<SidecarConversion, SidecarRefusal>,
}

/// Every `position_state` row, converted in memory (nothing written).
fn plan(conn: &Connection) -> Result<Vec<Planned>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT position_id, row_version, sidecar_json FROM position_state ORDER BY position_id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(position_id, row_version, sidecar)| {
            let conversion = serde_json::from_str::<Value>(&sidecar)
                .map_err(|error| SidecarRefusal {
                    code: "SIDECAR_UNREADABLE",
                    detail: format!("sidecar_json: {error}"),
                })
                .and_then(|stored| convert_sidecar(&stored));
            Planned {
                position_id,
                row_version,
                conversion,
            }
        })
        .collect())
}

fn report(
    runtime: &Path,
    check: bool,
    at_ns: i64,
    planned: &[Planned],
    written: usize,
) -> MigrateMemoryReport {
    MigrateMemoryReport {
        runtime: runtime.display().to_string(),
        generation: sqlite::RUNTIME_SCHEMA_VERSION,
        check,
        at_ns,
        written,
        lots: planned
            .iter()
            .map(|lot| match &lot.conversion {
                Ok(conversion) => LotConversion {
                    position_id: lot.position_id.clone(),
                    outcome: conversion.outcome.to_owned(),
                    machines: conversion.machines.clone(),
                    detail: None,
                },
                Err(refusal) => LotConversion {
                    position_id: lot.position_id.clone(),
                    outcome: refusal.code.to_owned(),
                    machines: Vec::new(),
                    detail: Some(refusal.detail.clone()),
                },
            })
            .collect(),
    }
}

/// Refuses the whole command when any row does not convert.
fn refuse_unconvertible(report: MigrateMemoryReport) -> Result<MigrateMemoryReport, LotsError> {
    match report.refused() {
        0 => Ok(report),
        refused => Err(LotsError::Unconvertible {
            refused,
            report: Box::new(report),
        }),
    }
}

/// `stockctl lots migrate-memory` (module doc).
///
/// # Errors
///
/// [`LotsError`]: a negative `at_ns`; a file that is missing, of another generation or whose
/// lease is held ([`LotsError::Runtime`]); a row that does not convert
/// ([`LotsError::Unconvertible`], nothing written); a storage failure; the lease not released.
pub fn migrate_memory(
    runtime: &Path,
    check: bool,
    at_ns: Option<i64>,
    clock: &dyn LeaseClock,
) -> Result<MigrateMemoryReport, LotsError> {
    if at_ns.is_some_and(|at| at < 0) {
        return Err(LotsError::Usage(
            "--at-ns is a non-negative instant".to_owned(),
        ));
    }
    if !runtime.is_file() {
        return Err(PackagesError::RuntimeDbMissing {
            path: runtime.display().to_string(),
            detail: "does not exist",
        }
        .into());
    }
    if check {
        let conn = packages::inspect(runtime)?;
        let at = match at_ns {
            Some(at) => at,
            None => clock
                .now_ns()
                .map_err(|error| PackagesError::Clock(error.to_string()))?,
        };
        let planned = plan(&conn)?;
        return refuse_unconvertible(report(runtime, true, at, &planned, 0));
    }
    let (mut claim, claimed_at) = packages::claim_runtime_writer(runtime, clock)?;
    let at = at_ns.unwrap_or(claimed_at);
    let outcome = write(&mut claim.writer, runtime, at);
    match claim.release() {
        Ok(()) => outcome,
        Err(error) => Err(LotsError::LeaseRelease {
            outcome: match &outcome {
                Ok(report) => format!("{} sidecar(s) converted and committed", report.written),
                Err(refusal) => format!("the command was refused ({}): {refusal}", refusal.code()),
            },
            error,
        }),
    }
}

/// Under the lease: plan every row again, refuse when any does not convert, and write every
/// converted one in one transaction.
fn write(
    db: &mut sqlite::WriterConnection,
    runtime: &Path,
    at_ns: i64,
) -> Result<MigrateMemoryReport, LotsError> {
    let planned = db.read(plan)?;
    let planned_report = refuse_unconvertible(report(runtime, false, at_ns, &planned, 0))?;
    let written = db.write_transaction(|tx| {
        let mut written = 0;
        for lot in &planned {
            let Ok(SidecarConversion {
                document: Some(document),
                ..
            }) = &lot.conversion
            else {
                continue;
            };
            let changed = tx.execute(
                "UPDATE position_state SET sidecar_json = ?1, row_version = ?2, \
                 updated_at_ns = ?3 WHERE position_id = ?4 AND row_version = ?5",
                params![
                    document.to_string(),
                    lot.row_version + 1,
                    at_ns,
                    lot.position_id,
                    lot.row_version
                ],
            )?;
            if changed != 1 {
                return Err(DomainError::InvalidField {
                    field: "position_state".into(),
                    reason: format!("{} moved while it was converted", lot.position_id),
                });
            }
            written += 1;
        }
        Ok(written)
    })?;
    Ok(MigrateMemoryReport {
        written,
        ..planned_report
    })
}

/// The command's one JSON line.
///
/// # Errors
///
/// A report that does not serialize (none does).
pub fn render(
    outcome: &Result<MigrateMemoryReport, LotsError>,
) -> Result<String, serde_json::Error> {
    let line = match outcome {
        Ok(report) => {
            let mut line = json!({ "verb": MIGRATE_MEMORY_VERB, "ok": true });
            if let (Value::Object(line), Value::Object(fields)) =
                (&mut line, serde_json::to_value(report)?)
            {
                line.extend(fields);
            }
            line
        }
        Err(error) => {
            let mut line = json!({
                "verb": MIGRATE_MEMORY_VERB,
                "ok": false,
                "reason": error.code(),
                "detail": error.to_string(),
            });
            if let LotsError::Unconvertible { report, .. } = error {
                line["lots"] = serde_json::to_value(&report.lots)?;
            }
            line
        }
    };
    serde_json::to_string(&line)
}

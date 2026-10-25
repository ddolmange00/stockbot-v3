//! Strategy package registry and deployment sets (`plan/S8.md` §C, IMP-30 §5/§6).
//!
//! Three facts, deliberately kept in three shapes:
//!
//! * **what was compiled** — `package_record`, immutable and content-addressed;
//! * **what research believes about it** — `package_research_event`, append-only,
//!   because the research state moves while the package does not;
//! * **what the runtime is running** — `deployment_set` + `deployment_member` (one package
//!   per strategy: the version new work uses) + `deployment_held` (older versions kept
//!   `NO_NEW` beside it for what they still own), an immutable revision, selected by the one
//!   mutable row `active_pointer`.
//!
//! Activation is a compare-and-swap. [`activate_cas`] refuses unless the pointer
//! still reads the revision the caller planned against, so a half-activated set
//! cannot exist and a stale planner cannot overwrite a newer one. Rollback is the
//! same call with the previous revision's members copied verbatim: no package row
//! and no `PositionPin` is rewritten.
//!
//! **This module is the storage layer only.** Whether a package may be deployed
//! at all — source-bound verification of the stored bytes, ABI window, feature
//! contract and dependency pins — is decided in `stock-strategy` before these
//! rows are built. `stock-domain` cannot name those types, so it does not
//! pretend to check them.
//!
//! Every function here takes a `&Transaction` (write) or a `&Connection` (read),
//! both of which are only reachable inside
//! [`WriterConnection::write_transaction`](super::WriterConnection::write_transaction)
//! and [`WriterConnection::read`](super::WriterConnection::read). A write is
//! therefore fenced by the writer lease without this module doing anything, and a
//! caller cannot hold a connection past a takeover.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::DomainError;

/// `package_research_event.state` codes, in lifecycle order.
///
/// These mirror the `code()` strings of `stock_strategy::ir::ResearchState`; the
/// enum stays in the crate that owns the vocabulary, and the DDL `CHECK` plus
/// this array are how the storage layer refuses a typo without redefining it.
pub const RESEARCH_STATE_CODES: [&str; 4] =
    ["COMPILED", "VALIDATED", "SHADOW_ACTIVE", "PROMOTABLE"];

/// `deployment_member.runtime_state` codes (IMP-30 §6).
///
/// Mirrors `stock_strategy::ir::RuntimeState` for the same reason as
/// [`RESEARCH_STATE_CODES`].
pub const RUNTIME_STATE_CODES: [&str; 3] = ["ACTIVE", "NO_NEW", "RETIRED"];

/// One immutable `package_record` row.
///
/// `package_id` is the content address, so two rows with the same id must carry
/// the same bytes; [`insert_package_record`] enforces that rather than trusting
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageRecordRow {
    /// Content address of the package (`= package_hash`).
    pub package_id: String,
    /// Strategy id the package implements.
    pub strategy_id: String,
    /// Package version.
    pub version: String,
    /// Package hash, stored explicitly and CHECKed equal to `package_id`.
    pub package_hash: String,
    /// Semantic fingerprint of the frozen package.
    pub fingerprint: String,
    /// Hash of the normalized IR.
    pub ir_hash: String,
    /// `manifest.json` verbatim.
    pub manifest_json: String,
    /// `strategy.spkg.pb` bytes — the authoritative artifact.
    pub spkg_pb: Vec<u8>,
    /// Registration time (ns since unix epoch), supplied by the caller: this
    /// crate never reads a clock.
    pub created_at_ns: i64,
}

/// One appended `package_research_event` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResearchEventRow {
    /// Stable key of this event; re-appending the same event is idempotent.
    pub event_id: String,
    /// Package the event is about.
    pub package_id: String,
    /// One of [`RESEARCH_STATE_CODES`].
    pub state: String,
    /// When the event was recorded (ns since unix epoch), supplied by the caller.
    pub recorded_at_ns: i64,
    /// Who recorded it.
    pub actor: String,
    /// Where the supporting evidence lives; `None` while there is none.
    pub evidence_ref: Option<String>,
}

/// One `deployment_member` row: which package runs a strategy, in which state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentMemberRow {
    /// Strategy this member configures.
    pub strategy_id: String,
    /// Package the strategy runs.
    pub package_id: String,
    /// One of [`RUNTIME_STATE_CODES`].
    pub runtime_state: String,
}

/// One `deployment_held` row: an older version a revision keeps loaded `NO_NEW` beside its
/// strategy's member, to manage what it still owns (FIX-1025 C6(c)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentHeldRow {
    /// Strategy the held package implements — one of the revision's members.
    pub strategy_id: String,
    /// The held package: never the member's own.
    pub package_id: String,
}

/// A proposed deployment revision, before it has a number.
///
/// The revision is not in here on purpose: it is computed from the *observed*
/// pointer inside the transaction, so a draft cannot carry a stale number into
/// the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentDraftRow {
    /// Activation time (ns since unix epoch), supplied by the caller.
    pub created_at_ns: i64,
    /// Who activated.
    pub actor: String,
    /// Why — recorded so a rollback can be read back as a decision.
    pub reason: String,
    /// Release-bundle config hash; `None` until ladder 95 exists.
    pub config_hash: Option<String>,
    /// Release bundle id; `None` until ladder 95 exists.
    pub release_bundle_id: Option<String>,
    /// Membership, at most one entry per `strategy_id`.
    pub members: Vec<DeploymentMemberRow>,
    /// Older versions held `NO_NEW` beside their strategy's member, at most one entry per
    /// `package_id`.
    pub held: Vec<DeploymentHeldRow>,
}

/// Inserts a package record, idempotently.
///
/// * the same `package_id` with identical content is a no-op (IMP-CODE-RULES §7:
///   a replayed registration must not fail and must not rewrite);
/// * the same `package_id` with different content, or the same
///   `(strategy_id, version)` under a different id, is
///   [`DomainError::DuplicatePackage`] carrying the **already registered** id;
/// * an existing row is never updated — the table's trigger makes that
///   structurally impossible, not merely discouraged.
pub fn insert_package_record(
    tx: &Transaction<'_>,
    row: &PackageRecordRow,
) -> Result<(), DomainError> {
    require_non_blank(&row.package_id, "package_record.package_id")?;
    require_non_blank(&row.strategy_id, "package_record.strategy_id")?;
    require_non_blank(&row.version, "package_record.version")?;
    if row.package_hash != row.package_id {
        return Err(DomainError::InvalidField {
            field: "package_record.package_hash".to_string(),
            reason: "package_id is the content address and must equal package_hash".to_string(),
        });
    }

    if let Some(existing) = package_record(tx, &row.package_id)? {
        return if existing == *row {
            Ok(())
        } else {
            Err(DomainError::DuplicatePackage {
                package_id: existing.package_id,
            })
        };
    }

    let identity_holder: Option<String> = tx
        .query_row(
            "SELECT package_id FROM package_record WHERE strategy_id = ?1 AND version = ?2",
            params![row.strategy_id, row.version],
            |sql_row| sql_row.get(0),
        )
        .optional()?;
    if let Some(package_id) = identity_holder {
        return Err(DomainError::DuplicatePackage { package_id });
    }

    tx.execute(
        "INSERT INTO package_record
           (package_id, strategy_id, version, package_hash, fingerprint, ir_hash,
            manifest_json, spkg_pb, created_at_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            row.package_id,
            row.strategy_id,
            row.version,
            row.package_hash,
            row.fingerprint,
            row.ir_hash,
            row.manifest_json,
            row.spkg_pb,
            row.created_at_ns,
        ],
    )?;
    Ok(())
}

/// Appends a research-state event, idempotently by `event_id`.
///
/// Re-appending the identical event succeeds (restart safety); reusing an
/// `event_id` for a different fact is refused, because an append-only log whose
/// keys can be recycled is not append-only.
pub fn append_research_event(
    tx: &Transaction<'_>,
    event: &ResearchEventRow,
) -> Result<(), DomainError> {
    require_non_blank(&event.event_id, "package_research_event.event_id")?;
    require_non_blank(&event.actor, "package_research_event.actor")?;
    require_code(
        &event.state,
        &RESEARCH_STATE_CODES,
        "package_research_event.state",
    )?;

    if let Some(existing) = research_event(tx, &event.event_id)? {
        return if existing == *event {
            Ok(())
        } else {
            Err(DomainError::InvalidField {
                field: "package_research_event.event_id".to_string(),
                reason: "this event id already records a different fact".to_string(),
            })
        };
    }

    tx.execute(
        "INSERT INTO package_research_event
           (event_id, package_id, state, recorded_at_ns, actor, evidence_ref)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            event.event_id,
            event.package_id,
            event.state,
            event.recorded_at_ns,
            event.actor,
            event.evidence_ref,
        ],
    )?;
    Ok(())
}

/// Activates `draft` if — and only if — `expected` is still the active revision.
///
/// `expected == 0` means "nothing has ever been activated" and is the only value
/// accepted while `active_pointer` has no row; the first real revision is 1.
///
/// On success the new revision is `expected + 1`, the set and its members are
/// written, and the pointer moves — all inside the caller's
/// [`write_transaction`](super::WriterConnection::write_transaction), so the set
/// and the pointer become visible together or not at all.
///
/// Failure modes, all leaving the previous set active and consuming no revision
/// number:
///
/// * the pointer has moved → [`DomainError::StaleRevision`];
/// * a member names an unregistered package → the foreign key aborts and the
///   whole transaction rolls back;
/// * the writer was fenced → [`DomainError::LeaseLost`] from `write_transaction`
///   before this function is ever called.
///
/// A held row ([`DeploymentDraftRow::held`]) must name a package of a strategy the draft has a
/// member for, other than the member's own, registered for that strategy
/// ([`DomainError::InvalidField`] otherwise).
///
/// A rollback is this same call with the previous revision's
/// [`members_of`] and [`held_of`] copied verbatim: package rows and position pins are read, never
/// rewritten.
pub fn activate_cas(
    tx: &Transaction<'_>,
    expected: u64,
    draft: &DeploymentDraftRow,
) -> Result<u64, DomainError> {
    require_non_blank(&draft.actor, "deployment_set.actor")?;
    require_non_blank(&draft.reason, "deployment_set.reason")?;
    for (index, member) in draft.members.iter().enumerate() {
        require_non_blank(&member.strategy_id, "deployment_member.strategy_id")?;
        require_non_blank(&member.package_id, "deployment_member.package_id")?;
        require_code(
            &member.runtime_state,
            &RUNTIME_STATE_CODES,
            "deployment_member.runtime_state",
        )?;
        if draft.members[..index]
            .iter()
            .any(|earlier| earlier.strategy_id == member.strategy_id)
        {
            return Err(DomainError::InvalidField {
                field: "deployment_member.strategy_id".to_string(),
                reason: format!("{} appears twice in one revision", member.strategy_id),
            });
        }
    }
    for (index, held) in draft.held.iter().enumerate() {
        require_non_blank(&held.strategy_id, "deployment_held.strategy_id")?;
        require_non_blank(&held.package_id, "deployment_held.package_id")?;
        let refuse = |reason: String| DomainError::InvalidField {
            field: "deployment_held.package_id".to_string(),
            reason,
        };
        if draft.held[..index]
            .iter()
            .any(|earlier| earlier.package_id == held.package_id)
        {
            return Err(refuse(format!(
                "{} is held twice in one revision",
                held.package_id
            )));
        }
        match draft
            .members
            .iter()
            .find(|member| member.strategy_id == held.strategy_id)
        {
            None => {
                return Err(refuse(format!(
                    "{} is held for {}, which the revision deploys no member for",
                    held.package_id, held.strategy_id
                )));
            }
            Some(member) if member.package_id == held.package_id => {
                return Err(refuse(format!(
                    "{} is {}'s member and cannot also be held",
                    held.package_id, held.strategy_id
                )));
            }
            Some(_) => {}
        }
        // A held package of another strategy would be loaded as this one's; the registered row
        // says which strategy it implements (an unregistered one is the foreign key's refusal).
        if let Some(record) = package_record(tx, &held.package_id)?
            && record.strategy_id != held.strategy_id
        {
            return Err(refuse(format!(
                "{} implements {}, not {}",
                held.package_id, record.strategy_id, held.strategy_id
            )));
        }
    }

    let actual = active_revision(tx)?.unwrap_or(0);
    if actual != expected {
        return Err(DomainError::StaleRevision { expected, actual });
    }

    let revision = expected
        .checked_add(1)
        .ok_or(DomainError::NumericOverflow)?;
    let revision_sql = as_sql_revision(revision)?;

    tx.execute(
        "INSERT INTO deployment_set
           (revision, created_at_ns, actor, reason, config_hash, release_bundle_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            revision_sql,
            draft.created_at_ns,
            draft.actor,
            draft.reason,
            draft.config_hash,
            draft.release_bundle_id,
        ],
    )?;
    for member in &draft.members {
        tx.execute(
            "INSERT INTO deployment_member (revision, strategy_id, package_id, runtime_state)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                revision_sql,
                member.strategy_id,
                member.package_id,
                member.runtime_state,
            ],
        )?;
    }
    for held in &draft.held {
        tx.execute(
            "INSERT INTO deployment_held (revision, strategy_id, package_id) VALUES (?1, ?2, ?3)",
            params![revision_sql, held.strategy_id, held.package_id],
        )?;
    }

    // The compare-and-swap itself. The `WHERE ... AND revision = expected` is
    // redundant with the read above inside one `BEGIN IMMEDIATE`, and is kept
    // because the guarantee should not depend on the reader staying in this
    // transaction.
    let changed = if expected == 0 {
        tx.execute(
            "INSERT INTO active_pointer (id, revision) VALUES (1, ?1)",
            params![revision_sql],
        )?
    } else {
        tx.execute(
            "UPDATE active_pointer SET revision = ?1 WHERE id = 1 AND revision = ?2",
            params![revision_sql, as_sql_revision(expected)?],
        )?
    };
    if changed != 1 {
        return Err(DomainError::StaleRevision {
            expected,
            actual: active_revision(tx)?.unwrap_or(0),
        });
    }

    Ok(revision)
}

/// The revision the runtime is currently running, or `None` if nothing has ever
/// been activated.
///
/// `None` is not revision 0: an empty deployment set is a decision someone made,
/// "never deployed" is not.
pub fn active_revision(conn: &Connection) -> Result<Option<u64>, DomainError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT revision FROM active_pointer WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    found
        .map(|revision| u64::try_from(revision).map_err(|_| DomainError::NumericOverflow))
        .transpose()
}

/// Membership of one revision, ordered by `strategy_id` so a rollback draft is
/// byte-for-byte reproducible.
///
/// An unknown revision is [`DomainError::InvalidField`], never an empty vector:
/// "this revision deployed nothing" and "there is no such revision" are
/// different answers.
pub fn members_of(
    conn: &Connection,
    revision: u64,
) -> Result<Vec<DeploymentMemberRow>, DomainError> {
    let revision_sql = as_sql_revision(revision)?;
    let known: Option<i64> = conn
        .query_row(
            "SELECT revision FROM deployment_set WHERE revision = ?1",
            params![revision_sql],
            |row| row.get(0),
        )
        .optional()?;
    if known.is_none() {
        return Err(DomainError::InvalidField {
            field: "deployment_set.revision".to_string(),
            reason: format!("revision {revision} was never activated"),
        });
    }

    let mut stmt = conn.prepare(
        "SELECT strategy_id, package_id, runtime_state FROM deployment_member
         WHERE revision = ?1 ORDER BY strategy_id",
    )?;
    let rows = stmt
        .query_map(params![revision_sql], |row| {
            Ok(DeploymentMemberRow {
                strategy_id: row.get(0)?,
                package_id: row.get(1)?,
                runtime_state: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<DeploymentMemberRow>>>()?;
    Ok(rows)
}

/// The packages one revision holds `NO_NEW` beside its members ([`DeploymentHeldRow`]), ordered
/// by `strategy_id` then `package_id` so a rollback draft is byte-for-byte reproducible. Empty
/// for a revision that holds none — the revision itself is checked by [`members_of`], which every
/// reader calls first.
pub fn held_of(conn: &Connection, revision: u64) -> Result<Vec<DeploymentHeldRow>, DomainError> {
    let revision_sql = as_sql_revision(revision)?;
    let mut stmt = conn.prepare(
        "SELECT strategy_id, package_id FROM deployment_held
         WHERE revision = ?1 ORDER BY strategy_id, package_id",
    )?;
    let rows = stmt
        .query_map(params![revision_sql], |row| {
            Ok(DeploymentHeldRow {
                strategy_id: row.get(0)?,
                package_id: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<DeploymentHeldRow>>>()?;
    Ok(rows)
}

/// Reads one package record back, bytes included, or `None` if it was never
/// registered.
pub fn package_record(
    conn: &Connection,
    package_id: &str,
) -> Result<Option<PackageRecordRow>, DomainError> {
    let row = conn
        .query_row(
            "SELECT package_id, strategy_id, version, package_hash, fingerprint, ir_hash,
                    manifest_json, spkg_pb, created_at_ns
             FROM package_record WHERE package_id = ?1",
            params![package_id],
            |row| {
                Ok(PackageRecordRow {
                    package_id: row.get(0)?,
                    strategy_id: row.get(1)?,
                    version: row.get(2)?,
                    package_hash: row.get(3)?,
                    fingerprint: row.get(4)?,
                    ir_hash: row.get(5)?,
                    manifest_json: row.get(6)?,
                    spkg_pb: row.get(7)?,
                    created_at_ns: row.get(8)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Reads one research event back, or `None`.
pub fn research_event(
    conn: &Connection,
    event_id: &str,
) -> Result<Option<ResearchEventRow>, DomainError> {
    let row = conn
        .query_row(
            "SELECT event_id, package_id, state, recorded_at_ns, actor, evidence_ref
             FROM package_research_event WHERE event_id = ?1",
            params![event_id],
            |row| {
                Ok(ResearchEventRow {
                    event_id: row.get(0)?,
                    package_id: row.get(1)?,
                    state: row.get(2)?,
                    recorded_at_ns: row.get(3)?,
                    actor: row.get(4)?,
                    evidence_ref: row.get(5)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn require_non_blank(value: &str, field: &str) -> Result<(), DomainError> {
    if value.trim().is_empty() {
        return Err(DomainError::InvalidField {
            field: field.to_string(),
            reason: "must not be blank".to_string(),
        });
    }
    Ok(())
}

fn require_code(value: &str, allowed: &[&str], field: &str) -> Result<(), DomainError> {
    if allowed.contains(&value) {
        return Ok(());
    }
    Err(DomainError::InvalidField {
        field: field.to_string(),
        reason: format!("'{value}' is not one of {allowed:?}"),
    })
}

fn as_sql_revision(revision: u64) -> Result<i64, DomainError> {
    i64::try_from(revision).map_err(|_| DomainError::NumericOverflow)
}

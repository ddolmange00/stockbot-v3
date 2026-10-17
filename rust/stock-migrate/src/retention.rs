//! Retention plan — which files may go, which may not, and who has to say so.
//!
//! `ARCHITECTURE.md` §6 measured the cause of the 12.4 GB under `data/observe`
//! and it is not the file format: it is **superseded bulk-index generations that
//! are never dropped** and **a cache with no TTL**. OPS-16 therefore fixes the
//! policy before the format change: keep the newest generation and the one
//! before it, expire regenerable caches, and keep the decision record forever.
//!
//! This module turns that policy into four rules over a real tree:
//!
//! | rule | candidates | action |
//! |---|---|---|
//! | [`RULE_SEC_GENERATIONS`] | `sec_*/generations/<gen>` outside the newest two | delete (regenerable index) |
//! | [`RULE_DART_TTL`] | `dart_analysis_cache/*` older than the TTL | move to `archive/legacy_json` |
//! | [`RULE_ORPHAN_TMP`] | root-level `tmp*.tmp` older than the age limit | move to `archive/legacy_json` |
//! | [`RULE_SURFACE_DUP`] | the desk/base snapshot pair when byte-identical | **report only** |
//!
//! # Two things this module refuses to do
//!
//! * **Guess protection.** A generation named anywhere in a `sec_*/**.json`
//!   pointer file is protected unconditionally, ahead of the keep-two rule. If
//!   one of those pointer files cannot be parsed, the whole `sec_*` directory
//!   yields **no** candidates and the plan records the blocker: an unreadable
//!   pointer means protection cannot be proven, and unproven is not permission.
//! * **Delete on its own authority.** [`apply_plan`] requires an approval token
//!   file whose content is exactly `APPROVED-BY-OWNER <YYYY-MM-DD>`
//!   (`.claude/rules/workflow.md` §7). Without it the call fails with
//!   [`MigrateError::ApprovalRefused`] and nothing is touched.
//!
//! # Apply is all-or-refused, then journalled
//!
//! A loop that deletes as it walks is a half-apply waiting to happen: candidate
//! N turns out to be impossible and candidates 1..N-1 are already gone, with
//! neither the plan nor the tree describing the result. So the order is fixed:
//!
//! ```text
//! preflight (read-only, whole plan)  ── one failure ──▶ 0 mutations, every reason listed
//!      │ no failures
//!      ▼
//! for each candidate, in plan order:
//!      journal "planned" + fsync ──▶ mutate ──▶ journal "done" + fsync
//!      │
//!      ▼ interrupted?
//! retention --resume <journal>   finishes exactly the candidates that are left
//! ```
//!
//! [`preflight`] compares each candidate against **size, modification time and
//! content digest** recorded at plan time, so a file that changed between the
//! plan and the apply is refused instead of deleted on an outdated judgement.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_domain::lake::ARCHIVE_LEGACY_JSON;

use crate::error::MigrateError;
use crate::{newest_mtime_ns, sorted_dir, tree_bytes, utc_string, walk_files};

/// Contract name of the plan document.
pub const REPORT_SCHEMA: &str = "retention_plan.v1";
/// File name [`write_plan`] writes.
pub const REPORT_FILE: &str = "retention_plan.v1.json";
/// Contract name of the apply record.
pub const APPLY_SCHEMA: &str = "retention_apply.v1";
/// Contract name of the journal's opening record.
pub const JOURNAL_SCHEMA: &str = "retention_apply_journal.v1";
/// File name of the apply journal, inside the `--out` directory.
pub const JOURNAL_FILE: &str = "retention_apply.journal.jsonl";
/// Archive subdirectory orphaned temp files move into.
pub const ORPHAN_TMP_ARCHIVE_DIR: &str = "orphan_tmp";

/// Rule id: SEC bulk-index generations, keep newest 1 + previous 1.
pub const RULE_SEC_GENERATIONS: &str = "R1_SEC_GENERATION_KEEP_2";
/// Rule id: DART analysis cache TTL.
pub const RULE_DART_TTL: &str = "R2_DART_CACHE_TTL";
/// Rule id: orphaned atomic-write temp files at the observe root.
pub const RULE_ORPHAN_TMP: &str = "R3_ORPHAN_TMP";
/// Rule id: duplicate surface snapshot (report only).
pub const RULE_SURFACE_DUP: &str = "R4_SURFACE_SNAPSHOT_DUPLICATE";
/// Every rule id this build can execute. A plan naming anything else is refused
/// by [`preflight`] rather than partially understood.
pub const KNOWN_RULES: [&str; 4] = [
    RULE_SEC_GENERATIONS,
    RULE_DART_TTL,
    RULE_ORPHAN_TMP,
    RULE_SURFACE_DUP,
];

/// Directory prefix of the SEC bulk caches.
pub const SEC_PREFIX: &str = "sec_";
/// Subdirectory holding one generation per entry.
pub const GENERATIONS_DIR: &str = "generations";
/// Generations kept by [`RULE_SEC_GENERATIONS`] — newest plus the one before it,
/// so a bad refresh can still be rolled back (`ARCHITECTURE.md` §6).
pub const KEEP_GENERATIONS: usize = 2;
/// Cache directory governed by [`RULE_DART_TTL`].
pub const DART_CACHE_DIR: &str = "dart_analysis_cache";
/// Default TTL of the DART cache, in days.
pub const DEFAULT_DART_TTL_DAYS: u32 = 90;
/// Prefix of an orphaned atomic-write temp file.
pub const TMP_PREFIX: &str = "tmp";
/// Suffix of an orphaned atomic-write temp file.
pub const TMP_SUFFIX: &str = ".tmp";
/// Default age above which a root-level temp file counts as orphaned, in days.
pub const DEFAULT_TMP_AGE_DAYS: u32 = 1;
/// Base surface snapshot.
pub const SURFACE_SNAPSHOT: &str = "surface_snapshot.json";
/// Desk copy of the surface snapshot.
pub const SURFACE_DESK_SNAPSHOT: &str = "surface_desk_snapshot.json";
/// Required first token of an approval file.
pub const APPROVAL_PREFIX: &str = "APPROVED-BY-OWNER";
/// Nanoseconds in a day.
pub const DAY_NS: i64 = 86_400 * 1_000_000_000;

/// What the plan proposes for one candidate.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CandidateAction {
    /// Remove it. Reserved for regenerable bulk-index generations.
    #[serde(rename = "DELETE")]
    Delete,
    /// Move it under `data/archive/legacy_json/<class>/…`, read-only from then
    /// on. Everything that is not trivially regenerable takes this path.
    #[serde(rename = "ARCHIVE_MOVE")]
    ArchiveMove,
}

/// One proposed removal or move.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// Path relative to the observe root, `/` separated.
    pub path: String,
    /// True when the path is a directory (a whole generation).
    pub is_dir: bool,
    /// Proposed action.
    pub action: CandidateAction,
    /// Bytes this would free.
    pub bytes: u64,
    /// Newest modification time below the path.
    pub mtime_ns: i64,
    /// RFC 3339 rendering of [`Candidate::mtime_ns`].
    pub mtime_utc: String,
    /// Content digest at plan time — [`crate::file_identity`] for a file,
    /// [`crate::tree_identity`] for a directory.
    ///
    /// The third element of the identity, and the one that cannot be forged by
    /// an editor that preserves size and timestamp. [`preflight`] recomputes it
    /// and refuses the whole apply on any difference: what gets deleted must be
    /// exactly what was judged.
    pub sha256: String,
    /// Why it qualifies.
    pub reason: String,
    /// Destination for [`CandidateAction::ArchiveMove`], relative to the archive
    /// root.
    pub archive_target: Option<String>,
}

/// One path the plan deliberately keeps, and why.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protected {
    /// Path relative to the observe root.
    pub path: String,
    /// Bytes it occupies.
    pub bytes: u64,
    /// Why it is kept.
    pub reason: String,
}

/// One rule's section of the plan.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSection {
    /// Stable rule id; one of [`KNOWN_RULES`].
    pub rule_id: String,
    /// What the rule does, in one line.
    pub description: String,
    /// Candidates, sorted by path.
    pub candidates: Vec<Candidate>,
    /// Paths kept, sorted by path.
    pub protected: Vec<Protected>,
    /// Anything that blocked the rule from judging part of the tree. A non-empty
    /// list means the rule's candidate set is incomplete **by design** — it is
    /// never silently partial.
    pub blockers: Vec<String>,
    /// Observations that are not candidates (rule R4 lives here).
    pub notes: Vec<String>,
    /// `candidates.len()`.
    pub count: u64,
    /// Bytes across the candidates.
    pub bytes: u64,
}

/// Knobs of the plan, echoed into the document so a plan explains itself.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionParams {
    /// Instant the ages are measured against. An argument, never a clock read
    /// inside a rule: the same tree and the same `as_of` must give the same
    /// plan.
    pub as_of_ns: i64,
    /// TTL of [`DART_CACHE_DIR`], in days.
    pub dart_ttl_days: u32,
    /// Age above which a root-level temp file is orphaned, in days.
    pub tmp_age_days: u32,
    /// Generations kept per `sec_*` directory.
    pub keep_generations: usize,
}

impl RetentionParams {
    /// Defaults with the caller's `as_of`.
    pub fn new(as_of_ns: i64) -> RetentionParams {
        RetentionParams {
            as_of_ns,
            dart_ttl_days: DEFAULT_DART_TTL_DAYS,
            tmp_age_days: DEFAULT_TMP_AGE_DAYS,
            keep_generations: KEEP_GENERATIONS,
        }
    }
}

/// The plan document.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionPlan {
    /// Contract name, [`REPORT_SCHEMA`].
    pub schema_version: String,
    /// Root that was scanned.
    pub observe_root: String,
    /// Where [`CandidateAction::ArchiveMove`] would move files.
    pub archive_root: String,
    /// Knobs used.
    pub params: RetentionParams,
    /// RFC 3339 rendering of [`RetentionParams::as_of_ns`].
    pub as_of_utc: String,
    /// One section per rule, in rule-id order.
    pub rules: Vec<RuleSection>,
    /// Candidates across every rule.
    pub total_candidates: u64,
    /// Bytes across every rule.
    pub total_bytes: u64,
}

/// Default archive root for an observe root: the sibling
/// `archive/legacy_json` of `ARCHITECTURE.md` §6.
///
/// `data/observe` → `data/archive/legacy_json`. An observe root with no parent
/// is refused rather than defaulted to the current directory.
pub fn default_archive_root(observe_root: &Path) -> Result<PathBuf, MigrateError> {
    let parent = observe_root.parent().ok_or_else(|| {
        MigrateError::invalid(
            "observe-root",
            format!(
                "{} has no parent, so the archive root cannot be derived; pass --archive-root",
                observe_root.display()
            ),
        )
    })?;
    Ok(parent.join(ARCHIVE_LEGACY_JSON.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// Builds the plan. Reads only.
pub fn build_plan(
    observe_root: &Path,
    archive_root: &Path,
    params: RetentionParams,
) -> Result<RetentionPlan, MigrateError> {
    let rules = vec![
        sec_generations(observe_root, params)?,
        dart_cache(observe_root, params)?,
        orphan_tmp(observe_root, params)?,
        surface_duplicate(observe_root)?,
    ];
    let total_candidates = rules.iter().map(|rule| rule.count).sum();
    let total_bytes = rules.iter().map(|rule| rule.bytes).sum();
    Ok(RetentionPlan {
        schema_version: REPORT_SCHEMA.to_string(),
        observe_root: observe_root.display().to_string(),
        archive_root: archive_root.display().to_string(),
        params,
        as_of_utc: utc_string(params.as_of_ns),
        rules,
        total_candidates,
        total_bytes,
    })
}

fn section(rule_id: &'static str, description: &str) -> RuleSection {
    RuleSection {
        rule_id: rule_id.to_string(),
        description: description.to_string(),
        candidates: Vec::new(),
        protected: Vec::new(),
        blockers: Vec::new(),
        notes: Vec::new(),
        count: 0,
        bytes: 0,
    }
}

fn seal(mut rule: RuleSection) -> RuleSection {
    rule.candidates.sort_by(|a, b| a.path.cmp(&b.path));
    rule.protected.sort_by(|a, b| a.path.cmp(&b.path));
    rule.count = rule.candidates.len() as u64;
    rule.bytes = rule.candidates.iter().map(|c| c.bytes).sum();
    rule
}

// ── R1: SEC bulk-index generations ──────────────────────────────────────────

/// One generation directory with the two facts the rule ranks on.
struct Generation {
    name: String,
    rel_path: String,
    bytes: u64,
    mtime_ns: i64,
}

fn sec_generations(
    observe_root: &Path,
    params: RetentionParams,
) -> Result<RuleSection, MigrateError> {
    let mut rule = section(
        RULE_SEC_GENERATIONS,
        &format!(
            "keep the newest {} generations of every sec_*/generations directory, plus every \
             generation a pointer document names; the rest are regenerable indexes",
            params.keep_generations
        ),
    );
    for (name, path) in sorted_dir(observe_root)? {
        if !name.starts_with(SEC_PREFIX) || !path.is_dir() {
            continue;
        }
        let referenced = match referenced_generations(&path) {
            Ok(referenced) => referenced,
            Err(blocker) => {
                rule.blockers.push(blocker);
                continue;
            }
        };
        if referenced.is_empty() {
            rule.notes.push(format!(
                "{name}: no pointer document names a generation; protection rests on the \
                 keep-{} rule alone",
                params.keep_generations
            ));
        }
        let generations_dir = path.join(GENERATIONS_DIR);
        let mut generations = Vec::new();
        for (gen_name, gen_path) in sorted_dir(&generations_dir)? {
            if !gen_path.is_dir() {
                continue;
            }
            generations.push(Generation {
                rel_path: format!("{name}/{GENERATIONS_DIR}/{gen_name}"),
                bytes: tree_bytes(&gen_path)?,
                mtime_ns: newest_mtime_ns(&gen_path)?.unwrap_or(i64::MIN),
                name: gen_name,
            });
        }
        // Newest first; the name breaks a tie so the ranking cannot depend on
        // directory order.
        generations.sort_by(|a, b| {
            b.mtime_ns
                .cmp(&a.mtime_ns)
                .then_with(|| b.name.cmp(&a.name))
        });
        for (rank, generation) in generations.iter().enumerate() {
            let kept_by_rank = rank < params.keep_generations;
            let kept_by_pointer = referenced.contains(&generation.name);
            if kept_by_rank || kept_by_pointer {
                let reason = match (kept_by_rank, kept_by_pointer) {
                    (true, true) => format!("rank {rank} of the newest and named by a pointer"),
                    (true, false) => format!("rank {rank} of the newest"),
                    (false, true) => "named by a pointer document".to_string(),
                    (false, false) => unreachable!("guarded by the branch above"),
                };
                rule.protected.push(Protected {
                    path: generation.rel_path.clone(),
                    bytes: generation.bytes,
                    reason,
                });
                continue;
            }
            // The digest is computed for candidates only: a protected
            // generation is never compared against anything, and hashing five
            // gigabytes to say "kept" would be work nobody reads.
            let (bytes, mtime_ns, sha256) =
                crate::tree_identity(&generations_dir.join(&generation.name))?;
            rule.candidates.push(Candidate {
                path: generation.rel_path.clone(),
                is_dir: true,
                action: CandidateAction::Delete,
                bytes,
                mtime_ns,
                mtime_utc: utc_string(mtime_ns),
                sha256,
                reason: format!(
                    "rank {rank} by modification time, outside the newest {}; regenerable from \
                     the source payload",
                    params.keep_generations
                ),
                archive_target: None,
            });
        }
    }
    Ok(seal(rule))
}

/// Every generation name any `*.json` directly inside `sec_dir` refers to.
///
/// Returns `Err(blocker)` when one of those documents cannot be read or parsed:
/// protection that cannot be proven is not protection, so the caller drops the
/// whole directory from the candidate set and records why.
fn referenced_generations(sec_dir: &Path) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let entries = sorted_dir(sec_dir).map_err(|err| err.to_string())?;
    for (name, path) in entries {
        if !name.ends_with(".json") || path.is_dir() {
            continue;
        }
        let text = fs::read_to_string(&path)
            .map_err(|err| format!("{}: unreadable pointer document: {err}", path.display()))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|err| format!("{}: unparsable pointer document: {err}", path.display()))?;
        collect_strings(&value, &mut names);
    }
    Ok(names)
}

/// Every string in a JSON document, plus each path component of it.
///
/// A pointer is sometimes the bare generation id (`"generation": "ftd_…"`) and
/// sometimes an absolute path that ends in it, so both spellings have to name
/// the same directory.
fn collect_strings(value: &serde_json::Value, into: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            into.insert(text.clone());
            for part in text.split(['/', '\\']) {
                if !part.is_empty() {
                    into.insert(part.to_string());
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_strings(item, into);
            }
        }
        serde_json::Value::Object(fields) => {
            for item in fields.values() {
                collect_strings(item, into);
            }
        }
        _ => {}
    }
}

// ── R2: DART cache TTL ──────────────────────────────────────────────────────

fn dart_cache(observe_root: &Path, params: RetentionParams) -> Result<RuleSection, MigrateError> {
    let mut rule = section(
        RULE_DART_TTL,
        &format!(
            "{DART_CACHE_DIR} entries not modified within {} days; the parsed document is \
             regenerable from the DART filing",
            params.dart_ttl_days
        ),
    );
    let cutoff = params
        .as_of_ns
        .checked_sub(i64::from(params.dart_ttl_days) * DAY_NS)
        .ok_or_else(|| MigrateError::invalid("dart-ttl-days", "cutoff leaves the i64 range"))?;
    let root = observe_root.join(DART_CACHE_DIR);
    for file in walk_files(&root)? {
        let rel = format!("{DART_CACHE_DIR}/{}", file.rel_path);
        if file.mtime_ns >= cutoff {
            continue;
        }
        let (bytes, mtime_ns, sha256) =
            crate::file_identity(&root.join(file.rel_path.replace('/', MAIN_SEPARATOR_STR)))?;
        rule.candidates.push(Candidate {
            archive_target: Some(rel.clone()),
            path: rel,
            is_dir: false,
            action: CandidateAction::ArchiveMove,
            bytes,
            mtime_ns,
            mtime_utc: utc_string(mtime_ns),
            sha256,
            reason: format!(
                "last modified {}, older than the {}-day TTL",
                utc_string(file.mtime_ns),
                params.dart_ttl_days
            ),
        });
    }
    Ok(seal(rule))
}

// ── R3: orphaned temp files ─────────────────────────────────────────────────

fn orphan_tmp(observe_root: &Path, params: RetentionParams) -> Result<RuleSection, MigrateError> {
    let mut rule = section(
        RULE_ORPHAN_TMP,
        &format!(
            "{TMP_PREFIX}*{TMP_SUFFIX} at the observe root older than {} day(s): an atomic write \
             that never renamed, so nothing reads it",
            params.tmp_age_days
        ),
    );
    let cutoff = params
        .as_of_ns
        .checked_sub(i64::from(params.tmp_age_days) * DAY_NS)
        .ok_or_else(|| MigrateError::invalid("tmp-age-days", "cutoff leaves the i64 range"))?;
    for (name, path) in sorted_dir(observe_root)? {
        if !name.starts_with(TMP_PREFIX) || !name.ends_with(TMP_SUFFIX) {
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|err| MigrateError::io(&path, err))?;
        if meta.is_dir() {
            continue;
        }
        if crate::mtime_ns(&path, &meta)? >= cutoff {
            continue;
        }
        let (bytes, mtime_ns, sha256) = crate::file_identity(&path)?;
        rule.candidates.push(Candidate {
            archive_target: Some(format!("{ORPHAN_TMP_ARCHIVE_DIR}/{name}")),
            path: name,
            is_dir: false,
            action: CandidateAction::ArchiveMove,
            bytes,
            mtime_ns,
            mtime_utc: utc_string(mtime_ns),
            sha256,
            reason: format!(
                "last modified {}, older than {} day(s)",
                utc_string(mtime_ns),
                params.tmp_age_days
            ),
        });
    }
    Ok(seal(rule))
}

// ── R4: duplicate surface snapshot (report only) ────────────────────────────

fn surface_duplicate(observe_root: &Path) -> Result<RuleSection, MigrateError> {
    let mut rule = section(
        RULE_SURFACE_DUP,
        "report whether the desk snapshot is a byte-for-byte copy of the base snapshot; \
         never a deletion candidate, because both are live surface reads",
    );
    let base = observe_root.join(SURFACE_SNAPSHOT);
    let desk = observe_root.join(SURFACE_DESK_SNAPSHOT);
    if !base.is_file() || !desk.is_file() {
        rule.notes.push(format!(
            "{SURFACE_SNAPSHOT} / {SURFACE_DESK_SNAPSHOT}: not both present"
        ));
        return Ok(seal(rule));
    }
    let base_bytes = fs::read(&base).map_err(|err| MigrateError::io(&base, err))?;
    let desk_bytes = fs::read(&desk).map_err(|err| MigrateError::io(&desk, err))?;
    if base_bytes == desk_bytes {
        rule.notes.push(format!(
            "{SURFACE_DESK_SNAPSHOT} is byte-identical to {SURFACE_SNAPSHOT} ({} bytes each); one \
             writer could serve both reads",
            base_bytes.len()
        ));
    } else {
        rule.notes.push(format!(
            "{SURFACE_DESK_SNAPSHOT} ({} bytes) differs from {SURFACE_SNAPSHOT} ({} bytes)",
            desk_bytes.len(),
            base_bytes.len()
        ));
    }
    Ok(seal(rule))
}

// ── approval + apply ────────────────────────────────────────────────────────

/// A validated owner approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalToken {
    /// Date the owner wrote in the token.
    pub date: NaiveDate,
    /// The exact line that was accepted, for the apply record.
    pub line: String,
}

/// Reads and validates an approval file.
///
/// The accepted content is exactly one line, `APPROVED-BY-OWNER <YYYY-MM-DD>`,
/// with surrounding whitespace trimmed. Everything else — a missing file, an
/// empty file, extra lines, a different phrase, an unparsable date — is
/// [`MigrateError::ApprovalRefused`]. The check is deliberately unforgiving:
/// this token is the only thing standing between the tool and the owner's data.
pub fn read_approval(path: &Path) -> Result<ApprovalToken, MigrateError> {
    let text = fs::read_to_string(path).map_err(|err| MigrateError::ApprovalRefused {
        reason: format!("{}: {err}", path.display()),
    })?;
    let line = text.trim();
    if line.lines().count() != 1 {
        return Err(MigrateError::ApprovalRefused {
            reason: format!(
                "{}: expected exactly one line `{APPROVAL_PREFIX} <YYYY-MM-DD>`, found {} lines",
                path.display(),
                line.lines().count()
            ),
        });
    }
    let rest = line
        .strip_prefix(APPROVAL_PREFIX)
        .ok_or_else(|| MigrateError::ApprovalRefused {
            reason: format!(
                "{}: content does not start with `{APPROVAL_PREFIX}`",
                path.display()
            ),
        })?;
    let date_text = rest.strip_prefix(' ').unwrap_or(rest).trim();
    let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d").map_err(|err| {
        MigrateError::ApprovalRefused {
            reason: format!(
                "{}: {date_text:?} is not a YYYY-MM-DD date: {err}",
                path.display()
            ),
        }
    })?;
    Ok(ApprovalToken {
        date,
        line: line.to_string(),
    })
}

/// A one-shot token is good for the day the owner wrote it and the day after
/// (KST), never longer: a file written once must not authorise a later run
/// (DAT-30 ④, owner 2026-10-08). `today` is the caller's KST date — this crate
/// does not read the wall clock.
pub fn check_fresh(token: &ApprovalToken, today: NaiveDate) -> Result<(), MigrateError> {
    let yesterday = today.pred_opt().unwrap_or(today);
    if token.date == today || token.date == yesterday {
        return Ok(());
    }
    Err(MigrateError::ApprovalRefused {
        reason: format!(
            "`{}` is dated {} — a one-shot approval is valid only on its day or the day after (today {today} KST)",
            token.line, token.date
        ),
    })
}

/// First line of a standing approval.
pub const STANDING_PREFIX: &str = "APPROVED-BY-OWNER-STANDING";
/// The longest a standing approval may run, in days from its date.
pub const STANDING_MAX_DAYS: i64 = 92;

/// A validated standing owner approval: one scope, a date range, caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StandingApproval {
    /// Date the owner gave it.
    pub date: NaiveDate,
    /// The one job it covers.
    pub scope: String,
    /// Last day it is valid (inclusive).
    pub expires: NaiveDate,
    /// Most ledger events one day may write.
    pub max_events: u64,
    /// Most windows one day may close.
    pub max_closes: u64,
    /// The accepted content on one line, for the apply record.
    pub line: String,
}

/// Reads and validates a standing approval for `scope` on `today` (KST).
///
/// The accepted content is exactly five lines, in this order, nothing else:
/// `APPROVED-BY-OWNER-STANDING <YYYY-MM-DD>` · `scope=<scope>` ·
/// `expires=<YYYY-MM-DD>` · `max_events=<n>` · `max_closes=<n>`, with
/// `date <= today <= expires <= date + 92 days`. Anything else — another scope,
/// an expired or future date, an extra line or key — is
/// [`MigrateError::ApprovalRefused`]; deleting the file stops the job.
pub fn read_standing_approval(
    path: &Path,
    scope: &str,
    today: NaiveDate,
) -> Result<StandingApproval, MigrateError> {
    let refuse = |why: String| MigrateError::ApprovalRefused {
        reason: format!("{}: {why}", path.display()),
    };
    let text = fs::read_to_string(path).map_err(|err| refuse(err.to_string()))?;
    let lines: Vec<&str> = text.trim().lines().map(str::trim).collect();
    let [head, scope_line, expires_line, events_line, closes_line] = lines.as_slice() else {
        return Err(refuse(format!(
            "expected exactly five lines (`{STANDING_PREFIX} <date>`, scope=, expires=, max_events=, max_closes=), found {}",
            lines.len()
        )));
    };
    let day = |text: &str, what: &str| {
        NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .map_err(|err| refuse(format!("{what} {text:?} is not a YYYY-MM-DD date: {err}")))
    };
    let value = |line: &str, key: &str| -> Result<String, MigrateError> {
        line.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('='))
            .map(str::to_string)
            .ok_or_else(|| refuse(format!("expected `{key}=…`, found {line:?}")))
    };
    let count = |line: &str, key: &str| -> Result<u64, MigrateError> {
        let text = value(line, key)?;
        text.parse::<u64>()
            .map_err(|err| refuse(format!("{key} {text:?}: {err}")))
    };
    let date_text = head
        .strip_prefix(STANDING_PREFIX)
        .and_then(|rest| rest.strip_prefix(' '))
        .ok_or_else(|| {
            refuse(format!(
                "the first line does not start with `{STANDING_PREFIX} `"
            ))
        })?;
    let date = day(date_text.trim(), "the approval date")?;
    let given_scope = value(scope_line, "scope")?;
    if given_scope != scope {
        return Err(refuse(format!(
            "scope {given_scope:?} does not cover {scope:?}"
        )));
    }
    let expires = day(&value(expires_line, "expires")?, "expires")?;
    let max_events = count(events_line, "max_events")?;
    let max_closes = count(closes_line, "max_closes")?;
    if expires < date || (expires - date).num_days() > STANDING_MAX_DAYS {
        return Err(refuse(format!(
            "expires {expires} must be within {STANDING_MAX_DAYS} days after {date}"
        )));
    }
    if today < date || today > expires {
        return Err(refuse(format!(
            "valid {date}..{expires}, today is {today} (KST)"
        )));
    }
    Ok(StandingApproval {
        date,
        scope: given_scope,
        expires,
        max_events,
        max_closes,
        line: lines.join(" | "),
    })
}

/// What one applied candidate did.
#[derive(Clone, Debug, Serialize)]
pub struct AppliedEntry {
    /// Rule that proposed it.
    pub rule_id: String,
    /// Source path, relative to the observe root.
    pub path: String,
    /// Action performed.
    pub action: CandidateAction,
    /// Bytes freed from the observe tree.
    pub bytes: u64,
    /// Where it went, for a move.
    pub moved_to: Option<String>,
    /// True when the journal showed the work had already landed, so this run
    /// only reconciled the record.
    pub already_done: bool,
}

/// Result of executing a plan.
#[derive(Clone, Debug, Serialize)]
pub struct ApplyReport {
    /// Contract name, [`APPLY_SCHEMA`].
    pub schema_version: &'static str,
    /// The approval line that authorised the run.
    pub approval: String,
    /// Journal this run appended to.
    pub journal: String,
    /// Everything the plan asked for, in plan order.
    pub applied: Vec<AppliedEntry>,
    /// Bytes removed from the observe tree by **this** run.
    pub bytes: u64,
    /// Entries this run found already done and skipped.
    pub resumed: u64,
}

/// One reason the plan may not be executed. Every reason is collected before
/// anything is touched; the apply never starts with one outstanding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PreflightFailure {
    /// Rule the candidate belongs to, or `plan` for a document-level problem.
    pub rule_id: String,
    /// Candidate path, or the offending field.
    pub path: String,
    /// What is wrong.
    pub reason: String,
}

impl std::fmt::Display for PreflightFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}: {}", self.rule_id, self.path, self.reason)
    }
}

/// Where an apply is asked to stop, simulating a crash at that exact point.
///
/// Public on purpose, like `stock_lake::commit::FailPoint`: the resume path is
/// only trustworthy if a test can produce the half-applied state it exists for,
/// and an operator reproducing an incident needs the same lever.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ApplyStop {
    /// Run the plan to completion.
    #[default]
    None,
    /// Stop once this many candidates have been applied **and journalled**.
    AfterCandidate(usize),
}

/// Everything one apply needs.
#[derive(Clone, Copy, Debug)]
pub struct ApplyRequest<'a> {
    /// The plan to execute.
    pub plan: &'a RetentionPlan,
    /// Where the plan document lives; its digest goes into the journal so a
    /// resume cannot be pointed at a different plan.
    pub plan_path: &'a Path,
    /// Observe root the plan was built against.
    pub observe_root: &'a Path,
    /// Archive root the plan was built against.
    pub archive_root: &'a Path,
    /// Validated owner approval.
    pub approval: &'a ApprovalToken,
    /// Directory the journal is written into.
    pub out_dir: &'a Path,
}

/// Read-only check of the **whole** plan against the tree as it is now.
///
/// This is the fix for the half-apply hazard: a loop that deletes as it goes
/// leaves candidates 1..N-1 gone when candidate N turns out to be impossible,
/// and at that point neither the plan nor the tree describes what happened.
/// Every reason is collected, nothing short-circuits, and an empty result is the
/// only thing that lets a mutation start.
///
/// Checked here:
///
/// * the plan's schema and every `rule_id` is one this build knows;
/// * no rule carries a blocker (a knowingly incomplete judgement is not a
///   licence to delete the part it did judge);
/// * the plan's roots are the roots it is being applied to;
/// * every source exists, is still a file/directory as recorded, and still has
///   the recorded size, modification time **and digest**;
/// * every archive move names a target, no two candidates name the same target,
///   no target already exists — an identical file already in the archive is a
///   collision, not a shortcut — and no ancestor of a target is a regular file,
///   which would make `create_dir_all` fail halfway through the apply;
/// * `plan_path` holds byte for byte the plan that is being applied, so the
///   journal's digest binds the in-memory plan and the document a resume reloads.
///
/// `done` names candidates a journal already recorded as applied; their sources
/// are legitimately gone and are not checked.
pub fn preflight(
    request: &ApplyRequest<'_>,
    done: &BTreeSet<String>,
) -> Result<Vec<PreflightFailure>, MigrateError> {
    let mut failures = Vec::new();
    let plan = request.plan;
    if plan.schema_version != REPORT_SCHEMA {
        failures.push(PreflightFailure {
            rule_id: "plan".to_string(),
            path: "schema_version".to_string(),
            reason: format!("{:?} is not {REPORT_SCHEMA}", plan.schema_version),
        });
    }
    for (field, planned, actual) in [
        ("observe_root", &plan.observe_root, request.observe_root),
        ("archive_root", &plan.archive_root, request.archive_root),
    ] {
        if planned != &actual.display().to_string() {
            failures.push(PreflightFailure {
                rule_id: "plan".to_string(),
                path: field.to_string(),
                reason: format!(
                    "the plan was built for {planned:?} but is being applied to {:?}",
                    actual.display()
                ),
            });
        }
    }

    check_plan_binding(request, &mut failures);

    // Every path is judged before any is joined onto a root (8th audit part B): one that
    // could leave its root is refused, and its source and target are not looked at.
    let escaping = check_paths(plan);
    let refused: BTreeSet<&str> = escaping
        .iter()
        .map(|failure| failure.path.as_str())
        .collect();
    let mut targets: BTreeMap<String, String> = BTreeMap::new();
    for rule in &plan.rules {
        if !KNOWN_RULES.contains(&rule.rule_id.as_str()) {
            failures.push(PreflightFailure {
                rule_id: rule.rule_id.clone(),
                path: "rule_id".to_string(),
                reason: format!("unknown rule; this build knows {}", KNOWN_RULES.join(", ")),
            });
        }
        for blocker in &rule.blockers {
            failures.push(PreflightFailure {
                rule_id: rule.rule_id.clone(),
                path: "blockers".to_string(),
                reason: format!("the rule could not judge part of the tree: {blocker}"),
            });
        }
        for candidate in &rule.candidates {
            if done.contains(&candidate.path) || refused.contains(candidate.path.as_str()) {
                continue;
            }
            check_source(request, rule, candidate, &mut failures)?;
            check_target(request, rule, candidate, &mut targets, &mut failures);
        }
    }
    failures.extend(escaping);
    failures
        .sort_by(|a, b| (&a.rule_id, &a.path, &a.reason).cmp(&(&b.rule_id, &b.path, &b.reason)));
    Ok(failures)
}

/// Why `value`, a plan path relative to its root (`/`-separated), could leave that
/// root once joined onto it; `None` when it cannot (8th audit part B, LOW). The plan is
/// the operator's document, bound by digest to the journal, and a resume reloads it —
/// so its paths are judged as untrusted text before any is joined: empty, a `\`
/// separator, a leading `/` (absolute), an empty, `.` or `..` segment, or a segment with
/// `:` (a drive, as in `C:`, or an alternate data stream) is refused.
///
/// `stock_lake::layout::check_relative` is not used: it also refuses the lake's own
/// generation directories (`gen-*`), which retention legitimately names.
fn relative_path_refusal(value: &str) -> Option<String> {
    if value.is_empty() {
        return Some("is empty".to_string());
    }
    if value.contains('\\') {
        return Some("uses '\\'; a plan path is '/'-separated".to_string());
    }
    if value.starts_with('/') {
        return Some("is absolute".to_string());
    }
    for segment in value.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Some(format!(
                "has the segment {segment:?}; a plan path stays under its root"
            ));
        }
        if segment.contains(':') {
            return Some(format!(
                "has the segment {segment:?}, a drive or a stream; a plan path stays under its \
                 root"
            ));
        }
    }
    None
}

/// Every candidate path and archive target of `plan` that could leave its root
/// ([`relative_path_refusal`]), as preflight failures naming the candidate.
fn check_paths(plan: &RetentionPlan) -> Vec<PreflightFailure> {
    let mut failures = Vec::new();
    for rule in &plan.rules {
        for candidate in &rule.candidates {
            if let Some(reason) = relative_path_refusal(&candidate.path) {
                failures.push(PreflightFailure {
                    rule_id: rule.rule_id.clone(),
                    path: candidate.path.clone(),
                    reason: format!("the candidate path {reason}"),
                });
            }
            if let Some(target) = candidate.archive_target.as_deref()
                && let Some(reason) = relative_path_refusal(target)
            {
                failures.push(PreflightFailure {
                    rule_id: rule.rule_id.clone(),
                    path: candidate.path.clone(),
                    reason: format!("the archive target {target:?} {reason}"),
                });
            }
        }
    }
    failures
}

fn check_source(
    request: &ApplyRequest<'_>,
    rule: &RuleSection,
    candidate: &Candidate,
    failures: &mut Vec<PreflightFailure>,
) -> Result<(), MigrateError> {
    let source = source_path(request.observe_root, candidate);
    let refuse = |reason: String, failures: &mut Vec<PreflightFailure>| {
        failures.push(PreflightFailure {
            rule_id: rule.rule_id.clone(),
            path: candidate.path.clone(),
            reason,
        });
    };
    let Ok(meta) = fs::symlink_metadata(&source) else {
        refuse(
            format!("{} is in the plan but not on disk", source.display()),
            failures,
        );
        return Ok(());
    };
    if meta.is_dir() != candidate.is_dir {
        refuse(
            format!(
                "the plan recorded is_dir={} but {} is a {}",
                candidate.is_dir,
                source.display(),
                if meta.is_dir() { "directory" } else { "file" }
            ),
            failures,
        );
        return Ok(());
    }
    let (bytes, mtime_ns, sha256) = if candidate.is_dir {
        crate::tree_identity(&source)?
    } else {
        crate::file_identity(&source)?
    };
    for (field, planned, actual) in [
        ("bytes", candidate.bytes.to_string(), bytes.to_string()),
        (
            "mtime_ns",
            candidate.mtime_ns.to_string(),
            mtime_ns.to_string(),
        ),
        ("sha256", candidate.sha256.clone(), sha256),
    ] {
        if planned != actual {
            refuse(
                format!(
                    "{field} changed since the plan was built: planned {planned}, found {actual}"
                ),
                failures,
            );
        }
    }
    Ok(())
}

fn check_target(
    request: &ApplyRequest<'_>,
    rule: &RuleSection,
    candidate: &Candidate,
    targets: &mut BTreeMap<String, String>,
    failures: &mut Vec<PreflightFailure>,
) {
    if candidate.action != CandidateAction::ArchiveMove {
        return;
    }
    let mut refuse = |reason: String| {
        failures.push(PreflightFailure {
            rule_id: rule.rule_id.clone(),
            path: candidate.path.clone(),
            reason,
        });
    };
    let Some(relative) = candidate.archive_target.as_deref() else {
        refuse("an archive move with no archive_target".to_string());
        return;
    };
    if let Some(first) = targets.insert(relative.to_string(), candidate.path.clone()) {
        refuse(format!(
            "archive target {relative} is also claimed by {first}"
        ));
        return;
    }
    let target = target_path(request.archive_root, relative);
    // `symlink_metadata`, not `exists`: a dangling or looping link at the
    // destination follows to nothing, yet the rename would still collide with
    // the link itself.
    if fs::symlink_metadata(&target).is_ok() {
        refuse(format!(
            "archive target {} already exists; an occupied destination is a collision, \
             not a shortcut",
            target.display()
        ));
        return;
    }
    // `create_dir_all` fails when any ancestor of the destination is a regular
    // file, and it fails *during* the apply — after earlier candidates are
    // already gone. The whole chain is therefore proven buildable here.
    if let Some((blocker, why)) = file_in_path(&target) {
        refuse(format!(
            "archive target {} cannot be created: {} {why}",
            target.display(),
            blocker.display()
        ));
    }
}

/// First ancestor of `target` that `create_dir_all` could not pass through,
/// with the reason.
///
/// `target` itself is excluded: its existence is the collision check above.
/// Symlinks are followed, exactly as `create_dir_all` follows them: a link to a
/// directory is a usable ancestor (macOS keeps every temp path under `/var`,
/// itself a link to `/private/var`). Everything else that is *present* blocks
/// the chain — a real non-directory, and a link that resolves to nothing
/// (dangling) or to itself (a loop). Those two answer `fs::metadata` with an
/// error, and an error is not evidence that the path is free: `create_dir_all`
/// fails on them during the apply, after earlier candidates are already gone.
/// Only an ancestor that is genuinely absent (`NotFound` on the link itself) is
/// left for `create_dir_all` to build.
fn file_in_path(target: &Path) -> Option<(PathBuf, &'static str)> {
    let mut chain: Vec<&Path> = target.ancestors().skip(1).collect();
    chain.reverse();
    chain
        .into_iter()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .find_map(|ancestor| {
            let blocked = match fs::symlink_metadata(ancestor) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => Some("cannot be inspected"),
                Ok(link) if link.file_type().is_symlink() => match fs::metadata(ancestor) {
                    Ok(meta) if meta.is_dir() => None,
                    Ok(_) => Some("is a file, not a directory"),
                    Err(_) => Some("is a symlink that does not resolve to a directory"),
                },
                Ok(meta) if meta.is_dir() => None,
                Ok(_) => Some("is a file, not a directory"),
            };
            blocked.map(|why| (ancestor.to_path_buf(), why))
        })
}

/// The plan exactly as [`write_plan`] would write it.
///
/// The apply is authorised for the plan **in memory**, and the resume reloads
/// the plan **from disk**; binding the journal's digest to these bytes is what
/// makes those two the same document. Without it a caller could execute plan A
/// while the journal recorded the digest of plan B, and the resume would then
/// happily finish B.
fn plan_canonical_bytes(plan: &RetentionPlan) -> Result<Vec<u8>, MigrateError> {
    let mut bytes = serde_json::to_vec_pretty(plan).map_err(|err| MigrateError::Json {
        path: REPORT_FILE.to_string(),
        detail: err.to_string(),
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Is `plan_path` the document this apply is executing?
fn check_plan_binding(request: &ApplyRequest<'_>, failures: &mut Vec<PreflightFailure>) {
    let mut refuse = |reason: String| {
        failures.push(PreflightFailure {
            rule_id: "plan".to_string(),
            path: request.plan_path.display().to_string(),
            reason,
        });
    };
    let canonical = match plan_canonical_bytes(request.plan) {
        Ok(bytes) => bytes,
        Err(err) => {
            refuse(format!("the plan cannot be serialised: {err}"));
            return;
        }
    };
    match fs::read(request.plan_path) {
        Ok(on_disk) if on_disk == canonical => {}
        Ok(on_disk) => refuse(format!(
            "does not hold the plan being applied (file sha256 {}, plan sha256 {})",
            crate::bytes_sha256(&on_disk),
            crate::bytes_sha256(&canonical)
        )),
        Err(err) => refuse(format!("cannot be read: {err}")),
    }
}

fn source_path(observe_root: &Path, candidate: &Candidate) -> PathBuf {
    observe_root.join(candidate.path.replace('/', MAIN_SEPARATOR_STR))
}

fn target_path(archive_root: &Path, relative: &str) -> PathBuf {
    archive_root.join(relative.replace('/', MAIN_SEPARATOR_STR))
}

/// Executes a plan. **Requires** a token from [`read_approval`].
///
/// Order: [`preflight`] the whole plan, then mutate in plan order, journalling
/// `planned` before and `done` after each candidate with an `fsync` on both, so
/// an interrupted run can be finished by [`resume_apply`] instead of being
/// guessed at.
pub fn apply_plan(request: &ApplyRequest<'_>) -> Result<ApplyReport, MigrateError> {
    apply_plan_with(request, ApplyStop::None)
}

/// [`apply_plan`] with a crash injected after `stop`'s candidate.
///
/// Nothing at all — not even the `--out` directory or the journal — is created
/// before [`preflight`] has passed: a refused apply leaves the filesystem
/// exactly as it found it.
pub fn apply_plan_with(
    request: &ApplyRequest<'_>,
    stop: ApplyStop,
) -> Result<ApplyReport, MigrateError> {
    let done = BTreeSet::new();
    let canonical = require_preflight(request, &done)?;
    let mut journal = Journal::begin(request, &crate::bytes_sha256(&canonical))?;
    run_mutations(request, &mut journal, &done, stop)
}

/// Runs [`preflight`] and returns the canonical plan bytes it proved are also on
/// disk. Any failure comes back as [`MigrateError::PreflightFailed`], before the
/// caller has touched anything.
fn require_preflight(
    request: &ApplyRequest<'_>,
    done: &BTreeSet<String>,
) -> Result<Vec<u8>, MigrateError> {
    let failures = preflight(request, done)?;
    if !failures.is_empty() {
        return Err(MigrateError::PreflightFailed {
            failures: failures.iter().map(ToString::to_string).collect(),
        });
    }
    plan_canonical_bytes(request.plan)
}

/// Finishes an interrupted apply from its journal.
///
/// The journal names the plan and its digest, so the resume executes **the same
/// plan** or nothing. Candidates already recorded `done` are skipped; a
/// candidate recorded `planned` without a `done` is the genuinely unknown case
/// and is reconciled from the filesystem — the work either landed (source gone,
/// archive target present) or it did not (source still there, target absent).
/// Anything else, such as both the source and its archive copy existing, is
/// refused for a human to look at.
pub fn resume_apply(
    journal_path: &Path,
    approval: &ApprovalToken,
) -> Result<ApplyReport, MigrateError> {
    resume_apply_with(journal_path, approval, ApplyStop::None)
}

/// [`resume_apply`] with a crash injected after `stop`'s candidate.
pub fn resume_apply_with(
    journal_path: &Path,
    approval: &ApprovalToken,
    stop: ApplyStop,
) -> Result<ApplyReport, MigrateError> {
    let invalid = |reason: String| MigrateError::JournalInvalid {
        path: journal_path.display().to_string(),
        reason,
    };
    let events = read_journal(journal_path)?;
    let Some(JournalEvent::Begin(begin)) = events.first().cloned() else {
        return Err(invalid("the first line is not a `begin` event".to_string()));
    };
    if begin.approval != approval.line {
        return Err(MigrateError::ApprovalRefused {
            reason: format!(
                "{}: the journal was opened with {:?}; a resume must carry the same approval",
                journal_path.display(),
                begin.approval
            ),
        });
    }

    let plan_path = PathBuf::from(&begin.plan_path);
    let plan_bytes = fs::read(&plan_path).map_err(|err| MigrateError::io(&plan_path, err))?;
    let digest = crate::bytes_sha256(&plan_bytes);
    if digest != begin.plan_sha256 {
        return Err(invalid(format!(
            "{} has changed since the journal was opened (sha256 {} != {})",
            plan_path.display(),
            digest,
            begin.plan_sha256
        )));
    }
    let plan: RetentionPlan =
        serde_json::from_slice(&plan_bytes).map_err(|err| MigrateError::json(&plan_path, err))?;

    let observe_root = PathBuf::from(&begin.observe_root);
    let archive_root = PathBuf::from(&begin.archive_root);
    let request = ApplyRequest {
        plan: &plan,
        plan_path: &plan_path,
        observe_root: &observe_root,
        archive_root: &archive_root,
        approval,
        out_dir: journal_path
            .parent()
            .ok_or_else(|| invalid("the journal has no parent directory".to_string()))?,
    };

    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut started: BTreeSet<String> = BTreeSet::new();
    for event in &events {
        match event {
            JournalEvent::Planned(entry) => {
                started.insert(entry.path.clone());
            }
            JournalEvent::Done(entry) => {
                done.insert(entry.path.clone());
            }
            JournalEvent::Begin(_) | JournalEvent::Complete(_) => {}
        }
    }
    // Settling a candidate joins its path onto a root: every path is judged first
    // (8th audit part B), as the preflight below judges it again.
    let escaping = check_paths(&plan);
    if !escaping.is_empty() {
        return Err(MigrateError::PreflightFailed {
            failures: escaping.iter().map(ToString::to_string).collect(),
        });
    }
    // A candidate that was announced but never confirmed is the only genuinely
    // unknown state; settle it from the filesystem before anything is checked.
    for rule in &plan.rules {
        for candidate in &rule.candidates {
            if !started.contains(&candidate.path) || done.contains(&candidate.path) {
                continue;
            }
            if landed(&request, candidate)? {
                done.insert(candidate.path.clone());
            }
        }
    }

    require_preflight(&request, &done)?;
    let mut journal = Journal::append(journal_path)?;
    run_mutations(&request, &mut journal, &done, stop)
}

/// Every record of a journal, with the two ways a journal stops being evidence
/// refused up front.
///
/// * **Torn tail.** Every record this crate writes ends in `\n` and is fsynced,
///   so a last line without one is a write that did not finish. `lines()` would
///   hand it over as a complete record; a half-written `done` read as a `done`
///   is exactly the wrong answer.
/// * **More than one `begin`.** Two opening records mean two applies wrote into
///   one file, and "which plan is this" no longer has a single answer. Picking
///   the first is a silent choice between two truths.
fn read_journal(path: &Path) -> Result<Vec<JournalEvent>, MigrateError> {
    let invalid = |reason: String| MigrateError::JournalInvalid {
        path: path.display().to_string(),
        reason,
    };
    let text = fs::read_to_string(path).map_err(|err| MigrateError::io(path, err))?;
    if !text.is_empty() && !text.ends_with('\n') {
        return Err(invalid(
            "the last record is not newline terminated: torn write, the record never completed"
                .to_string(),
        ));
    }
    let mut events = Vec::new();
    let mut begins = 0_usize;
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let event: JournalEvent = serde_json::from_str(line)
            .map_err(|err| invalid(format!("line {}: {err}", index + 1)))?;
        if matches!(event, JournalEvent::Begin(_)) {
            begins += 1;
        }
        events.push(event);
    }
    if begins > 1 {
        return Err(invalid(format!(
            "ambiguous: {begins} `begin` records, so the journal does not name one plan; \
             split it or start a new apply"
        )));
    }
    Ok(events)
}

/// Did an announced-but-unconfirmed candidate's mutation actually happen?
fn landed(request: &ApplyRequest<'_>, candidate: &Candidate) -> Result<bool, MigrateError> {
    let source = source_path(request.observe_root, candidate);
    match candidate.action {
        CandidateAction::Delete => Ok(!source.exists()),
        CandidateAction::ArchiveMove => {
            let Some(relative) = candidate.archive_target.as_deref() else {
                return Ok(false);
            };
            let target = target_path(request.archive_root, relative);
            match (source.exists(), target.exists()) {
                (false, true) => Ok(true),
                (true, false) => Ok(false),
                (true, true) => Err(MigrateError::invalid(
                    "journal",
                    format!(
                        "{} and its archive copy {} both exist; the interrupted move cannot be \
                         judged automatically",
                        source.display(),
                        target.display()
                    ),
                )),
                (false, false) => Err(MigrateError::invalid(
                    "journal",
                    format!(
                        "neither {} nor its archive copy {} exists; the file is unaccounted for",
                        source.display(),
                        target.display()
                    ),
                )),
            }
        }
    }
}

/// The mutation loop. [`require_preflight`] has already passed when this runs —
/// it is never called directly.
fn run_mutations(
    request: &ApplyRequest<'_>,
    journal: &mut Journal,
    done: &BTreeSet<String>,
    stop: ApplyStop,
) -> Result<ApplyReport, MigrateError> {
    let mut applied = Vec::new();
    let mut bytes = 0_u64;
    let mut resumed = 0_u64;
    let mut index = 0_usize;
    for rule in &request.plan.rules {
        for candidate in &rule.candidates {
            if done.contains(&candidate.path) {
                resumed += 1;
                applied.push(AppliedEntry {
                    rule_id: rule.rule_id.clone(),
                    path: candidate.path.clone(),
                    action: candidate.action,
                    bytes: candidate.bytes,
                    moved_to: candidate.archive_target.clone(),
                    already_done: true,
                });
                continue;
            }
            journal.planned(&rule.rule_id, candidate)?;
            let moved_to = mutate(request, candidate)?;
            journal.done(&rule.rule_id, candidate, moved_to.as_deref())?;
            bytes += candidate.bytes;
            applied.push(AppliedEntry {
                rule_id: rule.rule_id.clone(),
                path: candidate.path.clone(),
                action: candidate.action,
                bytes: candidate.bytes,
                moved_to,
                already_done: false,
            });
            index += 1;
            if stop == ApplyStop::AfterCandidate(index - 1) {
                return Err(MigrateError::ApplyStopped { index: index - 1 });
            }
        }
    }
    journal.complete(applied.len() as u64, bytes)?;
    Ok(ApplyReport {
        schema_version: APPLY_SCHEMA,
        approval: request.approval.line.clone(),
        journal: journal.path.display().to_string(),
        applied,
        bytes,
        resumed,
    })
}

/// The one place this crate removes or moves anything.
fn mutate(
    request: &ApplyRequest<'_>,
    candidate: &Candidate,
) -> Result<Option<String>, MigrateError> {
    let source = source_path(request.observe_root, candidate);
    match candidate.action {
        CandidateAction::Delete => {
            if candidate.is_dir {
                fs::remove_dir_all(&source).map_err(|err| MigrateError::io(&source, err))?;
            } else {
                fs::remove_file(&source).map_err(|err| MigrateError::io(&source, err))?;
            }
            Ok(None)
        }
        CandidateAction::ArchiveMove => {
            // Preflight proved the target is named and free; anything else here
            // is a race, and a rename that fails is reported, never replaced by
            // a silent copy.
            let relative = candidate.archive_target.as_deref().ok_or_else(|| {
                MigrateError::invalid(
                    "plan",
                    format!("{} is an archive move with no target", candidate.path),
                )
            })?;
            let target = target_path(request.archive_root, relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|err| MigrateError::io(parent, err))?;
            }
            fs::rename(&source, &target).map_err(|err| MigrateError::io(&target, err))?;
            Ok(Some(relative.to_string()))
        }
    }
}

// ── journal ─────────────────────────────────────────────────────────────────

/// Opening record of an apply journal.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalBegin {
    /// Contract name, [`JOURNAL_SCHEMA`].
    pub schema_version: String,
    /// Approval line that authorised the run; a resume must match it.
    pub approval: String,
    /// Observe root of the run.
    pub observe_root: String,
    /// Archive root of the run.
    pub archive_root: String,
    /// Plan document this journal executes.
    pub plan_path: String,
    /// Digest of the plan document's bytes.
    pub plan_sha256: String,
    /// Candidates the plan carries.
    pub candidates: u64,
}

/// One candidate's record in the journal.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalEntry {
    /// Rule that proposed it.
    pub rule_id: String,
    /// Candidate path, relative to the observe root.
    pub path: String,
    /// Action.
    pub action: CandidateAction,
    /// Bytes.
    pub bytes: u64,
    /// Identity the plan recorded, repeated so the journal is self-contained.
    pub sha256: String,
    /// Archive destination, for a move that completed.
    #[serde(default)]
    pub moved_to: Option<String>,
}

/// Closing record.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalComplete {
    /// Candidates accounted for.
    pub applied: u64,
    /// Bytes freed by the run that wrote this line.
    pub bytes: u64,
}

/// One line of the journal.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JournalEvent {
    /// Opening record.
    Begin(JournalBegin),
    /// About to mutate this candidate.
    Planned(JournalEntry),
    /// The mutation returned.
    Done(JournalEntry),
    /// Every candidate is accounted for.
    Complete(JournalComplete),
}

/// Append-only apply journal, fsynced line by line.
struct Journal {
    path: PathBuf,
    file: fs::File,
}

impl Journal {
    fn begin(request: &ApplyRequest<'_>, plan_sha256: &str) -> Result<Journal, MigrateError> {
        fs::create_dir_all(request.out_dir)
            .map_err(|err| MigrateError::io(request.out_dir, err))?;
        let path = request.out_dir.join(JOURNAL_FILE);
        // `create_new`: a journal that already exists belongs to another apply.
        // Appending a second `begin` to it is what makes a journal ambiguous
        // later, so the ambiguity is refused at the source instead of being
        // detected at resume time.
        let file = fs::OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::AlreadyExists {
                    MigrateError::JournalInvalid {
                        path: path.display().to_string(),
                        reason: "a journal from an earlier apply is already here; finish it with \
                                 --resume or move it aside"
                            .to_string(),
                    }
                } else {
                    MigrateError::io(&path, err)
                }
            })?;
        let mut journal = Journal { path, file };
        journal.write(&JournalEvent::Begin(JournalBegin {
            schema_version: JOURNAL_SCHEMA.to_string(),
            approval: request.approval.line.clone(),
            observe_root: request.observe_root.display().to_string(),
            archive_root: request.archive_root.display().to_string(),
            plan_path: request.plan_path.display().to_string(),
            plan_sha256: plan_sha256.to_string(),
            candidates: request.plan.total_candidates,
        }))?;
        Ok(journal)
    }

    fn append(path: &Path) -> Result<Journal, MigrateError> {
        let file = fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|err| MigrateError::io(path, err))?;
        Ok(Journal {
            path: path.to_path_buf(),
            file,
        })
    }

    fn planned(&mut self, rule_id: &str, candidate: &Candidate) -> Result<(), MigrateError> {
        self.write(&JournalEvent::Planned(entry(rule_id, candidate, None)))
    }

    fn done(
        &mut self,
        rule_id: &str,
        candidate: &Candidate,
        moved_to: Option<&str>,
    ) -> Result<(), MigrateError> {
        self.write(&JournalEvent::Done(entry(rule_id, candidate, moved_to)))
    }

    fn complete(&mut self, applied: u64, bytes: u64) -> Result<(), MigrateError> {
        self.write(&JournalEvent::Complete(JournalComplete { applied, bytes }))
    }

    /// One line, flushed and fsynced before the caller continues. Without the
    /// `sync_all` the journal could be the thing that is missing after the crash
    /// it exists to survive.
    fn write(&mut self, event: &JournalEvent) -> Result<(), MigrateError> {
        let mut line = serde_json::to_vec(event).map_err(|err| MigrateError::Json {
            path: self.path.display().to_string(),
            detail: err.to_string(),
        })?;
        line.push(b'\n');
        self.file
            .write_all(&line)
            .map_err(|err| MigrateError::io(&self.path, err))?;
        self.file
            .sync_all()
            .map_err(|err| MigrateError::io(&self.path, err))
    }
}

fn entry(rule_id: &str, candidate: &Candidate, moved_to: Option<&str>) -> JournalEntry {
    JournalEntry {
        rule_id: rule_id.to_string(),
        path: candidate.path.clone(),
        action: candidate.action,
        bytes: candidate.bytes,
        sha256: candidate.sha256.clone(),
        moved_to: moved_to.map(ToString::to_string),
    }
}

/// Writes the plan into `out_dir` as [`REPORT_FILE`].
pub fn write_plan(plan: &RetentionPlan, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    crate::write_report(out_dir, REPORT_FILE, plan)
}

/// Loads a plan document written by [`write_plan`].
pub fn read_plan(path: &Path) -> Result<RetentionPlan, MigrateError> {
    let bytes = fs::read(path).map_err(|err| MigrateError::io(path, err))?;
    serde_json::from_slice(&bytes).map_err(|err| MigrateError::json(path, err))
}

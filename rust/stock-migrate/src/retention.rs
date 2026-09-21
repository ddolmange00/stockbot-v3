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

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde::Serialize;
use stock_domain::lake::ARCHIVE_LEGACY_JSON;

use crate::error::MigrateError;
use crate::{newest_mtime_ns, sorted_dir, tree_bytes, utc_string, walk_files};

/// Contract name of the plan document.
pub const REPORT_SCHEMA: &str = "retention_plan.v1";
/// File name [`write_plan`] writes.
pub const REPORT_FILE: &str = "retention_plan.v1.json";

/// Rule id: SEC bulk-index generations, keep newest 1 + previous 1.
pub const RULE_SEC_GENERATIONS: &str = "R1_SEC_GENERATION_KEEP_2";
/// Rule id: DART analysis cache TTL.
pub const RULE_DART_TTL: &str = "R2_DART_CACHE_TTL";
/// Rule id: orphaned atomic-write temp files at the observe root.
pub const RULE_ORPHAN_TMP: &str = "R3_ORPHAN_TMP";
/// Rule id: duplicate surface snapshot (report only).
pub const RULE_SURFACE_DUP: &str = "R4_SURFACE_SNAPSHOT_DUPLICATE";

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
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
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
#[derive(Clone, Debug, Serialize)]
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
    /// Why it qualifies.
    pub reason: String,
    /// Destination for [`CandidateAction::ArchiveMove`], relative to the archive
    /// root.
    pub archive_target: Option<String>,
}

/// One path the plan deliberately keeps, and why.
#[derive(Clone, Debug, Serialize)]
pub struct Protected {
    /// Path relative to the observe root.
    pub path: String,
    /// Bytes it occupies.
    pub bytes: u64,
    /// Why it is kept.
    pub reason: String,
}

/// One rule's section of the plan.
#[derive(Clone, Debug, Serialize)]
pub struct RuleSection {
    /// Stable rule id.
    pub rule_id: &'static str,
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
#[derive(Clone, Copy, Debug, Serialize)]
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
#[derive(Clone, Debug, Serialize)]
pub struct RetentionPlan {
    /// Contract name, [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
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
        schema_version: REPORT_SCHEMA,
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
        rule_id,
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
            rule.candidates.push(Candidate {
                path: generation.rel_path.clone(),
                is_dir: true,
                action: CandidateAction::Delete,
                bytes: generation.bytes,
                mtime_ns: generation.mtime_ns,
                mtime_utc: utc_string(generation.mtime_ns),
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
        rule.candidates.push(Candidate {
            archive_target: Some(rel.clone()),
            path: rel,
            is_dir: false,
            action: CandidateAction::ArchiveMove,
            bytes: file.bytes,
            mtime_ns: file.mtime_ns,
            mtime_utc: utc_string(file.mtime_ns),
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
        let mtime_ns = crate::mtime_ns(&path, &meta)?;
        if mtime_ns >= cutoff {
            continue;
        }
        rule.candidates.push(Candidate {
            archive_target: Some(format!("orphan_tmp/{name}")),
            path: name,
            is_dir: false,
            action: CandidateAction::ArchiveMove,
            bytes: meta.len(),
            mtime_ns,
            mtime_utc: utc_string(mtime_ns),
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
}

/// Result of executing a plan.
#[derive(Clone, Debug, Serialize)]
pub struct ApplyReport {
    /// Contract name.
    pub schema_version: &'static str,
    /// The approval line that authorised the run.
    pub approval: String,
    /// Everything that was done, in plan order.
    pub applied: Vec<AppliedEntry>,
    /// Bytes removed from the observe tree.
    pub bytes: u64,
}

/// Executes a plan. **Requires** a token from [`read_approval`].
///
/// A move is a rename; a rename that fails (a different volume, for instance) is
/// an error, not a silent copy — the operator has to know the archive is not
/// where the plan said it would be. Candidates whose path has since disappeared
/// are also an error: the plan no longer describes the tree, and a stale plan
/// must not be executed piecemeal.
pub fn apply_plan(
    plan: &RetentionPlan,
    observe_root: &Path,
    archive_root: &Path,
    approval: &ApprovalToken,
) -> Result<ApplyReport, MigrateError> {
    let mut applied = Vec::new();
    let mut bytes = 0_u64;
    for rule in &plan.rules {
        for candidate in &rule.candidates {
            let source =
                observe_root.join(candidate.path.replace('/', std::path::MAIN_SEPARATOR_STR));
            if !source.exists() {
                return Err(MigrateError::invalid(
                    "plan",
                    format!(
                        "{} is in the plan but no longer on disk; rebuild the plan",
                        source.display()
                    ),
                ));
            }
            let moved_to = match candidate.action {
                CandidateAction::Delete => {
                    if candidate.is_dir {
                        fs::remove_dir_all(&source)
                            .map_err(|err| MigrateError::io(&source, err))?;
                    } else {
                        fs::remove_file(&source).map_err(|err| MigrateError::io(&source, err))?;
                    }
                    None
                }
                CandidateAction::ArchiveMove => {
                    let relative = candidate.archive_target.as_deref().ok_or_else(|| {
                        MigrateError::invalid(
                            "plan",
                            format!("{} is an archive move with no target", candidate.path),
                        )
                    })?;
                    let target =
                        archive_root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|err| MigrateError::io(parent, err))?;
                    }
                    if target.exists() {
                        return Err(MigrateError::invalid(
                            "plan",
                            format!("{} already exists in the archive", target.display()),
                        ));
                    }
                    fs::rename(&source, &target).map_err(|err| MigrateError::io(&target, err))?;
                    Some(relative.to_string())
                }
            };
            bytes += candidate.bytes;
            applied.push(AppliedEntry {
                rule_id: rule.rule_id.to_string(),
                path: candidate.path.clone(),
                action: candidate.action,
                bytes: candidate.bytes,
                moved_to,
            });
        }
    }
    Ok(ApplyReport {
        schema_version: "retention_apply.v1",
        approval: approval.line.clone(),
        applied,
        bytes,
    })
}

/// Writes the plan into `out_dir` as [`REPORT_FILE`].
pub fn write_plan(plan: &RetentionPlan, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    crate::write_report(out_dir, REPORT_FILE, plan)
}

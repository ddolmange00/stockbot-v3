//! `data/observe` census — what is there, by class and by bytes.
//!
//! The retirement of the JSON tree (`ARCHITECTURE.md` §6) cannot be planned from
//! a directory listing: the same 12 GB reads as "too much JSON" or as "two
//! superseded bulk-index generations and a cache with no TTL" depending on how
//! it is grouped, and only the second reading tells anyone what to do. This
//! module groups every file under a **class rule** (`classes.toml`) and reports
//! per class: which patterns matched, how many files, how many bytes, and the
//! oldest and newest modification time.
//!
//! Two properties are load bearing:
//!
//! * **Nothing is dropped.** A path no rule matches lands in `UNMAPPED`, grouped
//!   by its top-level entry with full counts. The class totals always add up to
//!   the tree total, which is the only way the report can be checked.
//! * **Determinism.** Entries are sorted, every accumulator is a `BTreeMap`, and
//!   the report has no wall-clock field, so two runs over an unchanged tree
//!   produce identical bytes.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::MigrateError;
use crate::{FileFact, utc_string, walk_files};

/// Contract name of the report document.
pub const REPORT_SCHEMA: &str = "observe_inventory.v1";
/// File name [`write_inventory`] writes.
pub const REPORT_FILE: &str = "observe_inventory.v1.json";
/// Contract name of the rule document.
pub const RULES_SCHEMA: &str = "observe_class_rules.v1";
/// Rule set compiled into the binary.
pub const EMBEDDED_RULES: &str = include_str!("classes.toml");

/// Where a class of files is headed in the target layout of `ARCHITECTURE.md` §6.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MappingClass {
    /// OHLCV series → `lake/canonical/bars`.
    Bars,
    /// Computed values → `lake/features`.
    FeaturesCandidate,
    /// Candidate / decision history → `decisions/` and `lake/canonical/candidates`.
    DecisionsCandidate,
    /// Source payload or regenerable cache → `archive/legacy_json`.
    RawArchive,
    /// Runtime log; no lake destination.
    Log,
    /// Superseded bulk-index generation (OPS-16 keep newest 1 + previous 1).
    GenerationalSqlite,
    /// Temp file of an atomic write that never renamed.
    OrphanTmp,
    /// No rule matched; judgement still owed.
    Unmapped,
}

impl MappingClass {
    /// Every class, in report order.
    pub const ALL: [MappingClass; 8] = [
        MappingClass::Bars,
        MappingClass::FeaturesCandidate,
        MappingClass::DecisionsCandidate,
        MappingClass::RawArchive,
        MappingClass::Log,
        MappingClass::GenerationalSqlite,
        MappingClass::OrphanTmp,
        MappingClass::Unmapped,
    ];

    /// Stable contract string used in the rule file and in the report.
    pub const fn code(self) -> &'static str {
        match self {
            MappingClass::Bars => "BARS",
            MappingClass::FeaturesCandidate => "FEATURES_CANDIDATE",
            MappingClass::DecisionsCandidate => "DECISIONS_CANDIDATE",
            MappingClass::RawArchive => "RAW_ARCHIVE",
            MappingClass::Log => "LOG",
            MappingClass::GenerationalSqlite => "GENERATIONAL_SQLITE",
            MappingClass::OrphanTmp => "ORPHAN_TMP",
            MappingClass::Unmapped => "UNMAPPED",
        }
    }

    /// Parses a contract string. An unknown class is an error, never a default —
    /// a typo in the rule file must not silently become `UNMAPPED`.
    pub fn from_code(code: &str) -> Result<MappingClass, MigrateError> {
        MappingClass::ALL
            .into_iter()
            .find(|class| class.code() == code)
            .ok_or_else(|| {
                MigrateError::invalid(
                    "class",
                    format!(
                        "{code:?} is not one of {}",
                        MappingClass::ALL
                            .iter()
                            .map(|class| class.code())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            })
    }
}

impl Serialize for MappingClass {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

/// On-the-wire shape of one `[[rule]]` table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleWire {
    id: String,
    pattern: String,
    class: String,
    #[serde(default)]
    note: String,
}

/// On-the-wire shape of the whole rule document.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesWire {
    schema_version: String,
    #[serde(default)]
    rule: Vec<RuleWire>,
}

/// One classification rule.
#[derive(Clone, Debug, Serialize)]
pub struct ClassRule {
    /// Stable rule id, unique inside the document.
    pub id: String,
    /// Glob over the `/` separated path relative to the observe root.
    pub pattern: String,
    /// Destination judgement for the files this rule matches.
    pub class: MappingClass,
    /// Why this class, in one line.
    pub note: String,
}

/// An ordered rule set. First match wins.
#[derive(Clone, Debug)]
pub struct ClassRules {
    origin: String,
    rules: Vec<ClassRule>,
}

impl ClassRules {
    /// The rule set compiled into this binary (`src/classes.toml`).
    pub fn embedded() -> Result<ClassRules, MigrateError> {
        ClassRules::parse(EMBEDDED_RULES, "<embedded>")
    }

    /// Loads a replacement rule set from disk.
    pub fn load(path: &Path) -> Result<ClassRules, MigrateError> {
        let text = crate::read_text(path)?;
        ClassRules::parse(&text, &path.display().to_string())
    }

    /// Parses a rule document, refusing a wrong schema, a duplicate id, an
    /// unknown class or an empty pattern.
    pub fn parse(text: &str, origin: &str) -> Result<ClassRules, MigrateError> {
        let wire: RulesWire = toml::from_str(text).map_err(|err| MigrateError::Toml {
            path: origin.to_string(),
            detail: err.to_string(),
        })?;
        if wire.schema_version != RULES_SCHEMA {
            return Err(MigrateError::invalid(
                "schema_version",
                format!(
                    "{origin}: expected {RULES_SCHEMA}, found {:?}",
                    wire.schema_version
                ),
            ));
        }
        let mut seen = BTreeMap::new();
        let mut rules = Vec::with_capacity(wire.rule.len());
        for (index, rule) in wire.rule.into_iter().enumerate() {
            if rule.pattern.is_empty() {
                return Err(MigrateError::invalid(
                    "pattern",
                    format!("{origin}: rule {:?} has an empty pattern", rule.id),
                ));
            }
            if let Some(first) = seen.insert(rule.id.clone(), index) {
                return Err(MigrateError::invalid(
                    "id",
                    format!(
                        "{origin}: rule id {:?} appears at index {first} and {index}",
                        rule.id
                    ),
                ));
            }
            rules.push(ClassRule {
                class: MappingClass::from_code(&rule.class)?,
                id: rule.id,
                pattern: rule.pattern,
                note: rule.note,
            });
        }
        Ok(ClassRules {
            origin: origin.to_string(),
            rules,
        })
    }

    /// Where this rule set came from, as recorded in the report.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The rules, in match order.
    pub fn rules(&self) -> &[ClassRule] {
        &self.rules
    }

    /// First rule matching `rel_path`, or `None` for `UNMAPPED`.
    pub fn classify(&self, rel_path: &str) -> Option<&ClassRule> {
        self.rules
            .iter()
            .find(|rule| glob_match(&rule.pattern, rel_path))
    }
}

/// Does `pattern` match `path`?
///
/// Segment-wise: `**` consumes any number of segments (including none), `*`
/// matches any run of characters inside one segment. There is no `?` and no
/// character class — a matcher nobody can predict is worse than one that cannot
/// express a rare case, and the rule file can always add another rule.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    match_segments(&pattern, &path)
}

fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => {
            // Zero segments, then one, then two: the shortest match first keeps
            // the recursion depth at the length of the path.
            (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]))
        }
        Some((head, rest)) => match path.split_first() {
            Some((segment, tail)) if segment_match(head, segment) => match_segments(rest, tail),
            _ => false,
        },
    }
}

fn segment_match(pattern: &str, segment: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(first) = parts.next() else {
        return pattern == segment;
    };
    if !segment.starts_with(first) {
        return false;
    }
    let mut rest = &segment[first.len()..];
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        // No `*` at all: the whole pattern was the literal prefix.
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// One rule's contribution to its class.
#[derive(Clone, Debug, Serialize)]
pub struct RuleSummary {
    /// Rule id from the rule file.
    pub rule_id: String,
    /// Pattern that matched.
    pub pattern: String,
    /// Why this class.
    pub note: String,
    /// Files matched.
    pub files: u64,
    /// Bytes matched.
    pub bytes: u64,
    /// Oldest modification time among them, `None` when no file matched.
    pub oldest_mtime_ns: Option<i64>,
    /// Newest modification time among them.
    pub newest_mtime_ns: Option<i64>,
    /// RFC 3339 rendering of [`RuleSummary::oldest_mtime_ns`].
    pub oldest_mtime_utc: Option<String>,
    /// RFC 3339 rendering of [`RuleSummary::newest_mtime_ns`].
    pub newest_mtime_utc: Option<String>,
    /// Path of the newest matched file; ties break by path order.
    pub newest_path: Option<String>,
}

/// Unmapped files grouped by their top-level entry, so nothing is hidden behind
/// a truncated sample list.
#[derive(Clone, Debug, Serialize)]
pub struct UnmappedGroup {
    /// Top-level directory, or the file name for a file at the root.
    pub prefix: String,
    /// Files below it that no rule matched.
    pub files: u64,
    /// Bytes below it that no rule matched.
    pub bytes: u64,
    /// Newest modification time in the group.
    pub newest_mtime_ns: i64,
    /// One example path, the alphabetically first.
    pub example: String,
}

/// One class of the census.
#[derive(Clone, Debug, Serialize)]
pub struct ClassSummary {
    /// The class.
    pub class: MappingClass,
    /// Files in it.
    pub files: u64,
    /// Bytes in it.
    pub bytes: u64,
    /// Oldest modification time in it.
    pub oldest_mtime_ns: Option<i64>,
    /// Newest modification time in it.
    pub newest_mtime_ns: Option<i64>,
    /// RFC 3339 rendering of [`ClassSummary::oldest_mtime_ns`].
    pub oldest_mtime_utc: Option<String>,
    /// RFC 3339 rendering of [`ClassSummary::newest_mtime_ns`].
    pub newest_mtime_utc: Option<String>,
    /// Per-rule breakdown, in rule-file order. Empty for `UNMAPPED`.
    pub rules: Vec<RuleSummary>,
    /// Top-level grouping, only for `UNMAPPED`.
    pub unmapped_groups: Vec<UnmappedGroup>,
}

/// The census document.
#[derive(Clone, Debug, Serialize)]
pub struct InventoryReport {
    /// Contract name, [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// Root that was scanned, as given.
    pub observe_root: String,
    /// Where the rules came from.
    pub rules_origin: String,
    /// Files found.
    pub total_files: u64,
    /// Bytes found.
    pub total_bytes: u64,
    /// One entry per class, in [`MappingClass::ALL`] order. Classes with no file
    /// are kept, with zeros: "this class is empty" is an answer.
    pub classes: Vec<ClassSummary>,
}

#[derive(Default)]
struct Bucket {
    files: u64,
    bytes: u64,
    oldest: Option<i64>,
    newest: Option<i64>,
    newest_path: Option<String>,
}

impl Bucket {
    fn add(&mut self, file: &FileFact) {
        self.files += 1;
        self.bytes += file.bytes;
        self.oldest = Some(match self.oldest {
            Some(old) => old.min(file.mtime_ns),
            None => file.mtime_ns,
        });
        if self.newest.is_none_or(|newest| file.mtime_ns > newest) {
            self.newest = Some(file.mtime_ns);
            self.newest_path = Some(file.rel_path.clone());
        }
    }
}

/// Scans `observe_root` and builds the census.
pub fn build_report(
    observe_root: &Path,
    rules: &ClassRules,
) -> Result<InventoryReport, MigrateError> {
    let files = walk_files(observe_root)?;
    let mut per_rule: BTreeMap<usize, Bucket> = BTreeMap::new();
    let mut per_class: BTreeMap<MappingClass, Bucket> = BTreeMap::new();
    let mut unmapped: BTreeMap<String, (Bucket, String)> = BTreeMap::new();
    let mut total_bytes = 0_u64;

    for file in &files {
        total_bytes += file.bytes;
        match rules
            .rules()
            .iter()
            .position(|rule| glob_match(&rule.pattern, &file.rel_path))
        {
            Some(index) => {
                per_rule.entry(index).or_default().add(file);
                per_class
                    .entry(rules.rules()[index].class)
                    .or_default()
                    .add(file);
            }
            None => {
                per_class
                    .entry(MappingClass::Unmapped)
                    .or_default()
                    .add(file);
                let prefix = file
                    .rel_path
                    .split_once('/')
                    .map_or(file.rel_path.as_str(), |(head, _)| head)
                    .to_string();
                let entry = unmapped
                    .entry(prefix)
                    .or_insert_with(|| (Bucket::default(), file.rel_path.clone()));
                entry.0.add(file);
            }
        }
    }

    let classes = MappingClass::ALL
        .into_iter()
        .map(|class| {
            let bucket = per_class.remove(&class).unwrap_or_default();
            ClassSummary {
                class,
                files: bucket.files,
                bytes: bucket.bytes,
                oldest_mtime_ns: bucket.oldest,
                newest_mtime_ns: bucket.newest,
                oldest_mtime_utc: bucket.oldest.map(utc_string),
                newest_mtime_utc: bucket.newest.map(utc_string),
                rules: rule_summaries(rules, &per_rule, class),
                unmapped_groups: if class == MappingClass::Unmapped {
                    unmapped
                        .iter()
                        .map(|(prefix, (bucket, example))| UnmappedGroup {
                            prefix: prefix.clone(),
                            files: bucket.files,
                            bytes: bucket.bytes,
                            newest_mtime_ns: bucket.newest.unwrap_or_default(),
                            example: example.clone(),
                        })
                        .collect()
                } else {
                    Vec::new()
                },
            }
        })
        .collect();

    Ok(InventoryReport {
        schema_version: REPORT_SCHEMA,
        observe_root: observe_root.display().to_string(),
        rules_origin: rules.origin().to_string(),
        total_files: files.len() as u64,
        total_bytes,
        classes,
    })
}

fn rule_summaries(
    rules: &ClassRules,
    per_rule: &BTreeMap<usize, Bucket>,
    class: MappingClass,
) -> Vec<RuleSummary> {
    rules
        .rules()
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.class == class)
        .map(|(index, rule)| {
            let empty = Bucket::default();
            let bucket = per_rule.get(&index).unwrap_or(&empty);
            RuleSummary {
                rule_id: rule.id.clone(),
                pattern: rule.pattern.clone(),
                note: rule.note.clone(),
                files: bucket.files,
                bytes: bucket.bytes,
                oldest_mtime_ns: bucket.oldest,
                newest_mtime_ns: bucket.newest,
                oldest_mtime_utc: bucket.oldest.map(utc_string),
                newest_mtime_utc: bucket.newest.map(utc_string),
                newest_path: bucket.newest_path.clone(),
            }
        })
        .collect()
}

/// Writes the census into `out_dir` as [`REPORT_FILE`].
pub fn write_inventory(
    report: &InventoryReport,
    out_dir: &Path,
) -> Result<std::path::PathBuf, MigrateError> {
    crate::write_report(out_dir, REPORT_FILE, report)
}

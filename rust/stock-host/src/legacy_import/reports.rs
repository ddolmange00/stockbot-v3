//! The session-report store `data/state/market_briefs/<date>/<KIND>/NNNN_<id>.json`
//! (`MarketBriefStore`, `market_brief.v1`) read for plan/UI.md §15.
//!
//! No file is parsed while it is open (§15 D11 correction): a head is read
//! from the file's first [`HEAD_PREFIX`] bytes, a body or a facts page from
//! the whole file, each read into memory and closed before it is parsed.
//!
//! * **Index** (`poll_catalog`): every `*.json` under the store
//!   (`root.glob("**/*.json")`, lengths and mtimes from the directory
//!   listing), each read only up to its `sections` key — the head
//!   (`briefing_id`, `kind`, `market`, `session_date`, `sequence`,
//!   `data_cutoff`, `source_snapshot_ids`) comes first in `MarketBrief.to_dict`,
//!   and a recent brief is 6–10 MB of event ledgers after it; a file whose head
//!   is not in the prefix is read whole. The head is validated with
//!   `parse_market_brief`'s rules and messages (`corrupt market brief: …`,
//!   `unreadable JSON`); a file that fails is listed in `errors`, as
//!   `MarketBriefStore.catalog` lists it. A verdict on a file's content is
//!   cached by (path, length, mtime) — the store is append-only — but a
//!   **read** that fails (contention, a permission error, a vanished file) is
//!   never cached: the previous verdict for that path stays and the next tick
//!   reads it again. Two valid files with the same (date, kind, sequence)
//!   are one brief: the one whose body passes, then the later `data_cutoff`,
//!   then the later path is kept, the others are listed in `errors`. The rules
//!   that live inside `sections` (section health, fact snapshot references)
//!   are checked when a body or a facts page is read; a file with a
//!   body-only defect is listed here and refused there.
//! * **Body** ([`read_body`]): one brief with every list-valued fact cut to
//!   [`LIST_CAP`] elements (`total_count`, `truncated` say so); the elements
//!   past the cap are skipped as they pass, never materialised.
//! * **Facts page** ([`read_fact_page`]): the same checks as the body, then the
//!   elements `[offset, offset+limit)` of one list-valued fact; a brief the
//!   body check refuses gives no page.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

use super::py::{fromisoformat_utc, py_clip, py_str, rfc3339_micros};
use super::{FileMeta, Outcome, Slot, read_whole};

/// `BriefKind` values, in display order.
pub const KINDS: [&str; 3] = ["PREMARKET", "INTRADAY", "POSTMARKET"];
/// `BriefSectionHealth` values.
const SECTION_HEALTH: [&str; 4] = ["VALID", "EMPTY", "STALE", "UNSUPPORTED"];
/// List-valued facts are cut to this many elements in a body (plan/UI.md §15).
pub const LIST_CAP: usize = 50;
/// The largest facts page.
pub const FACT_PAGE_MAX: usize = 200;
/// `market_brief.v1`.
const SCHEMA_VERSION: &str = "market_brief.v1";
/// `MarketBriefStore.catalog`: `str(exc)[:300]`.
const ERROR_CHARS: usize = 300;
/// A head is looked for in the first 64 KiB of a file (the store writes it
/// first); a file whose head is not complete there is read whole.
pub const HEAD_PREFIX: u64 = 64 * 1024;
/// The start of an `errors` reason for a file that could not be read this
/// tick (not a verdict on its content).
pub const TRANSIENT_REASON: &str = "일시 판독 실패(다음 틱 재시도)";

/// Why a brief file gives no head, body or page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// Opening or reading the file failed — contention, a permission error, a
    /// vanished file. Not a verdict on the content: retried, never cached.
    Transient(String),
    /// The content is not a valid brief (`parse_market_brief`'s verdict).
    Invalid(String),
}

impl ReadError {
    /// The reason text.
    pub fn reason(&self) -> &str {
        match self {
            ReadError::Transient(reason) | ReadError::Invalid(reason) => reason,
        }
    }
}

fn transient(error: io::Error) -> ReadError {
    ReadError::Transient(format!("{TRANSIENT_REASON}: {error}"))
}

/// The fields of one brief before its `sections`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportHead {
    /// `briefing_id`.
    pub briefing_id: String,
    /// `kind` (one of [`KINDS`]).
    pub kind: String,
    /// `session_date` (`YYYY-MM-DD`).
    pub session_date: String,
    /// `sequence` (≥ 1).
    pub sequence: i64,
    /// `data_cutoff`, RFC 3339 UTC.
    pub data_cutoff: String,
    /// `data_cutoff` as written (`MarketBrief.data_cutoff` — the Python catalog orders by it).
    pub data_cutoff_raw: String,
}

/// One brief file of the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportEntry {
    /// Repository-relative path.
    pub rel: String,
    /// Absolute path.
    pub path: PathBuf,
    /// Length and mtime.
    pub meta: FileMeta,
    /// Its head.
    pub head: ReportHead,
}

/// The store: every valid brief head (one per date, kind and sequence), and
/// the files that are not one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// Valid briefs by (session_date, kind order, sequence).
    pub entries: Vec<ReportEntry>,
    /// `(path relative to the store, reason)` of the files that are not a
    /// brief (or not the brief kept for their date, kind and sequence), by path.
    pub errors: Vec<(String, String)>,
}

impl Catalog {
    /// The brief of `date`/`kind` with `sequence` (the latest when `None`).
    pub fn find(&self, date: &str, kind: &str, sequence: Option<i64>) -> Option<&ReportEntry> {
        let mut matching = self
            .entries
            .iter()
            .filter(|entry| entry.head.session_date == date && entry.head.kind == kind);
        match sequence {
            Some(sequence) => matching.find(|entry| entry.head.sequence == sequence),
            None => matching.max_by_key(|entry| entry.head.sequence),
        }
    }

    /// Dates of the index in ascending order, each with its briefs by kind
    /// (sequence ascending).
    pub fn dates(&self) -> BTreeMap<&str, BTreeMap<&str, Vec<&ReportEntry>>> {
        let mut dates: BTreeMap<&str, BTreeMap<&str, Vec<&ReportEntry>>> = BTreeMap::new();
        for entry in &self.entries {
            dates
                .entry(entry.head.session_date.as_str())
                .or_default()
                .entry(entry.head.kind.as_str())
                .or_default()
                .push(entry);
        }
        dates
    }

    /// The latest brief of each kind (latest date, then latest sequence).
    pub fn latest_by_kind(&self) -> Vec<&ReportEntry> {
        KINDS
            .iter()
            .filter_map(|kind| {
                self.entries
                    .iter()
                    .filter(|entry| entry.head.kind == *kind)
                    .max_by(|a, b| {
                        (&a.head.session_date, a.head.sequence)
                            .cmp(&(&b.head.session_date, b.head.sequence))
                    })
            })
            .collect()
    }
}

/// A content verdict on one file version.
#[derive(Clone, Debug)]
struct CachedHead {
    meta: FileMeta,
    head: Result<ReportHead, String>,
    /// The body check's verdict, computed only to settle a duplicate.
    body: Option<Result<(), String>>,
}

/// Content verdicts by path. A read that failed is never stored.
#[derive(Debug, Default)]
pub struct HeadCache(HashMap<PathBuf, CachedHead>);

fn kind_order(kind: &str) -> usize {
    KINDS
        .iter()
        .position(|known| *known == kind)
        .unwrap_or(KINDS.len())
}

/// One file of the listing: its path and the listing's length/mtime (or
/// why the listing could not give them).
type Listed = (PathBuf, io::Result<FileMeta>);

/// Re-lists the store and reads the heads of new or changed files. Returns
/// whether the index changed.
pub(crate) fn poll_catalog(slot: &mut Slot<Catalog>, root: &Path, cache: &mut HeadCache) -> bool {
    let store = root.join(&slot.rel);
    match std::fs::metadata(&store) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return slot.fail("market_briefs 가 디렉터리가 아님".to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            cache.0.clear();
            return slot.missing();
        }
        Err(error) => return slot.fail(format!("market_briefs: {error}")),
    }
    let started = Instant::now();
    let mut files: Vec<Listed> = Vec::new();
    if let Err(error) = walk_json(&store, &mut files) {
        return slot.fail(format!("market_briefs 목록 실패: {error}"));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let relative_of = |path: &Path| {
        path.strip_prefix(&store)
            .map(|inner| inner.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.to_string_lossy().into_owned())
    };
    let mut catalog = Catalog::default();
    let mut seen = HashSet::new();
    let (mut total_bytes, mut newest) = (0_u64, None::<i64>);
    for (path, listed) in files {
        let relative = relative_of(&path);
        seen.insert(path.clone());
        let (meta, head) = match listed {
            Ok(meta) => {
                total_bytes += meta.len;
                newest = newest.max(meta.modified_us);
                head_of(cache, &path, meta)
            }
            // The listing could not stat it this tick: the previous verdict stays.
            Err(error) => match cache.0.get(&path) {
                Some(cached) => (cached.meta, cached.head.clone()),
                None => {
                    catalog
                        .errors
                        .push((relative, format!("{TRANSIENT_REASON}: {error}")));
                    continue;
                }
            },
        };
        match head {
            Ok(head) => catalog.entries.push(ReportEntry {
                rel: format!("{}/{relative}", slot.rel),
                path,
                meta,
                head,
            }),
            Err(reason) => catalog.errors.push((relative, reason)),
        }
    }
    cache.0.retain(|path, _| seen.contains(path));
    settle_duplicates(&mut catalog, cache, &store);
    catalog.entries.sort_by(|a, b| {
        (
            &a.head.session_date,
            kind_order(&a.head.kind),
            a.head.sequence,
        )
            .cmp(&(
                &b.head.session_date,
                kind_order(&b.head.kind),
                b.head.sequence,
            ))
    });
    catalog.errors.sort();
    let meta = FileMeta {
        len: total_bytes,
        modified_us: newest,
    };
    if matches!(&slot.outcome, Outcome::Loaded(current) if *current == catalog)
        && slot.generation > 0
    {
        slot.meta = Some(meta);
        return false;
    }
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    slot.settle(Outcome::Loaded(catalog), Some(meta), Some(elapsed));
    true
}

/// The head verdict of one listed file: the cached one for an unchanged
/// file; otherwise the file is read. A read that fails keeps the previous
/// verdict for the path (or reports the failure) and is not cached, so the
/// next tick reads the file again.
fn head_of(
    cache: &mut HeadCache,
    path: &Path,
    meta: FileMeta,
) -> (FileMeta, Result<ReportHead, String>) {
    if let Some(cached) = cache.0.get(path)
        && cached.meta == meta
    {
        return (meta, cached.head.clone());
    }
    let verdict = match read_head(path) {
        Ok(head) => Ok(head),
        Err(ReadError::Invalid(reason)) => Err(reason),
        Err(ReadError::Transient(reason)) => {
            return match cache.0.get(path) {
                Some(cached) => (cached.meta, cached.head.clone()),
                None => (meta, Err(reason)),
            };
        }
    };
    cache.0.insert(
        path.to_path_buf(),
        CachedHead {
            meta,
            head: verdict.clone(),
            body: None,
        },
    );
    (meta, verdict)
}

/// Keeps one brief per (date, kind, sequence): a body that passes the check,
/// then the later `data_cutoff`, then the later path. The others go to `errors`.
fn settle_duplicates(catalog: &mut Catalog, cache: &mut HeadCache, store: &Path) {
    let mut groups: BTreeMap<(String, String, i64), Vec<usize>> = BTreeMap::new();
    for (index, entry) in catalog.entries.iter().enumerate() {
        groups
            .entry((
                entry.head.session_date.clone(),
                entry.head.kind.clone(),
                entry.head.sequence,
            ))
            .or_default()
            .push(index);
    }
    let mut dropped: HashSet<usize> = HashSet::new();
    for members in groups.into_values().filter(|members| members.len() > 1) {
        let verdicts: Vec<(usize, Option<Result<(), String>>)> = members
            .iter()
            .map(|index| (*index, body_verdict(cache, &catalog.entries[*index])))
            .collect();
        // Passing body (2) > not read this tick (1) > refused body (0).
        let rank = |verdict: &Option<Result<(), String>>| match verdict {
            Some(Ok(())) => 2,
            None => 1,
            Some(Err(_)) => 0,
        };
        let Some((winner, _)) = verdicts.iter().max_by(|a, b| {
            let (left, right) = (&catalog.entries[a.0], &catalog.entries[b.0]);
            (rank(&a.1), &left.head.data_cutoff, &left.rel).cmp(&(
                rank(&b.1),
                &right.head.data_cutoff,
                &right.rel,
            ))
        }) else {
            continue;
        };
        let winner_rel = catalog.entries[*winner].rel.clone();
        for (index, verdict) in &verdicts {
            if index == winner {
                continue;
            }
            let entry = &catalog.entries[*index];
            let relative = entry
                .path
                .strip_prefix(store)
                .map(|inner| inner.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| entry.rel.clone());
            let reason = match verdict {
                Some(Err(reason)) => reason.clone(),
                _ => format!(
                    "같은 (session_date, kind, sequence) 의 브리프가 둘 이상 — {winner_rel} 채택"
                ),
            };
            catalog.errors.push((relative, reason));
            dropped.insert(*index);
        }
    }
    if !dropped.is_empty() {
        let mut index = 0;
        catalog.entries.retain(|_| {
            let keep = !dropped.contains(&index);
            index += 1;
            keep
        });
    }
}

/// `MarketBriefStore.catalog()` over the index: the briefs whose body passes
/// the check (the Python catalog parses every file whole and lists a file that
/// fails anywhere in `errors`), and the errors — the index's own (head
/// failures, duplicates) plus the body failures — by path. A body that cannot
/// be read this tick is listed as a transient error, not counted as a brief.
/// Each body verdict is cached by the file's length/mtime (the store is
/// append-only), so a file is read whole once.
pub(crate) fn verified<'a>(
    catalog: &'a Catalog,
    cache: &mut HeadCache,
) -> (Vec<&'a ReportEntry>, Vec<(String, String)>) {
    let mut entries = Vec::new();
    let mut errors = catalog.errors.clone();
    for entry in &catalog.entries {
        // `rel` is `<store>/<path in the store>`; errors name the path in the store.
        let prefix = format!("{}/", super::SourceId::MarketBriefs.rel_path());
        let relative = entry
            .rel
            .strip_prefix(&prefix)
            .unwrap_or(&entry.rel)
            .to_string();
        match body_verdict(cache, entry) {
            Some(Ok(())) => entries.push(entry),
            Some(Err(reason)) => errors.push((relative, reason)),
            None => errors.push((relative, TRANSIENT_REASON.to_string())),
        }
    }
    errors.sort();
    (entries, errors)
}

/// The body check's verdict on one indexed file (cached with its head); a
/// read that fails is `None` and not cached.
fn body_verdict(cache: &mut HeadCache, entry: &ReportEntry) -> Option<Result<(), String>> {
    if let Some(verdict) = cache
        .0
        .get(&entry.path)
        .filter(|cached| cached.meta == entry.meta)
        .and_then(|cached| cached.body.clone())
    {
        return Some(verdict);
    }
    let verdict = match read_whole(&entry.path) {
        Ok((_, bytes)) => check_brief(&bytes).map(|_| ()),
        Err(_) => return None,
    };
    if let Some(cached) = cache
        .0
        .get_mut(&entry.path)
        .filter(|cached| cached.meta == entry.meta)
    {
        cached.body = Some(verdict.clone());
    }
    Some(verdict)
}

/// Every `*.json` file under `dir`, at any depth (`Path.glob("**/*.json")`),
/// with the length/mtime the directory listing gives (`DirEntry::metadata` —
/// the file itself is not opened).
fn walk_json(dir: &Path, out: &mut Vec<Listed>) -> io::Result<()> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "json") {
                let meta = entry.metadata().map(|metadata| FileMeta::of(&metadata));
                out.push((path, meta));
            }
        }
    }
    Ok(())
}

/// A map key as an owned `String`.
struct Key(String);

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Key)
    }
}

/// The head fields as read (validated by [`HeadFields::validate`]).
#[derive(Default)]
struct HeadFields {
    object: bool,
    sections_seen: bool,
    /// The read stopped at `sections` with the head complete.
    stopped: bool,
    schema_version: Option<Value>,
    briefing_id: Option<Value>,
    kind: Option<Value>,
    market: Option<Value>,
    session_date: Option<Value>,
    sequence: Option<Value>,
    data_cutoff: Option<Value>,
    source_snapshot_ids: Option<Value>,
}

impl HeadFields {
    fn complete(&self) -> bool {
        self.schema_version.is_some()
            && self.briefing_id.is_some()
            && self.kind.is_some()
            && self.market.is_some()
            && self.session_date.is_some()
            && self.sequence.is_some()
            && self.data_cutoff.is_some()
            && self.source_snapshot_ids.is_some()
    }
}

struct HeadSeed<'a>(&'a mut HeadFields);

impl<'de> DeserializeSeed<'de> for HeadSeed<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(HeadVisitor(self.0))
    }
}

struct HeadVisitor<'a>(&'a mut HeadFields);

impl<'de> Visitor<'de> for HeadVisitor<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a market brief")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.0.object = true;
        while let Some(Key(key)) = map.next_key()? {
            let slot = match key.as_str() {
                "schema_version" => &mut self.0.schema_version,
                "briefing_id" => &mut self.0.briefing_id,
                "kind" => &mut self.0.kind,
                "market" => &mut self.0.market,
                "session_date" => &mut self.0.session_date,
                "sequence" => &mut self.0.sequence,
                "data_cutoff" => &mut self.0.data_cutoff,
                "source_snapshot_ids" => &mut self.0.source_snapshot_ids,
                "sections" => {
                    self.0.sections_seen = true;
                    if self.0.complete() {
                        // The body follows (`MarketBrief.to_dict` order): stop reading.
                        self.0.stopped = true;
                        return Ok(());
                    }
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            *slot = Some(map.next_value()?);
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }
}

/// `MarketBriefError` raised inside `parse_market_brief`'s `try`: re-raised
/// as `corrupt market brief: …` (the class is a `ValueError`), cut to 300.
fn corrupt(message: impl fmt::Display) -> String {
    py_clip(&format!("corrupt market brief: {message}"), ERROR_CHARS)
}

/// A parse error as the Python catalog words it: bytes that are not JSON are
/// `read_json_state`'s "unreadable JSON"; JSON of the wrong shape is a
/// `parse_market_brief` refusal.
fn parse_error(error: &serde_json::Error) -> String {
    match error.classify() {
        serde_json::error::Category::Data => corrupt(error),
        serde_json::error::Category::Io
        | serde_json::error::Category::Syntax
        | serde_json::error::Category::Eof => "unreadable JSON".to_string(),
    }
}

/// `str(raw[name])` — a missing key is Python's `KeyError('name')`.
fn present_text(value: Option<&Value>, name: &str) -> Result<String, String> {
    match value {
        None => Err(corrupt(format!("'{name}'"))),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Ok(py_str(other)),
    }
}

/// `_text(value, name)`: a string that is not blank.
fn non_blank(text: &str, name: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        Err(corrupt(format!("{name} must be a non-empty string")))
    } else {
        Ok(())
    }
}

/// Python `int(value)` for the JSON shapes a sequence can take; `Err` is the
/// `ValueError`/`TypeError` text.
fn py_int(value: &Value) -> Result<i64, String> {
    let type_error = |name: &str| {
        format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{name}'"
        )
    };
    match value {
        Value::Bool(flag) => Ok(i64::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .or_else(|| {
                number
                    .as_f64()
                    .filter(|float| float.is_finite())
                    .map(|float| float.trunc() as i64)
            })
            .ok_or_else(|| format!("invalid sequence {number}")),
        Value::String(text) => text
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("invalid literal for int() with base 10: '{text}'")),
        Value::Null => Err(type_error("NoneType")),
        Value::Array(_) => Err(type_error("list")),
        Value::Object(_) => Err(type_error("dict")),
    }
}

/// `date.fromisoformat` for the two date spellings (`YYYY-MM-DD`, `YYYYMMDD`).
fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let normalized = if bytes.len() == 10 && bytes[4] == b'-' && bytes[7] == b'-' {
        text.to_string()
    } else if bytes.len() == 8 && bytes.iter().all(u8::is_ascii_digit) {
        format!("{}-{}-{}", &text[0..4], &text[4..6], &text[6..8])
    } else {
        return false;
    };
    chrono::NaiveDate::parse_from_str(&normalized, "%Y-%m-%d").is_ok()
}

impl HeadFields {
    /// `parse_market_brief`'s head, in its evaluation order: `raw["sections"]`
    /// first, then the constructor arguments, then `__post_init__`.
    fn validate(self) -> Result<ReportHead, String> {
        if !self.object {
            return Err("market brief must be an object".to_string());
        }
        if !self.sections_seen {
            return Err(corrupt("'sections'"));
        }
        let briefing_id = present_text(self.briefing_id.as_ref(), "briefing_id")?;
        let kind = present_text(self.kind.as_ref(), "kind")?;
        if !KINDS.contains(&kind.as_str()) {
            return Err(corrupt(format!("'{kind}' is not a valid BriefKind")));
        }
        let market = present_text(self.market.as_ref(), "market")?;
        let session_date = present_text(self.session_date.as_ref(), "session_date")?;
        let sequence = self
            .sequence
            .as_ref()
            .ok_or_else(|| corrupt("'sequence'"))
            .and_then(|value| py_int(value).map_err(corrupt))?;
        let data_cutoff = present_text(self.data_cutoff.as_ref(), "data_cutoff")?;
        let ids = match &self.source_snapshot_ids {
            None => return Err(corrupt("'source_snapshot_ids'")),
            Some(Value::Array(ids)) => ids.iter().map(py_str).collect::<Vec<_>>(),
            // Python iterates whatever it is given; the producer writes a list.
            Some(other) => {
                return Err(corrupt(format!(
                    "source_snapshot_ids is not a list: {other}"
                )));
            }
        };
        non_blank(&briefing_id, "briefing_id")?;
        if self.schema_version.as_ref().and_then(Value::as_str) != Some(SCHEMA_VERSION) {
            return Err(corrupt("unsupported market brief schema"));
        }
        if market != "KR" {
            return Err(corrupt("market brief v1 supports KR only"));
        }
        if !is_iso_date(&session_date) {
            return Err(corrupt("session_date must be YYYY-MM-DD"));
        }
        if sequence < 1 {
            return Err(corrupt("sequence must be int >= 1"));
        }
        non_blank(&data_cutoff, "data_cutoff")?;
        let cutoff_us = match fromisoformat_utc(&data_cutoff) {
            None => return Err(corrupt("data_cutoff must be ISO-8601")),
            Some((_, false)) => return Err(corrupt("data_cutoff must include timezone")),
            Some((instant, true)) => instant,
        };
        let unique: HashSet<&String> = ids.iter().collect();
        if ids.is_empty() || unique.len() != ids.len() {
            return Err(corrupt("source_snapshot_ids must be non-empty and unique"));
        }
        Ok(ReportHead {
            briefing_id,
            kind,
            session_date,
            sequence,
            data_cutoff: rfc3339_micros(cutoff_us)
                .ok_or_else(|| corrupt("data_cutoff out of range"))?,
            data_cutoff_raw: data_cutoff,
        })
    }
}

/// The first `limit` bytes of a file, read and closed; the flag says whether
/// they are the whole file.
fn read_prefix(path: &Path, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut bytes = Vec::with_capacity(usize::try_from(len.min(limit)).unwrap_or(0));
    file.take(limit).read_to_end(&mut bytes)?;
    Ok((bytes, len <= limit))
}

/// Walks a head over bytes in memory; the flag says whether the bytes held
/// one whole JSON document and nothing after it.
fn scan_head(bytes: &[u8]) -> (HeadFields, bool) {
    let mut fields = HeadFields::default();
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let parsed = HeadSeed(&mut fields).deserialize(&mut deserializer);
    let whole = parsed.is_ok() && deserializer.end().is_ok();
    (fields, whole)
}

/// Reads one head from the file's first [`HEAD_PREFIX`] bytes (read and
/// closed before they are parsed); a file whose head is not complete there is
/// read whole. Stopping at `sections` leaves the object open — expected once
/// the head is complete; a document read to its end must parse and end there
/// (`json.loads`).
pub fn read_head(path: &Path) -> Result<ReportHead, ReadError> {
    let (prefix, whole_file) = read_prefix(path, HEAD_PREFIX).map_err(transient)?;
    let (mut fields, mut whole) = scan_head(&prefix);
    drop(prefix);
    if !fields.stopped && !whole_file {
        let (_, bytes) = read_whole(path).map_err(transient)?;
        (fields, whole) = scan_head(&bytes);
    }
    if !fields.stopped && !whole {
        return Err(ReadError::Invalid("unreadable JSON".to_string()));
    }
    fields.validate().map_err(ReadError::Invalid)
}

/// A fact value with lists cut to [`LIST_CAP`] elements.
struct CappedValue {
    value: Value,
    total: Option<usize>,
}

impl<'de> Deserialize<'de> for CappedValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(CappedVisitor)
    }
}

struct CappedVisitor;

impl CappedVisitor {
    fn scalar(value: Value) -> CappedValue {
        CappedValue { value, total: None }
    }
}

impl<'de> Visitor<'de> for CappedVisitor {
    type Value = CappedValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a fact value")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<CappedValue, A::Error> {
        let mut kept = Vec::new();
        while kept.len() < LIST_CAP {
            match seq.next_element::<Value>()? {
                Some(element) => kept.push(element),
                None => {
                    let total = kept.len();
                    return Ok(CappedValue {
                        value: Value::Array(kept),
                        total: Some(total),
                    });
                }
            }
        }
        let mut total = kept.len();
        while seq.next_element::<IgnoredAny>()?.is_some() {
            total += 1;
        }
        Ok(CappedValue {
            value: Value::Array(kept),
            total: Some(total),
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<CappedValue, A::Error> {
        Value::deserialize(de::value::MapAccessDeserializer::new(map)).map(Self::scalar)
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> Result<CappedValue, E> {
        Ok(Self::scalar(Value::Bool(value)))
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<CappedValue, E> {
        Ok(Self::scalar(Value::from(value)))
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<CappedValue, E> {
        Ok(Self::scalar(Value::from(value)))
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<CappedValue, E> {
        Ok(Self::scalar(Value::from(value)))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<CappedValue, E> {
        Ok(Self::scalar(Value::String(value.to_string())))
    }
    fn visit_unit<E: de::Error>(self) -> Result<CappedValue, E> {
        Ok(Self::scalar(Value::Null))
    }
}

#[derive(Deserialize)]
struct RawFact {
    label: Option<Value>,
    #[serde(default)]
    value: Option<CappedValue>,
    source_snapshot_id: Option<Value>,
}

#[derive(Deserialize)]
struct RawSection {
    name: Option<Value>,
    health: Option<Value>,
    // `section.get("facts", ())`: absent = none; `null` is refused, as
    // iterating `None` raises.
    #[serde(default)]
    facts: Vec<RawFact>,
    #[serde(default)]
    missing_capabilities: Vec<Value>,
}

#[derive(Deserialize)]
struct RawBrief {
    #[serde(default)]
    previous_brief_id: Option<Value>,
    #[serde(default)]
    supersedes_brief_id: Option<Value>,
    #[serde(default)]
    source_snapshot_ids: Vec<Value>,
    sections: Vec<RawSection>,
}

/// One fact that passed the checks.
struct CheckedFact {
    label: String,
    source: String,
    value: Value,
    total: Option<usize>,
}

/// One section that passed the checks.
struct CheckedSection {
    name: String,
    health: String,
    missing: Vec<String>,
    facts: Vec<CheckedFact>,
}

/// A brief body that passed every `parse_market_brief` rule on `sections`.
struct CheckedBrief {
    previous_brief_id: Value,
    supersedes_brief_id: Value,
    sections: Vec<CheckedSection>,
}

/// Parses a brief held in memory and checks its sections and facts with
/// `parse_market_brief`'s rules and messages, in its order (every section
/// first, the fact snapshot references last). List facts are cut to
/// [`LIST_CAP`] elements as they pass.
fn check_brief(bytes: &[u8]) -> Result<CheckedBrief, String> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let raw = RawBrief::deserialize(&mut deserializer)
        .and_then(|raw| deserializer.end().map(|()| raw))
        .map_err(|error| parse_error(&error))?;
    let declared: HashSet<String> = raw.source_snapshot_ids.iter().map(py_str).collect();
    let mut sections = Vec::new();
    for section in raw.sections {
        let name = present_text(section.name.as_ref(), "name")?;
        let health = present_text(section.health.as_ref(), "health")?;
        if !SECTION_HEALTH.contains(&health.as_str()) {
            return Err(corrupt(format!(
                "'{health}' is not a valid BriefSectionHealth"
            )));
        }
        let mut facts = Vec::new();
        for fact in section.facts {
            let label = present_text(fact.label.as_ref(), "label")?;
            let source = present_text(fact.source_snapshot_id.as_ref(), "source_snapshot_id")?;
            non_blank(&label, "fact label")?;
            non_blank(&source, "source_snapshot_id")?;
            let (value, total) = match fact.value {
                Some(capped) => (capped.value, capped.total),
                None => (Value::Null, None),
            };
            facts.push(CheckedFact {
                label,
                source,
                value,
                total,
            });
        }
        let missing: Vec<String> = section.missing_capabilities.iter().map(py_str).collect();
        non_blank(&name, "section name")?;
        if health == "UNSUPPORTED" && missing.is_empty() {
            return Err(corrupt("UNSUPPORTED section requires missing_capabilities"));
        }
        sections.push(CheckedSection {
            name,
            health,
            missing,
            facts,
        });
    }
    if sections
        .iter()
        .flat_map(|section| &section.facts)
        .any(|fact| !declared.contains(&fact.source))
    {
        return Err(corrupt("fact references an undeclared source snapshot"));
    }
    // `None if raw.get(x) is None else str(raw[x])`.
    let optional_id = |value: Option<Value>| match value {
        None | Some(Value::Null) => Value::Null,
        Some(other) => Value::String(py_str(&other)),
    };
    Ok(CheckedBrief {
        previous_brief_id: optional_id(raw.previous_brief_id),
        supersedes_brief_id: optional_id(raw.supersedes_brief_id),
        sections,
    })
}

/// Reads one brief body (`ui.session_report.v1` data), list facts capped: the
/// file is read whole and closed, then parsed and checked from memory. The
/// head comes from `head` (already validated).
pub fn read_body(path: &Path, head: &ReportHead) -> Result<Value, ReadError> {
    let (_, bytes) = read_whole(path).map_err(transient)?;
    let checked = check_brief(&bytes).map_err(ReadError::Invalid)?;
    drop(bytes);
    let sections: Vec<Value> = checked
        .sections
        .into_iter()
        .map(|section| {
            let facts: Vec<Value> = section
                .facts
                .into_iter()
                .map(|fact| {
                    json!({
                        "label": fact.label,
                        "source_snapshot_id": fact.source,
                        "value": fact.value,
                        "total_count": fact.total,
                        "truncated": fact.total.is_some_and(|total| total > LIST_CAP),
                    })
                })
                .collect();
            json!({
                "name": section.name,
                "health": section.health,
                "missing_capabilities": section.missing,
                "facts": facts,
            })
        })
        .collect();
    Ok(json!({
        "briefing_id": head.briefing_id,
        "kind": head.kind,
        "session_date": head.session_date,
        "sequence": head.sequence,
        "data_cutoff": head.data_cutoff,
        "previous_brief_id": checked.previous_brief_id,
        "supersedes_brief_id": checked.supersedes_brief_id,
        "sections": sections,
    }))
}

/// One page of a list-valued fact.
#[derive(Clone, Debug, PartialEq)]
pub struct FactPage {
    /// Elements `[offset, offset + limit)`.
    pub values: Vec<Value>,
    /// The list's length.
    pub total_count: usize,
}

/// Why a facts page is not served.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageError {
    /// No such section/label, or the value is not a list.
    NotFound(String),
    /// The brief could not be read, or its body is refused.
    Refused(ReadError),
}

/// Reads the elements `[offset, offset + limit)` of the list value of the
/// first fact labelled `label` in the first section named `section`. The file
/// is read whole and closed; the brief must pass the same checks as its body
/// ([`read_body`]) — a refused brief gives no page. The page itself is taken
/// in a second walk over the bytes that materialises only that page (the
/// store writes `name` before `facts` and `label` before `value`; a document
/// in another key order still answers — the `facts` or `value` read before
/// its name is held until the name is known).
pub fn read_fact_page(
    path: &Path,
    section: &str,
    label: &str,
    offset: usize,
    limit: usize,
) -> Result<FactPage, PageError> {
    let (_, bytes) = read_whole(path).map_err(|error| PageError::Refused(transient(error)))?;
    check_brief(&bytes).map_err(|reason| PageError::Refused(ReadError::Invalid(reason)))?;
    let mut found = None;
    let target = PageTarget {
        section,
        label,
        offset,
        limit,
    };
    let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
    PageSeed {
        target: &target,
        found: &mut found,
        level: Level::Top,
    }
    .deserialize(&mut deserializer)
    .and_then(|()| deserializer.end())
    .map_err(|error| PageError::Refused(ReadError::Invalid(parse_error(&error))))?;
    found.ok_or_else(|| {
        PageError::NotFound(format!(
            "섹션 〈{section}〉·사실 〈{label}〉의 목록 값이 이 리포트에 없음"
        ))
    })
}

struct PageTarget<'a> {
    section: &'a str,
    label: &'a str,
    offset: usize,
    limit: usize,
}

#[derive(Clone, Copy)]
enum Level {
    Top,
    Sections,
    Section,
    Facts,
    Fact,
}

struct PageSeed<'t, 'f> {
    target: &'t PageTarget<'t>,
    found: &'f mut Option<FactPage>,
    level: Level,
}

impl<'de> DeserializeSeed<'de> for PageSeed<'_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(PageVisitor(self))
    }
}

struct PageVisitor<'t, 'f>(PageSeed<'t, 'f>);

impl<'de> Visitor<'de> for PageVisitor<'_, '_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a market brief")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let seed = self.0;
        let target = seed.target;
        // `Some(matched)` once the section name (or fact label) has been read.
        let mut named: Option<bool> = None;
        // A `facts`/`value` that came before its name, held until the name is known.
        let mut held: Option<Value> = None;
        while let Some(Key(key)) = map.next_key()? {
            match (seed.level, key.as_str()) {
                (Level::Top, "sections") => map.next_value_seed(PageSeed {
                    target,
                    found: &mut *seed.found,
                    level: Level::Sections,
                })?,
                (Level::Section, "name") => {
                    let name: Value = map.next_value()?;
                    named = Some(name.as_str() == Some(target.section));
                }
                (Level::Fact, "label") => {
                    let label: Value = map.next_value()?;
                    named = Some(label.as_str() == Some(target.label));
                }
                (Level::Section, "facts") if seed.found.is_none() && named != Some(false) => {
                    if named == Some(true) {
                        map.next_value_seed(PageSeed {
                            target,
                            found: &mut *seed.found,
                            level: Level::Facts,
                        })?;
                    } else {
                        held = Some(map.next_value()?);
                    }
                }
                (Level::Fact, "value") if seed.found.is_none() && named != Some(false) => {
                    if named == Some(true) {
                        *seed.found = map.next_value_seed(SliceSeed {
                            offset: target.offset,
                            limit: target.limit,
                        })?;
                    } else {
                        held = Some(map.next_value()?);
                    }
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        if named == Some(true)
            && seed.found.is_none()
            && let Some(held) = held
        {
            *seed.found = match seed.level {
                Level::Section => held
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|fact| fact.get("label").and_then(Value::as_str) == Some(target.label))
                    .and_then(|fact| fact.get("value"))
                    .and_then(|value| page_of(value, target)),
                Level::Fact => page_of(&held, target),
                Level::Top | Level::Sections | Level::Facts => None,
            };
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let seed = self.0;
        let child = match seed.level {
            Level::Sections => Level::Section,
            Level::Facts => Level::Fact,
            Level::Top | Level::Section | Level::Fact => {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                return Ok(());
            }
        };
        while seq
            .next_element_seed(PageSeed {
                target: seed.target,
                found: &mut *seed.found,
                level: child,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }
}

/// The page of a list value already in memory; `None` when it is not a list.
fn page_of(value: &Value, target: &PageTarget<'_>) -> Option<FactPage> {
    let list = value.as_array()?;
    Some(FactPage {
        values: list
            .iter()
            .skip(target.offset)
            .take(target.limit)
            .cloned()
            .collect(),
        total_count: list.len(),
    })
}

/// The page of a list value; `None` when the value is not a list.
struct SliceSeed {
    offset: usize,
    limit: usize,
}

impl<'de> DeserializeSeed<'de> for SliceSeed {
    type Value = Option<FactPage>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(SliceVisitor(self))
    }
}

struct SliceVisitor(SliceSeed);

impl<'de> Visitor<'de> for SliceVisitor {
    type Value = Option<FactPage>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a fact value")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let (start, end) = (self.0.offset, self.0.offset.saturating_add(self.0.limit));
        let mut values = Vec::new();
        let mut index = 0;
        loop {
            let more = if index >= start && index < end {
                match seq.next_element::<Value>()? {
                    Some(value) => {
                        values.push(value);
                        true
                    }
                    None => false,
                }
            } else {
                seq.next_element::<IgnoredAny>()?.is_some()
            };
            if !more {
                break;
            }
            index += 1;
        }
        Ok(Some(FactPage {
            values,
            total_count: index,
        }))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brief(sequence: Value, events: usize) -> Value {
        let values: Vec<Value> = (0..events).map(|n| json!({"n": n})).collect();
        json!({
            "schema_version": "market_brief.v1",
            "briefing_id": "brief_a",
            "kind": "INTRADAY",
            "market": "KR",
            "session_date": "2026-09-23",
            "sequence": sequence,
            "data_cutoff": "2026-09-23T06:30:36.945942+00:00",
            "source_snapshot_ids": ["surface:x", "scan:y"],
            "previous_brief_id": null,
            "supersedes_brief_id": null,
            "sections": [
                {"name": "breadth", "health": "VALID",
                 "facts": [{"label": "market_context", "value": {"k": 1}, "source_snapshot_id": "surface:x"}],
                 "missing_capabilities": []},
                {"name": "scenario_changes", "health": "VALID",
                 "facts": [{"label": "events", "value": values, "source_snapshot_id": "scan:y"}],
                 "missing_capabilities": []}
            ]
        })
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("reports-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, value: &Value) -> PathBuf {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
        path
    }

    fn invalid(error: ReadError) -> String {
        match error {
            ReadError::Invalid(reason) => reason,
            ReadError::Transient(reason) => panic!("expected a content verdict, got {reason}"),
        }
    }

    #[test]
    fn heads_are_read_and_validated_with_the_python_messages() {
        let dir = scratch("head");
        let head = read_head(&write(&dir, "good.json", &brief(json!(2), 3))).unwrap();
        assert_eq!(head.sequence, 2);
        assert_eq!(head.data_cutoff, "2026-09-23T06:30:36.945942Z");
        let refused = |name: &str, edit: &dyn Fn(&mut Value)| {
            let mut document = brief(json!(1), 0);
            edit(&mut document);
            invalid(read_head(&write(&dir, name, &document)).unwrap_err())
        };
        assert_eq!(
            refused("naive.json", &|d| d["data_cutoff"] =
                json!("2026-09-23T06:30:36")),
            "corrupt market brief: data_cutoff must include timezone"
        );
        assert_eq!(
            refused("us.json", &|d| d["market"] = json!("US")),
            "corrupt market brief: market brief v1 supports KR only"
        );
        assert_eq!(
            refused("zero.json", &|d| d["sequence"] = json!(0)),
            "corrupt market brief: sequence must be int >= 1"
        );
        assert_eq!(
            refused("kind.json", &|d| d["kind"] = json!("EVENING")),
            "corrupt market brief: 'EVENING' is not a valid BriefKind"
        );
        assert_eq!(
            refused("dup.json", &|d| d["source_snapshot_ids"] =
                json!(["a", "a"])),
            "corrupt market brief: source_snapshot_ids must be non-empty and unique"
        );
        assert_eq!(
            refused("nosections.json", &|d| {
                d.as_object_mut().unwrap().remove("sections");
            }),
            "corrupt market brief: 'sections'"
        );
        assert_eq!(
            refused("schema.json", &|d| d["schema_version"] =
                json!("market_brief.v0")),
            "corrupt market brief: unsupported market brief schema"
        );
        // Python int(): "3" and 2.7 are the sequences 3 and 2.
        assert_eq!(
            read_head(&write(&dir, "text.json", &brief(json!("3"), 0)))
                .unwrap()
                .sequence,
            3
        );
        assert_eq!(
            read_head(&write(&dir, "float.json", &brief(json!(2.7), 0)))
                .unwrap()
                .sequence,
            2
        );
        std::fs::write(dir.join("broken.json"), "{\"schema_version\": ").unwrap();
        assert_eq!(
            invalid(read_head(&dir.join("broken.json")).unwrap_err()),
            "unreadable JSON"
        );
        std::fs::write(dir.join("list.json"), "[1, 2]").unwrap();
        assert_eq!(
            invalid(read_head(&dir.join("list.json")).unwrap_err()),
            "market brief must be an object"
        );
        // `sections` first and far larger than the prefix: the whole file is read.
        let mut reordered = serde_json::Map::new();
        let document = brief(json!(4), 10_000);
        reordered.insert("sections".into(), document["sections"].clone());
        for (key, value) in document.as_object().unwrap() {
            if key != "sections" {
                reordered.insert(key.clone(), value.clone());
            }
        }
        let path = dir.join("reordered.json");
        std::fs::write(&path, Value::Object(reordered).to_string()).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > HEAD_PREFIX);
        assert_eq!(read_head(&path).unwrap().sequence, 4);
        // A file that is gone is a failed read, not a verdict on content.
        assert!(matches!(
            read_head(&dir.join("absent.json")),
            Err(ReadError::Transient(_))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bodies_cap_lists_and_pages_read_the_rest() {
        let dir = scratch("body");
        let path = write(&dir, "b.json", &brief(json!(1), 120));
        let head = read_head(&path).unwrap();
        let body = read_body(&path, &head).unwrap();
        let fact = &body["sections"][1]["facts"][0];
        assert_eq!(fact["total_count"], 120);
        assert_eq!(fact["truncated"], true);
        assert_eq!(fact["value"].as_array().unwrap().len(), LIST_CAP);
        assert_eq!(body["sections"][0]["facts"][0]["total_count"], Value::Null);
        assert_eq!(body["sections"][0]["facts"][0]["truncated"], false);
        let exact = write(&dir, "exact.json", &brief(json!(1), LIST_CAP));
        let exact = read_body(&exact, &head).unwrap();
        assert_eq!(exact["sections"][1]["facts"][0]["total_count"], LIST_CAP);
        assert_eq!(exact["sections"][1]["facts"][0]["truncated"], false);
        let page = read_fact_page(&path, "scenario_changes", "events", 100, 50).unwrap();
        assert_eq!(page.total_count, 120);
        assert_eq!(page.values.len(), 20);
        assert_eq!(page.values[0], json!({"n": 100}));
        let beyond = read_fact_page(&path, "scenario_changes", "events", 500, 10).unwrap();
        assert_eq!((beyond.total_count, beyond.values.len()), (120, 0));
        assert!(matches!(
            read_fact_page(&path, "breadth", "market_context", 0, 10),
            Err(PageError::NotFound(_))
        ));
        assert!(matches!(
            read_fact_page(&path, "nope", "events", 0, 10),
            Err(PageError::NotFound(_))
        ));
        std::fs::write(dir.join("cut.json"), "{\"sections\": [").unwrap();
        assert_eq!(
            invalid(read_body(&dir.join("cut.json"), &head).unwrap_err()),
            "unreadable JSON"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Review S2: a facts page runs the body checks first; a refused brief
    /// gives no values.
    #[test]
    fn a_refused_body_gives_no_facts_page() {
        let dir = scratch("page-refused");
        let mut undeclared = brief(json!(1), 120);
        undeclared["sections"][0]["facts"][0]["source_snapshot_id"] = json!("other");
        let bad = write(&dir, "bad.json", &undeclared);
        let reason = "corrupt market brief: fact references an undeclared source snapshot";
        assert_eq!(
            invalid(read_body(&bad, &read_head(&bad).unwrap()).unwrap_err()),
            reason
        );
        assert_eq!(
            read_fact_page(&bad, "scenario_changes", "events", 0, 10),
            Err(PageError::Refused(ReadError::Invalid(reason.to_string())))
        );
        let mut unsupported = brief(json!(1), 1);
        unsupported["sections"][0]["health"] = json!("UNSUPPORTED");
        let bad = write(&dir, "unsupported.json", &unsupported);
        assert_eq!(
            read_fact_page(&bad, "scenario_changes", "events", 0, 10),
            Err(PageError::Refused(ReadError::Invalid(
                "corrupt market brief: UNSUPPORTED section requires missing_capabilities"
                    .to_string()
            )))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn catalog_of(root: &Path, cache: &mut HeadCache) -> Catalog {
        let mut slot: Slot<Catalog> = Slot::new(super::super::SourceId::MarketBriefs);
        slot.rel = "store".to_string();
        poll_catalog(&mut slot, root, cache);
        match slot.outcome {
            Outcome::Loaded(catalog) => catalog,
            other => panic!("catalog not loaded: {other:?}"),
        }
    }

    /// Review S3: two files for one (date, kind, sequence) are one brief — the
    /// one whose body passes, then the later cutoff.
    #[test]
    fn duplicate_sequences_keep_one_brief() {
        let root = scratch("dup");
        let store = root.join("store");
        let first = brief(json!(2), 3);
        let mut later = brief(json!(2), 3);
        later["briefing_id"] = json!("brief_b");
        later["data_cutoff"] = json!("2026-09-23T07:00:00+00:00");
        write(&store, "2026-09-23/INTRADAY/0002_brief_a.json", &first);
        write(&store, "2026-09-23/INTRADAY/0002_brief_b.json", &later);
        let mut cache = HeadCache::default();
        let catalog = catalog_of(&root, &mut cache);
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.entries[0].head.briefing_id, "brief_b");
        assert_eq!(catalog.errors.len(), 1);
        assert_eq!(catalog.errors[0].0, "2026-09-23/INTRADAY/0002_brief_a.json");
        assert!(catalog.errors[0].1.contains("0002_brief_b.json 채택"));
        // A later cutoff whose body is refused loses to the valid one.
        let mut refused = later.clone();
        refused["sections"][0]["facts"][0]["source_snapshot_id"] = json!("other");
        write(&store, "2026-09-23/INTRADAY/0002_brief_b.json", &refused);
        let catalog = catalog_of(&root, &mut cache);
        assert_eq!(catalog.entries[0].head.briefing_id, "brief_a");
        assert_eq!(
            catalog.errors[0].1,
            "corrupt market brief: fact references an undeclared source snapshot"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Review S2: a head that could not be read is not cached — the next poll
    /// reads the file again once it is readable.
    #[cfg(unix)]
    #[test]
    fn a_failed_head_read_is_retried_not_cached() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("retry");
        let store = root.join("store");
        let path = write(
            &store,
            "2026-09-23/INTRADAY/0001_brief_a.json",
            &brief(json!(1), 1),
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut cache = HeadCache::default();
        let blocked = catalog_of(&root, &mut cache);
        let readable_as_root = std::fs::File::open(&path).is_ok();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable_as_root {
            assert!(blocked.entries.is_empty());
            assert!(blocked.errors[0].1.starts_with(TRANSIENT_REASON));
        }
        let catalog = catalog_of(&root, &mut cache);
        assert_eq!(catalog.entries.len(), 1, "read again, not a cached failure");
        assert!(catalog.errors.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

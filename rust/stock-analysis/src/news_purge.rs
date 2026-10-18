//! `purge-naver` — the storage limit of the Naver Search API terms applied to the analysis lake.
//!
//! Terms K1 §2.4 (`docs/research/2026-10-18-source-terms-addendum.md`, owner approval 2026-10-18):
//! a search result, and anything processed or derived from it, may be kept on a server for at
//! most 21 days from when it was stored. The KR company analyses (`analysis_deep.v1`) hold such
//! results and what was derived from them: the retired Python producer's documents carry the
//! search results of their run verbatim in `news[]` (title, URL, publish time — its
//! `news_analysis_loaders.py`) and their per-article ids in the evidence, this release's Rust KR
//! producer's carry `news_activity` (the headlines read by tone, article keys, matched terms,
//! daily counts); the lake keeps every revision, so this command takes those parts out of every
//! row stored before the cut-off (how long it is needed: **Lifetime in this release** below):
//!
//! * **Scope** — a row holding any part **What goes** names and whose
//!   *stored-at* clock is before `--stored-before` (later than `now-21d` is refused; a periodic
//!   run gives `--ahead` ≤ 24h — its interval — and may cut that much later, so nothing outlives
//!   21 days between two runs; `now-<N>d` is then read against now + ahead). Stored-at =
//!   the earlier of its `pit_cutoff` and its write clock ([`DeepRow::written_at_ns`]): the
//!   articles were fetched by the run that produced the analysis, at its cut-off, while the write
//!   clock of a document imported from an old file is that file's mtime, which a later rewrite of
//!   the file moved (2026-10-18: 1,314 of the 1,338 rows with an August–September cut-off carry a
//!   09-26/27 mtime).
//! * **What goes** (K1 covers what is processed or derived from a result too — lead 2026-10-19
//!   after the G2-T4 review): the items of the source in `news` (other sources stay, in order),
//!   the per-article ids of the source the evidence pins (`evidence.sections[]` of `source ==
//!   "naver_news_search"`: their `member_revisions`, the key dropped as `SourceEvidence.to_dict`
//!   drops an empty one — the release-base purge left them), and a KR `news_activity` block (the
//!   Rust KR producer's headline reading: article keys, the dictionary terms that matched, the
//!   daily tone counts — the key dropped as `CompanyAnalysis.to_dict` drops an absent one; US
//!   `news_activity` is Finnhub's and stays). A row with any of them is a candidate.
//! * **The document** — those parts removed, the marker
//!   `news_purged:NAVER_K1_21D:count=<news items>:at=<UTC>` appended to `missing_capabilities`
//!   — `news_purged:NAVER_K1_21D:count=<n>:fields=news.<n>,evidence_members.<m>,news_activity.<k>:at=<UTC>`
//!   (the parts taken, with their counts; `news_activity.<k>` = its listed items) when more than
//!   `news` went; an earlier pass's marker stays beside it (the field
//!   the producer contract, the Rust score contract and the desk already carry and show — a new
//!   top-level key would be dropped by `CompanyAnalysis.to_dict()`, which also makes every derived
//!   re-save refuse the document as not round-tripping), and `analysis_id` recomputed as the
//!   producer computes it (`build_company_analysis.content_analysis_id`). The evidence sections
//!   whose payload went say so (lead 2026-10-19): each section of the source (when its items or
//!   ids went) and the section that pinned the removed `news_activity` (its `revision` is the
//!   block's `source_revision`) become `health` `EMPTY` with the purge as their `blank_reason`
//!   ([`PURGED_ARTICLES`] / [`PURGED_ACTIVITY`] and the purge's Seoul date; the keys in
//!   `SourceEvidence.to_dict` order) — no longer LIVE over nothing. Each keeps its manifest
//!   `revision` (a hash over the ids, pointing at no article — lead 2026-10-19) and its coverage
//!   and `as_of` (what the read covered). Nothing else changes: the
//!   numbers keep their bytes, the row keeps its cut-off, write clocks and source path, so which
//!   row is an instrument's current analysis does not move. Before touching a document the purge
//!   re-emits the original and requires its exact bytes (CRLF of an old import allowed) and its
//!   own `analysis_id` back ([`pyjson`]); a document that does not is refused, never rewritten.
//! * **The partitions** — every bucket of the market and the first per-market layout
//!   (`market=<M>`, still committed beside the buckets), each rewritten whole under its partition
//!   lock as the next generation ([`docstore::rewrite`]); the generation just superseded is kept
//!   for readers like after any write and collected by `--mode gc` once it has been superseded for
//!   the lake's reader window ([`docstore::sweep`]).
//! * **The references** — a purged row has a new `analysis_id` and document sha256, so the score
//!   documents that pinned the old ones (`analysis_scores` and its receipts in
//!   `analysis_scores_history`) are re-pointed — token for token in their stored text, nothing
//!   recomputed. The score batch ([`crate::score_formulas::batch`]) scores the deep text laid over
//!   stage 1 ([`crate::read::lay_over`]), so a score pins the deep pair (`analysis.file_sha256`)
//!   and the laid pair: `analysis.analysis_id` (the deep id, or `<deep id>+<stage-1 id>` when
//!   stage 1 is newer — also in `financial_comparison` and `horizon_decision_scores[.filing_surface]`)
//!   and `analysis.document_sha256`. The purge lays the old and the new text over the stage-1
//!   snapshot current when it runs (the batch's [`Layer`]) and maps both pairs; a receipt laid
//!   over an earlier stage-1 row keeps its `document_sha256` (that laid text cannot be rebuilt)
//!   and has its `<old deep id>+<x>` id re-pointed to `<new deep id>+<x>`. A current score then
//!   reads as unchanged to the batch (`unchanged`: both fingerprints and the verdict digest), so
//!   it is not scored again — a recomputation would read the purged `news` and change the event
//!   axis. A score already stale against stage 1 is scored again by the batch anyway.
//!   `core_screen_rows` holds no analysis pin (its `document_sha256` is the screen document's
//!   own). A retired partition (`stock_lake::retire`) is skipped everywhere: named reads and
//!   commits refuse it.
//!
//! # Lifetime in this release
//!
//! The Rust KR producer stores no article: [`crate::company_kr`]'s `news` list stays empty with
//! its reason (`company_kr/news.rs`), the headlines live only in `company_news.v1` KR, whose own
//! 21-day rule is [`crate::company_news::prune`]. It does store `news_activity`, derived from
//! those headlines, in every KR analysis — so this command and its daily task (`--ahead 24h`)
//! stay for as long as it does: each day the KR rows stored 21 days before lose the block. The
//! Python-era parts (`news` items, evidence ids) end with the last Python-era row, at the latest
//! the 22nd day after the Python KR producer's last write. **Retire it** (the task, then this
//! module and its subcommand) only when both hold: a dry run reports `rows_with_items` and
//! `rows_with_members` 0 under `before.buckets` and `before.first_layout`, and the KR producer no
//! longer stores `news_activity` in `analysis_deep` (or the block moved to a store with its own
//! 21-day rule) — then `rows_with_any` is 0 as well. Wait for the last commit receipt's re-points
//! and a `--mode gc` that returned 0.
//!
//! The `written_since` readers of the analysis lake are filters read fresh per call, not caches:
//! [`crate::deep::latest_written_since`] (`stockcore.analysis_deep_latest(written_since_ns=)`) and
//! `stockbot/analysis/semantic/disclosures.py`'s window. A purged row keeps its write clock, so
//! those windows see it as before. Every cache over `analysis_deep` is keyed by the buckets'
//! generations, which a purge commit moves: the score batch key and the kept peers
//! ([`crate::score_formulas::peers`], a moved bucket read again and a changed text re-laid) and
//! the desk's [`crate::deep::DeepCache`] (generation and `CURRENT` mtime). The Python
//! `PeerCache`, the one `written_since`-incremental cache, retired with `analysis_scores.py`.
//!
//! A commit with nothing to purge and no score pin left to re-point writes nothing (no lake
//! commit, no receipt) and exits 0 (4 if something in scope was refused) — its log line is the
//! record. Otherwise the run writes a receipt (`--json`): counts before and after, the stored-at
//! ranges, `ahead`, every old→new pair. A commit writes the planned pairs first, so a run cut
//! short is finished by running it again with the same receipt (or `--prior <receipt>`):
//! already purged rows are not in scope any more, and the pairs re-point what the first run did
//! not reach.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stock_lake::layout;

use crate::deep::{self, DEEP_BUCKETS, DEEP_SPEC, DeepRow, deep_partition, legacy_partition};
use crate::docstore::{self, DocRow, DocSpec};
use crate::error::{Result, invalid};
use crate::score_formulas::batch::Layer;
use crate::scores::{self, HistoryRow, SCORE_HISTORY_SPEC, SCORES_SPEC, ScoreRow};
use crate::time::iso_utc;

mod pyjson;

/// The subcommand of the `stock-analysis` binary.
pub const COMMAND: &str = "purge-naver";
/// The rule (terms K1 §2.4, 21 days).
pub const RULE: &str = "NAVER_K1_21D";
/// The `news[].source` of a Naver news search result.
pub const SOURCE: &str = "naver_news_search";
/// How long a result may be kept.
pub const RETENTION_NS: i64 = 21 * 86_400 * NS;
/// The marker's prefix in `missing_capabilities`.
pub const MARKER_PREFIX: &str = "news_purged:";
/// Schema of the receipt.
pub const RECEIPT_SCHEMA: &str = "news_purge_receipt.v1";

const NS: i64 = 1_000_000_000;

/// Why a document or a score row was left as it is.
pub mod refusal {
    /// The stored text is not JSON this module reads.
    pub const DOCUMENT_UNPARSEABLE: &str = "DOCUMENT_UNPARSEABLE";
    /// `news` is not an array.
    pub const NEWS_NOT_ARRAY: &str = "NEWS_NOT_ARRAY";
    /// Re-emitting the parsed original does not give its stored bytes back.
    pub const SERIALIZER_ROUNDTRIP_MISMATCH: &str = "SERIALIZER_ROUNDTRIP_MISMATCH";
    /// The original's `analysis_id` is not its content address as this module computes it.
    pub const ID_SERIALIZER_MISMATCH: &str = "ID_SERIALIZER_MISMATCH";
    /// `missing_capabilities` is absent or not an array of strings.
    pub const MISSING_CAPABILITIES_NOT_ARRAY: &str = "MISSING_CAPABILITIES_NOT_ARRAY";
    /// A purge marker is already there while items of the source are too.
    pub const MARKER_WITH_ITEMS: &str = "MARKER_WITH_ITEMS";
    /// The lake's own row builder refused the purged document.
    pub const ROW_REBUILD_REFUSED: &str = "ROW_REBUILD_REFUSED";
    /// A score document could not be parsed.
    pub const SCORE_UNPARSEABLE: &str = "SCORE_UNPARSEABLE";
    /// A score document pins the purged analysis with another document hash.
    pub const FILE_SHA_DIFFERS: &str = "FILE_SHA_DIFFERS";
    /// An old id or hash is still in the text after the token replacement (embedded in a longer
    /// string), or the re-pointed text changed more than the pinned values.
    pub const REPOINT_VERIFY_FAILED: &str = "REPOINT_VERIFY_FAILED";
    /// The score row builder refused the re-pointed document.
    pub const SCORE_ROW_REFUSED: &str = "SCORE_ROW_REFUSED";
}

/// The marker a purge appends to `missing_capabilities`.
pub fn marker(count: usize, at_ns: i64) -> String {
    format!("{MARKER_PREFIX}{RULE}:count={count}:at={}", iso_utc(at_ns))
}

/// `blank_reason` of a section of the source whose items or per-article ids went (`<date>` = the
/// purge's Seoul date).
pub const PURGED_ARTICLES: &str = "기사 목록·기사 id 정리됨 — 네이버 약관상 21일 보관 기한 지남";
/// `blank_reason` of the section that pinned a removed KR `news_activity`.
pub const PURGED_ACTIVITY: &str = "기사 판정 기록 정리됨 — 네이버 약관상 21일 보관 기한 지남";
/// `health` of a section the purge emptied.
pub const PURGED_HEALTH: &str = "EMPTY";

/// `SourceEvidence.to_dict`'s key order: a key the purge adds goes where Python writes it.
const SECTION_KEYS: [&str; 10] = [
    "source",
    "section",
    "revision",
    "as_of",
    "health",
    "coverage",
    "latency_ms",
    "blank_reason",
    "error_code",
    "member_revisions",
];

/// Sets `key` of an evidence section to `value` — in place, or at its `to_dict` position.
fn set_section_key(members: &mut Vec<(String, pyjson::Json)>, key: &str, value: pyjson::Json) {
    if let Some((_, slot)) = members.iter_mut().find(|(k, _)| k == key) {
        *slot = value;
        return;
    }
    let rank = |k: &str| SECTION_KEYS.iter().position(|known| *known == k);
    let at = rank(key)
        .and_then(|mine| {
            members
                .iter()
                .position(|(k, _)| rank(k).is_some_and(|theirs| theirs > mine))
        })
        .unwrap_or(members.len());
    members.insert(at, (key.to_string(), value));
}

/// The section stated as emptied by the purge on `day`.
fn mark_section_purged(members: &mut Vec<(String, pyjson::Json)>, reason: &str, day: &str) {
    set_section_key(
        members,
        "health",
        pyjson::Json::Str(PURGED_HEALTH.to_string()),
    );
    set_section_key(
        members,
        "blank_reason",
        pyjson::Json::Str(format!("{reason}({day})")),
    );
}

/// The marker of a purge that took `parts`: [`marker`] when only `news` items went, else with
/// the fields taken and their counts (`fields=news.<n>,evidence_members.<m>,news_activity.<k>`).
pub fn marker_of(parts: &Parts, at_ns: i64) -> String {
    if parts.members == 0 && parts.activity.is_none() {
        return marker(parts.items, at_ns);
    }
    let mut fields = Vec::new();
    if parts.items > 0 {
        fields.push(format!("news.{}", parts.items));
    }
    if parts.members > 0 {
        fields.push(format!("evidence_members.{}", parts.members));
    }
    if let Some(k) = parts.activity {
        fields.push(format!("news_activity.{k}"));
    }
    format!(
        "{MARKER_PREFIX}{RULE}:count={}:fields={}:at={}",
        parts.items,
        fields.join(","),
        iso_utc(at_ns)
    )
}

/// What the rule takes out of one document (module doc, **What goes**).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    /// `news[]` items of the source.
    pub items: usize,
    /// Per-article ids of the source in `evidence.sections[].member_revisions`.
    pub members: usize,
    /// A KR `news_activity` block: the number of its listed `items` (`None` = no block).
    pub activity: Option<usize>,
}

impl Parts {
    /// Anything to take.
    pub fn any(&self) -> bool {
        self.items > 0 || self.members > 0 || self.activity.is_some()
    }
}

/// The KR `news_activity` block (the key present and not null), its listed items.
fn kr_activity(doc: &pyjson::Json) -> Option<usize> {
    use pyjson::Json;
    let kr = doc
        .get("identity")
        .and_then(|i| i.get("market"))
        .and_then(Json::as_str)
        == Some("KR");
    match doc.get("news_activity") {
        Some(Json::Null) | None => None,
        Some(block) if kr => Some(match block.get("items") {
            Some(Json::Array(items)) => items.len(),
            _ => 0,
        }),
        Some(_) => None,
    }
}

/// The evidence sections of the source and their per-article ids.
fn source_members(doc: &pyjson::Json) -> usize {
    use pyjson::Json;
    let Some(Json::Array(sections)) = doc.get("evidence").and_then(|e| e.get("sections")) else {
        return 0;
    };
    sections
        .iter()
        .filter(|section| section.get("source").and_then(Json::as_str) == Some(SOURCE))
        .map(|section| match section.get("member_revisions") {
            Some(Json::Array(members)) => members.len(),
            _ => 0,
        })
        .sum()
}

/// [`Parts`] of a parsed document, or why they cannot be read ([`refusal`]).
fn parts_of(doc: &pyjson::Json) -> std::result::Result<Parts, &'static str> {
    use pyjson::Json;
    let items = match doc.get("news") {
        None | Some(Json::Null) => 0,
        Some(Json::Array(news)) => news.iter().filter(|i| is_source_item(i)).count(),
        Some(_) => return Err(refusal::NEWS_NOT_ARRAY),
    };
    Ok(Parts {
        items,
        members: source_members(doc),
        activity: kr_activity(doc),
    })
}

/// What [`purge_document`] made of one stored document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing the rule takes: nothing to do.
    NoItems,
    /// The purged document.
    Purged {
        /// Its text (the producer's form: LF, trailing newline).
        text: String,
        /// Its content address.
        analysis_id: String,
        /// `news` items removed.
        items: usize,
        /// What was taken, all parts.
        parts: Parts,
    },
    /// Left as it is ([`refusal`]).
    Refused(&'static str),
}

fn is_source_item(item: &pyjson::Json) -> bool {
    item.get("source").and_then(pyjson::Json::as_str) == Some(SOURCE)
}

/// What the rule takes from a stored document ([`Parts`]), or why it cannot be read
/// ([`refusal`]). A text naming neither the source nor `news_activity` has nothing, unparsed.
pub fn source_parts(text: &str) -> std::result::Result<Parts, &'static str> {
    if !text.contains(SOURCE) && !text.contains("\"news_activity\"") {
        return Ok(Parts::default());
    }
    let doc = pyjson::parse(text).map_err(|_| refusal::DOCUMENT_UNPARSEABLE)?;
    parts_of(&doc)
}

/// `news` items of the source in a stored document ([`source_parts`]).
pub fn source_items(text: &str) -> std::result::Result<usize, &'static str> {
    source_parts(text).map(|parts| parts.items)
}

fn wall_now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

/// `build_company_analysis.content_analysis_id` of a stored document text (`None` when it is not
/// a JSON object).
pub fn content_analysis_id(text: &str) -> Option<String> {
    pyjson::content_analysis_id(&pyjson::parse(text).ok()?)
}

/// The document `text` (stored with `analysis_id` `stored_id`) without its items of the source.
/// The scope (the stored-at clock) is the caller's; this decides only what the document becomes.
pub fn purge_document(text: &str, stored_id: &str, at_ns: i64) -> Verdict {
    use pyjson::Json;
    let Ok(mut doc) = pyjson::parse(text) else {
        return Verdict::Refused(refusal::DOCUMENT_UNPARSEABLE);
    };
    let parts = match parts_of(&doc) {
        Ok(parts) => parts,
        Err(reason) => return Verdict::Refused(reason),
    };
    if !parts.any() {
        return Verdict::NoItems;
    }
    let items = parts.items;
    // The original must come back byte for byte, and its id must be its content address: what
    // this module writes is then what the producer would have written.
    let mut again = pyjson::document_text(&doc);
    if text.contains('\r') {
        again = again.replace('\n', "\r\n");
    }
    if again != text {
        return Verdict::Refused(refusal::SERIALIZER_ROUNDTRIP_MISMATCH);
    }
    if doc.get("analysis_id").and_then(Json::as_str) != Some(stored_id)
        || pyjson::content_analysis_id(&doc).as_deref() != Some(stored_id)
    {
        return Verdict::Refused(refusal::ID_SERIALIZER_MISMATCH);
    }
    match doc.get("missing_capabilities") {
        Some(Json::Array(list)) if list.iter().all(|v| matches!(v, Json::Str(_))) => {
            // An earlier pass that left `news` items of the source is not one this module made.
            if items > 0
                && list
                    .iter()
                    .any(|v| v.as_str().is_some_and(|s| s.starts_with(MARKER_PREFIX)))
            {
                return Verdict::Refused(refusal::MARKER_WITH_ITEMS);
            }
        }
        _ => return Verdict::Refused(refusal::MISSING_CAPABILITIES_NOT_ARRAY),
    }
    if let Some(Json::Array(news)) = doc.get_mut("news") {
        news.retain(|item| !is_source_item(item));
    }
    let activity_revision = parts
        .activity
        .and_then(|_| doc.get("news_activity"))
        .and_then(|block| block.get("source_revision"))
        .and_then(Json::as_str)
        .map(str::to_string);
    let day = crate::time::session_date(chrono_tz::Asia::Seoul, at_ns)
        .map_or_else(|| iso_utc(at_ns), |d| d.format("%Y-%m-%d").to_string());
    if let Some(Json::Array(sections)) = doc.get_mut("evidence").and_then(|e| e.get_mut("sections"))
    {
        for section in sections.iter_mut() {
            let of_source = section.get("source").and_then(Json::as_str) == Some(SOURCE);
            let pinned_activity = activity_revision.is_some()
                && section.get("revision").and_then(Json::as_str) == activity_revision.as_deref();
            let Json::Object(members) = section else {
                continue;
            };
            if of_source && parts.members > 0 {
                members.retain(|(key, _)| key != "member_revisions");
            }
            if of_source && (parts.items > 0 || parts.members > 0) {
                mark_section_purged(members, PURGED_ARTICLES, &day);
            } else if pinned_activity {
                mark_section_purged(members, PURGED_ACTIVITY, &day);
            }
        }
    }
    if parts.activity.is_some()
        && let Json::Object(members) = &mut doc
    {
        members.retain(|(key, _)| key != "news_activity");
    }
    if let Some(Json::Array(list)) = doc.get_mut("missing_capabilities") {
        list.push(Json::Str(marker_of(&parts, at_ns)));
    }
    let Some(analysis_id) = pyjson::content_analysis_id(&doc) else {
        return Verdict::Refused(refusal::DOCUMENT_UNPARSEABLE);
    };
    if let Some(slot) = doc.get_mut("analysis_id") {
        *slot = Json::Str(analysis_id.clone());
    }
    Verdict::Purged {
        text: pyjson::document_text(&doc),
        analysis_id,
        items,
        parts,
    }
}

// ── the analysis documents ──────────────────────────────────────────────────

/// What a run is asked to do.
#[derive(Clone, Debug)]
pub struct Request {
    /// The analysis lake root (`<data>/lake/analysis`).
    pub lake: PathBuf,
    /// `KR` | `US`.
    pub market: String,
    /// Rows stored before this instant (UTC ns) are in scope.
    pub stored_before_ns: i64,
    /// The run's clock written into the marker (whole seconds).
    pub at_ns: i64,
    /// Now (UTC ns): the scope may not reach into the last [`RETENTION_NS`], and the lake's
    /// collection of superseded generations is measured against it.
    pub now_ns: i64,
    /// How far a periodic run reaches ahead of the window (`0..=`[`MAX_AHEAD_NS`]): a run once a
    /// day purges what turns 21 days old before the next run, so nothing is ever kept past 21
    /// days between runs. The scope may reach this much into the window and no further.
    pub ahead_ns: i64,
}

/// The longest `ahead` (a daily run).
pub const MAX_AHEAD_NS: i64 = 24 * 3_600 * NS;

impl Request {
    /// The latest cut-off this request may use: 21 days before now, plus `ahead`.
    pub fn latest_cut_ns(&self) -> i64 {
        self.now_ns
            .saturating_sub(RETENTION_NS)
            .saturating_add(self.ahead_ns)
    }

    /// Refuses an `ahead` outside `0..=24h`, a scope inside the retention window beyond it, an
    /// unknown market and a marker clock that is not whole seconds.
    pub fn check(&self) -> Result<()> {
        deep::check_market(&self.market)?;
        if !(0..=MAX_AHEAD_NS).contains(&self.ahead_ns) {
            return Err(invalid(format!(
                "AHEAD_OUT_OF_RANGE: {} s (0..={} s)",
                self.ahead_ns / NS,
                MAX_AHEAD_NS / NS
            )));
        }
        if self.stored_before_ns > self.latest_cut_ns() {
            return Err(invalid(format!(
                "STORED_BEFORE_TOO_RECENT: {} is inside the {RULE} window (latest allowed {}, \
                 ahead {} s)",
                iso_utc(self.stored_before_ns),
                iso_utc(self.latest_cut_ns()),
                self.ahead_ns / NS
            )));
        }
        if self.at_ns.rem_euclid(NS) != 0 {
            return Err(invalid("the marker clock must be whole seconds"));
        }
        Ok(())
    }

    fn lineage(&self) -> String {
        format!("{MARKER_PREFIX}{RULE}:at={}", iso_utc(self.at_ns))
    }
}

/// One old→new pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapEntry {
    /// Ticker.
    pub instrument: String,
    /// The partition the row was rewritten in.
    pub partition: String,
    /// `analysis_id` before.
    pub old_analysis_id: String,
    /// `analysis_id` after.
    pub new_analysis_id: String,
    /// sha256 of the document before.
    pub old_document_sha256: String,
    /// sha256 of the document after.
    pub new_document_sha256: String,
    /// The row's `pit_cutoff`, verbatim.
    pub pit_cutoff: String,
    /// Its stored-at clock (UTC ns).
    pub stored_at_ns: i64,
    /// `news` items removed.
    pub items: usize,
    /// Per-article evidence ids removed.
    pub members: usize,
    /// The KR `news_activity` block removed: its listed items (`None` = none removed).
    pub activity: Option<usize>,
    /// The laid document's `analysis_id` before (the text laid over the stage-1 snapshot current
    /// at the purge — the score batch's input); `None` when it could not be laid.
    pub old_laid_id: Option<String>,
    /// The laid document's `analysis_id` after.
    pub new_laid_id: Option<String>,
    /// sha256 of the laid text before (a score's `analysis.document_sha256`).
    pub old_laid_sha256: Option<String>,
    /// sha256 of the laid text after.
    pub new_laid_sha256: Option<String>,
}

impl MapEntry {
    fn to_json(&self, current: bool) -> Value {
        json!({
            "instrument": self.instrument, "partition": self.partition,
            "old_analysis_id": self.old_analysis_id, "new_analysis_id": self.new_analysis_id,
            "old_document_sha256": self.old_document_sha256,
            "new_document_sha256": self.new_document_sha256,
            "pit_cutoff": self.pit_cutoff, "stored_at": iso_utc(self.stored_at_ns),
            "items": self.items, "members": self.members, "activity_items": self.activity,
            "current_analysis": current,
            "old_laid_id": self.old_laid_id, "new_laid_id": self.new_laid_id,
            "old_laid_sha256": self.old_laid_sha256, "new_laid_sha256": self.new_laid_sha256,
        })
    }

    fn from_json(value: &Value) -> Option<MapEntry> {
        let s = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Some(MapEntry {
            instrument: s("instrument")?,
            partition: s("partition")?,
            old_analysis_id: s("old_analysis_id")?,
            new_analysis_id: s("new_analysis_id")?,
            old_document_sha256: s("old_document_sha256")?,
            new_document_sha256: s("new_document_sha256")?,
            pit_cutoff: s("pit_cutoff")?,
            stored_at_ns: s("stored_at")
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
                .and_then(|t| t.timestamp_nanos_opt())
                .unwrap_or(0),
            items: value
                .get("items")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())?,
            members: value
                .get("members")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
            activity: value
                .get("activity_items")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok()),
            old_laid_id: s("old_laid_id"),
            new_laid_id: s("new_laid_id"),
            old_laid_sha256: s("old_laid_sha256"),
            new_laid_sha256: s("new_laid_sha256"),
        })
    }
}

/// A row or score document left as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The partition.
    pub partition: String,
    /// Ticker.
    pub instrument: String,
    /// The analysis (deep) or the pinned analysis (scores).
    pub analysis_id: String,
    /// [`refusal`] code.
    pub reason: String,
}

impl Refused {
    fn to_json(&self) -> Value {
        json!({"partition": self.partition, "instrument": self.instrument,
               "analysis_id": self.analysis_id, "reason": self.reason})
    }
}

/// Counts of one partition (or a sum of them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Rows.
    pub rows: usize,
    /// Rows holding anything the rule takes ([`Parts::any`]).
    pub rows_with_any: usize,
    /// Rows holding `news` items of the source.
    pub rows_with_items: usize,
    /// `news` items of the source.
    pub items: usize,
    /// Rows holding per-article evidence ids of the source.
    pub rows_with_members: usize,
    /// Those ids.
    pub members: usize,
    /// Rows holding a KR `news_activity` block.
    pub rows_with_activity: usize,
    /// Rows holding anything and stored before the cut-off.
    pub in_scope_rows: usize,
    /// Their `news` items.
    pub in_scope_items: usize,
    /// Their evidence ids.
    pub in_scope_members: usize,
    /// Their `news_activity` blocks.
    pub in_scope_activities: usize,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.rows += other.rows;
        self.rows_with_any += other.rows_with_any;
        self.rows_with_items += other.rows_with_items;
        self.items += other.items;
        self.rows_with_members += other.rows_with_members;
        self.members += other.members;
        self.rows_with_activity += other.rows_with_activity;
        self.in_scope_rows += other.in_scope_rows;
        self.in_scope_items += other.in_scope_items;
        self.in_scope_members += other.in_scope_members;
        self.in_scope_activities += other.in_scope_activities;
    }

    fn to_json(self) -> Value {
        json!({"rows": self.rows, "rows_with_any": self.rows_with_any,
               "rows_with_items": self.rows_with_items, "items": self.items,
               "rows_with_members": self.rows_with_members, "members": self.members,
               "rows_with_activity": self.rows_with_activity,
               "in_scope_rows": self.in_scope_rows, "in_scope_items": self.in_scope_items,
               "in_scope_members": self.in_scope_members,
               "in_scope_activities": self.in_scope_activities})
    }
}

/// What a pass did to one analysis partition.
#[derive(Clone, Debug, Default)]
pub struct DeepPartition {
    /// `market=<M>/bucket=<NN>` or the first layout's `market=<M>`.
    pub partition: String,
    /// `CURRENT` before the pass.
    pub generation_before: Option<u64>,
    /// `CURRENT` after it (the same when nothing was committed).
    pub generation_after: Option<u64>,
    /// The partition as read, before the purge.
    pub before: Counts,
    /// Rows purged (a dry run: rows that would be).
    pub purged: usize,
    /// Their evidence ids.
    pub purged_members: usize,
    /// Their `news_activity` blocks.
    pub purged_activities: usize,
    /// Their items.
    pub purged_items: usize,
    /// Rows in scope left as they are.
    pub refused: Vec<Refused>,
    /// Two purged rows that would share a commit key — nothing of the partition is written.
    pub collision: Option<String>,
    /// Generations behind `CURRENT` on disk when the pass read the partition.
    pub superseded: Vec<u64>,
    /// Generations the commit's own collection removed.
    pub collected: Vec<u64>,
    /// Why that collection failed (the commit itself landed).
    pub gc_error: Option<String>,
}

/// What a pass over every analysis partition of a market did.
#[derive(Clone, Debug, Default)]
pub struct DeepReport {
    /// Each partition, buckets first, the first layout last.
    pub partitions: Vec<DeepPartition>,
    /// Every pair, in partition order.
    pub entries: Vec<MapEntry>,
    /// The bucket rows after the pass: `analysis_id` → (instrument, document sha256).
    pub rows_after: HashMap<String, (String, String)>,
    /// Each instrument's current analysis after the pass (buckets).
    pub current_after: HashMap<String, String>,
    /// The commit that failed, and where (`partition: error`); the pass stopped there.
    pub error: Option<String>,
    /// The key of the stage-1 snapshot the texts were laid over (`None` = no stage 1).
    pub stage1_key: Option<String>,
    /// Why stage 1 could not be read — no laid pair is mapped then, and the batch scores the
    /// purged analyses that are current again.
    pub stage1_error: Option<String>,
}

impl DeepReport {
    /// Sum over the bucket partitions, and over the first layout.
    pub fn before(&self) -> (Counts, Counts) {
        let mut buckets = Counts::default();
        let mut legacy = Counts::default();
        for p in &self.partitions {
            if is_bucket(&p.partition) {
                buckets.add(&p.before);
            } else {
                legacy.add(&p.before);
            }
        }
        (buckets, legacy)
    }

    /// Every refusal.
    pub fn refused(&self) -> Vec<&Refused> {
        self.partitions.iter().flat_map(|p| &p.refused).collect()
    }
}

fn is_bucket(partition: &str) -> bool {
    partition.contains("/bucket=")
}

/// The analysis partitions of `market` that hold a committed generation: the buckets, then the
/// first per-market layout when it is still committed.
pub fn deep_partitions(lake: &Path, market: &str) -> Result<Vec<String>> {
    deep::check_market(market)?;
    let mut out = Vec::new();
    for bucket in 0..DEEP_BUCKETS {
        let partition = deep_partition(market, bucket);
        if committed(lake, &DEEP_SPEC, &partition)?.is_some() {
            out.push(partition);
        }
    }
    let legacy = legacy_partition(market);
    if committed(lake, &DEEP_SPEC, &legacy)?.is_some() {
        out.push(legacy);
    }
    Ok(out)
}

/// `CURRENT` of a partition — `None` when nothing is committed, or when it is retired
/// (`stock_lake::retire`: named reads and commits refuse it; its rows are elsewhere or gone).
fn committed(lake: &Path, spec: &DocSpec, partition: &str) -> Result<Option<u64>> {
    let dir = layout::partition_dir(lake, spec.dataset, partition)?;
    if stock_lake::retire::is_retired(&dir) {
        return Ok(None);
    }
    Ok(layout::read_current(&dir)?)
}

/// `text` (the stored deep document of `symbol`) laid over `layer` as the score batch lays it:
/// the laid `analysis_id` and the sha256 of the laid text.
fn laid(layer: &Layer, symbol: &str, text: &str) -> Option<(String, String)> {
    let shown = layer.lay(symbol, text.to_string()).ok()?;
    let id = deep::parse(&shown)
        .ok()?
        .get("analysis_id")?
        .as_str()?
        .to_string();
    Some((id, docstore::sha256_hex(shown.as_bytes())))
}

/// Generations behind `CURRENT` still on disk (`gen-<n>/` directories).
fn superseded_on_disk(lake: &Path, spec: &DocSpec, partition: &str) -> Result<Vec<u64>> {
    let dir = layout::partition_dir(lake, spec.dataset, partition)?;
    let Some(current) = layout::read_current(&dir)? else {
        return Ok(Vec::new());
    };
    let mut out: Vec<u64> = layout::list_dir(&dir)?
        .into_iter()
        .filter(|(_, is_dir)| *is_dir)
        .filter_map(|(name, _)| layout::parse_generation_dir(&name))
        .filter(|generation| *generation < current)
        .collect();
    out.sort_unstable();
    Ok(out)
}

/// The purge of one partition's rows, in place; returns the rows replaced. A collision of two
/// purged rows' commit keys replaces nothing (the partition is reported, its rows left as read).
fn purge_rows(
    rows: &mut [DeepRow],
    request: &Request,
    layer: Option<&Layer>,
    out: &mut DeepPartition,
    entries: &mut Vec<MapEntry>,
) -> usize {
    let first_entry = entries.len();
    let mut replaced = 0;
    let mut counts = Counts {
        rows: rows.len(),
        ..Counts::default()
    };
    let mut work = rows.to_vec();
    for row in &mut work {
        let parts = match source_parts(&row.document) {
            Ok(parts) => parts,
            Err(reason) => {
                // Items that cannot be counted: in scope when the row's clock is, and refused.
                if row.pit_cutoff_ns.min(row.written_at_ns()) < request.stored_before_ns {
                    counts.in_scope_rows += 1;
                    out.refused.push(refused_row(&out.partition, row, reason));
                }
                continue;
            }
        };
        if !parts.any() {
            continue;
        }
        counts.rows_with_any += 1;
        counts.rows_with_items += usize::from(parts.items > 0);
        counts.items += parts.items;
        counts.rows_with_members += usize::from(parts.members > 0);
        counts.members += parts.members;
        counts.rows_with_activity += usize::from(parts.activity.is_some());
        let stored_at = row.pit_cutoff_ns.min(row.written_at_ns());
        if stored_at >= request.stored_before_ns {
            continue;
        }
        counts.in_scope_rows += 1;
        counts.in_scope_items += parts.items;
        counts.in_scope_members += parts.members;
        counts.in_scope_activities += usize::from(parts.activity.is_some());
        let (text, analysis_id, removed, taken) =
            match purge_document(&row.document, &row.analysis_id, request.at_ns) {
                Verdict::Purged {
                    text,
                    analysis_id,
                    items,
                    parts,
                } => (text, analysis_id, items, parts),
                Verdict::NoItems => continue,
                Verdict::Refused(reason) => {
                    out.refused.push(refused_row(&out.partition, row, reason));
                    continue;
                }
            };
        let rebuilt = deep::document_row(
            text,
            &row.market,
            Some(row.instrument_id.as_str()),
            row.source_path.clone(),
            row.source_mtime_ns,
            row.imported_at_ns,
        );
        let new_row = match rebuilt {
            Ok(new_row)
                if new_row.analysis_id == analysis_id
                    && new_row.pit_cutoff_ns == row.pit_cutoff_ns
                    && new_row.instrument_id == row.instrument_id =>
            {
                new_row
            }
            _ => {
                out.refused.push(refused_row(
                    &out.partition,
                    row,
                    refusal::ROW_REBUILD_REFUSED,
                ));
                continue;
            }
        };
        // The laid pair (bucket rows only: the first layout is read by no scorer).
        let pair = layer
            .filter(|_| is_bucket(&out.partition))
            .and_then(|layer| {
                laid(layer, &row.instrument_id, &row.document).zip(laid(
                    layer,
                    &row.instrument_id,
                    &new_row.document,
                ))
            });
        let (old_laid, new_laid) = pair.unzip();
        entries.push(MapEntry {
            instrument: row.instrument_id.clone(),
            partition: out.partition.clone(),
            old_analysis_id: row.analysis_id.clone(),
            new_analysis_id: new_row.analysis_id.clone(),
            old_document_sha256: row.source_sha256.clone(),
            new_document_sha256: new_row.source_sha256.clone(),
            pit_cutoff: row.pit_cutoff.clone(),
            stored_at_ns: stored_at,
            items: removed,
            members: taken.members,
            activity: taken.activity,
            old_laid_id: old_laid.as_ref().map(|(id, _)| id.clone()),
            new_laid_id: new_laid.as_ref().map(|(id, _)| id.clone()),
            old_laid_sha256: old_laid.map(|(_, sha)| sha),
            new_laid_sha256: new_laid.map(|(_, sha)| sha),
        });
        out.purged += 1;
        out.purged_items += removed;
        out.purged_members += taken.members;
        out.purged_activities += usize::from(taken.activity.is_some());
        *row = new_row;
        replaced += 1;
    }
    out.before = counts;
    let mut keys = HashSet::new();
    if let Some(duplicate) = work
        .iter()
        .map(DocRow::key)
        .find(|key| !keys.insert(key.clone()))
    {
        out.collision = Some(duplicate.replace('\u{1f}', ":"));
        entries.truncate(first_entry);
        out.purged = 0;
        out.purged_items = 0;
        out.purged_members = 0;
        out.purged_activities = 0;
        return 0;
    }
    rows.clone_from_slice(&work);
    replaced
}

fn refused_row(partition: &str, row: &DeepRow, reason: &str) -> Refused {
    Refused {
        partition: partition.to_string(),
        instrument: row.instrument_id.clone(),
        analysis_id: row.analysis_id.clone(),
        reason: reason.to_string(),
    }
}

/// The current analysis of each instrument among `rows` (the reader's rule: latest
/// `(pit_cutoff, write)`, the first row on a tie), folded into `into`.
fn fold_current(into: &mut HashMap<String, (i64, i64, String)>, rows: &[DeepRow]) {
    for row in rows {
        let clock = (row.pit_cutoff_ns, row.imported_at_ns);
        match into.get(&row.instrument_id) {
            Some((pit, imported, _)) if clock <= (*pit, *imported) => {}
            _ => {
                into.insert(
                    row.instrument_id.clone(),
                    (
                        row.pit_cutoff_ns,
                        row.imported_at_ns,
                        row.analysis_id.clone(),
                    ),
                );
            }
        }
    }
}

/// One pass over every analysis partition of the market: with `commit`, each partition that has
/// rows to purge is rewritten under its lock; without, the same purge runs on the rows as read
/// and nothing is written. A failed commit stops the pass ([`DeepReport::error`]).
pub fn purge_deep(request: &Request, commit: bool) -> Result<DeepReport> {
    request.check()?;
    let lake = request.lake.as_path();
    let lineage = request.lineage();
    let mut report = DeepReport::default();
    // The stage-1 snapshot the score batch lays the texts over (its own cache, one read).
    let layer = match Layer::load(lake, &request.market, None) {
        Ok(layer) => {
            report.stage1_key = layer.key().map(str::to_string);
            Some(layer)
        }
        Err(error) => {
            report.stage1_error = Some(error.to_string());
            None
        }
    };
    let layer = layer.as_ref();
    let mut current: HashMap<String, (i64, i64, String)> = HashMap::new();
    for partition in deep_partitions(lake, &request.market)? {
        let mut out = DeepPartition {
            partition: partition.clone(),
            superseded: superseded_on_disk(lake, &DEEP_SPEC, &partition)?,
            ..DeepPartition::default()
        };
        let mut after: Vec<DeepRow> = Vec::new();
        if commit {
            out.generation_before = committed(lake, &DEEP_SPEC, &partition)?;
            let outcome = docstore::rewrite::<DeepRow>(
                lake,
                &DEEP_SPEC,
                &partition,
                request.now_ns,
                &lineage,
                |rows| {
                    let replaced = purge_rows(rows, request, layer, &mut out, &mut report.entries);
                    after = rows.to_vec();
                    Ok(replaced)
                },
            );
            match outcome {
                Ok(outcome) => {
                    out.generation_after = outcome.generation;
                    out.collected = outcome.collected;
                    out.gc_error = outcome.gc_error;
                }
                Err(error) => {
                    // Nothing of this partition landed: its pairs are not pairs.
                    let partition_name = out.partition.clone();
                    report.entries.retain(|e| e.partition != partition_name);
                    report.error = Some(format!("{partition}: {error}"));
                    out.purged = 0;
                    out.purged_items = 0;
                    out.purged_members = 0;
                    out.purged_activities = 0;
                    report.partitions.push(out);
                    return Ok(report);
                }
            }
        } else {
            let (generation, mut rows) = docstore::read::<DeepRow>(lake, &DEEP_SPEC, &partition)?;
            purge_rows(&mut rows, request, layer, &mut out, &mut report.entries);
            out.generation_before = generation;
            out.generation_after = generation;
            after = rows;
        }
        if is_bucket(&partition) {
            fold_current(&mut current, &after);
            for row in &after {
                report.rows_after.insert(
                    row.analysis_id.clone(),
                    (row.instrument_id.clone(), row.source_sha256.clone()),
                );
            }
        }
        report.partitions.push(out);
    }
    report.current_after = current
        .into_iter()
        .map(|(instrument, (_, _, id))| (instrument, id))
        .collect();
    Ok(report)
}

// ── the score documents ─────────────────────────────────────────────────────

/// The pins score documents are re-pointed with (module doc, **The references**): every old
/// pinned string → its new one (deep id and sha256, laid id and sha256), and a laid id over
/// another stage-1 row, `<old deep id>+<x>`, → `<new deep id>+<x>`.
#[derive(Clone, Debug, Default)]
pub struct RepointIndex {
    /// Old deep id → (new deep id, old deep sha256, new deep sha256).
    by_id: HashMap<String, (String, String, String)>,
    /// Every old pinned string → its new one.
    tokens: HashMap<String, String>,
}

impl RepointIndex {
    /// The index of `entries` — bucket pairs only (the first layout is read by nobody but the
    /// conversion check, and its rows are the buckets' own documents).
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a MapEntry>) -> RepointIndex {
        let mut index = RepointIndex::default();
        for e in entries.into_iter().filter(|e| is_bucket(&e.partition)) {
            index.by_id.insert(
                e.old_analysis_id.clone(),
                (
                    e.new_analysis_id.clone(),
                    e.old_document_sha256.clone(),
                    e.new_document_sha256.clone(),
                ),
            );
            index
                .tokens
                .insert(e.old_analysis_id.clone(), e.new_analysis_id.clone());
            index
                .tokens
                .insert(e.old_document_sha256.clone(), e.new_document_sha256.clone());
            if let (Some(old), Some(new)) = (&e.old_laid_id, &e.new_laid_id) {
                // A laid id that is the deep id maps as the deep id does.
                index
                    .tokens
                    .entry(old.clone())
                    .or_insert_with(|| new.clone());
            }
            if let (Some(old), Some(new)) = (&e.old_laid_sha256, &e.new_laid_sha256) {
                index.tokens.insert(old.clone(), new.clone());
            }
        }
        index
    }

    /// Pairs held.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// No pair.
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    fn replacement(&self, token: &str) -> Option<String> {
        if let Some(new) = self.tokens.get(token) {
            return Some(new.clone());
        }
        let (head, tail) = token.split_once('+')?;
        self.by_id
            .get(head)
            .map(|(new, _, _)| format!("{new}+{tail}"))
    }

    /// The deep pair a pinned analysis id names: the deep id itself, or a laid `<deep id>+<x>`.
    fn deep_of(&self, pinned: &str) -> Option<&(String, String, String)> {
        self.by_id.get(pinned).or_else(|| {
            pinned
                .split_once('+')
                .and_then(|(head, _)| self.by_id.get(head))
        })
    }
}

/// The string literals of `text` (a JSON document) the index re-points: the byte range inside the
/// quotes and the replacement. A literal with an escape is never a pin (ids and digests have
/// none) and is passed over.
fn pinned_tokens(text: &str, index: &RepointIndex) -> Vec<(usize, usize, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(offset) = bytes[at..].iter().position(|b| *b == b'"') {
        let start = at + offset + 1;
        let mut end = start;
        let mut escaped = false;
        while end < bytes.len() && bytes[end] != b'"' {
            if bytes[end] == b'\\' {
                escaped = true;
                end += 1;
            }
            end += 1;
        }
        if end >= bytes.len() {
            break;
        }
        if !escaped && let Some(new) = index.replacement(&text[start..end]) {
            out.push((start, end, new));
        }
        at = end + 1;
    }
    out
}

/// The two parsed documents are the same but for strings the index re-points.
fn same_but_repointed(old: &pyjson::Json, new: &pyjson::Json, index: &RepointIndex) -> bool {
    use pyjson::Json;
    match (old, new) {
        (Json::Object(a), Json::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, va), (kb, vb))| ka == kb && same_but_repointed(va, vb, index))
        }
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(va, vb)| same_but_repointed(va, vb, index))
        }
        (Json::Str(a), Json::Str(b)) => {
            a == b || index.replacement(a).as_deref() == Some(b.as_str())
        }
        (a, b) => a == b,
    }
}

/// A stored score document with its pins of purged analyses re-pointed: `Ok(None)` when it pins
/// none. Only whole string values are replaced, no old id or digest may be left anywhere in the
/// text, and the result must parse to the original but for those values.
pub fn repoint_score_text(
    text: &str,
    index: &RepointIndex,
) -> std::result::Result<Option<String>, &'static str> {
    let tokens = pinned_tokens(text, index);
    if tokens.is_empty() {
        return Ok(None);
    }
    let Ok(old) = pyjson::parse(text) else {
        return Err(refusal::SCORE_UNPARSEABLE);
    };
    let analysis = old.get("analysis");
    let pinned_id = analysis
        .and_then(|a| a.get("analysis_id"))
        .and_then(pyjson::Json::as_str);
    if let Some((_, old_sha, _)) = pinned_id.and_then(|id| index.deep_of(id)) {
        let file_sha = analysis
            .and_then(|a| a.get("file_sha256"))
            .and_then(pyjson::Json::as_str);
        if file_sha != Some(old_sha.as_str()) {
            return Err(refusal::FILE_SHA_DIFFERS);
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut gone: HashSet<&str> = HashSet::new();
    for (start, end, new) in &tokens {
        let token = &text[*start..*end];
        out.push_str(&text[last..*start]);
        out.push_str(new);
        gone.insert(token);
        if let Some((head, _)) = token.split_once('+') {
            gone.insert(head);
        }
        last = *end;
    }
    out.push_str(&text[last..]);
    if gone.iter().any(|token| out.contains(token)) {
        return Err(refusal::REPOINT_VERIFY_FAILED);
    }
    match pyjson::parse(&out) {
        Ok(new) if same_but_repointed(&old, &new, index) => Ok(Some(out)),
        _ => Err(refusal::REPOINT_VERIFY_FAILED),
    }
}

/// What a pass did to one score partition.
#[derive(Clone, Debug, Default)]
pub struct ScorePartition {
    /// `market=<M>/bucket=<NN>`.
    pub partition: String,
    /// `CURRENT` before / after.
    pub generation_before: Option<u64>,
    /// `CURRENT` after.
    pub generation_after: Option<u64>,
    /// Rows read.
    pub rows: usize,
    /// Rows re-pointed (a dry run: that would be).
    pub repointed: usize,
    /// Rows pinning a purged analysis left as they are.
    pub refused: Vec<Refused>,
    /// Two re-pointed rows that would share a commit key — nothing written.
    pub collision: Option<String>,
    /// Why the commit's own collection failed.
    pub gc_error: Option<String>,
}

fn repoint_rows(
    rows: &mut [ScoreRow],
    market: &str,
    index: &RepointIndex,
    out: &mut ScorePartition,
) -> usize {
    out.rows = rows.len();
    let mut replaced = 0;
    for row in rows.iter_mut() {
        let reason = match repoint_score_text(&row.document, index) {
            Ok(None) => continue,
            Err(reason) => reason,
            Ok(Some(text)) => {
                match scores::score_row(text, market, row.source_path.clone(), row.written_at_ns) {
                    Ok(new_row)
                        if new_row.instrument_id == row.instrument_id
                            && new_row.formula_revision == row.formula_revision =>
                    {
                        *row = new_row;
                        replaced += 1;
                        continue;
                    }
                    _ => refusal::SCORE_ROW_REFUSED,
                }
            }
        };
        out.refused.push(Refused {
            partition: out.partition.clone(),
            instrument: row.instrument_id.clone(),
            analysis_id: row.analysis_id.clone().unwrap_or_default(),
            reason: reason.to_string(),
        });
    }
    out.repointed = replaced;
    replaced
}

/// Which score dataset a pass re-points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScoreDataset {
    /// `analysis_scores` (one row per instrument).
    Current,
    /// `analysis_scores_history` (every receipt).
    History,
}

impl ScoreDataset {
    fn spec(self) -> &'static DocSpec {
        match self {
            ScoreDataset::Current => &SCORES_SPEC,
            ScoreDataset::History => &SCORE_HISTORY_SPEC,
        }
    }

    /// The dataset's directory name.
    pub fn name(self) -> &'static str {
        self.spec().dataset
    }
}

/// One pass over the score buckets of `dataset`: with `commit`, each partition holding a pin of
/// a purged analysis is rewritten under its lock, its rows' original write clocks kept (no
/// receipt is added — the receipts are the same receipts, pointing at the purged documents).
/// A failed commit stops the pass (the error is the second value).
pub fn repoint_scores(
    request: &Request,
    dataset: ScoreDataset,
    index: &RepointIndex,
    commit: bool,
) -> Result<(Vec<ScorePartition>, Option<String>)> {
    let lake = request.lake.as_path();
    let spec = dataset.spec();
    let lineage = request.lineage();
    let mut out = Vec::new();
    for bucket in 0..DEEP_BUCKETS {
        let partition = deep_partition(&request.market, bucket);
        let Some(generation) = committed(lake, spec, &partition)? else {
            continue;
        };
        let mut part = ScorePartition {
            partition: partition.clone(),
            generation_before: Some(generation),
            generation_after: Some(generation),
            ..ScorePartition::default()
        };
        if index.is_empty() {
            out.push(part);
            continue;
        }
        let market = request.market.as_str();
        let result: Result<Option<docstore::AppendOutcome>> = match (commit, dataset) {
            (false, ScoreDataset::Current) => {
                let (_, mut rows) = docstore::read::<ScoreRow>(lake, spec, &partition)?;
                repoint_rows(&mut rows, market, index, &mut part);
                check_unique(&rows, &mut part);
                Ok(None)
            }
            (false, ScoreDataset::History) => {
                let (_, rows) = docstore::read::<HistoryRow>(lake, spec, &partition)?;
                let mut rows: Vec<ScoreRow> = rows.into_iter().map(|r| r.0).collect();
                repoint_rows(&mut rows, market, index, &mut part);
                let wrapped: Vec<HistoryRow> = rows.into_iter().map(HistoryRow).collect();
                check_unique(&wrapped, &mut part);
                Ok(None)
            }
            (true, ScoreDataset::Current) => docstore::rewrite::<ScoreRow>(
                lake,
                spec,
                &partition,
                request.now_ns,
                &lineage,
                |rows| {
                    let n = repoint_rows(rows, market, index, &mut part);
                    Ok(if check_unique(rows, &mut part) { n } else { 0 })
                },
            )
            .map(Some),
            (true, ScoreDataset::History) => docstore::rewrite::<HistoryRow>(
                lake,
                spec,
                &partition,
                request.now_ns,
                &lineage,
                |rows| {
                    let mut inner: Vec<ScoreRow> = rows.iter().map(|r| r.0.clone()).collect();
                    let n = repoint_rows(&mut inner, market, index, &mut part);
                    let wrapped: Vec<HistoryRow> = inner.into_iter().map(HistoryRow).collect();
                    if !check_unique(&wrapped, &mut part) || n == 0 {
                        return Ok(0);
                    }
                    *rows = wrapped;
                    Ok(n)
                },
            )
            .map(Some),
        };
        match result {
            Ok(Some(outcome)) => {
                part.generation_after = outcome.generation;
                part.gc_error = outcome.gc_error;
            }
            Ok(None) => {}
            Err(error) => {
                part.repointed = 0;
                out.push(part);
                return Ok((out, Some(format!("{}/{partition}: {error}", spec.dataset))));
            }
        }
        out.push(part);
    }
    Ok((out, None))
}

fn check_unique<R: DocRow>(rows: &[R], part: &mut ScorePartition) -> bool {
    let mut keys = HashSet::new();
    match rows
        .iter()
        .map(DocRow::key)
        .find(|key| !keys.insert(key.clone()))
    {
        Some(duplicate) => {
            part.collision = Some(duplicate);
            part.repointed = 0;
            false
        }
        None => true,
    }
}

// ── collecting the superseded generations ──────────────────────────────────

/// What `--mode gc` did to one analysis partition.
#[derive(Clone, Debug, Default)]
pub struct SweepPartition {
    /// The partition.
    pub partition: String,
    /// `CURRENT`.
    pub current: Option<u64>,
    /// Generations removed (a plan: that would be).
    pub collected: Vec<u64>,
    /// Generations superseded too recently (the reader window), kept.
    pub retained_in_grace: Vec<u64>,
    /// Kept for the price-basis lineage (never in this dataset).
    pub retained_lineage: Vec<u64>,
}

/// Collects (`apply`) or plans the collection of the superseded generations of every analysis
/// partition of the market ([`docstore::sweep`]).
pub fn sweep_deep(
    lake: &Path,
    market: &str,
    now_ns: i64,
    apply: bool,
) -> Result<Vec<SweepPartition>> {
    let mut out = Vec::new();
    for partition in deep_partitions(lake, market)? {
        let report = docstore::sweep(lake, &DEEP_SPEC, &partition, now_ns, apply)?;
        out.push(SweepPartition {
            partition,
            current: report.current,
            collected: report.collected,
            retained_in_grace: report.retained_in_grace,
            retained_lineage: report.retained_lineage,
        });
    }
    Ok(out)
}

// ── the command ─────────────────────────────────────────────────────────────

const USAGE: &str = "usage: stock-analysis purge-naver --market KR|US [--data-root <data>] [--lake-root <analysis lake>] \
     --stored-before <RFC3339|now-<N>d, N >= 21> [--ahead <N>h|<N>m|<N>s, at most 24h] [--mode dry-run|commit|gc] \
     [--json <receipt>] [--prior <receipt>]...";

struct Cli {
    market: String,
    lake: PathBuf,
    stored_before: Option<String>,
    ahead: Option<String>,
    mode: String,
    json: Option<PathBuf>,
    prior: Vec<PathBuf>,
}

fn parse_cli(args: &[String]) -> Option<Cli> {
    let mut data_root = PathBuf::from("data");
    let mut lake_root: Option<PathBuf> = None;
    let mut cli = Cli {
        market: String::new(),
        lake: PathBuf::new(),
        stored_before: None,
        mode: "dry-run".to_string(),
        ahead: None,
        json: None,
        prior: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next()?;
        match flag.as_str() {
            "--market" => cli.market = value.to_ascii_uppercase(),
            "--data-root" => data_root = PathBuf::from(value),
            "--lake-root" => lake_root = Some(PathBuf::from(value)),
            "--stored-before" => cli.stored_before = Some(value.clone()),
            "--mode" => {
                cli.mode =
                    matches!(value.as_str(), "dry-run" | "commit" | "gc").then(|| value.clone())?;
            }
            "--json" => cli.json = Some(PathBuf::from(value)),
            "--prior" => cli.prior.push(PathBuf::from(value)),
            "--ahead" => cli.ahead = Some(value.clone()),
            _ => return None,
        }
    }
    cli.lake = lake_root.unwrap_or_else(|| data_root.join(crate::ANALYSIS_LAKE));
    matches!(cli.market.as_str(), "KR" | "US").then_some(cli)
}

/// `<N>h`, `<N>m` or `<N>s` (a non-negative whole number), ns. The range is [`Request::check`]'s.
pub fn parse_ahead(text: &str) -> Option<i64> {
    let (number, scale) = [('h', 3_600 * NS), ('m', 60 * NS), ('s', NS)]
        .into_iter()
        .find_map(|(unit, scale)| text.strip_suffix(unit).map(|n| (n, scale)))?;
    let n: i64 = number.parse().ok().filter(|n| *n >= 0)?;
    n.checked_mul(scale)
}

/// `now-<N>d` or an RFC 3339 instant, UTC ns.
pub fn parse_stored_before(text: &str, now_ns: i64) -> Option<i64> {
    if let Some(days) = text
        .strip_prefix("now-")
        .and_then(|rest| rest.strip_suffix('d'))
    {
        let days: i64 = days.parse().ok()?;
        return now_ns.checked_sub(days.checked_mul(86_400 * NS)?);
    }
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()?
        .timestamp_nanos_opt()
}

fn log(message: &str) {
    println!("[stock-analysis] {message}");
}

/// A receipt read back: its pairs, its marker clock, status and mode.
struct Prior {
    entries: Vec<MapEntry>,
    at_ns: Option<i64>,
    status: String,
    mode: String,
}

fn read_prior(path: &Path, market: &str) -> std::result::Result<Option<Prior>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if value.get("schema").and_then(Value::as_str) != Some(RECEIPT_SCHEMA)
        || value.get("rule").and_then(Value::as_str) != Some(RULE)
        || value.get("market").and_then(Value::as_str) != Some(market)
    {
        return Err(format!(
            "{} is not a {RULE} receipt of {market}",
            path.display()
        ));
    }
    // This run's pairs and the ones it carried forward from the runs before it.
    let entries = [
        "/analysis_deep/map/entries",
        "/analysis_deep/map/prior_entries",
    ]
    .iter()
    .filter_map(|pointer| value.pointer(pointer).and_then(Value::as_array))
    .flatten()
    .filter_map(MapEntry::from_json)
    .collect();
    let at_ns = value
        .get("at")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt());
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Ok(Some(Prior {
        entries,
        at_ns,
        status: text("status"),
        mode: text("mode"),
    }))
}

/// Refuses to let a dry run or a gc report replace a commit's receipt (the record of the pairs).
fn guard_receipt(path: Option<&PathBuf>, market: &str) -> std::result::Result<(), (u8, String)> {
    let Some(path) = path else {
        return Ok(());
    };
    match read_prior(path, market) {
        Ok(Some(prior)) if prior.mode == "commit" => Err((
            1,
            format!(
                "{} is a commit receipt — give this mode another --json path",
                path.display()
            ),
        )),
        Ok(_) => Ok(()),
        Err(message) => Err((2, message)),
    }
}

/// `entries` without repeats of an (partition, old id) pair, first kept.
fn dedup_entries(entries: Vec<MapEntry>) -> Vec<MapEntry> {
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .filter(|e| seen.insert((e.partition.clone(), e.old_analysis_id.clone())))
        .collect()
}

/// Pairs of earlier receipts that the lake bears out: the new row is there with its hash and
/// the old one is gone. The rest name rows the earlier run did not reach.
fn valid_priors<'a>(priors: &'a [MapEntry], deep: &DeepReport) -> Vec<&'a MapEntry> {
    priors
        .iter()
        .filter(|e| is_bucket(&e.partition))
        .filter(|e| {
            deep.rows_after.get(&e.new_analysis_id)
                == Some(&(e.instrument.clone(), e.new_document_sha256.clone()))
                && !deep.rows_after.contains_key(&e.old_analysis_id)
        })
        .collect()
}

fn write_json(path: &Path, value: &Value) -> std::result::Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

fn range(values: impl Iterator<Item = i64>) -> Value {
    let mut values = values.peekable();
    if values.peek().is_none() {
        return Value::Null;
    }
    let (lo, hi) = values.fold((i64::MAX, i64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    json!([iso_utc(lo), iso_utc(hi)])
}

/// The generation directories `--mode gc` removes once the purge has committed: what is behind
/// `CURRENT` now (less what the commit's own collection already took), and the generation the
/// purge supersedes.
fn generations_to_remove(p: &DeepPartition, lake: &Path, committed: bool) -> Vec<String> {
    let mut gens: Vec<u64> = p
        .superseded
        .iter()
        .copied()
        .filter(|g| !p.collected.contains(g))
        .collect();
    let rewritten = if committed {
        p.generation_after != p.generation_before
    } else {
        p.purged > 0
    };
    if rewritten {
        gens.extend(p.generation_before);
    }
    gens.sort_unstable();
    gens.dedup();
    gens.iter()
        .map(|g| {
            lake.join(DEEP_SPEC.dataset)
                .join(&p.partition)
                .join(layout::generation_dir_name(*g))
                .display()
                .to_string()
        })
        .collect()
}

fn deep_json(report: &DeepReport, lake: &Path, committed: bool) -> Value {
    let (buckets, legacy) = report.before();
    let pit_ns = |e: &MapEntry| {
        chrono::DateTime::parse_from_rfc3339(&e.pit_cutoff.replace(' ', "T"))
            .ok()
            .and_then(|t| t.timestamp_nanos_opt())
    };
    // An instrument's current analysis is a bucket row (the first layout is read by nobody).
    let current: HashSet<&String> = report.current_after.values().collect();
    let is_current = |e: &MapEntry| is_bucket(&e.partition) && current.contains(&e.new_analysis_id);
    let partitions: Vec<Value> = report
        .partitions
        .iter()
        .map(|p| {
            json!({
                "partition": p.partition,
                "generation_before": p.generation_before,
                "generation_after": p.generation_after,
                "before": p.before.to_json(),
                "purged_rows": p.purged, "purged_items": p.purged_items,
                "purged_members": p.purged_members, "purged_activities": p.purged_activities,
                "refused": p.refused.iter().map(Refused::to_json).collect::<Vec<_>>(),
                "collision": p.collision,
                "superseded_on_disk": p.superseded,
                "collected_by_commit": p.collected,
                "gc_error": p.gc_error,
                "generations_to_remove": generations_to_remove(p, lake, committed),
            })
        })
        .collect();
    json!({
        "before": {"buckets": buckets.to_json(), "first_layout": legacy.to_json()},
        "purged_rows": report.partitions.iter().map(|p| p.purged).sum::<usize>(),
        "purged_items": report.partitions.iter().map(|p| p.purged_items).sum::<usize>(),
        "purged_members": report.partitions.iter().map(|p| p.purged_members).sum::<usize>(),
        "purged_activities": report.partitions.iter().map(|p| p.purged_activities).sum::<usize>(),
        "stored_at_range": {
            "stored_at": range(report.entries.iter().map(|e| e.stored_at_ns)),
            "pit_cutoff": range(report.entries.iter().filter_map(pit_ns)),
        },
        "partitions": partitions,
        "stage1_layer": {
            "key": report.stage1_key,
            "error": report.stage1_error,
            "laid_pairs": report.entries.iter().filter(|e| e.new_laid_sha256.is_some()).count(),
        },
        "map": {
            "entries_count": report.entries.len(),
            "bucket_entries": report.entries.iter().filter(|e| is_bucket(&e.partition)).count(),
            "current_analyses": report.entries.iter().filter(|e| is_current(e)).count(),
            "entries": report.entries.iter().map(|e| e.to_json(is_current(e))).collect::<Vec<_>>(),
        },
        "error": report.error,
    })
}

fn scores_json(parts: &[ScorePartition], error: Option<&str>) -> Value {
    json!({
        "rows": parts.iter().map(|p| p.rows).sum::<usize>(),
        "repointed": parts.iter().map(|p| p.repointed).sum::<usize>(),
        "refused": parts.iter().flat_map(|p| &p.refused).map(Refused::to_json).collect::<Vec<_>>(),
        "partitions": parts.iter().filter(|p| p.repointed > 0 || !p.refused.is_empty() || p.collision.is_some()).map(|p| json!({
            "partition": p.partition, "generation_before": p.generation_before,
            "generation_after": p.generation_after, "rows": p.rows, "repointed": p.repointed,
            "refused": p.refused.len(), "collision": p.collision, "gc_error": p.gc_error,
        })).collect::<Vec<_>>(),
        "error": error,
    })
}

fn log_deep(report: &DeepReport, label: &str) {
    let (buckets, legacy) = report.before();
    log(&format!(
        "{label}: buckets rows={} with_any={} items={} evidence_ids={} activities={} \
         in_scope={} (items {} · evidence_ids {} · activities {}) · first layout rows={} in_scope={}",
        buckets.rows,
        buckets.rows_with_any,
        buckets.items,
        buckets.members,
        buckets.rows_with_activity,
        buckets.in_scope_rows,
        buckets.in_scope_items,
        buckets.in_scope_members,
        buckets.in_scope_activities,
        legacy.rows,
        legacy.in_scope_rows
    ));
    for p in &report.partitions {
        if p.purged > 0 || !p.refused.is_empty() || p.collision.is_some() {
            log(&format!(
                "  {} gen {:?}->{:?} purged={} items={} evidence_ids={} activities={} refused={} \
                 collision={:?} superseded={:?}",
                p.partition,
                p.generation_before,
                p.generation_after,
                p.purged,
                p.purged_items,
                p.purged_members,
                p.purged_activities,
                p.refused.len(),
                p.collision,
                p.superseded
            ));
        }
    }
    for r in report.refused() {
        log(&format!(
            "  refused {} {} {} {}",
            r.partition, r.instrument, r.analysis_id, r.reason
        ));
    }
}

/// `stock-analysis purge-naver …` (the arguments after the subcommand). Exit 0 = done, 1 =
/// usage, 2 = an input could not be read or the scope is inside the window, 3 = a lake commit
/// failed (the receipt says how far it got — run again), 4 = done but something in scope was
/// refused or is still inside the reader window (listed).
pub fn cli(args: &[String], now_ns: i64) -> u8 {
    let Some(cli) = parse_cli(args) else {
        eprintln!("{USAGE}");
        return 1;
    };
    match run(&cli, now_ns) {
        Ok(code) => code,
        Err((code, message)) => {
            eprintln!("[stock-analysis] FAILED — {message}");
            code
        }
    }
}

fn run(cli: &Cli, now_ns: i64) -> std::result::Result<u8, (u8, String)> {
    let started = std::time::Instant::now();
    if cli.mode == "gc" {
        return run_gc(cli, now_ns);
    }
    let Some(stored_before) = cli.stored_before.as_deref() else {
        return Err((1, format!("--stored-before is required\n{USAGE}")));
    };
    // A periodic run moves its clock `ahead`: `now-21d` is read against now + ahead, and the
    // window guard allows that much more and no further (`Request::check`).
    let ahead_ns = match cli.ahead.as_deref() {
        None => 0,
        Some(text) => parse_ahead(text)
            .ok_or_else(|| (1, format!("--ahead {text:?} is not <N>h, <N>m or <N>s")))?,
    };
    let Some(stored_before_ns) =
        parse_stored_before(stored_before, now_ns.saturating_add(ahead_ns))
    else {
        return Err((
            1,
            format!("--stored-before {stored_before:?} is not RFC 3339 or now-<N>d"),
        ));
    };
    let commit = cli.mode == "commit";
    if commit && cli.json.is_none() {
        return Err((1, "--mode commit requires --json <receipt>".into()));
    }
    if !commit {
        guard_receipt(cli.json.as_ref(), &cli.market)?;
    }
    // Earlier receipts: their pairs, and — a run cut short — its marker clock, so the rows it
    // did not reach are purged exactly as the ones it did.
    let mut priors: Vec<MapEntry> = Vec::new();
    let mut resume_at: Option<i64> = None;
    for path in cli.json.iter().chain(&cli.prior) {
        match read_prior(path, &cli.market) {
            Ok(Some(prior)) => {
                if Some(path) == cli.json.as_ref()
                    && matches!(prior.status.as_str(), "planned" | "partial")
                {
                    resume_at = prior.at_ns;
                }
                priors.extend(prior.entries);
            }
            Ok(None) if Some(path) == cli.json.as_ref() => {}
            Ok(None) => return Err((2, format!("--prior {} does not exist", path.display()))),
            Err(message) => return Err((2, message)),
        }
    }
    let priors = dedup_entries(priors);
    let request = Request {
        lake: cli.lake.clone(),
        market: cli.market.clone(),
        stored_before_ns,
        at_ns: resume_at.unwrap_or(now_ns - now_ns.rem_euclid(NS)),
        now_ns,
        ahead_ns,
    };
    request.check().map_err(|e| (2, e.to_string()))?;
    let status = if commit { "planned" } else { "dry_run" };
    let mut receipt = json!({
        "schema": RECEIPT_SCHEMA, "rule": RULE, "source": SOURCE, "market": request.market,
        "mode": cli.mode, "status": status,
        "lake": request.lake.display().to_string(),
        "stored_before": iso_utc(request.stored_before_ns),
        "ahead": cli.ahead, "ahead_s": request.ahead_ns / NS,
        "latest_cut_allowed": iso_utc(request.latest_cut_ns()),
        "stored_at_clock": "min(pit_cutoff, written_at = source_mtime_ns or imported_at_ns)",
        "at": iso_utc(request.at_ns), "started_at": iso_utc(now_ns),
        "resumed": resume_at.is_some(), "prior_entries": priors.len(),
    });
    log(&format!(
        "purge-naver {} mode={} stored_before={} ahead={}s at={} lake={}",
        request.market,
        cli.mode,
        iso_utc(request.stored_before_ns),
        request.ahead_ns / NS,
        iso_utc(request.at_ns),
        request.lake.display()
    ));
    let plan = purge_deep(&request, false).map_err(|e| (2, format!("analysis_deep: {e}")))?;
    log_deep(&plan, "plan");
    receipt["analysis_deep"] = deep_json(&plan, &request.lake, false);
    let mut code = 0u8;
    if !plan.refused().is_empty() || plan.partitions.iter().any(|p| p.collision.is_some()) {
        code = 4;
    }
    if !commit {
        let pairs: Vec<&MapEntry> = plan
            .entries
            .iter()
            .chain(valid_priors(&priors, &plan))
            .collect();
        let index = RepointIndex::new(pairs);
        for dataset in [ScoreDataset::Current, ScoreDataset::History] {
            let (parts, error) = repoint_scores(&request, dataset, &index, false)
                .map_err(|e| (2, format!("{}: {e}", dataset.name())))?;
            log(&format!(
                "plan {}: rows={} to_repoint={} refused={}",
                dataset.name(),
                parts.iter().map(|p| p.rows).sum::<usize>(),
                parts.iter().map(|p| p.repointed).sum::<usize>(),
                parts.iter().map(|p| p.refused.len()).sum::<usize>()
            ));
            if parts
                .iter()
                .any(|p| !p.refused.is_empty() || p.collision.is_some())
            {
                code = 4;
            }
            receipt[dataset.name()] = scores_json(&parts, error.as_deref());
        }
        receipt["finished_at"] = json!(iso_utc(wall_now_ns()));
        emit(cli, &receipt)?;
        log(&format!(
            "  done ({:.2}s, nothing written)",
            started.elapsed().as_secs_f64()
        ));
        return Ok(code);
    }
    // Nothing to purge and no pin left to re-point (a daily run on a quiet day): nothing is
    // written — no commit, no receipt — and the zero counts are the log. A run cut short
    // (`resumed`) still closes its receipt below.
    if plan.entries.is_empty() && resume_at.is_none() {
        let index = RepointIndex::new(valid_priors(&priors, &plan));
        let mut pending = 0;
        for dataset in [ScoreDataset::Current, ScoreDataset::History] {
            let (parts, _) = repoint_scores(&request, dataset, &index, false)
                .map_err(|e| (2, format!("{}: {e}", dataset.name())))?;
            pending += parts
                .iter()
                .map(|p| p.repointed + p.refused.len() + usize::from(p.collision.is_some()))
                .sum::<usize>();
        }
        if pending == 0 {
            log(&format!(
                "nothing to do: rows to purge 0 (news items, evidence ids, news_activity), score \
                 pins to re-point 0, refused {} — nothing written ({:.2}s)",
                plan.refused().len(),
                started.elapsed().as_secs_f64()
            ));
            return Ok(code);
        }
    }
    // The planned pairs first: a run cut short is finished from this receipt.
    let json_path = cli.json.as_ref().expect("checked above");
    carry_priors(&mut receipt, &priors, &plan);
    write_json(json_path, &receipt).map_err(|e| (2, e))?;
    let deep = purge_deep(&request, true).map_err(|e| (2, format!("analysis_deep: {e}")))?;
    log_deep(&deep, "commit");
    receipt["analysis_deep"] = deep_json(&deep, &request.lake, true);
    carry_priors(&mut receipt, &priors, &deep);
    if let Some(error) = &deep.error {
        receipt["status"] = json!("partial");
        write_json(json_path, &receipt).map_err(|e| (2, e))?;
        return Err((
            3,
            format!("analysis_deep commit failed — {error} (run the same command again)"),
        ));
    }
    let pairs: Vec<&MapEntry> = deep
        .entries
        .iter()
        .chain(valid_priors(&priors, &deep))
        .collect();
    let index = RepointIndex::new(pairs);
    for dataset in [ScoreDataset::Current, ScoreDataset::History] {
        let (parts, error) = repoint_scores(&request, dataset, &index, true)
            .map_err(|e| (2, format!("{}: {e}", dataset.name())))?;
        log(&format!(
            "commit {}: rows={} repointed={} refused={} error={:?}",
            dataset.name(),
            parts.iter().map(|p| p.rows).sum::<usize>(),
            parts.iter().map(|p| p.repointed).sum::<usize>(),
            parts.iter().map(|p| p.refused.len()).sum::<usize>(),
            error
        ));
        if parts
            .iter()
            .any(|p| !p.refused.is_empty() || p.collision.is_some())
        {
            code = 4;
        }
        receipt[dataset.name()] = scores_json(&parts, error.as_deref());
        if let Some(error) = error {
            receipt["status"] = json!("partial");
            write_json(json_path, &receipt).map_err(|e| (2, e))?;
            return Err((3, format!("{error} (run the same command again)")));
        }
    }
    // Measured again from the lake: what is left in scope is what was refused.
    let after =
        purge_deep(&request, false).map_err(|e| (2, format!("analysis_deep re-read: {e}")))?;
    let (buckets, legacy) = after.before();
    receipt["analysis_deep"]["after"] =
        json!({"buckets": buckets.to_json(), "first_layout": legacy.to_json()});
    log(&format!(
        "after: buckets in_scope={} (items {} · evidence_ids {} · activities {}) · \
         first layout in_scope={}",
        buckets.in_scope_rows,
        buckets.in_scope_items,
        buckets.in_scope_members,
        buckets.in_scope_activities,
        legacy.in_scope_rows
    ));
    receipt["status"] = json!("committed");
    receipt["next"] = json!(format!(
        "--mode gc at or after {} removes the superseded generations (reader window {} s after the commit)",
        iso_utc(wall_now_ns() + docstore_reader_window_ns()),
        docstore_reader_window_ns() / NS
    ));
    receipt["finished_at"] = json!(iso_utc(wall_now_ns()));
    write_json(json_path, &receipt).map_err(|e| (2, e))?;
    log(&format!(
        "  receipt {} ({:.2}s)",
        json_path.display(),
        started.elapsed().as_secs_f64()
    ));
    Ok(code)
}

fn docstore_reader_window_ns() -> i64 {
    stock_lake::compaction::DEFAULT_MIN_GRACE_NS
}

/// The pairs of earlier receipts this run did not make again, kept in its receipt (the receipt
/// at a path is replaced, the record of what earlier runs re-pointed is not lost with it).
fn carry_priors(receipt: &mut Value, priors: &[MapEntry], report: &DeepReport) {
    let made: HashSet<(&str, &str)> = report
        .entries
        .iter()
        .map(|e| (e.partition.as_str(), e.old_analysis_id.as_str()))
        .collect();
    let current: HashSet<&String> = report.current_after.values().collect();
    let carried: Vec<Value> = priors
        .iter()
        .filter(|e| !made.contains(&(e.partition.as_str(), e.old_analysis_id.as_str())))
        .map(|e| e.to_json(is_bucket(&e.partition) && current.contains(&e.new_analysis_id)))
        .collect();
    receipt["analysis_deep"]["map"]["prior_entries"] = Value::Array(carried);
}

fn emit(cli: &Cli, receipt: &Value) -> std::result::Result<(), (u8, String)> {
    match &cli.json {
        Some(path) => write_json(path, receipt).map_err(|e| (2, e)),
        None => {
            println!(
                "{}",
                serde_json::to_string_pretty(receipt).map_err(|e| (2, e.to_string()))?
            );
            Ok(())
        }
    }
}

fn run_gc(cli: &Cli, now_ns: i64) -> std::result::Result<u8, (u8, String)> {
    guard_receipt(cli.json.as_ref(), &cli.market)?;
    let parts = sweep_deep(&cli.lake, &cli.market, now_ns, true)
        .map_err(|e| (3, format!("analysis_deep gc: {e}")))?;
    let waiting: Vec<&SweepPartition> = parts
        .iter()
        .filter(|p| !p.retained_in_grace.is_empty())
        .collect();
    for p in &parts {
        if !p.collected.is_empty() || !p.retained_in_grace.is_empty() {
            log(&format!(
                "gc {} current={:?} collected={:?} superseded_too_recently={:?}",
                p.partition, p.current, p.collected, p.retained_in_grace
            ));
        }
    }
    log(&format!(
        "gc {}: partitions={} collected={} waiting={}",
        cli.market,
        parts.len(),
        parts.iter().map(|p| p.collected.len()).sum::<usize>(),
        waiting.len()
    ));
    let receipt = json!({
        "schema": RECEIPT_SCHEMA, "rule": RULE, "market": cli.market, "mode": "gc",
        "lake": cli.lake.display().to_string(), "at": iso_utc(now_ns),
        "reader_window_s": docstore_reader_window_ns() / NS,
        "partitions": parts.iter().map(|p| json!({
            "partition": p.partition, "current": p.current, "collected": p.collected,
            "superseded_too_recently": p.retained_in_grace, "retained_lineage": p.retained_lineage,
        })).collect::<Vec<_>>(),
    });
    emit(cli, &receipt)?;
    Ok(if waiting.is_empty() { 0 } else { 4 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_before_reads_now_minus_days_and_rfc3339() {
        let now = 1_792_000_000 * NS;
        assert_eq!(
            parse_stored_before("now-21d", now),
            Some(now - RETENTION_NS)
        );
        assert_eq!(
            parse_stored_before("2026-09-27T00:00:00+09:00", now),
            Some(1_790_434_800 * NS)
        );
        assert_eq!(parse_stored_before("2026-09-27", now), None);
        assert_eq!(parse_stored_before("now-x", now), None);
    }

    #[test]
    fn tokens_are_whole_quoted_values_only() {
        let entry = MapEntry {
            instrument: "X".into(),
            partition: "market=KR/bucket=00".into(),
            old_analysis_id: format!("analysis_{}", "a".repeat(24)),
            new_analysis_id: format!("analysis_{}", "b".repeat(24)),
            old_document_sha256: "c".repeat(64),
            new_document_sha256: "d".repeat(64),
            pit_cutoff: String::new(),
            stored_at_ns: 0,
            items: 1,
            members: 0,
            activity: None,
            old_laid_id: None,
            new_laid_id: None,
            old_laid_sha256: Some("1".repeat(64)),
            new_laid_sha256: Some("2".repeat(64)),
        };
        let index = RepointIndex::new([&entry]);
        let old_id = &entry.old_analysis_id;
        let text = format!(
            "{{\"analysis\": {{\"analysis_id\": \"{old_id}\", \"file_sha256\": \"{}\"}}, \"x\": \"{old_id}\"}}",
            "c".repeat(64)
        );
        let out = repoint_score_text(&text, &index).unwrap().unwrap();
        assert_eq!(out.matches(&entry.new_analysis_id).count(), 2);
        assert!(out.contains(&"d".repeat(64)) && !out.contains(old_id.as_str()));
        // Embedded in a longer string: refused, not half-replaced.
        let embedded = format!("{{\"note\": \"from {old_id}\", \"a\": \"{old_id}\"}}");
        assert_eq!(
            repoint_score_text(&embedded, &index),
            Err(refusal::REPOINT_VERIFY_FAILED)
        );
        // The purged analysis pinned with another document hash: refused.
        let other = format!(
            "{{\"analysis\": {{\"analysis_id\": \"{old_id}\", \"file_sha256\": \"{}\"}}}}",
            "e".repeat(64)
        );
        assert_eq!(
            repoint_score_text(&other, &index),
            Err(refusal::FILE_SHA_DIFFERS)
        );
        assert_eq!(repoint_score_text("{\"a\": 1}", &index), Ok(None));
        // A laid id over another stage-1 row keeps its stage part; the laid digest is re-pointed.
        let laid = format!(
            "{{\"analysis\": {{\"analysis_id\": \"{old_id}+universe:2026-10-17\", \"file_sha256\": \"{}\", \"document_sha256\": \"{}\"}}}}",
            "c".repeat(64),
            "1".repeat(64)
        );
        let out = repoint_score_text(&laid, &index).unwrap().unwrap();
        assert!(out.contains(&format!(
            "\"{}+universe:2026-10-17\"",
            entry.new_analysis_id
        )));
        assert!(out.contains(&"2".repeat(64)) && !out.contains(old_id.as_str()));
    }
}

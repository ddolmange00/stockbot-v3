//! The §14 envelope every `GET /api/v1/*` answers with.
//!
//! ```json
//! { "schema": "ui.safety.v1", "snapshot_id": "<16 hex>", "generated_at": "<RFC3339 UTC>",
//!   "source": { "kind": "LEGACY_IMPORT", "files": [ { "name", "path", "mtime", "status", "blank_reason" } ] },
//!   "data": { } }
//! ```
//!
//! `snapshot_id` ([`content_id`]) is the first 16 hex digits of the SHA-256 of
//! the canonical JSON — object keys sorted by code point at every depth, no
//! whitespace, `serde_json` number rendering — of `{"data": …, "files": […]}`,
//! where each file entry keeps `name`, `path`, `status` and `blank_reason`
//! and drops `mtime` (a rewrite with the same content is not a new snapshot;
//! a source turning `STALE` is). The HTTP `ETag` is that id as a weak
//! validator, `W/"<id>"`: the id covers content, not `generated_at`.
//!
//! A body over [`COMPRESS_MIN_BYTES`] is compressed once when it is built —
//! brotli and gzip, through the `brotli`/`flate2` crates already in the
//! dependency tree — and the handler picks the variant `Accept-Encoding` asks for.
//!
//! No envelope is larger than [`MAX_BODY_BYTES`] (§15: one response ≤ 1 MB,
//! uncompressed): a larger `data` has its lists cut in proportion, none emptied ([`fit`]), and
//! the `snapshot_id` is the hash of what is served.

use std::io::Write as _;

use axum::body::Bytes;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::legacy_import::{FileState, SourceStatus, py::rfc3339_micros};

/// `source.kind` for every read model served from the legacy importer.
pub const SOURCE_KIND: &str = "LEGACY_IMPORT";

/// §14: bodies larger than this are served compressed when the client accepts it.
pub const COMPRESS_MIN_BYTES: usize = 1024;

/// §15: the largest envelope (identity encoding) one response carries.
pub const MAX_BODY_BYTES: usize = 1 << 20;

/// Bytes of rows one page of a paged list carries (the setups screen, the screener's 꿀종목
/// rows — 2026-10-26: [`fit`] cut them to what one envelope holds and the rest never reached the
/// desk): the cap less room for the rest of the data and the envelope around it.
pub const PAGE_BUDGET: usize = MAX_BODY_BYTES - 256 * 1024;

/// The rows `[start, end)` of the page at `offset`: whole rows in order, at least one when any is
/// left, under `budget` bytes of compact JSON.
pub fn page_span(rows: &[Value], offset: usize, budget: usize) -> (usize, usize) {
    let start = offset.min(rows.len());
    let (mut end, mut used) = (start, 0usize);
    while end < rows.len() {
        let size = rows[end].to_string().len() + 1;
        if end > start && used + size > budget {
            break;
        }
        used += size;
        end += 1;
    }
    (start, end)
}

/// The `page` block of the rows `[start, end)` of `total`: the next page's offset (null with its
/// reason on the last) and the `snapshot` a follow-up request names to page the same rows.
pub fn page_block(start: usize, end: usize, total: usize, snapshot: &str) -> Value {
    let mut page = serde_json::json!({
        "offset": start,
        "count": end - start,
        "total": total,
        "next_offset": (end < total).then_some(end),
        "snapshot": snapshot,
    });
    super::blank::reason_nulls(&mut page, |_key: &str| {
        super::blank::not_applicable("마지막 쪽 — 이 목록의 행을 다 보냄")
    });
    page
}

/// Brotli quality of a published snapshot (compressed once, served many
/// times). Measured on the real 659 KB dictionary: quality 10 is 0.9 % larger
/// than 11 at less than half the time (336 vs 780 ms) and 20 vs 32 MB peak.
const BROTLI_QUALITY_PUBLISHED: u32 = 10;
/// Brotli quality of a per-request body (search, health): 0.3 ms and under
/// 1 MB for a 6 KB body, where qualities 5–9 allocate a ~20 MB hash table.
const BROTLI_QUALITY_DYNAMIC: u32 = 4;
/// Brotli window (log2) bounds: the format's minimum and its default.
const BROTLI_LGWIN_MIN: u32 = 10;
const BROTLI_LGWIN_MAX: u32 = 22;

/// The smallest brotli window that holds `len` bytes (a window is
/// `2^lgwin - 16` bytes), within [`BROTLI_LGWIN_MIN`]..=[`BROTLI_LGWIN_MAX`].
/// The quality 10/11 encoder allocates and clears a match tree of 8 bytes per
/// window byte, so the default 4 MiB window costs 32 MiB for every snapshot,
/// however small; a window sized to the body compresses it the same.
fn brotli_lgwin(len: usize) -> u32 {
    let needed = len.saturating_add(16).next_power_of_two().trailing_zeros();
    needed.clamp(BROTLI_LGWIN_MIN, BROTLI_LGWIN_MAX)
}

/// One `source.files[]` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFile {
    /// Source name.
    pub name: &'static str,
    /// Repository-relative path of the file (or directory) actually read —
    /// today's partition, the latest candidate file.
    pub path: String,
    /// Modification time of the imported version, RFC 3339 UTC.
    pub mtime: Option<String>,
    /// `OK|MISSING|UNREADABLE|STALE`.
    pub status: SourceStatus,
    /// Why it is not `OK` (or what `MISSING` means for this file).
    pub blank_reason: Option<String>,
}

impl SourceFile {
    /// The entry for `state`, with `status`/`blank_reason` optionally
    /// overridden by a projection rule (a `STALE` verdict, a schema refusal)
    /// and `missing` explaining what an absent file means.
    pub fn of(
        state: &FileState,
        overrule: Option<(SourceStatus, String)>,
        missing: &str,
    ) -> SourceFile {
        let (status, blank_reason) = match overrule {
            Some((status, reason)) => (status, Some(reason)),
            None => match state.status {
                SourceStatus::Missing => (SourceStatus::Missing, Some(missing.to_string())),
                status => (status, state.reason.clone()),
            },
        };
        SourceFile {
            name: state.source.name(),
            path: state.path.clone(),
            mtime: state
                .meta
                .and_then(|meta| meta.modified_us)
                .and_then(rfc3339_micros),
            status,
            blank_reason,
        }
    }

    /// The entry as JSON (`source.files[]` and the health model's rows).
    pub fn to_value(&self) -> Value {
        let mut value = serde_json::json!({
            "name": self.name,
            "path": self.path,
            "mtime": self.mtime,
            "status": self.status.code(),
            "blank_reason": self.blank_reason,
        });
        // SB-52: a source read whole without a modification time is one the surface does not
        // time (a database, a directory of partitions, a derived source); a source not read
        // says why in `blank_reason`. Not part of the content hash (`hashed`), like `mtime`.
        if self.mtime.is_none() && self.blank_reason.is_none() {
            value["mtime_blank_reason"] = super::blank::not_applicable(
                "이 원천 항목은 수정 시각을 싣지 않음 — 데이터베이스·파티션 디렉터리·계산 원천처럼 표면이 시각을 따로 기록하지 않는 원천",
            );
        }
        value
    }

    /// The entry as the content hash sees it: everything but `mtime`.
    fn hashed(&self) -> Value {
        serde_json::json!({
            "name": self.name,
            "path": self.path,
            "status": self.status.code(),
            "blank_reason": self.blank_reason,
        })
    }
}

/// Appends `text` as a JSON string (the escapes `serde_json` writes): the runs between two bytes
/// to escape are copied whole (2026-11-03: a char at a time was most of `publish` serializing every
/// built model each tick). Every byte to escape is ASCII, so a run never splits a character.
fn push_json_string(text: &str, out: &mut String) {
    use std::fmt::Write as _;
    out.push('"');
    let mut run = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escaped = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0x00..=0x1f => "",
            _ => continue,
        };
        out.push_str(&text[run..at]);
        if escaped.is_empty() {
            // Writing into a String cannot fail.
            let _ = write!(out, "\\u{byte:04x}");
        } else {
            out.push_str(escaped);
        }
        run = at + 1;
    }
    out.push_str(&text[run..]);
    out.push('"');
}

fn push_canonical(value: &Value, out: &mut String) {
    use std::fmt::Write as _;
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        // `Number`'s own rendering (what `to_string` gives), without a String per number.
        Value::Number(number) => {
            let _ = write!(out, "{number}");
        }
        Value::String(text) => push_json_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                push_canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            // Sorted explicitly: the map's own iteration order depends on a
            // workspace-wide `serde_json` feature and is not part of the hash. A map already
            // iterating in key order (a `BTreeMap`) is written as it iterates.
            if map.keys().zip(map.keys().skip(1)).all(|(a, b)| a < b) {
                push_object(map.iter(), out);
            } else {
                let mut entries: Vec<(&String, &Value)> = map.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                push_object(entries.into_iter(), out);
            }
        }
    }
}

/// An object of `entries`, in their order.
fn push_object<'a>(entries: impl Iterator<Item = (&'a String, &'a Value)>, out: &mut String) {
    out.push('{');
    for (index, (key, item)) in entries.enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_json_string(key, out);
        out.push(':');
        push_canonical(item, out);
    }
    out.push('}');
}

/// Canonical JSON of `value` (sorted keys, no whitespace).
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    push_canonical(value, &mut out);
    out
}

/// The length of `text` as [`push_json_string`] writes it.
fn json_string_len(text: &str) -> usize {
    2 + text
        .chars()
        .map(|ch| match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{08}' | '\u{0c}' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        })
        .sum::<usize>()
}

/// A list [`fit`] can cut: the JSON pointer of the object holding it, its
/// key, and the canonical size of each element.
struct Cuttable {
    parent: String,
    key: String,
    items: Vec<usize>,
}

impl Cuttable {
    /// The canonical size of the list's first `n` elements (`n ≥ 1`), brackets and commas included.
    fn prefix_bytes(&self, n: usize) -> usize {
        2 + n.saturating_sub(1) + self.items[..n].iter().sum::<usize>()
    }

    /// What [`mark_cut`] adds to the parent once (`,"<key>_total_count":<len>,"<key>_truncated":true`).
    fn mark_bytes(&self) -> usize {
        let key = json_string_len(&self.key);
        // `_total_count` / `_truncated` lengthen the key by 12 / 10; a count of up to 20 digits.
        (1 + key + 12 + 1 + 20) + (1 + key + 10 + 1 + 4)
    }
}

/// The canonical size of `value`; every non-empty list held by an object key
/// outside any list (`in_list` false) goes into `lists` — a list inside the rows
/// of another list is part of its row, not cut on its own unless `nested` (the
/// last resort of [`fit`], when the outer lists alone cannot make it fit).
fn measure(
    value: &Value,
    pointer: &mut String,
    in_list: bool,
    nested: bool,
    lists: &mut Vec<Cuttable>,
) -> usize {
    match value {
        Value::Null | Value::Bool(true) => 4,
        Value::Bool(false) => 5,
        Value::Number(number) => number.to_string().len(),
        Value::String(text) => json_string_len(text),
        Value::Array(items) => {
            let mut size = 2 + items.len().saturating_sub(1);
            for (index, item) in items.iter().enumerate() {
                let mark = pointer.len();
                pointer.push('/');
                pointer.push_str(&index.to_string());
                size += measure(item, pointer, true, nested, lists);
                pointer.truncate(mark);
            }
            size
        }
        Value::Object(map) => {
            let mut size = 2 + map.len().saturating_sub(1);
            for (key, item) in map {
                let mark = pointer.len();
                pointer.push('/');
                pointer.push_str(&key.replace('~', "~0").replace('/', "~1"));
                let item_size = match item {
                    Value::Array(list) if (!in_list || nested) && !list.is_empty() => {
                        let mut sizes = Vec::with_capacity(list.len());
                        for (index, element) in list.iter().enumerate() {
                            let inner = pointer.len();
                            pointer.push('/');
                            pointer.push_str(&index.to_string());
                            sizes.push(measure(element, pointer, true, nested, lists));
                            pointer.truncate(inner);
                        }
                        let cut = Cuttable {
                            parent: pointer[..mark].to_string(),
                            key: key.clone(),
                            items: sizes,
                        };
                        let bytes = cut.prefix_bytes(cut.items.len());
                        // At any depth: the account's lots live under `pnl` · `risk_budget` ·
                        // `valuation` too (2026-11-01 KR `runtime/auto` served 8 of 13 there).
                        if !KEPT_WHOLE.contains(&key.as_str()) {
                            lists.push(cut);
                        }
                        bytes
                    }
                    _ => measure(item, pointer, in_list, nested, lists),
                };
                pointer.truncate(mark);
                size += json_string_len(key) + 1 + item_size;
            }
            size
        }
    }
}

/// Lists [`fit`] never cuts, at any depth of a model.
///
/// - The account's open lots. On 2026-10-23 the KR `runtime/auto` model (848 waiting rows) was
///   cut in proportion and served `positions` 7 → 3 — the desk's 진행 단계 said 보유 3 while six
///   were held. The guard then held only at the top: on 2026-11-01 the same model still served
///   `pnl.holdings` · `risk_budget.by_position` · `valuation.holding_rows` 8 of 13 (KR) and
///   3 of 17 (US).
/// - Dictionaries other parts of a model point into by index (`rows[i][field]`,
///   `clusters[i].fields`, `sectors[i].cluster`, `why` → `reasons`, column and window orders).
///   On 2026-11-01 the KR sector graph (`ui.sector_graph.v1`) was cut to 19 of 26 `fields` while
///   its clusters still named field 19 — the desk refused the whole map as "형식 불일치" — and
///   the US graph served 43 of 202 fields and 3 of 12 sectors. Cutting a dictionary breaks
///   every reference into it; only the lists that point into it may shrink.
const KEPT_WHOLE: [&str; 12] = [
    "positions",
    "holdings",
    "holding_rows",
    "by_position",
    "fields",
    "clusters",
    "sectors",
    "columns",
    "reasons",
    "row_windows",
    "windows",
    "edge_kinds",
];

/// Lists smaller than this are left whole by [`fit`] while larger ones can still be cut.
const FIT_MIN_LIST_BYTES: usize = 1024;

/// Cuts the lists of `data` from their end until its canonical JSON is at
/// most `budget` bytes (§15: a response over 1 MB has its lists cut, with
/// `total_count`·`truncated`): the object holding a cut list gets
/// `<key>_total_count` (the length before any cut) and `<key>_truncated:
/// true`. Returns whether it fits (`false` when every list is down to its
/// first element and it still does not).
///
/// Every list is cut in proportion to its size — each keeps the same share of
/// its bytes, its first rows (each list's own order is its priority) — and no
/// non-empty list is ever emptied: on 2026-10-22 the old rule cut the single
/// largest list by the whole excess, and the US `lists` model served
/// `candidate.items` 921 → 0 while its count still said 921.
pub fn fit(data: &mut Value, budget: usize) -> bool {
    fit_pass(data, budget, false) || fit_pass(data, budget, true)
}

/// One [`fit`] over the outer lists, or every list (`nested`).
fn fit_pass(data: &mut Value, budget: usize, nested: bool) -> bool {
    // Row sizes differ within a list, and the first rows a list keeps are a floor: a few
    // passes settle it; each pass only shortens lists, so this ends.
    for _ in 0..16 {
        let mut lists = Vec::new();
        let size = measure(data, &mut String::new(), false, nested, &mut lists);
        if size <= budget {
            return true;
        }
        // What can go: every element past each list's first — of the lists of at least
        // `FIT_MIN_LIST_BYTES` (a three-element list is not what makes a body large), or of
        // every list when only small ones are left.
        let large: Vec<&Cuttable> = lists
            .iter()
            .filter(|cut| {
                cut.items.len() > 1 && cut.prefix_bytes(cut.items.len()) >= FIT_MIN_LIST_BYTES
            })
            .collect();
        let reducible: Vec<&Cuttable> = if large.is_empty() {
            lists.iter().filter(|cut| cut.items.len() > 1).collect()
        } else {
            large
        };
        let spare: usize = reducible
            .iter()
            .map(|cut| cut.prefix_bytes(cut.items.len()) - cut.prefix_bytes(1))
            .sum();
        if spare == 0 {
            return false;
        }
        let marks: usize = reducible.iter().map(|cut| cut.mark_bytes()).sum();
        let excess = size - budget + marks;
        // The share of its cuttable bytes every list keeps.
        let share = 1.0 - (excess as f64 / spare as f64).min(1.0);
        let mut cuts: Vec<(String, String, usize, usize)> = Vec::new();
        for cut in reducible {
            let len = cut.items.len();
            let floor = cut.prefix_bytes(1);
            let target = floor + ((cut.prefix_bytes(len) - floor) as f64 * share) as usize;
            let mut keep = 1;
            while keep < len && cut.prefix_bytes(keep + 1) <= target {
                keep += 1;
            }
            // `share < 1`, so the whole list never fits its target: at least one row goes.
            let keep = keep.min(len - 1);
            cuts.push((cut.parent.clone(), cut.key.clone(), len, keep));
        }
        for (parent, key, len, keep) in cuts {
            let Some(Value::Object(parent)) = data.pointer_mut(&parent) else {
                continue;
            };
            let Some(Value::Array(list)) = parent.get_mut(&key) else {
                continue;
            };
            list.truncate(keep);
            mark_cut(parent, &key, len);
        }
    }
    let mut lists = Vec::new();
    measure(data, &mut String::new(), false, nested, &mut lists) <= budget
}

fn mark_cut(parent: &mut Map<String, Value>, key: &str, len: usize) {
    parent
        .entry(format!("{key}_total_count"))
        .or_insert_with(|| Value::from(len));
    parent.insert(format!("{key}_truncated"), Value::Bool(true));
}

/// First 16 hex digits of the SHA-256 of `canonical`.
pub fn snapshot_id(canonical: &str) -> String {
    let digest = Sha256::digest(canonical.as_bytes());
    hex::encode(digest)[..16].to_string()
}

/// The canonical JSON of `{"data": …, "files": […]}` from the data's own
/// canonical JSON, in the pieces it is (`data` sorts before `files`, so the
/// object is the two canonical texts joined — the data is serialized once, not
/// per hash, and hashed where it is, not copied into a second text).
fn content_canonical<'a>(data_json: &'a str, files_json: &'a str) -> [&'a str; 5] {
    ["{\"data\":", data_json, ",\"files\":", files_json, "}"]
}

/// §14 `snapshot_id`: the content hash of `data` and each file's
/// name/path/status/blank_reason (not its mtime).
pub fn content_id(data: &Value, files: &[SourceFile]) -> String {
    content_id_of(&canonical_json(data), files)
}

/// [`content_id`] of a data value already serialized by [`canonical_json`].
pub fn content_id_of(data_json: &str, files: &[SourceFile]) -> String {
    let files_json = canonical_json(&Value::Array(
        files.iter().map(SourceFile::hashed).collect::<Vec<_>>(),
    ));
    let mut hasher = Sha256::new();
    for piece in content_canonical(data_json, &files_json) {
        hasher.update(piece.as_bytes());
    }
    hex::encode(hasher.finalize())[..16].to_string()
}

/// The hash a model publishes on: [`content_id`] with every JSON pointer in
/// `volatile` (clock-only fields such as `age_sec`) replaced by `null`.
pub fn stable_key(data: &Value, files: &[SourceFile], volatile: &[&str]) -> String {
    if volatile.is_empty() {
        return content_id(data, files);
    }
    let mut copy = data.clone();
    for pointer in volatile {
        if let Some(slot) = copy.pointer_mut(pointer) {
            *slot = Value::Null;
        }
    }
    content_id(&copy, files)
}

/// How much effort a body's compression gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
    /// Built once, served many times (published snapshots, static assets):
    /// compressed when built, at the high quality.
    Published,
    /// Built for one request (search results, health): the fast quality,
    /// compressed when a client that accepts it first asks.
    Dynamic,
    /// A published snapshot of a model that is being replaced every few
    /// seconds (live runner facts, marks): the fast quality, compressed only
    /// if and when a client asks for it — a snapshot nobody reads before the
    /// next one replaces it costs no compression at all (measured
    /// 2026-09-29: eager quality-10 brotli of the ~1.2 MB of such snapshots
    /// every tick was most of the desk's 0.4 core).
    Live,
}

/// The compressed variants of one body.
#[derive(Clone, Debug, Default)]
pub struct Encoded {
    /// `Content-Encoding: br`.
    pub br: Option<Bytes>,
    /// `Content-Encoding: gzip`.
    pub gzip: Option<Bytes>,
}

impl Encoded {
    /// br + gzip of `body` when it is larger than [`COMPRESS_MIN_BYTES`] and
    /// compression makes it smaller; nothing otherwise.
    pub fn of(body: &[u8], effort: Effort) -> Encoded {
        if body.len() <= COMPRESS_MIN_BYTES {
            return Encoded::default();
        }
        let smaller = |bytes: Vec<u8>| (bytes.len() < body.len()).then(|| Bytes::from(bytes));
        let quality = match effort {
            Effort::Published => BROTLI_QUALITY_PUBLISHED,
            Effort::Dynamic | Effort::Live => BROTLI_QUALITY_DYNAMIC,
        };
        let br = {
            let mut writer = brotli::CompressorWriter::new(
                Vec::with_capacity(body.len() / 4),
                4096,
                quality,
                brotli_lgwin(body.len()),
            );
            // Writing into a Vec cannot fail.
            writer.write_all(body).ok().map(|()| writer.into_inner())
        };
        let gzip = {
            let level = match effort {
                Effort::Published => flate2::Compression::best(),
                Effort::Dynamic | Effort::Live => flate2::Compression::default(),
            };
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::with_capacity(body.len() / 3), level);
            encoder
                .write_all(body)
                .ok()
                .and_then(|()| encoder.finish().ok())
        };
        Encoded {
            br: br.and_then(smaller),
            gzip: gzip.and_then(smaller),
        }
    }
}

/// One published read-model snapshot: the exact bytes every GET returns.
#[derive(Clone, Debug)]
pub struct Published {
    /// `schema`.
    pub schema: &'static str,
    /// `snapshot_id` (the weak `ETag`).
    pub snapshot_id: String,
    /// `generated_at`.
    pub generated_at: String,
    /// The serialized envelope (identity encoding).
    pub body: Bytes,
    /// Its compressed variants — made when built ([`Effort::Published`]) or
    /// on the first request that accepts them, then kept with the snapshot.
    encoded: std::sync::OnceLock<Encoded>,
    effort: Effort,
    /// [`stable_key`]: a new snapshot is published only when this changes.
    pub stable_key: String,
}

impl Published {
    /// The compressed variants (compressed now if this is the first ask).
    pub fn encoded(&self) -> &Encoded {
        self.encoded
            .get_or_init(|| Encoded::of(&self.body, self.effort))
    }

    /// The compressed variants a request uses, never made at the high quality on the request's
    /// thread: an [`Effort::Published`] snapshot's once made (when built, or by the importer's
    /// compressor), and until then this request's own at the fast quality, not kept — the
    /// server's two workers serve every route, and a quality-10 brotli of a model of hundreds of
    /// KB holds one ~0.3 s (code review 2026-11-03); every other snapshot's as
    /// [`Published::encoded`].
    pub fn encoded_for_request(&self) -> std::borrow::Cow<'_, Encoded> {
        match self.effort {
            Effort::Published => match self.encoded.get() {
                Some(encoded) => std::borrow::Cow::Borrowed(encoded),
                None => std::borrow::Cow::Owned(Encoded::of(&self.body, Effort::Dynamic)),
            },
            Effort::Dynamic | Effort::Live => std::borrow::Cow::Borrowed(self.encoded()),
        }
    }

    /// Whether the compressed variants exist yet (diagnostics and tests).
    pub fn is_compressed(&self) -> bool {
        self.encoded.get().is_some()
    }

    /// Bytes this snapshot keeps: its body, the compressed variants made so far (none is made
    /// here) and its ids (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3).
    pub fn held_bytes(&self) -> usize {
        let encoded = self.encoded.get().map_or(0, |encoded| {
            encoded.br.as_ref().map_or(0, Bytes::len) + encoded.gzip.as_ref().map_or(0, Bytes::len)
        });
        self.body.len()
            + encoded
            + self.snapshot_id.len()
            + self.generated_at.len()
            + self.stable_key.len()
    }

    /// Serializes (and compresses) one envelope; a `data` that would make it
    /// larger than [`MAX_BODY_BYTES`] is served [`fit`] (its id is the hash of
    /// the served data).
    pub fn build(
        schema: &'static str,
        data: &Value,
        files: &[SourceFile],
        generated_at_us: i64,
        stable_key: String,
        effort: Effort,
    ) -> Published {
        Published::build_kind(
            SOURCE_KIND,
            schema,
            data,
            files,
            generated_at_us,
            stable_key,
            effort,
        )
    }

    /// [`Published::build`] under another `source.kind` (`RUNTIME`,
    /// plan/UI.md §16).
    pub fn build_kind(
        kind: &'static str,
        schema: &'static str,
        data: &Value,
        files: &[SourceFile],
        generated_at_us: i64,
        stable_key: String,
        effort: Effort,
    ) -> Published {
        Published::build_prepared(
            kind,
            schema,
            data,
            canonical_json(data),
            files,
            generated_at_us,
            stable_key,
            effort,
        )
    }

    /// [`Published::build_kind`] with `data` already serialized by
    /// [`canonical_json`] (`data_json` — the importer serializes a model once
    /// for its key and its body).
    #[allow(clippy::too_many_arguments)]
    pub fn build_prepared(
        kind: &'static str,
        schema: &'static str,
        data: &Value,
        data_json: String,
        files: &[SourceFile],
        generated_at_us: i64,
        stable_key: String,
        effort: Effort,
    ) -> Published {
        let published = Published::build_unencoded(
            kind,
            schema,
            data,
            data_json,
            files,
            generated_at_us,
            stable_key,
            effort,
        );
        if effort == Effort::Published {
            // Built once, served many times: compressed now, off the request.
            let _ = published.encoded();
        }
        published
    }

    /// [`Published::build_prepared`] with no compression yet, whatever the `effort`: the caller
    /// compresses it ([`Published::encoded`]) where it chooses — the importer hands a published
    /// snapshot to its compressor thread, off the tick (2026-11-03: a quality-10 brotli of a
    /// changed model of hundreds of KB, ~0.3 s each, held every other model's publish).
    #[allow(clippy::too_many_arguments)]
    pub fn build_unencoded(
        kind: &'static str,
        schema: &'static str,
        data: &Value,
        data_json: String,
        files: &[SourceFile],
        generated_at_us: i64,
        stable_key: String,
        effort: Effort,
    ) -> Published {
        let generated_at = rfc3339_micros(generated_at_us).unwrap_or_default();
        let source = canonical_json(&serde_json::json!({
            "kind": kind,
            "files": files.iter().map(SourceFile::to_value).collect::<Vec<_>>(),
        }));
        let envelope = |snapshot_id: &str, data_json: &str| {
            let mut body = String::with_capacity(data_json.len() + source.len() + 256);
            body.push_str("{\"schema\":");
            push_json_string(schema, &mut body);
            body.push_str(",\"snapshot_id\":");
            push_json_string(snapshot_id, &mut body);
            body.push_str(",\"generated_at\":");
            push_json_string(&generated_at, &mut body);
            body.push_str(",\"source\":");
            body.push_str(&source);
            body.push_str(",\"data\":");
            body.push_str(data_json);
            body.push('}');
            body
        };
        let mut data_json = data_json;
        // A snapshot id is always 16 hex digits.
        let overhead = envelope("0000000000000000", "").len();
        if overhead + data_json.len() > MAX_BODY_BYTES {
            let mut served = data.clone();
            fit(&mut served, MAX_BODY_BYTES.saturating_sub(overhead));
            data_json = canonical_json(&served);
        }
        let snapshot_id = content_id_of(&data_json, files);
        let body = envelope(&snapshot_id, &data_json);
        Published {
            schema,
            snapshot_id,
            generated_at,
            body: Bytes::from(body),
            encoded: std::sync::OnceLock::new(),
            effort,
            stable_key,
        }
    }

    /// The effort its compression gets.
    pub fn effort(&self) -> Effort {
        self.effort
    }

    /// A snapshot an earlier process of this build published, as it saved it — its envelope,
    /// id and instant unchanged (`materializer::saved`); compressed when first asked.
    pub fn saved(
        schema: &'static str,
        snapshot_id: String,
        generated_at: String,
        body: Vec<u8>,
    ) -> Published {
        Published {
            schema,
            snapshot_id,
            generated_at,
            body: Bytes::from(body),
            encoded: std::sync::OnceLock::new(),
            effort: Effort::Published,
            stable_key: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::legacy_import::SourceId;
    use serde_json::json;

    #[test]
    fn canonical_json_sorts_keys_at_every_depth() {
        let value = json!({"b": 1, "a": {"d": [true, null, "x\"y"], "c": 1.5}});
        assert_eq!(
            canonical_json(&value),
            r#"{"a":{"c":1.5,"d":[true,null,"x\"y"]},"b":1}"#
        );
    }

    #[test]
    fn snapshot_id_is_16_hex_of_the_canonical_hash() {
        let id = snapshot_id("{}");
        assert_eq!(id.len(), 16);
        // sha256("{}") = 44136fa355b3678a…
        assert_eq!(id, "44136fa355b3678a");
    }

    /// The canonical writer before 2026-11-03 (a char at a time, a `String` per number, every
    /// object's entries collected and sorted) — what the bytes and the ids must stay.
    fn reference_canonical(value: &Value) -> String {
        fn string(text: &str, out: &mut String) {
            out.push('"');
            for ch in text.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{08}' => out.push_str("\\b"),
                    '\u{0c}' => out.push_str("\\f"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        fn walk(value: &Value, out: &mut String) {
            match value {
                Value::Null => out.push_str("null"),
                Value::Bool(true) => out.push_str("true"),
                Value::Bool(false) => out.push_str("false"),
                Value::Number(number) => out.push_str(&number.to_string()),
                Value::String(text) => string(text, out),
                Value::Array(items) => {
                    out.push('[');
                    for (index, item) in items.iter().enumerate() {
                        if index > 0 {
                            out.push(',');
                        }
                        walk(item, out);
                    }
                    out.push(']');
                }
                Value::Object(map) => {
                    let mut entries: Vec<(&String, &Value)> = map.iter().collect();
                    entries.sort_by(|a, b| a.0.cmp(b.0));
                    out.push('{');
                    for (index, (key, item)) in entries.into_iter().enumerate() {
                        if index > 0 {
                            out.push(',');
                        }
                        string(key, out);
                        out.push(':');
                        walk(item, out);
                    }
                    out.push('}');
                }
            }
        }
        let mut out = String::new();
        walk(value, &mut out);
        out
    }

    /// The id before 2026-11-03: the hash of the data and files texts joined into one.
    fn reference_id(data: &Value, files: &[SourceFile]) -> String {
        let files_json = reference_canonical(&Value::Array(
            files.iter().map(SourceFile::hashed).collect::<Vec<_>>(),
        ));
        snapshot_id(&format!(
            "{{\"data\":{},\"files\":{files_json}}}",
            reference_canonical(data)
        ))
    }

    /// A model of `rows` rows the way the runner models are: Korean sentences, ids, decimals as
    /// text, numbers of every kind, nested objects whose keys come unsorted.
    fn model_of(rows: usize) -> Value {
        let items: Vec<Value> = (0..rows)
            .map(|n| {
                json!({
                    "zeta": n,
                    "candidate_id": format!("KR:{:06}:W{:02}@1.0.0:base-1:DAYS:{}", n % 2_500, n % 25, n),
                    "name": "삼성전자 — 돌파 뒤 눌림 \"확인\" 대기\n둘째 줄\t탭",
                    "price": "71250.50",
                    "ratio": (n as f64) / 7.0,
                    "neg": -(n as i64) * 1_000_003,
                    "big": u64::MAX - n as u64,
                    "flags": [true, false, null],
                    "blank_reason": {"code": "NOT_APPLICABLE", "text": "시나리오에 손절가 없음 \\ 사유", "cause": null},
                    "alpha": {"y": 1, "x": [{"b": 2, "a": 1}]},
                })
            })
            .collect();
        json!({"market": "KR", "rows": items, "count": rows})
    }

    /// The canonical bytes and the content id are what they were (2026-11-03 rewrite: runs copied
    /// whole, numbers written in place, a sorted map written as it iterates, the id hashed in
    /// pieces) — every escape, every control character, characters past the BMP, numbers of every
    /// kind, keys inserted out of order.
    #[test]
    fn the_canonical_text_and_the_id_are_unchanged() {
        let controls: String = (0u8..0x20).map(char::from).collect();
        let tricky = json!({
            "z": controls,
            "y": "따옴표\" 역슬래시\\ 슬래시/ 삭제\u{7f} 줄\u{2028}바꿈 이모지🙂 끝",
            "": ["", "\"", "\\", "a\u{0}b", 0, -0.0, 1.5e300, -7, 18446744073709551615u64, i64::MIN],
            "가": {"나": {"다": null, "가": true}, "A": false},
            "a\u{1f}": 1,
        });
        let files = [
            entry(SourceStatus::Ok, Some("2026-09-23T00:00:00.000000Z"), None),
            entry(SourceStatus::Stale, None, Some("늦음 \"5분\"")),
        ];
        for value in [tricky, model_of(300), json!({}), json!([]), json!("\u{1}")] {
            assert_eq!(canonical_json(&value), reference_canonical(&value));
            assert_eq!(content_id(&value, &files), reference_id(&value, &files));
        }
    }

    /// `cargo test --release -p stock-host --lib canonical_bench -- --ignored --nocapture`: the
    /// importer's per-model publish work (canonical text + content id) on a ~1 MB model, before
    /// and after 2026-11-03.
    #[test]
    #[ignore = "benchmark: run by hand in release"]
    fn canonical_bench() {
        let model = model_of(2_500);
        let files = [entry(SourceStatus::Ok, None, None)];
        let bytes = canonical_json(&model).len();
        let time = |label: &str, run: &dyn Fn()| {
            run();
            let mut took: Vec<f64> = (0..20)
                .map(|_| {
                    let started = std::time::Instant::now();
                    run();
                    started.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!(
                "{label:36} p50 {:7.2} ms  max {:7.2} ms",
                took[10], took[19]
            );
        };
        println!("model {} KB", bytes >> 10);
        time("old canonical + id", &|| {
            let _ = reference_id(&model, &files);
        });
        time("new canonical + id", &|| {
            let text = canonical_json(&model);
            let _ = content_id_of(&text, &files);
        });
    }

    fn entry(status: SourceStatus, mtime: Option<&str>, reason: Option<&str>) -> SourceFile {
        SourceFile {
            name: SourceId::KillSwitch.name(),
            path: SourceId::KillSwitch.rel_path().to_string(),
            mtime: mtime.map(str::to_string),
            status,
            blank_reason: reason.map(str::to_string),
        }
    }

    /// S3: the id covers the files' status and reason but not their mtime.
    #[test]
    fn the_content_id_covers_source_status_but_not_mtime() {
        let data = json!({"x": 1});
        let ok = entry(SourceStatus::Ok, Some("2026-09-23T00:00:00.000000Z"), None);
        let touched = entry(SourceStatus::Ok, Some("2026-09-23T00:01:00.000000Z"), None);
        let stale = entry(
            SourceStatus::Stale,
            Some("2026-09-23T00:01:00.000000Z"),
            Some("old"),
        );
        assert_eq!(
            content_id(&data, std::slice::from_ref(&ok)),
            content_id(&data, &[touched])
        );
        assert_ne!(content_id(&data, &[ok]), content_id(&data, &[stale]));
    }

    #[test]
    fn stable_key_ignores_volatile_fields() {
        let a = json!({"x": 1, "age": {"sec": 1.0}});
        let b = json!({"x": 1, "age": {"sec": 9.0}});
        assert_eq!(
            stable_key(&a, &[], &["/age/sec"]),
            stable_key(&b, &[], &["/age/sec"])
        );
        assert_ne!(stable_key(&a, &[], &[]), stable_key(&b, &[], &[]));
    }

    #[test]
    fn the_brotli_window_is_sized_to_the_body() {
        // a window holds 2^lgwin - 16 bytes
        assert_eq!(brotli_lgwin(0), 10);
        assert_eq!(brotli_lgwin(1025), 11);
        assert_eq!(brotli_lgwin(2032), 11);
        assert_eq!(brotli_lgwin(2033), 12);
        assert_eq!(brotli_lgwin(658_925), 20);
        assert_eq!(brotli_lgwin(64 << 20), 22);
        // a body that exactly fills its window still round-trips
        let body: Vec<u8> = (0..2032u32).map(|i| (i * 7 % 251) as u8).collect();
        let br = Encoded::of(&body, Effort::Published).br.unwrap();
        let mut unpacked = Vec::new();
        brotli::BrotliDecompress(&mut &br[..], &mut unpacked).unwrap();
        assert_eq!(unpacked, body);
    }

    #[test]
    fn measure_matches_the_canonical_length() {
        for value in [
            json!(null),
            json!(true),
            json!(false),
            json!(1.5),
            json!(-3),
            json!("a\"b\\c\n\u{1}\u{8}가"),
            json!([]),
            json!({}),
            json!({"b": [1, {"c": "d"}, []], "a~/": null}),
        ] {
            let mut lists = Vec::new();
            assert_eq!(
                measure(&value, &mut String::new(), false, false, &mut lists),
                canonical_json(&value).len(),
                "{value}"
            );
        }
        // A list is named by its parent's pointer (keys escaped); a list inside another
        // list's rows is part of the row, not a list of its own.
        let value = json!({"a~/": {"list": [1, 2, 3]}, "b": [{"tags": [1, 2]}]});
        let mut lists = Vec::new();
        measure(&value, &mut String::new(), false, false, &mut lists);
        let mut named: Vec<_> = lists
            .iter()
            .map(|cut| (cut.parent.as_str(), cut.key.as_str(), cut.items.len()))
            .collect();
        named.sort();
        assert_eq!(named, vec![("", "b", 1), ("/a~0~1", "list", 3)]);
    }

    /// §15 review: no envelope is larger than 1 MB — the largest lists are
    /// cut from their end and say so; the id is the hash of what is served.
    #[test]
    fn a_body_over_one_megabyte_has_its_largest_lists_cut() {
        let row = |n: usize| json!({"n": n, "text": "가".repeat(200)});
        let data = json!({
            "rows": (0..3000).map(row).collect::<Vec<_>>(),
            "nested": {"items": (0..400).map(row).collect::<Vec<_>>()},
            "small": [1, 2, 3],
        });
        assert!(canonical_json(&data).len() > MAX_BODY_BYTES);
        let published = Published::build("x", &data, &[], 0, String::new(), Effort::Dynamic);
        assert!(published.body.len() <= MAX_BODY_BYTES);
        let body: Value = serde_json::from_slice(&published.body).unwrap();
        let served = &body["data"];
        assert_eq!(served["rows_total_count"], 3000);
        assert_eq!(served["rows_truncated"], true);
        let kept = served["rows"].as_array().unwrap().len();
        assert!(kept > 0 && kept < 3000, "{kept}");
        assert_eq!(served["rows"][0], row(0), "cut from the end");
        assert_eq!(served["small"], json!([1, 2, 3]));
        assert_eq!(published.snapshot_id, content_id(served, &[]));
        // Under the limit nothing is touched.
        let small = Published::build(
            "x",
            &json!({"rows": [1, 2]}),
            &[],
            0,
            String::new(),
            Effort::Dynamic,
        );
        let body: Value = serde_json::from_slice(&small.body).unwrap();
        assert_eq!(body["data"], json!({"rows": [1, 2]}));
        // A nested list is cut where it is.
        let mut nested = json!({"a": {"items": (0..100).map(row).collect::<Vec<_>>()}});
        assert!(fit(&mut nested, 10_000));
        assert!(canonical_json(&nested).len() <= 10_000);
        assert_eq!(nested["a"]["items_total_count"], 100);
        assert_eq!(nested["a"]["items_truncated"], true);
        // Nothing left to cut: it says so.
        let mut text = json!({"text": "x".repeat(100)});
        assert!(!fit(&mut text, 10));
    }

    /// 2026-10-23: the KR `runtime/auto` model's `positions` (7 lots, ~13 KB each) was cut to 3
    /// beside 848 waiting rows — the desk said 보유 3. The account's lots stay whole; the other
    /// lists take the cut.
    #[test]
    fn fit_keeps_the_open_lots_whole() {
        let row = |n: usize, width: usize| json!({"n": n, "text": "x".repeat(width)});
        let mut data = json!({
            "positions": (0..7).map(|n| row(n, 13_000)).collect::<Vec<_>>(),
            "waiting": (0..848).map(|n| row(n, 2_600)).collect::<Vec<_>>(),
            "nested": {"positions": (0..7).map(|n| row(n, 13_000)).collect::<Vec<_>>()},
            // 2026-11-01: the lots under `pnl` · `risk_budget` · `valuation` were cut 13 → 8.
            "pnl": {"holdings": (0..13).map(|n| row(n, 400)).collect::<Vec<_>>()},
            "risk_budget": {"by_position": (0..13).map(|n| row(n, 200)).collect::<Vec<_>>()},
            "valuation": {"holding_rows": (0..13).map(|n| row(n, 150)).collect::<Vec<_>>()},
        });
        assert!(fit(&mut data, 1_000_000));
        assert_eq!(data["positions"].as_array().unwrap().len(), 7);
        assert!(data.get("positions_truncated").is_none());
        assert_eq!(data["nested"]["positions"].as_array().unwrap().len(), 7);
        for (outer, key) in [
            ("pnl", "holdings"),
            ("risk_budget", "by_position"),
            ("valuation", "holding_rows"),
        ] {
            assert_eq!(
                data[outer][key].as_array().unwrap().len(),
                13,
                "{outer}.{key}"
            );
            assert!(data[outer].get(format!("{key}_truncated")).is_none());
        }
        assert_eq!(data["waiting_truncated"], true);
        assert!(data["waiting"].as_array().unwrap().len() < 848);
    }

    /// 2026-11-01: the KR sector graph over 1 MB was cut to 19 of 26 `fields` while its
    /// `clusters` named field 19 — the desk refused the map. The dictionaries rows and clusters
    /// point into stay whole; only the rows shrink.
    #[test]
    fn fit_keeps_index_dictionaries_whole_and_cuts_the_rows_pointing_into_them() {
        let field = |n: usize| json!({"id": format!("F{n}"), "text": "x".repeat(600)});
        let row = |n: usize| json!([format!("C{n}"), n % 26, "y".repeat(500)]);
        let mut data = json!({
            "fields": (0..26).map(field).collect::<Vec<_>>(),
            "clusters": (0..11).map(|c| json!({"fields": [c * 2, c * 2 + 1], "text": "z".repeat(400)})).collect::<Vec<_>>(),
            "sectors": (0..12).map(|s| json!({"cluster": s % 11, "text": "s".repeat(400)})).collect::<Vec<_>>(),
            "columns": ["code", "field", "pad"],
            "reasons": (0..40).map(|r| "r".repeat(40 + r)).collect::<Vec<_>>(),
            "rows": (0..2470).map(row).collect::<Vec<_>>(),
            "edges": (0..700).map(|e| json!({"n": e, "text": "e".repeat(900)})).collect::<Vec<_>>(),
        });
        assert!(fit(&mut data, 1_000_000));
        for key in ["fields", "clusters", "sectors", "columns", "reasons"] {
            assert!(
                data.get(format!("{key}_truncated")).is_none(),
                "{key} was cut"
            );
        }
        assert_eq!(data["fields"].as_array().unwrap().len(), 26);
        assert_eq!(data["clusters"].as_array().unwrap().len(), 11);
        assert_eq!(data["sectors"].as_array().unwrap().len(), 12);
        assert_eq!(data["reasons"].as_array().unwrap().len(), 40);
        assert_eq!(data["rows_truncated"], true);
        assert_eq!(data["edges_truncated"], true);
        assert!(canonical_json(&data).len() <= 1_000_000);
    }

    /// 2026-10-22: one list far larger than the excess's share no longer takes the whole cut —
    /// the live US `lists` model served `candidate.items` 921 → 0 while `watch.items` kept 390.
    /// Every non-empty list keeps its first rows, in proportion, and says it was cut.
    #[test]
    fn fit_never_empties_a_list_and_cuts_in_proportion() {
        let row = |n: usize, width: usize| json!({"n": n, "text": "x".repeat(width)});
        let mut data = json!({
            "candidate": {"items": (0..921).map(|n| row(n, 900)).collect::<Vec<_>>()},
            "watch": {"items": (0..802).map(|n| row(n, 400)).collect::<Vec<_>>()},
            "moves": (0..2234).map(|n| row(n, 60)).collect::<Vec<_>>(),
            "tiny": [1],
        });
        let before = canonical_json(&data).len();
        assert!(before > 1_000_000, "{before}");
        assert!(fit(&mut data, 700_000));
        assert!(canonical_json(&data).len() <= 700_000);
        let kept = |list: &Value| list.as_array().unwrap().len();
        let candidate = kept(&data["candidate"]["items"]);
        let watch = kept(&data["watch"]["items"]);
        let moves = kept(&data["moves"]);
        for (name, kept, total) in [
            ("candidate", candidate, 921),
            ("watch", watch, 802),
            ("moves", moves, 2234),
        ] {
            assert!(kept > 0 && kept < total, "{name} {kept}/{total}");
        }
        assert_eq!(data["candidate"]["items_total_count"], 921);
        assert_eq!(data["candidate"]["items_truncated"], true);
        assert_eq!(data["watch"]["items_total_count"], 802);
        assert_eq!(data["moves_total_count"], 2234);
        assert_eq!(data["moves_truncated"], true);
        // the same share of each list's rows (row widths are equal within a list)
        let shares = [
            candidate as f64 / 921.0,
            watch as f64 / 802.0,
            moves as f64 / 2234.0,
        ];
        for share in shares {
            assert!((share - shares[0]).abs() < 0.02, "{shares:?}");
        }
        // first rows kept, in order; an uncut list is untouched and unmarked
        assert_eq!(data["candidate"]["items"][0]["n"], 0);
        assert_eq!(data["tiny"], json!([1]));
        assert!(data.get("tiny_truncated").is_none());
        // a budget below one row each: every list keeps its first row and it says it does not fit
        let mut tight = json!({
            "a": (0..50).map(|n| row(n, 100)).collect::<Vec<_>>(),
            "b": (0..50).map(|n| row(n, 100)).collect::<Vec<_>>(),
        });
        assert!(!fit(&mut tight, 100));
        assert_eq!(kept(&tight["a"]), 1);
        assert_eq!(kept(&tight["b"]), 1);
        assert_eq!(tight["a_truncated"], true);
        // the bulk inside one row's list: the outer list cannot make it fit, the inner one is cut
        let mut inner =
            json!({"groups": [{"rows": (0..400).map(|n| row(n, 100)).collect::<Vec<_>>()}]});
        assert!(fit(&mut inner, 20_000));
        let rows = kept(&inner["groups"][0]["rows"]);
        assert!(rows > 0 && rows < 400, "{rows}");
        assert_eq!(inner["groups"][0]["rows_total_count"], 400);
        assert_eq!(kept(&inner["groups"]), 1);
    }

    /// The id from the data's canonical text is the id of the whole content
    /// object (the key the importer compares and the `ETag` agree).
    #[test]
    fn the_content_id_from_serialized_data_is_the_same_id() {
        let data = json!({"b": [1, {"z": null, "a": "가"}], "a": true});
        let files = [entry(SourceStatus::Stale, None, Some("old"))];
        assert_eq!(
            content_id_of(&canonical_json(&data), &files),
            snapshot_id(&canonical_json(&content(&data, &files)))
        );
        assert_eq!(
            content_id(&data, &files),
            content_id_of(&canonical_json(&data), &files)
        );
    }

    fn content(data: &Value, files: &[SourceFile]) -> Value {
        json!({"data": data, "files": files.iter().map(SourceFile::hashed).collect::<Vec<_>>()})
    }

    /// A live snapshot is compressed on the first ask only, and the bytes
    /// are the body's; a published one is compressed when built.
    #[test]
    fn a_live_snapshot_is_compressed_when_first_asked() {
        let data =
            json!({"rows": (0..200).map(|n| json!({"n": n, "t": "가나다"})).collect::<Vec<_>>()});
        let live = Published::build("x", &data, &[], 0, String::new(), Effort::Live);
        assert!(!live.is_compressed());
        let br = live.encoded().br.clone().unwrap();
        assert!(live.is_compressed());
        let mut unpacked = Vec::new();
        brotli::BrotliDecompress(&mut &br[..], &mut unpacked).unwrap();
        assert_eq!(unpacked, live.body.to_vec());
        let published = Published::build("x", &data, &[], 0, String::new(), Effort::Published);
        assert!(published.is_compressed());
        assert_eq!(published.snapshot_id, live.snapshot_id);
    }

    /// A published snapshot the compressor has not reached is served this request's fast
    /// variant, which decodes to the body and is not kept; once made, the kept one is served.
    #[test]
    fn a_request_never_makes_the_high_quality_variant() {
        let data =
            json!({"rows": (0..200).map(|n| json!({"n": n, "t": "가나다"})).collect::<Vec<_>>()});
        let published = Published::build_unencoded(
            SOURCE_KIND,
            "x",
            &data,
            canonical_json(&data),
            &[],
            0,
            String::new(),
            Effort::Published,
        );
        let early = published.encoded_for_request();
        assert!(matches!(early, std::borrow::Cow::Owned(_)));
        assert!(!published.is_compressed());
        let mut unpacked = Vec::new();
        brotli::BrotliDecompress(&mut &early.br.clone().unwrap()[..], &mut unpacked).unwrap();
        assert_eq!(unpacked, published.body.to_vec());
        let kept = published.encoded().br.clone().unwrap();
        let late = published.encoded_for_request();
        assert!(matches!(late, std::borrow::Cow::Borrowed(_)));
        assert_eq!(late.br.clone().unwrap(), kept);
        let live = Published::build("x", &data, &[], 0, String::new(), Effort::Live);
        assert!(matches!(
            live.encoded_for_request(),
            std::borrow::Cow::Borrowed(_)
        ));
        assert!(live.is_compressed());
    }

    #[test]
    fn large_bodies_are_compressed_small_ones_are_not() {
        let small = Encoded::of(b"{}", Effort::Published);
        assert!(small.br.is_none() && small.gzip.is_none());
        let large = "{\"k\":\"가나다라마바사\"},".repeat(200);
        let encoded = Encoded::of(large.as_bytes(), Effort::Published);
        let br = encoded.br.unwrap();
        let gzip = encoded.gzip.unwrap();
        assert!(br.len() < large.len() && gzip.len() < large.len());
        let mut unpacked = Vec::new();
        brotli::BrotliDecompress(&mut &br[..], &mut unpacked).unwrap();
        assert_eq!(unpacked, large.as_bytes());
        let mut decoder = flate2::read::GzDecoder::new(&gzip[..]);
        let mut unzipped = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut unzipped).unwrap();
        assert_eq!(unzipped, large.as_bytes());
    }
}

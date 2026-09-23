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

use std::io::Write as _;

use axum::body::Bytes;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::legacy_import::{FileState, SourceStatus, py::rfc3339_micros};

/// `source.kind` for every read model served from the legacy importer.
pub const SOURCE_KIND: &str = "LEGACY_IMPORT";

/// §14: bodies larger than this are served compressed when the client accepts it.
pub const COMPRESS_MIN_BYTES: usize = 1024;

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
    /// Repository-relative path.
    pub path: &'static str,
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
            path: state.source.rel_path(),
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
        serde_json::json!({
            "name": self.name,
            "path": self.path,
            "mtime": self.mtime,
            "status": self.status.code(),
            "blank_reason": self.blank_reason,
        })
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

/// Appends `text` as a JSON string (the escapes `serde_json` writes).
fn push_json_string(text: &str, out: &mut String) {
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

fn push_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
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
            // workspace-wide `serde_json` feature and is not part of the hash.
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                push_json_string(key, out);
                out.push(':');
                push_canonical(item, out);
            }
            out.push('}');
        }
    }
}

/// Canonical JSON of `value` (sorted keys, no whitespace).
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    push_canonical(value, &mut out);
    out
}

/// First 16 hex digits of the SHA-256 of `canonical`.
pub fn snapshot_id(canonical: &str) -> String {
    let digest = Sha256::digest(canonical.as_bytes());
    hex::encode(digest)[..16].to_string()
}

fn content(data: &Value, files: &[SourceFile]) -> Value {
    serde_json::json!({
        "data": data,
        "files": files.iter().map(SourceFile::hashed).collect::<Vec<_>>(),
    })
}

/// §14 `snapshot_id`: the content hash of `data` and each file's
/// name/path/status/blank_reason (not its mtime).
pub fn content_id(data: &Value, files: &[SourceFile]) -> String {
    snapshot_id(&canonical_json(&content(data, files)))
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
    /// Built once, served many times (published snapshots, static assets).
    Published,
    /// Built for one request (search results, health).
    Dynamic,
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
            Effort::Dynamic => BROTLI_QUALITY_DYNAMIC,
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
                Effort::Dynamic => flate2::Compression::default(),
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
    /// Its compressed variants.
    pub encoded: Encoded,
    /// [`stable_key`]: a new snapshot is published only when this changes.
    pub stable_key: String,
}

impl Published {
    /// Serializes (and compresses) one envelope.
    pub fn build(
        schema: &'static str,
        data: &Value,
        files: &[SourceFile],
        generated_at_us: i64,
        stable_key: String,
        effort: Effort,
    ) -> Published {
        let data_json = canonical_json(data);
        let snapshot_id = content_id(data, files);
        let generated_at = rfc3339_micros(generated_at_us).unwrap_or_default();
        let source = serde_json::json!({
            "kind": SOURCE_KIND,
            "files": files.iter().map(SourceFile::to_value).collect::<Vec<_>>(),
        });
        let mut body = String::with_capacity(data_json.len() + 512);
        body.push_str("{\"schema\":");
        push_json_string(schema, &mut body);
        body.push_str(",\"snapshot_id\":");
        push_json_string(&snapshot_id, &mut body);
        body.push_str(",\"generated_at\":");
        push_json_string(&generated_at, &mut body);
        body.push_str(",\"source\":");
        body.push_str(&canonical_json(&source));
        body.push_str(",\"data\":");
        body.push_str(&data_json);
        body.push('}');
        let encoded = Encoded::of(body.as_bytes(), effort);
        Published {
            schema,
            snapshot_id,
            generated_at,
            body: Bytes::from(body),
            encoded,
            stable_key,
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

    fn entry(status: SourceStatus, mtime: Option<&str>, reason: Option<&str>) -> SourceFile {
        SourceFile {
            name: SourceId::KillSwitch.name(),
            path: SourceId::KillSwitch.rel_path(),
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

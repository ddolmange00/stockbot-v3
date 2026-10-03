//! Immutable knowledge summary revisions and cooperating local publisher observations.
//! PREPARED is never treated as published. The clock precedes this event's archive commit;
//! neither source-declared dates nor these observations prove upstream or archive availability.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Int64Array, RecordBatch, StringArray};
use serde::Serialize;
use serde::de::{MapAccess, Visitor};
use serde_json::Value;
use stock_lake::analysis_schema::{
    KNOWLEDGE_EVENTS_DATASET, KNOWLEDGE_EVENTS_V1, knowledge_events_schema_v1,
};

use crate::docstore::{self, AppendOutcome, DocRow, DocSpec};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column};

/// Bounded identity buckets, append-only across attempts including A -> B -> A.
pub const SPEC: DocSpec = DocSpec {
    dataset: KNOWLEDGE_EVENTS_DATASET,
    version: KNOWLEDGE_EVENTS_V1,
    key_columns: &["item_id", "event_id", "phase"],
};
/// Old current bytes captured before any cooperating replacement.
pub const EXISTING: &str = "EXISTING_BEFORE_REPLACEMENT";
/// Proposed bytes committed before writing the current projection.
pub const PREPARED: &str = "PREPARED_BEFORE_PUBLICATION";
/// Publisher read back exact bytes after a successful atomic current write.
pub const PUBLISHED: &str = "PUBLICATION_OBSERVED_AFTER_ATOMIC_WRITE";

/// Original summary JSON, not the upstream PDF or disclosure original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnowledgeEvent {
    /// Stable summary identity.
    pub item_id: String,
    /// Existing knowledge vocabulary.
    pub kind: String,
    /// One registration attempt, distinct from the content hash.
    pub event_id: String,
    /// Existing, prepared or observed publication.
    pub phase: String,
    /// SHA of exact UTF-8 bytes including CRLF and whitespace.
    pub document_sha256: String,
    /// Producer-declared registration clock, allowed to remain unknown.
    pub declared_registered_at: String,
    /// Original bytes without reserialization.
    pub document: String,
    /// Cooperating publisher identity.
    pub writer: String,
    /// Local observation clock, sampled before archive IO, not commit visibility.
    pub observed_at_ns: i64,
}

fn kind_ok(kind: &str) -> bool {
    ["SYMBOL_THESIS", "SECTOR_VIEW", "STRATEGY_NOTE"].contains(&kind)
}
fn identity_ok(id: &str) -> bool {
    (16..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn required<'a>(doc: &'a Value, key: &str) -> Result<&'a str> {
    doc[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("knowledge event requires {key}")))
}

struct KnowledgeDocument;
impl<'de> Visitor<'de> for KnowledgeDocument {
    type Value = Value;
    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a knowledge object with unique header keys")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<Value, M::Error> {
        let mut fields = serde_json::Map::new();
        while let Some((key, value)) = map.next_entry::<String, Value>()? {
            if fields.insert(key, value).is_some() {
                return Err(serde::de::Error::custom("duplicate knowledge document key"));
            }
        }
        Ok(Value::Object(fields))
    }
}

/// Validate retained identity without rewriting content or inventing source times.
pub fn event(
    document: String,
    event_id: &str,
    phase: &str,
    writer: &str,
    now_ns: i64,
) -> Result<KnowledgeEvent> {
    if document.len() > 2 * 1024 * 1024
        || now_ns < 0
        || event_id.len() != 32
        || !event_id.bytes().all(|b| b.is_ascii_hexdigit())
        || ![EXISTING, PREPARED, PUBLISHED].contains(&phase)
        || writer.is_empty()
        || writer.contains(['/', '\\'])
    {
        return Err(invalid("invalid knowledge event provenance"));
    }
    let mut decoder = serde_json::Deserializer::from_str(&document);
    let doc = serde::Deserializer::deserialize_map(&mut decoder, KnowledgeDocument)
        .map_err(|_| invalid("invalid knowledge event JSON/duplicate header"))?;
    decoder
        .end()
        .map_err(|_| invalid("trailing knowledge document content"))?;
    let item_id = required(&doc, "item_id")?;
    let kind = required(&doc, "kind")?;
    if doc["schema_version"] != "knowledge_item.v1" || !identity_ok(item_id) || !kind_ok(kind) {
        return Err(invalid("invalid knowledge event schema/identity/kind"));
    }
    for key in ["title", "content", "source", "registered_at"] {
        required(&doc, key)?;
    }
    if (kind == "SYMBOL_THESIS" && required(&doc, "symbol").is_err())
        || (kind == "SECTOR_VIEW" && required(&doc, "sector").is_err())
    {
        return Err(invalid("knowledge subject missing"));
    }
    Ok(KnowledgeEvent {
        item_id: item_id.into(),
        kind: kind.into(),
        event_id: event_id.into(),
        phase: phase.into(),
        document_sha256: docstore::sha256_hex(document.as_bytes()),
        declared_registered_at: required(&doc, "registered_at")?.into(),
        document,
        writer: writer.into(),
        observed_at_ns: now_ns,
    })
}

impl DocRow for KnowledgeEvent {
    fn key(&self) -> String {
        format!("{}|{}|{}", self.item_id, self.event_id, self.phase)
    }
    fn order(&self) -> (String, i64) {
        (self.item_id.clone(), self.observed_at_ns)
    }
    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(knowledge_events_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut cells = table.row();
            for (key, text) in [
                ("item_id", &row.item_id),
                ("kind", &row.kind),
                ("event_id", &row.event_id),
                ("phase", &row.phase),
                ("document_sha256", &row.document_sha256),
                ("declared_registered_at", &row.declared_registered_at),
                ("document", &row.document),
                ("writer", &row.writer),
            ] {
                table.set(&mut cells, key, Cell::Str(text.clone()))?;
            }
            table.set(&mut cells, "observed_at_ns", Cell::I64(row.observed_at_ns))?;
            out.push(cells);
        }
        table.batch(&out)
    }
    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        for field in knowledge_events_schema_v1().fields() {
            let index = batch
                .schema()
                .index_of(field.name())
                .map_err(|_| invalid("knowledge event column missing"))?;
            if batch.column(index).null_count() != 0 {
                return Err(invalid("null knowledge event column"));
            }
        }
        let s = |key| column::<StringArray>(batch, key);
        let ids = s("item_id")?;
        let kinds = s("kind")?;
        let events = s("event_id")?;
        let phases = s("phase")?;
        let hashes = s("document_sha256")?;
        let declared = s("declared_registered_at")?;
        let docs = s("document")?;
        let writers = s("writer")?;
        let clocks = column::<Int64Array>(batch, "observed_at_ns")?;
        let mut out = Vec::with_capacity(batch.num_rows());
        for i in 0..batch.num_rows() {
            let rebuilt = event(
                docs.value(i).into(),
                events.value(i),
                phases.value(i),
                writers.value(i),
                clocks.value(i),
            )?;
            if rebuilt.item_id != ids.value(i)
                || rebuilt.kind != kinds.value(i)
                || rebuilt.document_sha256 != hashes.value(i)
                || rebuilt.declared_registered_at != declared.value(i)
            {
                return Err(invalid("knowledge columns differ from original bytes"));
            }
            out.push(rebuilt);
        }
        Ok(out)
    }
}

/// Identity partition unaffected by claimed registration dates.
pub fn partition(kind: &str, item_id: &str) -> Result<String> {
    if !kind_ok(kind) || !identity_ok(item_id) {
        return Err(invalid("invalid knowledge history identity"));
    }
    Ok(format!(
        "kind={kind}/bucket={:03}",
        docstore::fnv1a32(item_id.bytes()) % 256
    ))
}

fn check_committed(rows: &[KnowledgeEvent], part: &str) -> Result<()> {
    let mut keys = HashMap::new();
    for row in rows {
        if partition(&row.kind, &row.item_id)? != part || keys.insert(row.key(), row).is_some() {
            return Err(invalid("foreign or duplicate knowledge history identity"));
        }
    }
    for row in rows {
        if row.phase == PUBLISHED
            && !keys
                .get(&format!("{}|{}|{}", row.item_id, row.event_id, PREPARED))
                .is_some_and(|old| {
                    old.document == row.document
                        && old.writer == row.writer
                        && old.observed_at_ns <= row.observed_at_ns
                })
        {
            return Err(invalid("retained publication lacks preparation"));
        }
    }
    Ok(())
}

/// Validate causal phases under the same native partition lock as append.
pub fn put(lake: &Path, incoming: Vec<KnowledgeEvent>, now_ns: i64) -> Result<Vec<AppendOutcome>> {
    let mut groups: BTreeMap<String, Vec<KnowledgeEvent>> = BTreeMap::new();
    for row in incoming {
        if row.observed_at_ns > now_ns
            || row
                != event(
                    row.document.clone(),
                    &row.event_id,
                    &row.phase,
                    &row.writer,
                    row.observed_at_ns,
                )?
        {
            return Err(invalid("invalid retained knowledge event"));
        }
        groups
            .entry(partition(&row.kind, &row.item_id)?)
            .or_default()
            .push(row);
    }
    let mut out = Vec::new();
    for (part, rows) in groups {
        // Same-key retries must preserve payload, provenance and the original observation.
        let check_rows = rows.clone();
        out.push(docstore::append_checked(
            lake,
            &SPEC,
            &part,
            rows,
            now_ns,
            |committed: &[KnowledgeEvent]| {
                check_committed(committed, &part)?;
                let retained: HashMap<_, _> = committed.iter().map(|r| (r.key(), r)).collect();
                let mut seen = retained.clone();
                let mut latest = HashMap::<&str, i64>::new();
                for row in committed {
                    latest
                        .entry(&row.item_id)
                        .and_modify(|t| *t = (*t).max(row.observed_at_ns))
                        .or_insert(row.observed_at_ns);
                }
                for row in &check_rows {
                    if let Some(old) = seen.get(&row.key()) {
                        if old.document != row.document || old.writer != row.writer {
                            return Err(invalid("knowledge event retry changes original input"));
                        }
                    } else if latest
                        .get(row.item_id.as_str())
                        .is_some_and(|t| *t > row.observed_at_ns)
                    {
                        return Err(invalid("knowledge observation clock moved backwards"));
                    }
                    if !seen.contains_key(&row.key()) {
                        latest
                            .entry(&row.item_id)
                            .and_modify(|t| *t = (*t).max(row.observed_at_ns))
                            .or_insert(row.observed_at_ns);
                    }
                    seen.insert(row.key(), row);
                    if row.phase == PUBLISHED
                        && !retained
                            .get(&format!("{}|{}|{}", row.item_id, row.event_id, PREPARED))
                            .is_some_and(|old| {
                                old.document == row.document
                                    && old.writer == row.writer
                                    && old.observed_at_ns <= row.observed_at_ns
                            })
                    {
                        return Err(invalid(
                            "knowledge publication lacks prior committed preparation",
                        ));
                    }
                }
                Ok(())
            },
        )?);
    }
    Ok(out)
}

/// Exact retained observations. Filtering uses observation time, never declared source time.
/// An empty history cannot prove a past absence; this is not a historical-corpus selector.
pub fn history(
    lake: &Path,
    kind: &str,
    item_id: &str,
    as_of_ns: Option<i64>,
) -> Result<Vec<KnowledgeEvent>> {
    if as_of_ns.is_some_and(|t| t < 0) {
        return Err(invalid("negative knowledge observation cutoff"));
    }
    let part = partition(kind, item_id)?;
    let (_, rows) = docstore::read::<KnowledgeEvent>(lake, &SPEC, &part)?;
    check_committed(&rows, &part)?;
    let mut out = Vec::new();
    for row in rows {
        if partition(&row.kind, &row.item_id)? != part {
            return Err(invalid("foreign knowledge history partition"));
        }
        if row.item_id == item_id && as_of_ns.is_none_or(|t| row.observed_at_ns <= t) {
            out.push(row);
        }
    }
    out.sort_by(|a, b| {
        (a.observed_at_ns, &a.event_id, &a.phase).cmp(&(b.observed_at_ns, &b.event_id, &b.phase))
    });
    Ok(out)
}

/// Small retained registration header; original text is already in the corpus capture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Observation {
    /// Corpus identity.
    pub item_id: String,
    /// Existing knowledge vocabulary.
    pub kind: String,
    /// Registration attempt, distinct even for A -> B -> A.
    pub event_id: String,
    /// Prepared/publication/local before-replacement observation.
    pub phase: String,
    /// Exact raw summary SHA, not a typed reserialization SHA.
    pub document_sha256: String,
    /// Original declaration, never substituted for the observation clock.
    pub declared_registered_at: String,
    /// Cooperating publisher identity.
    pub writer: String,
    /// Local observation before this record's archive commit.
    pub observed_at_ns: i64,
}
impl From<&KnowledgeEvent> for Observation {
    fn from(row: &KnowledgeEvent) -> Self {
        Self {
            item_id: row.item_id.clone(),
            kind: row.kind.clone(),
            event_id: row.event_id.clone(),
            phase: row.phase.clone(),
            document_sha256: row.document_sha256.clone(),
            declared_registered_at: row.declared_registered_at.clone(),
            writer: row.writer.clone(),
            observed_at_ns: row.observed_at_ns,
        }
    }
}

/// All ties at the latest visible clock, plus exact committed preparations of publications.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReferenceHead {
    /// Corpus identity.
    pub item_id: String,
    /// Existing knowledge vocabulary.
    pub kind: String,
    /// Empty is unobserved, never proof of past absence.
    pub latest_events: Vec<Observation>,
    /// Causal parent of every latest publication; no future parent can be borrowed.
    pub preparations: Vec<Observation>,
}

/// One read per requested native partition. No raw document copies escape this capture.
#[derive(Debug, Serialize)]
pub struct ReferenceCapture {
    /// Observation-cutoff input, safe to retain in research.
    pub reference_items: Vec<ReferenceHead>,
    /// Current heads solely for the short source publication fence, not model/history inputs.
    pub current_items: Vec<ReferenceHead>,
    /// Actual distinct partition reads; component measurement, not a workload SLA.
    pub partitions_read: usize,
}

fn head(
    kind: &str,
    id: &str,
    rows: &[&KnowledgeEvent],
    cutoff: Option<i64>,
    parents: &HashMap<(&str, &str), &KnowledgeEvent>,
) -> ReferenceHead {
    let latest = rows
        .iter()
        .filter(|r| cutoff.is_none_or(|t| r.observed_at_ns <= t))
        .map(|r| r.observed_at_ns)
        .max();
    let mut events: Vec<_> = rows
        .iter()
        .filter(|r| Some(r.observed_at_ns) == latest)
        .copied()
        .collect();
    events.sort_by(|a, b| (&a.event_id, &a.phase).cmp(&(&b.event_id, &b.phase)));
    let preparations = events
        .iter()
        .filter(|r| r.phase == PUBLISHED)
        .map(|r| Observation::from(parents[&(r.item_id.as_str(), r.event_id.as_str())]))
        .collect();
    ReferenceHead {
        kind: kind.into(),
        item_id: id.into(),
        latest_events: events.into_iter().map(Observation::from).collect(),
        preparations,
    }
}

/// Compact source link for a whole corpus, preserving request order and explicit missing heads.
/// Future observations stay only in a private CAS head and cannot enter reference_items.
pub fn reference_capture(
    lake: &Path,
    identities: &[(String, String)],
    as_of_ns: i64,
) -> Result<ReferenceCapture> {
    if as_of_ns < 0 {
        return Err(invalid("negative knowledge capture cutoff"));
    }
    let mut groups = BTreeMap::<String, Vec<usize>>::new();
    let mut unique = std::collections::HashSet::new();
    for (index, (kind, id)) in identities.iter().enumerate() {
        let part = partition(kind, id)?;
        if !unique.insert(id) {
            return Err(invalid("duplicate global knowledge capture identity"));
        }
        groups.entry(part).or_default().push(index);
    }
    let count = groups.len();
    let mut selected = BTreeMap::new();
    for (part, indices) in groups {
        let (_, rows) = docstore::read::<KnowledgeEvent>(lake, &SPEC, &part)?;
        check_committed(&rows, &part)?;
        let mut by_id = HashMap::<&str, Vec<&KnowledgeEvent>>::new();
        let mut parents = HashMap::new();
        for row in &rows {
            by_id.entry(&row.item_id).or_default().push(row);
            if row.phase == PREPARED {
                parents.insert((row.item_id.as_str(), row.event_id.as_str()), row);
            }
        }
        for index in indices {
            let (kind, id) = &identities[index];
            let found = by_id.get(id.as_str()).map(Vec::as_slice).unwrap_or(&[]);
            selected.insert(
                index,
                (
                    head(kind, id, found, Some(as_of_ns), &parents),
                    head(kind, id, found, None, &parents),
                ),
            );
        }
    }
    let (reference_items, current_items) = selected.into_values().unzip();
    Ok(ReferenceCapture {
        reference_items,
        current_items,
        partitions_read: count,
    })
}

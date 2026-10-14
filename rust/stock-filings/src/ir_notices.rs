//! G7 L2 producer (`stock-filings ir-notices`): the DART poll's IR notices, their documents read
//! ([`crate::dart_ir`]), one `events.v1` row each under `market=KR/source=dart_ir`
//! (`IR_SCHEDULED`) — the report calendar's confirmed earnings release.
//!
//! * **Input** — the `dart_list_poll` rows (`events.v1` `market=KR/source=dart_list_poll`,
//!   `DISCLOSURE_FILED`, `payload_json` `rcept_no` · `rcept_dt` · `report_nm`) whose filing name is
//!   an IR notice ([`is_ir_notice`]), corrections included, one per filing at its first sight.
//! * **Held** — a filing with a `dart_ir` row is not fetched again; a correction is its own filing
//!   and its own row (the calendar reads the latest notice of an instrument's IR).
//! * **Document** — OpenDART `document.xml`: a zip of the filing's XML files, read as UTF-8 (one
//!   that is not is recorded unread with why — never decoded by a guess). One call per filing under
//!   the run's budget; the key `DART_API_KEY` alone, from the env file the binary names. A
//!   transport failure or a status answer (not a zip) writes nothing: the next run asks again.
//! * **Row** — `available_at_ns` = `ingested_at_ns` = the document's receipt (`EXACT`);
//!   `occurred_at_ns` none (DART states no filing instant; the IR's own day and time are later
//!   than the receipt and live in the payload). Payload (sorted keys): read → `ir_day`, `ir_time`
//!   (KST `HH:MM`, null when not stated), `purpose`, `earnings`, `decided`, `corrected`,
//!   `corrects` (the corrected filing's day), `rcept_no`, `rcept_dt`, `report_nm`, `stock_code`
//!   (the poll's — what a reader keyed by ticker matches), `parser`; unread → the same filing keys
//!   and `unread` (why), quality `DEGRADED`.
//! * **Partition** — the receipt's KST year. Committed rows are never rewritten.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::path::Path;

use arrow::array::{Array, Int64Array, RecordBatch, StringArray};
use chrono::DateTime;
use chrono_tz::Asia::Seoul;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_analysis::ingest::read_committed;
use stock_domain::canonical::{
    EVENTS_DATASET, EventRow, events_batch, validate_events_batches, validate_partition,
};
use stock_domain::lake::events_partition_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema::EVENTS_V1;

use crate::dart_ir::{IR_PARSER_VERSION, IrNotice, is_ir_notice, parse};

/// The rows' source.
pub const SOURCE_ID: &str = "dart_ir";
/// The rows' kind.
pub const EVENT_KIND: &str = "IR_SCHEDULED";
/// The poll the notices are found in.
pub const POLL_SOURCE: &str = "dart_list_poll";
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock-filings-ir";
/// OpenDART's document endpoint.
pub const DOCUMENT_URL: &str = "https://opendart.fss.or.kr/api/document.xml";
const EVENTS_KEY: [&str; 1] = ["event_id"];

/// One IR notice the poll saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Polled {
    /// The symbol-master id (`KR-…`).
    pub instrument_id: String,
    /// DART's receipt number.
    pub rcept_no: String,
    /// DART's receipt date (`YYYYMMDD`).
    pub rcept_dt: String,
    /// DART's `stock_code` (the KRX ticker).
    pub stock_code: String,
    /// The filing name.
    pub report_nm: String,
    /// The poll's first sight of it, UTC ns.
    pub seen_ns: i64,
}

/// One row to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IrEvent {
    /// `dart_ir:<rcept_no>:IR_SCHEDULED:1`.
    pub event_id: String,
    /// The symbol-master id.
    pub instrument_id: String,
    /// The receipt number.
    pub rcept_no: String,
    /// The filing name.
    pub report_nm: String,
    /// The document's receipt, UTC ns.
    pub received_ns: i64,
    /// Canonical payload JSON (sorted keys, compact).
    pub payload_json: String,
    /// `HEALTHY` read, `DEGRADED` unread.
    pub quality: &'static str,
}

/// One partition's write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IrWrite {
    /// The partition below `events/`.
    pub partition: String,
    /// Rows offered.
    pub offered: usize,
    /// Rows added.
    pub added: usize,
    /// Rows already held (a filing written before).
    pub held: usize,
    /// The committed generation; 0 on a dry run or when nothing was added.
    pub generation: u64,
}

fn partition(year: i32, source: &str) -> String {
    events_partition_segment("KR", source, &format!("{year:04}"))
}

fn strings<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a StringArray, String> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .ok_or_else(|| format!("events.v1 column {name} missing or not text"))
}

fn ints<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a Int64Array, String> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
        .ok_or_else(|| format!("events.v1 column {name} missing or not Int64"))
}

/// The IR notices of the poll's partitions of `years` under the canonical lake `root`, one per
/// filing at its first sight, oldest receipt number first.
pub fn polled(root: &Path, years: &[i32]) -> Result<Vec<Polled>, String> {
    let mut by_filing: BTreeMap<String, Polled> = BTreeMap::new();
    for year in years {
        let segment = partition(*year, POLL_SOURCE);
        let Some((_, batches)) = read_committed(root, EVENTS_DATASET, &segment)
            .map_err(|e| format!("{segment}: {e}"))?
        else {
            continue;
        };
        for batch in &batches {
            let instruments = strings(batch, "instrument_id")?;
            let kinds = strings(batch, "event_kind")?;
            let payloads = strings(batch, "payload_json")?;
            let available = ints(batch, "available_at_ns")?;
            for row in 0..batch.num_rows() {
                if instruments.is_null(row)
                    || available.is_null(row)
                    || kinds.value(row) != "DISCLOSURE_FILED"
                {
                    continue;
                }
                let payload: Value = serde_json::from_str(payloads.value(row))
                    .map_err(|e| format!("{segment}: payload_json: {e}"))?;
                let text = |name: &str| {
                    payload[name]
                        .as_str()
                        .map(str::trim)
                        .unwrap_or_default()
                        .to_owned()
                };
                let (rcept_no, report_nm) = (text("rcept_no"), text("report_nm"));
                if rcept_no.is_empty() || !is_ir_notice(&report_nm) {
                    continue;
                }
                let seen_ns = available.value(row);
                by_filing
                    .entry(rcept_no.clone())
                    .and_modify(|held| held.seen_ns = held.seen_ns.min(seen_ns))
                    .or_insert(Polled {
                        instrument_id: instruments.value(row).to_owned(),
                        rcept_no,
                        rcept_dt: text("rcept_dt"),
                        stock_code: text("stock_code"),
                        report_nm,
                        seen_ns,
                    });
            }
        }
    }
    Ok(by_filing.into_values().collect())
}

/// The filings `dart_ir` holds a row of, over `years`.
pub fn held(root: &Path, years: &[i32]) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    for year in years {
        let segment = partition(*year, SOURCE_ID);
        let Some((_, batches)) = read_committed(root, EVENTS_DATASET, &segment)
            .map_err(|e| format!("{segment}: {e}"))?
        else {
            continue;
        };
        for batch in &batches {
            let ids = strings(batch, "source_event_id")?;
            out.extend((0..batch.num_rows()).map(|row| ids.value(row).to_owned()));
        }
    }
    Ok(out)
}

/// One filing's document from OpenDART (`document.xml`), its bytes as received. A transport
/// failure or a status other than 200 is an error that names neither the key nor the URL.
pub async fn fetch_document(
    client: &reqwest::Client,
    key: &str,
    rcept_no: &str,
) -> Result<Vec<u8>, String> {
    // The key and the receipt number are plain alphanumerics: no encoding to do.
    let response = client
        .get(format!(
            "{DOCUMENT_URL}?crtfc_key={key}&rcept_no={rcept_no}"
        ))
        .send()
        .await
        .map_err(|_| "DART_DOCUMENT_TRANSPORT".to_owned())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("DART_DOCUMENT_HTTP:{}", status.as_u16()));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|_| "DART_DOCUMENT_TRANSPORT".to_owned())
}

/// The document's files, oldest name first, each read as UTF-8 — `Err` when the answer is no
/// zip (OpenDART answers a status as XML: `DART_DOCUMENT_STATUS:<code>`, a fetch failure), else
/// the files with a file that is not UTF-8 as `Err(DOCUMENT_NOT_UTF8:<name>)`.
#[allow(clippy::type_complexity)]
pub fn read_archive(bytes: &[u8]) -> Result<Vec<(String, Result<String, String>)>, String> {
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        let text = String::from_utf8_lossy(bytes);
        let status = text
            .split_once("<status>")
            .and_then(|(_, rest)| rest.split_once("</status>"))
            .map_or("?", |(code, _)| code.trim());
        return Err(format!("DART_DOCUMENT_STATUS:{status}"));
    };
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|e| format!("DART_DOCUMENT_ZIP:{e}"))?;
        let name = file.name().to_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|e| format!("DART_DOCUMENT_ZIP:{e}"))?;
        let text = String::from_utf8(data).map_err(|_| format!("DOCUMENT_NOT_UTF8:{name}"));
        files.push((name, text));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

/// The notice of a document's files: the first file the form reads in, else why none did.
pub fn notice_of(files: &[(String, Result<String, String>)]) -> Result<IrNotice, String> {
    let mut why = "DOCUMENT_EMPTY".to_owned();
    for (_, text) in files {
        match text {
            Ok(text) => match parse(text) {
                Ok(notice) => return Ok(notice),
                Err(error) => why = error.to_string(),
            },
            Err(cause) => why.clone_from(cause),
        }
    }
    Err(why)
}

/// The row of one filing, read or unread (module doc).
pub fn event(polled: &Polled, read: &Result<IrNotice, String>, received_ns: i64) -> IrEvent {
    let mut payload = json!({
        "rcept_no": polled.rcept_no,
        "rcept_dt": polled.rcept_dt,
        "report_nm": polled.report_nm,
        "stock_code": polled.stock_code,
        "parser": IR_PARSER_VERSION,
    });
    let quality = match read {
        Ok(notice) => {
            payload["ir_day"] = json!(notice.day.to_string());
            payload["ir_time"] = json!(notice.time.map(|time| time.format("%H:%M").to_string()));
            payload["purpose"] = json!(notice.purpose);
            payload["earnings"] = json!(notice.earnings);
            payload["decided"] = json!(notice.decided.map(|day| day.to_string()));
            payload["corrected"] = json!(notice.corrected);
            payload["corrects"] = json!(notice.corrects.map(|day| day.to_string()));
            "HEALTHY"
        }
        Err(why) => {
            payload["unread"] = json!(why);
            "DEGRADED"
        }
    };
    IrEvent {
        event_id: format!("{SOURCE_ID}:{}:{EVENT_KIND}:1", polled.rcept_no),
        instrument_id: polled.instrument_id.clone(),
        rcept_no: polled.rcept_no.clone(),
        report_nm: polled.report_nm.clone(),
        received_ns,
        // serde_json's map is ordered: the canonical projection's sorted keys, compact.
        payload_json: payload.to_string(),
        quality,
    }
}

/// The KST year of an instant.
fn kst_year(at_ns: i64) -> i32 {
    use chrono::Datelike;
    DateTime::<chrono::Utc>::from_timestamp_nanos(at_ns)
        .with_timezone(&Seoul)
        .year()
}

/// Commits `events` onto the committed `dart_ir` partitions of their receipt years under the
/// canonical lake `root`; a filing already held is not written again. `dry_run` counts only.
pub fn commit(root: &Path, events: &[IrEvent], dry_run: bool) -> Result<Vec<IrWrite>, String> {
    let mut groups: BTreeMap<String, Vec<&IrEvent>> = BTreeMap::new();
    for event in events {
        groups
            .entry(partition(kst_year(event.received_ns), SOURCE_ID))
            .or_default()
            .push(event);
    }
    let mut out = Vec::new();
    for (segment, incoming) in groups {
        let committed = read_committed(root, EVENTS_DATASET, &segment)
            .map_err(|e| format!("{segment}: {e}"))?;
        let (prev, batches): (u64, Vec<RecordBatch>) = committed.unwrap_or((0, Vec::new()));
        let mut known = BTreeSet::new();
        for batch in &batches {
            let ids = strings(batch, "event_id")?;
            known.extend((0..batch.num_rows()).map(|row| ids.value(row).to_owned()));
        }
        let mut write = IrWrite {
            partition: segment.clone(),
            offered: incoming.len(),
            ..IrWrite::default()
        };
        let added: Vec<&IrEvent> = incoming
            .into_iter()
            .filter(|event| known.insert(event.event_id.clone()))
            .collect();
        write.held = write.offered - added.len();
        write.added = added.len();
        if added.is_empty() || dry_run {
            out.push(write);
            continue;
        }
        let digests: Vec<[u8; 32]> = added
            .iter()
            .map(|event| Sha256::digest(event.payload_json.as_bytes()).into())
            .collect();
        let rows: Vec<EventRow<'_>> = added
            .iter()
            .zip(&digests)
            .map(|(event, digest)| EventRow {
                event_id: &event.event_id,
                instrument_id: Some(&event.instrument_id),
                source_id: SOURCE_ID,
                source_event_id: &event.rcept_no,
                event_kind: EVENT_KIND,
                source_event_kind: Some(&event.report_nm),
                occurred_at_ns: None,
                available_at_ns: Some(event.received_ns),
                available_date: None,
                availability_policy: "EXACT",
                ingested_at_ns: event.received_ns,
                revision: 1,
                supersedes: None,
                payload_json: &event.payload_json,
                payload_sha256: digest,
                quality: event.quality,
            })
            .collect();
        let batch = events_batch(&rows).map_err(|e| format!("{segment}: {e}"))?;
        let mut next = batches;
        next.push(batch);
        validate_events_batches(&next).map_err(|e| format!("{segment}: {e}"))?;
        validate_partition(EVENTS_DATASET, &segment, &next)
            .map_err(|e| format!("{segment}: {e}"))?;
        let source_revisions = vec![
            format!("parser:{IR_PARSER_VERSION}"),
            "source:opendart document.xml".to_owned(),
        ];
        let manifest = commit_partition(&CommitRequest {
            root,
            dataset: EVENTS_DATASET,
            partition: &segment,
            batches: &next,
            schema_version: EVENTS_V1,
            key_columns: &EVENTS_KEY,
            expected_prev: prev,
            writer_id: WRITER_ID,
            source_revisions: &source_revisions,
            heartbeat_rows: None,
        })
        .map_err(|e| format!("{segment}: {e}"))?;
        write.generation = manifest.generation();
        out.push(write);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Polled, event, notice_of, read_archive};
    use crate::dart_ir::parse;

    fn polled() -> Polled {
        Polled {
            instrument_id: "KR-000012330".to_owned(),
            rcept_no: "20261013800231".to_owned(),
            rcept_dt: "20261013".to_owned(),
            stock_code: "012330".to_owned(),
            report_nm: "기업설명회(IR)개최(안내공시)".to_owned(),
            seen_ns: 1,
        }
    }

    fn fixture(name: &str) -> String {
        let path = format!(
            "{}/tests/fixtures/dart_ir/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// A read notice's row: its id, the IR's day and time in the payload with sorted keys,
    /// healthy.
    #[test]
    fn a_read_notice_is_one_healthy_row() {
        let read = parse(&fixture("20261013800231.html")).map_err(|e| e.to_string());
        let row = event(&polled(), &read, 7);
        assert_eq!(row.event_id, "dart_ir:20261013800231:IR_SCHEDULED:1");
        assert_eq!(row.quality, "HEALTHY");
        assert_eq!(
            row.payload_json,
            "{\"corrected\":false,\"corrects\":null,\"decided\":\"2026-10-13\",\
             \"earnings\":true,\"ir_day\":\"2026-10-30\",\"ir_time\":\"10:10\",\
             \"parser\":\"dart-ir.2026-10-14.2\",\"purpose\":\"2026년 3분기 경영실적 발표\",\
             \"rcept_dt\":\"20261013\",\"rcept_no\":\"20261013800231\",\
             \"report_nm\":\"기업설명회(IR)개최(안내공시)\",\"stock_code\":\"012330\"}"
        );
    }

    /// The first file that reads gives the notice; none reading is an unread row saying why; a
    /// status answer is no archive.
    #[test]
    fn an_unread_document_says_why() {
        let files = vec![
            (
                "a.xml".to_owned(),
                Err("DOCUMENT_NOT_UTF8:a.xml".to_owned()),
            ),
            ("b.xml".to_owned(), Ok("<TABLE></TABLE>".to_owned())),
        ];
        let read = notice_of(&files);
        assert_eq!(
            read,
            Err("IR_DAY_ROW_MISSING: no 일시 및 장소 · 일시 row".to_owned())
        );
        let row = event(&polled(), &read, 7);
        assert_eq!(row.quality, "DEGRADED");
        assert!(row.payload_json.contains("\"unread\":\"IR_DAY_ROW_MISSING"));
        assert_eq!(
            read_archive(b"<result><status>013</status><message>no data</message></result>"),
            Err("DART_DOCUMENT_STATUS:013".to_owned())
        );
    }
}

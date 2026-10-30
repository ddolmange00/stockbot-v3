//! G7 L2 producer (`stock-filings ir-notices`): the DART poll's IR notices, their documents read
//! ([`crate::dart_ir`]), one `events.v1` row each under `market=KR/source=dart_ir`
//! (`IR_SCHEDULED`) — the report calendar's confirmed earnings release.
//!
//! * **Input** — the `dart_list_poll` rows (`events.v1` `market=KR/source=dart_list_poll`,
//!   `DISCLOSURE_FILED`, `payload_json` `rcept_no` · `rcept_dt` · `report_nm`) whose filing name is
//!   an IR notice ([`is_ir_notice`]), corrections included, one per filing at its first sight.
//! * **Held** — a filing with a `dart_ir` row is not fetched again; a correction is its own filing
//!   and its own row (the calendar reads the latest notice of an instrument's IR).
//! * **Document** — OpenDART `document.xml`: a zip of the filing's XML files, each read as UTF-8,
//!   else as EUC-KR (the Python readers' CP949 fallback; WHATWG euc-kr is its superset) — a
//!   replacement character recorded (`decoded` `EUC-KR_LOSSY`, `decode_cause`
//!   `DISCLOSURE_DOCUMENT_DECODED_LOSSY`), never hidden; the payload keeps the response's `document_sha256`.
//!   One call per filing under the run's budget; the key `DART_API_KEY` alone, from the env file
//!   the binary names. A transport failure or a status answer (not a zip) writes nothing: the next
//!   run asks again.
//! * **Row** — `available_at_ns` = `ingested_at_ns` = the document's receipt (`EXACT`);
//!   `occurred_at_ns` none (DART states no filing instant; the IR's own day and time are later
//!   than the receipt and live in the payload). Payload (sorted keys): read → `ir_day`, `ir_time`
//!   (KST `HH:MM`, null when not stated), `purpose`, `earnings`, `decided`, `corrected`,
//!   `corrects` (the corrected filing's day), `rcept_no`, `rcept_dt`, `report_nm`, `stock_code`
//!   (the poll's — what a reader keyed by ticker matches), `parser`, `decoded`, `document_sha256`;
//!   unread → the same filing keys and `unread` (why), quality `DEGRADED`.
//! * **Partition** — the receipt's KST year. Committed rows are never rewritten.
//! * **Revision** — `0`, superseding nothing: each row is the first statement of its filing (a
//!   correction is its own filing and row), and `events.v1` refuses a later revision without
//!   the row it replaces (`stock_domain::canonical` `validate_revision`). The id ends in the
//!   revision, as every events producer's (`…:IR_SCHEDULED:0`). Until 2026-10-30 the rows said
//!   revision 1 and every commit was refused (`ir-notices` exit 3 from 10-26 on): nothing was
//!   ever written under `source=dart_ir`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read as _};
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
/// Every row's revision (module doc, "Revision").
pub const REVISION: u32 = 0;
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
    /// `dart_ir:<rcept_no>:IR_SCHEDULED:0` (module doc, "Revision").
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
        .map_err(transport_failure)?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "DISCLOSURE_DART_DOCUMENT_HTTP{{status={}}}",
            status.as_u16()
        ));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(transport_failure)
}

/// A `document.xml` request without an HTTP answer: logged ([`crate::transport::log`]), counted
/// as `DISCLOSURE_DART_DOCUMENT_TRANSPORT`.
fn transport_failure(error: reqwest::Error) -> String {
    const CODE: &str = "DISCLOSURE_DART_DOCUMENT_TRANSPORT";
    crate::transport::log(CODE, error);
    CODE.to_owned()
}

/// How a document file's bytes were read as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoded {
    /// UTF-8.
    Utf8,
    /// EUC-KR, every byte mapped.
    EucKr,
    /// EUC-KR with a replacement character: some text is lost (`DISCLOSURE_DOCUMENT_DECODED_LOSSY`).
    EucKrLossy,
}

impl Decoded {
    /// The payload's `decoded` code.
    pub const fn code(self) -> &'static str {
        match self {
            Decoded::Utf8 => "UTF-8",
            Decoded::EucKr => "EUC-KR",
            Decoded::EucKrLossy => "EUC-KR_LOSSY",
        }
    }
}

/// One file of a document's archive, as text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveFile {
    /// Its name in the archive.
    pub name: String,
    /// Its text.
    pub text: String,
    /// How its bytes were read.
    pub decoded: Decoded,
}

/// `bytes` as text: UTF-8, else EUC-KR (module doc).
pub fn decode(bytes: &[u8]) -> (String, Decoded) {
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), Decoded::Utf8),
        Err(_) => {
            let (text, lossy) = encoding_rs::EUC_KR.decode_without_bom_handling(bytes);
            let decoded = if lossy {
                Decoded::EucKrLossy
            } else {
                Decoded::EucKr
            };
            (text.into_owned(), decoded)
        }
    }
}

/// The response's digest (`document_sha256`): SHA-256 of the bytes as received, hex.
pub fn document_sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The document's files, oldest name first, each as text ([`decode`]) — `Err` when the answer is
/// no zip (OpenDART answers a status as XML: `DISCLOSURE_DART_DOCUMENT_STATUS{status=<code>}`, a fetch failure).
pub fn read_archive(bytes: &[u8]) -> Result<Vec<ArchiveFile>, String> {
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        let text = String::from_utf8_lossy(bytes);
        let status = text
            .split_once("<status>")
            .and_then(|(_, rest)| rest.split_once("</status>"))
            .map_or("?", |(code, _)| code.trim());
        return Err(format!(
            "DISCLOSURE_DART_DOCUMENT_STATUS{{status={status}}}"
        ));
    };
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|_| "DISCLOSURE_DART_DOCUMENT_ZIP".to_owned())?;
        let name = file.name().to_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|_| "DISCLOSURE_DART_DOCUMENT_ZIP".to_owned())?;
        let (text, decoded) = decode(&data);
        files.push(ArchiveFile {
            name,
            text,
            decoded,
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// A document read: the notice of the first file the form reads in, with how that file was
/// decoded — else why none did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    /// The notice, or why none.
    pub notice: Result<IrNotice, String>,
    /// How the file read was decoded (none when no file read).
    pub decoded: Option<Decoded>,
}

/// The notice of a document's files ([`Read`]).
pub fn notice_of(files: &[ArchiveFile]) -> Read {
    let mut why = "DISCLOSURE_DOCUMENT_EMPTY".to_owned();
    for file in files {
        match parse(&file.text) {
            Ok(notice) => {
                return Read {
                    notice: Ok(notice),
                    decoded: Some(file.decoded),
                };
            }
            Err(error) => why = error.to_string(),
        }
    }
    Read {
        notice: Err(why),
        decoded: None,
    }
}

/// The row of one filing, read or unread (module doc), from its response's digest.
pub fn event(polled: &Polled, read: &Read, document_sha256: &str, received_ns: i64) -> IrEvent {
    let mut payload = json!({
        "rcept_no": polled.rcept_no,
        "rcept_dt": polled.rcept_dt,
        "report_nm": polled.report_nm,
        "stock_code": polled.stock_code,
        "parser": IR_PARSER_VERSION,
        "document_sha256": document_sha256,
    });
    if let Some(decoded) = read.decoded {
        payload["decoded"] = json!(decoded.code());
        if decoded == Decoded::EucKrLossy {
            payload["decode_cause"] = json!("DISCLOSURE_DOCUMENT_DECODED_LOSSY");
        }
    }
    let quality = match &read.notice {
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
        event_id: format!("{SOURCE_ID}:{}:{EVENT_KIND}:{REVISION}", polled.rcept_no),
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
                revision: REVISION,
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
    use super::{
        ArchiveFile, Decoded, Polled, Read, commit, decode, document_sha256, event, held,
        notice_of, read_archive,
    };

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

    /// A fixture filing's OpenDART answer, as received.
    fn answer(rcept_no: &str) -> Vec<u8> {
        let path = format!(
            "{}/tests/fixtures/dart_ir/{rcept_no}.zip",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// The whole path on a real answer: the zip read, its file decoded (UTF-8), the form read, one
    /// healthy row — its id, the IR's day and time, the decoding and the answer's digest in the
    /// payload with sorted keys.
    #[test]
    fn a_read_notice_is_one_healthy_row() {
        let bytes = answer("20261013800231");
        let read = notice_of(&read_archive(&bytes).expect("a zip"));
        assert_eq!(read.decoded, Some(Decoded::Utf8));
        let digest = document_sha256(&bytes);
        assert_eq!(
            digest, "ea632681b8288819a2c244a8fd2c8e7f27dc481cf325782955ff5a70e9079e0c",
            "the lead's manifest of the fetch (2026-10-14)"
        );
        let row = event(&polled(), &read, "ab", 7);
        assert_eq!(row.event_id, "dart_ir:20261013800231:IR_SCHEDULED:0");
        assert_eq!(row.quality, "HEALTHY");
        assert_eq!(
            row.payload_json,
            "{\"corrected\":false,\"corrects\":null,\"decided\":\"2026-10-13\",\
             \"decoded\":\"UTF-8\",\"document_sha256\":\"ab\",\"earnings\":true,\
             \"ir_day\":\"2026-10-30\",\"ir_time\":\"10:10\",\
             \"parser\":\"dart-ir.2026-10-14.2\",\"purpose\":\"2026년 3분기 경영실적 발표\",\
             \"rcept_dt\":\"20261013\",\"rcept_no\":\"20261013800231\",\
             \"report_nm\":\"기업설명회(IR)개최(안내공시)\",\"stock_code\":\"012330\"}"
        );
    }

    /// No file reading is an unread row saying why; a status answer is no archive.
    #[test]
    fn an_unread_document_says_why() {
        let files = vec![ArchiveFile {
            name: "a.xml".to_owned(),
            text: "<TABLE></TABLE>".to_owned(),
            decoded: Decoded::Utf8,
        }];
        let read = notice_of(&files);
        assert_eq!(
            read,
            Read {
                notice: Err("DISCLOSURE_IR_DAY_ROW_MISSING".to_owned()),
                decoded: None,
            }
        );
        let row = event(&polled(), &read, "ab", 7);
        assert_eq!(row.quality, "DEGRADED");
        assert!(
            row.payload_json
                .contains("\"unread\":\"DISCLOSURE_IR_DAY_ROW_MISSING\"")
        );
        assert_eq!(
            read_archive(b"<result><status>013</status><message>no data</message></result>"),
            Err("DISCLOSURE_DART_DOCUMENT_STATUS{status=013}".to_owned())
        );
    }

    /// UTF-8 as it is; EUC-KR when not UTF-8; a byte EUC-KR cannot map is lossy, and the row
    /// says so.
    #[test]
    fn a_document_not_in_utf8_reads_as_euc_kr_and_a_loss_is_recorded() {
        let label = "1. 일시 및 장소";
        assert_eq!(decode(label.as_bytes()), (label.to_owned(), Decoded::Utf8));
        let (euc_kr, _, _) = encoding_rs::EUC_KR.encode(label);
        assert_eq!(decode(&euc_kr), (label.to_owned(), Decoded::EucKr));
        assert_eq!(decode(&[0xFF, 0xFF]).1, Decoded::EucKrLossy);
        let lossy = Read {
            notice: Err("DISCLOSURE_IR_DAY_ROW_MISSING".to_owned()),
            decoded: Some(Decoded::EucKrLossy),
        };
        let row = event(&polled(), &lossy, "ab", 7);
        assert!(
            row.payload_json
                .contains("\"decode_cause\":\"DISCLOSURE_DOCUMENT_DECODED_LOSSY\"")
        );
    }

    /// The rows commit: revision 0 superseding nothing passes the `events.v1` contract the lake
    /// checks (a revision 1 without the row it replaces was refused, 2026-10-26..30), the filing
    /// is held after it, and the same filing again adds nothing.
    #[test]
    fn a_notice_commits_as_revision_zero_and_is_held_after() {
        use arrow::array::{Array, StringArray, UInt32Array};
        use stock_analysis::ingest::read_committed;

        let root = std::env::temp_dir().join(format!(
            "sf-ir-notices-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&root).expect("scratch lake");
        let bytes = answer("20261013800231");
        let read = notice_of(&read_archive(&bytes).expect("a zip"));
        // 2026-10-24 09:00 KST.
        let received = 1_792_800_000 * 1_000_000_000;
        let row = event(&polled(), &read, &document_sha256(&bytes), received);

        let first = commit(&root, std::slice::from_ref(&row), false).expect("committed");
        assert_eq!(first.len(), 1);
        assert_eq!(
            (first[0].partition.as_str(), first[0].added, first[0].held),
            ("market=KR/source=dart_ir/period=2026", 1, 0)
        );
        assert!(first[0].generation > 0);
        let (_, batches) = read_committed(&root, super::EVENTS_DATASET, &first[0].partition)
            .expect("read")
            .expect("a generation");
        let batch = &batches[0];
        let column = |name: &str| batch.column_by_name(name).expect(name);
        let revision = column("revision");
        let revision = revision
            .as_any()
            .downcast_ref::<UInt32Array>()
            .expect("u32 revision");
        let ids = column("event_id");
        let ids = ids.as_any().downcast_ref::<StringArray>().expect("ids");
        assert_eq!(revision.value(0), 0);
        assert!(column("supersedes").is_null(0));
        assert_eq!(ids.value(0), "dart_ir:20261013800231:IR_SCHEDULED:0");
        assert!(
            held(&root, &[2026])
                .expect("held")
                .contains("20261013800231")
        );

        let again = commit(&root, std::slice::from_ref(&row), false).expect("again");
        assert_eq!(
            (again[0].added, again[0].held, again[0].generation),
            (0, 1, 0)
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

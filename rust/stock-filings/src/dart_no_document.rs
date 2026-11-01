//! DART's "no document" answer to `document.xml`: a filing the list names whose file OpenDART does
//! not serve answers a status instead of a zip — `013` (조회된 데이타가 없습니다) or `014` (파일이
//! 존재하지 않습니다, `stock_analysis::company_kr::dart_metrics::NO_DATA_STATUSES`). That is DART's
//! answer about the filing, not a failed read: the provider-cache fetchers of `document.xml`
//! (`dart-business`, `dart-risk`, `dart-dilution`) count it apart from their failures
//! (`no_document`, in the run's receipt) and do not exit non-zero for it.
//!
//! * **Marker** — each such answer leaves `nodoc_<rcept_no>` (provider cache `source=dart`, kind
//!   `nodoc`): the receipt, its company, name and day, and DART's status. A receipt whose marker
//!   is younger than [`NO_DOCUMENT_DAYS`] is not asked again (counted `no_document_held`); an
//!   older one is asked again, so a file DART serves later is read.
//! * **Readers** — the marker is the fetchers' alone. The producers read `bizdoc_`, `riskdoc_` and
//!   `dilutiondoc_` only, so a filing without a file never reads as a report without a business
//!   section, a segment table or a risk section.
//! * A status other than these (`020`, `800`, an unreadable answer) stays a failure, asked again
//!   the next run.

use std::collections::HashMap;
use std::path::Path;

use serde_json::json;
use stock_analysis::company_kr::dart_metrics::NO_DATA_STATUSES;
use stock_analysis::provider_cache::{CacheRow, entries, entry};

use crate::ir_notices::{ArchiveFile, read_archive};

/// A marker this many days old is asked again.
pub const NO_DOCUMENT_DAYS: i64 = 7;
/// The markers' provider-cache kind.
pub const KIND: &str = "nodoc";

const DAY_NS: i64 = 86_400_000_000_000;

/// The marker's cache key.
pub fn key(receipt: &str) -> String {
    format!("{KIND}_{receipt}")
}

/// DART's status when a [`read_archive`] refusal is its "no document" answer (module doc), else
/// `None` (a failure).
pub fn status(why: &str) -> Option<&'static str> {
    let code = why
        .strip_prefix("DISCLOSURE_DART_DOCUMENT_STATUS{status=")?
        .strip_suffix('}')?;
    NO_DATA_STATUSES.into_iter().find(|status| *status == code)
}

/// What a `document.xml` answer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Document {
    /// The archive's files.
    Files(Vec<ArchiveFile>),
    /// DART has no document of the filing (its status): counted, marked, not a failure.
    Missing(&'static str),
    /// Anything else, with why: a failure, asked again the next run.
    Failed(String),
}

/// The answer's bytes read ([`read_archive`]) and told apart (module doc).
pub fn read(bytes: &[u8]) -> Document {
    match read_archive(bytes) {
        Ok(files) => Document::Files(files),
        Err(why) => status(&why).map_or(Document::Failed(why), Document::Missing),
    }
}

/// The marker row of a filing DART answered `status` for (the filing's company, listed name and
/// receipt day as the fetcher knows them).
///
/// # Errors
///
/// A key the cache refuses.
pub fn marker(
    receipt: &str,
    corp: &str,
    name: &str,
    day: &str,
    status: &str,
    writer: &str,
    now_ns: i64,
) -> Result<CacheRow, String> {
    let record = json!({"rcept_no": receipt, "corp_code": corp, "report_nm": name,
        "rcept_dt": day, "status": status});
    entry("dart", &key(receipt), record.to_string(), writer, now_ns).map_err(|e| e.to_string())
}

/// The marked receipts: receipt → when the marker was written (UTC ns).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashMap<String, i64>, String> {
    let mut out = HashMap::new();
    let prefix = format!("{KIND}_");
    for row in entries(lake, "dart", KIND) {
        let row = row.map_err(|e| format!("provider_cache {KIND}: {e}"))?;
        if let Some(receipt) = row.cache_key.strip_prefix(&prefix) {
            out.insert(receipt.to_owned(), row.written_at_ns);
        }
    }
    Ok(out)
}

/// Whether `receipt` has a marker younger than [`NO_DOCUMENT_DAYS`] at `now_ns` (not asked
/// again).
pub fn fresh(held: &HashMap<String, i64>, receipt: &str, now_ns: i64) -> bool {
    held.get(receipt)
        .is_some_and(|at| now_ns - at < NO_DOCUMENT_DAYS * DAY_NS)
}

#[cfg(test)]
mod tests {
    use stock_analysis::provider_cache::{entries, put};

    use super::{DAY_NS, Document, NO_DOCUMENT_DAYS, fresh, held, key, marker, read, status};

    /// DART's `013` and `014` answers are "no document"; another status, an unreadable answer, a
    /// broken zip and an HTTP refusal are failures.
    #[test]
    fn no_document_is_dart_013_or_014_alone() {
        let answer = |code: &str| {
            format!(
                "<result><status>{code}</status><message>파일이 존재하지 않습니다</message></result>"
            )
        };
        assert_eq!(read(answer("014").as_bytes()), Document::Missing("014"));
        assert_eq!(read(answer("013").as_bytes()), Document::Missing("013"));
        assert_eq!(
            read(answer("020").as_bytes()),
            Document::Failed("DISCLOSURE_DART_DOCUMENT_STATUS{status=020}".to_owned())
        );
        assert_eq!(
            read(b"not a zip"),
            Document::Failed("DISCLOSURE_DART_DOCUMENT_STATUS{status=?}".to_owned())
        );
        assert_eq!(status("DISCLOSURE_DART_DOCUMENT_ZIP"), None);
        assert_eq!(status("DISCLOSURE_DART_DOCUMENT_HTTP{status=404}"), None);
        assert_eq!(status("DISCLOSURE_DART_DOCUMENT_TRANSPORT"), None);
        assert_eq!(status("DISCLOSURE_DART_DOCUMENT_STATUS{status=0140}"), None);
    }

    /// A marker is written under its own kind (no producer reads it), read back with when it was
    /// written, and holds the receipt for [`NO_DOCUMENT_DAYS`] only.
    #[test]
    fn a_marker_holds_its_receipt_for_a_week() {
        let lake = std::env::temp_dir().join(format!(
            "sf-dart-nodoc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&lake).expect("scratch lake");
        let now = 1_800_000_000_000_000_000_i64;
        let old = now - NO_DOCUMENT_DAYS * DAY_NS;
        let rows = vec![
            marker(
                "20260320000400",
                "00164779",
                "사업보고서 (2025.12)",
                "20260320",
                "014",
                "test",
                now - DAY_NS,
            )
            .expect("a marker"),
            marker(
                "20250320000500",
                "00164742",
                "사업보고서 (2024.12)",
                "20250320",
                "014",
                "test",
                old,
            )
            .expect("a marker"),
        ];
        assert_eq!(rows[0].kind, "nodoc");
        assert_eq!(rows[0].cache_key, key("20260320000400"));
        put(&lake, rows, now).expect("the cache takes the markers");
        let marked = held(&lake).expect("the markers read back");
        let none: Vec<_> = ["bizdoc", "riskdoc", "dilutiondoc"]
            .iter()
            .flat_map(|kind| entries(&lake, "dart", kind))
            .collect();
        let _ = std::fs::remove_dir_all(&lake);
        assert_eq!(marked.len(), 2);
        assert!(fresh(&marked, "20260320000400", now));
        assert!(
            !fresh(&marked, "20250320000500", now),
            "a week old: asked again"
        );
        assert!(!fresh(&marked, "20260101000001", now), "never marked");
        assert!(none.is_empty(), "no producer's kind holds a marker");
    }
}

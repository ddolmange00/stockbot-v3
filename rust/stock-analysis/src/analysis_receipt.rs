//! The company analysis batch receipt (`company-us --json` · `company-kr --json`), written as the
//! batch goes (lead 2026-10-18): a batch cut off by its caller's time limit or a crash still names
//! every document it stored. One format for both markets; the schema names the market
//! ([`crate::company_us::receipt::SCHEMA`] · [`crate::company_kr::RECEIPT_SCHEMA`]).
//!
//! JSON lines, each appended and flushed to the file before the next document is assembled:
//!
//! * the first line `{"kind": "start", "schema", "cutoff_ns", "mode"}`;
//! * one line a requested ticker, written after its store answered — `{"kind": "document",
//!   "symbol", "analysis_id", "analysis_revision", "evidence_set_id", "pit_cutoff", "written",
//!   "health", "not_assembled", "missing_capabilities", "bytes"}` (KR adds `name`), or
//!   `{"kind": "document", "symbol", "error"}` (KR also `{"kind": "document", "symbol",
//!   "not_analyzed"}` — a class share without its issuer's filings) — so the row of a stored
//!   document never precedes its commit;
//! * the last line `{"kind": "done", "documents", "failed"}`, only when every ticker has its row;
//!   or, when the batch reached its caller's `--deadline-ns` first, `{"kind": "stopped", "reason":
//!   "deadline", "documents", "failed", "unreached"}` — the tickers not started, in batch order.
//!
//! A receipt without the `done` line was stopped or cut off: the tickers without a row were not
//! answered (`scripts/ops/data_jobs/company_analysis.py` fails their jobs as interrupted and asks
//! for them again the same day; the rows written stand).

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use serde_json::Value;

/// A receipt being written: [`Receipt::create`], then [`Receipt::document`] per ticker, then
/// [`Receipt::finish`].
#[derive(Debug)]
pub struct Receipt {
    file: File,
    documents: usize,
}

impl Receipt {
    /// Creates (truncates) `path` and writes the start line naming `schema`.
    ///
    /// # Errors
    ///
    /// The file cannot be created or written.
    pub fn create(path: &Path, schema: &str, cutoff_ns: i64, mode: &str) -> io::Result<Receipt> {
        let mut receipt = Receipt {
            file: File::create(path)?,
            documents: 0,
        };
        receipt.line(&serde_json::json!({
            "kind": "start", "schema": schema, "cutoff_ns": cutoff_ns, "mode": mode,
        }))?;
        Ok(receipt)
    }

    /// One line, written through to the file (the `File` holds no buffer of its own).
    fn line(&mut self, value: &Value) -> io::Result<()> {
        let mut text = serde_json::to_string(value).map_err(io::Error::other)?;
        text.push('\n');
        self.file.write_all(text.as_bytes())?;
        self.file.flush()
    }

    /// Appends one ticker's row (`row` is an object; its `kind` becomes `document`).
    ///
    /// # Errors
    ///
    /// `row` is not an object; the file cannot be written.
    pub fn document(&mut self, row: Value) -> io::Result<()> {
        let Value::Object(mut map) = row else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a receipt row is an object",
            ));
        };
        map.insert("kind".to_string(), Value::from("document"));
        self.line(&Value::Object(map))?;
        self.documents += 1;
        Ok(())
    }

    /// The rows written so far.
    pub fn documents(&self) -> usize {
        self.documents
    }

    /// Writes the `done` line: every requested ticker has its row, `failed` of them failed.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn finish(mut self, failed: usize) -> io::Result<()> {
        let documents = self.documents;
        self.line(&serde_json::json!({
            "kind": "done", "documents": documents, "failed": failed,
        }))
    }

    /// Writes the `stopped` line instead of `done`: the batch reached its deadline before
    /// `unreached` (not started, in batch order); `failed` of the rows written failed.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn stop(mut self, failed: usize, unreached: &[String]) -> io::Result<()> {
        let documents = self.documents;
        self.line(&serde_json::json!({
            "kind": "stopped", "reason": "deadline", "documents": documents, "failed": failed,
            "unreached": unreached,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("sa-receipt-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }

    fn lines(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .expect("receipt")
            .lines()
            .map(|line| serde_json::from_str(line).expect("one JSON object a line"))
            .collect()
    }

    /// A receipt dropped before `finish` (the batch cut off) holds the start line and every row
    /// written so far, each readable at once, and no `done` line.
    #[test]
    fn a_cut_off_receipt_keeps_every_row_written_and_has_no_done_line() {
        let dir = temp("cut");
        let path = dir.0.join("us_batch.receipt.json");
        let mut receipt = Receipt::create(
            &path,
            crate::company_us::receipt::SCHEMA,
            1_792_048_863_123_456_000,
            "commit",
        )
        .expect("create");
        receipt
            .document(serde_json::json!({
                "symbol": "AAPL", "analysis_id": "analysis_a", "written": "added",
            }))
            .expect("row");
        // Readable before the batch goes on: the row is in the file, not in a buffer.
        let early = lines(&path);
        assert_eq!(early.len(), 2);
        assert_eq!(early[1]["kind"], "document");
        assert_eq!(early[1]["symbol"], "AAPL");
        receipt
            .document(serde_json::json!({"symbol": "MSFT", "error": "invalid lake data"}))
            .expect("row");
        assert_eq!(receipt.documents(), 2);
        drop(receipt);
        let read = lines(&path);
        assert_eq!(read[0]["kind"], "start");
        assert_eq!(read[0]["schema"], crate::company_us::receipt::SCHEMA);
        assert_eq!(read[0]["cutoff_ns"], 1_792_048_863_123_456_000_i64);
        assert_eq!(read[0]["mode"], "commit");
        assert_eq!(read.len(), 3);
        assert!(read.iter().all(|line| line["kind"] != "done"));
    }

    /// A finished receipt ends with the `done` line and its counts; a row that is not an object
    /// is refused and not counted.
    #[test]
    fn a_finished_receipt_ends_with_the_done_line() {
        let dir = temp("done");
        let path = dir.0.join("r.json");
        let mut receipt = Receipt::create(&path, crate::company_kr::RECEIPT_SCHEMA, 1, "dry-run")
            .expect("create");
        receipt
            .document(serde_json::json!({"symbol": "AAPL", "written": "dry-run"}))
            .expect("row");
        assert!(receipt.document(Value::from("AAPL")).is_err());
        receipt.finish(0).expect("finish");
        let read = lines(&path);
        assert_eq!(read.len(), 3);
        assert_eq!(
            read[2],
            serde_json::json!({"kind": "done", "documents": 1, "failed": 0})
        );
        // Created again, the receipt starts over (an earlier run's rows never stand).
        let again = Receipt::create(&path, "x", 2, "commit").expect("create");
        drop(again);
        assert_eq!(lines(&path).len(), 1);
    }

    /// A batch stopped at its deadline ends with the `stopped` line naming the tickers it did
    /// not start — never a `done` line (the caller asks for those again).
    #[test]
    fn a_stopped_receipt_names_the_unreached_tickers_and_has_no_done_line() {
        let dir = temp("stopped");
        let path = dir.0.join("r.json");
        let mut receipt = Receipt::create(&path, crate::company_us::receipt::SCHEMA, 1, "commit")
            .expect("create");
        receipt
            .document(serde_json::json!({"symbol": "AAPL", "written": "added"}))
            .expect("row");
        receipt
            .stop(0, &["MSFT".to_string(), "NVDA".to_string()])
            .expect("stop");
        let read = lines(&path);
        assert_eq!(read.len(), 3);
        assert_eq!(
            read[2],
            serde_json::json!({"kind": "stopped", "reason": "deadline", "documents": 1,
                               "failed": 0, "unreached": ["MSFT", "NVDA"]})
        );
        assert!(read.iter().all(|line| line["kind"] != "done"));
    }
}

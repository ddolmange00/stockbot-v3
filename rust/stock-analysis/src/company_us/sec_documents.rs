//! The SEC filing documents the company analysis reads (disclosures' primary documents and EX-99
//! exhibits, the supply filings' documents) — the one seam to the US filing-document dataset the
//! SEC collection of FINAL-FORM T4.1-A adds (SEC accession `filing_documents`: disclosures' newest
//! 12, supply 18, 10-K / 10-Q 4). Until that dataset lands [`read`] answers `None` and every reader
//! states its part pending ([`super::pending`] with [`NOT_COLLECTED`]), never "no document".
//!
//! What a reader needs of each accession ([`Document`]): the primary document's text as stored
//! (HTML / XHTML / XML / text, decoded `utf-8` with replacement — the Python's
//! `bytes.decode("utf-8", "replace")`; a Form 144's XML raw, its fields are read from the tags), the
//! EX-99 exhibits kept with an event filing (their file names and text, at most two, each cut to
//! 200,000 characters — `sec_filing_index.exhibit_urls`), and why there is none (the fetch failed —
//! `FETCH_FAILED`; not fetched — beyond the collector's budget or not yet).

use std::collections::HashMap;

/// The cause of a part whose documents are not collected yet.
pub const NOT_COLLECTED: &str = "SEC_FILING_DOCUMENTS_NOT_COLLECTED";

/// One accession's documents (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Document {
    /// Fetched: the primary document's text and the EX-99 exhibits kept with it
    /// (`(file name, text)`, the index page's order).
    Kept {
        /// The primary document.
        primary: String,
        /// The exhibits.
        exhibits: Vec<(String, String)>,
    },
    /// The collector's fetch failed.
    Failed,
    /// Not fetched (outside the collector's budget, or not yet).
    NotFetched,
}

/// The documents of `cik`'s `accessions` held by the cutoff; `None` while the dataset is not
/// collected (module doc).
pub fn read(
    _lakes: super::Lakes<'_>,
    _cik: i64,
    _accessions: &[&str],
    _cutoff_ns: i64,
) -> Option<HashMap<String, Document>> {
    None
}

/// The words of a part whose documents are not collected yet.
pub fn not_collected_note(what: &str) -> String {
    format!(
        "{NOT_COLLECTED}: {what} SEC 원문 데이터셋 수집 전(FINAL-FORM T4.1-A — accession filing_documents)"
    )
}

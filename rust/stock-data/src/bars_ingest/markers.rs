//! Lineage markers of a `bars` generation: which sessions a source collected (`coverage:`) and
//! what a requested bar that is not a row was (`bar-status:`).
//!
//! `bars.v1` price columns are non-nullable, so "requested and did not trade" and "requested and
//! not received" cannot be rows; the generation's own `source_revisions` carries them, beside the
//! `id-scheme:` entry, so a lake reader needs no job record (`IMP-50-DATA.md` §8). The reader side
//! is `stock-host` `composition/lake_daily.rs`; these are the writer's formats and the parse the
//! collectors use against a committed generation.

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use super::IngestError;
use super::pyrepr::str_repr;

/// `coverage:` prefix.
pub const COVERAGE_MARKER_PREFIX: &str = "coverage:";
/// `bar-status:` prefix.
pub const BAR_STATUS_MARKER_PREFIX: &str = "bar-status:";
/// The coverage scope of a whole board.
pub const COVERAGE_SCOPE_ALL: &str = "ALL";
/// Requested, and it did not trade.
pub const BAR_STATUS_NO_TRADE: &str = "NO_TRADE";
/// Requested, and not received.
pub const BAR_STATUS_MISSING: &str = "MISSING";
/// The statuses a marker may state, sorted (the order Python prints them in).
pub const BAR_STATUSES: [&str; 2] = [BAR_STATUS_MISSING, BAR_STATUS_NO_TRADE];

/// `coverage:<tf>:<date>:<source_id>:<scope>`.
pub fn coverage_marker(timeframe: &str, date_iso: &str, source_id: &str, scope: &str) -> String {
    format!("{COVERAGE_MARKER_PREFIX}{timeframe}:{date_iso}:{source_id}:{scope}")
}

/// `LISTED:<n>:<first 16 hex of sha256>` of the requested symbols — the same text for the same
/// set, whatever the order or repetition.
pub fn listed_scope<S: AsRef<str>>(symbols: &[S]) -> String {
    let mut ordered: Vec<&str> = symbols.iter().map(AsRef::as_ref).collect();
    ordered.sort_unstable();
    ordered.dedup();
    let digest = Sha256::digest(ordered.join("\n").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("LISTED:{}:{}", ordered.len(), &hex[..16])
}

/// `bar-status:<tf>:<date>:<status>:<instrument_id>` (the id last, so a `:` inside it survives
/// the parse).
///
/// # Errors
///
/// A status other than `NO_TRADE`/`MISSING`.
pub fn bar_status_marker(
    timeframe: &str,
    date_iso: &str,
    instrument_id: &str,
    status: &str,
) -> Result<String, IngestError> {
    if !BAR_STATUSES.contains(&status) {
        return Err(IngestError::Normalize(format!(
            "봉 상태 {} 는 ['MISSING', 'NO_TRADE'] 가 아니다",
            str_repr(status)
        )));
    }
    Ok(format!(
        "{BAR_STATUS_MARKER_PREFIX}{timeframe}:{date_iso}:{status}:{instrument_id}"
    ))
}

/// `((tf, date), [(source_id, scope)])`.
pub type CoverageEntry = ((String, String), Vec<(String, String)>);
/// `((tf, date, instrument_id), status)`.
pub type StatusEntry = ((String, String, String), String);

/// The markers a generation's lineage states, in first-seen order (the order of the Python
/// dicts the collectors iterate).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BarCoverage {
    /// `(tf, date)` → the `(source_id, scope)` that collected it, sorted.
    pub coverage: Vec<CoverageEntry>,
    /// `(tf, date, instrument_id)` → status. `NO_TRADE` wins over `MISSING` (an observed absence
    /// over a failed observation); a row, when there is one, wins over both — the caller checks.
    pub statuses: Vec<StatusEntry>,
}

/// Lineage → markers. Entries that are not markers are ignored; a malformed marker is an error,
/// never dropped silently.
///
/// # Errors
///
/// A `coverage:`/`bar-status:` entry without its four non-empty fields (or an unknown status).
pub fn bar_coverage_of<S: AsRef<str>>(source_revisions: &[S]) -> Result<BarCoverage, IngestError> {
    let mut coverage: Vec<CoverageEntry> = Vec::new();
    let mut coverage_at: HashMap<(String, String), usize> = HashMap::new();
    let mut statuses: Vec<StatusEntry> = Vec::new();
    let mut status_at: HashMap<(String, String, String), usize> = HashMap::new();
    for entry in source_revisions {
        let entry = entry.as_ref();
        if let Some(rest) = entry.strip_prefix(COVERAGE_MARKER_PREFIX) {
            let parts: Vec<&str> = rest.splitn(4, ':').collect();
            if parts.len() != 4 || parts.iter().any(|p| p.is_empty()) {
                return Err(IngestError::Normalize(format!(
                    "coverage 표지 형식이 틀렸다: {}",
                    str_repr(entry)
                )));
            }
            let key = (parts[0].to_string(), parts[1].to_string());
            let source = (parts[2].to_string(), parts[3].to_string());
            match coverage_at.get(&key) {
                Some(&at) => coverage[at].1.push(source),
                None => {
                    coverage_at.insert(key.clone(), coverage.len());
                    coverage.push((key, vec![source]));
                }
            }
        } else if let Some(rest) = entry.strip_prefix(BAR_STATUS_MARKER_PREFIX) {
            let parts: Vec<&str> = rest.splitn(4, ':').collect();
            if parts.len() != 4
                || parts.iter().any(|p| p.is_empty())
                || !BAR_STATUSES.contains(&parts[2])
            {
                return Err(IngestError::Normalize(format!(
                    "bar-status 표지 형식이 틀렸다: {}",
                    str_repr(entry)
                )));
            }
            let key = (
                parts[0].to_string(),
                parts[1].to_string(),
                parts[3].to_string(),
            );
            match status_at.get(&key) {
                Some(&at) => {
                    if statuses[at].1 != BAR_STATUS_NO_TRADE {
                        statuses[at].1 = parts[2].to_string();
                    }
                }
                None => {
                    status_at.insert(key.clone(), statuses.len());
                    statuses.push((key, parts[2].to_string()));
                }
            }
        }
    }
    for (_, sources) in &mut coverage {
        sources.sort();
    }
    let out = BarCoverage { coverage, statuses };
    Ok(out)
}

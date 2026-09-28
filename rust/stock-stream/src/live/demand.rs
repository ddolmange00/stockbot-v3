//! `ui_demand.v1`: the instruments a person is looking at on the desk, and
//! the collector's reading of it.
//!
//! ```text
//!  stock-surface serve (desk, /ws/v1 "watch") ──atomic write──▶ <state-dir>/ui_demand.v1.json
//!                                                                      │ read, polled
//!                                                                      ▼
//!  stock-stream (supervised) ── live watch (REST) + HotSet ON_DEMAND_UI claim (IN-0065)
//! ```
//!
//! The desk holds no key (the surface is keyless), so a live price for the
//! instrument on screen has to come from the collector. This document is the
//! request: one small file, one writer (the desk server), one reader (the
//! collector), written by temp-file-and-rename like `hot_demand.v1`, in the
//! same state directory.
//!
//! # A lease, not a subscription
//!
//! Each entry carries `expires_at_ns`. The desk renews it while a page is
//! open ([`UI_DEMAND_RENEW_NS`]) and drops it the moment the last viewer
//! leaves; a desk that dies simply stops renewing, and the collector stops
//! polling once the lease runs out. A lease longer than [`UI_DEMAND_MAX_LEASE_NS`]
//! from the document's own instant is cut to it — no entry can make the
//! collector poll for longer than that without the desk saying so again.
//!
//! # What a UI demand may cost
//!
//! At most [`UI_DEMAND_MAX`] instruments are followed (the newest requests
//! first). On the socket an `ON_DEMAND_UI` claim is the allocator's lowest
//! rank and IN-0065 keeps it off every slot a trading claim wanted; the REST
//! polling it causes has its own rate (`crate::live::watch`).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;

use crate::error::StreamError;
use crate::hot::{UsVenue, is_krx_short_code};

/// Schema tag of the document.
pub const UI_DEMAND_SCHEMA: &str = "ui_demand.v1";
/// File name below the state directory.
pub const UI_DEMAND_FILE: &str = "ui_demand.v1.json";
/// Instruments followed at most.
pub const UI_DEMAND_MAX: usize = 6;
/// The lease the desk writes: a minute past its last renewal.
pub const UI_DEMAND_LEASE_NS: i64 = 60 * 1_000_000_000;
/// How often the desk renews a held lease.
pub const UI_DEMAND_RENEW_NS: i64 = 15 * 1_000_000_000;
/// The longest lease a reader honours, from the document's instant.
pub const UI_DEMAND_MAX_LEASE_NS: i64 = 5 * 60 * 1_000_000_000;
/// Trade dates of minutes the cache holds for a watched instrument, the
/// current one included, when the desk names none.
pub const UI_DEMAND_DEFAULT_DAYS: u8 = 2;
/// The most trade dates a desk may ask to be cached.
pub const UI_DEMAND_MAX_DAYS: u8 = 5;

const fn default_days() -> u8 {
    UI_DEMAND_DEFAULT_DAYS
}

/// Where the document lives.
pub fn ui_demand_path(state_dir: &Path) -> PathBuf {
    state_dir.join(UI_DEMAND_FILE)
}

/// One instrument on screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDemandEntry {
    /// `KR` or `US`.
    pub market: MarketId,
    /// KR six-character code or US ticker, upper-case.
    pub symbol: String,
    /// US listing venue (`NAS`/`NYS`/`AMS`) when the desk knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// When a viewer first asked, Unix ns.
    pub requested_at_ns: i64,
    /// The lease: stop following after this instant.
    pub expires_at_ns: i64,
    /// Viewers holding it (for the report).
    pub viewers: u32,
    /// Trade dates of minutes to cache, the current one included
    /// (1..=[`UI_DEMAND_MAX_DAYS`]; more is cut, 0 reads as 1).
    #[serde(default = "default_days")]
    pub days: u8,
}

/// `ui_demand.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDemandDocument {
    /// Always [`UI_DEMAND_SCHEMA`].
    pub schema: String,
    /// The writer's instant, Unix ns.
    pub produced_at_ns: i64,
    /// Who wrote it.
    pub producer: String,
    /// Sorted by `(market, symbol)`.
    pub entries: Vec<UiDemandEntry>,
}

/// An instrument the collector follows for the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiWatch {
    /// Market.
    pub market: MarketId,
    /// KR code or US ticker.
    pub symbol: String,
    /// The US venue the desk named, if any.
    pub us_venue: Option<UsVenue>,
    /// When it was first asked for.
    pub requested_at_ns: i64,
    /// Trade dates of minutes to cache (1..=[`UI_DEMAND_MAX_DAYS`]).
    pub days: u8,
}

/// Whether `symbol` is a desk-requestable ticker of `market`: a KRX short
/// code, or a US ticker of 1–10 upper-case letters, digits, `.` or `-`.
pub fn valid_symbol(market: MarketId, symbol: &str) -> bool {
    match market {
        MarketId::Kr => is_krx_short_code(symbol),
        MarketId::Us => {
            !symbol.is_empty()
                && symbol.len() <= 10
                && symbol.as_bytes()[0].is_ascii_uppercase()
                && symbol
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        }
    }
}

impl UiDemandDocument {
    /// A document with its entries in canonical order: one per instrument
    /// (the longest lease and the earliest request kept).
    pub fn new(
        produced_at_ns: i64,
        producer: impl Into<String>,
        entries: Vec<UiDemandEntry>,
    ) -> UiDemandDocument {
        let mut merged: std::collections::BTreeMap<(&'static str, String), UiDemandEntry> =
            std::collections::BTreeMap::new();
        for entry in entries {
            let key = (entry.market.code(), entry.symbol.clone());
            match merged.get_mut(&key) {
                Some(held) => {
                    held.requested_at_ns = held.requested_at_ns.min(entry.requested_at_ns);
                    held.expires_at_ns = held.expires_at_ns.max(entry.expires_at_ns);
                    held.viewers = held.viewers.saturating_add(entry.viewers);
                    held.days = held.days.max(entry.days);
                    if held.venue.is_none() {
                        held.venue = entry.venue;
                    }
                }
                None => {
                    merged.insert(key, entry);
                }
            }
        }
        UiDemandDocument {
            schema: UI_DEMAND_SCHEMA.to_string(),
            produced_at_ns,
            producer: producer.into(),
            entries: merged.into_values().collect(),
        }
    }

    /// Parses and checks a document.
    ///
    /// # Errors
    ///
    /// [`StreamError::Config`] for invalid JSON, another schema, an unknown
    /// key or a non-positive instant.
    pub fn parse(bytes: &[u8]) -> Result<UiDemandDocument, StreamError> {
        let document: UiDemandDocument =
            serde_json::from_slice(bytes).map_err(|error| StreamError::Config {
                field: "ui demand",
                reason: format!("not a {UI_DEMAND_SCHEMA} document: {error}"),
            })?;
        if document.schema != UI_DEMAND_SCHEMA {
            return Err(StreamError::Config {
                field: "ui demand",
                reason: format!("schema {:?} is not {UI_DEMAND_SCHEMA}", document.schema),
            });
        }
        if document.produced_at_ns <= 0 {
            return Err(StreamError::Config {
                field: "ui demand",
                reason: "produced_at_ns must be Unix nanoseconds".to_string(),
            });
        }
        Ok(document)
    }

    /// Reads `<state-dir>/ui_demand.v1.json`; `Ok(None)` when absent.
    ///
    /// # Errors
    ///
    /// The OS error of an unreadable file; [`UiDemandDocument::parse`]'s.
    pub fn read(state_dir: &Path) -> Result<Option<UiDemandDocument>, StreamError> {
        match std::fs::read(ui_demand_path(state_dir)) {
            Ok(bytes) => UiDemandDocument::parse(&bytes).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StreamError::Config {
                field: "ui demand",
                reason: format!("{}: {error}", ui_demand_path(state_dir).display()),
            }),
        }
    }

    /// Writes the document by temp file, sync and rename.
    ///
    /// # Errors
    ///
    /// The OS error from creating, writing, syncing or renaming.
    pub fn write(&self, state_dir: &Path) -> io::Result<()> {
        use std::io::Write;
        let path = ui_demand_path(state_dir);
        let staging = state_dir.join(format!(".{UI_DEMAND_FILE}.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        {
            let mut file = std::fs::File::create(&staging)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        // A reader holding the file open for a moment makes the rename fail on
        // Windows; the next renewal writes again, so a short retry is enough.
        let mut last = None;
        for attempt in 0..3_u64 {
            match std::fs::rename(&staging, &path) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    last = Some(error);
                    std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
        let _ = std::fs::remove_file(&staging);
        Err(last.unwrap_or_else(|| io::Error::other("rename failed")))
    }

    /// What the collector follows at `now_ns`: every valid entry whose lease
    /// (cut to [`UI_DEMAND_MAX_LEASE_NS`] past the document's instant) has not
    /// run out, the newest requests first, at most [`UI_DEMAND_MAX`]; and the
    /// entries refused as malformed, with why.
    pub fn live(&self, now_ns: i64) -> (Vec<UiWatch>, Vec<String>) {
        let horizon = self.produced_at_ns.saturating_add(UI_DEMAND_MAX_LEASE_NS);
        let mut refused = Vec::new();
        let mut live: Vec<UiWatch> = Vec::new();
        for entry in &self.entries {
            let symbol = entry.symbol.trim().to_ascii_uppercase();
            if !valid_symbol(entry.market, &symbol) {
                refused.push(format!(
                    "{}:{symbol}: not a {} ticker",
                    entry.market.code(),
                    entry.market.code()
                ));
                continue;
            }
            let us_venue = match (&entry.venue, entry.market) {
                (Some(venue), MarketId::Us) => match UsVenue::parse(venue) {
                    Ok(venue) => Some(venue),
                    Err(_) => {
                        refused.push(format!("US:{symbol}: venue {venue:?} is not NAS/NYS/AMS"));
                        continue;
                    }
                },
                _ => None,
            };
            if entry.expires_at_ns.min(horizon) <= now_ns {
                continue;
            }
            live.push(UiWatch {
                market: entry.market,
                symbol,
                us_venue,
                requested_at_ns: entry.requested_at_ns,
                days: entry.days.clamp(1, UI_DEMAND_MAX_DAYS),
            });
        }
        live.sort_by(|a, b| {
            b.requested_at_ns
                .cmp(&a.requested_at_ns)
                .then_with(|| a.market.code().cmp(b.market.code()))
                .then_with(|| a.symbol.cmp(&b.symbol))
        });
        live.truncate(UI_DEMAND_MAX);
        (live, refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(market: MarketId, symbol: &str, at: i64, until: i64) -> UiDemandEntry {
        UiDemandEntry {
            market,
            symbol: symbol.to_string(),
            venue: None,
            requested_at_ns: at,
            expires_at_ns: until,
            viewers: 1,
            days: 2,
        }
    }

    #[test]
    fn a_lease_expires_and_is_capped() {
        let now = 1_000 * 1_000_000_000;
        let doc = UiDemandDocument::new(
            now,
            "desk",
            vec![
                entry(MarketId::Kr, "005930", 1, now + 10),
                entry(MarketId::Kr, "000660", 2, now - 1),
                // A lease far past the reader's cap counts only to the cap.
                entry(MarketId::Us, "AAPL", 3, now + 3_600 * 1_000_000_000),
                entry(MarketId::Us, "not a ticker", 4, now + 10),
            ],
        );
        let (live, refused) = doc.live(now);
        assert_eq!(
            live.iter().map(|w| w.symbol.as_str()).collect::<Vec<_>>(),
            ["AAPL", "005930"]
        );
        assert_eq!(refused.len(), 1);
        let later = now + UI_DEMAND_MAX_LEASE_NS;
        assert!(doc.live(later).0.is_empty());
    }

    #[test]
    fn the_newest_requests_win_the_cap_and_duplicates_merge() {
        let now = 10_i64.pow(12);
        let mut entries: Vec<UiDemandEntry> = (0..10)
            .map(|i| entry(MarketId::Kr, &format!("00{i}930"), i, now + 100))
            .collect();
        entries.push(entry(MarketId::Kr, "009930", 99, now + 500));
        let doc = UiDemandDocument::new(now, "desk", entries);
        assert_eq!(doc.entries.len(), 10);
        let merged = doc
            .entries
            .iter()
            .find(|e| e.symbol == "009930")
            .expect("merged");
        assert_eq!(
            (merged.requested_at_ns, merged.expires_at_ns, merged.viewers),
            (9, now + 500, 2)
        );
        let (live, _) = doc.live(now);
        assert_eq!(live.len(), UI_DEMAND_MAX);
        assert_eq!(live[0].symbol, "009930");
        let bytes = serde_json::to_vec(&doc).expect("json");
        assert_eq!(UiDemandDocument::parse(&bytes).expect("parse"), doc);
    }
}

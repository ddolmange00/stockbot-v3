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

/// Schema tag of the second version (정민님 decision ⑩ 2026-10-13, ec 02 contract): every entry
/// says why the desk wants it ([`UiDemandKind`]). The desk server writes only it; a reader takes it
/// first and the first version when it is absent ([`read_watches`]).
pub const UI_DEMAND_V2_SCHEMA: &str = "ui_demand.v2";
/// File name of the second version below the state directory.
pub const UI_DEMAND_V2_FILE: &str = "ui_demand.v2.json";
/// `SEARCH` entries followed at most (the newest first).
pub const UI_DEMAND_SEARCH_MAX: usize = 10;
/// `EXPOSED` entries followed at most (the newest first).
pub const UI_DEMAND_EXPOSED_MAX: usize = 60;

/// Why the desk wants an instrument (`ui_demand.v2`), strongest first: one instrument is one
/// entry, of its strongest kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UiDemandKind {
    /// Opened on the desk (an analysis page, a quick drawer): the live view follows it, at most
    /// [`UI_DEMAND_MAX`].
    Watch,
    /// A desk search result: its minutes on the tape, at most [`UI_DEMAND_SEARCH_MAX`].
    Search,
    /// Shown on a desk list: its minutes on the tape, at most [`UI_DEMAND_EXPOSED_MAX`].
    Exposed,
}

impl UiDemandKind {
    /// The cap of the kind in a document (module constants).
    pub const fn cap(self) -> usize {
        match self {
            UiDemandKind::Watch => UI_DEMAND_MAX,
            UiDemandKind::Search => UI_DEMAND_SEARCH_MAX,
            UiDemandKind::Exposed => UI_DEMAND_EXPOSED_MAX,
        }
    }
}

/// Where the second version lives.
pub fn ui_demand_v2_path(state_dir: &Path) -> PathBuf {
    state_dir.join(UI_DEMAND_V2_FILE)
}

/// The file a reader reads: the second version when it is there, else the first.
pub fn ui_demand_current_path(state_dir: &Path) -> PathBuf {
    let v2 = ui_demand_v2_path(state_dir);
    if v2.exists() {
        v2
    } else {
        ui_demand_path(state_dir)
    }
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

/// One `ui_demand.v2` entry: [`UiDemandEntry`] with its kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDemandEntryV2 {
    /// `KR` or `US`.
    pub market: MarketId,
    /// KR six-character code or US ticker, upper-case.
    pub symbol: String,
    /// US listing venue (`NAS`/`NYS`/`AMS`) when the desk knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// Why the desk wants it.
    pub kind: UiDemandKind,
    /// When a viewer first asked, Unix ns.
    pub requested_at_ns: i64,
    /// The lease: stop following after this instant.
    pub expires_at_ns: i64,
    /// Viewers holding it (for the report).
    pub viewers: u32,
    /// Trade dates of minutes to cache (`WATCH` 1..=[`UI_DEMAND_MAX_DAYS`]; `SEARCH` and
    /// `EXPOSED` 1, today only).
    #[serde(default = "default_days")]
    pub days: u8,
}

/// `ui_demand.v2`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDemandDocumentV2 {
    /// Always [`UI_DEMAND_V2_SCHEMA`].
    pub schema: String,
    /// The writer's instant, Unix ns.
    pub produced_at_ns: i64,
    /// Who wrote it.
    pub producer: String,
    /// One per instrument, sorted by `(market, symbol)`.
    pub entries: Vec<UiDemandEntryV2>,
}

impl UiDemandDocumentV2 {
    /// A document in canonical order: one entry per instrument, of its strongest kind (`WATCH` >
    /// `SEARCH` > `EXPOSED`; the longest lease, the earliest request, the viewers summed, the most
    /// days kept, `SEARCH`/`EXPOSED` one day); then each kind cut to its cap
    /// ([`UiDemandKind::cap`]), the newest requests first; sorted by `(market, symbol)`.
    pub fn new(
        produced_at_ns: i64,
        producer: impl Into<String>,
        entries: Vec<UiDemandEntryV2>,
    ) -> UiDemandDocumentV2 {
        let mut merged: std::collections::BTreeMap<(&'static str, String), UiDemandEntryV2> =
            std::collections::BTreeMap::new();
        for entry in entries {
            let key = (entry.market.code(), entry.symbol.clone());
            match merged.get_mut(&key) {
                Some(held) => {
                    held.kind = held.kind.min(entry.kind);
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
        let mut kept: Vec<UiDemandEntryV2> = Vec::new();
        for kind in [
            UiDemandKind::Watch,
            UiDemandKind::Search,
            UiDemandKind::Exposed,
        ] {
            let mut of_kind: Vec<UiDemandEntryV2> = merged
                .values()
                .filter(|entry| entry.kind == kind)
                .cloned()
                .map(|mut entry| {
                    if kind != UiDemandKind::Watch {
                        entry.days = 1;
                    }
                    entry
                })
                .collect();
            of_kind.sort_by(|a, b| {
                b.requested_at_ns
                    .cmp(&a.requested_at_ns)
                    .then_with(|| a.market.code().cmp(b.market.code()))
                    .then_with(|| a.symbol.cmp(&b.symbol))
            });
            of_kind.truncate(kind.cap());
            kept.extend(of_kind);
        }
        kept.sort_by(|a, b| {
            a.market
                .code()
                .cmp(b.market.code())
                .then_with(|| a.symbol.cmp(&b.symbol))
        });
        UiDemandDocumentV2 {
            schema: UI_DEMAND_V2_SCHEMA.to_string(),
            produced_at_ns,
            producer: producer.into(),
            entries: kept,
        }
    }

    /// Parses and checks a document.
    ///
    /// # Errors
    ///
    /// [`StreamError::Config`] for invalid JSON, another schema, an unknown key or a
    /// non-positive instant.
    pub fn parse(bytes: &[u8]) -> Result<UiDemandDocumentV2, StreamError> {
        let document: UiDemandDocumentV2 =
            serde_json::from_slice(bytes).map_err(|error| StreamError::Config {
                field: "ui demand",
                reason: format!("not a {UI_DEMAND_V2_SCHEMA} document: {error}"),
            })?;
        if document.schema != UI_DEMAND_V2_SCHEMA {
            return Err(StreamError::Config {
                field: "ui demand",
                reason: format!("schema {:?} is not {UI_DEMAND_V2_SCHEMA}", document.schema),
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

    /// Writes `<state-dir>/ui_demand.v2.json` by temp file, sync and rename.
    ///
    /// # Errors
    ///
    /// The OS error from creating, writing, syncing or renaming.
    pub fn write(&self, state_dir: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_atomic(state_dir, UI_DEMAND_V2_FILE, &bytes)
    }

    /// What the collector follows at `now_ns` (as [`UiDemandDocument::live`], each kind to its
    /// cap), and the entries refused as malformed, with why.
    pub fn live(&self, now_ns: i64) -> (Vec<UiWatch>, Vec<String>) {
        let mut out: Vec<UiWatch> = Vec::new();
        let mut refused = Vec::new();
        for kind in [
            UiDemandKind::Watch,
            UiDemandKind::Search,
            UiDemandKind::Exposed,
        ] {
            let as_v1 = UiDemandDocument {
                schema: UI_DEMAND_SCHEMA.to_string(),
                produced_at_ns: self.produced_at_ns,
                producer: self.producer.clone(),
                entries: self
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == kind)
                    .map(|entry| UiDemandEntry {
                        market: entry.market,
                        symbol: entry.symbol.clone(),
                        venue: entry.venue.clone(),
                        requested_at_ns: entry.requested_at_ns,
                        expires_at_ns: entry.expires_at_ns,
                        viewers: entry.viewers,
                        days: entry.days,
                    })
                    .collect(),
            };
            let (live, why) = as_v1.live_up_to(now_ns, kind.cap());
            out.extend(live.into_iter().map(|watch| UiWatch { kind, ..watch }));
            refused.extend(why);
        }
        (out, refused)
    }
}

/// What the collector follows from the desk's demand, and the entries refused as malformed,
/// with why (each document's `live`).
pub type LiveDemand = (Vec<UiWatch>, Vec<String>);

/// The desk's demand at `now_ns` (module doc): `ui_demand.v2` when the desk server wrote it, else
/// `ui_demand.v1`; `Ok(None)` when neither is there.
///
/// # Errors
///
/// The OS error of an unreadable file; the document's parse error.
pub fn read_watches(state_dir: &Path, now_ns: i64) -> Result<Option<LiveDemand>, StreamError> {
    match std::fs::read(ui_demand_v2_path(state_dir)) {
        Ok(bytes) => return UiDemandDocumentV2::parse(&bytes).map(|doc| Some(doc.live(now_ns))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(StreamError::Config {
                field: "ui demand",
                reason: format!("{}: {error}", ui_demand_v2_path(state_dir).display()),
            });
        }
    }
    Ok(UiDemandDocument::read(state_dir)?.map(|doc| doc.live(now_ns)))
}

/// Writes `bytes` to `<state_dir>/<file>` by temp file, sync and rename (a short retry for a
/// reader holding the file on Windows).
pub(crate) fn write_atomic(state_dir: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    // Every write its own staging name (G2-T3 M4): two writers of one process (the desk's start
    // and a command) never share a temp file.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = state_dir.join(file);
    let staging = state_dir.join(format!(".{file}.tmp-{}-{seq}", std::process::id()));
    {
        let mut handle = std::fs::File::create(&staging)?;
        handle.write_all(bytes)?;
        handle.sync_all()?;
    }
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
    /// Why the desk wants it (`WATCH` for every `ui_demand.v1` entry).
    pub kind: UiDemandKind,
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
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_atomic(state_dir, UI_DEMAND_FILE, &bytes)
    }

    /// What the collector follows at `now_ns`: every valid entry whose lease
    /// (cut to [`UI_DEMAND_MAX_LEASE_NS`] past the document's instant) has not
    /// run out, the newest requests first, at most [`UI_DEMAND_MAX`]; and the
    /// entries refused as malformed, with why.
    pub fn live(&self, now_ns: i64) -> (Vec<UiWatch>, Vec<String>) {
        self.live_up_to(now_ns, UI_DEMAND_MAX)
    }

    /// [`UiDemandDocument::live`] cut to `cap` instead of [`UI_DEMAND_MAX`].
    fn live_up_to(&self, now_ns: i64, cap: usize) -> (Vec<UiWatch>, Vec<String>) {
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
                kind: UiDemandKind::Watch,
            });
        }
        live.sort_by(|a, b| {
            b.requested_at_ns
                .cmp(&a.requested_at_ns)
                .then_with(|| a.market.code().cmp(b.market.code()))
                .then_with(|| a.symbol.cmp(&b.symbol))
        });
        live.truncate(cap);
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

    fn v2(
        market: MarketId,
        symbol: &str,
        kind: UiDemandKind,
        at: i64,
        until: i64,
    ) -> UiDemandEntryV2 {
        UiDemandEntryV2 {
            market,
            symbol: symbol.to_string(),
            venue: None,
            kind,
            requested_at_ns: at,
            expires_at_ns: until,
            viewers: 1,
            days: 3,
        }
    }

    /// `ui_demand.v2` (decision ⑩, the ec–02 contract): one entry per instrument of its strongest
    /// kind, `SEARCH`/`EXPOSED` one day, each kind cut to its cap newest first; the live reading
    /// keeps the kind; a v2 file is read before a v1 one.
    #[test]
    fn the_second_version_merges_by_kind_and_caps_each() {
        let now = 1_000 * 1_000_000_000;
        let until = now + 30 * 1_000_000_000;
        let mut entries = vec![
            v2(MarketId::Kr, "005930", UiDemandKind::Exposed, 1, until),
            v2(MarketId::Kr, "005930", UiDemandKind::Watch, 2, until),
            v2(MarketId::Kr, "000660", UiDemandKind::Search, 3, until),
        ];
        // 61 listed names: the oldest one is cut.
        for i in 0..61_i64 {
            entries.push(v2(
                MarketId::Kr,
                &format!("{:06}", 100_000 + i),
                UiDemandKind::Exposed,
                10 + i,
                until,
            ));
        }
        let doc = UiDemandDocumentV2::new(now, "desk", entries);
        let kind_of = |symbol: &str| {
            doc.entries
                .iter()
                .find(|entry| entry.symbol == symbol)
                .map(|entry| (entry.kind, entry.days))
        };
        assert_eq!(kind_of("005930"), Some((UiDemandKind::Watch, 3)));
        assert_eq!(kind_of("000660"), Some((UiDemandKind::Search, 1)));
        let exposed = doc
            .entries
            .iter()
            .filter(|entry| entry.kind == UiDemandKind::Exposed)
            .count();
        assert_eq!(exposed, UI_DEMAND_EXPOSED_MAX);
        assert_eq!(
            kind_of("100000"),
            None,
            "the oldest listed name is past the cap"
        );
        assert!(
            doc.entries
                .windows(2)
                .all(|pair| (pair[0].market.code(), &pair[0].symbol)
                    <= (pair[1].market.code(), &pair[1].symbol))
        );

        let (live, refused) = doc.live(now);
        assert!(refused.is_empty());
        assert_eq!(live.len(), 1 + 1 + UI_DEMAND_EXPOSED_MAX);
        assert_eq!(live[0].kind, UiDemandKind::Watch);

        let dir = std::env::temp_dir().join(format!("ui-demand-v2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        UiDemandDocument::new(now, "desk", vec![entry(MarketId::Kr, "000270", 1, until)])
            .write(&dir)
            .expect("v1");
        let (first, _) = read_watches(&dir, now).expect("read").expect("v1 read");
        assert_eq!(first[0].symbol, "000270");
        doc.write(&dir).expect("v2");
        let (second, _) = read_watches(&dir, now).expect("read").expect("v2 read");
        assert_eq!(second.len(), live.len(), "the v2 file is read first");
        assert_eq!(ui_demand_current_path(&dir), ui_demand_v2_path(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Event builders and a self-cleaning temp lake for the symbol-master goldens.
//!
//! Every instant here is a literal: the crate reads no clock, so a test that
//! depended on when it ran would be testing the harness.

// Each golden uses a subset of these helpers; the module is compiled once per
// test binary, so the unused half is genuinely unused there.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use stock_domain::market::MarketId;
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::venue::{IssuerScheme, Venue};

/// One second in nanoseconds.
pub const SECOND: i64 = 1_000_000_000;
/// One day in nanoseconds.
pub const DAY: i64 = 86_400 * SECOND;
/// 2026-01-01T00:00:00Z — the harness epoch every window is offset from.
pub const T0: i64 = 1_767_225_600 * SECOND;

/// Provider every fixture publishes under, unless it is an issuer registry.
pub const PROVIDER: &str = "kis";
/// Issuer registry provider.
pub const ISSUER_PROVIDER: &str = "dart";

/// `T0 + days`.
pub fn day(days: i64) -> i64 {
    T0 + days * DAY
}

/// Draft of one listing event, with the boilerplate filled in.
///
/// `ingested_at_ns` defaults to `occurred_at_ns`, which is what the ledger order
/// keys on; a test that needs a correction to land later sets it explicitly.
pub struct Draft {
    pub event_id: &'static str,
    pub revision: u32,
    pub kind: EventKind,
    pub instrument: CanonicalId,
    pub provider_id: &'static str,
    pub alias: Alias,
    pub valid_from_ns: i64,
    pub valid_to_ns: Option<i64>,
    pub occurred_at_ns: i64,
    pub ingested_at_ns: Option<i64>,
    pub source_revision: &'static str,
    pub supersedes: Option<&'static str>,
}

impl Draft {
    /// A `LISTED` draft on `venue` opening at `from`.
    pub fn listed(
        event_id: &'static str,
        instrument: &CanonicalId,
        venue: Venue,
        symbol: &str,
        from: i64,
    ) -> Draft {
        Draft {
            event_id,
            revision: 0,
            kind: EventKind::Listed,
            instrument: instrument.clone(),
            provider_id: PROVIDER,
            alias: Alias::Venue {
                venue,
                provider_symbol: symbol.to_string(),
            },
            valid_from_ns: from,
            valid_to_ns: None,
            occurred_at_ns: from,
            ingested_at_ns: None,
            source_revision: "universe-1",
            supersedes: None,
        }
    }

    /// An `ISSUER_MAPPED` draft.
    pub fn issuer(
        event_id: &'static str,
        instrument: &CanonicalId,
        scheme: IssuerScheme,
        code: &str,
        from: i64,
    ) -> Draft {
        Draft {
            event_id,
            revision: 0,
            kind: EventKind::IssuerMapped,
            instrument: instrument.clone(),
            provider_id: ISSUER_PROVIDER,
            alias: Alias::Issuer {
                scheme,
                issuer_code: code.to_string(),
            },
            valid_from_ns: from,
            valid_to_ns: None,
            occurred_at_ns: from,
            ingested_at_ns: None,
            source_revision: "dart-1",
            supersedes: None,
        }
    }

    /// A `CLASSIFIED` draft opening at `from`.
    pub fn class(
        event_id: &'static str,
        instrument: &CanonicalId,
        class: InstrumentClass,
        from: i64,
    ) -> Draft {
        Draft {
            event_id,
            revision: 0,
            kind: EventKind::Classified,
            instrument: instrument.clone(),
            provider_id: PROVIDER,
            alias: Alias::Class { class },
            valid_from_ns: from,
            valid_to_ns: None,
            occurred_at_ns: from,
            ingested_at_ns: None,
            source_revision: "universe-1",
            supersedes: None,
        }
    }

    /// Sets the kind.
    pub fn kind(mut self, kind: EventKind) -> Draft {
        self.kind = kind;
        self
    }

    /// Sets the revision.
    pub fn revision(mut self, revision: u32) -> Draft {
        self.revision = revision;
        self
    }

    /// Closes the window at `to`.
    pub fn until(mut self, to: i64) -> Draft {
        self.valid_to_ns = Some(to);
        self
    }

    /// Sets the ingestion instant (ledger order).
    pub fn ingested(mut self, at: i64) -> Draft {
        self.ingested_at_ns = Some(at);
        self
    }

    /// Marks the event a correction of `event_id`.
    pub fn supersedes(mut self, event_id: &'static str) -> Draft {
        self.supersedes = Some(event_id);
        self
    }

    /// Overrides the provider.
    pub fn provider(mut self, provider_id: &'static str) -> Draft {
        self.provider_id = provider_id;
        self
    }

    /// Builds the event, failing the test on a contract violation.
    pub fn build(self) -> ListingEvent {
        self.try_build().expect("fixture event is valid")
    }

    /// Builds the event, returning the contract violation.
    pub fn try_build(self) -> Result<ListingEvent, stock_symbol::SymbolError> {
        let ingested = self.ingested_at_ns.unwrap_or(self.occurred_at_ns);
        ListingEvent::new(NewListingEvent {
            event_id: self.event_id.to_string(),
            revision: self.revision,
            kind: self.kind,
            instrument: self.instrument,
            provider_id: self.provider_id.to_string(),
            alias: self.alias,
            valid_from_ns: self.valid_from_ns,
            valid_to_ns: self.valid_to_ns,
            source_id: "symbol-master-fixture".to_string(),
            source_revision: self.source_revision.to_string(),
            occurred_at_ns: self.occurred_at_ns,
            available_at_ns: self.occurred_at_ns,
            ingested_at_ns: ingested,
            supersedes: self.supersedes.map(str::to_string),
        })
    }
}

/// `KR-0000000<n>` / `US-0000000<n>`, **through a master** like everything else.
///
/// There is no other way to get one, and that is the point: the numeric
/// constructor is crate-private, so even a fixture has to go through the single
/// issuer. Sequences here are small, so walking the counter up to `sequence` is
/// cheaper than any alternative and keeps the test honest about where ids come
/// from.
pub fn id(market: MarketId, sequence: u32) -> CanonicalId {
    let mut master = SymbolMaster::new();
    let mut issued = None;
    for _ in 0..=sequence {
        issued = Some(
            master
                .mint(market, "fixture", "fixture")
                .expect("sequence is in range"),
        );
    }
    issued.expect("at least one id is minted")
}

/// A self-cleaning temp directory for lake commits.
pub struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    /// Creates `<temp>/stock-symbol-tests/<tag>-<pid>-<n>`.
    pub fn new(tag: &str) -> TempRoot {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join("stock-symbol-tests")
            .join(format!("{tag}-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp root");
        TempRoot { path }
    }

    /// The lake root.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("temp cleanup failed for {}: {err}", self.path.display());
        }
    }
}

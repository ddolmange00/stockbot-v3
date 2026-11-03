//! `hot_demand.v1`: the runtime's statement of which instruments need intraday
//! facts, and the collector's reading of it.
//!
//! `STRATEGY.md` §9 makes the KIS minute/quote/US tick feeds HOT data — "후보
//! 대기·보유·주문만, 전 유니버스 금지" — and the KIS socket carries 40 wire
//! subscriptions. The runtime is the only process that knows which positions
//! are open, which orders are working and which candidates are waiting; the
//! collector is the only one that holds the socket. This file is the one
//! channel between them:
//!
//! ```text
//!  stock-runtime (runner tick) ──atomic write──▶ <state-dir>/hot_demand.v1.json
//!                                                        │ read, polled
//!                                                        ▼
//!  stock-stream (supervised) ── HotSet::apply ── stock_feed::alloc (IN-0065)
//! ```
//!
//! A file, not a socket or a database view, on purpose: it is one small
//! document with one writer and one reader, the supervisor already starts both
//! processes with the same state directory as their first argument, a reader
//! needs no lock on the runtime's `runtime.sqlite` (whose writer lease the
//! runtime holds), and a document written by temp-file-and-rename is never
//! seen half written. The writer is `stock_host::composition::hot_set`.
//!
//! # What the document says, and what it does not
//!
//! Each entry is a [`Demand`] in the allocator's own vocabulary
//! (`OPEN_POSITION > PENDING_ORDER > ENTRY_NEAR_CANDIDATE > SETUP_WATCH`)
//! plus the market it
//! trades on. The collector decides nothing about priority: the allocator
//! does, with its cap, its cooldown and its capacity-breach rule. What cannot
//! fit is the allocator's `rejected`/`capacity_breach`, and the collector
//! publishes it — an instrument without a feed has no intraday facts, which
//! the runner reads as `DATA_NOT_READY`, never as a quiet market.
//!
//! # Within reach of the socket
//!
//! FIX-1021 §2-5 (정민님 2026-10-21): the socket carries the held names and
//! the working orders, then the candidates nearest their entry line `E` in
//! ATR — and none farther than one ATR ([`SOCKET_REACH_MILLI_ATR`]). A claim
//! beyond it, or one whose distance is unknown ([`HotDemandEntry::proximity_cause`]),
//! is stated `socket = false` ([`HotDemandEntry::socket`]): the REST tape and
//! the VI poll still read it, in the same distance order, but no wire unit is
//! spent on it.
//!
//! An instrument the producer could not place in a market is listed in
//! [`HotDemandDocument::unplaced`] rather than guessed into one.
//!
//! # The pre-open seats (OVERHAUL-1103 D10)
//!
//! [`HotDemandDocument::pre_open_seats`] names, during a market's pre-open read span (KR from NXT's
//! 08:00 pre-market to the 09:00 open, the US from 08:00 ET to its 09:30 open), the candidates
//! holding a resting seat of the runner's planning pass — the names whose limit the morning batch
//! places. The collector reads their pre-open prices as it reads the lots' and working orders'
//! (`crate::tape::TapeTarget::pre_open_due`): KR NXT's pre-market minutes (`crate::nxt`) and the
//! KRX opening call's expected price (`crate::open_auction`), the US the pre-market minutes every
//! cycle. Absent (an older producer, or no seat) = none: the document reads exactly as before.
//!
//! # Staleness
//!
//! `produced_at_ns` is the runner's tick instant, and the runner rewrites the
//! document at least every [`HOT_DEMAND_REPUBLISH_NS`] even when nothing
//! changed. A reader that finds it older than [`HOT_DEMAND_STALE_NS`] keeps
//! following the last set it read — dropping the feeds of open positions
//! because their producer went quiet would be the worse error — and says the
//! set is stale.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::Demand;
// Re-exported: the producer states its demands in the allocator's vocabulary
// without depending on the allocator's crate.
pub use stock_feed::alloc::DemandReason;

use crate::error::StreamError;

/// Schema tag of the document.
pub const HOT_DEMAND_SCHEMA: &str = "hot_demand.v1";

/// File name below the state directory.
pub const HOT_DEMAND_FILE: &str = "hot_demand.v1.json";

/// The producer rewrites an unchanged document at least this often.
pub const HOT_DEMAND_REPUBLISH_NS: i64 = 30 * 1_000_000_000;

/// A document older than this is stale to its reader: four republications
/// missed.
pub const HOT_DEMAND_STALE_NS: i64 = 4 * HOT_DEMAND_REPUBLISH_NS;

/// Where the document lives.
pub fn hot_demand_path(state_dir: &Path) -> PathBuf {
    state_dir.join(HOT_DEMAND_FILE)
}

/// One instrument's claim on HOT capacity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotDemandEntry {
    /// Market it trades on.
    pub market: MarketId,
    /// The runtime's instrument id, verbatim.
    pub instrument_id: String,
    /// The allocator reason (IN-0065).
    pub reason: DemandReason,
    /// Strategy holding the claim; `None` for an engine-wide claim.
    pub strategy_id: Option<String>,
    /// When the claim was raised — the allocator's FIFO tie-break inside one
    /// rank. For a candidate, the instant it started waiting (`OBSERVING`).
    pub requested_at_ns: i64,
    /// Readiness tier inside the rank, lower first: [`PRIORITY_SCENARIO_READY`]
    /// before [`PRIORITY_OBSERVING`]; a lot that wants out states
    /// [`PRIORITY_EXIT_PENDING`] (FIX-1025 D3). Absent = the producer states none, and
    /// the rank's FIFO decides (a document without it reads exactly as before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Distance from the latest completed trigger-timeframe close to the
    /// candidate's frozen trigger, in basis points of the close, absolute.
    /// For an `OBSERVING` setup candidate, which has no trigger yet, the
    /// distance to the entry line its judged day published (STR-31 §1-§2:
    /// `<id>__entry`, the line the scenario will freeze), from the latest
    /// completed trigger-timeframe close, else the latest daily close. Absent
    /// when either is unknown — never a guessed distance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_bp: Option<u32>,
    /// Whether that distance is within one ATR (`FEATURE.atr_14` of the
    /// instrument's latest view): [`BAND_NEAR`] or [`BAND_FAR`]. Absent when
    /// the distance or the ATR is unknown; it then ranks after both bands.
    /// Lead 46, 2026-10-12 (decision c): a claim within an ATR of its line
    /// precedes a farther one whatever the capital order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<u8>,
    /// The capital order of the candidate's pair (`setup_priority.v1` `rank`,
    /// the S1 selection grade first — STR-31 §5, contract v1.14 c), as the
    /// planner reads it (`plan::rank_of`); lower first. Absent for a pair the
    /// table does not rank in its package's variant, or a package that is not
    /// a setup package: it ranks after every ranked pair of its band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_rank: Option<u32>,
    /// The same distance in thousandths of the instrument's daily ATR
    /// (`FEATURE.atr_14`), from the freshest completed close the runner holds
    /// (its minute tape first): the proximity the allocator and the tape order
    /// a tier by first (lead 46 2026-10-13, HOT proximity A-1 1-2 — replaces
    /// decision c's band before capital rank). Absent when the ATR, the line or
    /// the close is unknown — [`HotDemandEntry::proximity_cause`] says which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_atr_milli: Option<u32>,
    /// Why a candidate's proximity is absent: `NO_LINE` (no frozen trigger and
    /// no published entry line), `NO_CLOSE` (no completed close of the
    /// instrument), `NO_ATR` (no `HEALTHY` ATR). It then ranks after every
    /// claim of its tier that states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proximity_cause: Option<String>,
    /// A [`DemandReason::SetupWatch`] claim's source (B v1, lead 46 2026-10-13): `D1_WATCH` — a
    /// WATCH pair of the judged day within 1.5 ATR of its entry (`STRUCTURE.SETUPS`
    /// `watch__<id>__*`) — `RANK_SURGE` — a name on the ranking lists with a setup pair — or
    /// `REBUY_WATCH` — the instrument of a rebuy watch in force (FLOW-1018 §1-7). Absent for every
    /// other claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_source: Option<String>,
}

/// [`HotDemandEntry::priority`] of a lot that wants out (FIX-1025 D3): its full exit works, or
/// is decided and waits to go — first among the held names, and the REST tape takes its book
/// every cycle (`crate::tape::TapeTarget::exit_due`), so a sell refused on a stale quote meets a
/// fresh one on its next try.
pub const PRIORITY_EXIT_PENDING: u8 = 0;
/// [`HotDemandEntry::priority`] of a candidate whose scenario is ready.
pub const PRIORITY_SCENARIO_READY: u8 = 1;
/// [`HotDemandEntry::priority`] of a candidate still observing.
pub const PRIORITY_OBSERVING: u8 = 2;
/// [`HotDemandEntry::band`]: within one ATR of the line.
pub const BAND_NEAR: u8 = 0;
/// [`HotDemandEntry::band`]: farther than one ATR from the line.
pub const BAND_FAR: u8 = 1;
/// The readiness tier an urgency word states ([`HotDemandEntry::urgency`]'s
/// top byte); `None` for [`stock_feed::alloc::NO_URGENCY`] (a claim that
/// states no precedence).
pub fn urgency_tier(urgency: u64) -> Option<u8> {
    (urgency != stock_feed::alloc::NO_URGENCY).then_some((urgency >> 56) as u8)
}

/// The widest capital rank the urgency word holds; a larger rank, or none,
/// ranks there.
const RANK_UNKNOWN: u64 = 0xFFFF;
/// Where the proximity sits in the urgency word ([`HotDemandEntry::urgency`]).
pub const URGENCY_PROXIMITY_SHIFT: u32 = 24;
/// The incumbent's margin, in thousandths of an ATR (`[U]`: 0.05 ATR — lead 46
/// 2026-10-13; the old 50 bp margin was a tenth of the 1 ATR band, this is a
/// twentieth of an ATR, about the noise of one minute's close for a name of
/// average range).
pub const URGENCY_HYSTERESIS_MILLI_ATR: u64 = 50;
/// [`URGENCY_HYSTERESIS_MILLI_ATR`] as the allocator subtracts it from a held
/// claim's word (`Allocator::with_hysteresis`).
pub const URGENCY_HYSTERESIS: u64 = URGENCY_HYSTERESIS_MILLI_ATR << URGENCY_PROXIMITY_SHIFT;
/// The farthest a candidate's price may be from its line, in thousandths of an
/// ATR, and still take a socket subscription (module doc, "Within reach of the
/// socket"): one ATR, inclusive.
pub const SOCKET_REACH_MILLI_ATR: u32 = 1_000;

impl HotDemandEntry {
    /// Whether the claim may take a socket subscription
    /// ([`stock_feed::alloc::Demand::socket`]; module doc, "Within reach of the
    /// socket"): a lot or a working order always; any other claim only while its
    /// stated distance is within [`SOCKET_REACH_MILLI_ATR`] — an unknown
    /// distance is not within reach.
    pub fn socket(&self) -> bool {
        self.reason.is_protective()
            || self
                .distance_atr_milli
                .is_some_and(|milli| milli <= SOCKET_REACH_MILLI_ATR)
    }

    /// The allocator's in-rank precedence of this entry
    /// ([`stock_feed::alloc::Demand::urgency`]), most significant first: the
    /// tier (bits 56-63), the proximity in thousandths of an ATR (24-55), the
    /// capital rank (8-23) — lead 46's order (2026-10-13, HOT proximity A-1:
    /// the claim nearest its trigger gets the freshest price; it replaces
    /// 2026-10-12 decision c's band and capital rank before the distance). A
    /// ready scenario before every observing candidate; inside a tier, the
    /// nearer line in ATR; at equal proximity, the better capital rank. Ties
    /// fall to the allocator's FIFO and then the instrument id. An entry that
    /// states no tier, proximity or rank is [`stock_feed::alloc::NO_URGENCY`]:
    /// the old FIFO. `distance_bp` and `band` stay in the document for the
    /// record and order nothing.
    ///
    /// The allocator credits a held claim [`URGENCY_HYSTERESIS`] off this word
    /// (0.05 ATR): it acts on the proximity; a claim nearer than the margin is
    /// credited into the tier field, which only lets it keep its slot.
    pub fn urgency(&self) -> u64 {
        if self.priority.is_none() && self.distance_atr_milli.is_none() && self.setup_rank.is_none()
        {
            return stock_feed::alloc::NO_URGENCY;
        }
        let tier = u64::from(self.priority.unwrap_or(u8::MAX));
        let proximity = u64::from(self.distance_atr_milli.unwrap_or(u32::MAX));
        let rank = self
            .setup_rank
            .map_or(RANK_UNKNOWN, u64::from)
            .min(RANK_UNKNOWN);
        (tier << 56) | (proximity << URGENCY_PROXIMITY_SHIFT) | (rank << 8)
    }
}

/// An instrument the producer wanted to name and could not place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnplacedDemand {
    /// The runtime's instrument id.
    pub instrument_id: String,
    /// The reason it would have carried.
    pub reason: DemandReason,
    /// Why it has no market, safe to show.
    pub why: String,
}

/// `hot_demand.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotDemandDocument {
    /// Always [`HOT_DEMAND_SCHEMA`].
    pub schema: String,
    /// The producer's instant, Unix nanoseconds.
    pub produced_at_ns: i64,
    /// Who wrote it (process and release), for a reader's report.
    pub producer: String,
    /// The demands, sorted by `(market, rank, requested_at_ns, instrument_id)`.
    pub entries: Vec<HotDemandEntry>,
    /// Demands without a market, sorted by instrument id.
    pub unplaced: Vec<UnplacedDemand>,
    /// The candidates holding a resting seat during their market's pre-open read span (module
    /// doc, "The pre-open seats"), sorted by `(market, instrument_id)`; absent = none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pre_open_seats: Vec<PreOpenSeat>,
}

/// One candidate's resting seat before its market's open (module doc, "The pre-open seats").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreOpenSeat {
    /// Market it trades on.
    pub market: MarketId,
    /// The runtime's instrument id, verbatim.
    pub instrument_id: String,
}

impl HotDemandDocument {
    /// A document with its entries in canonical order, so an unchanged set
    /// serializes to unchanged bytes.
    pub fn new(
        produced_at_ns: i64,
        producer: impl Into<String>,
        mut entries: Vec<HotDemandEntry>,
        mut unplaced: Vec<UnplacedDemand>,
    ) -> HotDemandDocument {
        entries.sort_by(|left, right| {
            (
                left.market.code(),
                left.reason.rank(),
                left.requested_at_ns,
                left.instrument_id.as_str(),
                left.strategy_id.as_deref(),
            )
                .cmp(&(
                    right.market.code(),
                    right.reason.rank(),
                    right.requested_at_ns,
                    right.instrument_id.as_str(),
                    right.strategy_id.as_deref(),
                ))
        });
        entries.dedup();
        unplaced.sort_by(|left, right| {
            (left.instrument_id.as_str(), left.reason.rank())
                .cmp(&(right.instrument_id.as_str(), right.reason.rank()))
        });
        unplaced.dedup();
        HotDemandDocument {
            schema: HOT_DEMAND_SCHEMA.to_string(),
            produced_at_ns,
            producer: producer.into(),
            entries,
            unplaced,
            pre_open_seats: Vec::new(),
        }
    }

    /// This document naming `seats` as the pre-open seats (module doc, "The pre-open seats"), in
    /// canonical order.
    #[must_use]
    pub fn with_pre_open_seats(mut self, mut seats: Vec<PreOpenSeat>) -> HotDemandDocument {
        seats.sort_by(|left, right| {
            (left.market.code(), left.instrument_id.as_str())
                .cmp(&(right.market.code(), right.instrument_id.as_str()))
        });
        seats.dedup();
        self.pre_open_seats = seats;
        self
    }

    /// The instrument ids of `market`'s pre-open seats.
    pub fn pre_open_seats_of(&self, market: MarketId) -> std::collections::BTreeSet<String> {
        self.pre_open_seats
            .iter()
            .filter(|seat| seat.market == market)
            .map(|seat| seat.instrument_id.clone())
            .collect()
    }

    /// Everything but the instant, for "did the set change".
    pub fn same_set(&self, other: &HotDemandDocument) -> bool {
        self.entries == other.entries
            && self.unplaced == other.unplaced
            && self.pre_open_seats == other.pre_open_seats
    }

    /// The document's demands for one market, as allocator [`Demand`]s. The
    /// weight is a placeholder: `HotSet::apply` re-prices every demand from
    /// its own feed count.
    ///
    /// # Errors
    ///
    /// [`StreamError::Config`] for an instrument id `InstrumentId` refuses.
    pub fn demands(&self, market: MarketId) -> Result<Vec<Demand>, StreamError> {
        self.entries
            .iter()
            .filter(|entry| entry.market == market)
            .map(|entry| {
                Ok(Demand {
                    instrument_id: InstrumentId::new(entry.instrument_id.as_str())?,
                    reason: entry.reason,
                    strategy_id: entry.strategy_id.clone(),
                    requested_at_ns: entry.requested_at_ns,
                    weight: 1,
                    urgency: entry.urgency(),
                    socket: entry.socket(),
                })
            })
            .collect()
    }

    /// Parses and checks a document.
    ///
    /// # Errors
    ///
    /// [`StreamError::Config`] for invalid JSON, another schema, an unknown
    /// key, or a negative instant.
    pub fn parse(bytes: &[u8]) -> Result<HotDemandDocument, StreamError> {
        let document: HotDemandDocument =
            serde_json::from_slice(bytes).map_err(|error| StreamError::Config {
                field: "hot demand",
                reason: format!("not a {HOT_DEMAND_SCHEMA} document: {error}"),
            })?;
        if document.schema != HOT_DEMAND_SCHEMA {
            return Err(StreamError::Config {
                field: "hot demand",
                reason: format!("schema {:?} is not {HOT_DEMAND_SCHEMA}", document.schema),
            });
        }
        if document.produced_at_ns <= 0
            || document
                .entries
                .iter()
                .any(|entry| entry.requested_at_ns < 0)
        {
            return Err(StreamError::Config {
                field: "hot demand",
                reason: "instants must be Unix nanoseconds".to_string(),
            });
        }
        Ok(document)
    }

    /// Reads `<state-dir>/hot_demand.v1.json`. `Ok(None)` when the runtime has
    /// not written one yet.
    ///
    /// # Errors
    ///
    /// The OS error for an unreadable file; [`HotDemandDocument::parse`]'s for
    /// an invalid one.
    pub fn read(state_dir: &Path) -> Result<Option<HotDemandDocument>, StreamError> {
        match std::fs::read(hot_demand_path(state_dir)) {
            Ok(bytes) => HotDemandDocument::parse(&bytes).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StreamError::Config {
                field: "hot demand",
                reason: format!("{}: {error}", hot_demand_path(state_dir).display()),
            }),
        }
    }

    /// Writes the document with a temp file, a sync and a rename, so a reader
    /// sees the previous complete document or this one, never a part.
    ///
    /// # Errors
    ///
    /// The OS error from creating, writing, syncing or renaming.
    pub fn write(&self, state_dir: &Path) -> io::Result<()> {
        use std::io::Write;
        let path = hot_demand_path(state_dir);
        let staging = state_dir.join(format!(".{HOT_DEMAND_FILE}.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        {
            let mut file = std::fs::File::create(&staging)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        std::fs::rename(&staging, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OVERHAUL-1103 D10: the pre-open seats travel in canonical order, a change of them is a
    /// change of the set (the document is written again), none leaves the key out — and a
    /// document without the key (an older producer) reads as no seat.
    #[test]
    fn the_pre_open_seats_round_trip_and_change_the_set() {
        let seat = |market: MarketId, id: &str| PreOpenSeat {
            market,
            instrument_id: id.to_owned(),
        };
        let plain = HotDemandDocument::new(5, "p", Vec::new(), Vec::new());
        let bytes = serde_json::to_vec(&plain).expect("json");
        assert!(
            !String::from_utf8_lossy(&bytes).contains("pre_open_seats"),
            "no seat, no key"
        );
        let seated =
            HotDemandDocument::new(5, "p", Vec::new(), Vec::new()).with_pre_open_seats(vec![
                seat(MarketId::Us, "KO"),
                seat(MarketId::Kr, "005930"),
                seat(MarketId::Kr, "000660"),
                seat(MarketId::Kr, "000660"),
            ]);
        assert_eq!(
            seated.pre_open_seats,
            [
                seat(MarketId::Kr, "000660"),
                seat(MarketId::Kr, "005930"),
                seat(MarketId::Us, "KO"),
            ]
        );
        assert!(!seated.same_set(&plain));
        let read =
            HotDemandDocument::parse(&serde_json::to_vec(&seated).expect("json")).expect("parses");
        assert_eq!(read, seated);
        assert_eq!(
            read.pre_open_seats_of(MarketId::Kr)
                .into_iter()
                .collect::<Vec<_>>(),
            ["000660", "005930"]
        );
        assert!(
            HotDemandDocument::parse(&bytes)
                .expect("parses")
                .pre_open_seats
                .is_empty()
        );
    }

    fn entry(market: MarketId, id: &str, reason: DemandReason, at: i64) -> HotDemandEntry {
        HotDemandEntry {
            market,
            instrument_id: id.to_string(),
            reason,
            strategy_id: Some("S04_SWING_BREAKOUT".to_string()),
            requested_at_ns: at,
            priority: None,
            distance_bp: None,
            band: None,
            setup_rank: None,
            distance_atr_milli: None,
            proximity_cause: None,
            watch_source: None,
        }
    }

    /// The same set in any order is the same document, a round trip through
    /// the file is exact, and a document of another shape is refused.
    #[test]
    fn the_document_is_canonical_and_round_trips() {
        let a = entry(
            MarketId::Kr,
            "KRX:005930",
            DemandReason::EntryNearCandidate,
            5,
        );
        let b = entry(MarketId::Kr, "KRX:000660", DemandReason::OpenPosition, 9);
        let c = entry(
            MarketId::Us,
            "NAS:AAPL",
            DemandReason::EntryNearCandidate,
            1,
        );
        let one = HotDemandDocument::new(10, "p", vec![a.clone(), b.clone(), c.clone()], vec![]);
        let two = HotDemandDocument::new(11, "p", vec![c, a, b.clone()], vec![]);
        assert!(one.same_set(&two));
        // Market, then priority: the open position leads KR.
        assert_eq!(one.entries[0], b);

        let dir = std::env::temp_dir().join(format!(
            "stock-stream-hot-demand-{}-{}",
            std::process::id(),
            crate::short_digest(format!("{:?}", std::time::SystemTime::now()).as_bytes())
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        assert_eq!(HotDemandDocument::read(&dir).expect("absent"), None);
        one.write(&dir).expect("written");
        assert_eq!(
            HotDemandDocument::read(&dir).expect("read"),
            Some(one.clone())
        );
        assert_eq!(
            one.demands(MarketId::Kr)
                .expect("demands")
                .iter()
                .map(|d| d.instrument_id.as_str().to_string())
                .collect::<Vec<_>>(),
            ["KRX:000660", "KRX:005930"]
        );
        let _ = std::fs::remove_dir_all(&dir);

        let mut other = serde_json::to_value(&one).expect("json");
        other["schema"] = serde_json::json!("hot_demand.v0");
        assert!(HotDemandDocument::parse(other.to_string().as_bytes()).is_err());
        let mut extra = serde_json::to_value(&one).expect("json");
        extra["priority_override"] = serde_json::json!(true);
        assert!(HotDemandDocument::parse(extra.to_string().as_bytes()).is_err());
    }

    /// The two precedence fields are optional both ways: a document without
    /// them reads as before (and writes the same bytes), one with them round
    /// trips, and the urgency puts a ready scenario before any observing
    /// candidate and the nearer trigger first inside a tier.
    #[test]
    fn precedence_is_optional_and_orders_inside_a_rank() {
        let plain = entry(MarketId::Kr, "000070", DemandReason::EntryNearCandidate, 5);
        let text = serde_json::to_string(&plain).expect("json");
        assert!(!text.contains("priority") && !text.contains("distance_bp"));
        assert_eq!(plain.urgency(), stock_feed::alloc::NO_URGENCY);
        let ready = HotDemandEntry {
            priority: Some(PRIORITY_SCENARIO_READY),
            distance_atr_milli: Some(9_000),
            ..plain.clone()
        };
        let near = HotDemandEntry {
            priority: Some(PRIORITY_OBSERVING),
            distance_atr_milli: Some(100),
            ..plain.clone()
        };
        let far = HotDemandEntry {
            distance_atr_milli: Some(4_000),
            ..near.clone()
        };
        let unknown = HotDemandEntry {
            distance_atr_milli: None,
            proximity_cause: Some("NO_ATR".to_owned()),
            watch_source: None,
            ..near.clone()
        };
        assert!(ready.urgency() < near.urgency());
        assert!(near.urgency() < far.urgency());
        assert!(far.urgency() < unknown.urgency());
        assert!(unknown.urgency() < plain.urgency());
        let document = HotDemandDocument::new(1, "p", vec![ready.clone(), far], vec![]);
        let bytes = serde_json::to_vec(&document).expect("json");
        assert_eq!(HotDemandDocument::parse(&bytes).expect("parse"), document);
    }

    /// Lead 46's order (2026-10-13, HOT proximity A-1), most significant first:
    /// tier, proximity in ATR, capital rank. A nearer line of the worst rank
    /// leads a farther one of the best; at equal proximity the rank decides;
    /// an unknown proximity and an unranked pair go last of their field; the
    /// band and the bp distance order nothing; the fields round trip and a
    /// document without them writes no key.
    #[test]
    fn the_proximity_in_atr_orders_a_tier_before_the_capital_rank() {
        let base = HotDemandEntry {
            priority: Some(PRIORITY_OBSERVING),
            ..entry(MarketId::Kr, "000070", DemandReason::EntryNearCandidate, 5)
        };
        let at = |milli: Option<u32>, rank: Option<u32>| HotDemandEntry {
            distance_atr_milli: milli,
            setup_rank: rank,
            ..base.clone()
        };
        let near_worst = at(Some(200), Some(40));
        let far_best = at(Some(1_500), Some(1));
        assert!(near_worst.urgency() < far_best.urgency());
        let same_best = at(Some(200), Some(1));
        assert!(same_best.urgency() < near_worst.urgency());
        let near_unranked = at(Some(200), None);
        assert!(near_worst.urgency() < near_unranked.urgency());
        let unknown_best = at(None, Some(1));
        assert!(far_best.urgency() < unknown_best.urgency());
        // The band and the bp distance are the record only.
        let banded = HotDemandEntry {
            band: Some(BAND_FAR),
            distance_bp: Some(9_999),
            ..near_worst.clone()
        };
        assert_eq!(banded.urgency(), near_worst.urgency());
        // The tier stays first: a ready scenario far off and unranked leads
        // every observing candidate.
        let ready = HotDemandEntry {
            priority: Some(PRIORITY_SCENARIO_READY),
            ..at(Some(90_000), None)
        };
        assert!(ready.urgency() < same_best.urgency());
        // A rank wider than the word holds ranks with the unranked.
        assert_eq!(
            at(Some(200), Some(1 << 20)).urgency(),
            near_unranked.urgency()
        );
        // The incumbent's margin is 0.05 ATR of the proximity field.
        assert_eq!(URGENCY_HYSTERESIS, 50 << URGENCY_PROXIMITY_SHIFT);
        assert_eq!(
            at(Some(250), Some(40)).urgency() - URGENCY_HYSTERESIS,
            near_worst.urgency()
        );
        let document =
            HotDemandDocument::new(1, "p", vec![same_best.clone(), unknown_best], vec![]);
        let text = serde_json::to_string(&document).expect("json");
        assert!(
            text.contains("\"distance_atr_milli\":200") && text.contains("\"setup_rank\":1"),
            "{text}"
        );
        assert_eq!(
            HotDemandDocument::parse(text.as_bytes()).expect("parse"),
            document
        );
        let plain = serde_json::to_string(&base).expect("json");
        assert!(
            !plain.contains("distance_atr_milli") && !plain.contains("proximity_cause"),
            "{plain}"
        );
    }

    /// FIX-1021 §2-5: a lot or a working order is always within reach of the
    /// socket; a candidate (or a watched name) only within one ATR of its line,
    /// inclusive; an unknown distance is not within reach — and the allocator's
    /// demand carries the verdict.
    #[test]
    fn only_a_claim_within_one_atr_of_its_line_reaches_the_socket() {
        let at = |reason: DemandReason, milli: Option<u32>| HotDemandEntry {
            priority: Some(PRIORITY_SCENARIO_READY),
            distance_atr_milli: milli,
            proximity_cause: milli.is_none().then(|| "NO_ATR".to_owned()),
            ..entry(MarketId::Kr, "005930", reason, 5)
        };
        assert!(at(DemandReason::OpenPosition, None).socket());
        assert!(at(DemandReason::PendingOrder, Some(9_000)).socket());
        assert!(at(DemandReason::EntryNearCandidate, Some(0)).socket());
        assert!(at(DemandReason::EntryNearCandidate, Some(SOCKET_REACH_MILLI_ATR)).socket());
        assert!(!at(DemandReason::EntryNearCandidate, Some(1_001)).socket());
        assert!(!at(DemandReason::EntryNearCandidate, None).socket());
        assert!(!at(DemandReason::SetupWatch, Some(1_400)).socket());
        let document = HotDemandDocument::new(
            1,
            "p",
            vec![
                at(DemandReason::EntryNearCandidate, Some(1_200)),
                HotDemandEntry {
                    instrument_id: "000660".to_owned(),
                    ..at(DemandReason::EntryNearCandidate, Some(400))
                },
            ],
            vec![],
        );
        let socket: Vec<(String, bool)> = document
            .demands(MarketId::Kr)
            .expect("demands")
            .into_iter()
            .map(|demand| (demand.instrument_id.as_str().to_owned(), demand.socket))
            .collect();
        assert_eq!(
            socket,
            [("000660".to_owned(), true), ("005930".to_owned(), false)]
        );
    }

    /// 2026-10-12: 1,691 candidates were discovered at 16:39:08, all
    /// `OBSERVING`, all claimed at that one instant, none with a distance —
    /// and the allocator's FIFO fell to the instrument code: the 20 US socket
    /// instruments were AA … ADSK. With the proximity and the capital rank
    /// stated, 1,000 simultaneous claims through the 40-wire allocator (two
    /// wires an instrument) grant exactly the 20 nearest their lines in ATR —
    /// here the last ids in code order — and no claim of the first 900 ids.
    #[test]
    fn a_simultaneous_discovery_is_not_granted_in_code_order() {
        const N: usize = 1_000;
        const LIMIT: usize = 40;
        let at = 1_791_790_748_567_973_800;
        let entries: Vec<HotDemandEntry> = (0..N)
            .map(|i| {
                // The leaders sit at the end of the code order: ids 980-999
                // are the nearest their lines in ATR, though of worse capital
                // ranks than many others.
                let lead = i >= N - 20;
                HotDemandEntry {
                    priority: Some(PRIORITY_OBSERVING),
                    setup_rank: Some(if lead { 30 } else { 1 + (i % 30) as u32 }),
                    distance_atr_milli: Some(if lead {
                        100 + i as u32 % 7
                    } else {
                        400 + (i % 500) as u32
                    }),
                    ..entry(
                        MarketId::Us,
                        &format!("U{i:04}"),
                        DemandReason::EntryNearCandidate,
                        at,
                    )
                }
            })
            .collect();
        let document = HotDemandDocument::new(at + 1, "p", entries, vec![]);
        let demands: Vec<Demand> = document
            .demands(MarketId::Us)
            .expect("demands")
            .into_iter()
            .map(|demand| Demand {
                weight: 2,
                ..demand
            })
            .collect();
        let mut allocator = stock_feed::alloc::Allocator::new(LIMIT, 60_000_000_000)
            .expect("allocator")
            .with_hysteresis(URGENCY_HYSTERESIS);
        let allocation = allocator.allocate(&demands, at + 2).expect("allocation");
        let granted: std::collections::BTreeSet<String> = allocation
            .subscribed
            .iter()
            .map(|subscription| subscription.instrument_id.as_str().to_string())
            .collect();
        let leaders: std::collections::BTreeSet<String> =
            (N - 20..N).map(|i| format!("U{i:04}")).collect();
        assert_eq!(granted, leaders);
        assert_eq!(allocation.granted_weight(), LIMIT);
        assert!(granted.iter().all(|id| id.as_str() >= "U0900"));
    }
}

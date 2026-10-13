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
//! (`OPEN_POSITION > PENDING_ORDER > PENDING_ENTRY > STARTER_ENTRY >
//! ENTRY_NEAR_CANDIDATE`)
//! plus the market it
//! trades on. The collector decides nothing about priority: the allocator
//! does, with its cap, its cooldown and its capacity-breach rule. What cannot
//! fit is the allocator's `rejected`/`capacity_breach`, and the collector
//! publishes it — an instrument without a feed has no intraday facts, which
//! the runner reads as `DATA_NOT_READY`, never as a quiet market.
//!
//! An instrument the producer could not place in a market is listed in
//! [`HotDemandDocument::unplaced`] rather than guessed into one.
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
    /// before [`PRIORITY_OBSERVING`]. Absent = the producer states none, and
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
}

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

/// The band an entry without one ranks in: after both.
const BAND_UNKNOWN: u64 = 2;
/// The widest capital rank the urgency word holds; a larger rank, or none,
/// ranks there.
const RANK_UNKNOWN: u64 = 0xFFFF;

impl HotDemandEntry {
    /// The allocator's in-rank precedence of this entry
    /// ([`stock_feed::alloc::Demand::urgency`]), most significant first: the
    /// tier (bits 56-63), the band (48-55), the capital rank (32-47), the
    /// distance (0-31) — lead 46's order (2026-10-12, decision c): a ready
    /// scenario before every observing candidate; inside a tier, a line within
    /// one ATR before a farther one; inside a band, the better capital rank;
    /// then the nearer line. Ties fall to the allocator's FIFO and then the
    /// instrument id. An entry that states none of the four is
    /// [`stock_feed::alloc::NO_URGENCY`]: the old FIFO. An entry with the tier
    /// and the distance only (an older producer) orders among its kind exactly
    /// as before: its band and rank sit at their unknown values alike.
    ///
    /// The allocator credits a held claim its hysteresis margin off this word
    /// (`Allocator::with_hysteresis`, 50 bp): it acts on the distance inside
    /// one band and rank; a claim whose distance is under the margin is
    /// credited into the field above, which only lets it keep its slot.
    pub fn urgency(&self) -> u64 {
        if self.priority.is_none()
            && self.distance_bp.is_none()
            && self.band.is_none()
            && self.setup_rank.is_none()
        {
            return stock_feed::alloc::NO_URGENCY;
        }
        let tier = u64::from(self.priority.unwrap_or(u8::MAX));
        let band = self.band.map_or(BAND_UNKNOWN, u64::from).min(0xFF);
        let rank = self
            .setup_rank
            .map_or(RANK_UNKNOWN, u64::from)
            .min(RANK_UNKNOWN);
        let distance = u64::from(self.distance_bp.unwrap_or(u32::MAX));
        (tier << 56) | (band << 48) | (rank << 32) | distance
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
        }
    }

    /// Everything but the instant, for "did the set change".
    pub fn same_set(&self, other: &HotDemandDocument) -> bool {
        self.entries == other.entries && self.unplaced == other.unplaced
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
            distance_bp: Some(900),
            ..plain.clone()
        };
        let near = HotDemandEntry {
            priority: Some(PRIORITY_OBSERVING),
            distance_bp: Some(10),
            ..plain.clone()
        };
        let far = HotDemandEntry {
            distance_bp: Some(400),
            ..near.clone()
        };
        let unknown = HotDemandEntry {
            distance_bp: None,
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

    /// Lead 46's order (2026-10-12, decision c), most significant first: tier,
    /// band, capital rank, distance. A far line of the best rank still follows
    /// a near line of the worst; inside a band the rank decides before the
    /// distance; an unknown band and an unranked pair go last of their field;
    /// both fields round trip and a document without them writes no key.
    #[test]
    fn the_band_and_the_capital_rank_order_inside_a_tier() {
        let base = HotDemandEntry {
            priority: Some(PRIORITY_OBSERVING),
            ..entry(MarketId::Kr, "000070", DemandReason::EntryNearCandidate, 5)
        };
        let at = |band: Option<u8>, rank: Option<u32>, distance: u32| HotDemandEntry {
            band,
            setup_rank: rank,
            distance_bp: Some(distance),
            ..base.clone()
        };
        let near_worst = at(Some(BAND_NEAR), Some(40), 300);
        let far_best = at(Some(BAND_FAR), Some(1), 5);
        assert!(near_worst.urgency() < far_best.urgency());
        let near_best_far_off = at(Some(BAND_NEAR), Some(1), 290);
        let near_worse_closer = at(Some(BAND_NEAR), Some(2), 10);
        assert!(near_best_far_off.urgency() < near_worse_closer.urgency());
        assert!(near_worse_closer.urgency() < near_worst.urgency());
        let near_unranked = at(Some(BAND_NEAR), None, 1);
        assert!(near_worst.urgency() < near_unranked.urgency());
        let unbanded = at(None, Some(1), 1);
        assert!(far_best.urgency() < unbanded.urgency());
        // The tier stays first: a ready scenario far off and unranked leads
        // every observing candidate.
        let ready = HotDemandEntry {
            priority: Some(PRIORITY_SCENARIO_READY),
            ..at(Some(BAND_FAR), None, 9_000)
        };
        assert!(ready.urgency() < near_best_far_off.urgency());
        // A rank wider than the word holds ranks with the unranked.
        assert_eq!(
            at(Some(BAND_NEAR), Some(1 << 20), 1).urgency(),
            near_unranked.urgency()
        );
        let document = HotDemandDocument::new(1, "p", vec![near_best_far_off.clone()], vec![]);
        let text = serde_json::to_string(&document).expect("json");
        assert!(
            text.contains("\"band\":0") && text.contains("\"setup_rank\":1"),
            "{text}"
        );
        assert_eq!(
            HotDemandDocument::parse(text.as_bytes()).expect("parse"),
            document
        );
        let plain = serde_json::to_string(&base).expect("json");
        assert!(
            !plain.contains("band") && !plain.contains("setup_rank"),
            "{plain}"
        );
    }

    /// 2026-10-12: 1,691 candidates were discovered at 16:39:08, all
    /// `OBSERVING`, all claimed at that one instant, none with a distance —
    /// and the allocator's FIFO fell to the instrument code: the 20 US socket
    /// instruments were AA … ADSK. With the band, the capital rank and the
    /// distance stated, 1,000 simultaneous claims through the 40-wire
    /// allocator (two wires an instrument) grant exactly the 20 that lead by
    /// (band, rank, distance) — here the last ids in code order — and no
    /// claim of the first 900 ids.
    #[test]
    fn a_simultaneous_discovery_is_not_granted_in_code_order() {
        const N: usize = 1_000;
        const LIMIT: usize = 40;
        let at = 1_791_790_748_567_973_800;
        let entries: Vec<HotDemandEntry> = (0..N)
            .map(|i| {
                // The leaders sit at the end of the code order: ids 980-999
                // are within an ATR, of the best capital ranks, nearest.
                let lead = i >= N - 20;
                HotDemandEntry {
                    priority: Some(PRIORITY_OBSERVING),
                    band: Some(if lead || i % 2 == 0 {
                        BAND_NEAR
                    } else {
                        BAND_FAR
                    }),
                    setup_rank: Some(if lead { 1 } else { 2 + (i % 30) as u32 }),
                    distance_bp: Some(if lead { 10 + i as u32 % 7 } else { 5 }),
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
            .with_hysteresis(50);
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

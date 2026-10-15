//! The sector indexes at a decision instant, read from the lake (SB-64, lead 46 2026-10-13: the
//! sector heat's own source) — KR the KIS industry indexes, US the Select Sector SPDRs, SPY and
//! QQQ: [`LakeSectorIndexes`] over the `sector_index_snap` dataset the collector's index poll
//! commits (`stock_stream::sector_index`). The weight-0 record rows of an instrument's sector and
//! `sector_return_today_pct` on the index where the deployment's table names one are the feature
//! layer's, read off this book (`stock_features::sector_context`, FEAT-SCORE-READINGS; the runner
//! hands it over as `score_sources::sector_index_book`).
//!
//! # The answer
//!
//! `book(market, at_ns)`: today's partition of the market — today being its local date of `at_ns` —
//! and its rows knowable
//! at `at_ns` (`pit_available_at_ns <= at_ns`; per index, the newest receipt at its highest
//! knowable revision). The book decides nothing; how old a row may be is the readings' rule
//! (`stock_features::sector_context::SECTOR_INDEX_MAX_AGE_NS`).
//!
//! # Memory
//!
//! Today's one partition: its `CURRENT` is probed once per instant asked and decoded again only when
//! its generation moved; a new KR date drops the old day.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_stream::sector_index::{
    SECTOR_INDEX_SNAP_DATASET, SectorIndexRow, read_committed_sector_indexes,
    sector_index_partition,
};

/// Why the book holds no row at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectorIndexState {
    /// Today's partition was read (it may hold no row yet).
    Read,
    /// The runner reads no such dataset (tests, a replay without a lake).
    NoSource,
    /// The partition could not be read.
    Unreadable,
}

/// The KR industry indexes knowable at an instant: per index id, its newest row.
#[derive(Clone, Debug, PartialEq)]
pub struct SectorIndexBook {
    /// Whether the partition was read.
    pub state: SectorIndexState,
    /// Index id → its newest knowable row.
    pub rows: BTreeMap<String, SectorIndexRow>,
}

impl SectorIndexBook {
    /// A book with no source.
    pub fn no_source() -> SectorIndexBook {
        SectorIndexBook {
            state: SectorIndexState::NoSource,
            rows: BTreeMap::new(),
        }
    }

    /// The book of `rows` at `at_ns` (module doc, "The answer").
    pub fn at(rows: &[SectorIndexRow], at_ns: i64) -> SectorIndexBook {
        let mut newest: BTreeMap<String, SectorIndexRow> = BTreeMap::new();
        for row in rows.iter().filter(|row| row.pit_available_at_ns <= at_ns) {
            let take = newest
                .get(&row.index_id)
                .is_none_or(|held| (row.ts_ns, row.revision) > (held.ts_ns, held.revision));
            if take {
                newest.insert(row.index_id.clone(), row.clone());
            }
        }
        SectorIndexBook {
            state: SectorIndexState::Read,
            rows: newest,
        }
    }
}

/// The runner's indexes (KR industry indexes, US index ETFs), read from the collector's committed
/// `sector_index_snap` generations (module doc) — per market, its own day.
#[derive(Debug)]
pub struct LakeSectorIndexes {
    root: PathBuf,
    days: BTreeMap<&'static str, Day>,
}

#[derive(Debug)]
struct Day {
    date: String,
    partition: String,
    /// Generation the held rows come from; `None` = nothing committed.
    generation: Option<u64>,
    /// Instant `CURRENT` was last probed at.
    probed_at_ns: Option<i64>,
    rows: Vec<SectorIndexRow>,
}

impl LakeSectorIndexes {
    /// Reads the `sector_index_snap` dataset below the lake `root`.
    pub fn new(root: impl Into<PathBuf>) -> LakeSectorIndexes {
        LakeSectorIndexes {
            root: root.into(),
            days: BTreeMap::new(),
        }
    }

    /// The indexes of `market` at `at_ns` (module doc).
    pub fn book(&mut self, market: MarketId, at_ns: i64) -> SectorIndexBook {
        let unreadable = || SectorIndexBook {
            state: SectorIndexState::Unreadable,
            rows: BTreeMap::new(),
        };
        let date = local_datetime(at_ns, market_tz(market))
            .date_naive()
            .to_string();
        if self
            .days
            .get(market.code())
            .is_none_or(|day| day.date != date)
        {
            let Ok(partition) = sector_index_partition(market, &date) else {
                return unreadable();
            };
            self.days.insert(
                market.code(),
                Day {
                    date,
                    partition,
                    generation: None,
                    probed_at_ns: None,
                    rows: Vec::new(),
                },
            );
        }
        let Some(day) = self.days.get_mut(market.code()) else {
            return unreadable();
        };
        match day.refresh(&self.root, at_ns) {
            Ok(()) => SectorIndexBook::at(&day.rows, at_ns),
            Err(()) => {
                // Read again at the next instant asked.
                day.generation = None;
                day.probed_at_ns = None;
                day.rows.clear();
                unreadable()
            }
        }
    }
}

impl Day {
    /// Probes `CURRENT` once per instant and decodes a moved generation.
    fn refresh(&mut self, root: &Path, at_ns: i64) -> Result<(), ()> {
        if self.probed_at_ns == Some(at_ns) {
            return Ok(());
        }
        self.probed_at_ns = Some(at_ns);
        let dir = layout::partition_dir(root, SECTOR_INDEX_SNAP_DATASET, &self.partition)
            .map_err(|_| ())?;
        let current = layout::read_current(&dir).map_err(|_| ())?;
        if current.is_none() {
            self.generation = None;
            self.rows.clear();
            return Ok(());
        }
        if current == self.generation {
            return Ok(());
        }
        let Some(committed) =
            read_committed_sector_indexes(root, &self.partition).map_err(|_| ())?
        else {
            self.generation = None;
            self.rows.clear();
            return Ok(());
        };
        if !committed.quarantined.is_empty() {
            return Err(());
        }
        self.rows = committed.rows;
        self.generation = Some(committed.generation);
        Ok(())
    }
}

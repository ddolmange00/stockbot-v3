//! The sector indexes at a decision instant, read from the lake (SB-64, lead 46 2026-10-13: the
//! sector heat's own source) — KR the KIS industry indexes, US the Select Sector SPDRs, SPY and
//! QQQ: [`LakeSectorIndexes`] over the `sector_index_snap` dataset the collector's index poll
//! commits (`stock_stream::sector_index`), the weight-0 record rows of an instrument's sector it
//! gives the playbook card ([`intraday_readings`]), and `sector_return_today_pct` on the index
//! where the deployment's table names one ([`sector_today_reading`]; lead 46 2026-10-13: the sector
//! heat on the index, as the RS rows).
//!
//! # The answer
//!
//! `book(market, at_ns)`: today's partition of the market — today being its local date of `at_ns` —
//! and its rows knowable
//! at `at_ns` (`pit_available_at_ns <= at_ns`; per index, the newest receipt at its highest
//! knowable revision). The book decides nothing; a row older than [`SECTOR_INDEX_MAX_AGE_NS`] is
//! stale and the readings say so.
//!
//! # The record rows (c2's SB-64 shape: `score_rec_<id>` on the `CAPITAL_DECISION`)
//!
//! The instrument's sector index is the sector context's pick (`derive_sector.rs`: KR its
//! `kis_sector_master` code's board index, US its NASDAQ sector's SPDR, through the deployment's
//! approved table); the market it is read against is its board's composite (KR `0001` KOSPI,
//! `1001` KOSDAQ) or SPY (US) — [`market_index_of`].
//!
//! | id | value | none when |
//! |---|---|---|
//! | `sector_index_intraday_pct` | the index's change from the previous close, % (KIS `bstp_nmix_prdy_ctrt`, verbatim → number) | below |
//! | `sector_index_intraday_vs_market_pp` | the same − the board composite's, %p | below · `MARKET_INDEX_MISSING` · `MARKET_INDEX_STALE` |
//! | `sector_index_intraday_age_s` | the index row's age at the decision, s | `SECTOR_INDEX_MISSING` |
//! | `sector_index_intraday_advance_pct` | advancers ÷ (advancers + decliners + unchanged) of the index's members today, % | below · `SECTOR_INDEX_NO_MEMBERS` |
//! | `sector_index_intraday_limit_up` | the index's members at the upper limit | below |
//!
//! "Below" = the pick's cause (`SECTOR_UNMAPPED`, `SECTOR_BASIS_NOT_DECLARED` /
//! `_NOT_APPROVED` / `_UNNAMED`), `SECTOR_INDEX_NO_SOURCE`
//! (the runner reads no such dataset), `SECTOR_INDEX_UNREADABLE` (the partition could not be
//! read), `SECTOR_INDEX_MISSING` (no row of the index today), `SECTOR_INDEX_STALE` (number = the
//! row's age, s), `SECTOR_INDEX_VALUELESS` (the answer carried no such value), `SECTOR_INDEX_NO_BREADTH` (an index ETF
//! states no member breadth). Never `0`.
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

use super::score_inputs::{Missing, Reading};

/// The age past which an index row is stale: two poll periods and a half (`[U]`, the poll is every
/// `stock_stream::sector_index::SECTOR_INDEX_POLL_PERIOD`, 60 s — the ranking lists' rule).
pub const SECTOR_INDEX_MAX_AGE_NS: i64 = 150 * 1_000_000_000;
/// The record row ids (c2's SB-64 `RECORD_ROWS`).
pub const SECTOR_INDEX_INTRADAY_PCT: &str = "sector_index_intraday_pct";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_VS_MARKET_PP: &str = "sector_index_intraday_vs_market_pp";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_AGE_S: &str = "sector_index_intraday_age_s";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_ADVANCE_PCT: &str = "sector_index_intraday_advance_pct";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_LIMIT_UP: &str = "sector_index_intraday_limit_up";
/// Every record row this module states, in order.
pub const SECTOR_INDEX_RECORD_ROWS: [&str; 5] = [
    SECTOR_INDEX_INTRADAY_PCT,
    SECTOR_INDEX_INTRADAY_VS_MARKET_PP,
    SECTOR_INDEX_INTRADAY_AGE_S,
    SECTOR_INDEX_INTRADAY_ADVANCE_PCT,
    SECTOR_INDEX_INTRADAY_LIMIT_UP,
];
const NS_PER_S: f64 = 1_000_000_000.0;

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

fn missing(code: &'static str, value: i64, detail: impl Into<String>) -> Missing {
    Missing {
        code,
        value,
        detail: detail.into(),
    }
}

/// The parsed number of a verbatim value.
fn number(value: Option<&String>) -> Option<f64> {
    value
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|number| number.is_finite())
}

/// The row of `index_id` usable at `at_ns`, or why not (`stale` / `absent` the codes to say).
fn usable<'b>(
    book: &'b SectorIndexBook,
    index_id: &str,
    at_ns: i64,
    absent: &'static str,
    stale: &'static str,
) -> Result<&'b SectorIndexRow, Missing> {
    match book.state {
        SectorIndexState::NoSource => {
            return Err(missing(
                "SECTOR_INDEX_NO_SOURCE",
                1,
                "the runner reads no sector_index_snap",
            ));
        }
        SectorIndexState::Unreadable => {
            return Err(missing(
                "SECTOR_INDEX_UNREADABLE",
                1,
                "today's sector_index_snap partition could not be read",
            ));
        }
        SectorIndexState::Read => {}
    }
    let row = book
        .rows
        .get(index_id)
        .ok_or_else(|| missing(absent, 1, format!("{index_id}: no row today")))?;
    let age = at_ns.saturating_sub(row.ts_ns);
    if age > SECTOR_INDEX_MAX_AGE_NS {
        return Err(missing(
            stale,
            age / 1_000_000_000,
            format!(
                "{index_id}: the newest row is {} s old",
                age / 1_000_000_000
            ),
        ));
    }
    Ok(row)
}

/// The board composite (KR) or market basis (US) an index is read against: `KRIDX0xxx` →
/// `KRIDX0001` (KOSPI), `KRIDX1xxx` → `KRIDX1001` (KOSDAQ), a US index ETF → `SPY`.
pub fn market_index_of(index_id: &str) -> String {
    match index_id.strip_prefix(stock_stream::sector_index::SECTOR_INDEX_PREFIX) {
        Some(code) if code.starts_with('1') => stock_stream::sector_index::index_id("1001"),
        Some(_) => stock_stream::sector_index::index_id("0001"),
        None => "SPY".to_owned(),
    }
}

/// The record rows of an instrument whose sector index is `index` (its id, or why it has none —
/// the sector context's pick, `derive_sector.rs`) at `at_ns` (module doc, "The record rows").
pub fn intraday_readings(
    index: Result<&str, Missing>,
    book: &SectorIndexBook,
    at_ns: i64,
) -> Vec<(&'static str, Reading)> {
    let all = |cause: Missing| -> Vec<(&'static str, Reading)> {
        SECTOR_INDEX_RECORD_ROWS
            .iter()
            .map(|id| (*id, Err(cause.clone())))
            .collect()
    };
    let index_id = match index {
        Ok(index_id) => index_id.to_owned(),
        Err(cause) => return all(cause),
    };
    let row = match usable(
        book,
        &index_id,
        at_ns,
        "SECTOR_INDEX_MISSING",
        "SECTOR_INDEX_STALE",
    ) {
        Ok(row) => row,
        Err(cause) => {
            let mut readings = all(cause.clone());
            // A row that is there but old still has an age.
            if cause.code == "SECTOR_INDEX_STALE"
                && let Some(row) = book.rows.get(&index_id)
            {
                readings[2] = (
                    SECTOR_INDEX_INTRADAY_AGE_S,
                    Ok(at_ns.saturating_sub(row.ts_ns) as f64 / NS_PER_S),
                );
            }
            return readings;
        }
    };
    let valueless = |what: &str| {
        missing(
            "SECTOR_INDEX_VALUELESS",
            1,
            format!("{index_id}: the answer carried no {what}"),
        )
    };
    // An index ETF states no member breadth: a fact of the source, never a 0.
    let breadth_less = row.board == "US";
    let no_breadth = || {
        missing(
            "SECTOR_INDEX_NO_BREADTH",
            1,
            format!("{index_id}: an index ETF states no member breadth"),
        )
    };
    let pct = number(row.day_change_pct.as_ref()).ok_or_else(|| valueless("change"));
    let market_id = market_index_of(&index_id);
    let vs_market = pct.clone().and_then(|own| {
        let market_row = usable(
            book,
            &market_id,
            at_ns,
            "MARKET_INDEX_MISSING",
            "MARKET_INDEX_STALE",
        )?;
        let market_pct = number(market_row.day_change_pct.as_ref()).ok_or_else(|| {
            missing(
                "MARKET_INDEX_MISSING",
                1,
                format!("{market_id}: the answer carried no change"),
            )
        })?;
        Ok(own - market_pct)
    });
    let advance = if breadth_less {
        Err(no_breadth())
    } else {
        (|| {
            let up = number(row.advancers.as_ref()).ok_or_else(|| valueless("advancers"))?;
            let down = number(row.decliners.as_ref()).ok_or_else(|| valueless("decliners"))?;
            let flat = number(row.unchanged.as_ref()).ok_or_else(|| valueless("unchanged"))?;
            let members = up + down + flat;
            if members <= 0.0 {
                return Err(missing(
                    "SECTOR_INDEX_NO_MEMBERS",
                    0,
                    format!("{index_id}: no member traded today"),
                ));
            }
            Ok(up / members * 100.0)
        })()
    };
    let limit_up = if breadth_less {
        Err(no_breadth())
    } else {
        number(row.limit_up.as_ref()).ok_or_else(|| valueless("limit-up count"))
    };
    vec![
        (SECTOR_INDEX_INTRADAY_PCT, pct),
        (SECTOR_INDEX_INTRADAY_VS_MARKET_PP, vs_market),
        (
            SECTOR_INDEX_INTRADAY_AGE_S,
            Ok(at_ns.saturating_sub(row.ts_ns) as f64 / NS_PER_S),
        ),
        (SECTOR_INDEX_INTRADAY_ADVANCE_PCT, advance),
        (SECTOR_INDEX_INTRADAY_LIMIT_UP, limit_up),
    ]
}

/// Where the decision stands to today's regular session ([`sector_today_reading`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodayPhase {
    /// Inside the regular session.
    InSession,
    /// After today's regular session completed.
    AfterClose,
    /// Before it opened, or a day without one.
    BeforeOpen,
}

/// `sector_return_today_pct` on the sector index (lead 46 2026-10-13: the sector heat on the index,
/// as the RS rows) — the index's change from the previous close, %:
///
/// * in the session, its intraday row (`SECTOR_INDEX_MISSING` · `SECTOR_INDEX_STALE` ·
///   `SECTOR_INDEX_VALUELESS` · the book's state);
/// * after the close, today's last row whatever its age (the closing value), else the latest
///   session's `D1` return;
/// * before the open, the latest completed session's `D1` return (`d1_return_pct`, the daily lane's
///   last two closes) — `SECTOR_BASIS_SHORT` without it.
///
/// Never the members' cap-weighted mean in its place.
pub fn sector_today_reading(
    index_id: &str,
    book: &SectorIndexBook,
    phase: TodayPhase,
    d1_return_pct: Option<f64>,
    at_ns: i64,
) -> Reading {
    let from_d1 = || {
        d1_return_pct.ok_or_else(|| {
            missing(
                "SECTOR_BASIS_SHORT",
                0,
                format!("{index_id}: no two settled daily closes"),
            )
        })
    };
    match phase {
        TodayPhase::InSession => {
            let row = usable(
                book,
                index_id,
                at_ns,
                "SECTOR_INDEX_MISSING",
                "SECTOR_INDEX_STALE",
            )?;
            number(row.day_change_pct.as_ref()).ok_or_else(|| {
                missing(
                    "SECTOR_INDEX_VALUELESS",
                    1,
                    format!("{index_id}: the answer carried no change"),
                )
            })
        }
        TodayPhase::AfterClose => match book
            .rows
            .get(index_id)
            .and_then(|row| number(row.day_change_pct.as_ref()))
        {
            Some(pct) => Ok(pct),
            None => from_d1(),
        },
        TodayPhase::BeforeOpen => from_d1(),
    }
}

//! The ranking lists (KRX's, and the US exchanges' — `stock_stream::ranks::RankList`) at a decision instant, read from the lake: [`LakeRanks`] over the
//! `rank_snap` dataset the collector's ranking poll commits (`stock_stream::ranks`), the source of
//! the intraday momentum discovery (`plan/impl/STR-32-playbooks.md` §3, `INTRADAY_MOMENTUM_V1`,
//! `discovery.rs` "The intraday momentum rule").
//!
//! # The answer
//!
//! `book(market, at_ns)`: the market's own partition (KR and US alike).
//! Today's partition — today being the market's local date of `at_ns` — and its rows
//! knowable at `at_ns` (`pit_available_at_ns <= at_ns`; per `(list, board, ts_ns, rank)` the
//! highest knowable revision). Per `(list, board)` the newest answer is the snapshot; a snapshot
//! older than [`RANK_MAX_AGE_NS`] is stale and lists nobody (the poll failed or fell behind — a
//! failed call writes no row):
//!
//! | snapshots | state |
//! |---|---|
//! | no row | `Unknown { NoObservation }` |
//! | every snapshot stale | `Unknown { Stale }` |
//! | the partition cannot be read | `Unknown { LakeUnreadable }` |
//! | at least one fresh snapshot | `Ready` — its `OK` lines are the members ([`RankListing`]); a stale `(list, board)` is named in [`RankBook::stale`] |
//!
//! A member's listing keeps the line's own clocks (`ts_ns` = the answer's receipt, the instant
//! the listing became knowable) and its values verbatim; nothing is parsed into a number here.
//! The book decides nothing: the rule (`discovery.rs`) promotes a member, the universe gate
//! (`universe_gate.rs`) applies the floors.
//!
//! # Memory
//!
//! Today's one partition: its `CURRENT` is probed once per instant asked and decoded again only
//! when its generation moved; a new local date drops the old day.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_stream::ranks::{
    RANK_SNAP_DATASET, RankList, RankRow, RankState, rank_partition, read_committed_ranks,
};

use crate::service::{HostError, Result};

/// The age past which a list's newest answer lists nobody: two poll periods and a half
/// (`[U]`, the poll is every `stock_stream::ranks::RANK_POLL_PERIOD`, 60 s).
pub const RANK_MAX_AGE_NS: i64 = 150 * 1_000_000_000;

/// Why the lists are not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RankUnknown {
    /// The runner reads no ranking source.
    NoSource,
    /// No row today.
    NoObservation,
    /// Every list's newest answer is older than [`RANK_MAX_AGE_NS`].
    Stale,
    /// The partition could not be read.
    LakeUnreadable,
}

impl RankUnknown {
    /// Stable spelling.
    pub const fn code(self) -> &'static str {
        match self {
            RankUnknown::NoSource => "NO_RANK_SOURCE",
            RankUnknown::NoObservation => "NO_RANK_OBSERVATION",
            RankUnknown::Stale => "RANK_STALE",
            RankUnknown::LakeUnreadable => "RANK_LAKE_UNREADABLE",
        }
    }
}

/// What the book can say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "why", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RankBookState {
    /// The market has no lists (US).
    NotApplicable,
    /// Nothing is known, and why.
    Unknown(RankUnknown),
    /// At least one fresh snapshot.
    Ready,
}

/// One line that listed a member, as committed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RankListing {
    /// The list.
    pub list: RankList,
    /// The board asked.
    pub board: String,
    /// The line's position, 1 = first.
    pub rank: u32,
    /// The answer's receipt: the instant the listing became knowable.
    pub ts_ns: i64,
    /// The row's PIT clocks.
    pub available_at_ns: i64,
    pub ingested_at_ns: i64,
    /// The answer's values, verbatim.
    pub change_rate: Option<String>,
    pub cum_volume: Option<String>,
    pub cum_turnover: Option<String>,
    pub strength: Option<String>,
}

/// The lists at an instant (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RankBook {
    /// What the book can say.
    pub state: RankBookState,
    /// The newest snapshot's receipt read, when any.
    pub snapshot_ns: Option<i64>,
    /// Members: instrument → the lines that list it, in `(list, board)` order.
    pub members: BTreeMap<String, Vec<RankListing>>,
    /// The `(list, board)` snapshots too old to list anyone.
    pub stale: Vec<(RankList, String)>,
    /// Lines without an instrument code in the fresh snapshots.
    pub unreadable: u64,
}

impl RankBook {
    /// A book that lists nobody, in `state`.
    pub fn empty(state: RankBookState) -> RankBook {
        RankBook {
            state,
            snapshot_ns: None,
            members: BTreeMap::new(),
            stale: Vec::new(),
            unreadable: 0,
        }
    }

    /// The book of a source that keeps none.
    pub fn no_source(market: MarketId) -> RankBook {
        let _ = market;
        RankBook::empty(RankBookState::Unknown(RankUnknown::NoSource))
    }

    /// The book with its members restricted to `keep` (the runner's universe of the market); the dropped
    /// ones returned, so a caller can say who the lists named outside it.
    pub fn retain_members(&mut self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let dropped: Vec<String> = self
            .members
            .keys()
            .filter(|instrument| !keep(instrument))
            .cloned()
            .collect();
        for instrument in &dropped {
            self.members.remove(instrument);
        }
        dropped
    }
}

/// A member the lists named outside the runner's universe of their market, and why
/// ([`outside_cause`]).
///
/// The cause is decided from what the runner holds only: its daily feeds' instrument
/// lists, the market each view placed an instrument on, and the derivations'
/// benchmarks. It does not read the instrument master's class (ETF, ETN, …) nor whether
/// the lake holds the name's rows, so neither is ever stated as a cause.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OutsideUniverse {
    /// The instrument the lists named.
    pub instrument: String,
    /// `BENCHMARK` · `OTHER_MARKET:<market>` · `LISTED_NOT_PLACED` ·
    /// `NOT_IN_DEPLOYED_UNIVERSE:<as of>` · `NOT_IN_DAILY_FEED`.
    pub code: String,
    /// What was read.
    pub detail: String,
}

/// [`outside_cause`]'s code of a name the deployment's universe does not hold.
pub const NOT_IN_DEPLOYED_UNIVERSE: &str = "NOT_IN_DEPLOYED_UNIVERSE";

/// One daily feed of the lists' market, as [`outside_cause`] reads it.
#[derive(Clone, Copy, Debug)]
pub struct DailyFeedRead<'a> {
    /// The `OHLCV.D1` route.
    pub route: &'a str,
    /// The partition it reads.
    pub partition: &'a str,
    /// The lake generation it reads.
    pub generation: u64,
    /// The instruments it lists.
    pub instruments: &'a BTreeSet<String>,
}

/// Why `instrument`, a member of `market`'s lists, is outside the runner's universe of
/// `market`, decided in this order:
///
/// 1. `BENCHMARK` — `benchmark`: a derivation reads it as a context series, never a
///    universe member (a daily feed may list it).
/// 2. `OTHER_MARKET:<market>` — `placed` names the other market: a view placed it there.
/// 3. `LISTED_NOT_PLACED` — one of `feeds` lists it, and no view has placed it on a market
///    yet (none of its facts reached common truth).
/// 4. `NOT_IN_DEPLOYED_UNIVERSE:<as of>` — none of `feeds` (the market's daily feeds) lists
///    it and no view placed it: the deployment's universe, resolved through the session
///    `deployed_as_of` (`shadow_config.v1` `runner.universe_as_of`, the session the deploy
///    read the lake and the universe file through), does not hold it — a name listed or
///    over the floor since joins at the next morning's deploy (C1-4, lead 46 2026-10-13,
///    option (B)); without the session stated, `NOT_IN_DEPLOYED_UNIVERSE`. The detail names
///    every feed read with its route, partition, generation and instrument count.
/// 5. `NOT_IN_DAILY_FEED` — the market has no daily feed open.
pub fn outside_cause(
    instrument: &str,
    market: MarketId,
    benchmark: bool,
    placed: Option<MarketId>,
    feeds: &[DailyFeedRead<'_>],
    deployed_as_of: Option<chrono::NaiveDate>,
) -> OutsideUniverse {
    let read = |feed: &DailyFeedRead<'_>| {
        format!(
            "{} partition={} generation={} instruments={}",
            feed.route,
            feed.partition,
            feed.generation,
            feed.instruments.len()
        )
    };
    let (code, detail) = if benchmark {
        (
            "BENCHMARK".to_owned(),
            format!("a {} derivation reads it as its benchmark", market.code()),
        )
    } else if let Some(other) = placed.filter(|placed| *placed != market) {
        (
            format!("OTHER_MARKET:{}", other.code()),
            format!(
                "a view placed it on {}, not {}",
                other.code(),
                market.code()
            ),
        )
    } else if let Some(feed) = feeds
        .iter()
        .find(|feed| feed.instruments.contains(instrument))
    {
        (
            "LISTED_NOT_PLACED".to_owned(),
            format!(
                "daily feed {} lists it; no view has placed it on a market",
                read(feed)
            ),
        )
    } else if feeds.is_empty() {
        (
            "NOT_IN_DAILY_FEED".to_owned(),
            format!("no daily feed of {} is open", market.code()),
        )
    } else {
        let feeds: Vec<String> = feeds.iter().map(read).collect();
        (
            match deployed_as_of {
                Some(day) => format!("{NOT_IN_DEPLOYED_UNIVERSE}:{day}"),
                None => NOT_IN_DEPLOYED_UNIVERSE.to_owned(),
            },
            format!(
                "daily feeds read: {}; none lists it, no view placed it",
                feeds.join(", ")
            ),
        )
    };
    OutsideUniverse {
        instrument: instrument.to_owned(),
        code,
        detail,
    }
}

/// The book `rows` (one market day's, any order) state at `at_ns` (module doc, "The answer").
pub fn book_at(rows: &[RankRow], at_ns: i64) -> RankBook {
    // Per line, the highest revision knowable at `at_ns`.
    let mut lines: BTreeMap<(RankList, &str, i64, u32), &RankRow> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.pit_available_at_ns <= at_ns) {
        let key = (row.list, row.board.as_str(), row.ts_ns, row.rank);
        let held = lines.entry(key).or_insert(row);
        if row.revision > held.revision {
            *held = row;
        }
    }
    if lines.is_empty() {
        return RankBook::empty(RankBookState::Unknown(RankUnknown::NoObservation));
    }
    // Per (list, board), the newest answer.
    let mut newest: BTreeMap<(RankList, &str), i64> = BTreeMap::new();
    for &(list, board, ts, _) in lines.keys() {
        let held = newest.entry((list, board)).or_insert(ts);
        *held = (*held).max(ts);
    }
    let mut book = RankBook::empty(RankBookState::Ready);
    book.snapshot_ns = newest.values().copied().max();
    let fresh: Vec<(RankList, &str, i64)> = newest
        .iter()
        .filter_map(|(&(list, board), &ts)| {
            if at_ns.saturating_sub(ts) > RANK_MAX_AGE_NS {
                book.stale.push((list, board.to_owned()));
                None
            } else {
                Some((list, board, ts))
            }
        })
        .collect();
    if fresh.is_empty() {
        book.state = RankBookState::Unknown(RankUnknown::Stale);
        return book;
    }
    for (list, board, ts) in fresh {
        for (_, row) in lines.range((list, board, ts, 0)..=(list, board, ts, u32::MAX)) {
            match (&row.instrument_id, row.state) {
                (Some(instrument), RankState::Ok) => {
                    book.members
                        .entry(instrument.clone())
                        .or_default()
                        .push(RankListing {
                            list,
                            board: board.to_owned(),
                            rank: row.rank,
                            ts_ns: row.ts_ns,
                            available_at_ns: row.pit_available_at_ns,
                            ingested_at_ns: row.ingested_at_ns,
                            change_rate: row.change_rate.clone(),
                            cum_volume: row.cum_volume.clone(),
                            cum_turnover: row.cum_turnover.clone(),
                            strength: row.strength.clone(),
                        });
                }
                _ => book.unreadable += 1,
            }
        }
    }
    book
}

/// The runner's ranking lists, read from the collector's committed `rank_snap` generations
/// (module doc).
#[derive(Debug)]
pub struct LakeRanks {
    root: PathBuf,
    /// Per market code, today's partition.
    days: std::collections::BTreeMap<&'static str, Day>,
}

#[derive(Debug)]
struct Day {
    date: String,
    partition: String,
    /// Generation the held rows come from; `None` = nothing committed.
    generation: Option<u64>,
    /// Instant `CURRENT` was last probed at.
    probed_at_ns: Option<i64>,
    rows: Vec<RankRow>,
}

impl LakeRanks {
    /// Reads the `rank_snap` dataset below the lake `root`.
    pub fn new(root: impl Into<PathBuf>) -> LakeRanks {
        LakeRanks {
            root: root.into(),
            days: std::collections::BTreeMap::new(),
        }
    }

    /// The lists of `market` at `at_ns` (module doc).
    pub fn book(&mut self, market: MarketId, at_ns: i64) -> RankBook {
        let date = local_datetime(at_ns, market_tz(market))
            .date_naive()
            .to_string();
        if self
            .days
            .get(market.code())
            .is_none_or(|day| day.date != date)
        {
            let Ok(partition) = rank_partition(market, &date) else {
                return RankBook::empty(RankBookState::Unknown(RankUnknown::LakeUnreadable));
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
            return RankBook::empty(RankBookState::Unknown(RankUnknown::LakeUnreadable));
        };
        match day.refresh(&self.root, at_ns) {
            Ok(()) => book_at(&day.rows, at_ns),
            Err(_) => {
                // Read again at the next instant asked.
                day.generation = None;
                day.probed_at_ns = None;
                day.rows.clear();
                RankBook::empty(RankBookState::Unknown(RankUnknown::LakeUnreadable))
            }
        }
    }
}

impl Day {
    /// Probes `CURRENT` once per instant and decodes a moved generation.
    fn refresh(&mut self, root: &Path, at_ns: i64) -> Result<()> {
        if self.probed_at_ns == Some(at_ns) {
            return Ok(());
        }
        self.probed_at_ns = Some(at_ns);
        let partition = self.partition.as_str();
        let dir = layout::partition_dir(root, RANK_SNAP_DATASET, partition)
            .map_err(|error| lake(partition, error))?;
        let current = layout::read_current(&dir).map_err(|error| lake(partition, error))?;
        if current.is_none() {
            self.generation = None;
            self.rows.clear();
            return Ok(());
        }
        if current == self.generation {
            return Ok(());
        }
        let Some(committed) =
            read_committed_ranks(root, partition).map_err(|error| lake(partition, error))?
        else {
            self.generation = None;
            self.rows.clear();
            return Ok(());
        };
        if !committed.quarantined.is_empty() {
            return Err(lake(
                partition,
                format!(
                    "generation {} has files that did not verify",
                    committed.generation
                ),
            ));
        }
        self.rows = committed.rows;
        self.generation = Some(committed.generation);
        Ok(())
    }
}

fn lake(partition: &str, error: impl std::fmt::Display) -> HostError {
    HostError::Composition(format!("rank lake {partition}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use stock_stream::ranks::parse_rank_answer;

    const S: i64 = 1_000_000_000;
    const T0: i64 = 1_790_557_200 * S;

    fn rows(list: RankList, board: &str, at: i64, codes: &[&str]) -> Vec<RankRow> {
        let key = list.ticker_key();
        let lines: Vec<_> = codes
            .iter()
            .map(|code| json!({ key: code, "prdy_ctrt": "7.5" }))
            .collect();
        parse_rank_answer(&json!({ "output": lines }), list, board, at).unwrap()
    }

    #[test]
    fn the_newest_fresh_snapshot_of_each_list_names_the_members() {
        let mut all = rows(RankList::Volume, "0001", T0, &["005930", "000660"]);
        all.extend(rows(RankList::Volume, "0001", T0 + 60 * S, &["000660", ""]));
        all.extend(rows(RankList::Fluct, "1001", T0 + 60 * S, &["196170"]));
        let book = book_at(&all, T0 + 90 * S);
        assert_eq!(book.state, RankBookState::Ready);
        assert_eq!(book.snapshot_ns, Some(T0 + 60 * S));
        assert_eq!(
            book.members.keys().map(String::as_str).collect::<Vec<_>>(),
            ["000660", "196170"],
            "005930 was in the older answer only"
        );
        assert_eq!(book.unreadable, 1);
        let listing = &book.members["000660"][0];
        assert_eq!((listing.rank, listing.ts_ns), (1, T0 + 60 * S));
        assert_eq!(listing.change_rate.as_deref(), Some("7.5"), "verbatim");
    }

    #[test]
    fn nothing_knowable_or_only_stale_answers_list_nobody() {
        let all = rows(RankList::Volume, "0001", T0, &["005930"]);
        assert_eq!(
            book_at(&all, T0 - 1).state,
            RankBookState::Unknown(RankUnknown::NoObservation),
            "not yet knowable"
        );
        let stale = book_at(&all, T0 + RANK_MAX_AGE_NS + 1);
        assert_eq!(stale.state, RankBookState::Unknown(RankUnknown::Stale));
        assert!(stale.members.is_empty());
        assert_eq!(stale.stale, [(RankList::Volume, "0001".to_owned())]);
    }

    #[test]
    fn a_stale_list_beside_a_fresh_one_is_named_not_read() {
        let mut all = rows(RankList::Volume, "0001", T0, &["005930"]);
        all.extend(rows(RankList::Fluct, "0001", T0 + 200 * S, &["000660"]));
        let book = book_at(&all, T0 + 210 * S);
        assert_eq!(book.state, RankBookState::Ready);
        assert_eq!(book.members.keys().collect::<Vec<_>>(), ["000660"]);
        assert_eq!(book.stale, [(RankList::Volume, "0001".to_owned())]);
    }

    #[test]
    fn members_outside_the_universe_are_dropped_and_named() {
        let all = rows(RankList::Volume, "0001", T0, &["005930", "252670"]);
        let mut book = book_at(&all, T0 + S);
        let dropped = book.retain_members(|instrument| instrument != "252670");
        assert_eq!(dropped, ["252670"]);
        assert_eq!(book.members.keys().collect::<Vec<_>>(), ["005930"]);
    }

    #[test]
    fn each_member_outside_the_universe_states_its_cause() {
        let listed: BTreeSet<String> = ["005930", "069500"].map(str::to_owned).into();
        let feeds = [DailyFeedRead {
            route: "kr-d1",
            partition: "2026-10",
            generation: 7,
            instruments: &listed,
        }];
        let as_of = "2026-10-12".parse().ok();
        let cause = |id, benchmark, placed| {
            outside_cause(id, MarketId::Kr, benchmark, placed, &feeds, as_of)
        };
        // The benchmark is listed by the feed and placed on KR: still a benchmark.
        let benchmark = cause("069500", true, Some(MarketId::Kr));
        assert_eq!(benchmark.code, "BENCHMARK");
        let other = cause("AAPL", false, Some(MarketId::Us));
        assert_eq!(other.code, "OTHER_MARKET:US");
        assert_eq!(other.detail, "a view placed it on US, not KR");
        let unplaced = cause("005930", false, None);
        assert_eq!(unplaced.code, "LISTED_NOT_PLACED");
        assert_eq!(
            unplaced.detail,
            "daily feed kr-d1 partition=2026-10 generation=7 instruments=2 lists it; no view \
             has placed it on a market"
        );
        let absent = cause("252670", false, None);
        assert_eq!(
            absent,
            OutsideUniverse {
                instrument: "252670".to_owned(),
                code: "NOT_IN_DEPLOYED_UNIVERSE:2026-10-12".to_owned(),
                detail: "daily feeds read: kr-d1 partition=2026-10 generation=7 instruments=2; \
                         none lists it, no view placed it"
                    .to_owned(),
            }
        );
        // Without the deployment's session stated: the bare code.
        let undated = outside_cause("252670", MarketId::Kr, false, None, &feeds, None);
        assert_eq!(undated.code, "NOT_IN_DEPLOYED_UNIVERSE");
        let no_feed = outside_cause("NVDA", MarketId::Us, false, None, &[], None);
        assert_eq!(no_feed.code, "NOT_IN_DAILY_FEED");
        assert_eq!(no_feed.detail, "no daily feed of US is open");
    }

    #[test]
    fn no_partition_committed_reads_as_no_observation() {
        let mut ranks = LakeRanks::new(std::env::temp_dir().join("no-such-rank-lake"));
        assert_eq!(
            ranks.book(MarketId::Us, T0).state,
            RankBookState::Unknown(RankUnknown::NoObservation),
            "the US lists are polled too (US_UP, US_AMOUNT)"
        );
        assert_eq!(
            ranks.book(MarketId::Kr, T0).state,
            RankBookState::Unknown(RankUnknown::NoObservation),
            "no partition committed reads as no observation"
        );
    }
}

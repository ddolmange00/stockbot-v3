//! The book at a decision instant, read from the lake: [`LakeQuotes`], the
//! runner's [`QuoteSource`] over the `quotes` dataset the collector commits
//! (`stock_stream::quotes`, `stock-stream --quotes`).
//!
//! # The answer
//!
//! `quote(market, instrument, at_ns)` reads today's partition of
//! `instrument` — today being the market's local date of `at_ns` — and takes,
//! among its committed rows whose `pit_available_at_ns <= at_ns`, the one with
//! the greatest `(ts_ns, revision)`: the newest book that was knowable at
//! `at_ns`. A row received after `at_ns` is never an answer, and neither is a
//! book from another day. At an equal `(ts_ns, revision)` the later-received
//! row is the answer (FIX-1025 D3): a quiet socket book and a REST snapshot of
//! the same unchanged book share the book's last-change second (the KR
//! snapshot's `aspr_acpt_hour`), and the snapshot — the later look — must win,
//! or the query that was asked for a fresh book leaves the answer on the
//! socket's old event time.
//!
//! | newest knowable row | answer |
//! |---|---|
//! | `NORMAL` | the top of book, `HEALTHY` |
//! | `STALE` (delivered past the collector's quote SLA) | the top of book, `STALE` |
//! | `LOCKED` (bid = ask) | the top of book, `DEGRADED` |
//! | `CROSSED`, `ONE_SIDED`, `EMPTY` | `None`: no two-sided book to size or gate on — never the book before it |
//! | none: no partition today, no row of the instrument, none knowable yet | `None` |
//!
//! `None` is the planner's "quote absent" (`DATA_NOT_READY`) and
//! management's absent quote; nothing is filled in.
//!
//! # Which clock the age is judged on
//!
//! The quote carries two clocks (`PreflightQuote`, "Two clocks"): its
//! `event_at_ns` is always the book's own event time (`occurred_at_ns`), and
//! its `as_of_ns` — the clock the planner's, management's and preflight's
//! tolerance judge — depends on how the book reached the lake:
//!
//! | row `source_id` | `as_of_ns` (freshness) | why |
//! |---|---|---|
//! | the REST tape's (`stock_stream::tape::TAPE_SOURCE_ID`, `kis-rest`) | the row's receipt (`pit_available_at_ns`) | a snapshot is an observation made when it was queried: the book was that book at the query, however long ago it last changed (owner decision 2026-10-08, "REST 호가 신선도 기준 = 조회 시각 기준으로 변경") |
//! | any other (the socket's `kis-ws`) | the book's event time (`occurred_at_ns`) | a stream publishes a book when it changes; a quiet book ages here exactly like a lost one — the lake cannot tell the two apart, and the tolerance decides |
//!
//! The tolerance itself is not changed, and no event time is rewritten: a
//! REST row's receipt is the instant the collector received *that* answer,
//! never of a later poll the lake did not record.
//!
//! A socket row of a name the collector carries on the trade feed alone is
//! the top of book its last print carried (FIX-1021 §2-5,
//! `stock_stream::pipeline` "Top of book from the trade feed"; the ten-level
//! book is a held name's): one level, its event time the print's — a name
//! that stops printing ages here like a quiet book.
//!
//! # What it reads
//!
//! Committed generations only: `CURRENT`, its manifest and the files it names
//! (`stock_stream::quotes::read_committed_quotes`, every row checked against
//! the `quotes.v2` row contract; a `quotes.v1` generation reads with no
//! depth). A partition's `CURRENT` is probed once per instant asked — every
//! question of one tick reads one generation — and the partition is decoded
//! again only when that generation moved.
//!
//! # Memory
//!
//! Today's partitions of each market only: a new local date drops the old
//! day. Per instrument asked about, the answer at the last instant asked plus
//! the rows of the generation not yet knowable then — in a live run none, since
//! a row is committed after it was received. An instant earlier than the last
//! one asked for the instrument re-reads the generation instead of answering
//! from a kept row that may not have been knowable yet.
//!
//! # Errors
//!
//! A lake read that fails, a generation with a file that did not verify, a
//! generation under another schema, a row that breaks the row contract or
//! names another market, a book finer than the market's price scale: an
//! error, never `None` — "absent" would hide a broken lake behind
//! `DATA_NOT_READY`.
//!
//! # VI
//!
//! The same reader answers the instrument's KRX VI state from the collector's
//! `vi_state` dataset below the same root and in the same bucket layout
//! (`vi.rs` `LakeVi`, `QuoteSource::vi`).
//!
//! # Price scale
//!
//! Bid and ask are answered at the market's one price scale
//! (`MarketId::price_scale`, `source.rs` "One price scale per market"),
//! brought up exactly from the row's own; a finer row is refused, never
//! rounded.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, MAX_BUCKETS};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_execution::PreflightQuote;
use stock_lake::layout;
use stock_provider::quote::QuoteQualityKind;
use stock_stream::quotes::{
    LADDER_LEVELS, QUOTES_DATASET, QuoteRow, quotes_partition, read_committed_quotes,
};
use stock_stream::tape::TAPE_SOURCE_ID;

use super::ranks::{LakeRanks, RankBook};
use super::runner::QuoteSource;
use super::vi::{LakeVi, ViState};
use crate::service::{HostError, Result};

/// The runner's book, read from the collector's committed `quotes`
/// generations (module doc).
#[derive(Debug)]
pub struct LakeQuotes {
    root: PathBuf,
    buckets: u16,
    /// Per market code, today's partitions.
    days: BTreeMap<&'static str, Day>,
    /// The trade-flow partitions read (`stock_stream::flow`): partition → (generation, rows).
    flows: BTreeMap<String, (u64, Vec<stock_stream::flow::FlowRow>)>,
    /// The VI state below the same root and layout.
    vi: LakeVi,
    /// The KRX ranking lists below the same root (`ranks.rs`).
    ranks: LakeRanks,
    /// The KR industry indexes below the same root (`sector_index.rs`, SB-64).
    sector_indexes: super::sector_index::LakeSectorIndexes,
}

/// One market's current local date and the partitions read on it.
#[derive(Debug)]
struct Day {
    date: String,
    partitions: BTreeMap<String, Partition>,
}

/// What is kept of one partition.
#[derive(Debug, Default)]
struct Partition {
    /// Generation the held rows come from; `None` when nothing was committed
    /// at the last probe.
    generation: Option<u64>,
    /// Instant `CURRENT` was last probed at.
    probed_at_ns: Option<i64>,
    /// Per instrument asked about.
    held: BTreeMap<String, Held>,
}

/// What is kept of one instrument's rows in the partition's generation.
#[derive(Debug)]
struct Held {
    /// The instant `latest` answers for.
    asked_ns: i64,
    /// The greatest `(ts_ns, revision)` among the rows knowable at `asked_ns`.
    latest: Option<QuoteRow>,
    /// The rows not yet knowable at `asked_ns`, latest availability first, so
    /// the next one to become knowable is at the end.
    ahead: Vec<QuoteRow>,
}

impl Held {
    /// The instrument's rows of a generation, as known at `at_ns`.
    fn new(mut rows: Vec<QuoteRow>, at_ns: i64) -> Held {
        rows.sort_by_key(|row| {
            std::cmp::Reverse((row.pit_available_at_ns, row.ts_ns, row.revision))
        });
        let mut held = Held {
            asked_ns: at_ns,
            latest: None,
            ahead: rows,
        };
        held.advance(at_ns);
        held
    }

    /// Takes every row knowable at `at_ns`, which is not before `asked_ns`. Rows come in receipt
    /// order, so at an equal `(ts_ns, revision)` the later-received one replaces the held one
    /// (module doc, "The answer": a later look at the same book).
    fn advance(&mut self, at_ns: i64) {
        while let Some(row) = self.ahead.pop_if(|row| row.pit_available_at_ns <= at_ns) {
            if self
                .latest
                .as_ref()
                .is_none_or(|held| (row.ts_ns, row.revision) >= (held.ts_ns, held.revision))
            {
                self.latest = Some(row);
            }
        }
        self.asked_ns = self.asked_ns.max(at_ns);
    }
}

impl LakeQuotes {
    /// Reads the `quotes` dataset below the lake `root` (`data/lake/canonical`,
    /// the root the collector's `--lake-root` names), in the collector's
    /// default bucket layout (`INTRADAY_DEFAULT_BUCKETS`).
    pub fn new(root: impl Into<PathBuf>) -> LakeQuotes {
        let root = root.into();
        LakeQuotes {
            vi: LakeVi::new(root.clone()),
            ranks: LakeRanks::new(root.clone()),
            sector_indexes: super::sector_index::LakeSectorIndexes::new(root.clone()),
            root,
            buckets: INTRADAY_DEFAULT_BUCKETS,
            days: BTreeMap::new(),
            flows: BTreeMap::new(),
        }
    }

    /// [`LakeQuotes::new`] for a collector that writes `buckets` hash buckets
    /// per intraday partition. Refused outside `1..=MAX_BUCKETS`.
    pub fn with_buckets(root: impl Into<PathBuf>, buckets: u16) -> Result<LakeQuotes> {
        if buckets == 0 || buckets > MAX_BUCKETS {
            return Err(HostError::Contract(
                "a quotes reader's bucket count is within 1..=MAX_BUCKETS",
            ));
        }
        let root = root.into();
        Ok(LakeQuotes {
            vi: LakeVi::with_buckets(root.clone(), buckets)?,
            buckets,
            ..LakeQuotes::new(root)
        })
    }
}

impl LakeQuotes {
    /// The newest row of `instrument`'s book knowable at `at_ns` (module doc,
    /// "The answer"), before any condition is folded.
    fn row_at(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<QuoteRow>> {
        if instrument.trim().is_empty() {
            return Err(HostError::Contract("a quote names its instrument"));
        }
        let date = local_datetime(at_ns, market_tz(market))
            .date_naive()
            .to_string();
        let partition = quotes_partition(market, &date, instrument, self.buckets)
            .map_err(|error| HostError::Composition(format!("quotes partition: {error}")))?;
        let day = self.days.entry(market.code()).or_insert_with(|| Day {
            date: date.clone(),
            partitions: BTreeMap::new(),
        });
        if day.date != date {
            *day = Day {
                date,
                partitions: BTreeMap::new(),
            };
        }
        day.partitions
            .entry(partition.clone())
            .or_default()
            .answer(&self.root, &partition, market, instrument, at_ns)
    }
}

impl QuoteSource for LakeQuotes {
    fn quote(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<PreflightQuote>> {
        match self.row_at(market, instrument, at_ns)? {
            Some(row) => preflight(&row, market),
            None => Ok(None),
        }
    }

    fn book_depth(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<BookDepth>> {
        match self.row_at(market, instrument, at_ns)? {
            Some(row) => book_depth(&row, market).map(Some),
            None => Ok(None),
        }
    }

    fn vi(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> ViState {
        self.vi.vi(market, instrument, at_ns)
    }

    fn vi_source(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        self.vi.vi_source(market, instrument, at_ns)
    }

    fn broker_limits(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Option<stock_execution::PriceBand> {
        self.vi.broker_limits(market, instrument, at_ns)
    }

    fn ranks(&mut self, market: MarketId, at_ns: i64) -> RankBook {
        self.ranks.book(market, at_ns)
    }

    fn sector_indexes(
        &mut self,
        market: MarketId,
        at_ns: i64,
    ) -> super::sector_index::SectorIndexBook {
        self.sector_indexes.book(market, at_ns)
    }

    fn session_flow(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<SessionFlow>> {
        Ok(self
            .flow_rows(market, instrument, at_ns)?
            .and_then(|rows| session_flow(rows, instrument, at_ns)))
    }

    fn minute_flow(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<stock_features::MinuteFlow>> {
        Ok(self
            .flow_rows(market, instrument, at_ns)?
            .and_then(|rows| minute_flow(rows, instrument, at_ns)))
    }
}

impl LakeQuotes {
    /// Today's committed `trade_flow` rows of `instrument`'s partition (the generation `CURRENT`
    /// names, read again only when it moved); `None` when nothing is committed.
    fn flow_rows(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<&[stock_stream::flow::FlowRow]>> {
        if instrument.trim().is_empty() {
            return Err(HostError::Contract("a flow names its instrument"));
        }
        let date = local_datetime(at_ns, market_tz(market))
            .date_naive()
            .to_string();
        let partition = quotes_partition(market, &date, instrument, self.buckets)
            .map_err(|error| HostError::Composition(format!("flow partition: {error}")))?;
        let dir = layout::partition_dir(
            &self.root,
            stock_stream::flow::TRADE_FLOW_DATASET,
            &partition,
        )
        .map_err(|error| lake(&partition, error))?;
        let Some(current) = layout::read_current(&dir).map_err(|error| lake(&partition, error))?
        else {
            return Ok(None);
        };
        // Today's partitions only: another date drops what was read.
        self.flows
            .retain(|kept, _| kept.contains(&format!("date={date}")));
        if self
            .flows
            .get(&partition)
            .is_none_or(|(generation, _)| *generation != current)
        {
            let Some(committed) = stock_stream::flow::read_committed_flow(&self.root, &partition)
                .map_err(|error| lake(&partition, error))?
            else {
                return Ok(None);
            };
            if !committed.quarantined.is_empty() {
                return Err(lake(
                    &partition,
                    format!(
                        "files that did not verify: {}",
                        committed.quarantined.join("; ")
                    ),
                ));
            }
            self.flows
                .insert(partition.clone(), (committed.generation, committed.rows));
        }
        Ok(Some(
            self.flows
                .get(&partition)
                .map(|(_, rows)| rows.as_slice())
                .unwrap_or(&[]),
        ))
    }
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필': `instrument`'s trade flow of the day by minute among
/// `rows` (one day's partition) at `at_ns` — of each second the highest revision received by then
/// (as [`session_flow`]), summed into its minute, a minute with a row not on the print's own
/// aggressor code marked approximate (G2 safety audit 2 LOW 9); the newest row's side source.
/// `None` without such a row.
pub(crate) fn minute_flow(
    rows: &[stock_stream::flow::FlowRow],
    instrument: &str,
    at_ns: i64,
) -> Option<stock_features::MinuteFlow> {
    const MINUTE: i64 = 60_000_000_000;
    let mut best: BTreeMap<i64, &stock_stream::flow::FlowRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.instrument_id == instrument && row.pit_available_at_ns <= at_ns)
    {
        if best
            .get(&row.ts_ns)
            .is_none_or(|kept| kept.revision < row.revision)
        {
            best.insert(row.ts_ns, row);
        }
    }
    let last = best.values().next_back()?;
    let side_source = if last.side_source == stock_stream::flow::SIDE_BIVL_ASVL_DELTA {
        stock_stream::flow::SIDE_BIVL_ASVL_DELTA
    } else {
        stock_stream::flow::SIDE_CCLD_DVSN
    };
    let mut minutes: BTreeMap<i64, stock_features::FlowMinute> = BTreeMap::new();
    for row in best.values() {
        let start_ns = row.ts_ns.div_euclid(MINUTE) * MINUTE;
        let minute = minutes
            .entry(start_ns)
            .or_insert(stock_features::FlowMinute {
                start_ns,
                buy: 0,
                sell: 0,
                other: 0,
                approximate: false,
            });
        minute.buy = minute.buy.saturating_add(row.buy_volume);
        minute.sell = minute.sell.saturating_add(row.sell_volume);
        minute.other = minute.other.saturating_add(row.other_volume);
        // G2 safety audit 2 LOW 9: a row not on the print's own aggressor code marks its minute.
        minute.approximate |= row.side_source != stock_stream::flow::SIDE_CCLD_DVSN;
    }
    Some(stock_features::MinuteFlow {
        minutes: minutes.into_values().collect(),
        side_source,
    })
}

/// `SESSION.FLOW` (SB-64, keys agreed with c2 2026-10-13): an instrument's trade flow of the
/// session as knowable at an instant, from the collector's per-second `trade_flow` rows. Plain
/// `Copy` data; `None` keys are values the rows do not state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionFlow {
    /// The newest 체결강도 (scale 2).
    pub cttr_last: Option<Fixed>,
    /// The mean 체결강도 of the last completed minute (scale 2, half to even).
    pub cttr_m1_mean: Option<Fixed>,
    /// Buy-initiated volume of the last completed minute.
    pub buy_vol_m1: i64,
    /// Sell-initiated volume of the last completed minute.
    pub sell_vol_m1: i64,
    /// Buy / (buy + sell) volume of the session so far (scale 6); `None` without a sided print.
    pub buy_ratio_session: Option<Fixed>,
    /// The newest row's receipt (the reading's age clock).
    pub as_of_ns: i64,
    /// How the rows read the side (`CCLD_DVSN`, `BIVL_ASVL_DELTA`).
    pub side_source: &'static str,
}

/// The [`SessionFlow`] of `instrument` among `rows` (one day's partition) at `at_ns`: of each
/// second the highest revision received by then; `None` without such a row.
pub(crate) fn session_flow(
    rows: &[stock_stream::flow::FlowRow],
    instrument: &str,
    at_ns: i64,
) -> Option<SessionFlow> {
    const MINUTE: i64 = 60_000_000_000;
    let mut best: BTreeMap<i64, &stock_stream::flow::FlowRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.instrument_id == instrument && row.pit_available_at_ns <= at_ns)
    {
        if best
            .get(&row.ts_ns)
            .is_none_or(|kept| kept.revision < row.revision)
        {
            best.insert(row.ts_ns, row);
        }
    }
    let last = best.values().next_back()?;
    let minute_end = at_ns.div_euclid(MINUTE) * MINUTE;
    let minute = (minute_end - MINUTE)..minute_end;
    let (mut buy_m1, mut sell_m1, mut cttr_sum, mut cttr_n) = (0i64, 0i64, 0i128, 0i128);
    let (mut buy, mut sell) = (0i128, 0i128);
    for row in best.values() {
        buy += i128::from(row.buy_volume);
        sell += i128::from(row.sell_volume);
        if minute.contains(&row.ts_ns) {
            buy_m1 = buy_m1.saturating_add(row.buy_volume);
            sell_m1 = sell_m1.saturating_add(row.sell_volume);
            if let Some(cttr) = row.cttr {
                cttr_sum += i128::from(cttr);
                cttr_n += 1;
            }
        }
    }
    let half_even = |num: i128, den: i128| -> i64 {
        let (q, r) = (num.div_euclid(den), num.rem_euclid(den));
        (if 2 * r > den || (2 * r == den && q % 2 != 0) {
            q + 1
        } else {
            q
        }) as i64
    };
    let side_source = if last.side_source == stock_stream::flow::SIDE_BIVL_ASVL_DELTA {
        stock_stream::flow::SIDE_BIVL_ASVL_DELTA
    } else {
        stock_stream::flow::SIDE_CCLD_DVSN
    };
    Some(SessionFlow {
        cttr_last: best
            .values()
            .rev()
            .find_map(|row| row.cttr)
            .and_then(|raw| Fixed::new(raw, 2).ok()),
        cttr_m1_mean: (cttr_n > 0)
            .then(|| half_even(cttr_sum, cttr_n))
            .and_then(|raw| Fixed::new(raw, 2).ok()),
        buy_vol_m1: buy_m1,
        sell_vol_m1: sell_m1,
        buy_ratio_session: (buy + sell > 0)
            .then(|| half_even(buy * 1_000_000, buy + sell))
            .and_then(|raw| Fixed::new(raw, 6).ok()),
        as_of_ns: last.pit_available_at_ns,
        side_source,
    })
}

impl Partition {
    /// The newest row of `instrument` knowable at `at_ns`, reading the
    /// partition when its generation moved or the instrument is not held for
    /// that instant.
    fn answer(
        &mut self,
        root: &Path,
        partition: &str,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<QuoteRow>> {
        let mut read = false;
        if self.probed_at_ns != Some(at_ns) {
            self.probed_at_ns = Some(at_ns);
            let dir = layout::partition_dir(root, QUOTES_DATASET, partition)
                .map_err(|error| lake(partition, error))?;
            let current = layout::read_current(&dir).map_err(|error| lake(partition, error))?;
            if current.is_none() {
                self.generation = None;
                self.held.clear();
                return Ok(None);
            }
            read = current != self.generation;
        } else if self.generation.is_none() {
            return Ok(None);
        }
        read |= self
            .held
            .get(instrument)
            .is_none_or(|held| at_ns < held.asked_ns);
        if read {
            self.read(root, partition, market, instrument, at_ns)?;
        }
        let Some(held) = self.held.get_mut(instrument) else {
            return Ok(None);
        };
        held.advance(at_ns);
        Ok(held.latest.clone())
    }

    /// Decodes the committed generation and rebuilds every held instrument
    /// from it, each as of the instant it last answered for, and `instrument`
    /// as of `at_ns`.
    fn read(
        &mut self,
        root: &Path,
        partition: &str,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<()> {
        let Some(committed) =
            read_committed_quotes(root, partition).map_err(|error| lake(partition, error))?
        else {
            self.generation = None;
            self.held.clear();
            return Ok(());
        };
        if !committed.quarantined.is_empty() {
            return Err(lake(
                partition,
                format!(
                    "generation {} has files that did not verify: {}",
                    committed.generation,
                    committed.quarantined.join("; ")
                ),
            ));
        }
        let mut asked: BTreeMap<String, i64> = self
            .held
            .iter()
            .map(|(id, held)| (id.clone(), held.asked_ns))
            .collect();
        asked.insert(instrument.to_string(), at_ns);
        let mut rows: BTreeMap<String, Vec<QuoteRow>> = BTreeMap::new();
        for row in committed.rows {
            if !asked.contains_key(&row.instrument_id) {
                continue;
            }
            if row.market != market.code() {
                return Err(lake(
                    partition,
                    format!(
                        "{} at {} is a {} row in a {} partition",
                        row.instrument_id,
                        row.ts_ns,
                        row.market,
                        market.code()
                    ),
                ));
            }
            rows.entry(row.instrument_id.clone()).or_default().push(row);
        }
        self.held = asked
            .into_iter()
            .map(|(id, asked_ns)| {
                let mine = rows.remove(&id).unwrap_or_default();
                (id, Held::new(mine, asked_ns))
            })
            .collect();
        self.generation = Some(committed.generation);
        Ok(())
    }
}

/// The quote a row states, or `None` for a book with no two-sided top
/// (module doc, "The answer").
/// Imbalance scale of [`BookDepth`] (`(bid - ask) / (bid + ask)`, −1..1).
pub const IMBALANCE_SCALE: u8 = 6;
/// `book_cause`: the book publishes no ladder (a US level-one book, a REST
/// top-of-book, or a row of a generation before `quotes.v3`).
pub const BOOK_NO_LADDER: &str = "BOOK_NO_LADDER";
/// `book_cause`: the newest book is crossed, one-sided or empty.
pub const BOOK_NOT_TWO_SIDED: &str = "BOOK_NOT_TWO_SIDED";

/// The depth of the newest book of an instrument (SB-64 `BOOK.DEPTH`, keys agreed
/// with c2 2026-10-13): what the score rows (record only, weight 0), the PB-BRK
/// pivot sell-depth check and the position machine's flow axis read. Plain `Copy`
/// data at the market's price scale; a value the book does not state is `None`
/// and `cause` says why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookDepth {
    /// Σ the first five bid sizes (`bid_sum5`).
    pub bid_sum5: Option<i64>,
    /// Σ the first five ask sizes (`ask_sum5`).
    pub ask_sum5: Option<i64>,
    /// Σ the first ten bid sizes (`bid_sum10`).
    pub bid_sum10: Option<i64>,
    /// Σ the first ten ask sizes (`ask_sum10`).
    pub ask_sum10: Option<i64>,
    /// `(bid_sum5 − ask_sum5) / (bid_sum5 + ask_sum5)` at [`IMBALANCE_SCALE`].
    pub imbalance5: Option<Fixed>,
    /// The same over ten levels.
    pub imbalance10: Option<Fixed>,
    /// Best ask − best bid in ticks of the bid's tick.
    pub spread_ticks: Option<i64>,
    /// The ladder's bids, best first (`bid_px<k>`/`bid_qty<k>`).
    pub bids: [Option<(Fixed, i64)>; LADDER_LEVELS],
    /// The ladder's asks, best first (`ask_px<k>`/`ask_qty<k>`).
    pub asks: [Option<(Fixed, i64)>; LADDER_LEVELS],
    /// The freshness clock (module doc, "Which clock the age is judged on");
    /// `book_age_ms` = the decision instant − this.
    pub as_of_ns: i64,
    /// The book's own event time.
    pub event_at_ns: i64,
    /// Why a value is missing ([`BOOK_NO_LADDER`], [`BOOK_NOT_TWO_SIDED`]).
    pub cause: Option<&'static str>,
}

/// The [`BookDepth`] of a committed row (module doc, "Price scale": the row's
/// scale brought up to the market's, a finer one refused).
pub(crate) fn book_depth(row: &QuoteRow, market: MarketId) -> Result<BookDepth> {
    let market_scale = market.price_scale();
    let as_of_ns = if row.source_id == TAPE_SOURCE_ID {
        row.pit_available_at_ns
    } else {
        row.occurred_at_ns
    };
    let mut out = BookDepth {
        bid_sum5: None,
        ask_sum5: None,
        bid_sum10: None,
        ask_sum10: None,
        imbalance5: None,
        imbalance10: None,
        spread_ticks: None,
        bids: [None; LADDER_LEVELS],
        asks: [None; LADDER_LEVELS],
        as_of_ns,
        event_at_ns: row.occurred_at_ns,
        cause: None,
    };
    let scale = row.price_scale.unwrap_or(market_scale);
    if scale > market_scale {
        return Err(HostError::Composition(format!(
            "quote row {} at {}: price scale {scale} is finer than the {market} price scale \
             {market_scale}",
            row.instrument_id, row.ts_ns
        )));
    }
    let price =
        |raw: i64| -> Result<Fixed> { Ok(Fixed::new(raw, scale)?.normalize_to(market_scale)?) };
    if let (Some(bid), Some(ask)) = (row.bid_price, row.ask_price)
        && bid < ask
    {
        let bid = price(bid)?;
        let ask = price(ask)?;
        if let Ok(tick) = stock_data::tick::tick_size(market, bid)
            && tick.raw() > 0
        {
            out.spread_ticks = Some((ask.raw() - bid.raw()) / tick.raw());
        }
    } else {
        out.cause = Some(BOOK_NOT_TWO_SIDED);
    }
    let Some(ladder) = &row.ladder else {
        out.cause = out.cause.or(Some(BOOK_NO_LADDER));
        return Ok(out);
    };
    for (k, level) in ladder.iter().take(LADDER_LEVELS).enumerate() {
        if let (Some(p), Some(q)) = (level.bid_price, level.bid_size) {
            out.bids[k] = Some((price(p)?, q));
        }
        if let (Some(p), Some(q)) = (level.ask_price, level.ask_size) {
            out.asks[k] = Some((price(p)?, q));
        }
    }
    let sum = |side: &[Option<(Fixed, i64)>]| -> i64 {
        side.iter()
            .flatten()
            .map(|(_, q)| *q)
            .fold(0i64, i64::saturating_add)
    };
    let imbalance = |bid: i64, ask: i64| -> Result<Option<Fixed>> {
        let total = i128::from(bid) + i128::from(ask);
        if total <= 0 {
            return Ok(None);
        }
        let num = (i128::from(bid) - i128::from(ask)) * 1_000_000;
        let (q, r) = (num.div_euclid(total), num.rem_euclid(total));
        let rounded = if 2 * r > total || (2 * r == total && q % 2 != 0) {
            q + 1
        } else {
            q
        };
        Ok(Some(Fixed::new(rounded as i64, IMBALANCE_SCALE)?))
    };
    if ladder.len() >= 5 {
        let (b, a) = (sum(&out.bids[..5]), sum(&out.asks[..5]));
        out.bid_sum5 = Some(b);
        out.ask_sum5 = Some(a);
        out.imbalance5 = imbalance(b, a)?;
    }
    if ladder.len() >= LADDER_LEVELS {
        let (b, a) = (sum(&out.bids), sum(&out.asks));
        out.bid_sum10 = Some(b);
        out.ask_sum10 = Some(a);
        out.imbalance10 = imbalance(b, a)?;
    }
    Ok(out)
}

pub(crate) fn preflight(row: &QuoteRow, market: MarketId) -> Result<Option<PreflightQuote>> {
    let quality = match row.quality {
        QuoteQualityKind::Normal => Quality::Healthy,
        QuoteQualityKind::Stale => Quality::Stale,
        QuoteQualityKind::Locked => Quality::Degraded,
        QuoteQualityKind::Crossed | QuoteQualityKind::OneSided | QuoteQualityKind::Empty => {
            return Ok(None);
        }
    };
    let (Some(bid), Some(bid_size), Some(ask), Some(ask_size), Some(scale)) = (
        row.bid_price,
        row.bid_size,
        row.ask_price,
        row.ask_size,
        row.price_scale,
    ) else {
        return Err(HostError::Composition(format!(
            "quote row {} at {} is {} without both sides",
            row.instrument_id,
            row.ts_ns,
            row.quality.code()
        )));
    };
    // The market's one price scale (module doc, "Price scale").
    let market_scale = market.price_scale();
    if scale > market_scale {
        return Err(HostError::Composition(format!(
            "quote row {} at {}: price scale {scale} is finer than the {market} price scale \
             {market_scale}",
            row.instrument_id, row.ts_ns
        )));
    }
    // The freshness clock (module doc, "Which clock the age is judged on").
    let as_of_ns = if row.source_id == TAPE_SOURCE_ID {
        row.pit_available_at_ns
    } else {
        row.occurred_at_ns
    };
    PreflightQuote::new(
        Fixed::new(bid, scale)?.normalize_to(market_scale)?,
        Fixed::new(ask, scale)?.normalize_to(market_scale)?,
        Fixed::new(bid_size, 0)?,
        Fixed::new(ask_size, 0)?,
        as_of_ns,
        quality,
    )
    .and_then(|quote| quote.with_event_at(row.occurred_at_ns))
    .map(Some)
    .map_err(|deny| {
        HostError::Composition(format!(
            "quote row {} at {}: {deny}",
            row.instrument_id, row.ts_ns
        ))
    })
}

/// A lake failure on `partition`, as the runner's error.
fn lake(partition: &str, error: impl std::fmt::Display) -> HostError {
    HostError::Composition(format!("quotes lake {partition}: {error}"))
}

#[cfg(test)]
mod flow_tests {
    use super::*;
    use stock_stream::flow::{FlowRow, SIDE_CCLD_DVSN};

    const MINUTE: i64 = 60_000_000_000;
    const T0: i64 = 1_789_344_000_000_000_000; // 09:00 KST, a whole minute

    fn row(second: i64, buy: i64, sell: i64, cttr: Option<i64>, revision: u32) -> FlowRow {
        let ts = T0 + second * 1_000_000_000;
        FlowRow {
            instrument_id: "005930".to_owned(),
            market: "KR".to_owned(),
            ts_ns: ts,
            buy_volume: buy,
            sell_volume: sell,
            other_volume: 0,
            trades: 1,
            cttr,
            side_source: SIDE_CCLD_DVSN.to_owned(),
            pit_available_at_ns: ts + 500_000_000,
            ingested_at_ns: ts + 500_000_000,
            source_id: "kis-ws".to_owned(),
            revision,
        }
    }

    /// The last completed minute's sided volume and mean 체결강도, the session's buy share, the
    /// newest 체결강도; a revision replaces its second; a row received later is not read.
    #[test]
    fn the_session_flow_reads_the_last_minute_and_the_session() {
        let rows = vec![
            row(10, 100, 50, Some(10_000), 0),
            row(10, 120, 50, Some(10_100), 1),
            row(70, 30, 70, Some(9_000), 0),
            row(80, 10, 0, None, 0),
            row(130, 5, 5, Some(9_500), 0),
        ];
        // 09:02:35: the last completed minute is 09:01 (seconds 60..120); second 130 is received
        let at = T0 + 2 * MINUTE + 35_000_000_000;
        let flow = session_flow(&rows, "005930", at).expect("rows");
        assert_eq!((flow.buy_vol_m1, flow.sell_vol_m1), (40, 70));
        assert_eq!(flow.cttr_m1_mean, Fixed::new(9_000, 2).ok());
        assert_eq!(flow.cttr_last, Fixed::new(9_500, 2).ok());
        // (120 + 30 + 10 + 5) / (165 + 125) = 0.568966 (half even)
        assert_eq!(flow.buy_ratio_session, Fixed::new(568_966, 6).ok());
        // second 130 is received at 130.5 s: not yet at 130.4 s
        let early = session_flow(&rows, "005930", T0 + 130_400_000_000).expect("rows");
        assert_eq!(early.cttr_last, Fixed::new(9_000, 2).ok());
        assert!(session_flow(&rows, "000660", at).is_none());
    }
}

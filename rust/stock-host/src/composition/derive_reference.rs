//! Sector membership and market capitalisation per instrument, as the
//! runner's §3-3 grade reads them at a decision instant
//! (`derive_grade.rs`): the KR liquid pool's market-cap floor (1,000억), the
//! `LIMIT_UP_IMMINENT` market-cap gate and the sector RS cross-section
//! (`plan/DAT.md` DAT-2: each instrument matched to its sector first, then the
//! sector's members aggregated).
//!
//! Not a published capability: no route carries it. The grade's sector RS is
//! the `SECTOR_RS.MAP` the S04 package declares optional; this is its input.
//!
//! # Source: the analysis lake's `instrument_reference`
//!
//! The producers are the legacy scan's own (`stockbot/markets/kr/sources/
//! kis_sector_master.py`, the KRX Open API daily board, the NASDAQ screener),
//! staged by `scripts/ops/data_jobs/analysis_universe.py` into
//! `data/lake/analysis/instrument_reference` (`instrument_reference.v1/v2`,
//! `market=<M>/period=<as-of month>`) — one row per instrument, source and
//! as-of date, each with the instant the source published (`available_at_ns`,
//! when known) and the instant this system took it (`ingested_at_ns`); a
//! restatement is a new `revision`, the earlier row stays. The JSON caches
//! under `data/state` hold only the newest snapshot and cannot say what was
//! known before it, so they are not read here.
//!
//! | reading | source (`source_id`) | legacy |
//! |---|---|---|
//! | KR sector | `kis_sector_master` `sector` (the KIS axis: middle class, else large; its name, else its code) | `sector_taxonomy_from_kis_master` |
//! | KR market cap (pool floor, `MCAP_CAP` gate) | `kis_value_master` `market_cap` | `fetch_kis_universe_rows` (`market_cap_100m × 1e8`) |
//! | KR sector RS weight | `krx_openapi_daily` `market_cap` on the anchor session, else the value master's | `_sector_rs_cap_lookup` |
//! | US sector, market cap | `nasdaq_screener` `sector`, `market_cap` | `build_us_sector_members` |
//! | US sector (after the T4.12 switch) | `sec_sic_sector` `sector` (SEC SIC × the declared table) | — |
//! | US market cap (after the T4.12 switch) | `sec_shares_kis_close` `market_cap` (SEC count × KIS close) | — |
//!
//! Which US source is read is [`US_SECTOR_SOURCE`] / [`US_CAP_SOURCE`]: the
//! screener until the install step that follows a clean
//! `scripts/ops/us_reference_parity.py --gate` (the screener's terms forbid
//! automated capture).
//!
//! # What is knowable at an instant (PIT)
//!
//! A row is knowable from `ingested_at_ns + `[`REFERENCE_ADMISSION_DELAY_NS`]:
//! the staging job commits a generation minutes after it stamps its rows
//! (measured 2026-10-03 over the 17 committed generations: 47–358 s, one
//! first backfill 4,061 s), and the runner reads the lake once per
//! [`super::runner::DAILY_PROBE_NS`]; the delay keeps a running host and a
//! replay of the same instants on the same rows. A source is read as the
//! legacy read its file — **one snapshot**: the newest as-of date of the
//! source with a knowable row, and of each instrument the highest knowable
//! revision on that date; an instrument the snapshot does not list has no
//! value. A snapshot older than [`REFERENCE_WINDOW_DAYS`] before the
//! decision's local date is not read (the partitions behind it are not
//! loaded): the reading is then missing, never yesterday's world dressed as
//! today's. Before the first knowable row (history older than the dataset,
//! which begins 2026-09-22) every reading is missing — the grade's axes that
//! read it are undecided, not zero.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate};
use serde::Serialize;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET;
use stock_lake::layout;

const NS: i64 = 1_000_000_000;

/// Delay between a row's `ingested_at_ns` and the instant it is read as
/// knowable (module doc). [U] — 2.5× the slowest routine staging-to-commit
/// lag measured, plus the probe interval.
pub const REFERENCE_ADMISSION_DELAY_NS: i64 = 15 * 60 * NS;
/// How old a snapshot may be and still be read, in calendar days before the
/// decision's local date (`stock_analysis::compute::reference_months` reads
/// the month before the session analysed; two months here so a snapshot a
/// producer refreshes monthly is not lost at a month turn).
pub const REFERENCE_WINDOW_DAYS: i64 = 62;

/// A source this module reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceSource {
    KisSectorMaster,
    KisValueMaster,
    KrxOpenapiDaily,
    NasdaqScreener,
    /// The US sector from the filer's SEC SIC code (T4.12, `us_open_reference`:
    /// `sec_filers.v1` × `config/us_sic_sector.v1.json`), the atlas label in
    /// `sector`.
    SecSicSector,
    /// The US market cap = the SEC share count × the listing's KIS close of the
    /// row's as-of session (T4.12, `us_open_reference`).
    SecSharesKisClose,
}

/// The source of the US sector the runner reads — the §3-3 grade's sector
/// axis and its cross-section, the regime basis. The NASDAQ screener's terms
/// forbid automated capture (`docs/research/2026-10-18-source-terms-addendum.md`
/// C6); its replacement is [`ReferenceSource::SecSicSector`], switched by the
/// install step after `scripts/ops/us_reference_parity.py --gate` (T4.12).
pub const US_SECTOR_SOURCE: ReferenceSource = ReferenceSource::NasdaqScreener;
/// The source of the US market cap the runner reads — the grade's cap axis
/// and sector weights, the universe gate's floor (`us_universe_gate::us_cap`)
/// and the monthly universe build; [`ReferenceSource::SecSharesKisClose`]
/// after the same switch.
pub const US_CAP_SOURCE: ReferenceSource = ReferenceSource::NasdaqScreener;

impl ReferenceSource {
    /// Every source, in a fixed order.
    pub const ALL: [ReferenceSource; 6] = [
        ReferenceSource::KisSectorMaster,
        ReferenceSource::KisValueMaster,
        ReferenceSource::KrxOpenapiDaily,
        ReferenceSource::NasdaqScreener,
        ReferenceSource::SecSicSector,
        ReferenceSource::SecSharesKisClose,
    ];

    /// The `source_id` the lake rows carry.
    pub const fn id(self) -> &'static str {
        match self {
            ReferenceSource::KisSectorMaster => "kis_sector_master",
            ReferenceSource::KisValueMaster => "kis_value_master",
            ReferenceSource::KrxOpenapiDaily => "krx_openapi_daily",
            ReferenceSource::NasdaqScreener => "nasdaq_screener",
            ReferenceSource::SecSicSector => "sec_sic_sector",
            ReferenceSource::SecSharesKisClose => "sec_shares_kis_close",
        }
    }

    /// The market whose rows the source states.
    pub const fn market(self) -> MarketId {
        match self {
            ReferenceSource::NasdaqScreener
            | ReferenceSource::SecSicSector
            | ReferenceSource::SecSharesKisClose => MarketId::Us,
            _ => MarketId::Kr,
        }
    }

    fn of(id: &str) -> Option<ReferenceSource> {
        Self::ALL.into_iter().find(|source| source.id() == id)
    }
}

/// One knowable statement of one source about one instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceFact {
    pub source: ReferenceSource,
    /// The date the source states its values for.
    pub as_of: NaiveDate,
    /// Restatement counter of `(instrument, source, as_of)`.
    pub revision: u32,
    /// `ingested_at_ns + REFERENCE_ADMISSION_DELAY_NS`.
    pub knowable_ns: i64,
    /// The source's sector label (`None` = the source classifies it nowhere).
    pub sector: Option<Arc<str>>,
    /// The source's sector code — KR `kis_sector_master` `sector_code`, the KIS 업종 index code
    /// the sector label names (`0013` KOSPI 전기·전자, `1028` KOSDAQ 전기·전자); `None` for a
    /// source without one (`stock_features::sector_context` reads it).
    pub sector_code: Option<Arc<str>>,
    /// Market capitalisation in the market's money (`None` = not stated).
    pub market_cap: Option<f64>,
    /// The listing board the KIS sector master states (`KOSPI` · `KOSDAQ` · `KONEX`; SB-56:
    /// the benchmark a KR name's relative strength is read against); `None` for every other
    /// source.
    pub board: Option<Arc<str>>,
}

/// A value and where it came from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sourced<T> {
    pub value: T,
    pub source: ReferenceSource,
    pub as_of: NaiveDate,
}

/// One source's `(knowable_ns, as_of)` pairs, sorted by instant, with the running maximum of
/// `as_of`: the newest `as_of` knowable at an instant is one binary search — the same answer as
/// the scan it replaces (the maximum over the knowable prefix, then the window floor; the floor
/// keeps the prefix maximum or nothing). 2026-10-20 the scan ran per sector and market-cap
/// reading, per universe peer, per candidate preview (RUNNER-LOOP-1020 C1).
#[derive(Clone, Debug, Default)]
struct Snapshots {
    pairs: Vec<(i64, NaiveDate)>,
    at: Vec<i64>,
    newest: Vec<NaiveDate>,
}

impl Snapshots {
    fn push(&mut self, pair: (i64, NaiveDate)) {
        self.pairs.push(pair);
    }

    fn seal(&mut self) {
        self.pairs.sort_unstable();
        self.at = self.pairs.iter().map(|(at, _)| *at).collect();
        self.newest = self
            .pairs
            .iter()
            .scan(None::<NaiveDate>, |newest, (_, as_of)| {
                let next = newest.map_or(*as_of, |held: NaiveDate| held.max(*as_of));
                *newest = Some(next);
                Some(next)
            })
            .collect();
    }

    /// The newest `as_of` among the pairs knowable at `now_ns`.
    fn newest_by(&self, now_ns: i64) -> Option<NaiveDate> {
        let known = self.at.partition_point(|at| *at <= now_ns);
        known.checked_sub(1).map(|last| self.newest[last])
    }
}

/// The reference rows of one market.
#[derive(Clone, Debug, Default)]
struct MarketRows {
    /// Instrument → its facts, by `(source, as_of, revision)`.
    facts: HashMap<String, Vec<ReferenceFact>>,
    /// Source → its facts' knowable instants, ascending, with the newest `as_of` among the
    /// facts knowable by each ([`Snapshots`]).
    snapshots: BTreeMap<ReferenceSource, Snapshots>,
    /// Distinct knowable instants, ascending.
    instants: Vec<i64>,
}

impl MarketRows {
    fn of(rows: Vec<(String, ReferenceFact)>) -> MarketRows {
        let mut out = MarketRows::default();
        for (instrument, fact) in rows {
            out.snapshots
                .entry(fact.source)
                .or_default()
                .push((fact.knowable_ns, fact.as_of));
            out.instants.push(fact.knowable_ns);
            out.facts.entry(instrument).or_default().push(fact);
        }
        for facts in out.facts.values_mut() {
            facts.sort_by_key(|fact| (fact.source, fact.as_of, fact.revision));
        }
        for list in out.snapshots.values_mut() {
            list.seal();
        }
        out.instants.sort_unstable();
        out.instants.dedup();
        out
    }
}

/// The reference facts of the runner's markets (module doc). A cache over
/// the lake: every answer is a function of the rows and the instant asked.
#[derive(Clone, Debug, Default)]
pub struct ReferenceBook {
    /// The analysis lake root (`data/lake/analysis`); `None` = rows given in
    /// memory ([`ReferenceBook::from_rows`]) or nothing at all.
    root: Option<PathBuf>,
    /// `(market, period)` → the generation read.
    read: BTreeMap<(&'static str, String), u64>,
    markets: BTreeMap<&'static str, MarketRows>,
    /// Bumped whenever the rows change.
    generation: u64,
}

/// The local date of `at_ns` in `market`.
fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

fn date_of(days: i32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(1970, 1, 1)?.checked_add_signed(Duration::days(i64::from(days)))
}

/// `YYYY-MM` of every month from `first` through `last`.
fn months(first: NaiveDate, last: NaiveDate) -> Vec<String> {
    let mut out = Vec::new();
    let (mut year, mut month) = (first.year(), first.month());
    while (year, month) <= (last.year(), last.month()) {
        out.push(format!("{year:04}-{month:02}"));
        if month == 12 {
            year += 1;
            month = 1;
        } else {
            month += 1;
        }
    }
    out
}

impl ReferenceBook {
    /// A book over the analysis lake at `root`, read by
    /// [`ReferenceBook::refresh`].
    pub fn from_lake(root: PathBuf) -> ReferenceBook {
        ReferenceBook {
            root: Some(root),
            ..ReferenceBook::default()
        }
    }

    /// A book over `rows` (`market`, instrument, fact) — what a test or a
    /// replay states directly.
    pub fn from_rows(rows: Vec<(MarketId, String, ReferenceFact)>) -> ReferenceBook {
        let mut by_market: BTreeMap<&'static str, Vec<(String, ReferenceFact)>> = BTreeMap::new();
        for (market, instrument, fact) in rows {
            by_market
                .entry(market.code())
                .or_default()
                .push((instrument, fact));
        }
        ReferenceBook {
            root: None,
            read: BTreeMap::new(),
            markets: by_market
                .into_iter()
                .map(|(market, rows)| (market, MarketRows::of(rows)))
                .collect(),
            generation: 1,
        }
    }

    /// Whether this book reads a lake.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Reads again every market whose partitions of the window ending at
    /// `now_ns` moved (a new generation, a new month). Whether anything
    /// changed; `Err` names the partition that could not be read — the rows
    /// already held stay.
    pub fn refresh(&mut self, markets: &[MarketId], now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.clone() else {
            return Ok(false);
        };
        let mut changed = false;
        for &market in markets {
            let today = local_date(market, now_ns);
            let floor = today - Duration::days(REFERENCE_WINDOW_DAYS);
            let periods = months(floor, today);
            let mut seen: Vec<((&'static str, String), u64)> = Vec::new();
            for period in &periods {
                let partition = format!("market={}/period={period}", market.code());
                let dir = layout::partition_dir(&root, INSTRUMENT_REFERENCE_DATASET, &partition)
                    .map_err(|error| format!("{partition}: {error}"))?;
                if let Some(generation) =
                    layout::read_current(&dir).map_err(|error| format!("{partition}: {error}"))?
                {
                    seen.push(((market.code(), period.clone()), generation));
                }
            }
            let held: Vec<((&'static str, String), u64)> = self
                .read
                .iter()
                .filter(|((code, _), _)| *code == market.code())
                .map(|(key, generation)| (key.clone(), *generation))
                .collect();
            if held == seen && self.markets.contains_key(market.code()) {
                continue;
            }
            let read_periods: Vec<String> = seen.iter().map(|((_, p), _)| p.clone()).collect();
            let rows =
                stock_analysis::compute::read_references(&root, market.code(), &read_periods)
                    .map_err(|error| format!("instrument_reference {}: {error}", market.code()))?;
            let mut kept = Vec::new();
            for row in rows {
                let Some(source) = ReferenceSource::of(&row.source_id) else {
                    continue;
                };
                if source.market() != market
                    || !matches!(row.quality.as_str(), "HEALTHY" | "DEGRADED")
                {
                    continue;
                }
                let Some(as_of) = date_of(row.as_of_date) else {
                    continue;
                };
                if as_of < floor - Duration::days(2) {
                    continue;
                }
                let sector = match source {
                    ReferenceSource::KisSectorMaster
                    | ReferenceSource::NasdaqScreener
                    | ReferenceSource::SecSicSector => row
                        .text("sector")
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(Arc::from),
                    _ => None,
                };
                let sector_code = match source {
                    ReferenceSource::KisSectorMaster => row
                        .text("sector_code")
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(Arc::from),
                    _ => None,
                };
                let market_cap = match source {
                    ReferenceSource::KisSectorMaster | ReferenceSource::SecSicSector => None,
                    _ => row
                        .number("market_cap")
                        .filter(|cap| cap.is_finite() && *cap > 0.0),
                };
                let board = match source {
                    ReferenceSource::KisSectorMaster => row
                        .text("board")
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(Arc::from),
                    _ => None,
                };
                kept.push((
                    row.instrument_id.clone(),
                    ReferenceFact {
                        source,
                        as_of,
                        revision: row.revision,
                        knowable_ns: row
                            .ingested_at_ns
                            .saturating_add(REFERENCE_ADMISSION_DELAY_NS),
                        sector,
                        sector_code,
                        market_cap,
                        board,
                    },
                ));
            }
            self.markets.insert(market.code(), MarketRows::of(kept));
            self.read.retain(|(code, _), _| *code != market.code());
            self.read.extend(seen);
            self.generation += 1;
            changed = true;
        }
        Ok(changed)
    }

    /// What the rows of `market` say at `now_ns` — changes only when a row
    /// becomes knowable or the rows are read again.
    pub fn stamp(&self, market: MarketId, now_ns: i64) -> u64 {
        let known = self
            .markets
            .get(market.code())
            .map_or(0, |rows| rows.instants.partition_point(|at| *at <= now_ns));
        self.generation.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ known as u64
    }

    /// The as-of date of `source`'s snapshot at `now_ns` (module doc): the
    /// newest as-of with a knowable row, within the window.
    pub fn snapshot(&self, source: ReferenceSource, now_ns: i64) -> Option<NaiveDate> {
        let market = source.market();
        let floor = local_date(market, now_ns) - Duration::days(REFERENCE_WINDOW_DAYS);
        self.markets
            .get(market.code())?
            .snapshots
            .get(&source)?
            .newest_by(now_ns)
            .filter(|as_of| *as_of >= floor)
    }

    /// The highest knowable revision of `instrument`'s `source` row on
    /// `as_of` at `now_ns`.
    pub fn on(
        &self,
        source: ReferenceSource,
        instrument: &str,
        as_of: NaiveDate,
        now_ns: i64,
    ) -> Option<&ReferenceFact> {
        self.markets
            .get(source.market().code())?
            .facts
            .get(instrument)?
            .iter()
            .filter(|fact| {
                fact.source == source && fact.as_of == as_of && fact.knowable_ns <= now_ns
            })
            .max_by_key(|fact| fact.revision)
    }

    /// The row of `instrument`'s `source` stated for the newest date on or
    /// before `date` that is knowable at `now_ns` — of that date the highest
    /// knowable revision. The legacy daily cross-section's reading of a cap as
    /// of a session (`stock_analysis::market_breadth::kr_membership`: a date
    /// the collection did not reach reads the latest row known as of it),
    /// within the rows held (the window of [`ReferenceBook::refresh`]).
    pub fn latest_on_or_before(
        &self,
        source: ReferenceSource,
        instrument: &str,
        date: NaiveDate,
        now_ns: i64,
    ) -> Option<&ReferenceFact> {
        self.markets
            .get(source.market().code())?
            .facts
            .get(instrument)?
            .iter()
            .filter(|fact| {
                fact.source == source && fact.as_of <= date && fact.knowable_ns <= now_ns
            })
            .max_by_key(|fact| (fact.as_of, fact.revision))
    }

    /// `instrument`'s row in `source`'s snapshot at `now_ns`: `Err(())` when
    /// there is no snapshot, `Ok(None)` when the snapshot does not list it.
    #[allow(clippy::result_unit_err)]
    pub fn in_snapshot(
        &self,
        source: ReferenceSource,
        instrument: &str,
        now_ns: i64,
    ) -> Result<Option<&ReferenceFact>, ()> {
        let as_of = self.snapshot(source, now_ns).ok_or(())?;
        Ok(self.on(source, instrument, as_of, now_ns))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(source: ReferenceSource, as_of: &str, knowable_ns: i64, cap: f64) -> ReferenceFact {
        ReferenceFact {
            source,
            as_of: as_of.parse().expect("date"),
            revision: 0,
            knowable_ns,
            sector: Some(Arc::from("제약")),
            sector_code: None,
            market_cap: Some(cap),
            board: None,
        }
    }

    #[test]
    fn a_snapshot_is_the_newest_knowable_as_of_and_lists_only_its_rows() {
        // An instant on 2026-09-29 (UTC 04:27) and the next day.
        let day = 1_791_131_254 * NS;
        let next = day + 86_400 * NS;
        let book = ReferenceBook::from_rows(vec![
            (
                MarketId::Kr,
                "A".into(),
                fact(ReferenceSource::KisValueMaster, "2026-09-29", day, 1e11),
            ),
            (
                MarketId::Kr,
                "B".into(),
                fact(ReferenceSource::KisValueMaster, "2026-09-29", day, 2e11),
            ),
            (
                MarketId::Kr,
                "A".into(),
                fact(ReferenceSource::KisValueMaster, "2026-09-30", next, 3e11),
            ),
        ]);
        let source = ReferenceSource::KisValueMaster;
        assert_eq!(book.snapshot(source, day - 1), None);
        assert_eq!(book.in_snapshot(source, "A", day - 1), Err(()));
        assert_eq!(
            book.in_snapshot(source, "B", day)
                .expect("snapshot")
                .and_then(|f| f.market_cap),
            Some(2e11)
        );
        // The newer snapshot does not list B: B has no value then, not the
        // older row.
        assert_eq!(book.snapshot(source, next), "2026-09-30".parse().ok());
        assert_eq!(book.in_snapshot(source, "B", next), Ok(None));
        assert_eq!(
            book.in_snapshot(source, "A", next)
                .expect("snapshot")
                .and_then(|f| f.market_cap),
            Some(3e11)
        );
        assert_ne!(
            book.stamp(MarketId::Kr, day),
            book.stamp(MarketId::Kr, next)
        );
        assert_eq!(
            book.stamp(MarketId::Kr, next),
            book.stamp(MarketId::Kr, next + 1)
        );
    }

    #[test]
    fn a_snapshot_older_than_the_window_is_not_read() {
        let day = 1_791_131_254 * NS;
        let book = ReferenceBook::from_rows(vec![(
            MarketId::Kr,
            "A".into(),
            fact(ReferenceSource::KisSectorMaster, "2026-07-01", 0, 1.0),
        )]);
        assert_eq!(book.snapshot(ReferenceSource::KisSectorMaster, day), None);
    }

    #[test]
    fn months_span_the_window() {
        let d = |s: &str| s.parse::<NaiveDate>().expect("date");
        assert_eq!(
            months(d("2025-11-30"), d("2026-02-01")),
            vec!["2025-11", "2025-12", "2026-01", "2026-02"]
        );
    }

    /// C1: the binary search answers what the scan it replaced answered — the newest knowable
    /// `as_of`, then the window floor — at every instant over unordered, repeated pairs.
    #[test]
    fn the_snapshot_search_answers_what_the_scan_did() {
        let base: NaiveDate = "2026-09-01".parse().expect("date");
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let pairs: Vec<(i64, NaiveDate)> = (0..400)
            .map(|_| {
                let at = i64::try_from(next() % 1_000).unwrap();
                let as_of = base + Duration::days(i64::try_from(next() % 60).unwrap());
                (at, as_of)
            })
            .collect();
        let mut snapshots = Snapshots::default();
        for pair in &pairs {
            snapshots.push(*pair);
        }
        snapshots.seal();
        let mut sorted = pairs.clone();
        sorted.sort_unstable();
        for now in -1..1_002 {
            for floor in [base, base + Duration::days(30), base + Duration::days(61)] {
                let scanned = sorted
                    .iter()
                    .take_while(|(at, _)| *at <= now)
                    .map(|(_, as_of)| *as_of)
                    .filter(|as_of| *as_of >= floor)
                    .max();
                let searched = snapshots.newest_by(now).filter(|as_of| *as_of >= floor);
                assert_eq!(searched, scanned, "at {now}, floor {floor}");
            }
        }
    }
}

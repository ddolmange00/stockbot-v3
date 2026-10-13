//! The point-in-time reader of `volume_profiles.v1`
//! (`stock_domain::canonical::VOLUME_PROFILES_DATASET`, STR-32 §1-1 E2): the
//! stored session profiles of the tickers a consumer asks, for a range of
//! sessions, read from the month partitions the range spans.
//!
//! # Point in time
//!
//! A row is read at a knowledge instant (`cutoff_ns`) when it was knowable by
//! then — its `available_at_ns` and its `ingested_at_ns` plus
//! [`VOLUME_PROFILE_ADMISSION_DELAY_NS`] (the `daily_values` grace) both at or
//! before the cutoff — and of a session's revisions the highest so knowable.
//! A backfilled session is knowable from the backfill, never from its session.
//!
//! # A session with no row
//!
//! No row means no stored profile: the ticker did not trade, the writer has
//! not reached the session, or it never asked the ticker. The reader never
//! fills one in; the consumer decides (the level engine builds a `D1` proxy
//! for a stretch with none, flagged `VP_FROM_D1`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{VOLUME_PROFILES_DATASET, visit_volume_profile_rows};
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;

use crate::layout;
use crate::reader::{Verify, read_partition};

/// Grace after a row's commit before a live reader takes it (the
/// `daily_values` admission delay).
pub const VOLUME_PROFILE_ADMISSION_DELAY_NS: i64 = 15 * 60 * 1_000_000_000;

/// One stored session profile as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionProfile {
    /// The market-local session.
    pub session: NaiveDate,
    /// The revision read (the highest knowable at the cutoff).
    pub revision: u32,
    /// `M1` or `M5`.
    pub bar_source: String,
    /// Scale of the grid's prices.
    pub price_scale: u8,
    /// Bin width in raw ticks.
    pub bin_width: i64,
    /// Index of `volumes[0]`.
    pub first_bin: i64,
    /// Volume per bin from `first_bin` up.
    pub volumes: Vec<i64>,
    /// Σ `volumes`.
    pub total_volume: i64,
    /// Bars folded in.
    pub session_bars: u32,
    /// First and last bar starts.
    pub first_bar_ns: i64,
    /// Last bar start.
    pub last_bar_ns: i64,
    /// `HEALTHY` or `DEGRADED`.
    pub quality: String,
    /// Provider id of the bars.
    pub source_id: String,
}

/// The profiles read: ticker → its sessions, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileWindow {
    /// Ticker → sessions ascending.
    pub profiles: BTreeMap<String, Vec<SessionProfile>>,
    /// `(partition, generation)` read.
    pub read: Vec<(String, u64)>,
}

/// `market=<M>/period=<YYYY-MM>` of every month from `first` to `last`.
fn months(market: MarketId, first: NaiveDate, last: NaiveDate) -> Vec<String> {
    let mut out = Vec::new();
    let (mut y, mut m) = (first.year(), first.month());
    while (y, m) <= (last.year(), last.month()) {
        out.push(canonical_partition_segment(
            market.code(),
            &format!("{y:04}-{m:02}"),
        ));
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    out
}

/// Reads the profiles of `tickers` (`None` = every ticker of the partitions)
/// for the sessions `first..=last` of `market` at `cutoff_ns` from the
/// canonical lake `root` (module doc). A month without a committed partition
/// holds nothing; a quarantined file or a `CURRENT` that moves during the read
/// is an error naming the partition.
pub fn read_profiles(
    root: &Path,
    market: MarketId,
    tickers: Option<&[&str]>,
    first: NaiveDate,
    last: NaiveDate,
    cutoff_ns: i64,
) -> Result<ProfileWindow, String> {
    if first > last {
        return Err(format!("first session {first} is after the last {last}"));
    }
    let only: Option<BTreeSet<&str>> = tickers.map(|t| t.iter().copied().collect());
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
    let mut window = ProfileWindow::default();
    // ticker → session → the highest knowable revision
    let mut best: BTreeMap<String, BTreeMap<NaiveDate, SessionProfile>> = BTreeMap::new();
    for partition in months(market, first, last) {
        let what = |error: String| format!("{VOLUME_PROFILES_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, VOLUME_PROFILES_DATASET, &partition)
            .map_err(|e| what(e.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|e| what(e.to_string()))? else {
            continue;
        };
        let outcome = read_partition(root, VOLUME_PROFILES_DATASET, &partition, Verify::Sha256)
            .map_err(|e| what(e.to_string()))?;
        if let Some(bad) = outcome.quarantined.first() {
            return Err(what(format!(
                "{} quarantined file(s) in generation {} — {} ({})",
                outcome.quarantined.len(),
                outcome.generation,
                bad.path,
                bad.reason
            )));
        }
        if outcome.generation != current {
            return Err(what(format!(
                "CURRENT moved from {current} to {} while read",
                outcome.generation
            )));
        }
        window.read.push((partition.clone(), outcome.generation));
        for batch in &outcome.batches {
            visit_volume_profile_rows(batch, |row| {
                if only
                    .as_ref()
                    .is_some_and(|o| !o.contains(row.instrument_id))
                {
                    return Ok(());
                }
                let knowable = row.available_at_ns.max(
                    row.ingested_at_ns
                        .saturating_add(VOLUME_PROFILE_ADMISSION_DELAY_NS),
                );
                if knowable > cutoff_ns {
                    return Ok(());
                }
                let Some(session) = u64::try_from(row.session_date)
                    .ok()
                    .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
                else {
                    return Ok(());
                };
                if session < first || session > last {
                    return Ok(());
                }
                let slot = best.entry(row.instrument_id.to_owned()).or_default();
                if slot
                    .get(&session)
                    .is_some_and(|held| held.revision >= row.revision)
                {
                    return Ok(());
                }
                slot.insert(
                    session,
                    SessionProfile {
                        session,
                        revision: row.revision,
                        bar_source: row.bar_source.to_owned(),
                        price_scale: row.price_scale,
                        bin_width: row.bin_width,
                        first_bin: row.first_bin,
                        volumes: row.volumes.to_vec(),
                        total_volume: row.total_volume,
                        session_bars: row.session_bars,
                        first_bar_ns: row.first_bar_ns,
                        last_bar_ns: row.last_bar_ns,
                        quality: row.quality.to_owned(),
                        source_id: row.source_id.to_owned(),
                    },
                );
                Ok(())
            })
            .map_err(|e| what(e.to_string()))?;
        }
    }
    window.profiles = best
        .into_iter()
        .map(|(ticker, sessions)| (ticker, sessions.into_values().collect()))
        .collect();
    Ok(window)
}

// ── the live book ────────────────────────────────────────────────────────────

/// Months a [`VolumeProfileBook`] holds every bin of per market: the latest
/// committed month partitions on disk, enough for a 60-session window early in
/// a month (`[U]`, memory).
pub const BOOK_MONTHS: usize = 4;

/// Months a [`VolumeProfileBook`] holds at least each session's anchored-VWAP
/// sums of ([`BookSum`]): the latest [`BOOK_MONTHS`] in full and the months
/// before them up to this many in all (`[U]`: an anchor a year back still
/// reads; the sums are two numbers a session).
pub const BOOK_SUM_MONTHS: usize = 13;

/// One stored session profile as the book holds it: every revision, each with
/// the instant a live reader may take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookSession {
    /// The row's revision.
    pub revision: u32,
    /// `max(available_at_ns, ingested_at_ns + VOLUME_PROFILE_ADMISSION_DELAY_NS)`.
    pub knowable_ns: i64,
    /// `M1` or `M5` (`stock_domain::canonical::VOLUME_PROFILE_BAR_SOURCES`).
    pub bar_source: &'static str,
    /// Scale of the grid's prices.
    pub price_scale: u8,
    /// Bin width in raw ticks at `price_scale`.
    pub bin_width: i64,
    /// Index of `volumes[0]`.
    pub first_bin: i64,
    /// Volume per bin from `first_bin` up (shares; never negative — the
    /// domain validates the rows).
    pub volumes: Box<[u64]>,
    /// Bars folded in.
    pub session_bars: u32,
    /// First bar's start.
    pub first_bar_ns: i64,
    /// Last bar's start.
    pub last_bar_ns: i64,
}

/// One stored session's anchored-VWAP sums, at the profile's own scale
/// (`structure::intraday_bands::VwapSums`: `Σ 2 × bin low × volume`, `Σ
/// volume`), with the price range a reader checks the basis by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookSum {
    /// The row's revision.
    pub revision: u32,
    /// As [`BookSession::knowable_ns`].
    pub knowable_ns: i64,
    /// `M1` or `M5`.
    pub bar_source: &'static str,
    /// Scale of `num2`, `low_raw`, `high_raw`.
    pub price_scale: u8,
    /// Bin width in raw ticks.
    pub bin_width: i64,
    /// The lowest bin's low (raw); 0 without volume.
    pub low_raw: i64,
    /// The highest bin's upper (exclusive) edge (raw); 0 without volume.
    pub high_raw: i64,
    /// `Σ 2 × bin low × volume`.
    pub num2: i128,
    /// `Σ volume`.
    pub volume: i128,
}

impl BookSession {
    /// The session's sums ([`BookSum`]).
    pub fn sum(&self) -> BookSum {
        let mut num2 = 0i128;
        let mut volume = 0i128;
        for (k, &v) in self.volumes.iter().enumerate() {
            let low = (i128::from(self.first_bin) + k as i128) * i128::from(self.bin_width);
            num2 += 2 * low * i128::from(v);
            volume += i128::from(v);
        }
        let held = !self.volumes.is_empty();
        BookSum {
            revision: self.revision,
            knowable_ns: self.knowable_ns,
            bar_source: self.bar_source,
            price_scale: self.price_scale,
            bin_width: self.bin_width,
            low_raw: if held {
                self.first_bin.saturating_mul(self.bin_width)
            } else {
                0
            },
            high_raw: if held {
                (self.first_bin + self.volumes.len() as i64).saturating_mul(self.bin_width)
            } else {
                0
            },
            num2,
            volume,
        }
    }
}

/// One month partition as read: every bin, or only each session's sums.
enum BookRows {
    Full(HashMap<String, BTreeMap<NaiveDate, Vec<BookSession>>>),
    Sums(HashMap<String, BTreeMap<NaiveDate, Vec<BookSum>>>),
}

struct BookPartition {
    generation: u64,
    rows: BookRows,
    /// Every row's `knowable_ns`, ascending ([`VolumeProfileBook::stamp`]).
    instants: Vec<i64>,
}

/// The stored session profiles of the latest [`BOOK_MONTHS`] month partitions
/// per market, and the sums of the months before them up to
/// [`BOOK_SUM_MONTHS`], read again when a partition's committed generation
/// moves (the `RegularSessionValueBook` pattern): what a live reader folds into
/// windows and anchored VWAPs at a decision instant (module doc, "Point in
/// time").
#[derive(Default)]
pub struct VolumeProfileBook {
    /// The canonical lake (`data/lake/canonical`); `None` reads nothing.
    root: Option<PathBuf>,
    /// `(market code, "YYYY-MM")` → what was read of it.
    partitions: BTreeMap<(&'static str, String), BookPartition>,
    /// Bumped at every partition read or drop ([`VolumeProfileBook::stamp`]).
    reads: u64,
}

impl core::fmt::Debug for VolumeProfileBook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VolumeProfileBook")
            .field("root", &self.root)
            .field("partitions", &self.read())
            .finish()
    }
}

/// The `YYYY-MM` periods `market` has a partition of below `root`, ascending.
fn book_periods(root: &Path, market: MarketId) -> Result<Vec<String>, String> {
    let dir = root
        .join(VOLUME_PROFILES_DATASET)
        .join(format!("market={}", market.code()));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut periods = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name();
        let Some(period) = name
            .to_str()
            .and_then(|name| name.strip_prefix("period="))
            .filter(|period| {
                NaiveDate::parse_from_str(&format!("{period}-01"), "%Y-%m-%d").is_ok()
            })
        else {
            continue;
        };
        periods.push(period.to_owned());
    }
    periods.sort_unstable();
    Ok(periods)
}

/// The bar source as a `'static` string (the dataset's vocabulary).
fn bar_source_code(code: &str) -> Option<&'static str> {
    stock_domain::canonical::VOLUME_PROFILE_BAR_SOURCES
        .iter()
        .copied()
        .find(|known| *known == code)
}

fn month_of(session: NaiveDate) -> String {
    format!("{:04}-{:02}", session.year(), session.month())
}

impl VolumeProfileBook {
    /// The profiles the canonical lake `root` holds; nothing is read until
    /// [`VolumeProfileBook::refresh`]. `None` reads nothing.
    pub fn from_lake(root: Option<PathBuf>) -> VolumeProfileBook {
        VolumeProfileBook {
            root,
            partitions: BTreeMap::new(),
            reads: 0,
        }
    }

    /// Whether a lake was named at all.
    pub fn has_lake(&self) -> bool {
        self.root.is_some()
    }

    /// Reads again every partition of the latest [`BOOK_SUM_MONTHS`] months of
    /// `markets` (the latest [`BOOK_MONTHS`] in full, the others as sums) whose
    /// committed generation moved since it was read, or whose form changed,
    /// and drops the months that fell out; the partitions read, each with its
    /// generation. `Err` names what could not be read; what was read stays.
    pub fn refresh(&mut self, markets: &[MarketId]) -> Result<Vec<(String, u64)>, String> {
        let Some(root) = self.root.clone() else {
            return Ok(Vec::new());
        };
        let mut read = Vec::new();
        let mut problems = Vec::new();
        for market in markets {
            let periods = match book_periods(&root, *market) {
                Ok(periods) => periods,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            let keep: Vec<String> = periods
                .iter()
                .skip(periods.len().saturating_sub(BOOK_SUM_MONTHS))
                .cloned()
                .collect();
            let full_from = keep.len().saturating_sub(BOOK_MONTHS);
            let before = self.partitions.len();
            self.partitions
                .retain(|(code, period), _| *code != market.code() || keep.contains(period));
            if self.partitions.len() != before {
                self.reads = self.reads.wrapping_add(1);
            }
            for (k, period) in keep.iter().enumerate() {
                match self.read_period(&root, *market, period, k >= full_from) {
                    Ok(Some(generation)) => read.push((
                        canonical_partition_segment(market.code(), period),
                        generation,
                    )),
                    Ok(None) => {}
                    Err(problem) => problems.push(problem),
                }
            }
        }
        if problems.is_empty() {
            Ok(read)
        } else {
            Err(problems.join("; "))
        }
    }

    /// One partition, when its committed generation moved or it is to be held
    /// in the other form: the generation read; `None` when neither, or nothing
    /// is committed.
    fn read_period(
        &mut self,
        root: &Path,
        market: MarketId,
        period: &str,
        full: bool,
    ) -> Result<Option<u64>, String> {
        let partition = canonical_partition_segment(market.code(), period);
        let what = |error: String| format!("{VOLUME_PROFILES_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, VOLUME_PROFILES_DATASET, &partition)
            .map_err(|error| what(error.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|error| what(error.to_string()))?
        else {
            return Ok(None);
        };
        let key = (market.code(), period.to_owned());
        if self.partitions.get(&key).is_some_and(|held| {
            held.generation == current && matches!(held.rows, BookRows::Full(_)) == full
        }) {
            return Ok(None);
        }
        let outcome = read_partition(root, VOLUME_PROFILES_DATASET, &partition, Verify::Sha256)
            .map_err(|error| what(error.to_string()))?;
        if let Some(first) = outcome.quarantined.first() {
            return Err(what(format!(
                "{} quarantined file(s) in generation {} — {} ({})",
                outcome.quarantined.len(),
                outcome.generation,
                first.path,
                first.reason
            )));
        }
        if outcome.generation != current {
            return Err(what(format!(
                "CURRENT moved from {current} to {} while read",
                outcome.generation
            )));
        }
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
        let mut sessions: HashMap<String, BTreeMap<NaiveDate, Vec<BookSession>>> = HashMap::new();
        let mut instants = Vec::new();
        let mut stray = None;
        for batch in &outcome.batches {
            visit_volume_profile_rows(batch, |row| {
                let session = u64::try_from(row.session_date)
                    .ok()
                    .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
                    .filter(|_| row.market == market.code());
                let volumes: Option<Box<[u64]>> =
                    row.volumes.iter().map(|&v| u64::try_from(v).ok()).collect();
                let (Some(session), Some(bar_source), Some(volumes)) =
                    (session, bar_source_code(row.bar_source), volumes)
                else {
                    stray.get_or_insert_with(|| row.profile_id.to_owned());
                    return Ok(());
                };
                let knowable_ns = row.available_at_ns.max(
                    row.ingested_at_ns
                        .saturating_add(VOLUME_PROFILE_ADMISSION_DELAY_NS),
                );
                instants.push(knowable_ns);
                sessions
                    .entry(row.instrument_id.to_owned())
                    .or_default()
                    .entry(session)
                    .or_default()
                    .push(BookSession {
                        revision: row.revision,
                        knowable_ns,
                        bar_source,
                        price_scale: row.price_scale,
                        bin_width: row.bin_width,
                        first_bin: row.first_bin,
                        volumes,
                        session_bars: row.session_bars,
                        first_bar_ns: row.first_bar_ns,
                        last_bar_ns: row.last_bar_ns,
                    });
                Ok(())
            })
            .map_err(|error| what(error.to_string()))?;
        }
        if let Some(profile_id) = stray {
            return Err(what(format!(
                "{profile_id} is not a {} row of the dataset's vocabulary",
                market.code()
            )));
        }
        for revisions in sessions.values_mut().flat_map(BTreeMap::values_mut) {
            revisions.sort_by_key(|row| row.revision);
        }
        instants.sort_unstable();
        let rows = if full {
            BookRows::Full(sessions)
        } else {
            BookRows::Sums(
                sessions
                    .into_iter()
                    .map(|(ticker, days)| {
                        let days = days
                            .into_iter()
                            .map(|(day, revisions)| {
                                (day, revisions.iter().map(BookSession::sum).collect())
                            })
                            .collect();
                        (ticker, days)
                    })
                    .collect(),
            )
        };
        self.partitions.insert(
            key,
            BookPartition {
                generation: current,
                rows,
                instants,
            },
        );
        self.reads = self.reads.wrapping_add(1);
        Ok(Some(current))
    }

    /// `instrument`'s stored profile of `session` in `market` knowable at
    /// `cutoff_ns`: of the revisions knowable by then the highest; `None` when
    /// none was, or the month is not held in full.
    pub fn session(
        &self,
        market: MarketId,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
    ) -> Option<&BookSession> {
        let partition = self.partitions.get(&(market.code(), month_of(session)))?;
        let BookRows::Full(rows) = &partition.rows else {
            return None;
        };
        rows.get(instrument)?
            .get(&session)?
            .iter()
            .rev()
            .find(|row| row.knowable_ns <= cutoff_ns)
    }

    /// `instrument`'s anchored-VWAP sums of `session` knowable at `cutoff_ns`,
    /// from a month held in full or as sums; `None` when none was or the month
    /// is not held.
    pub fn session_sum(
        &self,
        market: MarketId,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
    ) -> Option<BookSum> {
        let partition = self.partitions.get(&(market.code(), month_of(session)))?;
        match &partition.rows {
            BookRows::Full(rows) => rows
                .get(instrument)?
                .get(&session)?
                .iter()
                .rev()
                .find(|row| row.knowable_ns <= cutoff_ns)
                .map(BookSession::sum),
            BookRows::Sums(rows) => rows
                .get(instrument)?
                .get(&session)?
                .iter()
                .rev()
                .find(|row| row.knowable_ns <= cutoff_ns)
                .copied(),
        }
    }

    /// The first day of the oldest month held in full for `market`; `None`
    /// when none is.
    pub fn held_from(&self, market: MarketId) -> Option<NaiveDate> {
        self.first_month(market, true)
    }

    /// The first day of the oldest month held at all (in full or as sums) for
    /// `market`; `None` when none is.
    pub fn sums_from(&self, market: MarketId) -> Option<NaiveDate> {
        self.first_month(market, false)
    }

    fn first_month(&self, market: MarketId, full_only: bool) -> Option<NaiveDate> {
        self.partitions
            .iter()
            .filter(|((code, _), partition)| {
                *code == market.code()
                    && (!full_only || matches!(partition.rows, BookRows::Full(_)))
            })
            .filter_map(|((_, period), _)| {
                NaiveDate::parse_from_str(&format!("{period}-01"), "%Y-%m-%d").ok()
            })
            .min()
    }

    /// What the profiles of `market` say at `now_ns` — changes only when a row
    /// becomes knowable or a partition is read again or dropped; a reader
    /// caching what it computed from the book keys it with this.
    pub fn stamp(&self, market: MarketId, now_ns: i64) -> u64 {
        let known: usize = self
            .partitions
            .iter()
            .filter(|((code, _), _)| *code == market.code())
            .map(|(_, partition)| partition.instants.partition_point(|at| *at <= now_ns))
            .sum();
        self.reads.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ known as u64
    }

    /// Every partition held, with the generation it was read at, in partition
    /// order.
    pub fn read(&self) -> Vec<(String, u64)> {
        self.partitions
            .iter()
            .map(|((market, period), partition)| {
                (
                    canonical_partition_segment(market, period),
                    partition.generation,
                )
            })
            .collect()
    }
}

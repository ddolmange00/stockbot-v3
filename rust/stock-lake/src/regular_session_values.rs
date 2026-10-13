//! The point-in-time reader of `regular_session_values.v1`
//! (`stock_domain::canonical::REGULAR_SESSION_VALUES_DATASET`): the KR kernels' regular-session
//! day of a ticker (`stock_data::volume_basis::kr_kernel_day`), keyed like the bars by ticker
//! and session.
//!
//! The same read as [`crate::daily_values`] — a partition per `market=KR/period=<YYYY>` read
//! again only when its committed generation moved; a row knowable from its `ingested_at_ns` plus
//! [`REGULAR_SESSION_ADMISSION_DELAY_NS`] (its own grace, two runner probes — not the daily
//! values' 15 min, lead 46 2026-10-13); of a session's revisions the highest so knowable. A day the producer could not derive has no row:
//! [`RegularSessionValueBook::day`] answers `None` for it, and a kernel reading it holds the day
//! unjudgeable — never at the daily volume, never at 0.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{REGULAR_SESSION_VALUES_DATASET, visit_regular_session_value_rows};
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;

use crate::layout;
use crate::reader::{Verify, read_partition};

/// Delay between a row's `ingested_at_ns` and the instant the book reads it: 120 s, two of the
/// runner's 60 s daily probes (the precedent is `acc_inputs`' `ADMISSION_DELAY_NS`). The writer
/// (`scripts/ops/kr_regular_session_values.py`) stamps `ingested_at_ns` once it holds the commit
/// lock and commits right after, so as long as its commit latency plus one probe stays under
/// this, a replay never reads a row the live runner could not have read by then. The writer
/// measures `committed_at_ns - ingested_at_ns` every run and logs
/// `REGULAR_VALUES_COMMIT_LATE:<ms>` past the latency that keeps the bound. Its own grace, not
/// the daily values' 15 min (`crate::daily_values::DAILY_VALUE_ADMISSION_DELAY_NS`, lead 46
/// 2026-10-13, C1-5).
pub const REGULAR_SESSION_ADMISSION_DELAY_NS: i64 = 120_000_000_000;

/// One session's regular-session day as the book read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegularSessionDay {
    /// The kernels' volume of the session, shares.
    pub volume: i64,
    /// Σ the regular minutes' turnover at `value_scale`, when every one was stated.
    pub value: Option<i64>,
    /// Decimal scale of `value`.
    pub value_scale: u8,
    /// How the volume was derived (`stock_domain::canonical::REGULAR_SESSION_DERIVATIONS`).
    pub derivation: &'static str,
    /// When the producer made it.
    pub available_at_ns: i64,
    /// When the book may read it: `ingested_at_ns` plus [`REGULAR_SESSION_ADMISSION_DELAY_NS`].
    pub knowable_ns: i64,
    /// The row's revision.
    pub revision: u32,
    /// The generation of the partition it was read from.
    pub generation: u64,
}

/// One partition as read.
#[derive(Default)]
struct Partition {
    generation: u64,
    /// Ticker → session → its revisions, lowest first.
    days: HashMap<String, BTreeMap<NaiveDate, Vec<RegularSessionDay>>>,
    /// Every day's `knowable_ns`, ascending ([`RegularSessionValueBook::stamp`]).
    instants: Vec<i64>,
}

/// The days of the partitions read (module doc).
#[derive(Default)]
pub struct RegularSessionValueBook {
    /// The canonical lake (`data/lake/canonical`); `None` reads nothing.
    root: Option<PathBuf>,
    /// `(market code, period year)` → what was read of it.
    partitions: BTreeMap<(&'static str, i32), Partition>,
    /// Bumped at every partition read ([`RegularSessionValueBook::stamp`]).
    reads: u64,
}

impl core::fmt::Debug for RegularSessionValueBook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RegularSessionValueBook")
            .field("root", &self.root)
            .field("partitions", &self.read())
            .finish()
    }
}

/// `market=<M>/period=<YYYY>`.
fn partition_name(market: &str, year: i32) -> String {
    canonical_partition_segment(market, &format!("{year:04}"))
}

/// The period years `market` has a partition of below `root`, ascending.
fn periods(root: &Path, market: MarketId) -> Result<Vec<i32>, String> {
    let dir = root
        .join(REGULAR_SESSION_VALUES_DATASET)
        .join(format!("market={}", market.code()));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut years = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name();
        let Some(year) = name
            .to_str()
            .and_then(|name| name.strip_prefix("period="))
            .filter(|year| year.len() == 4)
            .and_then(|year| year.parse::<i32>().ok())
        else {
            continue;
        };
        years.push(year);
    }
    years.sort_unstable();
    Ok(years)
}

/// The first KR session whose KRX daily bar counts the KRX after-market.
pub fn krx_after_market_first_session() -> NaiveDate {
    NaiveDate::parse_from_str(
        stock_domain::canonical::KRX_AFTER_MARKET_FIRST_SESSION,
        "%Y-%m-%d",
    )
    .expect("an ISO date")
}

/// The derivation code as a `'static` string (the dataset's vocabulary).
fn derivation_code(code: &str) -> Option<&'static str> {
    stock_domain::canonical::REGULAR_SESSION_DERIVATIONS
        .iter()
        .copied()
        .find(|known| *known == code)
}

impl RegularSessionValueBook {
    /// The days the canonical lake `root` holds; nothing is read until
    /// [`RegularSessionValueBook::refresh`]. `None` reads nothing: every day is unknown.
    pub fn from_lake(root: Option<PathBuf>) -> RegularSessionValueBook {
        RegularSessionValueBook {
            root,
            partitions: BTreeMap::new(),
            reads: 0,
        }
    }

    /// Reads again every partition of `markets` whose committed generation moved since it was
    /// read; the partitions read, each with its generation. `Err` names what could not be read;
    /// what was read stays.
    pub fn refresh(&mut self, markets: &[MarketId]) -> Result<Vec<(String, u64)>, String> {
        let Some(root) = self.root.clone() else {
            return Ok(Vec::new());
        };
        let mut read = Vec::new();
        let mut problems = Vec::new();
        for market in markets {
            let years = match periods(&root, *market) {
                Ok(years) => years,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            for year in years {
                match self.read_period(&root, *market, year) {
                    Ok(Some(generation)) => {
                        read.push((partition_name(market.code(), year), generation));
                    }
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

    /// One partition, when its committed generation moved: the generation read; `None` when it
    /// did not, or nothing is committed.
    fn read_period(
        &mut self,
        root: &Path,
        market: MarketId,
        year: i32,
    ) -> Result<Option<u64>, String> {
        let partition = partition_name(market.code(), year);
        let what = |error: String| format!("{REGULAR_SESSION_VALUES_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, REGULAR_SESSION_VALUES_DATASET, &partition)
            .map_err(|error| what(error.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|error| what(error.to_string()))?
        else {
            return Ok(None);
        };
        let key = (market.code(), year);
        if self
            .partitions
            .get(&key)
            .is_some_and(|held| held.generation == current)
        {
            return Ok(None);
        }
        let outcome = read_partition(
            root,
            REGULAR_SESSION_VALUES_DATASET,
            &partition,
            Verify::Sha256,
        )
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
        let mut days: HashMap<String, BTreeMap<NaiveDate, Vec<RegularSessionDay>>> = HashMap::new();
        let mut instants = Vec::new();
        let mut stray = None;
        for batch in &outcome.batches {
            visit_regular_session_value_rows(batch, |row| {
                let session = u64::try_from(row.session_date)
                    .ok()
                    .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
                    .filter(|session| row.market == market.code() && session.year() == year);
                let (Some(session), Some(derivation)) = (session, derivation_code(row.derivation))
                else {
                    stray.get_or_insert_with(|| row.row_id.to_owned());
                    return Ok(());
                };
                let knowable_ns = row
                    .ingested_at_ns
                    .saturating_add(REGULAR_SESSION_ADMISSION_DELAY_NS);
                instants.push(knowable_ns);
                days.entry(row.instrument_id.to_owned())
                    .or_default()
                    .entry(session)
                    .or_default()
                    .push(RegularSessionDay {
                        volume: row.regular_volume,
                        value: row.regular_value,
                        value_scale: row.value_scale,
                        derivation,
                        available_at_ns: row.available_at_ns,
                        knowable_ns,
                        revision: row.revision,
                        generation: outcome.generation,
                    });
                Ok(())
            })
            .map_err(|error| what(error.to_string()))?;
        }
        if let Some(row_id) = stray {
            return Err(what(format!("{row_id} is not of {} {year}", market.code())));
        }
        for sessions in days.values_mut() {
            for revisions in sessions.values_mut() {
                revisions.sort_by_key(|day| day.revision);
            }
        }
        instants.sort_unstable();
        self.partitions.insert(
            key,
            Partition {
                generation: current,
                days,
                instants,
            },
        );
        self.reads = self.reads.wrapping_add(1);
        Ok(Some(current))
    }

    /// `instrument`'s day of `session` in `market` knowable at `cutoff_ns`: of the revisions
    /// knowable by then the highest; `None` when none was (the day is unknown).
    pub fn day(
        &self,
        market: MarketId,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
    ) -> Option<RegularSessionDay> {
        self.partitions
            .get(&(market.code(), session.year()))?
            .days
            .get(instrument)?
            .get(&session)?
            .iter()
            .rev()
            .find(|day| day.knowable_ns <= cutoff_ns)
            .copied()
    }

    /// The volume a kernel reads for `instrument`'s `session` whose daily bar states
    /// `daily_volume` (owner decision 2026-10-12, `stock_data::volume_basis::kr_kernel_day`): a US
    /// session and a KR session before the KRX after-market
    /// (`stock_domain::canonical::KRX_AFTER_MARKET_FIRST_SESSION`) keep the daily volume; a KR
    /// session from it reads its regular-session day knowable at `cutoff_ns`, `None` when there
    /// is none — the kernel holds the day unjudgeable.
    pub fn kernel_volume(
        &self,
        market: MarketId,
        instrument: &str,
        session: NaiveDate,
        daily_volume: i64,
        cutoff_ns: i64,
    ) -> Option<i64> {
        if market != MarketId::Kr || session < krx_after_market_first_session() {
            return Some(daily_volume);
        }
        self.day(market, instrument, session, cutoff_ns)
            .map(|day| day.volume)
    }

    /// What the days of `market` say at `now_ns` — changes only when a day becomes knowable or a
    /// partition is read again; a reader caching what it computed from the book keys it with this.
    pub fn stamp(&self, market: MarketId, now_ns: i64) -> u64 {
        let known: usize = self
            .partitions
            .iter()
            .filter(|((code, _), _)| *code == market.code())
            .map(|(_, partition)| partition.instants.partition_point(|at| *at <= now_ns))
            .sum();
        self.reads.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ known as u64
    }

    /// Every partition held, with the generation it was read at, in partition order.
    pub fn read(&self) -> Vec<(String, u64)> {
        self.partitions
            .iter()
            .map(|((market, year), partition)| {
                (partition_name(market, *year), partition.generation)
            })
            .collect()
    }
}

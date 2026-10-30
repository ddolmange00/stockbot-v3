//! The KRX volatility interruption (VI) at a decision instant, read from the
//! lake: [`LakeVi`] over the `vi_state` dataset the collector's VI poll
//! commits (`stock_stream::vi`), and the `STRATEGY.md` §5-1 X-3 hold every
//! new-risk order of the runner passes ([`vi_hold`]).
//!
//! # The rule (X-3)
//!
//! "VI 발동/재개 60초 보류": no new risk while a VI single-price call is in
//! force and for [`VI_RESUME_HOLD_NS`] after it ends — the legacy
//! `entry_confirm.evaluate_entry_confirm` (`HOLD_VI_ACTIVE`,
//! `HOLD_VI_RESUME`, `vi_resume_hold_sec = 60`). Unlike the legacy gate, an
//! unknown state holds too (`VI_UNKNOWN`): the legacy fail-open let an entry
//! fire into a call it could not see; here a missing, stale or unreadable
//! state is not called clear (`AGENTS.md` §3). It applies to every order that
//! takes new risk — a planned entry (`plan.rs` gate 3), a starter, a starter
//! lot's main entry and ladder legs, a ⑥.5 add (`manage.rs` `add_gate`) — and
//! to nothing that reduces risk: a protective exit never reads it.
//!
//! # The answer
//!
//! `vi(market, instrument, at_ns)`: a market without VI (US) is
//! [`ViState::NotApplicable`]. For KR, today's partition of the instrument —
//! today being the market's local date of `at_ns` — and its rows knowable at
//! `at_ns` (`pit_available_at_ns <= at_ns`; per answer instant the highest
//! knowable revision), oldest first ([`vi_state_at`]):
//!
//! | rows | answer |
//! |---|---|
//! | none | `Unknown { NoObservation }` |
//! | the newest older than [`VI_MAX_AGE_NS`] (30 s) | `Unknown { Stale }` — the poll failed or fell behind; a failed poll writes no row |
//! | the newest `UNREADABLE` | `Unknown { Unreadable }` |
//! | the newest `ACTIVE` | `Active` |
//! | the newest `CLEAR` | `Clear { last_active_ns: Some(s) }`, `s` = the first row of the unbroken run of `CLEAR` rows ending at the newest |
//!
//! A run is unbroken while every row of it is `CLEAR` and two neighbouring
//! rows are close enough that no VI fits between them unseen
//! ([`stock_features::vi_run_continues`], the feature layer's rule too): at
//! most 30 s apart, or at most 90 s with both inside 09:01–15:15 Seoul, where
//! no VI measured lasted under 121 s. Its first row is
//! the latest instant a VI may still have been in force: either the row
//! before it said `ACTIVE` (the VI ended between the two, and the first clear
//! answer is the latest bound), or nothing before it is known — the day's
//! first answer, an answer after a gap, an unreadable answer — and a VI that
//! ended just before it would be unseen. Both read the same way, so a fresh
//! poll holds new risk for 60 s before it vouches for a clear state.
//!
//! A partition that cannot be read — a lake failure, a file that did not
//! verify, another schema, a row that breaks the row contract — is
//! `Unknown { LakeUnreadable }`: new risk holds and exits go on. (`quotes.rs`
//! fails the read instead; a VI read never stands between a lot and its
//! exit.)
//!
//! # Memory
//!
//! Today's partitions of each market: each partition's `CURRENT` is probed
//! once per instant asked and decoded again only when its generation moved;
//! a new local date drops the old day.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, MAX_BUCKETS};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_execution::PriceBand;
pub use stock_features::VI_MAX_AGE_NS;
use stock_features::vi_run_continues;
use stock_lake::layout;
use stock_stream::vi::{VI_STATE_DATASET, ViObserved, ViRow, read_committed_vi, vi_partition};

use crate::service::{HostError, Result};

// The collector sizes its poll against the readers' stale bound: one value.
const _: () = assert!(
    stock_stream::vi::VI_MAX_AGE_NS == VI_MAX_AGE_NS,
    "the collector's VI_MAX_AGE_NS is the readers' (stock_features)"
);

/// The hold after a VI ends before new risk may go out, in ns — `STRATEGY.md`
/// §5-1 X-3 "VI 발동/재개 60초 보류" (legacy `entry_confirm.vi_resume_hold_sec`);
/// the feature layer's `RESUMING` span, one value.
pub const VI_RESUME_HOLD_NS: i64 = stock_features::VI_RESUME_NS;

/// Why the VI state of an instrument is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViUnknown {
    /// The runner reads no VI source (no lake book configured).
    NoSource,
    /// No VI row of the instrument today.
    NoObservation,
    /// The newest row is older than [`VI_MAX_AGE_NS`].
    Stale,
    /// The newest answer carried neither VI code.
    Unreadable,
    /// The partition could not be read.
    LakeUnreadable,
}

impl ViUnknown {
    /// The unknown the feature layer's `vi_state` spells `state` (`NO_SOURCE`, `NO_OBSERVATION`,
    /// `STALE`, `UNREADABLE`, `LAKE_UNREADABLE` — the `vi_unknown` predicate's); `None` for a
    /// known state.
    pub fn of_state(state: &str) -> Option<ViUnknown> {
        Some(match state {
            "NO_SOURCE" => ViUnknown::NoSource,
            "NO_OBSERVATION" => ViUnknown::NoObservation,
            "STALE" => ViUnknown::Stale,
            "UNREADABLE" => ViUnknown::Unreadable,
            "LAKE_UNREADABLE" => ViUnknown::LakeUnreadable,
            _ => return None,
        })
    }

    /// Stable spelling, for rows and holds.
    pub const fn code(self) -> &'static str {
        match self {
            ViUnknown::NoSource => "NO_VI_SOURCE",
            ViUnknown::NoObservation => "NO_VI_OBSERVATION",
            ViUnknown::Stale => "VI_STALE",
            ViUnknown::Unreadable => "VI_UNREADABLE",
            ViUnknown::LakeUnreadable => "VI_LAKE_UNREADABLE",
        }
    }
}

/// What the runtime knows of an instrument's KRX volatility interruption (VI)
/// at the instant (module doc, "The answer").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViState {
    /// The market has no VI (US).
    NotApplicable,
    /// Nothing is known, and why.
    Unknown {
        /// Why.
        why: ViUnknown,
    },
    /// A VI single-price call is in force.
    Active,
    /// No VI in force. `last_active_ns` = the latest instant a VI may still
    /// have been in force (module doc); `None` = none at all, which only a
    /// caller that knows it states.
    Clear {
        /// When the last VI may have ended, at the latest.
        last_active_ns: Option<i64>,
    },
}

/// The X-3 hold a VI state puts on new risk at an instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViHold {
    /// A VI single-price call is in force.
    Active,
    /// A VI may have ended at `ended_ns`, less than [`VI_RESUME_HOLD_NS`] ago.
    Resuming {
        /// The latest instant the VI may have been in force.
        ended_ns: i64,
    },
    /// The state is unknown.
    Unknown(ViUnknown),
}

impl ViHold {
    /// `CODE: why`, for a no-trade row or a hold.
    pub fn condition(self, now_ns: i64) -> String {
        match self {
            ViHold::Active => "VI_ACTIVE: a VI single-price call is in force (STRATEGY.md §5-1 \
                               X-3)"
                .to_owned(),
            ViHold::Resuming { ended_ns } => format!(
                "VI_RESUME_HOLD: a VI may have been in force until {ended_ns}, {} ns before the \
                 decision; new risk waits {VI_RESUME_HOLD_NS} ns (STRATEGY.md §5-1 X-3)",
                now_ns.saturating_sub(ended_ns)
            ),
            ViHold::Unknown(why) => format!(
                "VI_UNKNOWN: {} — an order could go into a VI single-price call unseen \
                 (STRATEGY.md §5-1 X-3)",
                why.code()
            ),
        }
    }
}

/// The X-3 hold of `vi` at `now_ns`, if any (module doc, "The rule").
pub fn vi_hold(vi: ViState, now_ns: i64) -> Option<ViHold> {
    match vi {
        ViState::NotApplicable
        | ViState::Clear {
            last_active_ns: None,
        } => None,
        ViState::Clear {
            last_active_ns: Some(ended_ns),
        } => (now_ns.saturating_sub(ended_ns) < VI_RESUME_HOLD_NS)
            .then_some(ViHold::Resuming { ended_ns }),
        ViState::Active => Some(ViHold::Active),
        ViState::Unknown { why } => Some(ViHold::Unknown(why)),
    }
}

/// The state `rows` (one instrument's, any order) say at `at_ns` (module
/// doc, "The answer").
pub fn vi_state_at(rows: &[ViRow], at_ns: i64) -> ViState {
    // Per answer instant, the highest revision knowable at `at_ns`.
    let mut seen: BTreeMap<i64, (u32, ViObserved)> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.pit_available_at_ns <= at_ns) {
        let entry = seen.entry(row.ts_ns).or_insert((row.revision, row.state));
        if row.revision >= entry.0 {
            *entry = (row.revision, row.state);
        }
    }
    let observed: Vec<(i64, ViObserved)> = seen
        .into_iter()
        .map(|(ts, (_, state))| (ts, state))
        .collect();
    let Some(&(newest_ns, newest)) = observed.last() else {
        return ViState::Unknown {
            why: ViUnknown::NoObservation,
        };
    };
    if at_ns.saturating_sub(newest_ns) > VI_MAX_AGE_NS {
        return ViState::Unknown {
            why: ViUnknown::Stale,
        };
    }
    match newest {
        ViObserved::Unreadable => ViState::Unknown {
            why: ViUnknown::Unreadable,
        },
        ViObserved::Active => ViState::Active,
        ViObserved::Clear => {
            let mut start = newest_ns;
            for pair in observed.windows(2).rev() {
                let [(before_ns, before), (after_ns, _)] = pair else {
                    break;
                };
                if *before != ViObserved::Clear || !vi_run_continues(*before_ns, *after_ns) {
                    break;
                }
                start = *before_ns;
            }
            ViState::Clear {
                last_active_ns: Some(start),
            }
        }
    }
}

/// The runner's VI state, read from the collector's committed `vi_state`
/// generations (module doc).
#[derive(Debug)]
pub struct LakeVi {
    root: PathBuf,
    buckets: u16,
    /// Per market code, today's partitions.
    days: BTreeMap<&'static str, Day>,
}

#[derive(Debug)]
struct Day {
    date: String,
    partitions: BTreeMap<String, Partition>,
}

#[derive(Debug, Default)]
struct Partition {
    /// Generation the held rows come from; `None` = nothing committed.
    generation: Option<u64>,
    /// Instant `CURRENT` was last probed at.
    probed_at_ns: Option<i64>,
    /// Rows by instrument.
    rows: BTreeMap<String, Vec<ViRow>>,
}

impl LakeVi {
    /// Reads the `vi_state` dataset below the lake `root` in the collector's
    /// default bucket layout.
    pub fn new(root: impl Into<PathBuf>) -> LakeVi {
        LakeVi {
            root: root.into(),
            buckets: INTRADAY_DEFAULT_BUCKETS,
            days: BTreeMap::new(),
        }
    }

    /// [`LakeVi::new`] for a collector writing `buckets` hash buckets per
    /// intraday partition. Refused outside `1..=MAX_BUCKETS`.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a bucket count out of range.
    pub fn with_buckets(root: impl Into<PathBuf>, buckets: u16) -> Result<LakeVi> {
        if buckets == 0 || buckets > MAX_BUCKETS {
            return Err(HostError::Contract(
                "a VI reader's bucket count is within 1..=MAX_BUCKETS",
            ));
        }
        Ok(LakeVi {
            buckets,
            ..LakeVi::new(root)
        })
    }

    /// The VI state of `instrument` on `market` at `at_ns` (module doc).
    pub fn vi(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> ViState {
        if market != MarketId::Kr {
            return ViState::NotApplicable;
        }
        match self.rows_at(market, instrument, at_ns) {
            Some(rows) => vi_state_at(rows, at_ns),
            None => ViState::Unknown {
                why: ViUnknown::LakeUnreadable,
            },
        }
    }

    /// The day's VI answers of `instrument` (KR) at `at_ns` as the feature layer reads them
    /// (`stock_features::ViSource`): every held row of today's partition — the state each says,
    /// when it became knowable, its revision — the state at the instant left to the layer's
    /// `vi_state` (the rule of [`vi_state_at`]); `LakeUnreadable` when the partition cannot be
    /// read.
    pub fn vi_source(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        use stock_features::{ViObservation, ViObserved as Observed, ViSource};
        match self.rows_at(market, instrument, at_ns) {
            Some(rows) => ViSource::Rows(
                rows.iter()
                    .map(|row| ViObservation {
                        ts_ns: row.ts_ns,
                        available_ns: row.pit_available_at_ns,
                        revision: row.revision,
                        observed: match row.state {
                            ViObserved::Active => Observed::Active,
                            ViObserved::Clear => Observed::Clear,
                            ViObserved::Unreadable => Observed::Unreadable,
                        },
                    })
                    .collect(),
            ),
            None => ViSource::LakeUnreadable,
        }
    }

    /// The broker's own daily limits of `instrument` (KR) at `at_ns`
    /// (D-5-BAND-VI, evidence only): the 하한가 `stck_llam` and 상한가
    /// `stck_mxpr` of today's newest knowable row that states both as whole
    /// won (`vi_state.v2`). `None` = no such row (a `v1` day, an answer
    /// without them), a market without fixed limits, or a partition that
    /// cannot be read.
    pub fn broker_limits(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Option<PriceBand> {
        if market != MarketId::Kr {
            return None;
        }
        let won = |text: &Option<String>| {
            text.as_deref()
                .and_then(|text| text.parse::<i64>().ok())
                .and_then(|raw| Price::new(raw, 0).ok())
        };
        self.rows_at(market, instrument, at_ns)?
            .iter()
            .filter(|row| row.pit_available_at_ns <= at_ns)
            .filter_map(|row| {
                let band = PriceBand {
                    lower: won(&row.stck_llam)?,
                    upper: won(&row.stck_mxpr)?,
                };
                Some(((row.ts_ns, row.revision), band))
            })
            .max_by_key(|(at, _)| *at)
            .map(|(_, band)| band)
    }

    /// Today's held rows of `instrument`, the partition refreshed for
    /// `at_ns`; `None` = the partition cannot be read (it is read again at the
    /// next instant asked).
    fn rows_at(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> Option<&[ViRow]> {
        let date = local_datetime(at_ns, market_tz(market))
            .date_naive()
            .to_string();
        let partition = vi_partition(market, &date, instrument, self.buckets).ok()?;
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
        let held = day.partitions.entry(partition.clone()).or_default();
        if held.refresh(&self.root, &partition, at_ns).is_err() {
            *held = Partition::default();
            return None;
        }
        Some(held.rows.get(instrument).map_or(&[][..], Vec::as_slice))
    }
}

impl Partition {
    /// Probes `CURRENT` once per instant and decodes a moved generation.
    fn refresh(&mut self, root: &Path, partition: &str, at_ns: i64) -> Result<()> {
        if self.probed_at_ns == Some(at_ns) {
            return Ok(());
        }
        self.probed_at_ns = Some(at_ns);
        let dir = layout::partition_dir(root, VI_STATE_DATASET, partition)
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
            read_committed_vi(root, partition).map_err(|error| lake(partition, error))?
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
        let mut rows: BTreeMap<String, Vec<ViRow>> = BTreeMap::new();
        for row in committed.rows {
            rows.entry(row.instrument_id.clone()).or_default().push(row);
        }
        self.rows = rows;
        self.generation = Some(committed.generation);
        Ok(())
    }
}

fn lake(partition: &str, error: impl std::fmt::Display) -> HostError {
    HostError::Composition(format!("vi lake {partition}: {error}"))
}

//! The provider's daily bars from the lake: the exchange's official `D1` bar
//! (KRX `ACC_TRDVAL` included, closing auction included) — the platform's one
//! daily bar (`bars.rs`, "Derived lanes": a `D1` is never rolled up from `S1`
//! unless a composition says so, `WAVE3_CONTRACT` boot step 2).
//!
//! Two readers of one conversion ([`daily_fact`]):
//!
//! * [`LakeDailySource`] replays one committed `market=<M>/tf=D1/period=YYYY-MM`
//!   generation as a [`MarketSource`] — the daily counterpart of
//!   [`LakeReplaySource`](super::LakeReplaySource): the facts enter common
//!   truth on the `OHLCV.D1` route, where the weekly lane
//!   (`RuntimeComposition::with_weekly_from_daily`) rolls them up into weeks;
//! * [`LakeDailyBackfill`] warms a [`BarStore`] with the history a boot needs
//!   (the `D1` lane and the `W1` lane rolled up from it by the same
//!   [`WeeklyLane`]) — history only, never common truth. It is the runner's
//!   `DailyBackfill`.
//!
//! # A lake row as a daily fact
//!
//! A `D1` row is labelled at its trading day's regular open (`ts_ns`,
//! `python/stockbot_io/README.md` "계약 판정") and describes the whole day, so
//! the fact reads its instants off the calendar and the row, never off a
//! clock:
//!
//! | fact | from |
//! |---|---|
//! | `occurred_at_ns` | the day's session completion on the calendar (`session_interval(D1)`; an early close is the early instant) |
//! | `available_at_ns` | the row's `pit_available_at_ns` — the instant the daily bar was received |
//! | `ingested_at_ns` | [`IngestClock::Row`]: the row's own `ingested_at_ns` (`bars.v2`); [`IngestClock::GenerationCommit`]: the generation's commit instant (`bars.v1` has no ingest column — asking it for the row clock is [`SourceError::ProvenanceMissing`]) |
//! | `revision`, `quality`, values | the row's, as `NormalizedFact::from_bar` names them (`open` `high` `low` `close` at the price scale, `volume` at scale 0, `turnover` at the price scale when the row has one) |
//!
//! A row on a day the calendar does not know is refused — the calendar is not
//! asked to guess — and so is a row on a closed day or one not labelled at its
//! day's regular open. The PIT-4 order (`occurred <= available <= ingested`)
//! is checked on the result: a daily bar received before its session completed
//! is refused, not re-stamped.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, Months, NaiveDate};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{
    BARS_DATASET, BARS_V1, BARS_V2, BarRow, CommittedBars, read_committed_bars,
};

use super::bars::{Admitted, BarStore, HeldBar, WeeklyLane, derived_fact};
use super::source::whole;
use super::{BootInputs, IngestClock, MarketSource, RuntimeInput, SourceError, SourceProvenance};
use crate::service::Time;

/// `SourceProvenance::kind` of a replayed lake generation — the same kind
/// [`LakeReplaySource`](super::LakeReplaySource) records, because it is the
/// same thing: one committed generation of the `bars` dataset, whose
/// timeframe the partition names. A runner that records the lake generations
/// a run read records these too.
const LAKE_REPLAY: &str = "LAKE_REPLAY";

/// The capability a daily fact is, and the weekly one rolled up from it.
const DAILY: &str = "OHLCV.D1";
const WEEKLY: &str = "OHLCV.W1";

/// The partition segment of a daily partition.
const DAILY_SEGMENT: &str = "tf=D1";

// ── one row ─────────────────────────────────────────────────────────────────

/// The daily fact of one committed `D1` row (module doc, "A lake row as a
/// daily fact"), on `route` under `provider`, received at `ingested_at_ns`.
///
/// `calendar` is the row's market's — the boot calendar. Refused
/// ([`SourceError::Row`]): a market code the calendar is not for, a day the
/// calendar does not know, a closed day, a label that is not the day's
/// regular open, a quality or market code outside the contract, and a result
/// that breaks the PIT-4 order.
pub fn daily_fact(
    row: &BarRow,
    calendar: &dyn MarketCalendar,
    route: &str,
    provider: ProviderId,
    ingested_at_ns: i64,
) -> Result<NormalizedFact, SourceError> {
    let at = || {
        format!(
            "{} at {} revision {}",
            row.instrument_id, row.ts_ns, row.revision
        )
    };
    let market = MarketId::from_code(&row.market)
        .map_err(|error| SourceError::Row(format!("{}: {error}", at())))?;
    if market != calendar.market() {
        return Err(SourceError::Row(format!(
            "{} is a {market} row and the calendar is {}'s",
            at(),
            calendar.market()
        )));
    }
    let date = local_datetime(row.ts_ns, market_tz(market)).date_naive();
    let day = match session_interval(Timeframe::D1, calendar, date) {
        Ok(Some(day)) => day,
        Ok(None) => {
            return Err(SourceError::Row(format!(
                "{}: {date} is not a trading day on the calendar",
                at()
            )));
        }
        Err(KernelError::CalendarUnknown(unknown)) => {
            return Err(SourceError::Row(format!(
                "{}: the calendar has no verdict for {unknown}",
                at()
            )));
        }
        Err(other) => return Err(SourceError::Row(format!("{}: {other}", at()))),
    };
    if day.start_ns != row.ts_ns {
        return Err(SourceError::Row(format!(
            "{}: a daily row is labelled at its day's regular open {}",
            at(),
            day.start_ns
        )));
    }
    let price = |raw: i64| {
        Fixed::new(raw, row.price_scale).map_err(|error| SourceError::Row(error.to_string()))
    };
    let mut values = BTreeMap::from([
        ("open".to_string(), price(row.open)?),
        ("high".to_string(), price(row.high)?),
        ("low".to_string(), price(row.low)?),
        ("close".to_string(), price(row.close)?),
        (
            "volume".to_string(),
            Fixed::new(row.volume, 0).map_err(|error| SourceError::Row(error.to_string()))?,
        ),
    ]);
    if let Some(turnover) = row.turnover {
        values.insert("turnover".to_string(), price(turnover)?);
    }
    let fact = NormalizedFact {
        provider,
        route: route.to_string(),
        instrument: row.instrument_id.clone(),
        market,
        occurred_at_ns: day.end_ns,
        available_at_ns: row.pit_available_at_ns,
        ingested_at_ns,
        revision: row.revision,
        quality: Quality::from_code(&row.quality)
            .map_err(|error| SourceError::Row(format!("{}: {error}", at())))?,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    };
    fact.validate(ingested_at_ns)
        .map_err(|error| SourceError::Row(format!("{}: {error}", at())))?;
    Ok(fact)
}

/// Opens the committed generation of a daily partition and checks what the
/// ingest clock needs of it — [`LakeReplaySource`](super::LakeReplaySource)'s
/// rules, on a `tf=D1` partition of the calendar's market.
fn committed(
    root: &Path,
    partition: &str,
    market: MarketId,
    ingest: IngestClock,
) -> Result<CommittedBars, SourceError> {
    let segments: Vec<&str> = partition.split('/').collect();
    let market_segment = format!("market={}", market.code());
    if !segments.contains(&DAILY_SEGMENT) || !segments.contains(&market_segment.as_str()) {
        return Err(SourceError::Contract(format!(
            "{partition:?} is not a {market_segment}/{DAILY_SEGMENT} partition"
        )));
    }
    let committed = read_committed_bars(root, partition)?.ok_or_else(|| {
        SourceError::ProvenanceMissing(format!(
            "{partition:?} has no committed generation, so neither its rows nor the instant \
             they were admitted exist to read"
        ))
    })?;
    if ![BARS_V1, BARS_V2].contains(&committed.schema_version.as_str()) {
        return Err(SourceError::Contract(format!(
            "{} is neither {BARS_V1} nor {BARS_V2}",
            committed.schema_version
        )));
    }
    match ingest {
        IngestClock::Row if committed.schema_version == BARS_V1 => {
            Err(SourceError::ProvenanceMissing(format!(
                "{BARS_V1} carries no per-row ingest clock, so the receipt instant of these \
                 rows was never recorded"
            )))
        }
        IngestClock::GenerationCommit if committed.committed_at_ns <= 0 => {
            Err(SourceError::ProvenanceMissing(format!(
                "generation {} records no commit instant",
                committed.generation
            )))
        }
        IngestClock::Row | IngestClock::GenerationCommit => Ok(committed),
    }
}

/// The ingest instant of `row` under `ingest`.
fn ingest_of(
    row: &BarRow,
    committed: &CommittedBars,
    ingest: IngestClock,
) -> Result<i64, SourceError> {
    match ingest {
        IngestClock::Row => row.ingested_at_ns.ok_or_else(|| {
            SourceError::ProvenanceMissing(format!(
                "{} at {} revision {} carries no receipt instant",
                row.instrument_id, row.ts_ns, row.revision
            ))
        }),
        IngestClock::GenerationCommit => Ok(committed.committed_at_ns),
    }
}

/// The provenance of one opened daily generation.
fn provenance_of(
    partition: &str,
    committed: &CommittedBars,
    ingest: IngestClock,
    route: &str,
    provider: &ProviderId,
    rows: usize,
) -> SourceProvenance {
    SourceProvenance {
        kind: LAKE_REPLAY,
        dataset: BARS_DATASET.to_string(),
        partition: partition.to_string(),
        generation: committed.generation,
        schema_version: committed.schema_version.clone(),
        committed_at_ns: committed.committed_at_ns,
        ingest_clock: ingest,
        route: route.to_string(),
        provider: provider.clone(),
        rows,
        quarantined: committed.quarantined.clone(),
    }
}

// ── the replay source ────────────────────────────────────────────────────────

/// Replays one committed generation of a daily `bars` partition into
/// `OHLCV.D1` facts (module doc).
///
/// Pinned when opened: the whole generation is decoded then, so a later
/// commit changes `CURRENT`, not what this source holds. Facts leave in
/// availability order, ties by manifest row index then by the row's stable
/// id, each once its ingest instant is due — not the receipt order
/// [`LakeReplaySource`](super::LakeReplaySource) replays `S1` bars in: the
/// runner splices a reopened daily generation at its availability watermark
/// (`runner.rs` `DailyFeed`), which holds only while availability is the
/// order. A generation with files that did not verify is
/// refused whole, as the replay and the backfill refuse it
/// (`source.rs`, "Files that did not verify").
#[derive(Debug)]
pub struct LakeDailySource {
    provenance: SourceProvenance,
    pending: VecDeque<NormalizedFact>,
}

impl LakeDailySource {
    /// Opens the committed generation of the daily `partition` (below the
    /// `bars` dataset of the lake `root`) of `calendar`'s market, attributing
    /// its facts to `route` and `provider` — which the composition checks
    /// against its own registry when they are applied.
    pub fn open(
        root: &Path,
        partition: &str,
        route: &str,
        provider: ProviderId,
        ingest: IngestClock,
        calendar: &dyn MarketCalendar,
    ) -> Result<Self, SourceError> {
        let committed = committed(root, partition, calendar.market(), ingest)?;
        whole(partition, &committed)?;
        let mut ordered: Vec<(i64, u64, String, NormalizedFact)> =
            Vec::with_capacity(committed.rows.len());
        for (index, row) in committed.rows.iter().enumerate() {
            let ingested_at_ns = ingest_of(row, &committed, ingest)?;
            let fact = daily_fact(row, calendar, route, provider.clone(), ingested_at_ns)?;
            let source_seq = u64::try_from(index)
                .map_err(|_| SourceError::Contract("generation row index overflows".into()))?;
            let stable_id = format!("{}|{}|{}", row.instrument_id, row.ts_ns, row.revision);
            ordered.push((fact.available_at_ns, source_seq, stable_id, fact));
        }
        ordered.sort_by(|left, right| (left.0, left.1, &left.2).cmp(&(right.0, right.1, &right.2)));
        Ok(Self {
            provenance: provenance_of(
                partition,
                &committed,
                ingest,
                route,
                &provider,
                ordered.len(),
            ),
            pending: ordered.into_iter().map(|(_, _, _, fact)| fact).collect(),
        })
    }

    /// Facts not yet emitted.
    pub fn remaining(&self) -> usize {
        self.pending.len()
    }
}

impl MarketSource for LakeDailySource {
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError> {
        match self.pending.front() {
            Some(fact) if fact.ingested_at_ns <= upto.unix_ns => {}
            // Exhausted, or the head's recorded ingest instant is still ahead.
            _ => return Ok(None),
        }
        let fact = self
            .pending
            .pop_front()
            .ok_or_else(|| SourceError::Contract("queue emptied concurrently".into()))?;
        Ok(Some(RuntimeInput::Fact { fact }))
    }

    fn provenance(&self) -> SourceProvenance {
        self.provenance.clone()
    }
}

// ── the boot backfill ────────────────────────────────────────────────────────

/// What one [`LakeDailyBackfill::backfill`] did to the bar store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackfillReport {
    /// Daily bars the store took (a new interval, or a higher revision).
    pub daily: usize,
    /// Weekly bars the store took, rolled up from those daily bars. Zero when
    /// the store keeps no `W1` lane (no capacity: nothing reads weeks).
    pub weekly: usize,
    /// Rows of the range not yet knowable at the backfill's instant — later
    /// than it by their ingest clock. They are the live source's to deliver.
    pub deferred: usize,
    /// The generations read, one per month of the range, in month order.
    pub partitions: Vec<SourceProvenance>,
}

impl BackfillReport {
    /// Bars the store took, daily and weekly.
    pub const fn admitted(&self) -> usize {
        self.daily + self.weekly
    }
}

/// What a [`LakeDailyBackfill`] reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyHistory {
    /// The lake root the `bars` dataset lies under (`data/lake/canonical`).
    pub root: PathBuf,
    /// The market whose daily partitions are read.
    pub market: MarketId,
    /// The route the daily facts are stamped with: the live `OHLCV.D1` route.
    pub route: String,
    /// The provider they are attributed to.
    pub provider: ProviderId,
    /// Which recorded clock is their ingest instant.
    pub ingest: IngestClock,
    /// The instruments read.
    pub instruments: BTreeSet<String>,
    /// First trading date read.
    pub from: NaiveDate,
    /// Last trading date read, included.
    pub to: NaiveDate,
}

/// The daily history a boot warms its [`BarStore`] with (`WAVE3_CONTRACT`
/// boot step 5): the committed daily partitions of one market covering a date
/// range, read for a set of instruments, admitted into the store's `D1` lanes,
/// and rolled up by the weekly lane into its `W1` lanes — history only, never
/// common truth.
pub struct LakeDailyBackfill {
    history: DailyHistory,
    calendar: Arc<dyn MarketCalendar + Send + Sync>,
}

impl core::fmt::Debug for LakeDailyBackfill {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LakeDailyBackfill")
            .field("history", &self.history)
            .field("calendar", &self.calendar.revision())
            .finish()
    }
}

impl LakeDailyBackfill {
    /// A backfill of `history`, judged against the boot's own calendar for
    /// its market — never a second table. Refused: no instrument, a blank one,
    /// a blank route, and a range whose first date is after its last.
    pub fn new(boot: &BootInputs, history: DailyHistory) -> Result<Self, SourceError> {
        if history.from > history.to {
            return Err(SourceError::Contract(format!(
                "the backfill range {}..={} is inverted",
                history.from, history.to
            )));
        }
        if history.instruments.is_empty()
            || history.instruments.iter().any(|id| id.trim().is_empty())
        {
            return Err(SourceError::Contract(
                "a backfill names at least one instrument, none blank".into(),
            ));
        }
        if history.route.trim().is_empty() {
            return Err(SourceError::Contract("a backfill names its route".into()));
        }
        let calendar = boot.calendar_handle(history.market);
        Ok(Self { history, calendar })
    }

    /// Admits the range's daily bars knowable at `until_ns` — by their ingest
    /// clock — into `bars`, and the weeks rolled up from them.
    ///
    /// Per month of the range, the committed generation of the month's daily
    /// partition is read; a month with none is
    /// [`SourceError::ProvenanceMissing`] — a hole in the history would move
    /// every window a daily producer computes, so it is never read as a quiet
    /// month. So is a generation with files that did not verify: a replay
    /// source can carry fewer rows and say so, but a history that silently
    /// lost a file's rows cannot. Of each bar (instrument and day) the highest
    /// revision knowable at `until_ns` is admitted, days in order, into the
    /// store's `D1` lane, and fed to a [`WeeklyLane`] of the instrument whose
    /// weeks the store's `W1` lane takes — when the store keeps one.
    ///
    /// Every row of the range becomes a daily fact first (module doc), so a
    /// row the calendar cannot place refuses the backfill. A bar the store
    /// refuses refuses it too (a duplicate or a superseded revision is not a
    /// refusal), as does a week the lane refuses: the store's warmup is only
    /// worth what it holds.
    pub fn backfill(
        &self,
        bars: &mut BarStore,
        until_ns: i64,
    ) -> Result<BackfillReport, SourceError> {
        let history = &self.history;
        let calendar = self.calendar.as_ref();
        let market = history.market;
        let mut partitions = Vec::new();
        // (instrument, occurred) → the highest revision knowable at `until_ns`.
        let mut days: BTreeMap<(String, i64), NormalizedFact> = BTreeMap::new();
        let mut deferred = 0;
        let mut month = history.from.with_day(1).ok_or_else(|| {
            SourceError::Contract(format!("{} has no first of the month", history.from))
        })?;
        while month <= history.to {
            let partition = daily_partition(market, month)?;
            let committed = committed(&history.root, &partition, market, history.ingest)?;
            if !committed.quarantined.is_empty() {
                return Err(SourceError::ProvenanceMissing(format!(
                    "{partition:?} generation {} has files that did not verify: {}",
                    committed.generation,
                    committed.quarantined.join("; ")
                )));
            }
            let mut read = 0;
            for row in &committed.rows {
                if !history.instruments.contains(&row.instrument_id) {
                    continue;
                }
                let date = local_datetime(row.ts_ns, market_tz(market)).date_naive();
                if date < history.from || date > history.to {
                    continue;
                }
                read += 1;
                let ingested_at_ns = ingest_of(row, &committed, history.ingest)?;
                let fact = daily_fact(
                    row,
                    calendar,
                    &history.route,
                    history.provider.clone(),
                    ingested_at_ns,
                )?;
                if fact.ingested_at_ns > until_ns {
                    deferred += 1;
                    continue;
                }
                let key = (fact.instrument.clone(), fact.occurred_at_ns);
                if days
                    .get(&key)
                    .is_none_or(|held| held.revision < fact.revision)
                {
                    days.insert(key, fact);
                }
            }
            partitions.push(provenance_of(
                &partition,
                &committed,
                history.ingest,
                &history.route,
                &history.provider,
                read,
            ));
            month = month.checked_add_months(Months::new(1)).ok_or_else(|| {
                SourceError::Contract(format!("the month after {month} is not representable"))
            })?;
        }

        let daily_capability = CapabilityId(DAILY.to_string());
        let weekly_capability = CapabilityId(WEEKLY.to_string());
        let keeps_weeks = bars.capacity(Timeframe::W1).is_some();
        let mut report = BackfillReport {
            daily: 0,
            weekly: 0,
            deferred,
            partitions,
        };
        let mut lanes: BTreeMap<String, WeeklyLane> = BTreeMap::new();
        // Keyed by instrument then day end: each instrument's days in order.
        for ((instrument, _), fact) in &days {
            if taken(
                bars.admit(&daily_capability, fact, until_ns),
                instrument,
                DAILY,
            )? {
                report.daily += 1;
            }
            if !keeps_weeks {
                continue;
            }
            let day = HeldBar::from_d1(fact, calendar).map_err(|refused| {
                SourceError::Row(format!("{instrument} {DAILY} for its week: {refused}"))
            })?;
            let output = lanes
                .entry(instrument.clone())
                .or_insert_with(WeeklyLane::new)
                .push(day, calendar);
            if let Some((_, refused)) = output.refused.first() {
                return Err(SourceError::Row(format!(
                    "{instrument} {WEEKLY}: {refused}"
                )));
            }
            for (_, week) in &output.emitted {
                // The store keys a lane by capability, never by route: the
                // daily route the week was rolled up from stamps it.
                let fact =
                    derived_fact(week, &history.provider, instrument, market, &history.route)
                        .map_err(|refused| {
                            SourceError::Row(format!("{instrument} {WEEKLY}: {refused}"))
                        })?;
                if taken(
                    bars.admit(&weekly_capability, &fact, until_ns),
                    instrument,
                    WEEKLY,
                )? {
                    report.weekly += 1;
                }
            }
        }
        Ok(report)
    }
}

/// The runner's boot warmup (`runner.rs` `DailyBackfill`, `WAVE3_CONTRACT`
/// boot step 5): [`LakeDailyBackfill::backfill`], counted in bars admitted,
/// its refusal the boot's.
impl super::runner::DailyBackfill for LakeDailyBackfill {
    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> crate::service::Result<usize> {
        LakeDailyBackfill::backfill(self, bars, until_ns)
            .map(|report| report.admitted())
            .map_err(|error| crate::service::HostError::Composition(error.to_string()))
    }
}

/// Whether the store took a bar; a refusal is the backfill's refusal.
fn taken(
    outcome: Result<Admitted, super::BarRejected>,
    instrument: &str,
    capability: &str,
) -> Result<bool, SourceError> {
    match outcome {
        Ok(Admitted::Appended | Admitted::Revised { .. }) => Ok(true),
        Ok(Admitted::Duplicate | Admitted::Superseded { .. }) => Ok(false),
        Err(refused) => Err(SourceError::Row(format!(
            "the bar store refused {instrument} {capability}: {refused}"
        ))),
    }
}

/// The daily partition of `market` for the month of `month` below the `bars`
/// dataset — `stock_domain::lake::bars_partition`'s placement, the one rule
/// every writer truncates by, relative to the lake root the reader opens.
fn daily_partition(market: MarketId, month: NaiveDate) -> Result<String, SourceError> {
    let path = bars_partition(market, Timeframe::D1, &month.to_string())
        .map_err(|error| SourceError::Contract(error.to_string()))?;
    let prefix = format!("{LAKE_CANONICAL}/{BARS_DATASET}/");
    path.strip_prefix(&prefix)
        .map(str::to_string)
        .ok_or_else(|| SourceError::Contract(format!("{path} is not below {prefix}")))
}

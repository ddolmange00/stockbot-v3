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
//! | `revision`, `quality`, values | the row's, as `NormalizedFact::from_bar` names them (`open` `high` `low` `close` at the market's price scale — `MarketId::price_scale`, `source.rs` "One price scale per market" —, `volume` at scale 0, `turnover` at that scale when the row has one) |
//!
//! A row on a day the calendar does not know is refused — the calendar is not
//! asked to guess — and so is a row on a closed day. The PIT-4 order
//! (`occurred <= available <= ingested`) is checked on the result: a daily bar
//! received before its session completed is refused, not re-stamped.
//!
//! # The session, not the label
//!
//! A daily bar is identified by its instrument and its **session date** — the
//! market-local date of `ts_ns` (`stock_lake::d1_session`, DAT-6, lead
//! decision 2026-10-04) — and every reader here reads a partition through that
//! rule (`read_committed_bars`), one bar per instrument and session. The label's
//! time of day is not a validity criterion: the lake's KR history labels a
//! delayed-open session (the first session of a year, a CSAT day) at 10:00 in
//! the KRX board rows of 2010–2024 and at 09:00 in the migrated history and the
//! later ingests, while the boot calendar keeps those days on one grid
//! (`export_calendar --kr-standard-grid-through`). A row is read as the fact of
//! the session its date names — completed at the calendar's session end —
//! whatever instant of that date it is labelled at, and a row whose label is
//! not the calendar's regular open is **counted** ([`OffOpenLabels`]: the
//! backfill's [`BackfillReport::off_open`], the source's
//! [`LakeDailySource::off_open_labels`]), never dropped. What the
//! one-bar-per-session rule itself dropped is carried beside it
//! ([`BackfillReport::sessions`], [`LakeDailySource::sessions`]).
//!
//! # A refused row
//!
//! A row the conversion refuses ([`daily_fact_labelled`]: a price scale
//! finer than the market's and the lake's finest, a day the calendar does not
//! open or know, a quality outside the contract, the PIT order broken, …) is
//! one instrument's problem, not the partition's: both readers contain it to
//! that instrument and session and read every other row of the generation as
//! if it were not there. The row becomes no fact and is never skipped
//! silently — a session missing from an instrument's daily series inside a
//! return window would bias every realized volatility, ATR and label over it:
//!
//! * it is a [`RefusedRow`] (instrument, session, why) — the source's
//!   [`LakeDailySource::refused`], the backfill's [`BackfillReport::refused`]
//!   — and the session's [`DayStatus::Refused`] in the coverage;
//! * the backfill states it refused to the bar store it warms
//!   ([`BarStore::refuse_session`]), and the runner does the same for a daily
//!   feed's: from then on the instrument's `D1` and `W1` lanes read only what
//!   lies after it (`bars.rs`, "Refused sessions") — a window after the
//!   session reads normally, a window that reaches it is `NOT_READY` with the
//!   session and the reason ([`BarsUnavailable::Refused`](super::BarsUnavailable))
//!   — until a rewritten generation's row of the session converts and its
//!   bar is admitted;
//! * the runner says it — the warmup's `DAILY_BACKFILL_REFUSED` log line, the
//!   probe's `DAILY_ROW_REFUSED` — and `deploy init` says it of the range it
//!   scans.
//!
//! A refused row that a converting row of the same instrument and session,
//! at its revision or a later one, supersedes in the same read is no refusal
//! (a restated session — `scripts/ops/restate_tiingo_float32.py` writes the
//! readable price as the next revision and keeps the original row): the
//! session reads at that revision. A converting row of an older revision
//! does not lift it — the newest revision is the session's.
//!
//! A row not knowable yet at the backfill's instant is deferred, refused or
//! not: the live feed reads it when it is. What is not the row's own — a
//! generation that does not verify, a statement that does not parse, a row
//! outside its partition's month, a missing receipt clock — still refuses the
//! read whole.
//!
//! # A provisional row
//!
//! A US row of `kis_overseas_dailyprice` received before its session's close
//! plus 15 hours (`stock_data::volume_basis::daily_provisional`, 07:00 ET the
//! next day) is a running total of the extended session, not the session's
//! bar: its ingest writes it `DEGRADED` (`normalize/bars.py` `daily_quality`),
//! and its final fetch (us-daily-final, 07:20 ET) lands as the next revision.
//! Both readers here, and the regime basis, **withhold** it: no fact, no bar,
//! no refusal — the session is not in the lane until its final revision is,
//! so no setup, scenario, ATR or regime reads a provisional bar
//! (lead 2026-10-27: 648 US scenarios had been built at 07:00 KST on 10-26's
//! provisional bars). It is counted ([`LakeDailySource::provisional`],
//! [`BackfillReport::provisional`]), never skipped silently; a session whose
//! final fetch never came reads as collected and not received (`MISSING`,
//! a hole when inside the lane). KR is untouched — its D1 rule is the
//! source's own (the KRX board next morning; the KIS index day after 18:30
//! KST, SB-66).
//!
//! # Coverage: a traded day, a day without a trade, a day not received
//!
//! A `bars` price column is non-nullable, so a session an instrument did not
//! trade in is no row — and neither is a session nobody collected, or one the
//! provider was asked for and did not answer. The daily ingest
//! (`python/stockbot_io/normalize/bars.py`, "계보 표지") therefore states, in
//! the generation's own lineage (`source_revisions`), which sessions it
//! collected and what became of the instruments that are not rows:
//!
//! | lineage entry | states |
//! |---|---|
//! | `coverage:D1:<date>:<source_id>:<ALL or LISTED:n:sha16>` | the session was collected — the whole board, or a listed set of `n` symbols |
//! | `bar-status:D1:<date>:NO_TRADE:<instrument_id>` | requested, and it did not trade |
//! | `bar-status:D1:<date>:MISSING:<instrument_id>` | requested, and not received |
//!
//! [`DailyCoverage`] reads them strictly — an entry under either prefix that
//! does not parse, names another timeframe, a date outside the partition's
//! month or a day that is not a session is an error, never skipped — and
//! answers one [`DayStatus`] per instrument and session, by precedence: a row
//! (`TRADED`) over `NO_TRADE` over `MISSING`; a collected session with
//! neither is `MISSING` (a listed collection that did not name the
//! instrument, or a board that did not carry it); a session no entry covers
//! was never collected (`UNCOVERED`). A migrated generation (`bars.v1`,
//! history the ingest did not write) states nothing: its rows are rows and
//! every other day is uncovered.
//!
//! Only `NO_TRADE` moves the capability's age: a session the source observed
//! without a trade is as current as a bar of it would have been, so the daily
//! source hands each such session without a row to common truth as a
//! [`CoveredSession`] (`RuntimeComposition::cover`), stated at the
//! generation's commit instant — the only instant the lineage records. A
//! `MISSING` or uncovered session changes nothing: the capability ages from
//! the last bar and goes `STALE` on its own budget, never a zero bar.
//!
//! # Holes
//!
//! A session inside an instrument's lane — from its first row to its last —
//! that a generation collected and holds no row, `NO_TRADE` or refusal for
//! (`MISSING`), one the one-row-per-session rule kept no value for
//! (`d1_session` rule 5, `SessionReport::unknown`) and one a corrected lane
//! left with only a migrated row the lineage states missing (rule 7,
//! `SessionReport::superseded_gaps`) is a hole in the lane (review E-X1,
//! E2-1). The backfill decides by the gap it opens — the calendar days from
//! the instrument's bar before it to its bar after it — against the setups
//! scan's own break (`stock_data::edge::segments::DEFAULT_GAP_DAYS`, 20):
//!
//! * a longer gap (a halt, a ticker that names another issuer after it —
//!   the measured US cases, AKTS 244 days) cuts the lane: its last hole
//!   session is refused (`MISSING_RUN`, [`BarStore::refuse_session`]) and
//!   the lane reads only what follows;
//! * a shorter one (a day the source did not deliver) is noted
//!   ([`BarStore::note_hole`]): no bar is hidden, every window over it reads
//!   `DEGRADED` and names it — one missing day never drops an instrument out
//!   of its long windows for months (SB-45).
//!
//! A row of the session the read defers (not yet knowable) is not a hole.
//! Measured 2026-10-13 over the CURRENT lake: KR 0 holes in 1.36 M lane
//! instrument-days; US 3,827 in 148 instruments, 5 of them in the universe.
//!
//! # The universe
//!
//! A daily partition holds whatever the lake's writers collected for the
//! market — the runner's board, and everything another job backfilled into
//! the same month (the desk's atlas roster, a new listing) — while a
//! deployment trades the universe its `deploy init` fixed. Both readers
//! therefore read a generation for a set of instruments: the backfill for
//! [`DailyHistory::instruments`], the source for the universe it is opened
//! with (the deployment's instruments of the market and its benchmark,
//! `shadow_config.rs`). A row, a `NO_TRADE` or a `MISSING` of an instrument
//! outside it is no fact, no coverage statement and no covered session, so a
//! generation read for a universe says exactly what the same generation
//! without those instruments says. What was left out is counted in the
//! provenance ([`UniverseScope`]: rows, statements, distinct instruments),
//! never dropped without a trace; a session's collection (`coverage:`) is a
//! statement about the session, not an instrument, and is read whole. A
//! statement is refused by the same rules whoever it names — a malformed
//! generation is not read for part of its instruments.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{Datelike, Months, NaiveDate};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::edge::segments::DEFAULT_GAP_DAYS;
use stock_data::error::KernelError;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_lake::d1_session::SessionReport;
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::config::digest;
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{
    BARS_DATASET, BARS_V1, BARS_V2, BarRow, CommittedBars, read_committed_bars,
    read_committed_bars_of, read_d1_generation_bars_as_of,
};

use super::bars::{Admitted, BarStore, HeldBar, WeeklyLane, derived_fact};
use super::source::{at_market_scale, whole};
use super::{
    BootInputs, CoveredSession, IngestClock, MarketSource, RuntimeInput, SourceError,
    SourceProvenance, UniverseScope,
};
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

/// Lineage prefix of a collected session (`normalize/bars.py`
/// `COVERAGE_MARKER_PREFIX`).
const COVERAGE_PREFIX: &str = "coverage:";
/// Lineage prefix of a bar that is not a row (`BAR_STATUS_MARKER_PREFIX`).
const BAR_STATUS_PREFIX: &str = "bar-status:";
/// The coverage scope of a whole board.
const SCOPE_ALL: &str = "ALL";
/// The coverage scope of a listed set: `LISTED:<n>:<first 16 hex of sha256>`.
const SCOPE_LISTED: &str = "LISTED";
/// Hex digits of a listed scope's digest.
const LISTED_DIGEST_HEX: usize = 16;

// ── coverage ────────────────────────────────────────────────────────────────

/// What the daily generations read state about one instrument's session
/// (module doc, "Coverage"). Ordered by precedence: a lower one wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DayStatus {
    /// A row.
    Traded,
    /// A row the conversion refused (module doc, "A refused row"): the
    /// session is known to exist and not read. The reader's own status, not
    /// one a lineage states.
    Refused,
    /// Collected, requested, and it did not trade.
    NoTrade,
    /// Collected and not received: stated `MISSING`, or a collected session
    /// with neither a row nor a statement for the instrument.
    Missing,
    /// No source collected the session.
    Uncovered,
}

impl DayStatus {
    /// The contract code (`stock_provider::aggregate::BarStatus` for
    /// `TRADED`, `NO_TRADE` and `MISSING`).
    pub const fn code(self) -> &'static str {
        match self {
            DayStatus::Traded => "TRADED",
            DayStatus::Refused => "REFUSED",
            DayStatus::NoTrade => "NO_TRADE",
            DayStatus::Missing => "MISSING",
            DayStatus::Uncovered => "UNCOVERED",
        }
    }
}

/// The sessions daily generations collected, and what they state about the
/// instruments that are not rows (module doc, "Coverage").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DailyCoverage {
    /// Collected sessions → the `(source_id, scope)` that collected each.
    covered: BTreeMap<NaiveDate, BTreeSet<(String, String)>>,
    /// `(instrument, session)` → `NoTrade` or `Missing`; `NoTrade` wins.
    stated: BTreeMap<(String, NaiveDate), DayStatus>,
    /// Instrument → the sessions of its rows (never an empty set). One id per
    /// instrument, not per row: a backfill's coverage holds every row of its
    /// range.
    traded: BTreeMap<String, BTreeSet<NaiveDate>>,
    /// Instrument → the sessions of its rows the conversion refused (module
    /// doc, "A refused row"); never an empty set, never in `traded`.
    refused: BTreeMap<String, BTreeSet<NaiveDate>>,
}

impl DailyCoverage {
    /// The status of `instrument`'s session on `date`, by precedence (module
    /// doc, "Coverage").
    pub fn status(&self, instrument: &str, date: NaiveDate) -> DayStatus {
        if self.has_row(instrument, date) {
            return DayStatus::Traded;
        }
        if self
            .refused
            .get(instrument)
            .is_some_and(|dates| dates.contains(&date))
        {
            return DayStatus::Refused;
        }
        let key = (instrument.to_owned(), date);
        if let Some(status) = self.stated.get(&key) {
            return *status;
        }
        if self.covered.contains_key(&date) {
            DayStatus::Missing
        } else {
            DayStatus::Uncovered
        }
    }

    /// The sources that collected the session on `date`, `(source_id,
    /// scope)` each; empty when none did.
    pub fn sources(&self, date: NaiveDate) -> Vec<(&str, &str)> {
        self.covered.get(&date).map_or_else(Vec::new, |sources| {
            sources
                .iter()
                .map(|(source, scope)| (source.as_str(), scope.as_str()))
                .collect()
        })
    }

    /// The latest session of `instrument` that is `TRADED` or `NO_TRADE` —
    /// the session its capability is current as of.
    pub fn latest_covered(&self, instrument: &str) -> Option<NaiveDate> {
        let range =
            (instrument.to_owned(), NaiveDate::MIN)..=(instrument.to_owned(), NaiveDate::MAX);
        let traded = self
            .traded
            .get(instrument)
            .and_then(|dates| dates.last().copied());
        let stated = self
            .stated
            .range(range)
            .rev()
            .find(|(_, status)| **status == DayStatus::NoTrade)
            .map(|((_, date), _)| *date);
        traded.max(stated)
    }

    /// `instrument`'s collected sessions inside its lane — from its first row
    /// to its last — that are `MISSING` (module doc, "Holes").
    fn missing_in_lane(&self, instrument: &str) -> Vec<NaiveDate> {
        let Some((first, last)) = self
            .traded
            .get(instrument)
            .and_then(|dates| Some((*dates.first()?, *dates.last()?)))
        else {
            return Vec::new();
        };
        self.covered
            .range(first..=last)
            .map(|(date, _)| *date)
            .filter(|date| self.status(instrument, *date) == DayStatus::Missing)
            .collect()
    }

    /// Whether `instrument` has a row of `date`.
    fn has_row(&self, instrument: &str, date: NaiveDate) -> bool {
        self.traded
            .get(instrument)
            .is_some_and(|dates| dates.contains(&date))
    }

    /// Records a row of `instrument` on `date`.
    fn traded_on(&mut self, instrument: &str, date: NaiveDate) {
        match self.traded.get_mut(instrument) {
            Some(dates) => {
                dates.insert(date);
            }
            None => {
                self.traded
                    .insert(instrument.to_owned(), BTreeSet::from([date]));
            }
        }
    }

    /// Records a row of `instrument` on `date` the conversion refused: not a
    /// row of it any more (module doc, "A refused row").
    fn refused_on(&mut self, instrument: &str, date: NaiveDate) {
        if let Some(dates) = self.traded.get_mut(instrument) {
            dates.remove(&date);
            if dates.is_empty() {
                self.traded.remove(instrument);
            }
        }
        self.refused
            .entry(instrument.to_owned())
            .or_default()
            .insert(date);
    }

    /// The `(instrument, session)` pairs stated `NO_TRADE` that have no row,
    /// read or refused.
    fn no_trade(&self) -> impl Iterator<Item = (&str, NaiveDate)> {
        self.stated
            .iter()
            .filter(|((instrument, date), status)| {
                **status == DayStatus::NoTrade
                    && !self.has_row(instrument, *date)
                    && self.status(instrument, *date) != DayStatus::Refused
            })
            .map(|((instrument, date), _)| (instrument.as_str(), *date))
    }

    /// Adds what another generation states.
    fn merge(&mut self, other: DailyCoverage) {
        for (date, sources) in other.covered {
            self.covered.entry(date).or_default().extend(sources);
        }
        for (key, status) in other.stated {
            self.stated
                .entry(key)
                .and_modify(|held| *held = (*held).min(status))
                .or_insert(status);
        }
        for (instrument, dates) in other.traded {
            self.traded.entry(instrument).or_default().extend(dates);
        }
        for (instrument, dates) in other.refused {
            self.refused.entry(instrument).or_default().extend(dates);
        }
    }

    /// Reads a committed daily generation of the calendar's market for
    /// `universe`: its rows, and its lineage's coverage and bar-status entries
    /// (module doc, "Coverage"). `keep` selects the sessions read; an entry of
    /// another session is still parsed, so a malformed one is refused wherever
    /// it is. A row or a statement of an instrument outside `universe` is not
    /// read (module doc, "The universe"); every statement of one is counted
    /// in `left`, whatever its session — rows are counted by the reader that
    /// walks them.
    ///
    /// Refused ([`SourceError::Contract`]): an entry that does not parse,
    /// another timeframe than `D1`, a date outside the partition's
    /// `period=YYYY-MM` month, and a kept session the calendar does not open —
    /// whoever the entry names.
    fn of(
        partition: &str,
        committed: &CommittedBars,
        calendar: &dyn MarketCalendar,
        universe: &BTreeSet<String>,
        keep: impl Fn(NaiveDate) -> bool,
        left: &mut LeftOut,
    ) -> Result<DailyCoverage, SourceError> {
        let market = calendar.market();
        let month = partition
            .split('/')
            .find_map(|segment| segment.strip_prefix("period="))
            .map(str::to_owned);
        let mut coverage = DailyCoverage::default();
        for row in &committed.rows {
            if !universe.contains(&row.instrument_id) {
                continue;
            }
            let date = local_datetime(row.ts_ns, market_tz(market)).date_naive();
            if keep(date) {
                coverage.traded_on(&row.instrument_id, date);
            }
        }
        for entry in &committed.source_revisions {
            let malformed = |why: &str| {
                SourceError::Contract(format!(
                    "{partition:?} generation {} lineage entry {entry:?}: {why}",
                    committed.generation
                ))
            };
            let (body, is_coverage) = if let Some(body) = entry.strip_prefix(COVERAGE_PREFIX) {
                (body, true)
            } else if let Some(body) = entry.strip_prefix(BAR_STATUS_PREFIX) {
                (body, false)
            } else {
                continue;
            };
            let parts: Vec<&str> = body.splitn(4, ':').collect();
            let [timeframe, day, third, fourth] = parts.as_slice() else {
                return Err(malformed("not four fields"));
            };
            if *timeframe != Timeframe::D1.code() {
                return Err(malformed("a daily generation states D1 sessions only"));
            }
            let date = NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .ok()
                .filter(|date| date.format("%Y-%m-%d").to_string() == *day)
                .ok_or_else(|| malformed("the date is not YYYY-MM-DD"))?;
            if let Some(month) = &month
                && date.format("%Y-%m").to_string() != *month
            {
                return Err(malformed("the date is outside the partition's month"));
            }
            let status = if is_coverage {
                if !is_token(third) {
                    return Err(malformed("no source id"));
                }
                if !is_scope(fourth) {
                    return Err(malformed("the scope is neither ALL nor LISTED:<n>:<sha16>"));
                }
                None
            } else {
                if !is_token(fourth) {
                    return Err(malformed("no instrument id"));
                }
                match *third {
                    "NO_TRADE" => Some(DayStatus::NoTrade),
                    "MISSING" => Some(DayStatus::Missing),
                    _ => return Err(malformed("the status is neither NO_TRADE nor MISSING")),
                }
            };
            // A statement about an instrument outside the universe is the
            // generation's, whatever its session: counted like its rows.
            let outside = status.is_some() && !universe.contains(*fourth);
            if outside {
                left.statement(fourth);
            }
            if !keep(date) {
                continue;
            }
            if !matches!(session_interval(Timeframe::D1, calendar, date), Ok(Some(_))) {
                return Err(malformed("the date is not a session on the calendar"));
            }
            match status {
                None => {
                    coverage
                        .covered
                        .entry(date)
                        .or_default()
                        .insert(((*third).to_owned(), (*fourth).to_owned()));
                }
                Some(_) if outside => {}
                Some(status) => {
                    coverage
                        .stated
                        .entry(((*fourth).to_owned(), date))
                        .and_modify(|held| *held = (*held).min(status))
                        .or_insert(status);
                }
            }
        }
        Ok(coverage)
    }
}

/// A non-empty field without whitespace.
fn is_token(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_whitespace)
}

/// `ALL`, or `LISTED:<n>:<16 lowercase hex>`.
fn is_scope(scope: &str) -> bool {
    if scope == SCOPE_ALL {
        return true;
    }
    let parts: Vec<&str> = scope.split(':').collect();
    matches!(
        parts.as_slice(),
        [listed, count, digest]
            if *listed == SCOPE_LISTED
                && !count.is_empty()
                && count.bytes().all(|byte| byte.is_ascii_digit())
                && digest.len() == LISTED_DIGEST_HEX
                && digest.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    )
}

/// What a reader of a universe left out of one generation (module doc, "The
/// universe").
#[derive(Debug, Default)]
struct LeftOut {
    rows: usize,
    statements: usize,
    instruments: BTreeSet<String>,
}

impl LeftOut {
    fn row(&mut self, instrument: &str) {
        self.rows += 1;
        self.name(instrument);
    }

    fn statement(&mut self, instrument: &str) {
        self.statements += 1;
        self.name(instrument);
    }

    fn name(&mut self, instrument: &str) {
        if !self.instruments.contains(instrument) {
            self.instruments.insert(instrument.to_owned());
        }
    }

    /// Adds another stretch's rows and names (`MonthWalk`).
    fn absorb(&mut self, other: LeftOut) {
        self.rows += other.rows;
        self.statements += other.statements;
        self.instruments.extend(other.instruments);
    }

    /// The provenance's account of it, for `universe`.
    fn scope(&self, universe: &BTreeSet<String>) -> UniverseScope {
        UniverseScope {
            universe_sha256: universe_sha256(universe),
            instruments: universe.len(),
            outside_rows: self.rows,
            outside_statements: self.statements,
            outside_instruments: self.instruments.len(),
        }
    }
}

/// sha256 of `universe`'s ids, sorted (a `BTreeSet`'s order), one per line.
fn universe_sha256(universe: &BTreeSet<String>) -> String {
    let mut text = String::with_capacity(universe.iter().map(|id| id.len() + 1).sum());
    for id in universe {
        text.push_str(id);
        text.push('\n');
    }
    digest(text.as_bytes())
}

/// A universe is at least one instrument, none blank.
fn check_universe(universe: &BTreeSet<String>, reader: &str) -> Result<(), SourceError> {
    if universe.is_empty() || universe.iter().any(|id| id.trim().is_empty()) {
        return Err(SourceError::Contract(format!(
            "a {reader} names at least one instrument, none blank"
        )));
    }
    Ok(())
}

/// The sessions `coverage` states `NO_TRADE` without a row, as common truth
/// takes them (module doc, "Coverage"): completed at the session's end on the
/// calendar, stated at the generation's commit instant. A statement committed
/// before its session completed is refused ([`SourceError::Contract`]).
fn covered_sessions(
    partition: &str,
    coverage: &DailyCoverage,
    committed: &CommittedBars,
    calendar: &dyn MarketCalendar,
) -> Result<Vec<CoveredSession>, SourceError> {
    let mut sessions = Vec::new();
    for (instrument, date) in coverage.no_trade() {
        let Ok(Some(day)) = session_interval(Timeframe::D1, calendar, date) else {
            return Err(SourceError::Contract(format!(
                "{partition:?}: {instrument} NO_TRADE on {date}, which is not a session"
            )));
        };
        if committed.committed_at_ns < day.end_ns {
            return Err(SourceError::Contract(format!(
                "{partition:?} generation {} states {instrument} NO_TRADE on {date} before \
                 that session completed",
                committed.generation
            )));
        }
        sessions.push(CoveredSession {
            instrument: instrument.to_owned(),
            occurred_at_ns: day.end_ns,
            available_at_ns: committed.committed_at_ns,
            ingested_at_ns: committed.committed_at_ns,
        });
    }
    Ok(sessions)
}

// ── one row ─────────────────────────────────────────────────────────────────

/// How a daily row's label stands to its session's regular open on the
/// calendar (module doc, "The session, not the label").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DailyLabel {
    /// Labelled at the calendar's regular open of its session.
    AtOpen,
    /// Labelled at another instant of its session date; `open_ns` is the
    /// calendar's regular open of that session.
    OffOpen {
        /// The calendar's regular open of the row's session.
        open_ns: i64,
    },
}

/// Rows read whose label is not their session's regular open on the calendar
/// (module doc, "The session, not the label") — a diagnostic: every one of
/// them was read as the fact of its session date.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OffOpenLabels {
    /// Such rows.
    pub rows: usize,
    /// Session date → such rows of it.
    pub by_day: BTreeMap<NaiveDate, usize>,
}

impl OffOpenLabels {
    /// No row was off the open.
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Counts one row of `date` when `label` is off the open.
    pub fn note(&mut self, date: NaiveDate, label: DailyLabel) {
        if let DailyLabel::OffOpen { .. } = label {
            self.rows += 1;
            *self.by_day.entry(date).or_insert(0) += 1;
        }
    }

    /// Adds another read's count.
    pub fn absorb(&mut self, other: &OffOpenLabels) {
        self.rows += other.rows;
        for (day, n) in &other.by_day {
            *self.by_day.entry(*day).or_insert(0) += n;
        }
    }

    /// One line: the count and the sessions, `YYYY-MM-DD=n` each.
    pub fn summary(&self) -> String {
        let days: Vec<String> = self
            .by_day
            .iter()
            .map(|(day, n)| format!("{day}={n}"))
            .collect();
        format!(
            "{} D1 row(s) labelled off the calendar's regular open, read by their session date \
             ({} session(s): {})",
            self.rows,
            self.by_day.len(),
            days.join(", ")
        )
    }
}

/// A row of an instrument's daily series the conversion refused (module doc,
/// "A refused row").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedRow {
    /// The row's instrument.
    pub instrument: String,
    /// Its session: the market-local date of its label.
    pub session: NaiveDate,
    /// Its label.
    pub ts_ns: i64,
    /// Its revision.
    pub revision: u32,
    /// Why the conversion refused it.
    pub reason: String,
}

impl RefusedRow {
    /// The refusal of `row` (of `market`) for `error`.
    fn of(row: &BarRow, market: MarketId, error: &SourceError) -> RefusedRow {
        RefusedRow {
            instrument: row.instrument_id.clone(),
            session: local_datetime(row.ts_ns, market_tz(market)).date_naive(),
            ts_ns: row.ts_ns,
            revision: row.revision,
            reason: error.to_string(),
        }
    }

    /// One line of `rows`: the count, then `instrument session (why)` each.
    pub fn summary(rows: &[RefusedRow]) -> String {
        let each: Vec<String> = rows
            .iter()
            .map(|row| format!("{} {} ({})", row.instrument, row.session, row.reason))
            .collect();
        format!(
            "{} D1 row(s) refused, each instrument NOT_READY for the windows that reach its \
             session: {}",
            rows.len(),
            each.join("; ")
        )
    }

    /// States each of `rows` refused to `bars` (`bars.rs`, "Refused
    /// sessions"); how many were new to it.
    pub fn refuse_in(rows: &[RefusedRow], market: MarketId, bars: &mut BarStore) -> usize {
        rows.iter()
            .filter(|row| {
                bars.refuse_session(
                    &row.instrument,
                    market,
                    row.session,
                    row.revision,
                    &row.reason,
                )
            })
            .count()
    }
}

/// Of one read's `refused` rows, those no converting row of the same
/// instrument and session supersedes — `converted` holds, per instrument and
/// session, the newest revision that converted (module doc, "A refused
/// row").
fn unsuperseded(
    refused: Vec<RefusedRow>,
    converted: &BTreeMap<(String, NaiveDate), u32>,
) -> Vec<RefusedRow> {
    refused
        .into_iter()
        .filter(|row| {
            converted
                .get(&(row.instrument.clone(), row.session))
                .is_none_or(|revision| *revision < row.revision)
        })
        .collect()
}

/// Notes that `row` (of `market`) converted at its revision.
fn converted_at(
    converted: &mut BTreeMap<(String, NaiveDate), u32>,
    row: &BarRow,
    market: MarketId,
) {
    let key = (
        row.instrument_id.clone(),
        local_datetime(row.ts_ns, market_tz(market)).date_naive(),
    );
    let revision = converted.entry(key).or_insert(row.revision);
    *revision = (*revision).max(row.revision);
}

/// The session of `row` when it is a provisional statement of its bar (module
/// doc, "A provisional row"): withheld by every reader of the daily lane.
/// `None` for a final row, and for one whose session the calendar cannot
/// place — the conversion refuses that one with its own reason.
pub(crate) fn provisional_session(
    row: &BarRow,
    calendar: &dyn MarketCalendar,
) -> Option<NaiveDate> {
    if row.quality != Quality::Degraded.code() {
        return None;
    }
    let market = MarketId::from_code(&row.market).ok()?;
    let date = local_datetime(row.ts_ns, market_tz(market)).date_naive();
    let day = session_interval(Timeframe::D1, calendar, date).ok()??;
    stock_data::volume_basis::daily_provisional(
        &row.source_id,
        market,
        Quality::Degraded,
        row.pit_available_at_ns,
        day.end_ns,
    )
    .then_some(date)
}

/// The source of each bar's revisions in one generation read — `(instrument_id,
/// ts_ns)` → `(revision, source_id)` — for the quality of a revision that
/// follows another (SB-9, [`stock_data::volume_basis::daily_price_quality`]): a
/// raw print over a migrated provider row is the print's first statement of
/// the bar, one over its own source's row may be a rounded restatement. Built
/// once per generation, linear in the rows it holds.
struct PreviousSources<'a> {
    chains: HashMap<(&'a str, i64), Vec<(u32, &'a str)>>,
}

impl<'a> PreviousSources<'a> {
    /// The chains of `rows` whose instrument `wanted` admits.
    fn of(rows: &'a [BarRow], wanted: impl Fn(&str) -> bool) -> PreviousSources<'a> {
        let mut chains: HashMap<(&'a str, i64), Vec<(u32, &'a str)>> = HashMap::new();
        for row in rows {
            if wanted(&row.instrument_id) {
                chains
                    .entry((row.instrument_id.as_str(), row.ts_ns))
                    .or_default()
                    .push((row.revision, row.source_id.as_str()));
            }
        }
        PreviousSources { chains }
    }

    /// The source of the revision just below `row`'s in its bar, when the
    /// generation holds one.
    fn of_row(&self, row: &BarRow) -> Option<&'a str> {
        self.chains
            .get(&(row.instrument_id.as_str(), row.ts_ns))?
            .iter()
            .filter(|(revision, _)| *revision < row.revision)
            .max_by_key(|(revision, _)| *revision)
            .map(|(_, source)| *source)
    }
}

/// The daily fact of one committed `D1` row (module doc, "A lake row as a
/// daily fact"), on `route` under `provider`, received at `ingested_at_ns` —
/// [`daily_fact_labelled`] without the label.
pub fn daily_fact(
    row: &BarRow,
    calendar: &dyn MarketCalendar,
    route: &str,
    provider: ProviderId,
    ingested_at_ns: i64,
) -> Result<NormalizedFact, SourceError> {
    daily_fact_labelled(row, calendar, route, provider, ingested_at_ns).map(|(fact, _)| fact)
}

/// The daily fact of one committed `D1` row (module doc, "A lake row as a
/// daily fact"), on `route` under `provider`, received at `ingested_at_ns`,
/// and how its label stands to the calendar's regular open of its session.
///
/// `calendar` is the row's market's — the boot calendar. The row is the fact
/// of the session its market-local date names (module doc, "The session, not
/// the label"): its label's time of day is reported ([`DailyLabel`]), not
/// judged. Refused ([`SourceError::Row`]): a market code the calendar is not
/// for, a day the calendar does not know, a closed day, a quality or market
/// code outside the contract, a price scale finer than the market's and the
/// lake's finest, and a result that breaks the PIT-4 order (a bar received
/// before its session completed).
/// Prices and turnover are the row's at the market's one price scale
/// (`source.rs`, "One price scale per market"). The bar's previous revision is
/// not known here, so a later `tiingo_eod` revision keeps its label (SB-9 — the
/// generation readers know it and convert through `daily_fact_following`).
pub fn daily_fact_labelled(
    row: &BarRow,
    calendar: &dyn MarketCalendar,
    route: &str,
    provider: ProviderId,
    ingested_at_ns: i64,
) -> Result<(NormalizedFact, DailyLabel), SourceError> {
    daily_fact_following(row, None, calendar, route, provider, ingested_at_ns)
}

/// [`daily_fact_labelled`] of a row whose bar's previous revision in the
/// generation read came from `superseded_source` (`None` = none known) — the
/// quality of a later `tiingo_eod` revision depends on it (SB-9,
/// [`stock_data::volume_basis::daily_price_quality`]). The readers that hold a
/// whole generation pass it ([`PreviousSources`]).
fn daily_fact_following(
    row: &BarRow,
    superseded_source: Option<&str>,
    calendar: &dyn MarketCalendar,
    route: &str,
    provider: ProviderId,
    ingested_at_ns: i64,
) -> Result<(NormalizedFact, DailyLabel), SourceError> {
    let mut scaled = row.clone();
    at_market_scale(&mut scaled)?;
    let row = &scaled;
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
    // The session is the row's date; its label's time of day is reported.
    let label = if day.start_ns == row.ts_ns {
        DailyLabel::AtOpen
    } else {
        DailyLabel::OffOpen {
            open_ns: day.start_ns,
        }
    };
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
        // A row `DEGRADED` only for its absent traded value is healthy for the prices and
        // volume it states (`stock_data::volume_basis::daily_price_quality`, F2 · SB-9); its
        // traded value stays absent.
        quality: stock_data::volume_basis::daily_price_quality(
            &row.source_id,
            row.revision,
            Quality::from_code(&row.quality)
                .map_err(|error| SourceError::Row(format!("{}: {error}", at())))?,
            row.turnover,
            superseded_source,
        ),
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    };
    fact.validate(ingested_at_ns)
        .map_err(|error| SourceError::Row(format!("{}: {error}", at())))?;
    Ok((fact, label))
}

/// Where a reader of a few instruments' daily history
/// ([`LakeDailyBackfill::reading_only_its_instruments`]) takes a month it would
/// otherwise read (`stock_stream::pipeline::read_committed_bars_of`): the desk's
/// month index, which holds every `D1` month decoded once per committed
/// generation (`surface_http::analysis::chart::D1Index`). Set only by the desk
/// ([`LakeDailyBackfill::reading_months_from`]); a boot backfill reads the lake.
pub trait CommittedMonths: Send + Sync {
    /// Exactly what `read_committed_bars_of(root, partition, instruments)`
    /// gives now — the same generation, rows (every revision, in the read's
    /// order), sessions report, provenance and quarantines — or `None`, and the
    /// month is read.
    fn committed_of(
        &self,
        root: &Path,
        partition: &str,
        instruments: &BTreeSet<String>,
    ) -> Option<CommittedBars>;
}

/// Opens the committed generation of a daily partition and checks what the
/// ingest clock needs of it — [`LakeReplaySource`](super::LakeReplaySource)'s
/// rules, on a `tf=D1` partition of the calendar's market. `months` answers a
/// read of `only` instead of the lake when it can ([`CommittedMonths`]).
fn committed(
    root: &Path,
    partition: &str,
    market: MarketId,
    ingest: IngestClock,
    only: Option<&BTreeSet<String>>,
    months: Option<&dyn CommittedMonths>,
) -> Result<CommittedBars, SourceError> {
    let segments: Vec<&str> = partition.split('/').collect();
    let market_segment = format!("market={}", market.code());
    if !segments.contains(&DAILY_SEGMENT) || !segments.contains(&market_segment.as_str()) {
        return Err(SourceError::Contract(format!(
            "{partition:?} is not a {market_segment}/{DAILY_SEGMENT} partition"
        )));
    }
    let read = match only {
        Some(instruments) => {
            match months.and_then(|months| months.committed_of(root, partition, instruments)) {
                Some(held) => Ok(Some(held)),
                None => read_committed_bars_of(root, partition, instruments),
            }
        }
        None => read_committed_bars(root, partition),
    };
    let committed = read?.ok_or_else(|| {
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
    universe: UniverseScope,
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
        universe: Some(universe),
    }
}

// ── the replay source ────────────────────────────────────────────────────────

/// Replays one committed generation of a daily `bars` partition into
/// `OHLCV.D1` facts (module doc), for the universe it is opened with (module
/// doc, "The universe").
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
    coverage: DailyCoverage,
    covered: Vec<CoveredSession>,
    off_open: OffOpenLabels,
    sessions: SessionReport,
    refused: Vec<RefusedRow>,
    provisional: Vec<(String, NaiveDate)>,
}

impl LakeDailySource {
    /// Opens the committed generation of the daily `partition` (below the
    /// `bars` dataset of the lake `root`) of `calendar`'s market for
    /// `universe`, attributing its facts to `route` and `provider` — which the
    /// composition checks against its own registry when they are applied.
    ///
    /// Only `universe`'s rows become facts, and only its instruments'
    /// statements become coverage and covered sessions; what the generation holds of
    /// other instruments is counted in the provenance's [`UniverseScope`]
    /// (module doc, "The universe"). An empty universe, or a blank id in it,
    /// is refused.
    ///
    /// A universe row the conversion refuses is no fact and no coverage
    /// (module doc, "A refused row"): it is [`LakeDailySource::refused`], and
    /// every other row is read.
    pub fn open(
        root: &Path,
        partition: &str,
        route: &str,
        provider: ProviderId,
        ingest: IngestClock,
        calendar: &dyn MarketCalendar,
        universe: &BTreeSet<String>,
    ) -> Result<Self, SourceError> {
        check_universe(universe, "daily source")?;
        let committed = committed(root, partition, calendar.market(), ingest, None, None)?;
        whole(partition, &committed)?;
        let mut left = LeftOut::default();
        let mut coverage = DailyCoverage::of(
            partition,
            &committed,
            calendar,
            universe,
            |_| true,
            &mut left,
        )?;
        let mut ordered: Vec<(i64, u64, String, NormalizedFact)> =
            Vec::with_capacity(committed.rows.len().min(universe.len().saturating_mul(31)));
        let mut off_open = OffOpenLabels::default();
        let mut refused = Vec::new();
        let mut provisional = Vec::new();
        let mut converted = BTreeMap::new();
        let zone = market_tz(calendar.market());
        let previous =
            PreviousSources::of(&committed.rows, |instrument| universe.contains(instrument));
        for (index, row) in committed.rows.iter().enumerate() {
            if !universe.contains(&row.instrument_id) {
                left.row(&row.instrument_id);
                continue;
            }
            // Not the session's bar yet (module doc, "A provisional row").
            if let Some(session) = provisional_session(row, calendar) {
                provisional.push((row.instrument_id.clone(), session));
                continue;
            }
            let ingested_at_ns = ingest_of(row, &committed, ingest)?;
            let (fact, label) = match daily_fact_following(
                row,
                previous.of_row(row),
                calendar,
                route,
                provider.clone(),
                ingested_at_ns,
            ) {
                Ok(fact) => fact,
                Err(error) => {
                    // That instrument's session, not the generation
                    // (module doc, "A refused row").
                    refused.push(RefusedRow::of(row, calendar.market(), &error));
                    continue;
                }
            };
            converted_at(&mut converted, row, calendar.market());
            off_open.note(local_datetime(row.ts_ns, zone).date_naive(), label);
            let source_seq = u64::try_from(index)
                .map_err(|_| SourceError::Contract("generation row index overflows".into()))?;
            let stable_id = format!("{}|{}|{}", row.instrument_id, row.ts_ns, row.revision);
            ordered.push((fact.available_at_ns, source_seq, stable_id, fact));
        }
        ordered.sort_by(|left, right| (left.0, left.1, &left.2).cmp(&(right.0, right.1, &right.2)));
        let refused = unsuperseded(refused, &converted);
        for row in &refused {
            coverage.refused_on(&row.instrument, row.session);
        }
        // After the rows: a session whose row was refused is not covered.
        let covered = covered_sessions(partition, &coverage, &committed, calendar)?;
        Ok(Self {
            provenance: provenance_of(
                partition,
                &committed,
                ingest,
                route,
                &provider,
                ordered.len(),
                left.scope(universe),
            ),
            pending: ordered.into_iter().map(|(_, _, _, fact)| fact).collect(),
            coverage,
            covered,
            off_open,
            sessions: committed.sessions,
            refused,
            provisional,
        })
    }

    /// The universe's rows withheld as provisional statements of their
    /// session's bar, `(instrument, session)` in the generation's row order
    /// (module doc, "A provisional row"): no fact of them is emitted.
    pub fn provisional(&self) -> &[(String, NaiveDate)] {
        &self.provisional
    }

    /// The universe's rows the conversion refused, in the generation's row
    /// order (module doc, "A refused row"): no fact of them is emitted, and
    /// whoever applies this source states each refused to the bar store it
    /// feeds ([`RefusedRow::refuse_in`]).
    pub fn refused(&self) -> &[RefusedRow] {
        &self.refused
    }

    /// Facts not yet emitted.
    pub fn remaining(&self) -> usize {
        self.pending.len()
    }

    /// What the generation states per instrument and session (module doc,
    /// "Coverage").
    pub const fn coverage(&self) -> &DailyCoverage {
        &self.coverage
    }

    /// The sessions the generation states `NO_TRADE` without a row, for
    /// `RuntimeComposition::cover` on this source's route (module doc,
    /// "Coverage").
    pub fn covered_sessions(&self) -> &[CoveredSession] {
        &self.covered
    }

    /// The universe's rows labelled off the calendar's regular open of their
    /// session — each read by its session date (module doc, "The session,
    /// not the label").
    pub const fn off_open_labels(&self) -> &OffOpenLabels {
        &self.off_open
    }

    /// What the one-bar-per-session rule (`stock_lake::d1_session`) dropped
    /// from the generation when it was read — of every instrument, the
    /// universe's or not.
    pub const fn sessions(&self) -> &SessionReport {
        &self.sessions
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

/// One month of a commit-clock history whose `CURRENT` was committed after
/// the instant a backfill read as of ([`LakeDailyBackfill::read_as_of_generations`],
/// the readiness probe): the generation read instead, or why none could be.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AsOfRead {
    /// The market's code.
    pub market: String,
    /// The month's daily partition.
    pub partition: String,
    /// The generation `CURRENT` names, and its commit instant.
    pub current_generation: u64,
    /// `CURRENT`'s commit instant, unix ns — after the instant read as of.
    pub current_committed_at_ns: i64,
    /// The newest generation committed by the instant, read in its place;
    /// `None` when the month could not be read as of the instant.
    pub read_generation: Option<u64>,
    /// That generation's commit instant.
    pub read_committed_at_ns: Option<i64>,
    /// Why the month could not be read as of the instant — its rows are then
    /// not measured, never read as missing.
    pub not_measured: Option<String>,
}

/// Where a backfill reading as of its instant records each month it did not
/// read at `CURRENT` (shared with the caller, which reads it after the boot).
pub type AsOfReads = Arc<Mutex<Vec<AsOfRead>>>;

/// What one [`LakeDailyBackfill::backfill`] did to the bar store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackfillReport {
    /// The history was taken at the restart's own instant, not at the one it
    /// was asked for ([`LakeDailyBackfill::backfill_as_of`], "A restated
    /// history"): under [`IngestClock::GenerationCommit`] a generation of the
    /// range was committed after that instant. Always `false` for
    /// [`LakeDailyBackfill::backfill`].
    pub restated: bool,
    /// Daily bars the store took (a new interval, or a higher revision).
    pub daily: usize,
    /// Weekly bars the store took, rolled up from those daily bars. Zero when
    /// the store keeps no `W1` lane (no capacity: nothing reads weeks).
    pub weekly: usize,
    /// Rows of the range not yet knowable at the backfill's instant — later
    /// than it by their ingest clock. They are the live source's to deliver.
    pub deferred: usize,
    /// The generations read, one per month of the range, in month order —
    /// each with what of it lay outside the history's instruments (module
    /// doc, "The universe").
    pub partitions: Vec<SourceProvenance>,
    /// What they state about each session of the range (module doc,
    /// "Coverage"), for the history's instruments.
    pub coverage: DailyCoverage,
    /// The range's rows of the history's instruments labelled off the
    /// calendar's regular open of their session — each read by its session
    /// date (module doc, "The session, not the label"), deferred ones
    /// included.
    pub off_open: OffOpenLabels,
    /// What the one-bar-per-session rule (`stock_lake::d1_session`) dropped
    /// from the generations read, every instrument's, all months absorbed.
    pub sessions: SessionReport,
    /// The range's rows of the history's instruments, knowable at the
    /// backfill's instant, that the conversion refused (module doc, "A
    /// refused row") — each stated refused to the store
    /// ([`BarStore::refuse_session`]), in month then row order.
    pub refused: Vec<RefusedRow>,
    /// The range's rows of the history's instruments withheld as provisional
    /// statements of their session's bar (module doc, "A provisional row"),
    /// by session: never admitted.
    pub provisional: BTreeMap<NaiveDate, usize>,
    /// Rows of a cut lane before its `valid_from` (`stock_lake::lane_cuts`, DAT-30): another
    /// security's bars under the ticker — not in the holder's history, never admitted.
    pub lane_cut_rows: usize,
    /// Hole sessions noted (module doc, "Holes").
    pub holes_noted: usize,
    /// Lanes cut at a hole run longer than the gap rule (module doc, "Holes").
    pub runs_cut: usize,
    /// The months read as of the instant rather than at `CURRENT`, or not
    /// measurable there ([`LakeDailyBackfill::read_as_of_generations`]);
    /// empty unless that mode is on.
    pub as_of: Vec<AsOfRead>,
}

/// Why a collected session with no row is a hole (module doc, "Holes").
pub const MISSING_SESSION: &str = "MISSING: 수집된 세션에 행·NO_TRADE 없음";
/// Why a rule 7 session is a hole.
pub const SUPERSEDED_GAP: &str =
    "D1_SUPERSEDED_GAP: 정정된 레인에 lineage 가 MISSING 으로 적은 이관 행만 남음";

/// Days since 1970-01-01 → the date; `None` out of range.
fn epoch_day(day: i64) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(1970, 1, 1)?.checked_add_signed(chrono::Duration::days(day))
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
    /// Read a commit-clock month as of the backfill's instant
    /// ([`LakeDailyBackfill::read_as_of_generations`]); `None` = at `CURRENT`.
    as_of: Option<AsOfReads>,
    /// Decode only the history's instruments' rows of each month
    /// ([`LakeDailyBackfill::reading_only_its_instruments`]).
    only_its_instruments: bool,
    /// Where such a reader takes a month from first
    /// ([`LakeDailyBackfill::reading_months_from`]).
    months: Option<Arc<dyn CommittedMonths>>,
    /// Each month's rows walked in exactly this many stretches
    /// ([`LakeDailyBackfill::walking_rows_on`]); `None` = by the month's size.
    walk_threads: Option<usize>,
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
        let calendar = boot.calendar_handle(history.market);
        Self::with_calendar(calendar, history)
    }

    /// [`LakeDailyBackfill::new`] judged against `calendar` — for a reader
    /// with no boot artifact that reads the market on its rule calendar (the
    /// US universe producer, `crate::us_universe`, on the NYSE rule the
    /// deployment's US calendar is). The same refusals, and a calendar of
    /// another market is refused too.
    pub fn with_calendar(
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
        history: DailyHistory,
    ) -> Result<Self, SourceError> {
        if history.from > history.to {
            return Err(SourceError::Contract(format!(
                "the backfill range {}..={} is inverted",
                history.from, history.to
            )));
        }
        check_universe(&history.instruments, "backfill")?;
        if history.route.trim().is_empty() {
            return Err(SourceError::Contract("a backfill names its route".into()));
        }
        if calendar.market() != history.market {
            return Err(SourceError::Contract(format!(
                "a {} backfill reads a {} calendar",
                history.market,
                calendar.market()
            )));
        }
        Ok(Self {
            history,
            calendar,
            as_of: None,
            only_its_instruments: false,
            months: None,
            walk_threads: None,
        })
    }

    /// A backfill that walks each month's rows in exactly `threads` stretches, each on a thread
    /// of its own, whatever the month's size — what a test holds against one stretch (DESK-1101
    /// P3-4). A deployment never sets it: a month of at least `ROWS_WALKED_AT_ONCE` rows is
    /// walked on up to `WALK_THREADS` threads, a smaller one on the calling thread.
    #[must_use]
    pub fn walking_rows_on(mut self, threads: usize) -> Self {
        self.walk_threads = Some(threads);
        self
    }

    /// A backfill that decodes only its instruments' rows of each month
    /// (`stock_stream::pipeline::read_committed_bars_of`) — for a reader of a few instruments
    /// (the desk's per-symbol history, `ShadowConfig::daily_history_reader`). The instruments'
    /// bars are the ones the whole read admits; the report's counts of rows left out and of the
    /// `D1` rule cover the kept rows only. A boot's backfill reads every row, as before.
    #[must_use]
    pub fn reading_only_its_instruments(mut self) -> Self {
        self.only_its_instruments = true;
        self
    }

    /// A backfill reading only its instruments that takes each month from
    /// `months` when it answers ([`CommittedMonths`]: exactly the rows the read
    /// gives) and reads the lake otherwise — the desk's per-symbol history over
    /// its month index (2026-10-30: `symbol_plan.read` `bars` 3.2–4.8 s for each
    /// new symbol, every whole-market month of 26 read to keep one instrument).
    /// A boot's backfill never sets it.
    #[must_use]
    pub fn reading_months_from(mut self, months: Arc<dyn CommittedMonths>) -> Self {
        self.months = Some(months);
        self
    }

    /// The readiness probe's history (`readiness_probe.rs`): under
    /// [`IngestClock::GenerationCommit`] a month whose `CURRENT` was committed
    /// after the backfill's instant is read at the newest generation committed
    /// by that instant — the month as it stood then — instead of reading as
    /// nothing knowable (every row of a generation is received at its commit,
    /// module doc "A restated history"). A month with no such generation on
    /// disk any more — collected, its files gone, or a missing manifest
    /// between it and `CURRENT` that leaves the newest one unprovable — is
    /// not read and is recorded as not measured, with the reason. Each such
    /// month is recorded in `reads`. A live boot and a restart never set this:
    /// their semantics are unchanged.
    pub fn read_as_of_generations(&mut self, reads: AsOfReads) {
        self.as_of = Some(reads);
    }

    /// The newest generation of `partition` committed by `until_ns`, read as
    /// of that instant — or why there is none to read
    /// ([`LakeDailyBackfill::read_as_of_generations`]).
    fn generation_as_of(
        &self,
        partition: &str,
        current: &CommittedBars,
        until_ns: i64,
    ) -> Result<Result<CommittedBars, String>, SourceError> {
        let root = &self.history.root;
        let mut gap: Option<u64> = None;
        let mut generation = current.generation;
        while generation > 1 {
            generation -= 1;
            let manifest = match stock_lake::reader::read_manifest_at(
                root,
                BARS_DATASET,
                partition,
                generation,
            ) {
                Ok(manifest) => manifest,
                Err(stock_lake::LakeError::ManifestMissing { .. }) => {
                    gap.get_or_insert(generation);
                    continue;
                }
                Err(error) => {
                    return Err(SourceError::Contract(format!(
                        "{partition:?} generation {generation}: {error}"
                    )));
                }
            };
            if manifest.committed_at_ns() > until_ns {
                continue;
            }
            if let Some(missing) = gap {
                return Ok(Err(format!(
                    "generation {missing} is gone, so generation {generation} cannot be shown to be the newest committed by the instant"
                )));
            }
            let read = read_d1_generation_bars_as_of(
                root,
                partition,
                generation,
                u64::MAX,
                Some(until_ns),
            )?;
            return Ok(match read {
                Some(bars) if bars.quarantined.is_empty() => Ok(bars),
                Some(bars) => Err(format!(
                    "generation {generation}, the newest committed by the instant, did not verify: {}",
                    bars.quarantined.join("; ")
                )),
                None => Err(format!(
                    "generation {generation}'s manifest went away during the read"
                )),
            });
        }
        Ok(Err(format!(
            "no generation committed by the instant is on disk (CURRENT {} was committed at {}; every earlier one {})",
            current.generation,
            current.committed_at_ns,
            if gap.is_some() {
                "that is still listed was committed after it, the rest collected"
            } else {
                "was committed after it"
            }
        )))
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
    /// Every row of the range becomes a daily fact first (module doc). A row
    /// the conversion refuses — one the calendar cannot place, a scale finer
    /// than the market's — is contained to its instrument and session (module
    /// doc, "A refused row": [`BackfillReport::refused`], and the store reads
    /// that instrument's lanes only after it); a row outside its partition's
    /// month refuses the backfill. A bar the store refuses refuses it too
    /// (a duplicate or a superseded revision is not a refusal), as does a week
    /// the lane refuses: the store's warmup is only worth what it holds.
    ///
    /// The range is read and admitted a month at a time (`HistoryAdmission`,
    /// "Memory"): a refusal leaves the months before it in the store — the
    /// boot that asked for the warmup refuses with it (`runner.rs`), as it
    /// does when a later market's backfill refuses after an earlier one's.
    pub fn backfill(
        &self,
        bars: &mut BarStore,
        until_ns: i64,
    ) -> Result<BackfillReport, SourceError> {
        self.backfill_as_of(bars, until_ns, until_ns)
    }

    /// A restart's [`LakeDailyBackfill::backfill`]: the history knowable at
    /// `until_ns` — what the journal's runner held — unless the lake restated
    /// it since, then the history knowable at `now_ns`, the restart's own
    /// instant ([`BackfillReport::restated`]).
    ///
    /// # A restated history
    ///
    /// Under [`IngestClock::GenerationCommit`] a row is knowable from the
    /// commit of the generation it is read from — the only instant a `bars.v1`
    /// generation records. A generation is a snapshot: every commit of a month
    /// restates the rows of every earlier one — the daily ingest writes the
    /// whole month each trading day, a history backfill rewrites whole months
    /// — so once a generation of the range was committed after `until_ns`,
    /// the lake no longer says which of its rows were knowable at `until_ns`:
    /// all of them read as received at the new commit. Taken at `until_ns`,
    /// the month would hold nothing — neither the rows the journal's runner
    /// held (stated again) nor the ones it did not — and no live source
    /// delivers a month's history again (2026-09-28: a restart after the
    /// 02:10 rewrite of every US month held no US daily bar). So the history
    /// is then taken at `now_ns`, as a first boot takes it, the row clocks as
    /// recorded; the runner takes the market's daily feed from its first fact
    /// as well (`runner.rs`, "Boot" step 2). A row clock
    /// ([`IngestClock::Row`]) survives a restatement: that history is always
    /// taken at `until_ns`.
    pub fn backfill_as_of(
        &self,
        bars: &mut BarStore,
        until_ns: i64,
        now_ns: i64,
    ) -> Result<BackfillReport, SourceError> {
        let history = &self.history;
        let calendar = self.calendar.as_ref();
        let market = history.market;
        let mut partitions = Vec::new();
        let mut coverage = DailyCoverage::default();
        // Under the commit clock all the rows of a generation share its
        // commit, so the range is read at `now_ns` and taken there only when
        // a generation of it was committed after `until_ns`: otherwise every
        // row knowable at `now_ns` is knowable at `until_ns` (or later than
        // both), and the history read is the one `until_ns` gives.
        let commit_clock = history.ingest == IngestClock::GenerationCommit;
        let read_ns = if commit_clock {
            now_ns.max(until_ns)
        } else {
            until_ns
        };
        let mut restated = false;
        let mut deferred = 0;
        let mut off_open = OffOpenLabels::default();
        let mut sessions = SessionReport::default();
        let mut refused = Vec::new();
        let mut provisional: BTreeMap<NaiveDate, usize> = BTreeMap::new();
        // The one reader of lane cuts (the analysis loader reads the same file).
        let cuts = stock_lake::lane_cuts::LaneCuts::load(&history.root, market)
            .map_err(SourceError::Contract)?;
        let mut lane_cut_rows = 0;
        let mut as_of = Vec::new();
        let daily_capability = CapabilityId(DAILY.to_string());
        let weekly_capability = CapabilityId(WEEKLY.to_string());
        let keeps_weeks = bars.capacity(Timeframe::W1).is_some();
        let mut admission = HistoryAdmission {
            daily_capability: &daily_capability,
            weekly_capability: &weekly_capability,
            keeps_weeks,
            lanes: BTreeMap::new(),
            daily: 0,
            weekly: 0,
        };
        // Rows the read defers, and the rule 5 / rule 7 sessions, for the
        // holes (module doc).
        let mut pending: BTreeSet<(String, NaiveDate)> = BTreeSet::new();
        let mut hole_sessions: BTreeMap<String, BTreeMap<NaiveDate, String>> = BTreeMap::new();
        let mut month = history.from.with_day(1).ok_or_else(|| {
            SourceError::Contract(format!("{} has no first of the month", history.from))
        })?;
        while month <= history.to {
            let partition = daily_partition(market, month)?;
            let only = self.only_its_instruments.then_some(&history.instruments);
            let committed = committed(
                &history.root,
                &partition,
                market,
                history.ingest,
                only,
                only.and(self.months.as_deref()),
            )?;
            // The readiness probe: the month as it stood at `until_ns`.
            let committed =
                if self.as_of.is_some() && commit_clock && committed.committed_at_ns > until_ns {
                    let mut read = AsOfRead {
                        market: market.code().to_string(),
                        partition: partition.clone(),
                        current_generation: committed.generation,
                        current_committed_at_ns: committed.committed_at_ns,
                        read_generation: None,
                        read_committed_at_ns: None,
                        not_measured: None,
                    };
                    match self.generation_as_of(&partition, &committed, until_ns)? {
                        Ok(earlier) => {
                            read.read_generation = Some(earlier.generation);
                            read.read_committed_at_ns = Some(earlier.committed_at_ns);
                            as_of.push(read);
                            earlier
                        }
                        Err(reason) => {
                            read.not_measured = Some(reason);
                            as_of.push(read);
                            month = month.checked_add_months(Months::new(1)).ok_or_else(|| {
                                SourceError::Contract(format!(
                                    "the month after {month} is not representable"
                                ))
                            })?;
                            continue;
                        }
                    }
                } else {
                    committed
                };
            if !committed.quarantined.is_empty() {
                return Err(SourceError::ProvenanceMissing(format!(
                    "{partition:?} generation {} has files that did not verify: {}",
                    committed.generation,
                    committed.quarantined.join("; ")
                )));
            }
            // What the generation states about the range's sessions — only
            // when the statement was knowable at `until_ns` (the lineage's one
            // instant is the commit); its rows count as they are admitted.
            let mut left = LeftOut::default();
            let mut stated = DailyCoverage::of(
                &partition,
                &committed,
                calendar,
                &history.instruments,
                |date| history.from <= date && date <= history.to,
                &mut left,
            )?;
            stated.traded.clear();
            if committed.committed_at_ns > read_ns {
                stated = DailyCoverage::default();
            }
            if commit_clock
                && committed.committed_at_ns > until_ns
                && committed.committed_at_ns <= read_ns
            {
                restated = true;
            }
            coverage.merge(stated);
            let mut read = 0;
            // This month's (instrument, occurred) → the highest revision
            // knowable at `read_ns` ("Memory": a month at a time).
            let mut days: BTreeMap<(String, i64), NormalizedFact> = BTreeMap::new();
            // This month's refusals, and the newest revision of each
            // (instrument, session) that converted (module doc, "A refused
            // row": a newer converting revision supersedes a refusal).
            let mut month_refused = Vec::new();
            let mut converted = BTreeMap::new();
            let previous = PreviousSources::of(&committed.rows, |instrument| {
                history.instruments.contains(instrument)
            });
            // The month's rows walked in stretches on threads of their own, each stretch's
            // outcome taken in the rows' order (`MonthWalk`, DESK-1101 P3-4).
            let walk = MonthWalk {
                history,
                calendar,
                cuts: &cuts,
                previous: &previous,
                committed: &committed,
                partition: &partition,
                month,
                read_ns,
                threads: self.walk_threads,
            };
            for part in walk.stretches()? {
                left.absorb(part.left);
                read += part.read;
                lane_cut_rows += part.lane_cut_rows;
                for (date, rows) in part.provisional {
                    *provisional.entry(date).or_default() += rows;
                }
                pending.extend(part.pending);
                deferred += part.deferred;
                month_refused.extend(part.refused);
                off_open.absorb(&part.off_open);
                for (key, revision) in part.converted {
                    let held = converted.entry(key).or_insert(revision);
                    *held = (*held).max(revision);
                }
                coverage.merge(part.traded);
                // Of one bar's revisions the highest, the first of equals in the rows'
                // order: a later stretch replaces an earlier one's only with a higher one.
                if days.is_empty() {
                    days = part.days;
                } else {
                    for (key, fact) in part.days {
                        if days
                            .get(&key)
                            .is_none_or(|held| held.revision < fact.revision)
                        {
                            days.insert(key, fact);
                        }
                    }
                }
            }
            // The refusals no newer converting revision supersedes: the
            // instrument's lanes read only what lies after each.
            for row in unsuperseded(month_refused, &converted) {
                bars.refuse_session(
                    &row.instrument,
                    market,
                    row.session,
                    row.revision,
                    &row.reason,
                );
                coverage.refused_on(&row.instrument, row.session);
                refused.push(row);
            }
            partitions.push(provenance_of(
                &partition,
                &committed,
                history.ingest,
                &history.route,
                &history.provider,
                read,
                left.scope(&history.instruments),
            ));
            let in_range = |instrument: &str, day: i64| {
                epoch_day(day).filter(|date| {
                    history.instruments.contains(instrument)
                        && history.from <= *date
                        && *date <= history.to
                })
            };
            for unknown in &committed.sessions.unknown {
                if let Some(date) = in_range(&unknown.instrument_id, unknown.day) {
                    hole_sessions
                        .entry(unknown.instrument_id.clone())
                        .or_default()
                        .insert(date, format!("D1_SESSION_UNKNOWN: {}", unknown.reason));
                }
            }
            for gap in &committed.sessions.superseded_gaps {
                if let Some(date) = in_range(&gap.instrument_id, gap.day) {
                    hole_sessions
                        .entry(gap.instrument_id.clone())
                        .or_default()
                        .insert(date, SUPERSEDED_GAP.to_owned());
                }
            }
            sessions.absorb(committed.sessions);
            // The generation's rows go before its days are admitted.
            drop(committed.rows);
            admission.admit(bars, &days, read_ns, history, calendar)?;
            drop(days);
            month = month.checked_add_months(Months::new(1)).ok_or_else(|| {
                SourceError::Contract(format!("the month after {month} is not representable"))
            })?;
        }
        // Holes (module doc): cut a long gap, note a short one.
        let mut holes_noted = 0;
        let mut runs_cut = 0;
        for instrument in &history.instruments {
            let mut found = hole_sessions.remove(instrument).unwrap_or_default();
            for date in coverage.missing_in_lane(instrument) {
                if !pending.contains(&(instrument.clone(), date)) {
                    found
                        .entry(date)
                        .or_insert_with(|| MISSING_SESSION.to_owned());
                }
            }
            let rows = coverage.traded.get(instrument);
            for (date, reason) in &found {
                let before = rows.and_then(|rows| rows.range(..*date).next_back().copied());
                let after = rows.and_then(|rows| rows.range(*date..).next().copied());
                let gap = match (before, after) {
                    (Some(before), Some(after)) => (after - before).num_days(),
                    _ => 0,
                };
                if gap > DEFAULT_GAP_DAYS {
                    // One cut per run, at its last hole: the lane reads from
                    // the bar after it.
                    let last_of_run = after.is_some_and(|after| {
                        found.range(*date..after).next_back().map(|(last, _)| last) == Some(date)
                    });
                    if last_of_run {
                        let (before, after) = (before.unwrap_or(*date), after.unwrap_or(*date));
                        bars.refuse_session(
                            instrument,
                            market,
                            *date,
                            0,
                            &format!("MISSING_RUN: {before}~{after} 사이 {gap}일 공백 ({reason})"),
                        );
                        runs_cut += 1;
                    }
                } else if bars.note_hole(instrument, market, *date, reason) {
                    holes_noted += 1;
                }
            }
        }
        Ok(BackfillReport {
            restated,
            daily: admission.daily,
            weekly: admission.weekly,
            deferred,
            partitions,
            coverage,
            off_open,
            sessions,
            refused,
            provisional,
            lane_cut_rows,
            holes_noted,
            runs_cut,
            as_of: {
                if let Some(reads) = &self.as_of
                    && let Ok(mut reads) = reads.lock()
                {
                    reads.extend(as_of.iter().cloned());
                }
                as_of
            },
        })
    }
}

/// Rows of a month walked at once, at least: below it the walk stays on the calling thread.
const ROWS_WALKED_AT_ONCE: usize = 16_384;

/// Threads a month's rows are walked on, at most ([`MonthWalk::stretches`]).
const WALK_THREADS: usize = 6;

/// One month of [`LakeDailyBackfill::backfill_as_of`]: what it reads every row against.
struct MonthWalk<'a> {
    history: &'a DailyHistory,
    calendar: &'a (dyn MarketCalendar + Send + Sync),
    cuts: &'a stock_lake::lane_cuts::LaneCuts,
    previous: &'a PreviousSources<'a>,
    committed: &'a CommittedBars,
    partition: &'a str,
    month: NaiveDate,
    read_ns: i64,
    /// Exactly this many stretches ([`LakeDailyBackfill::walking_rows_on`]); `None` = by size.
    threads: Option<usize>,
}

/// What a stretch of a month's rows gave ([`MonthWalk::walk`]).
#[derive(Default)]
struct MonthStretch {
    left: LeftOut,
    read: usize,
    lane_cut_rows: usize,
    provisional: BTreeMap<NaiveDate, usize>,
    pending: BTreeSet<(String, NaiveDate)>,
    deferred: usize,
    refused: Vec<RefusedRow>,
    off_open: OffOpenLabels,
    converted: BTreeMap<(String, NaiveDate), u32>,
    traded: DailyCoverage,
    days: BTreeMap<(String, i64), NormalizedFact>,
}

impl MonthWalk<'_> {
    /// The month's rows in stretches, in the rows' order — each walked on a thread of its own
    /// when the month is large (DESK-1101 P3-4: the boot's US months are ~230 k rows each) —
    /// or the first refusal in the rows' order. Every row's outcome is its own (its
    /// conversion reads the generation, the calendar and the cuts only), so the stretches
    /// taken in order are the walk of the whole month: the counts add, the sets join, the
    /// refusals keep their order and of a bar's revisions the first highest is kept.
    fn stretches(&self) -> Result<Vec<MonthStretch>, SourceError> {
        let rows = &self.committed.rows;
        let threads = match self.threads {
            Some(threads) => threads,
            None if rows.len() < ROWS_WALKED_AT_ONCE => 1,
            None => std::thread::available_parallelism()
                .map_or(1, std::num::NonZeroUsize::get)
                .min(WALK_THREADS),
        };
        if threads <= 1 || rows.is_empty() {
            return Ok(vec![self.walk(rows)?]);
        }
        let stretch = rows.len().div_ceil(threads);
        std::thread::scope(|scope| {
            let spawned: Vec<_> = rows
                .chunks(stretch)
                .map(|rows| {
                    let handle = std::thread::Builder::new()
                        .name("boot-daily-rows".into())
                        .spawn_scoped(scope, move || self.walk(rows));
                    (rows, handle.ok())
                })
                .collect();
            spawned
                .into_iter()
                .map(|(rows, handle)| match handle {
                    Some(handle) => handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    // No thread: this stretch here.
                    None => self.walk(rows),
                })
                .collect()
        })
    }

    /// One stretch of the month's rows, in order (module doc: "A refused row", "A provisional
    /// row"); the first row outside its month, or without its receipt instant, refuses it.
    fn walk(&self, rows: &[BarRow]) -> Result<MonthStretch, SourceError> {
        let history = self.history;
        let market = history.market;
        let (month, read_ns) = (self.month, self.read_ns);
        let mut part = MonthStretch::default();
        for row in rows {
            if !history.instruments.contains(&row.instrument_id) {
                // The generation's row, whatever its date: the source
                // counts a generation's rows the same way.
                part.left.row(&row.instrument_id);
                continue;
            }
            let date = local_datetime(row.ts_ns, market_tz(market)).date_naive();
            if (date.year(), date.month()) != (month.year(), month.month()) {
                // The writers place a row by its session's month
                // (`bars_partition`); one elsewhere would be admitted out
                // of its day order.
                return Err(SourceError::Contract(format!(
                    "{:?} generation {} holds {} of {date}, outside its month",
                    self.partition, self.committed.generation, row.instrument_id
                )));
            }
            if date < history.from || date > history.to {
                continue;
            }
            if !self.cuts.admits(&row.instrument_id, row.ts_ns) {
                part.lane_cut_rows += 1;
                continue;
            }
            part.read += 1;
            // Not the session's bar yet (module doc, "A provisional row"): neither a
            // fact nor a refusal, and not pending — a session whose final row never
            // came is collected and not received.
            if provisional_session(row, self.calendar).is_some() {
                *part.provisional.entry(date).or_default() += 1;
                continue;
            }
            let ingested_at_ns = ingest_of(row, self.committed, history.ingest)?;
            let conversion = daily_fact_following(
                row,
                self.previous.of_row(row),
                self.calendar,
                &history.route,
                history.provider.clone(),
                ingested_at_ns,
            );
            let (fact, label) = match conversion {
                Ok(fact) => fact,
                // Not knowable yet: the live feed's, refused or not.
                Err(_) if ingested_at_ns > read_ns => {
                    part.pending.insert((row.instrument_id.clone(), date));
                    part.deferred += 1;
                    continue;
                }
                Err(error) => {
                    // That instrument's session, not the history (module
                    // doc, "A refused row").
                    part.refused.push(RefusedRow::of(row, market, &error));
                    continue;
                }
            };
            part.off_open.note(date, label);
            if fact.ingested_at_ns > read_ns {
                part.pending.insert((row.instrument_id.clone(), date));
                part.deferred += 1;
                continue;
            }
            converted_at(&mut part.converted, row, market);
            part.traded.traded_on(&row.instrument_id, date);
            let key = (fact.instrument.clone(), fact.occurred_at_ns);
            if part
                .days
                .get(&key)
                .is_none_or(|held| held.revision < fact.revision)
            {
                part.days.insert(key, fact);
            }
        }
        Ok(part)
    }
}

/// The admission side of one [`LakeDailyBackfill::backfill_as_of`]: each
/// month's days into the store's `D1` lanes, and the weeks the instruments'
/// [`WeeklyLane`]s (kept across months) roll up into its `W1` lanes.
///
/// # Memory
///
/// The backfill reads and admits **a month at a time**: of the range only one
/// month's committed rows and its facts are ever held beside the store, and
/// the report's coverage keeps one id per instrument, not per row. The store
/// ends as the whole-range admission left it: the months are disjoint
/// (a row outside its partition's month is refused), so each lane takes the
/// same days in the same order and each week lane sees the same sequence.
///
/// Measured 2026-10-03 (release, the real lake read only, KR 2,849 + US 136
/// instruments, `D1` 501 / `W1` 104, `tests/lake_daily_measure.rs`; the store
/// digest identical before and after): from 2025-06-02, peak working set
/// 1,151 → 423 MiB, peak private commit 1,241 → 492 MiB; from 2024-09-02 (the
/// S04 grade's 620 / 700 days), 1,706 → 455 MiB and 1,753 → 484 MiB. The
/// whole range's facts in one map had made the peak grow with
/// `daily_history_from`; it now grows with the store.
///
/// # The instant
///
/// Every month is admitted at `read_ns`, the instant its rows were read at.
/// The history is *taken* at `until_ns` unless a generation was restated
/// ([`BackfillReport::restated`], then `read_ns`) — but the store judges an
/// admission by the instant only through PIT-4 (`ingested ≤ decision`), and a
/// history not restated holds no fact received after `until_ns` (under the row
/// clock `read_ns` is `until_ns`; under the commit clock a fact received in
/// `(until_ns, read_ns]` is a restating generation's). So admitting at
/// `read_ns` takes exactly what admitting at the taken instant takes, without
/// knowing before the last month whether the history is restated.
struct HistoryAdmission<'a> {
    daily_capability: &'a CapabilityId,
    weekly_capability: &'a CapabilityId,
    keeps_weeks: bool,
    lanes: BTreeMap<String, WeeklyLane>,
    daily: usize,
    weekly: usize,
}

impl HistoryAdmission<'_> {
    /// Admits one month's `days` (keyed by instrument then day end: each
    /// instrument's days in order) and the weeks they complete.
    fn admit(
        &mut self,
        bars: &mut BarStore,
        days: &BTreeMap<(String, i64), NormalizedFact>,
        at_ns: i64,
        history: &DailyHistory,
        calendar: &dyn MarketCalendar,
    ) -> Result<(), SourceError> {
        let market = history.market;
        for ((instrument, _), fact) in days {
            if taken(
                bars.admit(self.daily_capability, fact, at_ns),
                instrument,
                DAILY,
            )? {
                self.daily += 1;
            }
            if !self.keeps_weeks {
                continue;
            }
            let day = HeldBar::from_d1(fact, calendar).map_err(|refused| {
                SourceError::Row(format!("{instrument} {DAILY} for its week: {refused}"))
            })?;
            let output = self
                .lanes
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
                    bars.admit(self.weekly_capability, &fact, at_ns),
                    instrument,
                    WEEKLY,
                )? {
                    self.weekly += 1;
                }
            }
        }
        Ok(())
    }
}

/// The runner's boot warmup (`runner.rs` `DailyBackfill`, `WAVE3_CONTRACT`
/// boot step 5): [`LakeDailyBackfill::backfill`], counted in bars admitted,
/// its refusal the boot's.
impl super::runner::DailyBackfill for LakeDailyBackfill {
    fn read_as_of_generations(&mut self, reads: AsOfReads) -> bool {
        LakeDailyBackfill::read_as_of_generations(self, reads);
        true
    }

    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> crate::service::Result<usize> {
        LakeDailyBackfill::backfill(self, bars, until_ns)
            .map(|report| report.admitted())
            .map_err(|error| crate::service::HostError::Composition(error.to_string()))
    }

    /// [`LakeDailyBackfill::backfill_as_of`]: a restated history is this
    /// backfill's market.
    fn warm(
        &mut self,
        bars: &mut BarStore,
        until_ns: i64,
        now_ns: i64,
    ) -> crate::service::Result<super::runner::DailyWarmup> {
        let read = LakeDailyBackfill::backfill_as_of(self, bars, until_ns, now_ns);
        self.warmed(read)
    }
}

impl LakeDailyBackfill {
    /// The instruments this backfill reads.
    pub fn instruments(&self) -> &BTreeSet<String> {
        &self.history.instruments
    }

    /// What a boot's warmup of this backfill ([`LakeDailyBackfill::backfill_as_of`] at the
    /// boot) did — `read` — as the runner counts it, its refusal the boot's, and its log lines
    /// (`DAILY_BACKFILL_REFUSED`, `_PROVISIONAL`, `_SESSIONS`) written.
    pub fn warmed(
        &self,
        read: Result<BackfillReport, SourceError>,
    ) -> crate::service::Result<super::runner::DailyWarmup> {
        let report =
            read.map_err(|error| crate::service::HostError::Composition(error.to_string()))?;
        // Contained, never silent (module doc, "A refused row"): the store
        // reads those instruments only after their refused sessions.
        if !report.refused.is_empty() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "DAILY_BACKFILL_REFUSED",
                    "market": self.history.market.code(),
                    "from": self.history.from.to_string(),
                    "to": self.history.to.to_string(),
                    "rows": report.refused.len(),
                    "instruments": report
                        .refused
                        .iter()
                        .map(|row| row.instrument.as_str())
                        .collect::<BTreeSet<_>>(),
                    "refused": RefusedRow::summary(&report.refused),
                })
            );
        }
        // Withheld, never silent (module doc, "A provisional row").
        if !report.provisional.is_empty() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "DAILY_BACKFILL_PROVISIONAL",
                    "market": self.history.market.code(),
                    "rows": report.provisional.values().sum::<usize>(),
                    "sessions": report
                        .provisional
                        .iter()
                        .map(|(session, rows)| format!("{session}:{rows}"))
                        .collect::<Vec<_>>(),
                })
            );
        }
        // The warmup's one record of what it read differently from the rows'
        // labels (module doc, "The session, not the label"): the runner keeps
        // only its counts of bars, so the diagnostic goes to the log here.
        if !report.off_open.is_empty() || !report.sessions.is_clean() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "DAILY_BACKFILL_SESSIONS",
                    "market": self.history.market.code(),
                    "from": self.history.from.to_string(),
                    "to": self.history.to.to_string(),
                    "off_open_rows": report.off_open.rows,
                    "off_open_sessions": report.off_open.by_day.len(),
                    "off_open": report.off_open.summary(),
                    "d1_sessions": report.sessions.summary(),
                })
            );
        }
        let mut restated = BTreeSet::new();
        if report.restated {
            restated.insert(self.history.market.code());
        }
        Ok(super::runner::DailyWarmup {
            admitted: report.admitted(),
            restated,
        })
    }
}

/// The boot's warmup of every market's history into `bars` (the runner's `DailyBackfill::warm`
/// of a deployment, `shadow_config.rs`): each backfill's warmup in order, its counts added up,
/// the first refusal the boot's.
///
/// The markets at once when `bars` holds nothing yet and no two backfills read one instrument
/// (DESK-1101 P3-4: the 2026-11-01 boot's 63 s backfill read KR, then US): each market after the
/// first into an empty store of the same capacities and calendars ([`BarStore::empty_like`]) on
/// a thread of its own, absorbed into `bars` in market order ([`BarStore::absorb`]), and each
/// one's log lines and refusal taken in that order ([`LakeDailyBackfill::warmed`]) — the store
/// and the counts the warmups one after another leave, since a market's admissions and
/// statements move its own instruments' state alone. Otherwise one after another, as before.
///
/// # Errors
///
/// The first market's refusal, in market order.
pub fn warm_markets(
    backfills: &mut [LakeDailyBackfill],
    bars: &mut BarStore,
    until_ns: i64,
    now_ns: i64,
) -> crate::service::Result<super::runner::DailyWarmup> {
    use super::runner::DailyBackfill as _;
    let disjoint = {
        let mut seen = BTreeSet::new();
        backfills
            .iter()
            .flat_map(LakeDailyBackfill::instruments)
            .all(|instrument| seen.insert(instrument))
    };
    let mut warmed = super::runner::DailyWarmup::default();
    let mut add = |one: super::runner::DailyWarmup| {
        warmed.admitted += one.admitted;
        warmed.restated.extend(one.restated);
    };
    let at_once = backfills.len() > 1 && disjoint && bars.holds_nothing();
    let (first, rest) = match backfills.split_first_mut() {
        Some((first, rest)) if at_once => (first, rest),
        _ => {
            for backfill in backfills.iter_mut() {
                add(backfill.warm(bars, until_ns, now_ns)?);
            }
            return Ok(warmed);
        }
    };
    type Read = Result<BackfillReport, SourceError>;
    let (first_read, others): (Read, Vec<Option<(BarStore, Read)>>) = std::thread::scope(|scope| {
        let spawned: Vec<_> = rest
            .iter()
            .map(|backfill| {
                let mut store = bars.empty_like();
                std::thread::Builder::new()
                    .name("boot-daily-backfill".into())
                    .spawn_scoped(scope, move || {
                        let read = backfill.backfill_as_of(&mut store, until_ns, now_ns);
                        (store, read)
                    })
                    .ok()
            })
            .collect();
        let first_read = first.backfill_as_of(bars, until_ns, now_ns);
        let others = spawned
            .into_iter()
            .map(|handle| {
                handle.map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
            })
            .collect();
        (first_read, others)
    });
    add(first.warmed(first_read)?);
    for (backfill, other) in rest.iter().zip(others) {
        let read = match other {
            Some((store, read)) => {
                bars.absorb(store).map_err(|why| {
                    crate::service::HostError::Composition(format!(
                        "the daily backfill of another market: {why}"
                    ))
                })?;
                read
            }
            // No thread: this market's warmup here, after the ones before it.
            None => backfill.backfill_as_of(bars, until_ns, now_ns),
        };
        add(backfill.warmed(read)?);
    }
    Ok(warmed)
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

/// Whether the lake at `root` (the `bars` dataset's root, as
/// [`DailyHistory::root`]) holds a committed daily generation of `market` for
/// the month of `day` — the month [`LakeDailyBackfill::backfill`] reads, or
/// refuses without ([`SourceError::ProvenanceMissing`]).
pub fn month_committed(root: &Path, market: MarketId, day: NaiveDate) -> Result<bool, SourceError> {
    let month = day
        .with_day(1)
        .ok_or_else(|| SourceError::Contract(format!("{day} has no first of the month")))?;
    let partition = daily_partition(market, month)?;
    let dir = stock_lake::layout::partition_dir(root, BARS_DATASET, &partition)
        .map_err(|error| SourceError::Contract(error.to_string()))?;
    Ok(dir.join(stock_lake::layout::CURRENT_FILE).is_file())
}

//! Data lake layout (`ARCHITECTURE.md` §6, `IN-0011.md` §12, IN-0012 P0-1).
//!
//! Every constant is relative to the `data/` root. This module is the single
//! place the layout is spelled out; the legacy `stockbot/shared/paths.py` SSOT is
//! replaced by it rather than duplicated (the two must never both be authoritative).
//!
//! **Directory cardinality is the design constraint.** The scanner's normal
//! question is "one date, one timeframe, the whole universe", and the failure
//! this lake exists to end is 86,946 tiny files under `data/observe`. A `symbol=`
//! directory would put 8,500 entries under every date and re-create exactly that,
//! so `instrument_id` is a *column* — filtered by row-group statistics and
//! predicate pushdown — and never a path segment. Intraday timeframes, where one
//! date really is too large for a single file, split into a bounded number of
//! hash buckets instead.
//!
//! The same constraint sets the *time* grain: a day of `D1` is a few hundred KB,
//! so a day-grained `D1` partition would spend a directory, a manifest and a
//! `CURRENT` on it. [`bars_period`] is the one place that decides how much
//! calendar time a partition owns — day for intraday, month for `D1`, year for
//! `W1`.

use crate::arrow_schema::Timeframe;
use crate::error::DomainError;
use crate::market::MarketId;

/// Untransformed provider payloads.
pub const LAKE_RAW: &str = "lake/raw";
/// Canonical Parquet: `bars`, `fundamentals`, `events`, `corporate_actions`, `relations`.
pub const LAKE_CANONICAL: &str = "lake/canonical";
/// Computed feature tables.
pub const LAKE_FEATURES: &str = "lake/features";
/// Decision history (`year=YYYY/month=MM`).
pub const DECISIONS: &str = "decisions";
/// Outcome history.
pub const OUTCOMES: &str = "outcomes";
/// Mutable runtime state — the three SQLite WAL files.
pub const STATE: &str = "state";
/// Compiled strategy packages by `<id>/<version>`.
pub const STRATEGY_REGISTRY: &str = "strategy_registry";
/// Theme / relationship taxonomy and semantic knowledge.
pub const KNOWLEDGE: &str = "knowledge";
/// Read-only archive of the retired JSON snapshot tree.
pub const ARCHIVE_LEGACY_JSON: &str = "archive/legacy_json";

/// Target rows per Parquet row group.
///
/// Row-group statistics are how an `instrument_id` predicate is answered without
/// a `symbol=` directory, so the group has to be large enough to be cheap and
/// small enough to stay selective. Measured tuning is S8 E.
pub const TARGET_ROW_GROUP_ROWS: usize = 1_048_576;

/// Compaction floor: files below this are merged rather than left behind.
pub const MIN_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Default bucket count for intraday partitions.
pub const INTRADAY_DEFAULT_BUCKETS: u16 = 16;

/// Largest bucket count the layout allows.
pub const MAX_BUCKETS: u16 = 256;

/// How much calendar time one bars partition directory owns.
///
/// The grain is per timeframe because the failure mode is per timeframe. An
/// intraday day is already a large file, so a day is the right owner. A `D1`
/// day is ~8,500 rows — a day-grained `D1` partition means 250 directories,
/// manifests and `CURRENT` files per year per market for a few hundred KB of
/// data, which is the tiny-file problem this lake exists to end. A late
/// correction still has to rewrite the whole generation it lands in, so the
/// grain is the smallest one that removes the file explosion rather than the
/// largest one that fits in a file (GPT-PROPOSAL-0003 §3).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PartitionGrain {
    /// One trading date — every intraday timeframe.
    Day,
    /// One calendar month — `D1`.
    Month,
    /// One calendar year — `W1`.
    Year,
}

impl PartitionGrain {
    /// Contract string shared with the semantic ABI and Python.
    pub const fn code(self) -> &'static str {
        match self {
            PartitionGrain::Day => "DAY",
            PartitionGrain::Month => "MONTH",
            PartitionGrain::Year => "YEAR",
        }
    }

    /// Path key this grain writes.
    ///
    /// `date=` names a single trading date, `period=` names a span. They are
    /// deliberately different words: a reader that finds `date=2026-09` would
    /// have to guess whether it is a truncated day or a month, and a glob
    /// written for one grain must not silently match the other.
    pub const fn key(self) -> &'static str {
        match self {
            PartitionGrain::Day => "date",
            PartitionGrain::Month | PartitionGrain::Year => "period",
        }
    }
}

/// The calendar span one bars partition owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartitionPeriod {
    /// How much calendar time the partition covers.
    pub grain: PartitionGrain,
    /// `YYYY-MM-DD`, `YYYY-MM` or `YYYY`, matching `grain`.
    pub label: String,
}

impl PartitionPeriod {
    /// The path segment: `date=2026-09-20`, `period=2026-09`, `period=2026`.
    pub fn segment(&self) -> String {
        format!("{}={}", self.grain.key(), self.label)
    }
}

/// The partition period a trading date falls in, for one timeframe.
///
/// Public because every writer has to truncate the same way. A consumer that
/// formats `&date_iso[..7]` itself is a second implementation of this rule, and
/// the day it disagrees the rows land in a partition no reader looks in.
///
/// `date_iso` stays the **trading date** at every call site — the truncation is
/// this function's job, never the caller's. The row keeps its exact `ts_ns` and
/// `revision`; the period is physical placement only.
pub fn bars_period(tf: Timeframe, date_iso: &str) -> Result<PartitionPeriod, DomainError> {
    if !is_iso_date(date_iso) {
        return Err(DomainError::InvalidDate);
    }
    // Exhaustive on purpose: a new timeframe must not inherit a default grain
    // silently, it has to be placed here.
    let grain = match tf {
        Timeframe::S1
        | Timeframe::M1
        | Timeframe::M5
        | Timeframe::M15
        | Timeframe::M30
        | Timeframe::H1 => PartitionGrain::Day,
        Timeframe::D1 => PartitionGrain::Month,
        Timeframe::W1 => PartitionGrain::Year,
    };
    // `is_iso_date` proved ten ASCII bytes, so these slices are on char
    // boundaries.
    let label = match grain {
        PartitionGrain::Day => date_iso,
        PartitionGrain::Month => &date_iso[..7],
        PartitionGrain::Year => &date_iso[..4],
    };
    Ok(PartitionPeriod {
        grain,
        label: label.to_string(),
    })
}

/// Partition directory for one market, timeframe and trading date.
///
/// ```text
/// lake/canonical/bars/market=KR/tf=M5/date=2026-09-20   intraday: one day
/// lake/canonical/bars/market=KR/tf=D1/period=2026-09    D1: one month
/// lake/canonical/bars/market=KR/tf=W1/period=2026       W1: one year
/// ```
///
/// All instruments of that period live in this one directory; there is no
/// `symbol=` level. `date_iso` is the trading date and must be ISO
/// `YYYY-MM-DD` — a second spelling of the same day would silently split one
/// trading date across two partitions. [`bars_period`] turns it into the
/// period this timeframe owns.
pub fn bars_partition(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
) -> Result<String, DomainError> {
    let period = bars_period(tf, date_iso)?;
    Ok(format!("{}/{}", bars_prefix(market, tf), period.segment()))
}

/// Dataset of the extended-session minute bars (pre- and after-market).
pub const BARS_EXT_DATASET: &str = "bars_ext";

/// Partition directory of one market-day's **extended-session** bars.
///
/// ```text
/// lake/canonical/bars_ext/market=KR/tf=M1/date=2026-10-02
/// ```
///
/// A dataset of its own, never a partition of `bars`: every reader of
/// `bars/…/tf=M1` takes its rows as the regular session (the `bars` columns
/// cannot tell an extended-hours bar apart), so an extended minute there would
/// be read as a regular one. The rows are the `bars` columns; which extended
/// session a row belongs to is a function of its start alone (before the
/// regular open = pre-market, after it = after-market:
/// `stock_data::volume_basis::extended_session_of`), and its venue and volume
/// basis are its `source_id`'s (`stock_data::volume_basis`). Intraday
/// timeframes only — `date_iso` is the exchange-local trading date the rows
/// belong to.
pub fn bars_ext_partition(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
) -> Result<String, DomainError> {
    let period = bars_period(tf, date_iso)?;
    if period.grain != PartitionGrain::Day {
        return Err(DomainError::InvalidField {
            field: "tf".to_string(),
            reason: format!(
                "{} is not an intraday timeframe; extended-session bars are intraday only",
                tf.code()
            ),
        });
    }
    Ok(format!(
        "{LAKE_CANONICAL}/{BARS_EXT_DATASET}/market={}/tf={}/{}",
        market.code(),
        tf.code(),
        period.segment()
    ))
}

/// Bucketed partition for intraday timeframes, where one date is too large for a
/// single file.
///
/// ```text
/// lake/canonical/bars/market=KR/tf=M5/date=2026-09-20/bucket=07
/// ```
///
/// `bucket = fnv1a64(instrument_id) % buckets`, so an instrument always lands in
/// the same bucket and a reader can prune to one directory instead of scanning
/// the date. `buckets` is bounded by [`MAX_BUCKETS`] precisely so the directory
/// count stays fixed as the universe grows.
///
/// Intraday only. A `D1` month or a `W1` year is a bounded partition already,
/// and bucketing one would multiply the directory count the coarser grain was
/// chosen to remove — so it is a [`DomainError::InvalidField`], not a silently
/// ignored argument.
pub fn bars_partition_bucketed(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<String, DomainError> {
    if buckets == 0 || buckets > MAX_BUCKETS {
        return Err(DomainError::InvalidField {
            field: "buckets".to_string(),
            reason: format!("must be within 1..={MAX_BUCKETS}"),
        });
    }
    let period = bars_period(tf, date_iso)?;
    if period.grain != PartitionGrain::Day {
        return Err(DomainError::InvalidField {
            field: "buckets".to_string(),
            reason: format!(
                "{} partitions are {} grained ({}); bucketing is intraday only",
                tf.code(),
                period.grain.code(),
                period.segment()
            ),
        });
    }
    let bucket = fnv1a64(instrument_id) % u64::from(buckets);
    Ok(format!(
        "{}/{}/bucket={bucket:02}",
        bars_prefix(market, tf),
        period.segment()
    ))
}

/// The calendar year a canonical source row is filed under.
///
/// The three source datasets (`fundamentals`, `events`, `corporate_actions`)
/// are coarse by design: a filing year holds a few thousand rows, and the
/// scan over them is "this instrument, this period", answered by row-group
/// statistics on `instrument_id` exactly as it is for bars. A per-symbol or
/// per-date directory here would re-create the tiny-file problem for data that
/// arrives a handful of rows at a time (GPT-PROPOSAL-0004 §4 *"bounded coarse
/// time partitions, not per-symbol directories"*).
///
/// The caller passes the **row's own date** — `fiscal_end` for a fact, the
/// availability date for an event, the ex/effective date for an action — and
/// the truncation happens here, for the same reason [`bars_period`] owns it:
/// a caller that slices `&date[..4]` itself is a second copy of the rule.
pub fn canonical_period(date_iso: &str) -> Result<PartitionPeriod, DomainError> {
    if !is_iso_date(date_iso) {
        return Err(DomainError::InvalidDate);
    }
    Ok(PartitionPeriod {
        grain: PartitionGrain::Year,
        label: date_iso[..4].to_string(),
    })
}

/// The two path segments a canonical source partition is made of:
/// `market=<M>/period=<YYYY>`.
///
/// One place, because the writer builds the path and the row validator rebuilds
/// it to check that the rows belong there
/// ([`crate::canonical::validate_partition`]). Two spellings of the same
/// partition would make that check compare a string with itself-but-different.
pub fn canonical_partition_segment(market: &str, year_label: &str) -> String {
    format!("market={market}/period={year_label}")
}

/// Partition directory for one market and fiscal year of `fundamentals.v1`.
///
/// ```text
/// lake/canonical/fundamentals/market=KR/period=2025
/// ```
///
/// `fiscal_end_iso` is the fact's fiscal period end: a fact is looked up by the
/// period it describes, not by the day it was filed, and a restatement filed
/// two years later still belongs beside the original.
pub fn fundamentals_partition(
    market: MarketId,
    fiscal_end_iso: &str,
) -> Result<String, DomainError> {
    let period = canonical_period(fiscal_end_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::FUNDAMENTALS_DATASET,
        canonical_partition_segment(market.code(), &period.label)
    ))
}

/// Event sources whose one collector run carries several independent feeds at
/// volume (DAT-24c): their rows are split per `event_kind` into separate source
/// families.
///
/// `luxalgo_mt` is one dump that holds 13F holdings, Form 3/4/5 transactions,
/// congressional trades, FDA, trial, contract, grant and lobbying feeds (the
/// dump's 2026-09-07 manifest: 13F 65,638 rows in 2026 so far, insider 17,459).
/// Under one family a daily insider delta would rewrite the year's 13F holdings
/// with it; per kind, a commit rewrites one feed's year.
///
/// A closed list on purpose: a new multi-feed source is placed here in the same
/// commit that writes it, so the path of a row is never a guess.
pub const EVENTS_PER_KIND_SOURCES: [&str; 1] = ["luxalgo_mt"];

/// The source family an `events.v1` row is filed under: the `source=` segment.
///
/// `source_id` for a single-feed source; `<source_id>_<event_kind in lower
/// case>` for an [`EVENTS_PER_KIND_SOURCES`] source
/// (`luxalgo_mt_institutional_holding`). Both halves must be path words
/// (`[a-z0-9]+(_[a-z0-9]+)*` after lowering; an `event_kind` is upper snake case)
/// — a source id that is not one has no partition, which is refused here rather
/// than escaped into a second spelling.
pub fn events_source_family(source_id: &str, event_kind: &str) -> Result<String, DomainError> {
    if !is_feature_set(source_id) {
        return Err(DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!(
                "{source_id:?} is not a path word [a-z0-9]+(_[a-z0-9]+)* — an events source \
                 family is the source id"
            ),
        });
    }
    if !EVENTS_PER_KIND_SOURCES.contains(&source_id) {
        return Ok(source_id.to_string());
    }
    let kind = event_kind.to_ascii_lowercase();
    if !event_kind
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        || !is_feature_set(&kind)
    {
        return Err(DomainError::InvalidField {
            field: "event_kind".to_string(),
            reason: format!(
                "{event_kind:?} is not upper snake case — {source_id} rows are filed per kind"
            ),
        });
    }
    Ok(format!("{source_id}_{kind}"))
}

/// `market=<M|GLOBAL>/source=<family>/period=<YYYY>` — the three segments of
/// an `events.v1` partition below the dataset directory, shared by the writer
/// ([`events_partition`]) and the row validator
/// ([`crate::canonical::validate_partition`]).
pub fn events_partition_segment(market: &str, family: &str, year_label: &str) -> String {
    format!("market={market}/source={family}/period={year_label}")
}

/// Partition directory of one `events.v1` row: its market, its source family
/// ([`events_source_family`]) and the year of its availability date
/// ([`canonical_period`]).
///
/// ```text
/// lake/canonical/events/market=KR/source=dart_ds005/period=2026
/// lake/canonical/events/market=US/source=massive_ca/period=2026
/// lake/canonical/events/market=US/source=luxalgo_mt_institutional_holding/period=2026
/// lake/canonical/events/market=GLOBAL/source=luxalgo_mt_fed_communication/period=2026
/// ```
///
/// The grain stays a year for every family. A writer merges an incoming event
/// against the committed revisions of its own partition only (a correction is
/// the next revision of the newest one it finds there), so every period
/// boundary is a place where a correction re-delivered later cannot see the
/// revision it corrects. A month grain would make that twelve times as common
/// for exactly the sources that re-deliver most; the volume it would save is
/// already removed by the source split.
///
/// Source before period, as for `relations.v1` (DAT-24c): a generation is a
/// snapshot of its partition, so one shared `market/year` directory made every
/// collector rewrite every other collector's rows of the year — and race them on
/// the CAS — while the readers are per source (the corporate-action commit job
/// reads the four corporate-action sources, not the 13F feed). The source count
/// is bounded by the collectors that exist, so this is not the per-symbol
/// directory the lake forbids; `instrument_id` stays a column.
///
/// `market = None` is the marketwide case, which is also the only case where
/// `instrument_id` is NULL — a notice that affects no single security has no
/// market either, and filing it under `KR` or `US` would make one of the two
/// scans miss it. Events are read by *when they became knowable*, which is the
/// same axis a PIT filter uses.
pub fn events_partition(
    market: Option<MarketId>,
    source_id: &str,
    event_kind: &str,
    date_iso: &str,
) -> Result<String, DomainError> {
    let family = events_source_family(source_id, event_kind)?;
    let period = canonical_period(date_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::EVENTS_DATASET,
        events_partition_segment(
            market.map_or(MARKETWIDE, MarketId::code),
            &family,
            &period.label
        )
    ))
}

/// Partition directory for one market and year of `corporate_actions.v1`.
///
/// ```text
/// lake/canonical/corporate_actions/market=US/period=2026
/// ```
///
/// `date_iso` is the ex/effective date — the day the action changes prices and
/// quantities, which is the day a backtest and a live position both ask for.
/// Both layers of one action (`RAW_EVENT` and `ADJUSTMENT_FACTOR`) land in the
/// same directory, so a factor is never one partition away from its terms.
pub fn corporate_actions_partition(
    market: MarketId,
    date_iso: &str,
) -> Result<String, DomainError> {
    let period = canonical_period(date_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::CORPORATE_ACTIONS_DATASET,
        canonical_partition_segment(market.code(), &period.label)
    ))
}

/// The `relations.v1` sources whose partitions are **filing quarters**
/// (`period=YYYYqN`, [`relations_quarter_segment`]) rather than the year of the
/// edge's period (lead 6e 2026-10-15).
///
/// SEC N-PORT is published as one data set per calendar quarter of filings,
/// about 1.35M holdings each; its report dates spread over several quarters
/// (the 2026q3 set: 9,787 submissions for 2026q2, 4,195 for 2026q3 and 84 for
/// older ones), so a year partition was rewritten whole by every release, and
/// by its stragglers. A filing-quarter partition holds what one data set made
/// available and is written once; an edge's key names its filing, so a
/// re-offered edge lands in the same partition.
pub const QUARTERLY_RELATION_SOURCES: [&str; 1] = ["sec_nport"];

/// Whether `source_id` is one of [`QUARTERLY_RELATION_SOURCES`].
pub fn is_quarterly_relation_source(source_id: &str) -> bool {
    QUARTERLY_RELATION_SOURCES.contains(&source_id)
}

/// The `period=` value of a `relations.v1` partition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RelationsPeriod {
    /// `YYYY` — the year of the edges' periods.
    Year(i32),
    /// `YYYYqN` — the calendar quarter the edges were filed in
    /// ([`QUARTERLY_RELATION_SOURCES`]).
    Quarter {
        /// Four-digit year.
        year: i32,
        /// 1–4.
        quarter: u8,
    },
}

impl RelationsPeriod {
    /// `YYYY` or `YYYYqN`.
    pub fn label(self) -> String {
        match self {
            RelationsPeriod::Year(year) => format!("{year:04}"),
            RelationsPeriod::Quarter { year, quarter } => format!("{year:04}q{quarter}"),
        }
    }

    /// Reads a partition's `period=` value; `None` for anything else.
    pub fn parse(label: &str) -> Option<RelationsPeriod> {
        let bytes = label.as_bytes();
        let year: i32 = label
            .get(..4)
            .filter(|y| y.bytes().all(|b| b.is_ascii_digit()))?
            .parse()
            .ok()?;
        match bytes.len() {
            4 => Some(RelationsPeriod::Year(year)),
            6 if bytes[4] == b'q' && (b'1'..=b'4').contains(&bytes[5]) => {
                Some(RelationsPeriod::Quarter {
                    year,
                    quarter: bytes[5] - b'0',
                })
            }
            _ => None,
        }
    }
}

/// `source=<source_id>/period=<YYYY>` — the two segments of a `relations.v1`
/// partition, shared by the writer ([`relations_partition`]) and the row
/// validator ([`crate::canonical::validate_partition`]).
///
/// Source before period, unlike the market-keyed canonical datasets: relation
/// sources arrive as whole releases on unrelated clocks (an annual similarity
/// network of a few hundred thousand pairs, a weekly supply-chain mirror, a
/// quarterly fund-holdings set), and one shared `year` directory would make each
/// release rewrite every other source's edges and race them on the CAS. Many of
/// the nodes resolve to no listing, so the market is not an axis an edge has.
///
/// A quarterly source ([`QUARTERLY_RELATION_SOURCES`]) has no year partition:
/// refused, its partitions are [`relations_quarter_segment`]'s.
pub fn relations_partition_segment(source_id: &str, year: i32) -> Result<String, DomainError> {
    if !is_feature_set(source_id) {
        return Err(DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!("{source_id:?} is not [a-z0-9]+(_[a-z0-9]+)*"),
        });
    }
    if is_quarterly_relation_source(source_id) {
        return Err(DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!(
                "{source_id} is partitioned by filing quarter (period=YYYYqN, \
                 relations_quarter_segment), not by the year of an edge's period"
            ),
        });
    }
    if !(0..=9999).contains(&year) {
        return Err(DomainError::InvalidField {
            field: "period".to_string(),
            reason: format!("year {year} has no four-digit label"),
        });
    }
    Ok(format!("source={source_id}/period={year:04}"))
}

/// Partition directory of one source's relationship edges for the year of the
/// edge's own `period` (`YYYY`, `YYYY-MM` or `YYYY-MM-DD`). A quarterly source
/// is refused — an edge's period does not name the quarter it was filed in
/// ([`relations_quarter_partition`]).
///
/// ```text
/// lake/canonical/relations/source=hp_tnic3/period=2023
/// ```
pub fn relations_partition(source_id: &str, period: &str) -> Result<String, DomainError> {
    let year = crate::canonical::relation_period_year(period)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::RELATIONS_DATASET,
        relations_partition_segment(source_id, year)?
    ))
}

/// `source=<source_id>/period=<YYYY>q<N>` — a quarterly source's partition
/// ([`QUARTERLY_RELATION_SOURCES`]): the edges filed in that calendar quarter.
/// Shared by the writer and the row validator. Refuses any other source.
pub fn relations_quarter_segment(
    source_id: &str,
    year: i32,
    quarter: u8,
) -> Result<String, DomainError> {
    if !is_quarterly_relation_source(source_id) {
        return Err(DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!(
                "{source_id:?} is partitioned by the year of an edge's period; filing-quarter \
                 partitions are {}'s",
                QUARTERLY_RELATION_SOURCES.join(", ")
            ),
        });
    }
    if !(0..=9999).contains(&year) || !(1..=4).contains(&quarter) {
        return Err(DomainError::InvalidField {
            field: "period".to_string(),
            reason: format!("{year}q{quarter} is not a four-digit year and a quarter 1-4"),
        });
    }
    Ok(format!(
        "source={source_id}/period={}",
        RelationsPeriod::Quarter { year, quarter }.label()
    ))
}

/// `source=<source_id>/period=<YYYY>q<N>` — an `nport_contributions.v1` partition
/// (`crate::canonical::NPORT_CONTRIBUTIONS_DATASET`): the parts filed in that calendar quarter,
/// as [`relations_quarter_segment`] partitions the same source's edges.
pub fn nport_contributions_segment(
    source_id: &str,
    year: i32,
    quarter: u8,
) -> Result<String, DomainError> {
    if !is_feature_set(source_id) {
        return Err(DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!("{source_id:?} is not [a-z0-9]+(_[a-z0-9]+)*"),
        });
    }
    if !(0..=9999).contains(&year) || !(1..=4).contains(&quarter) {
        return Err(DomainError::InvalidField {
            field: "period".to_string(),
            reason: format!("{year}q{quarter} is not a four-digit year and a quarter 1-4"),
        });
    }
    Ok(format!(
        "source={source_id}/period={}",
        RelationsPeriod::Quarter { year, quarter }.label()
    ))
}

/// Partition directory of `nport_contributions.v1` rows filed in `year` q`quarter`.
///
/// ```text
/// lake/canonical/nport_contributions/source=sec_nport/period=2026q3
/// ```
pub fn nport_contributions_partition(
    source_id: &str,
    year: i32,
    quarter: u8,
) -> Result<String, DomainError> {
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::NPORT_CONTRIBUTIONS_DATASET,
        nport_contributions_segment(source_id, year, quarter)?
    ))
}

/// Partition directory of a quarterly source's edges filed in `year` q`quarter`.
///
/// ```text
/// lake/canonical/relations/source=sec_nport/period=2026q3
/// ```
pub fn relations_quarter_partition(
    source_id: &str,
    year: i32,
    quarter: u8,
) -> Result<String, DomainError> {
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::RELATIONS_DATASET,
        relations_quarter_segment(source_id, year, quarter)?
    ))
}

/// `source=<source_id>/period=<YYYY>` — the two segments of a `segments.v1`
/// partition, shared by the writer ([`segments_partition`]) and the row
/// validator ([`crate::canonical::validate_partition`]).
///
/// Source before period, as for `relations.v1`: DART business-report tables and
/// SEC XBRL facts are collected by different jobs on unrelated clocks, and a
/// commit is a full snapshot of its partition, so one shared year directory
/// would make each producer rewrite the other's rows and race it on the CAS.
pub fn segments_partition_segment(source_id: &str, year: i32) -> Result<String, DomainError> {
    if !is_feature_set(source_id) {
        return Err(DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!("{source_id:?} is not [a-z0-9]+(_[a-z0-9]+)*"),
        });
    }
    if !(0..=9999).contains(&year) {
        return Err(DomainError::InvalidField {
            field: "fiscal_end".to_string(),
            reason: format!("year {year} has no four-digit label"),
        });
    }
    Ok(format!("source={source_id}/period={year:04}"))
}

/// Partition directory of one source's segment rows for the calendar year of
/// the row's `fiscal_end` (`YYYY-MM-DD`) — the axis a reader asks for ("the
/// FY2025 breakdown"), and the one a restatement of the same period shares.
///
/// ```text
/// lake/canonical/segments/source=dart_business_tables/period=2025
/// ```
pub fn segments_partition(source_id: &str, fiscal_end_iso: &str) -> Result<String, DomainError> {
    let days = crate::canonical::date32_from_iso(fiscal_end_iso)?;
    let year = crate::canonical::date32_year(days)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::SEGMENTS_DATASET,
        segments_partition_segment(source_id, year)?
    ))
}

/// Partition directory of one market's `daily_values.v1` rows for the year of
/// their session (`crate::canonical::DAILY_VALUES_DATASET`).
///
/// ```text
/// lake/canonical/daily_values/market=US/period=2026
/// ```
pub fn daily_values_partition(market: MarketId, session_iso: &str) -> Result<String, DomainError> {
    let period = canonical_period(session_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::DAILY_VALUES_DATASET,
        canonical_partition_segment(market.code(), &period.label)
    ))
}

/// Partition directory of one market's `regular_session_values.v1` rows for the year of their
/// session (`crate::canonical::REGULAR_SESSION_VALUES_DATASET`).
///
/// ```text
/// lake/canonical/regular_session_values/market=KR/period=2026
/// ```
pub fn regular_session_values_partition(
    market: MarketId,
    session_iso: &str,
) -> Result<String, DomainError> {
    let period = canonical_period(session_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::REGULAR_SESSION_VALUES_DATASET,
        canonical_partition_segment(market.code(), &period.label)
    ))
}

/// Partition directory of one market's `break_verdicts.v1` rows for the year
/// of the session they judge (`crate::canonical::BREAK_VERDICTS_DATASET`).
///
/// ```text
/// lake/canonical/break_verdicts/market=US/period=2026
/// ```
pub fn break_verdicts_partition(
    market: MarketId,
    session_iso: &str,
) -> Result<String, DomainError> {
    let period = canonical_period(session_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::BREAK_VERDICTS_DATASET,
        canonical_partition_segment(market.code(), &period.label)
    ))
}

/// Partition directory of one market's `investor_flows.v1` rows for the
/// **month** of their session (`crate::canonical::INVESTOR_FLOWS_DATASET`) —
/// unlike the year grain of the other canonical sources: a commit is a full
/// snapshot of its partition, and one KR year is ~675k wide rows, so the daily
/// collection rewrites a month (~56k), not a year.
///
/// ```text
/// lake/canonical/investor_flows/market=KR/period=2026-09
/// ```
pub fn investor_flows_partition(
    market: MarketId,
    session_iso: &str,
) -> Result<String, DomainError> {
    if !is_iso_date(session_iso) {
        return Err(DomainError::InvalidDate);
    }
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::INVESTOR_FLOWS_DATASET,
        canonical_partition_segment(market.code(), &session_iso[..7])
    ))
}

/// Partition of `volume_profiles.v1` rows: market and the **month** of their
/// session (`crate::canonical::VOLUME_PROFILES_DATASET`), as `investor_flows`:
/// the daily writer adds one session to a month snapshot (KR ≈ 2,650 rows a
/// session, ≈ 58k a month).
///
/// ```text
/// lake/canonical/volume_profiles/market=KR/period=2026-09
/// ```
/// Partition directory of the `dart_list_receipts.v1` rows of the KST **day** of their fetch
/// (`crate::canonical::DART_LIST_RECEIPTS_DATASET`): the poll commits every 300 s and a commit
/// rewrites its partition.
///
/// ```text
/// lake/canonical/dart_list_receipts/market=KR/period=2026-10-14
/// ```
pub fn dart_list_receipts_partition(day_iso: &str) -> Result<String, DomainError> {
    if !is_iso_date(day_iso) {
        return Err(DomainError::InvalidDate);
    }
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::DART_LIST_RECEIPTS_DATASET,
        canonical_partition_segment(MarketId::Kr.code(), day_iso)
    ))
}

/// Partition directory of one market's `sec_fetch_receipts.v1` rows for the
/// market-local **day** of their fetch
/// (`crate::canonical::SEC_FETCH_RECEIPTS_DATASET`): the poll commits every
/// 300 s and a commit rewrites its partition.
///
/// ```text
/// lake/canonical/sec_fetch_receipts/market=US/period=2026-10-13
/// ```
pub fn sec_fetch_receipts_partition(
    market: MarketId,
    day_iso: &str,
) -> Result<String, DomainError> {
    if !is_iso_date(day_iso) {
        return Err(DomainError::InvalidDate);
    }
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::SEC_FETCH_RECEIPTS_DATASET,
        canonical_partition_segment(market.code(), day_iso)
    ))
}

pub fn volume_profiles_partition(
    market: MarketId,
    session_iso: &str,
) -> Result<String, DomainError> {
    if !is_iso_date(session_iso) {
        return Err(DomainError::InvalidDate);
    }
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::VOLUME_PROFILES_DATASET,
        canonical_partition_segment(market.code(), &session_iso[..7])
    ))
}

/// The three path segments a `session_deltas.v1` partition is made of:
/// `market=<M>/period=<YYYY>/bucket=<NN>`, `NN` = `fnv1a64(instrument_id) %`
/// [`INTRADAY_DEFAULT_BUCKETS`] — the same hash and count
/// [`bars_partition_bucketed`] places an intraday bar by. One place, because the
/// writer builds the path, the row validator
/// (`crate::canonical::validate_partition`) rebuilds it from a row, and the chart's
/// reader (`stock_lake::session_deltas::partitions_for`) finds a ticker's years by
/// it.
pub fn session_deltas_partition_segment(
    market: &str,
    year_label: &str,
    instrument_id: &str,
) -> String {
    let bucket = fnv1a64(instrument_id) % u64::from(INTRADAY_DEFAULT_BUCKETS);
    format!(
        "{}/bucket={bucket:02}",
        canonical_partition_segment(market, year_label)
    )
}

/// Partition directory of one ticker's `session_deltas.v1` rows for the **year**
/// of their session, in its hash **bucket**
/// (`crate::canonical::SESSION_DELTAS_DATASET`).
///
/// ```text
/// lake/canonical/session_deltas/market=KR/period=2026/bucket=07
/// ```
///
/// Not the month grain of `volume_profiles`: the reader is the desk chart, which
/// reads **one ticker across years** (a daily page of three years, a monthly page
/// of a decade). A month partition holds every ticker of the market (KR ≈ 90k
/// rows), so a three-year daily page would decode ~35 of them for each new
/// ticker; a year-bucket partition holds ≈ 250 tickers × 250 sessions, so a page
/// reads 4–6 small files. The evening writer rewrites at most the 16 buckets of
/// the current year a day.
pub fn session_deltas_partition(
    market: MarketId,
    session_iso: &str,
    instrument_id: &str,
) -> Result<String, DomainError> {
    let period = canonical_period(session_iso)?;
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::SESSION_DELTAS_DATASET,
        session_deltas_partition_segment(market.code(), &period.label, instrument_id)
    ))
}

/// The `period=` grain of an `options_chain.v1` source: the **month** of the session for the
/// exchange's daily rows (`krx_open_api` — one call is a whole session's chain, a month ≈ 21
/// sessions of a few thousand series), the **day** for the intraday board snapshots
/// (`kis_option_board` — up to four answers every ten minutes, each a commit). `None` for a source
/// the dataset does not know.
pub fn options_chain_period_label(source_id: &str, session_iso: &str) -> Option<String> {
    if !is_iso_date(session_iso) {
        return None;
    }
    match source_id {
        crate::canonical::OPTIONS_SOURCE_KRX_DAILY => Some(session_iso[..7].to_string()),
        crate::canonical::OPTIONS_SOURCE_KIS_BOARD => Some(session_iso.to_string()),
        _ => None,
    }
}

/// The four path segments an `options_chain.v1` partition is made of:
/// `market=<M>/underlying=<U>/source=<source_id>/period=<P>`
/// ([`options_chain_period_label`]). One place, because the writer builds the path, the row
/// validator (`crate::canonical::validate_partition`) rebuilds it from a row and the desk's reader
/// (`stock_lake::options_chain`) finds a month by it. The source is a segment because the two
/// writers (the daily job, the collector's board poll) commit full snapshots of their own
/// partitions and must never rewrite each other's.
pub fn options_chain_partition_segment(
    market: &str,
    underlying: &str,
    source_id: &str,
    period_label: &str,
) -> String {
    format!("market={market}/underlying={underlying}/source={source_id}/period={period_label}")
}

/// Partition directory of the `options_chain.v1` rows of one underlying and source for the period
/// of `session_iso` (`crate::canonical::OPTIONS_CHAIN_DATASET`).
///
/// ```text
/// lake/canonical/options_chain/market=KR/underlying=K200/source=krx_open_api/period=2026-10
/// lake/canonical/options_chain/market=KR/underlying=K200/source=kis_option_board/period=2026-10-19
/// ```
pub fn options_chain_partition(
    market: MarketId,
    underlying: &str,
    source_id: &str,
    session_iso: &str,
) -> Result<String, DomainError> {
    let period = options_chain_period_label(source_id, session_iso).ok_or_else(|| {
        DomainError::InvalidField {
            field: "source_id".to_string(),
            reason: format!(
                "{source_id:?} with session {session_iso:?} — the source is one of {} and the \
                 session a YYYY-MM-DD date",
                crate::canonical::OPTIONS_SOURCES.join("|")
            ),
        }
    })?;
    if !crate::canonical::OPTIONS_UNDERLYINGS.contains(&underlying) {
        return Err(DomainError::InvalidField {
            field: "underlying".to_string(),
            reason: format!(
                "{underlying:?} is not one of {}",
                crate::canonical::OPTIONS_UNDERLYINGS.join("|")
            ),
        });
    }
    Ok(format!(
        "{LAKE_CANONICAL}/{}/{}",
        crate::canonical::OPTIONS_CHAIN_DATASET,
        options_chain_partition_segment(market.code(), underlying, source_id, &period)
    ))
}

/// Market segment of an events partition that belongs to no single market.
pub const MARKETWIDE: &str = "GLOBAL";

/// Dataset name of `features.v1` — the directory below [`LAKE_FEATURES`].
pub const FEATURES_DATASET: &str = "features";

/// `instrument_id` of a Korean market-scope feature row: a value about the whole
/// market (VKOSPI, the put/call ratio, program-trading net), not one listing.
pub const MARKET_SCOPE_KR: &str = "MKT:KR";
/// `instrument_id` of a US market-scope feature row.
pub const MARKET_SCOPE_US: &str = "MKT:US";

/// The market-scope `instrument_id` of `market`.
///
/// A closed pair, not a pattern: the runner reads market-scope features under
/// `MKT:<market of the instrument it is deciding on>`, so any other spelling is
/// a key nobody reads.
pub const fn market_scope_id(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => MARKET_SCOPE_KR,
        MarketId::Us => MARKET_SCOPE_US,
    }
}

/// The market a market-scope `instrument_id` names, or `None` for any other id.
pub fn market_of_scope_id(instrument_id: &str) -> Option<MarketId> {
    match instrument_id {
        MARKET_SCOPE_KR => Some(MarketId::Kr),
        MARKET_SCOPE_US => Some(MarketId::Us),
        _ => None,
    }
}

/// The UTC calendar month (`YYYY-MM`) of a nanosecond instant.
///
/// Public for the reason [`bars_period`] is: the writer builds the path from it
/// and the row validator ([`crate::feature_rows::validate_features_partition`])
/// rebuilds it, so the truncation rule exists once. UTC, not a market calendar:
/// the axis is the row's own instant, so a writer cannot place a row by the
/// wrong trading day and no time-zone table is needed — a reader maps its
/// `ts_ns` window to the UTC months it spans.
pub fn utc_month_label(ts_ns: i64) -> Result<String, DomainError> {
    if ts_ns <= 0 {
        return Err(DomainError::InvalidField {
            field: "ts_ns".to_string(),
            reason: format!("{ts_ns} is not a positive instant"),
        });
    }
    let (year, month, _) =
        crate::canonical::civil_from_days(crate::canonical::utc_day_of_instant(ts_ns));
    Ok(format!("{year:04}-{month:02}"))
}

/// `market=<M>/scope=MARKET/period=<YYYY-MM>` — a market-scope feature partition
/// below the dataset directory. One spelling, shared by the writer
/// ([`market_features_partition`]) and the row validator.
pub fn market_features_segment(market: MarketId, month_label: &str) -> String {
    format!("market={}/scope=MARKET/period={month_label}", market.code())
}

/// Partition directory of one market's market-scope features for the UTC month
/// of `ts_ns`.
///
/// ```text
/// lake/features/features/market=KR/scope=MARKET/period=2026-09
/// ```
///
/// Scope is a path segment because the two scopes are written on different
/// clocks. Market-scope rows arrive a few dozen at a time every few minutes
/// (~50k rows a month); instrument-scope rows, once a writer exists, arrive for
/// the whole universe at once. A generation is a snapshot of its partition, so
/// sharing one directory would make every five-minute market commit rewrite the
/// universe. Instrument-scope features live under `scope=INSTRUMENT`, one
/// directory per feature set ([`instrument_features_partition`]).
pub fn market_features_partition(market: MarketId, ts_ns: i64) -> Result<String, DomainError> {
    let month = utc_month_label(ts_ns)?;
    Ok(format!(
        "{LAKE_FEATURES}/{FEATURES_DATASET}/{}",
        market_features_segment(market, &month)
    ))
}

/// Separator between a feature set and the rest of an instrument-scope feature
/// id: `kr_est__o2_r01_data1` is feature `o2_r01_data1` of set `kr_est`.
///
/// Two underscores, because one is already the word separator inside both
/// halves. With a single `_` the set of `kr_est_x_y` would be `kr_est` or
/// `kr_est_x` depending on which sets exist, and one feature could be written
/// into two partitions; with `__` the id alone names its set.
pub const FEATURE_SET_SEPARATOR: &str = "__";

/// The feature set an instrument-scope `feature_id` belongs to: the text before
/// the first [`FEATURE_SET_SEPARATOR`], when that text is a set name
/// (`[a-z0-9]` words joined by single `_`, see [`is_feature_set`]) and a name
/// that does not start with `_` follows it. `None` for every other id — including every market-scope id in
/// use today, which are written without a set.
pub fn feature_set_of(feature_id: &str) -> Option<&str> {
    let (set, rest) = feature_id.split_once(FEATURE_SET_SEPARATOR)?;
    (is_feature_set(set) && !rest.is_empty() && !rest.starts_with('_')).then_some(set)
}

/// `[a-z0-9]+(_[a-z0-9]+)*` — a set name is one or more lowercase words joined by
/// single underscores, so it never contains the separator and never starts or
/// ends with `_`.
pub fn is_feature_set(set: &str) -> bool {
    !set.is_empty()
        && set.split('_').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Path value of the instrument scope (`scope=INSTRUMENT`).
pub const INSTRUMENT_SCOPE: &str = "INSTRUMENT";

/// `market=<M>/scope=INSTRUMENT/set=<set>/period=<YYYY-MM>` — an instrument-scope
/// feature partition below the dataset directory, shared by the writer
/// ([`instrument_features_partition`]) and the row validator.
pub fn instrument_features_segment(market: MarketId, set: &str, month_label: &str) -> String {
    format!(
        "market={}/scope={INSTRUMENT_SCOPE}/set={set}/period={month_label}",
        market.code()
    )
}

/// Partition directory of one market's instrument-scope features of one feature
/// set for the UTC month of `ts_ns` (`plan/DAT.md` DAT-24).
///
/// ```text
/// lake/features/features/market=KR/scope=INSTRUMENT/set=kr_est/period=2026-10
/// ```
///
/// Rows are keyed by the symbol-master id (`^(KR|US)-[0-9]{9}$`) and every row's
/// partition follows from the row alone: market = the id's namespace, set = the
/// feature id's prefix ([`feature_set_of`]), month = UTC month of `ts_ns`.
///
/// `set` is a path segment because instrument-scope rows arrive for a whole
/// universe at once, one collector at a time, on different clocks (a daily
/// estimate snapshot, a per-symbol history, an after-close ranking). A generation
/// is a snapshot of its partition, so one shared directory would make each
/// collector rewrite every other collector's month and race them on its CAS. One
/// set = one writer; the set count is bounded by the collectors that exist, so
/// this is not the per-symbol directory the lake forbids — `instrument_id` stays
/// a column.
pub fn instrument_features_partition(
    market: MarketId,
    set: &str,
    ts_ns: i64,
) -> Result<String, DomainError> {
    if !is_feature_set(set) {
        return Err(DomainError::InvalidField {
            field: "set".to_string(),
            reason: format!("{set:?} is not a feature set name ([a-z0-9]+(_[a-z0-9]+)*)"),
        });
    }
    let month = utc_month_label(ts_ns)?;
    Ok(format!(
        "{LAKE_FEATURES}/{FEATURES_DATASET}/{}",
        instrument_features_segment(market, set, &month)
    ))
}

/// `lake/canonical/bars/market=<M>/tf=<TF>` — everything above the period.
fn bars_prefix(market: MarketId, tf: Timeframe) -> String {
    format!(
        "{LAKE_CANONICAL}/bars/market={}/tf={}",
        market.code(),
        tf.code()
    )
}

/// FNV-1a 64-bit. Chosen because the bucket assignment has to be reproducible
/// across processes, languages and releases — a hasher with a random seed would
/// move an instrument to a different directory on every restart.
fn fnv1a64(value: &str) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// `YYYY-MM-DD` shape check: ten ASCII characters, digits everywhere except the
/// two separators. Calendar validity belongs to the trading-day calendar, not to
/// a path builder.
fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| match index {
        4 | 7 => *byte == b'-',
        _ => byte.is_ascii_digit(),
    })
}

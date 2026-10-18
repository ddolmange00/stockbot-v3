//! `session_deltas.v1` — one instrument's regular-session volume delta for one
//! session, by one method (owner decision 2026-10-18, "차트 CVD 창, 실측 · 근사 둘
//! 다"): what the desk chart's CVD pane reads for its daily, weekly and monthly
//! bars. One row per (market, ticker, session, method).
//!
//! # Keyed by the ticker
//!
//! As `volume_profiles.v1`: `instrument_id` is the raw ticker the `bars` dataset
//! is keyed by (`id_scheme` = [`ID_SCHEME_TICKER`]). One logical delta =
//! (market, ticker, session, method); a rebuild with other inputs (the lake's
//! minutes over an archive's 5-minute bars, a corrected day, a restated second)
//! is the next revision with `supersedes`, never an edit.
//!
//! # Two methods
//!
//! The span is `stock_data::volume_delta::Delta` (rule `rule`, the kernel's
//! `VOLUME_DELTA_RULE` the row was computed with):
//!
//! * [`SESSION_DELTA_APPROX_BARS`] — the session's regular-session bars signed by
//!   their polarity (`Delta::approximate`): `resolution` `M1` (the lake's
//!   minutes) or `M5` (a 5-minute archive), `side_source`
//!   [`SESSION_DELTA_SIDE_BAR_POLARITY`], `units` = bars folded, and
//!   `bars_volume` = those bars' volume — exactly `buy + sell + other` (> 0: a
//!   session without volume has no row).
//! * [`SESSION_DELTA_MEASURED_FLOW`] — the collector's per-second `trade_flow.v1`
//!   rows of the regular session, folded in time order (`Delta::push`):
//!   `resolution` `S1`, `side_source` the rows' own (one of
//!   [`SESSION_DELTA_FLOW_SIDE_SOURCES`], the values of
//!   `stock_stream::flow::SIDE_CCLD_DVSN` / `SIDE_BIVL_ASVL_DELTA`; a session
//!   whose seconds carry more than one is not written), `units` = seconds
//!   folded, and `bars_volume` = the same session's lake `M1` regular bars of the
//!   ticker (> 0). The socket may have missed prints, so the span can hold less
//!   volume than the bars: the reader computes the coverage
//!   `(buy + sell + other) / bars_volume`; the dataset sets no threshold.
//!
//! # The path
//!
//! `path_high ≥ 0 ≥ path_low` are the running `buy − sell` extremes inside the
//! session from 0 at its start, the net between them. Since the running sum is
//! the buy so far minus the sell so far, `path_high ≤ buy` and
//! `path_low ≥ −sell` as well.
//!
//! # Units' instants
//!
//! `first_unit_ns`/`last_unit_ns` are the first and last bar start (or second),
//! both on the session's market-local day.
//!
//! # Clocks
//!
//! `available_at_ns` = when the delta became knowable to this system (not before
//! its last unit); `ingested_at_ns` = our commit. A backfill of an old session is
//! available at the backfill, not at the session.
//!
//! # Partitioned by year and bucket
//!
//! `market=<M>/period=<YYYY of session_date>/bucket=<NN>`
//! (`crate::lake::session_deltas_partition`), `NN` the bars' hash bucket of the
//! ticker: the reader is the chart, which reads one ticker across years (module
//! doc there).

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray, UInt32Array};

use super::{
    ID_SCHEME_TICKER, Lineage, at_row, batch, codes, column, date32, date32_to_iso, i64, invalid,
    local_day_of_instant, logical_key, number, opt_text, opt_utf8, require_quality, require_rows,
    require_text, require_ticker, text, u32, utf8, validate_revision,
};
use crate::arrow_schema::session_deltas_schema;
use crate::error::DomainError;
use crate::market::MarketId;
use crate::quality::Quality;

/// Dataset name of `session_deltas.v1`.
pub const SESSION_DELTAS_DATASET: &str = "session_deltas";
/// `method` of a delta approximated from bars by their polarity (module doc, "Two methods").
pub const SESSION_DELTA_APPROX_BARS: &str = "APPROX_BARS";
/// `method` of a delta measured from the per-second trade flow.
pub const SESSION_DELTA_MEASURED_FLOW: &str = "MEASURED_FLOW";
/// Every `method`.
pub const SESSION_DELTA_METHODS: [&str; 2] =
    [SESSION_DELTA_APPROX_BARS, SESSION_DELTA_MEASURED_FLOW];
/// The bars an approximate delta may be built from, coarsest first.
pub const SESSION_DELTA_BAR_RESOLUTIONS: [&str; 2] = ["M5", "M1"];
/// `resolution` of a measured delta: one unit per second.
pub const SESSION_DELTA_FLOW_RESOLUTION: &str = "S1";
/// `side_source` of an approximate delta: the bar's polarity.
pub const SESSION_DELTA_SIDE_BAR_POLARITY: &str = "BAR_POLARITY";
/// `side_source` of a measured delta: how the feed's side was read — the values
/// of `stock_stream::flow::SIDE_CCLD_DVSN` and `SIDE_BIVL_ASVL_DELTA`.
pub const SESSION_DELTA_FLOW_SIDE_SOURCES: [&str; 2] = ["CCLD_DVSN", "BIVL_ASVL_DELTA"];

/// One session delta (`session_deltas.v1`, [`SESSION_DELTAS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDeltaRow<'a> {
    /// Immutable row identity ([`session_delta_id`]).
    pub delta_id: &'a str,
    /// `KR` · `US`.
    pub market: &'a str,
    /// The raw ticker.
    pub instrument_id: &'a str,
    /// Always [`ID_SCHEME_TICKER`].
    pub id_scheme: &'a str,
    /// The market-local session.
    pub session_date: i32,
    /// One of [`SESSION_DELTA_METHODS`].
    pub method: &'a str,
    /// `M1` · `M5` (approximate) or `S1` (measured).
    pub resolution: &'a str,
    /// How the side was read (module doc, "Two methods").
    pub side_source: &'a str,
    /// Buy volume.
    pub buy_volume: i64,
    /// Sell volume.
    pub sell_volume: i64,
    /// Volume of no side.
    pub other_volume: i64,
    /// Highest running `buy − sell` inside the session (≥ 0).
    pub path_high: i64,
    /// Lowest running `buy − sell` inside the session (≤ 0).
    pub path_low: i64,
    /// Bars or seconds folded (≥ 1).
    pub units: u32,
    /// The session's regular-session minute-bar volume the span is compared with.
    pub bars_volume: i64,
    /// First unit's start.
    pub first_unit_ns: i64,
    /// Last unit's start.
    pub last_unit_ns: i64,
    /// The kernel rule the row was computed with (`VOLUME_DELTA_RULE`).
    pub rule: &'a str,
    /// Provider id of the input (`lake_m1`, `creon_kr_5m`, `trade_flow`).
    pub source_id: &'a str,
    /// The input read (the lake generations, the archive and its fetch).
    pub source_revision: &'a str,
    /// When the delta became knowable.
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
    /// `HEALTHY` or `DEGRADED`.
    pub quality: &'a str,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `delta_id` this row restates.
    pub supersedes: Option<&'a str>,
}

/// The `delta_id` of a row: market, ticker, session, method and revision.
pub fn session_delta_id(
    market: &str,
    instrument_id: &str,
    session_iso: &str,
    method: &str,
    revision: u32,
) -> String {
    format!("{market}:{instrument_id}:{session_iso}:{method}:r{revision}")
}

/// Validates one `session_deltas.v1` row.
pub fn validate_session_delta_row(row: &SessionDeltaRow<'_>) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    require_ticker("instrument_id", row.instrument_id)?;
    if row.id_scheme != ID_SCHEME_TICKER {
        return Err(invalid(
            "id_scheme",
            format!(
                "{:?} — a session_deltas row is keyed by the ticker ({ID_SCHEME_TICKER})",
                row.id_scheme
            ),
        ));
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    let (resolution_ok, side_ok) = match row.method {
        SESSION_DELTA_APPROX_BARS => (
            SESSION_DELTA_BAR_RESOLUTIONS.contains(&row.resolution),
            row.side_source == SESSION_DELTA_SIDE_BAR_POLARITY,
        ),
        SESSION_DELTA_MEASURED_FLOW => (
            row.resolution == SESSION_DELTA_FLOW_RESOLUTION,
            SESSION_DELTA_FLOW_SIDE_SOURCES.contains(&row.side_source),
        ),
        other => {
            return Err(invalid(
                "method",
                format!(
                    "unknown method {other:?} (one of {})",
                    codes(&SESSION_DELTA_METHODS)
                ),
            ));
        }
    };
    if !resolution_ok {
        return Err(invalid(
            "resolution",
            format!(
                "{:?} with method {} — {SESSION_DELTA_APPROX_BARS} is at {}, \
                 {SESSION_DELTA_MEASURED_FLOW} at {SESSION_DELTA_FLOW_RESOLUTION}",
                row.resolution,
                row.method,
                codes(&SESSION_DELTA_BAR_RESOLUTIONS)
            ),
        ));
    }
    if !side_ok {
        return Err(invalid(
            "side_source",
            format!(
                "{:?} with method {} — {SESSION_DELTA_APPROX_BARS} reads \
                 {SESSION_DELTA_SIDE_BAR_POLARITY}, {SESSION_DELTA_MEASURED_FLOW} one of {}",
                row.side_source,
                row.method,
                codes(&SESSION_DELTA_FLOW_SIDE_SOURCES)
            ),
        ));
    }
    for (field, volume) in [
        ("buy_volume", row.buy_volume),
        ("sell_volume", row.sell_volume),
        ("other_volume", row.other_volume),
    ] {
        if volume < 0 {
            return Err(invalid(field, format!("{volume} < 0")));
        }
    }
    let total = row
        .buy_volume
        .checked_add(row.sell_volume)
        .and_then(|sum| sum.checked_add(row.other_volume))
        .ok_or_else(|| invalid("other_volume", "buy + sell + other leaves i64"))?;
    // Both sides are non-negative, so the net cannot leave i64.
    let net = row.buy_volume - row.sell_volume;
    if row.path_high < 0 || row.path_high > row.buy_volume {
        return Err(invalid(
            "path_high",
            format!(
                "{} — the running high is within 0..=buy ({})",
                row.path_high, row.buy_volume
            ),
        ));
    }
    if row.path_low > 0 || row.path_low < -row.sell_volume {
        return Err(invalid(
            "path_low",
            format!(
                "{} — the running low is within -sell ({})..=0",
                row.path_low, row.sell_volume
            ),
        ));
    }
    if net < row.path_low || net > row.path_high {
        return Err(invalid(
            "path_high",
            format!(
                "the net {net} is outside the path {}..={}",
                row.path_low, row.path_high
            ),
        ));
    }
    if row.units == 0 {
        return Err(invalid("units", "a delta folds at least one unit"));
    }
    if row.bars_volume <= 0 {
        return Err(invalid(
            "bars_volume",
            format!(
                "{} — a delta is compared with a session that traded",
                row.bars_volume
            ),
        ));
    }
    if row.method == SESSION_DELTA_APPROX_BARS && row.bars_volume != total {
        return Err(invalid(
            "bars_volume",
            format!(
                "{} — an approximate delta signs exactly its bars' volume ({total})",
                row.bars_volume
            ),
        ));
    }
    if row.first_unit_ns > row.last_unit_ns {
        return Err(invalid("last_unit_ns", "before the first unit"));
    }
    for (field, ns) in [
        ("first_unit_ns", row.first_unit_ns),
        ("last_unit_ns", row.last_unit_ns),
    ] {
        if local_day_of_instant(market, ns) != i64::from(row.session_date) {
            return Err(invalid(
                field,
                format!("is not on the session {session_iso} (market-local)"),
            ));
        }
    }
    require_text("rule", row.rule)?;
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    if row.available_at_ns < row.last_unit_ns {
        return Err(invalid("available_at_ns", "knowable before its last unit"));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    let quality = require_quality("quality", row.quality)?;
    if !matches!(quality, Quality::Healthy | Quality::Degraded) {
        return Err(invalid(
            "quality",
            format!("{:?} — a stored delta is HEALTHY or DEGRADED", row.quality),
        ));
    }
    validate_revision(row.delta_id, row.revision, row.supersedes)?;
    let expected = session_delta_id(
        row.market,
        row.instrument_id,
        &session_iso,
        row.method,
        row.revision,
    );
    if row.delta_id != expected {
        return Err(invalid(
            "delta_id",
            format!(
                "{:?} — the row's own fields make {expected:?}",
                row.delta_id
            ),
        ));
    }
    Ok(())
}

/// One delta of one ticker's session by one method, without the revision.
pub(super) fn session_delta_logical_key(row: &SessionDeltaRow<'_>) -> String {
    logical_key(&[
        row.market,
        row.instrument_id,
        &row.session_date.to_string(),
        row.method,
    ])
}

pub(super) struct SessionDeltaColumns<'a> {
    delta_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    id_scheme: &'a StringArray,
    session_date: &'a Date32Array,
    method: &'a StringArray,
    resolution: &'a StringArray,
    side_source: &'a StringArray,
    buy_volume: &'a Int64Array,
    sell_volume: &'a Int64Array,
    other_volume: &'a Int64Array,
    path_high: &'a Int64Array,
    path_low: &'a Int64Array,
    units: &'a UInt32Array,
    bars_volume: &'a Int64Array,
    first_unit_ns: &'a Int64Array,
    last_unit_ns: &'a Int64Array,
    rule: &'a StringArray,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> SessionDeltaColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(SessionDeltaColumns {
            delta_id: column(batch, "delta_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            id_scheme: column(batch, "id_scheme")?,
            session_date: column(batch, "session_date")?,
            method: column(batch, "method")?,
            resolution: column(batch, "resolution")?,
            side_source: column(batch, "side_source")?,
            buy_volume: column(batch, "buy_volume")?,
            sell_volume: column(batch, "sell_volume")?,
            other_volume: column(batch, "other_volume")?,
            path_high: column(batch, "path_high")?,
            path_low: column(batch, "path_low")?,
            units: column(batch, "units")?,
            bars_volume: column(batch, "bars_volume")?,
            first_unit_ns: column(batch, "first_unit_ns")?,
            last_unit_ns: column(batch, "last_unit_ns")?,
            rule: column(batch, "rule")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    pub(super) fn row(&self, index: usize) -> Result<SessionDeltaRow<'a>, DomainError> {
        Ok(SessionDeltaRow {
            delta_id: text(self.delta_id, index, "delta_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            id_scheme: text(self.id_scheme, index, "id_scheme")?,
            session_date: number(self.session_date, index, "session_date")?,
            method: text(self.method, index, "method")?,
            resolution: text(self.resolution, index, "resolution")?,
            side_source: text(self.side_source, index, "side_source")?,
            buy_volume: number(self.buy_volume, index, "buy_volume")?,
            sell_volume: number(self.sell_volume, index, "sell_volume")?,
            other_volume: number(self.other_volume, index, "other_volume")?,
            path_high: number(self.path_high, index, "path_high")?,
            path_low: number(self.path_low, index, "path_low")?,
            units: number(self.units, index, "units")?,
            bars_volume: number(self.bars_volume, index, "bars_volume")?,
            first_unit_ns: number(self.first_unit_ns, index, "first_unit_ns")?,
            last_unit_ns: number(self.last_unit_ns, index, "last_unit_ns")?,
            rule: text(self.rule, index, "rule")?,
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            quality: text(self.quality, index, "quality")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
        })
    }
}

/// Hands every row of a committed `session_deltas.v1` batch to `visit`, in batch
/// order, after the same per-row validation a commit runs — the reader's side (a
/// row that no longer validates is an error, never skipped).
pub fn visit_session_delta_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&SessionDeltaRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = SessionDeltaColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_session_delta_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of a `session_deltas.v1` batch.
pub fn validate_session_deltas_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_session_deltas_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `session_deltas.v1` batch of one commit request,
/// plus one row per (logical delta, revision) and in-request lineage.
pub fn validate_session_deltas_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = SessionDeltaColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_session_delta_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.delta_id,
                session_delta_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("delta_id")
}

/// Encodes `session_deltas.v1` rows (validated first, then as a batch).
pub fn session_deltas_batch(rows: &[SessionDeltaRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_session_delta_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns = vec![
        utf8(rows.iter().map(|row| row.delta_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.id_scheme)),
        date32(rows.iter().map(|row| row.session_date)),
        utf8(rows.iter().map(|row| row.method)),
        utf8(rows.iter().map(|row| row.resolution)),
        utf8(rows.iter().map(|row| row.side_source)),
        i64(rows.iter().map(|row| row.buy_volume)),
        i64(rows.iter().map(|row| row.sell_volume)),
        i64(rows.iter().map(|row| row.other_volume)),
        i64(rows.iter().map(|row| row.path_high)),
        i64(rows.iter().map(|row| row.path_low)),
        u32(rows.iter().map(|row| row.units)),
        i64(rows.iter().map(|row| row.bars_volume)),
        i64(rows.iter().map(|row| row.first_unit_ns)),
        i64(rows.iter().map(|row| row.last_unit_ns)),
        utf8(rows.iter().map(|row| row.rule)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        utf8(rows.iter().map(|row| row.quality)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
    ];
    let encoded = batch(session_deltas_schema(), columns)?;
    validate_session_deltas_batch(&encoded)?;
    Ok(encoded)
}

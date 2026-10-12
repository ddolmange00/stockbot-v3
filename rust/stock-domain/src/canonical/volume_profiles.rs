//! `volume_profiles.v1` — one instrument's regular-session volume at price for
//! one session (STR-32 §1-1 E2, the stored session profiles the level engine's
//! windows merge; lead 46 2026-10-13, shape (C): one row per instrument-session).
//!
//! # Keyed by the ticker
//!
//! As `daily_values.v1`: `instrument_id` is the raw ticker the `bars` dataset is
//! keyed by (`id_scheme` = [`ID_SCHEME_TICKER`]) — the profile is built from
//! those very bars. One logical profile = (market, ticker, session); a rebuild
//! with other bars (the lake's minutes over an archive's 5-minute bars, a
//! corrected day) is the next revision with `supersedes`, never an edit.
//!
//! # Grid
//!
//! Bin `i` covers the raw prices `[i × bin_width, (i + 1) × bin_width)` at
//! `price_scale` (`stock_data::structure::volume_profile`). The writer's
//! `bin_width` is the market tick at the session's high, so any window grid (a
//! multiple of the tick at a higher high) rebins the session exactly.
//! `volumes[k]` is bin `first_bin + k`; every item is a non-negative integer,
//! at most [`VOLUME_PROFILE_MAX_BINS`] of them, summing to `total_volume`
//! (> 0 — a session without volume has no profile), and the grid's top edge
//! `(first_bin + len) × bin_width` fits `i64`.
//!
//! # Bars
//!
//! [`VOLUME_PROFILE_BAR_SOURCES`]: `M1` (the lake's minutes) or `M5` (a 5-minute
//! archive). Regular session only (owner 2026-10-12 15:1x: the kernels'
//! volume is the regular session's) — the extended hours are not in a profile.
//! `first_bar_ns`/`last_bar_ns` are the first and last bar starts, both on the
//! session's market-local day.
//!
//! # Clocks
//!
//! `available_at_ns` = when the profile became knowable to this system (not
//! before its last bar); `ingested_at_ns` = our commit. A backfill of an old
//! session is available at the backfill, not at the session.
//!
//! # Partitioned by month
//!
//! `market=<M>/period=<YYYY-MM of session_date>`
//! (`crate::lake::volume_profiles_partition`), as `investor_flows.v1`: a commit
//! is a full snapshot of its partition, and the daily writer adds one session.

use arrow::array::{
    Array, ArrayRef, Date32Array, Int64Array, ListArray, RecordBatch, StringArray, UInt8Array,
    UInt32Array,
};
use arrow::datatypes::Int64Type;
use std::sync::Arc;

use super::{
    ID_SCHEME_TICKER, Lineage, at_row, batch, codes, column, date32, date32_to_iso, i64, invalid,
    local_day_of_instant, logical_key, number, opt_text, opt_utf8, require_quality, require_rows,
    require_text, require_ticker, text, u32, utf8, validate_revision,
};
use crate::arrow_schema::volume_profiles_schema;
use crate::error::DomainError;
use crate::market::MarketId;
use crate::numeric::MAX_SCALE;
use crate::quality::Quality;

/// Dataset name of `volume_profiles.v1`.
pub const VOLUME_PROFILES_DATASET: &str = "volume_profiles";
/// The bars a profile may be built from (module doc, "Bars").
pub const VOLUME_PROFILE_BAR_SOURCES: [&str; 2] = ["M1", "M5"];
/// Most bins one profile may hold — the kernel's own bound
/// (`stock_data::structure::volume_profile::MAX_BINS`).
pub const VOLUME_PROFILE_MAX_BINS: usize = 1_000_000;

/// One session profile (`volume_profiles.v1`, [`VOLUME_PROFILES_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeProfileRow<'a> {
    /// Immutable row identity ([`volume_profile_id`]).
    pub profile_id: &'a str,
    /// `KR` · `US`.
    pub market: &'a str,
    /// The raw ticker.
    pub instrument_id: &'a str,
    /// Always [`ID_SCHEME_TICKER`].
    pub id_scheme: &'a str,
    /// The market-local session.
    pub session_date: i32,
    /// One of [`VOLUME_PROFILE_BAR_SOURCES`].
    pub bar_source: &'a str,
    /// Scale of the grid's prices.
    pub price_scale: u8,
    /// Bin width in raw ticks at `price_scale`.
    pub bin_width: i64,
    /// Index of `volumes[0]`.
    pub first_bin: i64,
    /// Volume per bin from `first_bin` up.
    pub volumes: &'a [i64],
    /// Σ `volumes`.
    pub total_volume: i64,
    /// Bars folded in.
    pub session_bars: u32,
    /// First bar's start.
    pub first_bar_ns: i64,
    /// Last bar's start.
    pub last_bar_ns: i64,
    /// Provider id of the bars (`lake_m1`, `creon_kr_5m`, …).
    pub source_id: &'a str,
    /// The input read (the lake generation, the archive and its fetch).
    pub source_revision: &'a str,
    /// When the profile became knowable.
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
    /// `HEALTHY` or `DEGRADED` (a session the writer could not read whole).
    pub quality: &'a str,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `profile_id` this row restates.
    pub supersedes: Option<&'a str>,
}

/// The `profile_id` of a row: market, ticker, session and revision.
pub fn volume_profile_id(
    market: &str,
    instrument_id: &str,
    session_iso: &str,
    revision: u32,
) -> String {
    format!("{market}:{instrument_id}:{session_iso}:r{revision}")
}

/// Validates one `volume_profiles.v1` row.
pub fn validate_volume_profile_row(row: &VolumeProfileRow<'_>) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    require_ticker("instrument_id", row.instrument_id)?;
    if row.id_scheme != ID_SCHEME_TICKER {
        return Err(invalid(
            "id_scheme",
            format!(
                "{:?} — a volume_profiles row is keyed by the ticker ({ID_SCHEME_TICKER})",
                row.id_scheme
            ),
        ));
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    if !VOLUME_PROFILE_BAR_SOURCES.contains(&row.bar_source) {
        return Err(invalid(
            "bar_source",
            format!(
                "unknown bar source {:?} (one of {})",
                row.bar_source,
                codes(&VOLUME_PROFILE_BAR_SOURCES)
            ),
        ));
    }
    if row.price_scale > MAX_SCALE {
        return Err(invalid(
            "price_scale",
            format!("{} exceeds MAX_SCALE {MAX_SCALE}", row.price_scale),
        ));
    }
    if row.bin_width <= 0 {
        return Err(invalid(
            "bin_width",
            format!("{} is not positive", row.bin_width),
        ));
    }
    if row.first_bin < 0 {
        return Err(invalid(
            "first_bin",
            format!("{} is below price zero", row.first_bin),
        ));
    }
    if row.volumes.is_empty() || row.volumes.len() > VOLUME_PROFILE_MAX_BINS {
        return Err(invalid(
            "volumes",
            format!("{} bins (1..={VOLUME_PROFILE_MAX_BINS})", row.volumes.len()),
        ));
    }
    let top = i64::try_from(row.volumes.len())
        .ok()
        .and_then(|len| row.first_bin.checked_add(len))
        .and_then(|end| end.checked_mul(row.bin_width));
    if top.is_none() {
        return Err(invalid(
            "volumes",
            format!(
                "the grid's top edge ({} + {}) × {} leaves i64",
                row.first_bin,
                row.volumes.len(),
                row.bin_width
            ),
        ));
    }
    let mut sum: i64 = 0;
    for (k, &v) in row.volumes.iter().enumerate() {
        if v < 0 {
            return Err(invalid("volumes", format!("bin {k} holds {v} < 0")));
        }
        sum = sum
            .checked_add(v)
            .ok_or_else(|| invalid("volumes", "the sum leaves i64"))?;
    }
    if row.total_volume <= 0 || sum != row.total_volume {
        return Err(invalid(
            "total_volume",
            format!(
                "{} — the bins sum to {sum}, and a profile holds some volume",
                row.total_volume
            ),
        ));
    }
    if row.session_bars == 0 {
        return Err(invalid(
            "session_bars",
            "a profile is built from at least one bar",
        ));
    }
    if row.first_bar_ns > row.last_bar_ns {
        return Err(invalid("last_bar_ns", "before the first bar"));
    }
    for (field, ns) in [
        ("first_bar_ns", row.first_bar_ns),
        ("last_bar_ns", row.last_bar_ns),
    ] {
        if local_day_of_instant(market, ns) != i64::from(row.session_date) {
            return Err(invalid(
                field,
                format!("is not on the session {session_iso} (market-local)"),
            ));
        }
    }
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    if row.available_at_ns < row.last_bar_ns {
        return Err(invalid("available_at_ns", "knowable before its last bar"));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    let quality = require_quality("quality", row.quality)?;
    if !matches!(quality, Quality::Healthy | Quality::Degraded) {
        return Err(invalid(
            "quality",
            format!(
                "{:?} — a stored profile is HEALTHY or DEGRADED",
                row.quality
            ),
        ));
    }
    validate_revision(row.profile_id, row.revision, row.supersedes)?;
    let expected = volume_profile_id(row.market, row.instrument_id, &session_iso, row.revision);
    if row.profile_id != expected {
        return Err(invalid(
            "profile_id",
            format!(
                "{:?} — the row's own fields make {expected:?}",
                row.profile_id
            ),
        ));
    }
    Ok(())
}

/// One profile of one ticker's session, without the revision.
pub(super) fn volume_profile_logical_key(row: &VolumeProfileRow<'_>) -> String {
    logical_key(&[row.market, row.instrument_id, &row.session_date.to_string()])
}

pub(super) struct VolumeProfileColumns<'a> {
    profile_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    id_scheme: &'a StringArray,
    session_date: &'a Date32Array,
    bar_source: &'a StringArray,
    price_scale: &'a UInt8Array,
    bin_width: &'a Int64Array,
    first_bin: &'a Int64Array,
    volumes: &'a ListArray,
    volume_items: &'a Int64Array,
    total_volume: &'a Int64Array,
    session_bars: &'a UInt32Array,
    first_bar_ns: &'a Int64Array,
    last_bar_ns: &'a Int64Array,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> VolumeProfileColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        let volumes: &'a ListArray = column(batch, "volumes")?;
        let volume_items = volumes
            .values()
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or_else(|| invalid("volumes", "list items are not Int64"))?;
        Ok(VolumeProfileColumns {
            profile_id: column(batch, "profile_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            id_scheme: column(batch, "id_scheme")?,
            session_date: column(batch, "session_date")?,
            bar_source: column(batch, "bar_source")?,
            price_scale: column(batch, "price_scale")?,
            bin_width: column(batch, "bin_width")?,
            first_bin: column(batch, "first_bin")?,
            volumes,
            volume_items,
            total_volume: column(batch, "total_volume")?,
            session_bars: column(batch, "session_bars")?,
            first_bar_ns: column(batch, "first_bar_ns")?,
            last_bar_ns: column(batch, "last_bar_ns")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    fn volumes_at(&self, index: usize) -> Result<&'a [i64], DomainError> {
        if self.volumes.is_null(index) {
            return Err(invalid("volumes", "NULL in a non-nullable column"));
        }
        let offsets = self.volumes.value_offsets();
        let (start, end) = (offsets[index], offsets[index + 1]);
        let (start, end) = (
            usize::try_from(start).map_err(|_| invalid("volumes", "negative list offset"))?,
            usize::try_from(end).map_err(|_| invalid("volumes", "negative list offset"))?,
        );
        if let Some(nulls) = self.volume_items.nulls()
            && (start..end).any(|k| nulls.is_null(k))
        {
            return Err(invalid("volumes", "a NULL bin — every bin holds a volume"));
        }
        Ok(&self.volume_items.values()[start..end])
    }

    pub(super) fn row(&self, index: usize) -> Result<VolumeProfileRow<'a>, DomainError> {
        Ok(VolumeProfileRow {
            profile_id: text(self.profile_id, index, "profile_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            id_scheme: text(self.id_scheme, index, "id_scheme")?,
            session_date: number(self.session_date, index, "session_date")?,
            bar_source: text(self.bar_source, index, "bar_source")?,
            price_scale: number(self.price_scale, index, "price_scale")?,
            bin_width: number(self.bin_width, index, "bin_width")?,
            first_bin: number(self.first_bin, index, "first_bin")?,
            volumes: self.volumes_at(index)?,
            total_volume: number(self.total_volume, index, "total_volume")?,
            session_bars: number(self.session_bars, index, "session_bars")?,
            first_bar_ns: number(self.first_bar_ns, index, "first_bar_ns")?,
            last_bar_ns: number(self.last_bar_ns, index, "last_bar_ns")?,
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

/// Hands every row of a committed `volume_profiles.v1` batch to `visit`, in
/// batch order, after the same per-row validation a commit runs — the reader's
/// side (a row that no longer validates is an error, never skipped).
pub fn visit_volume_profile_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&VolumeProfileRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = VolumeProfileColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_volume_profile_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of a `volume_profiles.v1` batch.
pub fn validate_volume_profiles_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_volume_profiles_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `volume_profiles.v1` batch of one commit
/// request, plus one row per (logical profile, revision) and in-request
/// lineage.
pub fn validate_volume_profiles_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = VolumeProfileColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_volume_profile_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.profile_id,
                volume_profile_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("profile_id")
}

/// Encodes `volume_profiles.v1` rows (validated first, then as a batch).
pub fn volume_profiles_batch(rows: &[VolumeProfileRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_volume_profile_row(row).map_err(|err| at_row(index, err))?;
    }
    let volumes: ArrayRef = Arc::new(ListArray::from_iter_primitive::<Int64Type, _, _>(
        rows.iter()
            .map(|row| Some(row.volumes.iter().copied().map(Some))),
    ));
    let columns = vec![
        utf8(rows.iter().map(|row| row.profile_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.id_scheme)),
        date32(rows.iter().map(|row| row.session_date)),
        utf8(rows.iter().map(|row| row.bar_source)),
        Arc::new(UInt8Array::from_iter_values(
            rows.iter().map(|row| row.price_scale),
        )) as ArrayRef,
        i64(rows.iter().map(|row| row.bin_width)),
        i64(rows.iter().map(|row| row.first_bin)),
        volumes,
        i64(rows.iter().map(|row| row.total_volume)),
        u32(rows.iter().map(|row| row.session_bars)),
        i64(rows.iter().map(|row| row.first_bar_ns)),
        i64(rows.iter().map(|row| row.last_bar_ns)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        utf8(rows.iter().map(|row| row.quality)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
    ];
    let encoded = batch(volume_profiles_schema(), columns)?;
    validate_volume_profiles_batch(&encoded)?;
    Ok(encoded)
}

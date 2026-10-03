//! Row rules of `features.v1` — feature values committed under `lake/features`
//! (`plan/DAT.md` DAT-22).
//!
//! [`crate::arrow_schema::features_schema`] owns the columns and
//! [`crate::feature::FeatureValueKind`] the value vocabulary; this module owns
//! what one row has to be before a writer may commit it — the split
//! [`crate::canonical`] uses for the source datasets. The lake runs it at the
//! commit boundary (`stock_lake::schema::validate_rows`), so a Python job and a
//! Rust writer meet the same rules.
//!
//! * **Identity.** `instrument_id` is a canonical symbol-master id
//!   (`^(KR|US)-[0-9]{9}$`) or exactly one of the two market-scope ids
//!   ([`crate::lake::MARKET_SCOPE_KR`], [`crate::lake::MARKET_SCOPE_US`]).
//!   `feature_id` is `[a-z0-9_]+` — the rule of the feature registry's
//!   `FeatureId`, so every committed id is one the registry can name.
//!   `feature_version` is `major.minor.patch` without leading zeros, so one
//!   version has one spelling.
//! * **One value column per kind.** `RATIO`/`STAT`/`PROB` use `value`;
//!   `PRICE`/`MONEY`/`QTY` use `value_raw` + `value_scale` (IN-0012 P1-3). The
//!   other columns are NULL, a float is finite and a probability is in `[0, 1]`.
//!   A value stated from zero observations is not a value (`sample_n >= 1` when
//!   present).
//! * **Quality is what the writer states.** A row with a value is `HEALTHY` or
//!   `DEGRADED`; a row without one is `MISSING` or `UNSUPPORTED` — never a `0.0`
//!   in its place. `STALE` is the reader's judgement at decision time from the
//!   row's own clocks (`ts_ns`, `available_at_ns`), and a provider conflict is not
//!   a row of this dataset: the collector writes no row for it and records why in
//!   its job manifest. A row stamped `STALE` or `CONFLICTED` is therefore refused
//!   (contract agreed with the runtime owner, 2026-09-24).
//! * **Clocks.** `2000-01-01 <= ts_ns <= available_at_ns < 2100-01-01` (UTC): a
//!   value cannot be known before the moment it describes, and a timestamp in
//!   seconds or an "unknown" placeholder is not an instant.
//! * **Append-only observations.** One `(instrument_id, ts_ns, feature_id,
//!   feature_version)` has one value. Within a commit a key appears once — an
//!   identical resend is one fact, which the lake's commit collapses — and one
//!   feature version has one `value_kind`. A restatement of the same
//!   instant (preliminary → final) cannot be represented: the first receipt stands.
//!   `feature_version` is the feature's meaning, never a data revision. Across
//!   commits the writer merges onto the committed generation (a generation is a
//!   snapshot of its partition); [`validate_features_append`] refuses a next
//!   generation that drops or changes a committed row, and the Python binding runs it
//!   on every commit.
//!
//! Placement ([`validate_features_partition`]): a market-scope row lives in
//! [`crate::lake::market_features_partition`], an instrument-scope row (canonical
//! id, feature id `<set>__<name>`) in [`crate::lake::instrument_features_partition`]
//! — `plan/DAT.md` DAT-24, observe-only symbol data.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use arrow::array::{
    ArrayRef, Float64Array, Int32Array, Int64Array, RecordBatch, StringArray, UInt8Array,
};

use crate::arrow_schema::features_schema;
use crate::canonical::{
    at_row, batch, codes, column, i64, invalid, is_canonical_instrument_id, number, opt_i32,
    opt_i64, opt_number, opt_u8, require_rows, text, utf8,
};
use crate::error::DomainError;
use crate::feature::FeatureValueKind;
use crate::lake::{MARKET_SCOPE_KR, MARKET_SCOPE_US, market_of_scope_id};
use crate::market::MarketId;
use crate::numeric::MAX_SCALE;
use crate::quality::Quality;

/// 2000-01-01T00:00:00Z — the earliest instant a row may name.
pub const MIN_INSTANT_NS: i64 = 946_684_800_000_000_000;
/// 2100-01-01T00:00:00Z — every clock of a row is before it.
pub const MAX_INSTANT_NS: i64 = 4_102_444_800_000_000_000;

/// One `features.v1` row, borrowed from its Arrow arrays or from the writer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeatureRow<'a> {
    /// Canonical id or a market-scope id (`MKT:KR`, `MKT:US`).
    pub instrument_id: &'a str,
    /// The moment the value describes — the source's observation time.
    pub ts_ns: i64,
    /// `[a-z0-9_]+`.
    pub feature_id: &'a str,
    /// `major.minor.patch` of the feature's meaning.
    pub feature_version: &'a str,
    /// [`FeatureValueKind`] code.
    pub value_kind: &'a str,
    /// Float value (`RATIO`/`STAT`/`PROB`).
    pub value: Option<f64>,
    /// Integer value (`PRICE`/`MONEY`/`QTY`).
    pub value_raw: Option<i64>,
    /// Decimal scale of `value_raw`.
    pub value_scale: Option<u8>,
    /// Observations behind the value, when meaningful.
    pub sample_n: Option<i32>,
    /// Producer confidence in `[0, 1]`, when it states one.
    pub confidence: Option<f64>,
    /// When the value became knowable — the writer's receipt time.
    pub available_at_ns: i64,
    /// [`Quality`] code.
    pub quality: &'a str,
}

impl FeatureRow<'_> {
    /// Same row, float columns compared by bits — `-0.0` and `0.0` are two rows
    /// to the lake (it compares the rendered values), so they are two here too.
    fn same_as(&self, other: &FeatureRow<'_>) -> bool {
        let bits = |v: Option<f64>| v.map(f64::to_bits);
        self.instrument_id == other.instrument_id
            && self.ts_ns == other.ts_ns
            && self.feature_id == other.feature_id
            && self.feature_version == other.feature_version
            && self.value_kind == other.value_kind
            && bits(self.value) == bits(other.value)
            && self.value_raw == other.value_raw
            && self.value_scale == other.value_scale
            && self.sample_n == other.sample_n
            && bits(self.confidence) == bits(other.confidence)
            && self.available_at_ns == other.available_at_ns
            && self.quality == other.quality
    }
}

/// `[a-z0-9_]+` — the feature registry's id rule (`stock_data::feature_registry::FeatureId`).
pub fn is_feature_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `major.minor.patch`: three decimal `u32` parts, each `0` or without a leading
/// zero — `01.0.0` would be a second key for the version the registry prints as
/// `1.0.0`.
fn is_semver(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (*part == "0" || !part.starts_with('0'))
                && part.parse::<u32>().is_ok()
        })
}

fn is_instant(ns: i64) -> bool {
    (MIN_INSTANT_NS..MAX_INSTANT_NS).contains(&ns)
}

/// Checks one row against every rule of this module except partition placement
/// and the cross-row rules of a commit.
pub fn validate_feature_row(row: &FeatureRow<'_>) -> Result<(), DomainError> {
    if !is_canonical_instrument_id(row.instrument_id)
        && market_of_scope_id(row.instrument_id).is_none()
    {
        return Err(invalid(
            "instrument_id",
            format!(
                "{:?} is neither a canonical instrument id (^(KR|US)-[0-9]{{9}}$) nor a \
                 market-scope id ({MARKET_SCOPE_KR}|{MARKET_SCOPE_US})",
                row.instrument_id
            ),
        ));
    }
    if !is_instant(row.ts_ns) {
        return Err(invalid(
            "ts_ns",
            format!(
                "{} is not a nanosecond instant in 2000-01-01..2100-01-01 UTC",
                row.ts_ns
            ),
        ));
    }
    if !is_feature_id(row.feature_id) {
        return Err(invalid(
            "feature_id",
            format!("{:?} does not match [a-z0-9_]+", row.feature_id),
        ));
    }
    if !is_semver(row.feature_version) {
        return Err(invalid(
            "feature_version",
            format!(
                "{:?} is not major.minor.patch without leading zeros",
                row.feature_version
            ),
        ));
    }
    let kind = FeatureValueKind::from_code(row.value_kind).map_err(|_| {
        invalid(
            "value_kind",
            format!(
                "unknown value kind {:?} (one of {})",
                row.value_kind,
                codes(&FeatureValueKind::ALL.map(FeatureValueKind::code))
            ),
        )
    })?;
    let present = validate_value(kind, row)?;
    let quality = Quality::from_code(row.quality).map_err(|_| {
        invalid(
            "quality",
            format!(
                "unknown quality code {:?} (one of {})",
                row.quality,
                codes(&Quality::ALL.map(Quality::code))
            ),
        )
    })?;
    match (present, quality) {
        (true, Quality::Healthy | Quality::Degraded)
        | (false, Quality::Missing | Quality::Unsupported) => {}
        (_, Quality::Stale | Quality::Conflicted) => {
            return Err(invalid(
                "quality",
                format!(
                    "{} is not a writer statement in features.v1 (STALE is judged by the reader \
                     at decision time; a provider conflict writes no row)",
                    quality.code()
                ),
            ));
        }
        (true, _) => {
            return Err(invalid(
                "quality",
                format!("a row with a value cannot be {}", quality.code()),
            ));
        }
        (false, _) => {
            return Err(invalid(
                "quality",
                format!(
                    "a row without a value is MISSING or UNSUPPORTED, not {}",
                    quality.code()
                ),
            ));
        }
    }
    match row.sample_n {
        Some(n) if n < 0 => {
            return Err(invalid("sample_n", format!("{n} observations is negative")));
        }
        Some(0) if present => {
            return Err(invalid(
                "sample_n",
                "a value stated from zero observations is not a value",
            ));
        }
        _ => {}
    }
    if let Some(c) = row.confidence
        && !(c.is_finite() && (0.0..=1.0).contains(&c))
    {
        return Err(invalid("confidence", format!("{c} is outside [0, 1]")));
    }
    if row.available_at_ns < row.ts_ns {
        return Err(invalid(
            "available_at_ns",
            format!(
                "{} is before ts_ns {} — a value cannot be known before the moment it describes",
                row.available_at_ns, row.ts_ns
            ),
        ));
    }
    if !is_instant(row.available_at_ns) {
        return Err(invalid(
            "available_at_ns",
            format!(
                "{} is not a nanosecond instant before 2100-01-01 UTC",
                row.available_at_ns
            ),
        ));
    }
    Ok(())
}

/// The value columns of one kind; returns whether the row carries a value.
fn validate_value(kind: FeatureValueKind, row: &FeatureRow<'_>) -> Result<bool, DomainError> {
    if kind.is_fixed_point() {
        if let Some(value) = row.value {
            return Err(invalid(
                "value",
                format!(
                    "{} is stored as value_raw + value_scale; value must be NULL, got {value}",
                    kind.code()
                ),
            ));
        }
        match (row.value_raw, row.value_scale) {
            (Some(_), Some(scale)) if scale <= MAX_SCALE => Ok(true),
            (Some(_), Some(scale)) => Err(invalid(
                "value_scale",
                format!("decimal scale {scale} is outside 0..={MAX_SCALE}"),
            )),
            (None, None) => Ok(false),
            (Some(_), None) => Err(invalid(
                "value_scale",
                "value_raw without value_scale — the two are stated together or not at all",
            )),
            (None, Some(_)) => Err(invalid(
                "value_raw",
                "value_scale without value_raw — the two are stated together or not at all",
            )),
        }
    } else {
        let stray = if row.value_raw.is_some() {
            Some("value_raw")
        } else if row.value_scale.is_some() {
            Some("value_scale")
        } else {
            None
        };
        if let Some(column) = stray {
            return Err(invalid(
                column,
                format!(
                    "{} is stored in value; value_raw and value_scale must be NULL",
                    kind.code()
                ),
            ));
        }
        match row.value {
            None => Ok(false),
            Some(value) if !value.is_finite() => {
                Err(invalid("value", format!("{value} is not finite")))
            }
            Some(value) if kind == FeatureValueKind::Prob && !(0.0..=1.0).contains(&value) => Err(
                invalid("value", format!("probability {value} is outside [0, 1]")),
            ),
            Some(_) => Ok(true),
        }
    }
}

/// Column handles of one `features.v1` batch, resolved once per batch.
struct FeatureColumns<'a> {
    instrument_id: &'a StringArray,
    ts_ns: &'a Int64Array,
    feature_id: &'a StringArray,
    feature_version: &'a StringArray,
    value_kind: &'a StringArray,
    value: &'a Float64Array,
    value_raw: &'a Int64Array,
    value_scale: &'a UInt8Array,
    sample_n: &'a Int32Array,
    confidence: &'a Float64Array,
    available_at_ns: &'a Int64Array,
    quality: &'a StringArray,
}

impl<'a> FeatureColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<FeatureColumns<'a>, DomainError> {
        Ok(FeatureColumns {
            instrument_id: column(batch, "instrument_id")?,
            ts_ns: column(batch, "ts_ns")?,
            feature_id: column(batch, "feature_id")?,
            feature_version: column(batch, "feature_version")?,
            value_kind: column(batch, "value_kind")?,
            value: column(batch, "value")?,
            value_raw: column(batch, "value_raw")?,
            value_scale: column(batch, "value_scale")?,
            sample_n: column(batch, "sample_n")?,
            confidence: column(batch, "confidence")?,
            available_at_ns: column(batch, "available_at_ns")?,
            quality: column(batch, "quality")?,
        })
    }

    fn row(&self, index: usize) -> Result<FeatureRow<'a>, DomainError> {
        Ok(FeatureRow {
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            ts_ns: number(self.ts_ns, index, "ts_ns")?,
            feature_id: text(self.feature_id, index, "feature_id")?,
            feature_version: text(self.feature_version, index, "feature_version")?,
            value_kind: text(self.value_kind, index, "value_kind")?,
            value: opt_number(self.value, index),
            value_raw: opt_number(self.value_raw, index),
            value_scale: opt_number(self.value_scale, index),
            sample_n: opt_number(self.sample_n, index),
            confidence: opt_number(self.confidence, index),
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            quality: text(self.quality, index, "quality")?,
        })
    }
}

/// Every row of `batches`, in order — a commit's rows for the rules below, and a
/// reader's rows (`stock-surface`'s market-context model). A row that does not
/// fit the column contract is refused with its position across all batches.
pub fn feature_rows(batches: &[RecordBatch]) -> Result<Vec<FeatureRow<'_>>, DomainError> {
    let mut rows = Vec::new();
    for batch in batches {
        let columns = FeatureColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let index = rows.len();
            rows.push(columns.row(position).map_err(|err| at_row(index, err))?);
        }
    }
    Ok(rows)
}

/// Row rules and the cross-row rules of one commit; a violation names the row by
/// its position across every batch. Identical rows are allowed (a resend the lake
/// collapses); two different rows for one key, or two value kinds for one feature
/// version, are refused here — with the position the caller sent, not after the
/// lake has collapsed the list.
pub fn validate_features_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let rows = feature_rows(batches)?;
    let mut keys: HashMap<(&str, i64, &str, &str), usize> = HashMap::with_capacity(rows.len());
    let mut kinds: HashMap<(&str, &str), usize> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        validate_feature_row(row).map_err(|err| at_row(index, err))?;
        match keys.entry((
            row.instrument_id,
            row.ts_ns,
            row.feature_id,
            row.feature_version,
        )) {
            Entry::Occupied(first) if !rows[*first.get()].same_as(row) => {
                return Err(at_row(
                    index,
                    invalid(
                        "key",
                        format!(
                            "rows[{}] already states ({}, {}, {}, {}) with a different value — \
                             one instant has one value (the first receipt stands)",
                            first.get(),
                            row.instrument_id,
                            row.ts_ns,
                            row.feature_id,
                            row.feature_version
                        ),
                    ),
                ));
            }
            Entry::Occupied(_) => {}
            Entry::Vacant(slot) => {
                slot.insert(index);
            }
        }
        match kinds.entry((row.feature_id, row.feature_version)) {
            Entry::Occupied(first) if rows[*first.get()].value_kind != row.value_kind => {
                return Err(at_row(
                    index,
                    invalid(
                        "value_kind",
                        format!(
                            "{} {} is {} here but {} at rows[{}] — one feature version has one kind",
                            row.feature_id,
                            row.feature_version,
                            row.value_kind,
                            rows[*first.get()].value_kind,
                            first.get()
                        ),
                    ),
                ));
            }
            Entry::Occupied(_) => {}
            Entry::Vacant(slot) => {
                slot.insert(index);
            }
        }
    }
    Ok(())
}

/// Every row of the commit belongs in `partition` (the path below the dataset
/// directory), and the row alone says where:
///
/// * a market-scope row in `market=<its market>/scope=MARKET/period=<UTC month
///   of ts_ns>` ([`crate::lake::market_features_segment`]);
/// * an instrument-scope row (canonical id) in `market=<the id's namespace>/
///   scope=INSTRUMENT/set=<the feature id's set>/period=<UTC month of ts_ns>`
///   ([`crate::lake::instrument_features_segment`]). Its `feature_id` has to
///   name a set (`<set>__<name>`, [`crate::lake::feature_set_of`]) — a feature
///   without one would have no single home.
pub fn validate_features_partition(
    partition: &str,
    batches: &[RecordBatch],
) -> Result<(), DomainError> {
    for (index, row) in feature_rows(batches)?.iter().enumerate() {
        let month = crate::lake::utc_month_label(row.ts_ns).map_err(|err| at_row(index, err))?;
        let (market, expected) = if let Some(market) = market_of_scope_id(row.instrument_id) {
            (market, crate::lake::market_features_segment(market, &month))
        } else if let Some(market) = canonical_market(row.instrument_id) {
            let Some(set) = crate::lake::feature_set_of(row.feature_id) else {
                return Err(at_row(
                    index,
                    invalid(
                        "feature_id",
                        format!(
                            "{:?} names no feature set; an instrument-scope feature id is \
                             <set>{}<name> so the row has exactly one partition",
                            row.feature_id,
                            crate::lake::FEATURE_SET_SEPARATOR
                        ),
                    ),
                ));
            };
            (
                market,
                crate::lake::instrument_features_segment(market, set, &month),
            )
        } else {
            return Err(at_row(
                index,
                invalid(
                    "instrument_id",
                    format!(
                        "{:?} is neither a market-scope id ({MARKET_SCOPE_KR}|{MARKET_SCOPE_US}) \
                         nor a canonical instrument id",
                        row.instrument_id
                    ),
                ),
            ));
        };
        if partition != expected {
            // Name the axis that is wrong: the market of the id, the scope/set the
            // id and feature id imply, or the month of ts_ns.
            let above_period = |path: &str| {
                path.rsplit_once("/period=")
                    .map(|(head, _)| head.to_string())
            };
            let column = if !partition.starts_with(&format!("market={}/", market.code())) {
                "instrument_id"
            } else if above_period(partition) == above_period(&expected) {
                "ts_ns"
            } else if market_of_scope_id(row.instrument_id).is_some() {
                "instrument_id"
            } else {
                "feature_id"
            };
            return Err(at_row(
                index,
                invalid(
                    column,
                    format!(
                        "row belongs in partition {expected:?} (market {}, UTC month {month}) \
                         but the commit addresses {partition:?}",
                        market.code()
                    ),
                ),
            ));
        }
    }
    Ok(())
}

/// The market of a canonical symbol-master id (`KR-…`, `US-…`), `None` otherwise.
fn canonical_market(instrument_id: &str) -> Option<MarketId> {
    if !is_canonical_instrument_id(instrument_id) {
        return None;
    }
    match &instrument_id[..2] {
        "KR" => Some(MarketId::Kr),
        "US" => Some(MarketId::Us),
        _ => None,
    }
}

/// Validates `rows` and encodes them as one `features.v1` batch — the Rust
/// writer's entry point, the same rules the lake applies at commit.
pub fn features_batch(rows: &[FeatureRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    let f64s = |pick: fn(&FeatureRow<'_>) -> Option<f64>| -> ArrayRef {
        Arc::new(rows.iter().map(pick).collect::<Float64Array>())
    };
    let encoded = batch(
        features_schema(),
        vec![
            utf8(rows.iter().map(|r| r.instrument_id)),
            i64(rows.iter().map(|r| r.ts_ns)),
            utf8(rows.iter().map(|r| r.feature_id)),
            utf8(rows.iter().map(|r| r.feature_version)),
            utf8(rows.iter().map(|r| r.value_kind)),
            f64s(|r| r.value),
            opt_i64(rows.iter().map(|r| r.value_raw)),
            opt_u8(rows.iter().map(|r| r.value_scale)),
            opt_i32(rows.iter().map(|r| r.sample_n)),
            f64s(|r| r.confidence),
            i64(rows.iter().map(|r| r.available_at_ns)),
            utf8(rows.iter().map(|r| r.quality)),
        ],
    )?;
    validate_features_batches(std::slice::from_ref(&encoded))?;
    Ok(encoded)
}

/// The next generation keeps every committed row unchanged: features are
/// append-only observations, and a generation is a snapshot of its partition, so
/// a writer that forgot to merge would otherwise delete history (and gc would make
/// the loss permanent) or overwrite a first receipt. `committed` is the current
/// generation, `next` the rows about to replace it.
pub fn validate_features_append(
    committed: &[RecordBatch],
    next: &[RecordBatch],
) -> Result<(), DomainError> {
    let next_rows = feature_rows(next)?;
    let by_key: HashMap<(&str, i64, &str, &str), &FeatureRow<'_>> = next_rows
        .iter()
        .map(|row| {
            (
                (
                    row.instrument_id,
                    row.ts_ns,
                    row.feature_id,
                    row.feature_version,
                ),
                row,
            )
        })
        .collect();
    for row in feature_rows(committed)? {
        let key = (
            row.instrument_id,
            row.ts_ns,
            row.feature_id,
            row.feature_version,
        );
        let problem = match by_key.get(&key) {
            None => "is missing from the next generation",
            Some(next) if !next.same_as(&row) => "has a different value in the next generation",
            Some(_) => continue,
        };
        return Err(invalid(
            "key",
            format!(
                "committed row ({}, {}, {}, {}) {problem} — features are append-only; merge onto \
                 the committed generation (the first receipt stands)",
                row.instrument_id, row.ts_ns, row.feature_id, row.feature_version
            ),
        ));
    }
    Ok(())
}

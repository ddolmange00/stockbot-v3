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

use crate::arrow_schema::Timeframe;
use crate::error::DomainError;
use crate::market::MarketId;

/// Untransformed provider payloads.
pub const LAKE_RAW: &str = "lake/raw";
/// Canonical Parquet: `bars`, `fundamentals`, `events`, `corporate_actions`.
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

/// Partition directory for one market, timeframe and trading date.
///
/// ```text
/// lake/canonical/bars/market=KR/tf=D1/date=2026-09-20
/// ```
///
/// All instruments for that date live in this one directory; there is no
/// `symbol=` level. `date_iso` must be ISO `YYYY-MM-DD` — a second spelling of
/// the same day would silently split one trading date across two partitions.
pub fn bars_partition(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
) -> Result<String, DomainError> {
    Ok(format!(
        "{}/date={date_iso}",
        bars_date_prefix(market, tf, date_iso)?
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
    let prefix = bars_date_prefix(market, tf, date_iso)?;
    let bucket = fnv1a64(instrument_id) % u64::from(buckets);
    Ok(format!("{prefix}/date={date_iso}/bucket={bucket:02}"))
}

fn bars_date_prefix(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
) -> Result<String, DomainError> {
    if !is_iso_date(date_iso) {
        return Err(DomainError::InvalidDate);
    }
    Ok(format!(
        "{LAKE_CANONICAL}/bars/market={}/tf={}",
        market.code(),
        tf.code()
    ))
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

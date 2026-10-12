//! One market's cache file of regular-session totals (`regular_sessions.rs`,
//! "The cache"): Arrow IPC, one row per instrument-day, keyed by `(date,
//! generation)`, the rule the days were summed under
//! ([`REGULAR_SESSION_TOTALS_RULE`]), the market and a SHA-256 of every row in
//! the schema's metadata. A file of another rule or market, or whose rows do
//! not hash to its digest, is refused — recomputed, never trusted.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, BinaryArray, Date32Array, Int64Array, StringArray, UInt8Array, UInt64Array,
};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::ipc::reader::FileReader;
use arrow::ipc::writer::FileWriter;
use arrow::record_batch::RecordBatch;
use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use stock_data::intraday::REGULAR_SESSION_TOTALS_RULE;
use stock_domain::market::MarketId;

use super::{HeldSession, PROFILE_STEPS, RegularDay};

const RULE: &str = "rule";
const MARKET: &str = "market";
const DIGEST: &str = "content_sha256";

fn path(dir: &Path, market: MarketId) -> PathBuf {
    dir.join(format!("regular_sessions_{}.arrow", market.code()))
}

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("the epoch")
}

fn schema(metadata: HashMap<String, String>) -> Schema {
    Schema::new_with_metadata(
        vec![
            Field::new("date", DataType::Date32, false),
            Field::new("generation", DataType::UInt64, false),
            Field::new("committed_at_ns", DataType::Int64, false),
            Field::new("instrument", DataType::Utf8, false),
            Field::new("volume", DataType::Int64, false),
            Field::new("turnover", DataType::Int64, true),
            Field::new("price_scale", DataType::UInt8, false),
            Field::new("profile", DataType::Binary, false),
        ],
        metadata,
    )
}

/// One row into the digest, in file order.
fn hash_row(
    hasher: &mut Sha256,
    days: i32,
    generation: u64,
    committed_at_ns: i64,
    instrument: &str,
    day: &RegularDay,
) {
    hasher.update(days.to_le_bytes());
    hasher.update(generation.to_le_bytes());
    hasher.update(committed_at_ns.to_le_bytes());
    hasher.update(instrument.as_bytes());
    hasher.update([0]);
    hasher.update(day.volume.to_le_bytes());
    match day.turnover {
        Some(turnover) => {
            hasher.update([1]);
            hasher.update(turnover.to_le_bytes());
        }
        None => hasher.update([0]),
    }
    hasher.update([day.price_scale]);
    hasher.update(profile_bytes(&day.profile));
}

/// A day's profile as its little-endian bytes (the `profile` column).
fn profile_bytes(profile: &[i64; PROFILE_STEPS]) -> Vec<u8> {
    profile.iter().flat_map(|step| step.to_le_bytes()).collect()
}

/// The profile of `bytes`; `None` for another length.
fn profile_of(bytes: &[u8]) -> Option<[i64; PROFILE_STEPS]> {
    if bytes.len() != PROFILE_STEPS * 8 {
        return None;
    }
    let mut profile = [0_i64; PROFILE_STEPS];
    for (slot, chunk) in profile.iter_mut().zip(bytes.chunks_exact(8)) {
        *slot = i64::from_le_bytes(chunk.try_into().ok()?);
    }
    Some(profile)
}

/// What a cache file holds: each `(date, generation)`'s session.
pub(super) type CachedSessions = BTreeMap<(NaiveDate, u64), HeldSession>;

/// The sessions `market`'s cache file holds; `None` when there is none. The
/// file is closed before this returns.
pub(super) fn load(dir: &Path, market: MarketId) -> Result<Option<CachedSessions>, String> {
    let file = match fs::File::open(path(dir, market)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let reader = FileReader::try_new(file, None).map_err(|error| error.to_string())?;
    let metadata = reader.schema().metadata().clone();
    if metadata.get(RULE).map(String::as_str) != Some(REGULAR_SESSION_TOTALS_RULE) {
        return Err(format!(
            "summed under {:?}, not {REGULAR_SESSION_TOTALS_RULE}",
            metadata.get(RULE)
        ));
    }
    if metadata.get(MARKET).map(String::as_str) != Some(market.code()) {
        return Err(format!(
            "of market {:?}, not {}",
            metadata.get(MARKET),
            market.code()
        ));
    }
    let expected = metadata
        .get(DIGEST)
        .cloned()
        .ok_or_else(|| "no content digest".to_owned())?;
    let mut hasher = Sha256::new();
    let mut sessions: CachedSessions = BTreeMap::new();
    for batch in reader {
        let batch = batch.map_err(|error| error.to_string())?;
        let column = |name: &str| {
            batch
                .column_by_name(name)
                .ok_or_else(|| format!("no column {name}"))
        };
        let dates = column("date")?
            .as_any()
            .downcast_ref::<Date32Array>()
            .ok_or("date is not Date32")?;
        let generations = column("generation")?
            .as_any()
            .downcast_ref::<UInt64Array>()
            .ok_or("generation is not UInt64")?;
        let committed = column("committed_at_ns")?
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or("committed_at_ns is not Int64")?;
        let instruments = column("instrument")?
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("instrument is not Utf8")?;
        let volumes = column("volume")?
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or("volume is not Int64")?;
        let turnovers = column("turnover")?
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or("turnover is not Int64")?;
        let scales = column("price_scale")?
            .as_any()
            .downcast_ref::<UInt8Array>()
            .ok_or("price_scale is not UInt8")?;
        let profiles = column("profile")?
            .as_any()
            .downcast_ref::<BinaryArray>()
            .ok_or("profile is not Binary")?;
        for row in 0..batch.num_rows() {
            let days = dates.value(row);
            let date = epoch()
                .checked_add_signed(chrono::Duration::days(i64::from(days)))
                .ok_or("a date out of range")?;
            let generation = generations.value(row);
            let committed_at_ns = committed.value(row);
            let instrument = instruments.value(row);
            let day = RegularDay {
                volume: volumes.value(row),
                profile: profile_of(profiles.value(row)).ok_or("a profile of another length")?,
                turnover: (!turnovers.is_null(row)).then(|| turnovers.value(row)),
                price_scale: scales.value(row),
            };
            hash_row(
                &mut hasher,
                days,
                generation,
                committed_at_ns,
                instrument,
                &day,
            );
            let session = sessions
                .entry((date, generation))
                .or_insert_with(|| HeldSession {
                    committed_at_ns,
                    days: BTreeMap::new(),
                });
            if session.committed_at_ns != committed_at_ns {
                return Err(format!(
                    "{date} generation {generation} has two commit instants"
                ));
            }
            session.days.insert(instrument.to_owned(), day);
        }
    }
    if hex::encode(hasher.finalize()) != expected {
        return Err("the rows do not hash to the file's digest".to_owned());
    }
    Ok(Some(sessions))
}

/// Writes `sessions` as `market`'s cache file: to a temporary file beside it,
/// then over it.
pub(super) fn save(
    dir: &Path,
    market: MarketId,
    sessions: &[((NaiveDate, u64), &HeldSession)],
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let rows: usize = sessions.iter().map(|(_, held)| held.days.len()).sum();
    let mut dates = Vec::with_capacity(rows);
    let mut generations = Vec::with_capacity(rows);
    let mut committed = Vec::with_capacity(rows);
    let mut instruments: Vec<&str> = Vec::with_capacity(rows);
    let mut volumes = Vec::with_capacity(rows);
    let mut turnovers = Vec::with_capacity(rows);
    let mut scales = Vec::with_capacity(rows);
    let mut profiles: Vec<Vec<u8>> = Vec::with_capacity(rows);
    let mut hasher = Sha256::new();
    for ((date, generation), held) in sessions {
        let days =
            i32::try_from((*date - epoch()).num_days()).map_err(|error| error.to_string())?;
        for (instrument, day) in &held.days {
            hash_row(
                &mut hasher,
                days,
                *generation,
                held.committed_at_ns,
                instrument,
                day,
            );
            dates.push(days);
            generations.push(*generation);
            committed.push(held.committed_at_ns);
            instruments.push(instrument.as_str());
            volumes.push(day.volume);
            turnovers.push(day.turnover);
            scales.push(day.price_scale);
            profiles.push(profile_bytes(&day.profile));
        }
    }
    let metadata = HashMap::from([
        (RULE.to_owned(), REGULAR_SESSION_TOTALS_RULE.to_owned()),
        (MARKET.to_owned(), market.code().to_owned()),
        (DIGEST.to_owned(), hex::encode(hasher.finalize())),
    ]);
    let schema = Arc::new(schema(metadata));
    let columns: Vec<ArrayRef> = vec![
        Arc::new(Date32Array::from(dates)),
        Arc::new(UInt64Array::from(generations)),
        Arc::new(Int64Array::from(committed)),
        Arc::new(StringArray::from(instruments)),
        Arc::new(Int64Array::from(volumes)),
        Arc::new(Int64Array::from(turnovers)),
        Arc::new(UInt8Array::from(scales)),
        Arc::new(BinaryArray::from_iter_values(profiles.iter())),
    ];
    let batch = RecordBatch::try_new(schema.clone(), columns).map_err(|error| error.to_string())?;
    let target = path(dir, market);
    let temporary = target.with_extension("arrow.tmp");
    {
        let file = fs::File::create(&temporary).map_err(|error| error.to_string())?;
        let mut writer = FileWriter::try_new(file, &schema).map_err(|error| error.to_string())?;
        writer.write(&batch).map_err(|error| error.to_string())?;
        writer.finish().map_err(|error| error.to_string())?;
        writer
            .get_ref()
            .sync_all()
            .map_err(|error| error.to_string())?;
    }
    fs::rename(&temporary, &target).map_err(|error| error.to_string())
}

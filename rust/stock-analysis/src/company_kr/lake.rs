//! The KR features the sections read (`features.v1`, `stockbot_io.providers.kis_symbol_observe`:
//! `kr_ssts` · `kr_loan` · `kr_status`) — keyed by the KR symbol master's permanent id at the
//! read, `feature_id` = `<set>__<KIS field>`, partition `market=KR/scope=INSTRUMENT/set=<set>/
//! period=<UTC month of ts_ns>`, `value` the KIS number as answered (the observer writes no exact
//! `value_raw`), `available_at_ns` the receipt.

use std::collections::BTreeMap;
use std::path::Path;

use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{FEATURES_DATASET, instrument_features_segment};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};

use crate::error::{Result, invalid};
use crate::feature_commit::month_of;
use crate::time::{date32, day_start_ns, session_date};

/// The symbol master's provider the KR collectors resolve by.
pub const SYMBOL_PROVIDER: &str = "kis";

/// The KR code's symbol-master permanent id at `at_ns` (`None` = the master does not know it
/// then).
///
/// # Errors
///
/// The master cannot be read.
pub fn instrument_id(canonical: &Path, code: &str, at_ns: i64) -> Result<Option<String>> {
    use stock_symbol::Resolver;

    let master = stock_symbol::arrow_io::load_committed_cached(canonical, MarketId::Kr)
        .map_err(|e| invalid(format!("KR symbol master: {e}")))?;
    Ok(master
        .resolve(&stock_symbol::ResolveQuery::any_venue(
            SYMBOL_PROVIDER,
            code,
            at_ns,
        ))
        .instrument()
        .map(|id| id.as_str().to_string()))
}

/// One feature row of an instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    /// The Seoul day of `ts_ns` (`Date32`) — a history row's session, a snapshot's receipt day.
    pub day: i32,
    /// `ts_ns` (a history row = its session's open; a snapshot = its receipt).
    pub ts_ns: i64,
    /// The KIS field (`feature_id` after `<set>__`).
    pub field: String,
    /// The value (`None` = the source left it blank — MISSING).
    pub value: Option<f64>,
    /// When it was received.
    pub available_at_ns: i64,
}

/// The rows of feature set `set` of instrument `id` available by `cutoff_ns`, whose Seoul day is
/// in `[from_day, to_day]` (`Date32`).
///
/// # Errors
///
/// A partition that cannot be read or did not verify, or rows that are not features.
pub fn facts(
    features: &Path,
    set: &str,
    id: &str,
    cutoff_ns: i64,
    from_day: i32,
    to_day: i32,
) -> Result<Vec<Fact>> {
    let tz = chrono_tz::Asia::Seoul;
    let mut months: Vec<String> = Vec::new();
    // A Seoul day straddles two UTC months at the month's edge: read the day before and after.
    for day in (from_day - 1)..=(to_day + 1) {
        if let Some(ns) = day_start_ns(tz, day) {
            let month = month_of(ns)?;
            if !months.contains(&month) {
                months.push(month);
            }
        }
    }
    let prefix = format!("{set}__");
    let mut out = Vec::new();
    for month in months {
        let partition = instrument_features_segment(MarketId::Kr, set, &month);
        let dir = layout::partition_dir(features, FEATURES_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let read = read_partition_where(
            features,
            FEATURES_DATASET,
            &partition,
            Verify::Sha256,
            StringEq {
                column: "instrument_id",
                value: id,
            },
        )?;
        if let Some(q) = read.quarantined.first() {
            return Err(invalid(format!(
                "{FEATURES_DATASET}/{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        let rows = feature_rows(&read.batches).map_err(|e| invalid(format!("{set}: {e}")))?;
        for row in rows {
            if row.instrument_id != id || row.available_at_ns > cutoff_ns || row.ts_ns > cutoff_ns {
                continue;
            }
            let Some(day) = session_date(tz, row.ts_ns).map(date32) else {
                continue;
            };
            let Some(field) = row
                .feature_id
                .to_string()
                .strip_prefix(&prefix)
                .map(str::to_string)
            else {
                continue;
            };
            if day < from_day || day > to_day {
                continue;
            }
            out.push(Fact {
                day,
                ts_ns: row.ts_ns,
                field,
                value: row.value.filter(|v| v.is_finite()),
                available_at_ns: row.available_at_ns,
            });
        }
    }
    Ok(out)
}

/// `facts` by day, then field — of a day and field the row received last.
pub fn by_day(facts: Vec<Fact>) -> BTreeMap<i32, BTreeMap<String, Option<f64>>> {
    let mut latest: BTreeMap<(i32, String), (i64, Option<f64>)> = BTreeMap::new();
    for fact in facts {
        let slot = latest
            .entry((fact.day, fact.field))
            .or_insert((fact.available_at_ns, fact.value));
        if fact.available_at_ns >= slot.0 {
            *slot = (fact.available_at_ns, fact.value);
        }
    }
    let mut out: BTreeMap<i32, BTreeMap<String, Option<f64>>> = BTreeMap::new();
    for ((day, field), (_, value)) in latest {
        out.entry(day).or_default().insert(field, value);
    }
    out
}

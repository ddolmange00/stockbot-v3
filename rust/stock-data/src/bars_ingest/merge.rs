//! The snapshot merge: a committed `bars` generation + this collection → the next generation.
//!
//! A lake generation is a **snapshot**, not a delta (`stock-lake` `LakeWriter`); a `D1` partition
//! is a month, so writing only today's rows would erase the month's earlier sessions. Each fetched
//! bar `(instrument_id, ts_ns)` is compared with the committed bar's **latest revision**:
//!
//! 1. no committed bar → a new bar;
//! 2. the same value (`open…close`, `volume`, `turnover`, `quality` — compared as values, not as
//!    ticks at a scale: `7150`@0 is `71500`@1) → a re-observation; the committed row stays as it
//!    is (its `pit_available_at_ns` is when the value became known), whatever the source;
//! 3. the same source with another value → a **correction**: the committed rows stay byte for
//!    byte and a `revision = latest + 1` row is appended with this receipt time
//!    (`IMP-50-DATA.md` §8·§9) — refused when that receipt is not later than the latest
//!    revision's;
//! 4. another source with another value → a conflict; no winner is picked (§15) — but for one
//!    case (owner decision 2026-10-11, C0): a **raw** source's value of a bar whose latest
//!    committed revision is a [`MIGRATED_SOURCES`] row (provider-adjusted history) is that bar's
//!    correction (rule 3's revision + 1, the same later-receipt check). The exchange's print is the
//!    canonical one (`stock_lake::d1_session` rule 3 already reads it so when the two carry
//!    different labels); the migrated row stays byte for byte, and an instant before the print's
//!    receipt reads it. The reverse — a migrated value over a raw print — and two raw sources
//!    stay conflicts.
//!
//! A bar twice in one collection, or a key twice in the committed generation, is an error. This is
//! the only place that stops a silent overwrite: a cumulative commit is new bytes, so the lake's
//! retry check does not see it.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::IngestError;
use super::decimal::Dec;
use super::pyrepr::str_repr;

/// Sources of migrated provider-adjusted history (`scripts/ops/migrate_us_ledgers.py`'s yfinance,
/// the `stock-migrate` US chart series): a raw source's value of a bar whose latest committed
/// revision is one of theirs corrects it (module doc, rule 4 — C0).
pub const MIGRATED_SOURCES: [&str; 2] = ["yfinance_adjusted_history", "kis_us_daily_history"];

/// One `bars.v1` row (the 14 columns).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarRecord {
    /// `instrument_id`.
    pub instrument_id: String,
    /// `market`.
    pub market: String,
    /// `ts_ns` — the bar's start.
    pub ts_ns: i64,
    /// `open` ticks.
    pub open: i64,
    /// `high` ticks.
    pub high: i64,
    /// `low` ticks.
    pub low: i64,
    /// `close` ticks.
    pub close: i64,
    /// `price_scale` (the row's own; turnover is written at it too).
    pub price_scale: i32,
    /// `volume`.
    pub volume: i64,
    /// `turnover` ticks at `price_scale`, `None` when unknown.
    pub turnover: Option<i64>,
    /// `pit_available_at_ns` — when the value became known.
    pub pit_available_at_ns: i64,
    /// `quality` code.
    pub quality: String,
    /// `source_id`.
    pub source_id: String,
    /// `revision`.
    pub revision: i64,
}

/// A row as handed over: either a row, or a mapping whose column set is not the bars contract
/// (the error is raised where Python raises it, in order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowSlot {
    /// A well-formed row.
    Row(BarRecord),
    /// The missing and the extra column names, each sorted.
    Malformed {
        /// Contract columns the mapping lacks.
        missing: Vec<String>,
        /// Keys the contract does not have.
        extra: Vec<String>,
        /// `(instrument_id, ts_ns)` when the mapping has them (a `bars.v2` row read back from a
        /// partition still names its bar).
        bar: Option<(String, i64)>,
    },
}

/// Where a merged row comes from — the binding hands back the caller's own objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergedRow {
    /// `committed[i]` as it is.
    Committed(usize),
    /// `fetched[i]` as it is (a new bar).
    Fetched(usize),
    /// `fetched[i]` with `revision` replaced (a correction).
    Corrected {
        /// Index into the fetched rows.
        fetched: usize,
        /// The new revision.
        revision: i64,
    },
}

/// The merge outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// The whole snapshot, sorted by `(instrument_id, ts_ns, revision)`.
    pub rows: Vec<MergedRow>,
    /// Re-observations that kept the committed row (and its first `pit_available_at_ns`).
    pub carried_pit_rows: usize,
    /// Rows this collection added (new bars + corrections). `0` = the snapshot is the committed one.
    pub added_rows: usize,
    /// Corrections, `"<instrument> <ts_ns>: r<old> → r<new>, <column>: <old> → <new>, …"`, sorted.
    pub revised: Vec<String>,
}

/// The value columns compared, in order.
const VALUE_COLUMNS: [&str; 7] = [
    "open", "high", "low", "close", "volume", "turnover", "quality",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value<'a> {
    Dec(Dec),
    None,
    Int(i64),
    Text(&'a str),
}

impl Value<'_> {
    fn same(&self, other: &Value<'_>) -> bool {
        match (self, other) {
            (Value::Dec(a), Value::Dec(b)) => a.value_eq(b),
            (Value::None, Value::None) => true,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Text(a), Value::Text(b)) => a == b,
            _ => false,
        }
    }

    fn text(&self) -> String {
        match self {
            Value::Dec(d) => d.to_py_string(),
            Value::None => "None".to_string(),
            Value::Int(i) => i.to_string(),
            Value::Text(t) => (*t).to_string(),
        }
    }
}

/// `Decimal(raw).scaleb(-scale)`.
fn at_scale(raw: i64, scale: i32) -> Dec {
    Dec::Finite {
        negative: raw < 0,
        coefficient: u128::from(raw.unsigned_abs()),
        exponent: -scale,
    }
}

fn values(row: &BarRecord) -> [Value<'_>; 7] {
    let scale = row.price_scale;
    [
        Value::Dec(at_scale(row.open, scale)),
        Value::Dec(at_scale(row.high, scale)),
        Value::Dec(at_scale(row.low, scale)),
        Value::Dec(at_scale(row.close, scale)),
        Value::Int(row.volume),
        row.turnover
            .map_or(Value::None, |t| Value::Dec(at_scale(t, scale))),
        Value::Text(&row.quality),
    ]
}

fn key_repr(instrument: &str, ts_ns: i64) -> String {
    format!("({}, {ts_ns})", str_repr(instrument))
}

fn malformed(what: &str, missing: &[String], extra: &[String]) -> IngestError {
    IngestError::Normalize(format!(
        "{what} 의 열 집합이 bars 계약과 다르다: 누락 {} · 잉여 {}",
        super::pyrepr::str_list_repr(missing),
        super::pyrepr::str_list_repr(extra)
    ))
}

/// Merge `fetched` into `committed` (module doc).
///
/// # Errors
///
/// [`IngestError::Normalize`] for a mapping that is not a bars row, [`IngestError::Conflict`]
/// for a duplicate key/bar, a correction not received after the latest revision, or another
/// source's different value.
pub fn merge_with_committed(
    committed: &[RowSlot],
    fetched: &[RowSlot],
) -> Result<Merged, IngestError> {
    // key → where; bar → index of the latest-revision row (committed or a correction).
    let mut merged: BTreeMap<(&str, i64, i64), MergedRow> = BTreeMap::new();
    let mut latest: HashMap<(&str, i64), &BarRecord> = HashMap::new();
    for (index, slot) in committed.iter().enumerate() {
        let row = match slot {
            RowSlot::Row(row) => row,
            RowSlot::Malformed { missing, extra, .. } => {
                return Err(malformed(&format!("커밋된 행[{index}]"), missing, extra));
            }
        };
        let key = (row.instrument_id.as_str(), row.ts_ns, row.revision);
        if merged.contains_key(&key) {
            return Err(IngestError::Conflict(format!(
                "커밋된 세대에 중복 키가 있다: ({}, {}, {})",
                str_repr(&row.instrument_id),
                row.ts_ns,
                row.revision
            )));
        }
        merged.insert(key, MergedRow::Committed(index));
        let bar = (row.instrument_id.as_str(), row.ts_ns);
        if latest
            .get(&bar)
            .is_none_or(|held| row.revision > held.revision)
        {
            latest.insert(bar, row);
        }
    }

    let mut seen: HashSet<(&str, i64)> = HashSet::new();
    let mut carried = 0usize;
    let mut added = 0usize;
    let mut revised: Vec<String> = Vec::new();
    for (index, slot) in fetched.iter().enumerate() {
        let row = match slot {
            RowSlot::Row(row) => row,
            RowSlot::Malformed { missing, extra, .. } => {
                return Err(malformed(&format!("rows[{index}]"), missing, extra));
            }
        };
        let bar = (row.instrument_id.as_str(), row.ts_ns);
        if !seen.insert(bar) {
            return Err(IngestError::Conflict(format!(
                "rows[{index}]: 이번 수집 안에 같은 봉이 두 번 있다: {}",
                key_repr(bar.0, bar.1)
            )));
        }
        let Some(&known) = latest.get(&bar) else {
            merged.insert((bar.0, row.ts_ns, row.revision), MergedRow::Fetched(index));
            added += 1;
            continue;
        };
        let was = values(known);
        let now = values(row);
        let differing: Vec<usize> = (0..VALUE_COLUMNS.len())
            .filter(|&i| !was[i].same(&now[i]))
            .collect();
        if differing.is_empty() {
            carried += 1;
            continue;
        }
        let detail = differing
            .iter()
            .map(|&i| {
                format!(
                    "{}: {} → {}",
                    VALUE_COLUMNS[i],
                    was[i].text(),
                    now[i].text()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        // C0: a raw print over a migrated provider row is that bar's correction.
        let supersedes_migrated = MIGRATED_SOURCES.contains(&known.source_id.as_str())
            && !MIGRATED_SOURCES.contains(&row.source_id.as_str());
        if row.source_id != known.source_id && !supersedes_migrated {
            return Err(IngestError::Conflict(format!(
                "rows[{index}] {} 는 {} 가 커밋한 봉이고 {} 는 다른 값을 준다 ({detail}) — 두 원천 중 이긴 쪽을 고르지 않는다",
                key_repr(bar.0, bar.1),
                known.source_id,
                row.source_id
            )));
        }
        if row.pit_available_at_ns <= known.pit_available_at_ns {
            return Err(IngestError::Conflict(format!(
                "rows[{index}] {}: 정정의 수신 시각 {} 이 r{} 의 {} 보다 늦지 않다 — 알려지기 전의 정정은 없다",
                key_repr(bar.0, bar.1),
                row.pit_available_at_ns,
                known.revision,
                known.pit_available_at_ns
            )));
        }
        let next_revision = known.revision + 1;
        revised.push(if supersedes_migrated {
            format!(
                "{} {}: r{} → r{next_revision} ({} over migrated {}), {detail}",
                bar.0, bar.1, known.revision, row.source_id, known.source_id
            )
        } else {
            format!(
                "{} {}: r{} → r{next_revision}, {detail}",
                bar.0, bar.1, known.revision
            )
        });
        added += 1;
        // The correction becomes the bar's latest revision; a bar appears once per collection,
        // so nothing later in this loop compares against it.
        merged.insert(
            (bar.0, row.ts_ns, next_revision),
            MergedRow::Corrected {
                fetched: index,
                revision: next_revision,
            },
        );
    }
    revised.sort();
    Ok(Merged {
        rows: merged.into_values().collect(),
        carried_pit_rows: carried,
        added_rows: added,
        revised,
    })
}

//! The commit plan of one `bars` partition: the next generation's rows, its lineage, and the CAS
//! slot to publish it at (`jobs/ingest_bars.py` `snapshot_for_commit`).
//!
//! A period partition (`D1` = a month) is a snapshot, so the committed generation is read and
//! merged ([`merge_with_committed`]) and its lineage carried forward as a union. This collection's
//! bar statuses (`NO_TRADE`/`MISSING` for requested bars that are not rows) are reconciled with
//! the committed generation first:
//!
//! * `NO_TRADE` for a bar that already has a traded row is **skipped and counted**
//!   ([`Snapshot::no_trade_conflicts`], lead decision 2026-10-07): `bars.v1` cannot write a
//!   price-less revision and no side is picked — the stored price stays, no marker is written, and
//!   the other bars of the partition still commit (one symbol's disagreement never blocks a
//!   partition; the reader's d1-session rule 6 already reads a stored zero-volume row as no-trade);
//! * `MISSING` for a bar that has a row or a committed `NO_TRADE` is dropped — failing to receive
//!   it again is not a new fact;
//! * a row for a bar the committed generation called `NO_TRADE` goes in, and is reported.
//!
//! The CAS slot (`expected_prev`):
//!
//! * nothing committed → `0`, the first generation;
//! * new rows or new markers → `CURRENT`, the next generation;
//! * neither, and this collection's response lineage is already in the generation → `CURRENT − 1`
//!   — the lake's idempotent path returns the existing generation for the same bytes and lineage;
//! * neither, but the response lineage is new → `None`: do not commit.
//!
//! A `D1` row whose session (instrument, market-local date of its label) the committed generation
//! already holds under **another** label is refused, as is a collection that carries one session
//! under two labels: a daily bar's identity is the session date, and a second label would be a
//! second bar of one day ([`refuse_second_label`]).
//!
//! A generation with quarantined files reads back short, and a snapshot on a short read would drop
//! those rows from the next generation — so it is an error, as is a committed generation whose
//! `id-scheme:` differs from this run's (one generation cannot mix provider symbols and opaque ids).

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use stock_domain::market::MarketId;

use super::IngestError;
use super::markers::{BAR_STATUS_MISSING, BAR_STATUS_NO_TRADE, bar_coverage_of, bar_status_marker};
use super::merge::{BarRecord, MergedRow, RowSlot, merge_with_committed};
use super::pyrepr::str_repr;
use crate::calendar::{local_datetime, market_tz};

/// The lineage prefix of a generation's id notation (`stock_symbol::ID_SCHEME_MARKER_PREFIX`).
pub const ID_SCHEME_MARKER_PREFIX: &str = "id-scheme:";
/// The id notation of a generation without an `id-scheme:` entry (written before the canonical
/// path existed — a fact about its bytes, not a default).
pub const ID_SCHEME_RAW: &str = "raw";

/// The committed generation as the lake read it back.
#[derive(Clone, Debug, Default)]
pub struct CommittedGeneration {
    /// Generation number.
    pub generation: u64,
    /// Its rows.
    pub rows: Vec<RowSlot>,
    /// Its manifest lineage.
    pub source_revisions: Vec<String>,
    /// Files that did not verify: `(path, reason)`.
    pub quarantined: Vec<(String, String)>,
}

/// What one collection hands to the plan.
#[derive(Clone, Debug)]
pub struct SnapshotRequest<'a> {
    /// Timeframe code (`D1`, `M1` …).
    pub timeframe: &'a str,
    /// The collected session (`YYYY-MM-DD`).
    pub date_iso: &'a str,
    /// That session's regular open (UTC ns) — the `ts_ns` of its daily bar.
    pub day_ts: i64,
    /// This collection's rows.
    pub rows: &'a [RowSlot],
    /// This collection's response lineage.
    pub revisions: &'a [String],
    /// The partition's `CURRENT` (`None` = nothing committed).
    pub current: Option<i64>,
    /// This run's id notation.
    pub id_scheme: &'a str,
    /// This collection's `coverage:` marker.
    pub coverage: Option<&'a str>,
    /// Requested bars that are not rows: `(instrument_id, status)`, in the caller's order.
    pub statuses: &'a [(String, String)],
    /// Other markers (per-day `coverage:` of a multi-day history).
    pub extra_markers: &'a [String],
}

/// The plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// The next generation's rows (indices into the committed / fetched rows).
    pub rows: Vec<MergedRow>,
    /// The lineage union, sorted.
    pub source_revisions: Vec<String>,
    /// Re-observations that kept their first receipt time.
    pub carried_pit_rows: usize,
    /// Rows this collection added.
    pub added_rows: usize,
    /// The CAS slot; `None` = do not commit.
    pub expected_prev: Option<i64>,
    /// Corrections and bars that went from `NO_TRADE` to traded, sorted.
    pub revised: Vec<String>,
    /// Instruments this collection called `NO_TRADE` whose bar is already a committed traded row
    /// — skipped (no marker, the stored row kept), sorted.
    pub no_trade_conflicts: Vec<String>,
}

/// The id notation a lineage declares: `None` when it has no entry, the entries joined by
/// `" + "` when it has more than one (a mixed generation is surfaced, not resolved).
pub fn id_scheme_of<S: AsRef<str>>(source_revisions: &[S]) -> Option<String> {
    let found: BTreeSet<&str> = source_revisions
        .iter()
        .filter_map(|r| r.as_ref().strip_prefix(ID_SCHEME_MARKER_PREFIX))
        .collect();
    if found.is_empty() {
        None
    } else {
        Some(found.into_iter().collect::<Vec<_>>().join(" + "))
    }
}

fn markers(
    request: &SnapshotRequest<'_>,
    statuses: &[(String, String)],
) -> Result<BTreeSet<String>, IngestError> {
    let mut out = BTreeSet::new();
    for (instrument, status) in statuses {
        out.insert(bar_status_marker(
            request.timeframe,
            request.date_iso,
            instrument,
            status,
        )?);
    }
    if let Some(coverage) = request.coverage {
        out.insert(coverage.to_string());
    }
    out.extend(request.extra_markers.iter().cloned());
    Ok(out)
}

/// The session date (market-local) of a row's label, cached by `(market, ts_ns)`.
struct SessionDays {
    cache: HashMap<(String, i64), NaiveDate>,
}

impl SessionDays {
    fn day(&mut self, row: &BarRecord) -> Result<NaiveDate, IngestError> {
        if let Some(day) = self.cache.get(&(row.market.clone(), row.ts_ns)) {
            return Ok(*day);
        }
        let market = MarketId::from_code(&row.market).map_err(|error| {
            IngestError::Normalize(format!(
                "{} 의 market {} 를 모른다: {error}",
                str_repr(&row.instrument_id),
                str_repr(&row.market)
            ))
        })?;
        let day = local_datetime(row.ts_ns, market_tz(market)).date_naive();
        self.cache.insert((row.market.clone(), row.ts_ns), day);
        Ok(day)
    }
}

/// `D1` only: a daily bar's identity is `(instrument, session date)`, not its label. The legacy
/// migration labelled every KR session 09:00 and the calendar labels a delayed-open session 10:00,
/// so a second writer that keyed existence on the label wrote a second bar for a held session
/// (2024-01-02: 912 instruments; `stock_lake::d1_session` reads around those). A fetched row whose
/// session the committed generation already holds under another label — or that this collection
/// carries under two labels — is refused; a writer checks existence by session date before it
/// fetches, so reaching this is a writer bug, never a value to keep.
fn refuse_second_label(committed: &[RowSlot], fetched: &[RowSlot]) -> Result<(), IngestError> {
    let mut days = SessionDays {
        cache: HashMap::new(),
    };
    // Every label a session is held under (a generation written before this check may hold two;
    // a bar at either of them is a re-observation or a correction, not a new session).
    let mut held: HashMap<(&str, NaiveDate), Vec<(i64, &str)>> = HashMap::new();
    for slot in committed {
        if let RowSlot::Row(row) = slot {
            let day = days.day(row)?;
            let labels = held.entry((row.instrument_id.as_str(), day)).or_default();
            if !labels.iter().any(|(label, _)| *label == row.ts_ns) {
                labels.push((row.ts_ns, row.source_id.as_str()));
            }
        }
    }
    let mut this_run: HashMap<(&str, NaiveDate), i64> = HashMap::new();
    for (index, slot) in fetched.iter().enumerate() {
        let RowSlot::Row(row) = slot else { continue };
        let day = days.day(row)?;
        let key = (row.instrument_id.as_str(), day);
        if let Some(labels) = held.get(&key)
            && !labels.iter().any(|(label, _)| *label == row.ts_ns)
        {
            let (label, source) = labels[0];
            return Err(IngestError::Conflict(format!(
                "rows[{index}] ({}, {}): 세션 {day} 은 이미 {label} 라벨로 커밋돼 있다({source}) — 한 세션에 \
                 둘째 일봉을 쓰지 않는다(일봉 정체 = 종목·세션 날짜)",
                str_repr(&row.instrument_id),
                row.ts_ns
            )));
        }
        match this_run.get(&key) {
            Some(&label) if label != row.ts_ns => {
                return Err(IngestError::Conflict(format!(
                    "rows[{index}] ({}, {}): 이번 수집이 세션 {day} 을 {label} 라벨로도 준다 — 한 세션에 \
                     둘째 일봉을 쓰지 않는다(일봉 정체 = 종목·세션 날짜)",
                    str_repr(&row.instrument_id),
                    row.ts_ns
                )));
            }
            Some(_) => {}
            None => {
                this_run.insert(key, row.ts_ns);
            }
        }
    }
    Ok(())
}

fn bar_of(slot: &RowSlot) -> Option<(&str, i64)> {
    match slot {
        RowSlot::Row(row) => Some((row.instrument_id.as_str(), row.ts_ns)),
        RowSlot::Malformed { bar, .. } => bar.as_ref().map(|(i, t)| (i.as_str(), *t)),
    }
}

/// The plan for `request` over `committed` (module doc). `committed` is read by the caller only
/// when `current` names a generation (≥ 1); it is ignored otherwise.
///
/// # Errors
///
/// [`IngestError::Runtime`] for a `CURRENT` below 1, a missing or quarantined read-back, or an
/// id-notation mismatch; [`IngestError::Conflict`] for `NO_TRADE` on a traded bar and the merge's
/// conflicts; [`IngestError::Normalize`] for malformed rows and markers.
pub fn plan_snapshot(
    request: &SnapshotRequest<'_>,
    committed: Option<&CommittedGeneration>,
) -> Result<Snapshot, IngestError> {
    let daily = request.timeframe == "D1";
    let Some(current) = request.current else {
        if daily {
            refuse_second_label(&[], request.rows)?;
        }
        let merged = merge_with_committed(&[], request.rows)?;
        let markers = markers(request, request.statuses)?;
        let lineage: BTreeSet<String> = request.revisions.iter().cloned().chain(markers).collect();
        return Ok(Snapshot {
            rows: merged.rows,
            source_revisions: lineage.into_iter().collect(),
            carried_pit_rows: 0,
            added_rows: merged.added_rows,
            expected_prev: Some(0),
            revised: Vec::new(),
            no_trade_conflicts: Vec::new(),
        });
    };
    if current < 1 {
        return Err(IngestError::Runtime(format!(
            "CURRENT 가 {current} 다 — 어떤 커밋도 쓰지 않는 값"
        )));
    }
    let committed = committed
        .ok_or_else(|| IngestError::Runtime(format!("CURRENT {current} 의 세대를 읽지 않았다")))?;
    if !committed.quarantined.is_empty() {
        let listed: Vec<String> = committed
            .quarantined
            .iter()
            .map(|(path, reason)| {
                format!(
                    "{{'path': {}, 'reason': {}}}",
                    str_repr(path),
                    str_repr(reason)
                )
            })
            .collect();
        return Err(IngestError::Runtime(format!(
            "generation {} 에 격리된 파일이 있다 — 짧아진 스냅샷 위에 누적하면 그 행들이 사라진다: [{}]",
            committed.generation,
            listed.join(", ")
        )));
    }
    let committed_scheme =
        id_scheme_of(&committed.source_revisions).unwrap_or_else(|| ID_SCHEME_RAW.to_string());
    if committed_scheme != request.id_scheme {
        return Err(IngestError::Runtime(format!(
            "generation {} 은 {committed_scheme} instrument_id 를 담고 이번 실행은 {} 로 쓴다 — 한 세대가 두 표기를 섞을 수 없다",
            committed.generation, request.id_scheme
        )));
    }
    let committed_lineage: HashSet<&str> = committed
        .source_revisions
        .iter()
        .map(String::as_str)
        .collect();
    let committed_statuses = bar_coverage_of(&committed.source_revisions)?;
    let no_trade: HashSet<&str> = committed_statuses
        .statuses
        .iter()
        .filter(|((tf, day, _), status)| {
            tf == request.timeframe && day == request.date_iso && status == BAR_STATUS_NO_TRADE
        })
        .map(|((_, _, instrument), _)| instrument.as_str())
        .collect();
    let committed_no_trade = |instrument: &str| no_trade.contains(instrument);
    let traded: HashSet<&str> = committed
        .rows
        .iter()
        .filter_map(bar_of)
        .filter(|(_, ts)| *ts == request.day_ts)
        .map(|(instrument, _)| instrument)
        .collect();

    let mut ordered: Vec<&(String, String)> = request.statuses.iter().collect();
    ordered.sort();
    let mut dropped: HashSet<&str> = HashSet::new();
    let mut no_trade_conflicts: Vec<String> = Vec::new();
    for (instrument, status) in ordered {
        if status == BAR_STATUS_NO_TRADE && traded.contains(instrument.as_str()) {
            no_trade_conflicts.push(instrument.clone());
            dropped.insert(instrument.as_str());
            continue;
        }
        if status == BAR_STATUS_MISSING
            && (traded.contains(instrument.as_str()) || committed_no_trade(instrument))
        {
            dropped.insert(instrument.as_str());
        }
    }
    let statuses: Vec<(String, String)> = request
        .statuses
        .iter()
        .filter(|(instrument, _)| !dropped.contains(instrument.as_str()))
        .cloned()
        .collect();

    if daily {
        refuse_second_label(&committed.rows, request.rows)?;
    }
    let merged = merge_with_committed(&committed.rows, request.rows)?;
    let mut revised = merged.revised.clone();
    for slot in request.rows {
        if let RowSlot::Row(row) = slot
            && row.ts_ns == request.day_ts
            && !traded.contains(row.instrument_id.as_str())
            && committed_no_trade(&row.instrument_id)
        {
            revised.push(format!(
                "{} {}: NO_TRADE → 체결 r{}",
                row.instrument_id, request.day_ts, row.revision
            ));
        }
    }
    let markers = markers(request, &statuses)?;
    let new_markers = markers
        .iter()
        .any(|m| !committed_lineage.contains(m.as_str()));
    let lineage: BTreeSet<String> = committed
        .source_revisions
        .iter()
        .cloned()
        .chain(request.revisions.iter().cloned())
        .chain(markers)
        .collect();
    let expected_prev = if merged.added_rows > 0 || new_markers {
        Some(current)
    } else if request
        .revisions
        .iter()
        .all(|r| committed_lineage.contains(r.as_str()))
    {
        Some(current - 1)
    } else {
        None
    };
    revised.sort();
    Ok(Snapshot {
        rows: merged.rows,
        source_revisions: lineage.into_iter().collect(),
        carried_pit_rows: merged.carried_pit_rows,
        added_rows: merged.added_rows,
        expected_prev,
        revised,
        no_trade_conflicts,
    })
}

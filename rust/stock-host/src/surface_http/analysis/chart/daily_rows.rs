//! The desk's per-symbol daily history served from the month index (2026-10-30: `symbol_plan.read`
//! `bars` 3.2–4.8 s for each new symbol — `composition::lake_daily`'s reader of one instrument and
//! its benchmark read and decoded every whole-market `D1` month of 26 to keep them, while the
//! month index held every month decoded).
//!
//! The reader of a few instruments (`stock_stream::pipeline::read_committed_bars_of`) reads the
//! generation `CURRENT` names, cuts its rows to the instruments, applies the `D1` rule
//! (`stock_lake::d1_session::normalize`, `as_of` none) to what is left and returns every revision of
//! every row the rule kept, in the generation's order, with the rule's report, the manifest's
//! provenance and the files that did not verify. The month index ([`super::D1Index`]) read the same
//! generation through the same rule — over the whole month — and keeps one row per label. A month
//! answers for the per-symbol history ([`PlanRows`]) only where the two give the same rows:
//!
//! - **The rule cut nothing for the instrument.** The rule decides per instrument and session
//!   (rules 1–5 on a session with two labels, 6 on a chain that traded nothing, 7 on a session of
//!   a corrected lane the lineage states missing), so an instrument the whole-month read cut nothing
//!   of is cut nothing on its own either, and its report is empty. The month answers only when the
//!   whole read split no session (`split_sessions` and `rows_dropped` zero: rules 1–5 name no
//!   instrument in the report), and not for an instrument its no-trade, superseded-gap or unknown
//!   lists name. Measured 2026-10-30: no month of 2024-09..2026-10 of either market split a session.
//! - **The rows read back as read.** The generation's rows came in its writer's order —
//!   `(instrument_id, ts_ns, revision)` strictly ascending, checked row by row (else the month does
//!   not answer) — so an instrument's rows are its labels in time order, each label's revisions in
//!   ascending order, and two instruments' rows follow their ids. The lower revisions the chart
//!   does not keep are kept here; a row whose market is not the partition's, whose quality or source
//!   the month cannot index, or whose turnover / receipt instant is the sentinel the month stores an
//!   absent one as leaves its instrument to the read.
//! - **The same generation, now.** The month answers only at the generation `CURRENT` names when it
//!   is asked, of a partition that is not retired; the manifest of that generation gives the commit
//!   instant (kept from the read), and `source_revisions` (read once per generation asked, not held
//!   for every month).
//!
//! Anything else is `None` and the month is read as before. The equality is tested against the
//! read on lake fixtures (`tests/lake_daily.rs`, "the month index"; the order check below).

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use stock_lake::d1_session::SessionReport;
use stock_lake::layout;
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommittedBars};

use super::{D1Index, Key, NO_SOURCE, NO_TURNOVER, Row, market_key};
use crate::composition::lake_daily::CommittedMonths;

/// `ingested_at_ns` of a row that has none (`bars.v1`), as the month stores it.
pub(super) const NO_INGESTED: i64 = i64::MIN;

/// What a daily month holds for the per-symbol history beyond the chart's rows (module doc).
#[derive(Debug)]
pub(super) struct PlanRows {
    /// The market code every answering row carries (the partition's).
    market: Box<str>,
    /// The generation's commit instant.
    committed_at_ns: i64,
    /// Instruments the month does not answer for.
    unclean: HashSet<Box<str>>,
    /// `ingested_at_ns` of the chart's rows, by row (`None` = no row had one).
    ingested: Option<Box<[i64]>>,
    /// `instrument → (start, len)` in `lower`.
    lower_index: HashMap<Box<str>, (u32, u32)>,
    /// The revisions below each label's highest, per instrument by label then revision.
    lower: Box<[Row]>,
    /// `ingested_at_ns` of `lower`, by row.
    lower_ingested: Option<Box<[i64]>>,
}

/// [`PlanRows`] being gathered while a daily month is decoded.
pub(super) struct PlanCheck {
    market: Box<str>,
    committed_at_ns: i64,
    answers: bool,
    unclean: HashSet<Box<str>>,
    /// The last row's `(instrument_id, ts_ns, revision)`, once one was seen.
    started: bool,
    prev_id: String,
    prev: (i64, u32),
    any_ingested: bool,
}

impl PlanCheck {
    /// A check of a month of `market` committed at `committed_at_ns` that the whole-month `D1`
    /// rule reported `report` of.
    pub(super) fn new(market: &str, committed_at_ns: i64, report: &SessionReport) -> PlanCheck {
        let unclean = report
            .no_trade
            .iter()
            .map(|session| session.instrument_id.as_str())
            .chain(
                report
                    .superseded_gaps
                    .iter()
                    .map(|gap| gap.instrument_id.as_str()),
            )
            .chain(
                report
                    .unknown
                    .iter()
                    .map(|session| session.instrument_id.as_str()),
            )
            .map(Box::from)
            .collect();
        PlanCheck {
            market: market.into(),
            committed_at_ns,
            answers: report.split_sessions == 0 && report.rows_dropped == 0,
            unclean,
            started: false,
            prev_id: String::new(),
            prev: (0, 0),
            any_ingested: false,
        }
    }

    /// Whether the month still answers.
    pub(super) fn answers(&self) -> bool {
        self.answers
    }

    /// One row as read (`quality` / `source` = its indexes in the month's tables): its order and
    /// whether it reads back exactly; its `ingested_at_ns` as stored.
    pub(super) fn row(&mut self, bar: &BarRow, quality: usize, source: usize) -> i64 {
        if !self.answers {
            return NO_INGESTED;
        }
        let ordered = !self.started
            || match bar.instrument_id.as_str().cmp(self.prev_id.as_str()) {
                Ordering::Less => false,
                Ordering::Greater => true,
                Ordering::Equal => (bar.ts_ns, bar.revision) > self.prev,
            };
        if !ordered {
            self.answers = false;
            return NO_INGESTED;
        }
        if !self.started || bar.instrument_id != self.prev_id {
            self.prev_id.clone_from(&bar.instrument_id);
        }
        self.started = true;
        self.prev = (bar.ts_ns, bar.revision);
        let exact = *bar.market == *self.market
            && quality <= usize::from(u16::MAX)
            && source < usize::from(NO_SOURCE)
            && bar.turnover != Some(NO_TURNOVER)
            && bar.ingested_at_ns != Some(NO_INGESTED);
        if !exact {
            self.unclean.insert(bar.instrument_id.as_str().into());
        }
        match bar.ingested_at_ns {
            Some(at) => {
                self.any_ingested = true;
                at
            }
            None => NO_INGESTED,
        }
    }

    /// The month's [`PlanRows`]: `ingested` = the chart rows' (in their order), `lower` = every
    /// revision below its label's highest, `(instrument id index, row, ingested)`.
    pub(super) fn finish(
        self,
        names: &[Box<str>],
        ingested: Vec<i64>,
        mut lower: Vec<(u32, Row, i64)>,
    ) -> PlanRows {
        lower.sort_unstable_by(|(a, ra, _), (b, rb, _)| {
            a.cmp(b)
                .then(ra.ts_ns.cmp(&rb.ts_ns))
                .then(ra.revision.cmp(&rb.revision))
        });
        let mut lower_index: HashMap<Box<str>, (u32, u32)> = HashMap::new();
        let mut rows: Vec<Row> = Vec::with_capacity(lower.len());
        let mut lower_ingested: Vec<i64> = Vec::new();
        let mut at = 0usize;
        while at < lower.len() {
            let id = lower[at].0;
            let start = rows.len();
            while at < lower.len() && lower[at].0 == id {
                rows.push(lower[at].1);
                if self.any_ingested {
                    lower_ingested.push(lower[at].2);
                }
                at += 1;
            }
            // As the chart's rows are indexed (`decode_partition`).
            if let (Some(name), Ok(start), Ok(len)) = (
                names.get(id as usize),
                u32::try_from(start),
                u32::try_from(rows.len() - start),
            ) {
                lower_index.insert(name.clone(), (start, len));
            }
        }
        PlanRows {
            market: self.market,
            committed_at_ns: self.committed_at_ns,
            unclean: self.unclean,
            ingested: self.any_ingested.then(|| ingested.into_boxed_slice()),
            lower_index,
            lower: rows.into_boxed_slice(),
            lower_ingested: self.any_ingested.then(|| lower_ingested.into_boxed_slice()),
        }
    }
}

impl PlanRows {
    /// Bytes the rows kept beside the chart's take (diagnostics).
    fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.lower)
            + self
                .lower_ingested
                .as_deref()
                .map_or(0, std::mem::size_of_val)
            + self.ingested.as_deref().map_or(0, std::mem::size_of_val)
    }
}

/// `market=<M>/tf=D1/period=YYYY-MM` → the index key, or `None` for any other spelling.
fn month_key(partition: &str) -> Option<Key> {
    let mut parts = partition.split('/');
    let market = parts.next()?.strip_prefix("market=")?;
    if parts.next()? != "tf=D1" {
        return None;
    }
    let month = parts.next()?;
    if parts.next().is_some() || !month.starts_with("period=") {
        return None;
    }
    let key = market_key(market);
    (key == market).then(|| (key, month.to_string()))
}

impl D1Index {
    /// `read_committed_bars_of(lake, partition, instruments)` from the month held at the generation
    /// `CURRENT` names now, when the month gives exactly what that read gives (module doc); `None`
    /// = read it.
    pub fn committed_of(
        &self,
        lake: &Path,
        partition: &str,
        instruments: &BTreeSet<String>,
    ) -> Option<CommittedBars> {
        let key = month_key(partition)?;
        let dir = layout::partition_dir(lake, BARS_DATASET, partition).ok()?;
        if layout::retired_path(&dir).exists() {
            return None;
        }
        let generation = layout::read_current(&dir).ok()??;
        let month = self.cached(&key, generation)?;
        let plan = month.plan.as_deref()?;
        if instruments
            .iter()
            .any(|id| plan.unclean.contains(id.as_str()))
        {
            return None;
        }
        let source_revisions = self.source_revisions(lake, partition, &key, generation)?;
        let mut rows = Vec::new();
        for id in instruments {
            let (start, len) = month.index.get(id.as_str()).copied().unwrap_or((0, 0));
            let (lower_start, lower_len) =
                plan.lower_index.get(id.as_str()).copied().unwrap_or((0, 0));
            let (start, lower_start) = (start as usize, lower_start as usize);
            let lower_end = lower_start + lower_len as usize;
            let mut next_lower = lower_start;
            let bar = |row: Row, ingested: Option<i64>| BarRow {
                instrument_id: id.clone(),
                market: plan.market.to_string(),
                ts_ns: row.ts_ns,
                open: row.open,
                high: row.high,
                low: row.low,
                close: row.close,
                price_scale: row.scale,
                volume: row.volume,
                turnover: row.turnover(),
                pit_available_at_ns: row.available_ns,
                quality: month.qualities[usize::from(row.quality)].clone(),
                source_id: month.sources[usize::from(row.source)].clone(),
                revision: row.revision,
                ingested_at_ns: ingested.filter(|at| *at != NO_INGESTED),
            };
            let tops = month.rows_in(start, start + len as usize);
            for (at, top) in (start..).zip(tops) {
                // A label's lower revisions come before it, in revision order.
                while next_lower < lower_end && plan.lower[next_lower].ts_ns <= top.ts_ns {
                    let ingested = plan.lower_ingested.as_deref().map(|i| i[next_lower]);
                    rows.push(bar(plan.lower[next_lower], ingested));
                    next_lower += 1;
                }
                rows.push(bar(top, plan.ingested.as_deref().map(|i| i[at])));
            }
            while next_lower < lower_end {
                let ingested = plan.lower_ingested.as_deref().map(|i| i[next_lower]);
                rows.push(bar(plan.lower[next_lower], ingested));
                next_lower += 1;
            }
        }
        Some(CommittedBars {
            generation: month.generation,
            committed_at_ns: plan.committed_at_ns,
            schema_version: month.schema.clone(),
            source_revisions: source_revisions.as_ref().clone(),
            rows,
            quarantined: month.quarantined.clone(),
            sessions: SessionReport::default(),
        })
    }

    /// The `source_revisions` of `partition`'s manifest at `generation`, read once per generation
    /// asked (`None` = not readable now: the read says why).
    fn source_revisions(
        &self,
        lake: &Path,
        partition: &str,
        key: &Key,
        generation: u64,
    ) -> Option<Arc<Vec<String>>> {
        if let Some((at, held)) = self
            .manifests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            && *at == generation
        {
            return Some(Arc::clone(held));
        }
        let manifest =
            stock_lake::reader::read_manifest_at(lake, BARS_DATASET, partition, generation).ok()?;
        let held = Arc::new(manifest.source_revisions().to_vec());
        self.manifests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone(), (generation, Arc::clone(&held)));
        Some(held)
    }

    /// Bytes the months keep for the per-symbol history beside the chart's rows (diagnostics).
    pub fn plan_bytes(&self) -> usize {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter_map(|month| month.plan.as_deref())
            .map(PlanRows::bytes)
            .sum()
    }
}

/// The month indexes this process holds, by lake (canonical path): every
/// `super::super::InstrumentReads` shares its own ([`share`]).
static SHARED: Mutex<Vec<(PathBuf, Weak<D1Index>)>> = Mutex::new(Vec::new());

fn canonical(lake: &Path) -> PathBuf {
    std::fs::canonicalize(lake).unwrap_or_else(|_| lake.to_path_buf())
}

/// Shares `index` (the month index over `lake`) with the per-symbol history readers
/// ([`months_of`]).
pub fn share(lake: &Path, index: &Arc<D1Index>) {
    let lake = canonical(lake);
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    shared.retain(|(_, held)| held.strong_count() > 0);
    shared.push((lake, Arc::downgrade(index)));
}

/// What the month indexes this process holds keep (DESK-1101-RUN P3-3, the desk's `OPEN_CENSUS`
/// `held`): per lake, the months, rows and bytes of the chart's rows and of the per-symbol history
/// beside them (map and key overhead aside).
pub fn held_census() -> serde_json::Value {
    let shared: Vec<(PathBuf, Arc<D1Index>)> = SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(|(lake, held)| held.upgrade().map(|index| (lake.clone(), index)))
        .collect();
    serde_json::Value::Array(
        shared
            .iter()
            .map(|(lake, index)| {
                serde_json::json!({
                    "lake": lake.display().to_string(),
                    "months": index.len(),
                    "rows": index.rows(),
                    "row_bytes": index.row_bytes(),
                    "plan_bytes": index.plan_bytes(),
                })
            })
            .collect(),
    )
}

/// The month indexes over `lake` as a month source of the per-symbol history
/// (`LakeDailyBackfill::reading_months_from`); `None` = this process holds none.
pub fn months_of(lake: &Path) -> Option<Arc<dyn CommittedMonths>> {
    let lake = canonical(lake);
    let indexes: Vec<Arc<D1Index>> = SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(at, _)| *at == lake)
        .filter_map(|(_, held)| held.upgrade())
        .collect();
    if indexes.is_empty() {
        return None;
    }
    Some(Arc::new(SharedMonths { lake, indexes }))
}

/// The month indexes over one lake, asked in turn.
struct SharedMonths {
    lake: PathBuf,
    indexes: Vec<Arc<D1Index>>,
}

impl CommittedMonths for SharedMonths {
    fn committed_of(
        &self,
        root: &Path,
        partition: &str,
        instruments: &BTreeSet<String>,
    ) -> Option<CommittedBars> {
        if canonical(root) != self.lake {
            return None;
        }
        self.indexes
            .iter()
            .find_map(|index| index.committed_of(root, partition, instruments))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, ts_ns: i64, revision: u32) -> BarRow {
        BarRow {
            instrument_id: id.to_string(),
            market: "KR".to_string(),
            ts_ns,
            open: 10,
            high: 12,
            low: 9,
            close: 11,
            price_scale: 0,
            volume: 100,
            turnover: Some(1_100),
            pit_available_at_ns: ts_ns + 1,
            quality: "HEALTHY".to_string(),
            source_id: "krx_openapi".to_string(),
            revision,
            ingested_at_ns: None,
        }
    }

    fn check(rows: &[BarRow]) -> PlanCheck {
        let mut check = PlanCheck::new("KR", 1, &SessionReport::default());
        for bar in rows {
            check.row(bar, 0, 0);
        }
        check
    }

    /// The census line's `held` names each shared index by its lake with what it keeps — an
    /// empty index keeps nothing, and a dropped one leaves the line.
    #[test]
    fn the_held_census_names_each_shared_index_by_its_lake() {
        let lake = std::env::temp_dir().join(format!("held-census-{}", std::process::id()));
        let index = Arc::new(D1Index::default());
        share(&lake, &index);
        let named = canonical(&lake).display().to_string();
        let mine = |census: &serde_json::Value| {
            census
                .as_array()
                .expect("an array")
                .iter()
                .filter(|entry| entry["lake"] == named.as_str())
                .cloned()
                .collect::<Vec<_>>()
        };
        let held = mine(&held_census());
        assert_eq!(held.len(), 1);
        assert_eq!(held[0]["months"], 0);
        assert_eq!(held[0]["rows"], 0);
        assert_eq!(held[0]["row_bytes"], 0);
        assert_eq!(held[0]["plan_bytes"], 0);
        drop(index);
        assert!(mine(&held_census()).is_empty());
    }

    /// The month answers only for rows read in the writer's order — `(instrument_id, ts_ns,
    /// revision)` strictly ascending — and only for an instrument each of whose rows reads back
    /// exactly.
    #[test]
    fn a_month_answers_only_in_its_writers_order() {
        assert!(
            check(&[
                row("A", 1, 0),
                row("A", 1, 1),
                row("A", 2, 0),
                row("B", 0, 0)
            ])
            .answers()
        );
        assert!(
            !check(&[row("A", 2, 0), row("A", 1, 0)]).answers(),
            "time back"
        );
        assert!(
            !check(&[row("A", 1, 1), row("A", 1, 0)]).answers(),
            "revision back"
        );
        assert!(
            !check(&[row("A", 1, 0), row("A", 1, 0)]).answers(),
            "a key twice"
        );
        assert!(
            !check(&[row("B", 1, 0), row("A", 2, 0)]).answers(),
            "instrument back"
        );

        let mut other_market = row("B", 1, 0);
        other_market.market = "US".to_string();
        let mut sentinel = row("C", 1, 0);
        sentinel.turnover = Some(NO_TURNOVER);
        let checked = check(&[row("A", 1, 0), other_market, sentinel]);
        assert!(checked.answers());
        let unclean: BTreeSet<&str> = checked.unclean.iter().map(|id| &**id).collect();
        assert_eq!(unclean, BTreeSet::from(["B", "C"]));

        let split = SessionReport {
            split_sessions: 1,
            ..SessionReport::default()
        };
        assert!(
            !PlanCheck::new("KR", 1, &split).answers(),
            "a split session"
        );
    }
}

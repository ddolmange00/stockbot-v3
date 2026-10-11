//! Scan-setup base-rate ledger — `plan/impl/IMP-50-DATA.md` §19 B (owner decision 2026-10-06 ④:
//! per-setup base rates accumulated long-term, weight discussed only after).
//!
//! One run judges the last `sessions` sessions of a market (`scan_setups::run`, the decision floor
//! only), opens an event the first session a setup fires under one timing on an instrument, and
//! follows it `horizon` sessions by the research harness's timing rule (`setups::track`). A later
//! firing of the same setup and timing while the event is still open — before its `end_after`
//! session — continues it (`continued` + 1) instead of opening another. An event whose window has
//! not run `horizon` sessions yet is `window_complete = false`: its outcome is provisional and the
//! base-rate table counts it apart.
//!
//! The ledger is recomputed from the lake's bars, so a run rewrites the whole window as one
//! snapshot of `setup_events.v1` (`market=<M>`; unchanged content writes nothing, earlier
//! generations stay in the lake). Nothing here is a runner input, a score or a weight.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use arrow::array::{
    ArrayRef, BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, StringArray,
};
use arrow::record_batch::RecordBatch;
use stock_data::screen::setups::{Bucket, Outcome, SETUP_RULE};
use stock_lake::analysis_schema::{SETUP_EVENTS_DATASET, SETUP_EVENTS_V1, setup_events_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::scan_setups::{Row, ScanRun};

/// The ledger's own rule (event opening / continuation / completeness, and how a lane label
/// becomes an id). `.2` (DAT-30): a D1 lane holds its whole history under the label it carried at
/// its **last bar** (a US lane is today's ticker back to 2016), so the label resolves there — not
/// at each event's session, where a renamed or reused ticker would name another security. Rows of
/// `.1` and `.2` are different series: never pool them into one base rate.
pub const LEDGER_RULE: &str = "setup-events.2026-10-07.2";
/// Decimal scale of the price columns.
pub const PRICE_SCALE: i32 = 4;

/// One event.
#[derive(Clone, Debug)]
pub struct Event {
    pub instrument_id: String,
    pub row: Row,
    /// Sessions of the market calendar after the event session (capped at the horizon).
    pub bars_seen: usize,
    pub window_complete: bool,
    /// Later firings of the same setup and timing folded into this event.
    pub continued: u32,
    /// The id resolved at the lane's last bar (`false` = the lane's last bar was not known to
    /// the run and the label resolved at the run's cutoff). Under `.1` this meant "at the event's
    /// session"; read it together with `ledger_rule`.
    pub id_at_event: bool,
}

/// What a run found.
#[derive(Debug, Default)]
pub struct LedgerReport {
    /// Rows (setup hits) judged in the window.
    pub hits: usize,
    /// Events opened.
    pub events: usize,
    /// Hits folded into an open event.
    pub continued: usize,
    /// Source codes the symbol master did not resolve, at the event nor at the cutoff.
    pub unresolved: std::collections::BTreeSet<String>,
    /// Events whose id resolved only at the cutoff.
    pub resolved_at_cutoff: usize,
}

/// Events of a multi-session run (`run.sessions` = the window, offsets counting back from the
/// market's latest session). A lane label resolves in the symbol master **at the lane's last bar**
/// (`last_bar_ns`; a name delisted since resolves there to its own id — no survivorship), else at
/// `cutoff_ns` (stated per event, `id_at_event = false`). See [`LEDGER_RULE`].
pub fn events(
    run: &ScanRun,
    horizon: usize,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    last_bar_ns: &dyn Fn(&str) -> Option<i64>,
    cutoff_ns: i64,
) -> (Vec<Event>, LedgerReport) {
    let mut report = LedgerReport {
        hits: run.rows.len(),
        ..LedgerReport::default()
    };
    // Oldest first within each (instrument, setup, timing).
    let mut rows: Vec<&Row> = run.rows.iter().collect();
    rows.sort_by(|a, b| {
        (
            &a.instrument,
            a.hit.setup,
            a.hit.timing,
            std::cmp::Reverse(a.offset),
        )
            .cmp(&(
                &b.instrument,
                b.hit.setup,
                b.hit.timing,
                std::cmp::Reverse(b.offset),
            ))
    });
    let mut ids: HashMap<&str, Option<(String, bool)>> = HashMap::new();
    let mut out: Vec<Event> = Vec::new();
    // (instrument, setup, timing) → (index in `out`, the offset at which the event ends).
    let mut open: HashMap<(&str, &str, &str), (usize, usize)> = HashMap::new();
    for r in rows {
        let key = (r.instrument.as_str(), r.hit.setup, r.hit.timing.code());
        if let Some(&(i, ends_at)) = open.get(&key)
            && r.offset >= ends_at
        {
            out[i].continued += 1;
            report.continued += 1;
            continue;
        }
        let id = ids
            .entry(r.instrument.as_str())
            .or_insert_with(|| match last_bar_ns(&r.instrument) {
                Some(at) => resolve(&r.instrument, at).map(|id| (id, true)),
                None => resolve(&r.instrument, cutoff_ns).map(|id| (id, false)),
            })
            .clone();
        let Some((instrument_id, id_at_event)) = id else {
            report.unresolved.insert(r.instrument.clone());
            continue;
        };
        if !id_at_event {
            report.resolved_at_cutoff += 1;
        }
        let bars_seen = r.offset.min(horizon);
        // The event is open through `end_after` sessions after it (watch end, exit or the horizon);
        // an unfinished window stays open to the latest session.
        let ends_at = r.offset.saturating_sub(r.track.end_after);
        open.insert(key, (out.len(), ends_at));
        out.push(Event {
            instrument_id,
            row: r.clone(),
            bars_seen,
            window_complete: r.offset >= horizon,
            continued: 0,
            id_at_event,
        });
    }
    report.events = out.len();
    out.sort_by(|a, b| {
        (
            a.row.as_of,
            &a.instrument_id,
            a.row.hit.setup,
            a.row.hit.timing,
        )
            .cmp(&(
                b.row.as_of,
                &b.instrument_id,
                b.row.hit.setup,
                b.row.hit.timing,
            ))
    });
    (out, report)
}

fn px(v: f64) -> i64 {
    (v * 10f64.powi(PRICE_SCALE)).round() as i64
}

fn i32_of(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// The `setup_events.v1` batch.
pub fn batch(
    market: &str,
    as_of: i32,
    horizon: usize,
    events: &[Event],
    computed_at_ns: i64,
) -> Result<RecordBatch> {
    let s = |f: &dyn Fn(&Event) -> String| -> ArrayRef {
        Arc::new(StringArray::from(events.iter().map(f).collect::<Vec<_>>()))
    };
    let b = |f: &dyn Fn(&Event) -> bool| -> ArrayRef {
        Arc::new(BooleanArray::from(events.iter().map(f).collect::<Vec<_>>()))
    };
    let f = |g: &dyn Fn(&Event) -> Option<f64>| -> ArrayRef {
        Arc::new(Float64Array::from(events.iter().map(g).collect::<Vec<_>>()))
    };
    let p = |g: &dyn Fn(&Event) -> f64| -> ArrayRef {
        Arc::new(Int64Array::from(
            events.iter().map(|e| px(g(e))).collect::<Vec<_>>(),
        ))
    };
    let pn = |g: &dyn Fn(&Event) -> Option<f64>| -> ArrayRef {
        Arc::new(Int64Array::from(
            events.iter().map(|e| g(e).map(px)).collect::<Vec<_>>(),
        ))
    };
    let i = |g: &dyn Fn(&Event) -> i32| -> ArrayRef {
        Arc::new(Int32Array::from(events.iter().map(g).collect::<Vec<_>>()))
    };
    let n = events.len();
    let columns: Vec<ArrayRef> = vec![
        s(&|e| e.instrument_id.clone()),
        s(&|e| e.row.instrument.clone()),
        b(&|e| e.id_at_event),
        s(&|_| market.to_string()),
        Arc::new(Date32Array::from(vec![as_of; n])),
        s(&|_| SETUP_RULE.to_string()),
        s(&|_| LEDGER_RULE.to_string()),
        Arc::new(Date32Array::from(
            events.iter().map(|e| e.row.as_of).collect::<Vec<_>>(),
        )),
        s(&|e| e.row.hit.setup.to_string()),
        s(&|e| e.row.hit.timing.code().to_string()),
        s(&|e| e.row.hit.archetype.code().to_string()),
        s(&|e| e.row.hit.playbook.to_string()),
        s(&|e| e.row.hit.bucket.code().to_string()),
        b(&|e| e.row.hit.fired),
        b(&|e| e.row.hit.proximity_ok()),
        b(&|e| e.row.hit.observe_only()),
        f(&|e| Some(e.row.hit.entry_dist_atr())),
        f(&|e| Some(e.row.turnover20)),
        i(&|_| PRICE_SCALE),
        p(&|e| e.row.hit.close),
        p(&|e| e.row.hit.entry),
        p(&|e| e.row.hit.invalidation),
        p(&|e| e.row.hit.hard_stop),
        f(&|e| Some(e.row.hit.atr)),
        i(&|_| i32_of(horizon)),
        i(&|e| i32_of(e.bars_seen)),
        b(&|e| e.window_complete),
        i(&|e| i32::try_from(e.continued).unwrap_or(i32::MAX)),
        s(&|e| e.row.track.outcome.code().to_string()),
        Arc::new(Int32Array::from(
            events
                .iter()
                .map(|e| e.row.track.fill_after.map(i32_of))
                .collect::<Vec<_>>(),
        )),
        i(&|e| i32_of(e.row.track.end_after)),
        pn(&|e| e.row.track.fill),
        pn(&|e| e.row.track.exit),
        f(&|e| e.row.track.gross),
        f(&|e| e.row.net),
        f(&|e| e.row.track.r),
        f(&|e| e.row.track.mfe_r),
        f(&|e| e.row.track.mae_r),
        Arc::new(Int64Array::from(vec![computed_at_ns; n])),
    ];
    RecordBatch::try_new(Arc::new(setup_events_schema_v1()), columns)
        .map_err(|e| invalid(format!("setup_events batch: {e}")))
}

/// Commits the snapshot to `market=<M>` of the analysis lake `root`.
pub fn commit(
    root: &Path,
    market: &str,
    batch: RecordBatch,
    inputs: &[String],
) -> Result<CommitReport> {
    commit_one(
        root,
        SETUP_EVENTS_DATASET,
        SETUP_EVENTS_V1,
        &format!("market={market}"),
        batch,
        &["instrument_id", "event_date", "setup", "timing"],
        inputs,
    )
}

/// One line of the base-rate table: a setup under one timing and bucket, complete windows only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BaseRate {
    pub setup: &'static str,
    pub timing: &'static str,
    pub bucket: &'static str,
    /// Events with a complete window.
    pub n: usize,
    /// Of those, filled.
    pub filled: usize,
    /// Filled outcomes.
    pub target: usize,
    pub stop: usize,
    pub invalidated: usize,
    pub timeout: usize,
    /// Mean result in R of the filled ones.
    pub mean_r: Option<f64>,
    /// Mean net return (after the round-trip cost) of the filled ones.
    pub mean_net: Option<f64>,
    /// Events still inside their window (not counted above).
    pub provisional: usize,
}

/// (setup, timing, bucket).
type RateKey = (&'static str, &'static str, &'static str);
/// The line being built, with the R and net returns of its filled events.
type RateAcc = (BaseRate, Vec<f64>, Vec<f64>);

/// The per-setup base rates of the ledger (research output; never a weight).
pub fn base_rates(events: &[Event]) -> Vec<BaseRate> {
    let mut by: BTreeMap<RateKey, RateAcc> = BTreeMap::new();
    for e in events {
        let h = &e.row.hit;
        let bucket = if h.bucket == Bucket::Ready {
            "READY"
        } else {
            "WATCH"
        };
        let slot = by
            .entry((h.setup, h.timing.code(), bucket))
            .or_insert_with(|| {
                (
                    BaseRate {
                        setup: h.setup,
                        timing: h.timing.code(),
                        bucket,
                        ..BaseRate::default()
                    },
                    Vec::new(),
                    Vec::new(),
                )
            });
        if !e.window_complete {
            slot.0.provisional += 1;
            continue;
        }
        slot.0.n += 1;
        let t = &e.row.track;
        if t.fill.is_some() {
            slot.0.filled += 1;
            match t.outcome {
                Outcome::Target => slot.0.target += 1,
                Outcome::Stop => slot.0.stop += 1,
                Outcome::Invalidated => slot.0.invalidated += 1,
                Outcome::Timeout => slot.0.timeout += 1,
                Outcome::WatchInvalidated | Outcome::WatchOpen => {}
            }
            if let Some(r) = t.r {
                slot.1.push(r);
            }
            if let Some(net) = e.row.net {
                slot.2.push(net);
            }
        }
    }
    let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    by.into_values()
        .map(|(mut rate, r, net)| {
            rate.mean_r = mean(&r);
            rate.mean_net = mean(&net);
            rate
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use stock_data::screen::setups::{self, Archetype, SetupHit, Timing, Track};

    use super::*;
    use crate::scan_setups::Row;

    const H: usize = 20;

    fn row(code: &str, offset: usize, end_after: usize, outcome: Outcome, filled: bool) -> Row {
        let hit = SetupHit {
            setup: "C4_SUPPORT_ZONE",
            archetype: Archetype::Support,
            playbook: "S03s",
            timing: Timing::LimitAtLine,
            entry: 100.0,
            invalidation: 95.0,
            hard_stop: 93.0,
            atr: 4.0,
            close: 101.0,
            fired: false,
            bucket: Bucket::Ready,
        };
        let track = Track {
            outcome,
            fill_after: filled.then_some(1),
            fill: filled.then_some(100.0),
            exit: filled.then_some(114.0),
            end_after,
            gross: filled.then_some(0.14),
            r: filled.then_some(2.0),
            mfe_r: filled.then_some(2.1),
            mae_r: filled.then_some(-0.3),
        };
        Row {
            as_of: 20_000 - i32::try_from(offset).unwrap_or(0),
            offset,
            instrument: code.to_string(),
            turnover20: 6e9,
            hit,
            surge_low: None,
            track,
            net: filled.then_some(0.135),
            fwd: None,
        }
    }

    /// `0220W0` never resolves; every other label resolves only at the instant asked by the rule
    /// (its last bar `1`, or the cutoff `0` when no last bar is known) — never at an event session.
    fn resolve(code: &str, at: i64) -> Option<String> {
        match code {
            "0220W0" => None,
            _ if at == 0 || at == 1 => Some(format!("KR-{code}")),
            _ => None,
        }
    }

    #[test]
    fn a_lane_label_resolves_at_its_last_bar_not_at_the_event() {
        // `AAA` was another security's ticker before instant 10 (reused); the lane holds the
        // current holder's history under `AAA` through its last bar at 20.
        let resolve = |code: &str, at: i64| match (code, at) {
            ("AAA", at) if at < 10 => Some("US-OLD".to_string()),
            ("AAA", _) => Some("US-NEW".to_string()),
            _ => None,
        };
        let last_bar = |code: &str| (code == "AAA").then_some(20_i64);
        let run = ScanRun {
            market: "US".to_string(),
            rows: vec![row("AAA", 40, 6, Outcome::Target, true)],
            ..ScanRun::default()
        };
        let (events, report) = events(&run, H, &resolve, &last_bar, 30);
        assert_eq!(events[0].instrument_id, "US-NEW");
        assert!(events[0].id_at_event);
        assert_eq!(report.resolved_at_cutoff, 0);
        assert_eq!(LEDGER_RULE, "setup-events.2026-10-07.2");
    }

    #[test]
    fn continuation_completeness_and_rates() {
        let run = ScanRun {
            market: "KR".to_string(),
            rows: vec![
                // Opened 40 sessions back, filled, target 6 sessions later (open through offset 34).
                row("000001", 40, 6, Outcome::Target, true),
                row("000001", 37, 6, Outcome::Target, true), // inside → continued
                row("000001", 30, 3, Outcome::WatchInvalidated, false), // after it ended → new event
                // Opened 5 sessions back: the window has not run the horizon → provisional.
                row("000002", 5, 5, Outcome::WatchOpen, false),
                row("000002", 2, 2, Outcome::WatchOpen, false), // still open → continued
                row("0220W0", 30, 4, Outcome::Stop, true),      // unresolved: not in the ledger
                row("999999", 30, 4, Outcome::Stop, true),      // resolved only at the cutoff
            ],
            ..ScanRun::default()
        };
        // `999999` has no last bar known to the run: it resolves at the cutoff (`0`).
        let last_bar = |code: &str| (code != "999999").then_some(1_i64);
        let (events, report) = events(&run, H, &resolve, &last_bar, 0);
        assert_eq!((report.hits, report.events, report.continued), (7, 4, 2));
        assert_eq!(report.resolved_at_cutoff, 1);
        let late_id = events
            .iter()
            .find(|e| e.instrument_id == "KR-999999")
            .expect("late id");
        assert!(!late_id.id_at_event);
        assert!(
            events
                .iter()
                .filter(|e| e.instrument_id != "KR-999999")
                .all(|e| e.id_at_event)
        );
        assert!(report.unresolved.contains("0220W0"));
        let first = &events[0];
        assert_eq!(
            (first.row.offset, first.continued, first.window_complete),
            (40, 1, true)
        );
        let late = events
            .iter()
            .find(|e| e.instrument_id == "KR-000002")
            .expect("event");
        assert_eq!(
            (late.continued, late.window_complete, late.bars_seen),
            (1, false, 5)
        );

        let rates = base_rates(&events);
        assert_eq!(rates.len(), 1);
        let r = &rates[0];
        assert_eq!(
            (r.n, r.filled, r.target, r.stop, r.provisional),
            (3, 2, 1, 1, 1)
        );
        assert_eq!((r.mean_r, r.mean_net), (Some(2.0), Some(0.135)));

        let batch = batch("KR", 20_000, H, &events, 7).expect("batch");
        assert_eq!(batch.num_rows(), 4);
        assert_eq!(batch.schema().as_ref(), &setup_events_schema_v1());
        let entry = batch
            .column_by_name("entry")
            .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
            .expect("entry");
        assert_eq!(entry.value(0), 1_000_000, "100.0 at scale 4");
        let _ = setups::SETUP_RULE;
    }
}

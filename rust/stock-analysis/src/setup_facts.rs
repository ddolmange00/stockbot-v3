//! Scan setup facts — the runner-readable producer of `plan/impl/IMP-50-DATA.md` §19 (owner
//! decision 2026-10-06, scan-measurement four): today's `scan-setups` judgement of one market,
//! published as features set `scan_setup` (`lake/features`, instrument scope).
//!
//! Per instrument judged at the as-of session over the floor: `scan_setup__as_of` (YYYYMMDD) and
//! `scan_setup__scanned` = 1; an instrument over the floor that could not be judged (short history,
//! a price break in the window) gets `scanned` as a `MISSING` row instead. The floor compares the
//! mean **official** traded value (SB-70, [`TURNOVER_BASIS`]; the runner's §2 rule — see
//! [`facts_floor`]); an instrument whose official value is not ready (`TURNOVER_HISTORY_SHORT:<n>`,
//! `TURNOVER_NOT_OFFICIAL:<n>/20`) gets no row and is named with its cause in
//! [`FactsReport::not_ready`]. Per firing setup
//! (`<id>` = the lower-cased `SetupHit::setup` + `_t1`..`_t6` of its timing): bucket, entry / invalidation / hard stop / ATR
//! (`PRICE`), `entry_dist_atr` (`RATIO`), `proximity_ok`, `proximity_score` (`PROB`),
//! `observe_only` and `fired` (1 = the trigger fired on the judged bar, from `1.8.0`). No row = under
//! the floor or an unresolved code — not "no setup". The pairs are `SETUP_TIMINGS`', so the five of
//! rule `.8` (C7 · C8 · D4 · E5 · F4, FLOW-1018 §1-2) publish under the same spelling; `bucket` is
//! the host's `bucket_ready` (1 = `Ready`), and the lake carries no `detected_at_ns` (a run judges
//! one session; the host stamps its own bar's completion).
//!
//! Prices are the view's back-adjusted basis at the as-of session (equal to the as-traded price
//! unless a corporate action lands on that very session). Facts, not weights: nothing here ranks or
//! sizes a candidate.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;

use crate::error::{Result, invalid};
use crate::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use crate::scan_setups::{ScanRun, TurnoverReading};
use crate::time::date_of;
use stock_data::screen::setups::SetupHit;

/// Feature set.
pub const SET: &str = "scan_setup";
/// Writer id of the commits.
pub const WRITER_ID: &str = "stock_analysis.scan_setups";
/// Decimal scale of the `PRICE` rows.
pub const PRICE_SCALE: u8 = 4;
/// `feature_version` of every row of the set: `1.1.0` = rule `scan-setups.2026-10-11.3`
/// (`plan/impl/STR-31-setups.md` §7: D3 added, C5 no longer observe-only, D2 and E3 live);
/// `1.2.0` = rule `scan-setups.2026-10-11.4` (the setups' definitions,
/// `docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md`); `1.3.0` = rule
/// `scan-setups.2026-10-12.5` (the zone setups' invalidation falls back to the entry zone's bottom
/// where the next support's would make the planned stop wider than the package's cap — the same
/// document, D-2 as amended). The field ids and kinds of `1.0.0` are unchanged, so the runner's
/// reader keeps reading major `1.`.
/// `1.5.0` = rule `scan-setups.2026-10-13.6` (the A3 bases from the ATR zigzag, STR-32 WP3b; `1.4.0`
/// is SB-16's floor change, KR ₩5bn → ₩1bn — the integration keeps `1.5.0`, which holds it); `1.6.0` = rule
/// `scan-setups.2026-10-13.7` (review A A1-1..3: no setup on a bar whose low reached `H`, E1's
/// spring low through the judged bar, swing lows of the whole series' zigzag).
/// `1.7.0` = the same rule, the selection's floor on the mean official traded value instead of the
/// 20-bar mean close × volume (SB-70, [`TURNOVER_BASIS`]): which instruments carry rows changes,
/// the rows' ids and kinds do not.
/// `1.8.0` = rule `scan-setups.2026-10-18.8` (FLOW-1018 §1-2, the "setup_facts.v2" of the lead's
/// 10-18 decision): five pairs appended — `c7_fib_618_retrace_t4`, `c8_fvg_fill_t4`,
/// `d4_trendline_support_t4`, `e5_early_uptrend_bos_t2`, `f4_adverse_absorb_reclaim_t3` — and the
/// additive `fired` flag on every pair. The lake schema is `features.v1` (long rows), whose
/// `expected_schema` does not change with the ids, so the version lever is this field: the old
/// ids and kinds are unchanged and the runner's reader keeps reading major `1.`.
pub const FEATURE_VERSION: &str = "1.8.0";

/// The basis the facts' floor compares (SB-70, lead 46 2026-10-13): the mean official traded value
/// over the sessions of a known one among the 20 through the as-of session, judged when that `n`
/// is at least 5 (`scan_setups::TurnoverReading`, the runner's §2 rule: KR the bar's KRX
/// `ACC_TRDVAL` else the `daily_values.v1` book's, US the bar's official value else the book's; a
/// no-trade session is 0, a session without one is not one of the `n`) — never `close × volume`.
pub const TURNOVER_BASIS: &str = "OFFICIAL_TRADED_VALUE_MEAN_20S_N5";

/// The facts' liquidity floor: the mean official traded value ([`TURNOVER_BASIS`]) in the market's
/// currency (owner decision ③, 2026-10-06 — KR ₩5bn, US $10m; KR ₩1bn from owner decision
/// 2026-10-12 14:0x — the ₩1–5bn tier selects as well as the ₩5bn+ one, R2), the `setup-facts`
/// job's default (`--min-turnover` overrides it). The desk's setups overlay reads the same value
/// and basis (STR-31 §6 eligibility).
pub fn facts_floor(market: MarketId) -> f64 {
    if market == MarketId::Kr {
        1_000_000_000.0
    } else {
        10_000_000.0
    }
}

/// The facts' price floor: none — the scheduled job runs without `--min-price`
/// (`scripts/ops/data_jobs/setup_facts.py`), so the as-traded close only has to exist.
pub const FACTS_MIN_PRICE: f64 = 0.0;

/// What one publication did.
#[derive(Debug, Default)]
pub struct FactsReport {
    /// Judged session (`Date32`).
    pub as_of: i32,
    /// Instruments judged over the floor (`scanned` = 1).
    pub scanned: usize,
    /// Of those, with at least one firing setup.
    pub with_setups: usize,
    /// Over the floor but not judgeable (`scanned` `MISSING`).
    pub missing: usize,
    /// Setup hits published.
    pub hits: usize,
    /// Rows offered to the lake.
    pub rows: usize,
    /// Source codes the symbol master did not resolve at the as-of cutoff.
    pub unresolved: BTreeSet<String>,
    /// The basis the floor compared ([`TURNOVER_BASIS`]).
    pub basis: &'static str,
    /// Source code → why its official traded value was not ready at the as-of session
    /// (`TURNOVER_HISTORY_SHORT:<n>` · `TURNOVER_NOT_OFFICIAL:<n>/20`): no row, neither over nor
    /// under the floor.
    pub not_ready: BTreeMap<String, String>,
    /// Of [`FactsReport::not_ready`], those the `close × volume` proxy puts at or over the floor —
    /// the lanes the proxy floor would have published.
    pub not_ready_proxy_over_floor: usize,
    /// The commits ([`publish`]).
    pub writes: Vec<PartitionWrite>,
}

impl FactsReport {
    /// [`FactsReport::not_ready`] counted by cause code (the text before `:`).
    pub fn not_ready_by_code(&self) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for code in self.not_ready.values() {
            let head = code.split(':').next().unwrap_or(code);
            *counts.entry(head).or_default() += 1;
        }
        counts
    }
}

/// `scan_setup__<setup>_<t1..t6>__<name>`: one setup can state the same lines under two timings
/// (`A5_HIGH_TIGHT_FLAG` = T2 and T3), whose reach and bucket differ.
fn fid(h: &SetupHit, name: &str) -> String {
    format!(
        "{SET}__{}__{name}",
        stock_data::screen::setups::fact_id(h.setup, h.timing)
    )
}

fn yyyymmdd(day: i32) -> Result<i64> {
    let d = date_of(day).ok_or_else(|| invalid(format!("as-of {day} is not a date")))?;
    d.format("%Y%m%d")
        .to_string()
        .parse()
        .map_err(|e| invalid(format!("as-of {day}: {e}")))
}

/// Whether an instrument's official reading clears `floor`; `Err` when the run read the proxy
/// (`scan_setups::FloorBasis::Proxy`) — the facts never select on it.
fn official_over(official: Option<TurnoverReading>, code: &str, floor: f64) -> Result<bool> {
    let reading = official.ok_or_else(|| {
        invalid(format!(
            "setup facts compare the official traded value ({TURNOVER_BASIS}); the run read the \
             close × volume proxy for {code} (scan_setups::FloorBasis::Proxy)"
        ))
    })?;
    Ok(reading.mean.is_some_and(|mean| mean >= floor))
}

/// The rows of a one-session run (`run.sessions` = exactly one, the run's floor on the official
/// traded value — `scan_setups::FloorBasis::Official`), judged at or over `floor`.
pub fn facts_rows(
    run: &ScanRun,
    floor: f64,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    cutoff_ns: i64,
    now_ns: i64,
) -> Result<(Vec<OwnedFeature>, FactsReport)> {
    let [(_, as_of)] = run.sessions[..] else {
        return Err(invalid(format!(
            "setup facts publish one session, the run judged {}",
            run.sessions.len()
        )));
    };
    let day = yyyymmdd(as_of)?;
    let mut report = FactsReport {
        as_of,
        basis: TURNOVER_BASIS,
        ..FactsReport::default()
    };
    let mut rows = Vec::new();
    let id_of = |code: &str, report: &mut FactsReport| -> Option<String> {
        let id = resolve(code, cutoff_ns);
        if id.is_none() {
            report.unresolved.insert(code.to_string());
        }
        id
    };
    let as_of_row =
        |id: &str| OwnedFeature::qty(id, now_ns, format!("{SET}__as_of"), day, now_ns, "HEALTHY");
    for m in run.members.iter().filter(|m| m.as_of == as_of) {
        if !official_over(m.official, &m.instrument, floor)? {
            continue;
        }
        let Some(id) = id_of(&m.instrument, &mut report) else {
            continue;
        };
        rows.push(as_of_row(&id));
        rows.push(OwnedFeature::qty(
            &id,
            now_ns,
            format!("{SET}__scanned"),
            1,
            now_ns,
            "HEALTHY",
        ));
        report.scanned += 1;
        let hits: Vec<_> = run
            .rows
            .iter()
            .filter(|r| r.as_of == as_of && r.instrument == m.instrument)
            .collect();
        if !hits.is_empty() {
            report.with_setups += 1;
        }
        for r in hits {
            let h = &r.hit;
            let q = "HEALTHY";
            let price = |name: &str, v: f64| {
                OwnedFeature::price(&id, now_ns, fid(h, name), v, PRICE_SCALE, now_ns, q)
            };
            let flag = |name: &str, on: bool| {
                OwnedFeature::qty(&id, now_ns, fid(h, name), i64::from(on), now_ns, q)
            };
            rows.push(flag(
                "bucket",
                h.bucket == stock_data::screen::setups::Bucket::Ready,
            ));
            rows.push(price("entry", h.entry));
            rows.push(price("invalidation", h.invalidation));
            rows.push(price("hard_stop", h.hard_stop));
            rows.push(price("atr", h.atr));
            rows.push(OwnedFeature::float(
                &id,
                now_ns,
                fid(h, "entry_dist_atr"),
                "RATIO",
                h.entry_dist_atr(),
                now_ns,
                q,
            ));
            rows.push(flag("proximity_ok", h.proximity_ok()));
            rows.push(OwnedFeature::float(
                &id,
                now_ns,
                fid(h, "proximity_score"),
                "PROB",
                h.proximity_score(),
                now_ns,
                q,
            ));
            rows.push(flag("observe_only", h.observe_only()));
            rows.push(flag("fired", h.fired));
            report.hits += 1;
        }
    }
    for u in run.unjudged.iter().filter(|u| u.as_of == as_of) {
        if !official_over(u.official, &u.instrument, floor)? {
            continue;
        }
        let Some(id) = id_of(&u.instrument, &mut report) else {
            continue;
        };
        rows.push(as_of_row(&id));
        rows.push(OwnedFeature::missing(
            &id,
            now_ns,
            format!("{SET}__scanned"),
            "QTY",
            now_ns,
        ));
        report.missing += 1;
    }
    for n in run.not_ready.iter().filter(|n| n.as_of == as_of) {
        report
            .not_ready
            .insert(n.instrument.clone(), n.code.clone());
        if n.turnover20.is_some_and(|proxy| proxy >= floor) {
            report.not_ready_proxy_over_floor += 1;
        }
    }
    for row in &mut rows {
        row.feature_version = FEATURE_VERSION;
    }
    report.rows = rows.len();
    Ok((rows, report))
}

/// Commit the rows (merged onto the committed generation; a resend of an identical row is a
/// re-observation).
pub fn publish(
    features_root: &Path,
    market: MarketId,
    rows: Vec<OwnedFeature>,
    lineage: &[String],
    dry_run: bool,
) -> Result<Vec<PartitionWrite>> {
    commit_features(
        features_root,
        rows,
        |row| {
            Ok(instrument_features_segment(
                market,
                SET,
                &month_of(row.ts_ns)?,
            ))
        },
        WRITER_ID,
        lineage,
        dry_run,
    )
}

#[cfg(test)]
mod tests {
    use stock_data::screen::setups::{self, Archetype, Bucket, SetupHit, Timing};

    use super::*;
    use crate::scan_setups::{Member, Row, TurnoverNotReady, Unjudged};

    const DAY: i32 = 20_732; // 2026-10-06
    const FLOOR: f64 = 5e9;

    /// A ready official reading of mean `mean` over `known` sessions.
    fn official(mean: f64, known: usize) -> Option<TurnoverReading> {
        Some(TurnoverReading {
            mean: Some(mean),
            known,
            not_official: 0,
            no_bar: 20 - known,
        })
    }

    fn hit(setup: &'static str, timing: Timing, close: f64, fired: bool) -> SetupHit {
        let (entry, invalidation, atr) = (100.0, 90.0, 4.0);
        let ready = fired || setups::within_reach(setup, timing, entry, invalidation, close, atr);
        SetupHit {
            setup,
            archetype: Archetype::Pullback,
            playbook: "S03s",
            timing,
            entry,
            invalidation,
            hard_stop: invalidation - setups::H_ATR * atr,
            atr,
            close,
            fired,
            bucket: if ready { Bucket::Ready } else { Bucket::Watch },
        }
    }

    /// A member whose proxy and official mean are both `turnover`.
    fn member(code: &str, turnover: f64) -> Member {
        member_of(code, turnover, turnover)
    }

    fn member_of(code: &str, proxy: f64, official_mean: f64) -> Member {
        Member {
            as_of: DAY,
            offset: 0,
            instrument: code.to_string(),
            turnover20: proxy,
            official: official(official_mean, 20),
            close_raw: 99.0,
            fwd: None,
            baseline: false,
        }
    }

    fn row(code: &str, h: SetupHit) -> Row {
        let track = setups::track(&h, &[]);
        Row {
            as_of: DAY,
            offset: 0,
            instrument: code.to_string(),
            turnover20: 6e9,
            hit: h,
            surge_low: None,
            track,
            net: None,
            fwd: None,
        }
    }

    fn run() -> ScanRun {
        ScanRun {
            market: "KR".to_string(),
            sessions: vec![(0, DAY)],
            members: vec![
                member("000001", 6e9), // two setups
                member("000002", 6e9), // judged, nothing fired
                member("000003", 2e9), // under the decision floor
                member("0220W0", 7e9), // alphanumeric code, unresolved in the master
            ],
            rows: vec![
                row(
                    "000001",
                    hit("C5_H2_PULLBACK", Timing::SignalBar, 99.0, false),
                ),
                // fired far above the line: READY by `fired`, not within reach.
                row(
                    "000001",
                    hit("A1_52W_HIGH", Timing::LimitAtLine, 103.0, true),
                ),
                row(
                    "000003",
                    hit("A1_52W_HIGH", Timing::CloseConfirm, 99.0, false),
                ),
            ],
            unjudged: vec![
                Unjudged {
                    as_of: DAY,
                    instrument: "000004".to_string(),
                    turnover20: None,
                    official: official(9e9, 12),
                    reason: "short_history",
                },
                Unjudged {
                    as_of: DAY,
                    instrument: "000005".to_string(),
                    turnover20: Some(1e9),
                    official: official(1e9, 20),
                    reason: "price_break_unadjusted",
                },
            ],
            ..ScanRun::default()
        }
    }

    fn resolve(code: &str, _at: i64) -> Option<String> {
        (code != "0220W0").then(|| format!("KR-{code}"))
    }

    fn of<'a>(rows: &'a [OwnedFeature], id: &str, fid: &str) -> Vec<&'a OwnedFeature> {
        rows.iter()
            .filter(|r| r.instrument_id == id && r.feature_id == fid)
            .collect()
    }

    #[test]
    fn rows_follow_the_contract() {
        let (rows, report) = facts_rows(&run(), FLOOR, &resolve, 1, 2).expect("rows");
        // Judged, nothing fired: exactly as_of + scanned = 1.
        let quiet: Vec<_> = rows
            .iter()
            .filter(|r| r.instrument_id == "KR-000002")
            .collect();
        assert_eq!(quiet.len(), 2);
        assert_eq!(
            of(&rows, "KR-000002", "scan_setup__as_of")[0].value_raw,
            Some(20_261_006)
        );
        assert_eq!(
            of(&rows, "KR-000002", "scan_setup__scanned")[0].value_raw,
            Some(1)
        );
        // Two setups: 2 + 2 × 10 rows, lower-cased ids.
        assert_eq!(
            rows.iter()
                .filter(|r| r.instrument_id == "KR-000001")
                .count(),
            22
        );
        let c5 = |n: &str| {
            of(
                &rows,
                "KR-000001",
                &format!("scan_setup__c5_h2_pullback_t5__{n}"),
            )[0]
            .clone()
        };
        // Rule `.3` took C5 out of observe-only (STR-31 §0).
        assert_eq!(c5("observe_only").value_raw, Some(0));
        assert_eq!(c5("proximity_ok").value_raw, Some(1));
        assert_eq!(
            (
                c5("entry").value_kind,
                c5("entry").value_raw,
                c5("entry").value_scale
            ),
            ("PRICE", Some(1_000_000), Some(4))
        );
        assert_eq!(c5("entry_dist_atr").value, Some(0.25)); // (100 − 99) / 4
        assert_eq!(c5("proximity_score").value, Some(0.5));
        let a1 = |n: &str| {
            of(
                &rows,
                "KR-000001",
                &format!("scan_setup__a1_52w_high_t4__{n}"),
            )[0]
            .clone()
        };
        assert_eq!(a1("bucket").value_raw, Some(1), "fired = READY");
        assert_eq!(a1("fired").value_raw, Some(1));
        assert_eq!(c5("fired").value_raw, Some(0));
        assert_eq!(
            a1("proximity_ok").value_raw,
            Some(0),
            "but 0.75 ATR over the line is out of reach"
        );
        assert_eq!(a1("observe_only").value_raw, Some(0));
        assert_eq!(a1("proximity_score").value, Some(0.0));
        // Under the floor and unresolved: no rows; the code is reported.
        assert!(
            rows.iter()
                .all(|r| r.instrument_id != "KR-000003" && r.instrument_id != "KR-0220W0")
        );
        assert!(report.unresolved.contains("0220W0"));
        // Not judgeable over the floor: as_of + a MISSING `scanned`; under it: nothing.
        let unknown = of(&rows, "KR-000004", "scan_setup__scanned");
        assert_eq!(
            (unknown[0].quality, unknown[0].value_raw),
            ("MISSING", None)
        );
        assert!(rows.iter().all(|r| r.instrument_id != "KR-000005"));
        assert_eq!(
            (
                report.scanned,
                report.with_setups,
                report.hits,
                report.missing
            ),
            (2, 1, 2, 1)
        );
        assert!(rows.iter().all(|r| r.ts_ns == 2 && r.available_at_ns == 2));
        // Every row of the set, `MISSING` ones included, is `1.8.0` (rule `.8`: five pairs, `fired`).
        assert_eq!(FEATURE_VERSION, "1.8.0");
        assert!(rows.iter().all(|r| r.feature_version == FEATURE_VERSION));
        assert_eq!(report.basis, TURNOVER_BASIS);
        assert!(report.not_ready.is_empty());
    }

    /// SB-70: the floor reads the official mean, not the proxy — a lane the proxy puts over the
    /// floor but whose official mean is under it gets no row, and the reverse is judged.
    #[test]
    fn the_floor_reads_the_official_mean_not_the_proxy() {
        let mut r = run();
        r.members = vec![
            member_of("000001", 6e9, 2e9), // proxy over, official under: out
            member_of("000002", 2e9, 6e9), // proxy under, official over: judged
        ];
        r.rows.clear();
        r.unjudged = vec![Unjudged {
            as_of: DAY,
            instrument: "000004".to_string(),
            turnover20: Some(9e9),
            official: official(3e9, 20),
            reason: "short_history",
        }];
        let (rows, report) = facts_rows(&r, FLOOR, &resolve, 1, 2).expect("rows");
        assert!(rows.iter().all(|r| r.instrument_id != "KR-000001"));
        assert_eq!(
            of(&rows, "KR-000002", "scan_setup__scanned")[0].value_raw,
            Some(1)
        );
        assert!(rows.iter().all(|r| r.instrument_id != "KR-000004"));
        assert_eq!((report.scanned, report.missing), (1, 0));
    }

    /// SB-70: a lane with too few sessions of a known official value is not ready — no row, its
    /// cause in the report, and whether the proxy would have published it.
    #[test]
    fn too_few_official_sessions_state_the_cause() {
        let mut r = run();
        r.members = vec![member("000002", 6e9)];
        r.rows.clear();
        r.unjudged.clear();
        let short = TurnoverReading {
            mean: None,
            known: 3,
            not_official: 0,
            no_bar: 17,
        };
        let unofficial = TurnoverReading {
            mean: None,
            known: 2,
            not_official: 18,
            no_bar: 0,
        };
        r.not_ready = vec![
            TurnoverNotReady {
                as_of: DAY,
                instrument: "000007".to_string(),
                code: short.not_ready_code().expect("not ready"),
                reading: short,
                turnover20: None,
            },
            TurnoverNotReady {
                as_of: DAY,
                instrument: "000008".to_string(),
                code: unofficial.not_ready_code().expect("not ready"),
                reading: unofficial,
                turnover20: Some(8e9),
            },
            // Another session's: not this publication's.
            TurnoverNotReady {
                as_of: DAY - 1,
                instrument: "000009".to_string(),
                code: short.not_ready_code().expect("not ready"),
                reading: short,
                turnover20: Some(8e9),
            },
        ];
        let (rows, report) = facts_rows(&r, FLOOR, &resolve, 1, 2).expect("rows");
        assert!(
            rows.iter()
                .all(|r| r.instrument_id != "KR-000007" && r.instrument_id != "KR-000008")
        );
        assert_eq!(
            report.not_ready.get("000007").map(String::as_str),
            Some("TURNOVER_HISTORY_SHORT:3")
        );
        assert_eq!(
            report.not_ready.get("000008").map(String::as_str),
            Some("TURNOVER_NOT_OFFICIAL:2/20")
        );
        assert!(!report.not_ready.contains_key("000009"));
        assert_eq!(report.not_ready_proxy_over_floor, 1);
        assert_eq!(
            report.not_ready_by_code(),
            BTreeMap::from([("TURNOVER_HISTORY_SHORT", 1), ("TURNOVER_NOT_OFFICIAL", 1)])
        );
        assert_eq!(report.scanned, 1);
    }

    /// A run that read the proxy is refused, never published on it.
    #[test]
    fn a_proxy_run_is_refused() {
        let mut r = run();
        r.members[0].official = None;
        let err = facts_rows(&r, FLOOR, &resolve, 1, 2).expect_err("refused");
        assert!(err.to_string().contains("proxy"), "{err}");
    }

    #[test]
    fn one_session_only() {
        let mut two = run();
        two.sessions.push((1, DAY - 1));
        assert!(facts_rows(&two, FLOOR, &resolve, 1, 2).is_err());
    }

    /// Rule `.8`'s five pairs publish under `SETUP_TIMINGS`' spelling, every field of a pair.
    #[test]
    fn the_five_new_pairs_publish_their_facts() {
        let mut r = run();
        r.members = vec![member("000001", 6e9)];
        r.unjudged.clear();
        r.rows = [
            ("C7_FIB_618_RETRACE", Timing::LimitAtLine),
            ("C8_FVG_FILL", Timing::LimitAtLine),
            ("D4_TRENDLINE_SUPPORT", Timing::LimitAtLine),
            ("E5_EARLY_UPTREND_BOS", Timing::LineCross),
            ("F4_ADVERSE_ABSORB_RECLAIM", Timing::CloseConfirm),
        ]
        .into_iter()
        .map(|(setup, timing)| {
            assert!(
                setups::SETUP_TIMINGS.contains(&(setup, timing)),
                "{setup} is a listed pair"
            );
            row("000001", hit(setup, timing, 99.0, false))
        })
        .collect();
        let (rows, report) = facts_rows(&r, FLOOR, &resolve, 1, 2).expect("rows");
        assert_eq!(report.hits, 5);
        for id in [
            "c7_fib_618_retrace_t4",
            "c8_fvg_fill_t4",
            "d4_trendline_support_t4",
            "e5_early_uptrend_bos_t2",
            "f4_adverse_absorb_reclaim_t3",
        ] {
            for field in [
                "bucket",
                "entry",
                "invalidation",
                "hard_stop",
                "atr",
                "entry_dist_atr",
                "proximity_ok",
                "proximity_score",
                "observe_only",
                "fired",
            ] {
                assert_eq!(
                    of(&rows, "KR-000001", &format!("scan_setup__{id}__{field}")).len(),
                    1,
                    "{id} {field}"
                );
            }
        }
    }

    #[test]
    fn one_setup_under_two_timings_keeps_both() {
        let mut r = run();
        r.members = vec![member("000001", 6e9)];
        r.rows = vec![
            row(
                "000001",
                hit("A5_HIGH_TIGHT_FLAG", Timing::LineCross, 103.0, false),
            ),
            row(
                "000001",
                hit("A5_HIGH_TIGHT_FLAG", Timing::CloseConfirm, 103.0, false),
            ),
        ];
        r.unjudged.clear();
        let (rows, _) = facts_rows(&r, FLOOR, &resolve, 1, 2).expect("rows");
        let ids: std::collections::HashSet<_> =
            rows.iter().map(|r| r.feature_id.as_str()).collect();
        assert_eq!(ids.len(), rows.len(), "no feature id offered twice");
        // 103 is 0.75 ATR over the line: inside the T2 chase cap (E × 1.05), CloseConfirm has no upper bound.
        let ok = |t: &str| {
            of(
                &rows,
                "KR-000001",
                &format!("scan_setup__a5_high_tight_flag_{t}__proximity_ok"),
            )[0]
            .value_raw
        };
        assert_eq!((ok("t2"), ok("t3")), (Some(1), Some(1)));
    }
}

//! Scans over one committed `bars` partition that the backfill jobs plan with
//! (`scripts/ops/backfill_minute_bars.py` `top_turnover`·`held_symbols`,
//! `scripts/ops/backfill_us_daily.py` `other_source_last` and the commit's held-bar map,
//! `scripts/ops/migrate_us_ledgers.py` `first_ts_of_other_sources`).
//!
//! A US daily month partition holds ~6,000 symbols × ~21 sessions; reading it as Python dicts to
//! keep one column per row is what these replace. Rows are visited in the lake's read order
//! (manifest file order, then row order), which decides the ties below exactly as the Python loops
//! did.

use std::collections::{BTreeSet, HashMap, HashSet};

/// The columns a scan reads from one row.
#[derive(Clone, Copy, Debug)]
pub struct ScanRow<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `price_scale`.
    pub price_scale: i64,
    /// `turnover` ticks.
    pub turnover: Option<i64>,
    /// `quality`.
    pub quality: &'a str,
    /// `source_id`.
    pub source_id: &'a str,
    /// `revision`.
    pub revision: i64,
}

/// `int / 10**scale` as Python's correctly rounded true division.
fn ticks_to_f64(ticks: i64, scale: i64) -> f64 {
    if ticks.unsigned_abs() < (1u64 << 53) && (0..=22).contains(&scale) {
        ticks as f64 / 10f64.powi(scale as i32)
    } else {
        format!("{ticks}e-{scale}").parse().unwrap_or(f64::NAN)
    }
}

/// Rankable rows (`HEALTHY` with a turnover) a session needs to be the ranked one when the
/// partition has such a session ([`turnover_ranking`]) — the board's cross-section, as tag edge's
/// session probe (`stock_analysis::tag_edge::MIN_SESSION_INSTRUMENTS`).
pub const MIN_RANKED_INSTRUMENTS: usize = 100;

/// The turnover ranking of the partition's last **board** session at or before `limit_ns`: every
/// symbol's `HEALTHY` row with a turnover on that session (its highest revision; of equal
/// revisions, the first read), as `(symbol, turnover)`, highest turnover first, then by symbol.
///
/// The session is the newest one with at least [`MIN_RANKED_INSTRUMENTS`] rankable rows, else (a
/// partition with no such session) the newest with any. A session holding only a benchmark bar
/// (the KR index row, which states no turnover) is never it: on 2026-10-06 the 18:30 ingest
/// committed KOSPI for the session whose board KRX publishes the next morning, and a ranking of
/// "the newest row" picked that session and no name (lead 2026-10-06). `None` when no rankable
/// row is at or before `limit_ns`.
pub fn turnover_ranking<'a>(rows: &[ScanRow<'a>], limit_ns: i64) -> Option<Vec<(String, f64)>> {
    let mut rankable: HashMap<i64, HashSet<&str>> = HashMap::new();
    for row in rows {
        if row.ts_ns <= limit_ns && row.quality == "HEALTHY" && row.turnover.is_some() {
            rankable
                .entry(row.ts_ns)
                .or_default()
                .insert(row.instrument_id);
        }
    }
    let board = rankable
        .iter()
        .filter(|(_, names)| names.len() >= MIN_RANKED_INSTRUMENTS)
        .map(|(ts, _)| *ts)
        .max();
    let last = board.or_else(|| rankable.keys().copied().max())?;
    let mut best: HashMap<&str, (i64, f64)> = HashMap::new();
    for row in rows {
        if row.ts_ns != last || row.quality != "HEALTHY" {
            continue;
        }
        let Some(turnover) = row.turnover else {
            continue;
        };
        let value = ticks_to_f64(turnover, row.price_scale);
        if best
            .get(row.instrument_id)
            .is_none_or(|held| row.revision > held.0)
        {
            best.insert(row.instrument_id, (row.revision, value));
        }
    }
    let mut ranked: Vec<(String, f64)> = best
        .into_iter()
        .map(|(s, (_, v))| (s.to_string(), v))
        .collect();
    ranked.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    Some(ranked)
}

/// Per instrument, the latest `ts_ns` of a row from any source other than `source_id`.
pub fn last_ts_of_other_sources(
    rows: &[ScanRow<'_>],
    source_id: &str,
    into: &mut HashMap<String, i64>,
) {
    for row in rows {
        if row.source_id == source_id {
            continue;
        }
        let held = into.get(row.instrument_id).copied().unwrap_or(-1);
        if row.ts_ns > held {
            into.insert(row.instrument_id.to_string(), row.ts_ns);
        }
    }
}

/// Per instrument, the earliest `ts_ns` of a row from any source other than `source_id` (the
/// one-shot ledger migration writes its history only in front of it).
pub fn first_ts_of_other_sources(
    rows: &[ScanRow<'_>],
    source_id: &str,
    into: &mut HashMap<String, i64>,
) {
    for row in rows {
        if row.source_id == source_id {
            continue;
        }
        match into.get_mut(row.instrument_id) {
            Some(held) if *held <= row.ts_ns => {}
            Some(held) => *held = row.ts_ns,
            None => {
                into.insert(row.instrument_id.to_string(), row.ts_ns);
            }
        }
    }
}

/// `(instrument_id, ts_ns)` → the source of its last-read row.
pub fn bar_sources(rows: &[ScanRow<'_>]) -> HashMap<(String, i64), String> {
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        out.insert(
            (row.instrument_id.to_string(), row.ts_ns),
            row.source_id.to_string(),
        );
    }
    out
}

/// The instruments with any row.
pub fn instruments(rows: &[ScanRow<'_>]) -> HashSet<String> {
    rows.iter().map(|r| r.instrument_id.to_string()).collect()
}

/// The distinct `source_id`s with any row, sorted.
pub fn sources(rows: &[ScanRow<'_>]) -> Vec<String> {
    let set: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.source_id).collect();
    set.into_iter().map(str::to_string).collect()
}

/// The `(date_iso, source_id)` collections a partition's lineage names: every provider revision
/// `<source_id>:<YYYY-MM-DD>:<endpoint>:<sha256>` (`providers.base.source_revision`). Markers
/// (`coverage:`, `bar-status:`, whose second field is the timeframe), `id-scheme:` and the migrated
/// `legacy-chart-series:<bar_set_id>` have no date there and are not collections.
pub fn provider_collections<S: AsRef<str>>(lineage: &[S]) -> BTreeSet<(String, String)> {
    lineage
        .iter()
        .filter_map(|entry| {
            let mut fields = entry.as_ref().splitn(3, ':');
            let source = fields.next()?;
            let day = fields.next()?;
            fields.next()?;
            let dated =
                day.len() == 10 && chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok();
            (dated && !source.is_empty()).then(|| (day.to_string(), source.to_string()))
        })
        .collect()
}

/// One session's state for the daily ingest (`scripts/ops/ingest_daily.py` `day_states`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayState {
    /// Stock bars are in the lake that session: a stock-source `coverage:` marker, or a stock row
    /// on a day no stock source collected without covering it (the benchmark's row and marker do not
    /// count, nor do the other indexes' — a day holding only index bars must not skip the stock
    /// ingest). A day a run collected from a stock source (its provider revision is in the lineage) but left without that
    /// source's marker is partial — a KRX board that answered nothing (review E4-1) — and not
    /// present, so the next run takes it again. Rows without any provider revision of the day (the
    /// migrated history) stay present.
    pub present: bool,
    /// Instruments to fetch again, sorted: `MISSING` markers without a row, plus — with an explicit
    /// universe and a present day — members with neither a row nor a `NO_TRADE` marker.
    pub missing: Vec<String>,
    /// The benchmark's bar is there.
    pub bench_present: bool,
}

/// `day_states` over one partition: `collected` = the lineage's [`provider_collections`]; `days` =
/// `(date_iso, the session's regular open)`; `expected` = the explicit universe (US); `bench` =
/// `(instrument_id, (source_id, scope))` of the benchmark; `indexes` = the market's other index
/// instruments in the same shape (KR: the board benchmarks and the 46 sector indexes,
/// `kr_sector_indexes.v1.json`); `tz` = the market's zone.
///
/// An index's rows, markers and collections are no stock evidence, like the benchmark's: the
/// sector-index ingest writes one `coverage:D1:<day>:kis_index_daily:LISTED:1:<index>` marker per
/// index into the month the stock ingest reads, and before `indexes` existed those markers read as
/// stock coverage — 2026-10-20 08:15 the KR ingest skipped 2026-10-19 ("이미 있다") with no stock
/// bar of it in the lake.
///
/// A daily bar's identity is `(instrument, session date)` — a row of the session counts whatever
/// its label (`ts_ns`): the migrated history labelled every KR session 09:00, the calendar labels a
/// delayed-open session 10:00, and keying on the label read a held session as absent
/// (`stock_lake::d1_session`). `days`' open is the label this run would write, not the key.
#[allow(clippy::too_many_arguments)]
pub fn day_states(
    rows: &[ScanRow<'_>],
    coverage: &super::markers::BarCoverage,
    collected: &BTreeSet<(String, String)>,
    days: &[(String, i64)],
    expected: Option<&[String]>,
    bench: Option<(&str, (&str, &str))>,
    indexes: &[(&str, (&str, &str))],
    tz: chrono_tz::Tz,
) -> Vec<DayState> {
    let index_ids: HashSet<&str> = indexes.iter().map(|(id, _)| *id).collect();
    // Index evidence (the benchmark's included): its markers and its sources.
    let index_marker = |source: &str, scope: &str| {
        bench
            .iter()
            .map(|(_, marker)| *marker)
            .chain(indexes.iter().map(|(_, marker)| *marker))
            .any(|(s, sc)| s == source && sc == scope)
    };
    let index_source = |source: &str| {
        bench
            .iter()
            .map(|(_, (s, _))| *s)
            .chain(indexes.iter().map(|(_, (s, _))| *s))
            .any(|s| s == source)
    };
    let mut day_of: HashMap<i64, String> = HashMap::new();
    let mut traded_by_day: HashMap<String, HashSet<&str>> = HashMap::new();
    for row in rows {
        let day = day_of
            .entry(row.ts_ns)
            .or_insert_with(|| {
                crate::calendar::local_datetime(row.ts_ns, tz)
                    .date_naive()
                    .to_string()
            })
            .clone();
        traded_by_day
            .entry(day)
            .or_default()
            .insert(row.instrument_id);
    }
    days.iter()
        .map(|(date_iso, _label)| {
            let mut traded: HashSet<&str> =
                traded_by_day.get(date_iso).cloned().unwrap_or_default();
            let bench_present = bench.is_some_and(|(id, _)| traded.contains(id));
            if let Some((id, _)) = bench {
                traded.remove(id);
            }
            traded.retain(|id| !index_ids.contains(id));
            let day_cover: Vec<&(String, String)> = coverage
                .coverage
                .iter()
                .filter(|((tf, day), _)| tf == "D1" && day == date_iso)
                .flat_map(|(_, sources)| sources.iter())
                .collect();
            let stock_cover = day_cover
                .iter()
                .any(|(source, scope)| !index_marker(source, scope));
            // A stock source collected the day and left no marker of its own (review E4-1).
            let uncovered_run =
                collected
                    .iter()
                    .filter(|(day, _)| day == date_iso)
                    .any(|(_, source)| {
                        !index_source(source)
                            && !day_cover.iter().any(|(covered, _)| covered == source)
                    });
            let present = stock_cover || (!traded.is_empty() && !uncovered_run);
            let statuses = coverage
                .statuses
                .iter()
                .filter(|((tf, day, _), _)| tf == "D1" && day == date_iso);
            let mut missing: Vec<String> = statuses
                .clone()
                .filter(|((_, _, instrument), status)| {
                    status == super::markers::BAR_STATUS_MISSING
                        && !traded.contains(instrument.as_str())
                        && !index_ids.contains(instrument.as_str())
                })
                .map(|((_, _, instrument), _)| instrument.clone())
                .collect();
            if let (Some(universe), true) = (expected, present) {
                let no_trade: HashSet<&str> = statuses
                    .filter(|(_, status)| status == super::markers::BAR_STATUS_NO_TRADE)
                    .map(|((_, _, instrument), _)| instrument.as_str())
                    .collect();
                missing.extend(
                    universe
                        .iter()
                        .filter(|m| !traded.contains(m.as_str()) && !no_trade.contains(m.as_str()))
                        .cloned(),
                );
            }
            missing.sort();
            missing.dedup();
            DayState {
                present,
                missing,
                bench_present,
            }
        })
        .collect()
}

/// A committed bar's close as `backfill_krx_board.py` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldBar {
    /// `close` ticks.
    pub close: i64,
    /// `price_scale`.
    pub price_scale: i64,
    /// The chosen `revision`.
    pub revision: i64,
}

/// One row as [`held_bars`] reads it.
#[derive(Clone, Copy, Debug)]
pub struct HeldRow<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `close`.
    pub close: i64,
    /// `price_scale`.
    pub price_scale: i64,
    /// `revision`.
    pub revision: i64,
}

/// `held_bars`: `ts_ns` → instrument → its highest revision (the first read of equal revisions).
pub fn held_bars(
    rows: &[HeldRow<'_>],
) -> std::collections::BTreeMap<i64, std::collections::BTreeMap<String, HeldBar>> {
    let mut out: std::collections::BTreeMap<i64, std::collections::BTreeMap<String, HeldBar>> =
        std::collections::BTreeMap::new();
    for row in rows {
        let slot = out.entry(row.ts_ns).or_default();
        if slot
            .get(row.instrument_id)
            .is_none_or(|held| row.revision > held.revision)
        {
            slot.insert(
                row.instrument_id.to_string(),
                HeldBar {
                    close: row.close,
                    price_scale: row.price_scale,
                    revision: row.revision,
                },
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row<'a>(id: &'a str, ts_ns: i64, turnover: Option<i64>) -> ScanRow<'a> {
        ScanRow {
            instrument_id: id,
            ts_ns,
            price_scale: 0,
            turnover,
            quality: if turnover.is_some() {
                "HEALTHY"
            } else {
                "DEGRADED"
            },
            source_id: "krx_openapi",
            revision: 0,
        }
    }

    /// 2026-10-06: the evening ingest committed only KOSPI (no turnover) for session S; the
    /// ranking is the previous board session's, not an empty one.
    #[test]
    fn a_benchmark_only_session_is_not_the_ranked_one() {
        let ids: Vec<String> = (0..150).map(|i| format!("{i:06}")).collect();
        let (prev, s) = (1_000, 2_000);
        let mut rows: Vec<ScanRow<'_>> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| row(id, prev, Some(1_000 + i as i64)))
            .collect();
        rows.push(row("KOSPI", s, None));
        let ranked = turnover_ranking(&rows, 3_000).expect("a board session");
        assert_eq!(ranked.len(), 150);
        assert_eq!(ranked[0].0, "000149");
    }

    /// A newer session with a few rankable rows does not displace the board session; a
    /// partition without any board-sized session keeps the newest rankable one.
    #[test]
    fn the_board_session_wins_over_a_thin_newer_one() {
        let ids: Vec<String> = (0..120).map(|i| format!("{i:06}")).collect();
        let mut rows: Vec<ScanRow<'_>> = ids.iter().map(|id| row(id, 1_000, Some(10))).collect();
        rows.push(row("999999", 2_000, Some(99)));
        assert_eq!(turnover_ranking(&rows, 3_000).unwrap().len(), 120);
        let thin = [row("A", 1_000, Some(1)), row("B", 2_000, Some(2))];
        assert_eq!(
            turnover_ranking(&thin, 3_000).unwrap(),
            vec![("B".to_string(), 2.0)]
        );
        assert_eq!(turnover_ranking(&[row("KOSPI", 2_000, None)], 3_000), None);
    }
}

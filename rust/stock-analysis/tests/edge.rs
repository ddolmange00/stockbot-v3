//! MEA-16 market run (`stock_analysis::edge`): segments per instrument, deterministic output
//! whatever the thread count, cross-sectional clustering, and the lake round trip the chart
//! route reads (`edge_stats.v1` → `MarketEdgeCache`).

use std::collections::HashSet;
use std::path::PathBuf;

use stock_analysis::bars::{BarsLoad, RawBar};
use stock_analysis::edge::{
    MarketEdgeCache, commit_market, events_batch, market_summaries, run_market, stats_batch,
};
use stock_data::edge::events::{CensorReason, EdgeParams, Outcome};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DAY_NS: i64 = 86_400_000_000_000;
/// 2024-01-01 as days since 1970-01-01.
const START: i64 = 19_723;

/// A pseudo-random daily walk (LCG) of `n` weekdays; KR bar labels are 09:00 KST = 00:00 UTC
/// of the session date. `split_at` halves every price from that bar on (a 2:1 split).
fn walk(n: usize, seed: u64, split_at: Option<usize>) -> Vec<RawBar> {
    let mut state = seed;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as i64
    };
    let mut close = 20_000i64;
    let mut out = Vec::with_capacity(n);
    let mut day = START;
    for i in 0..n {
        while (day + 3).rem_euclid(7) >= 5 {
            day += 1; // skip Saturday/Sunday (1970-01-01 was a Thursday)
        }
        let open = close;
        close = (close + next() % 401 - 200).max(2_000);
        let high = open.max(close) + next() % 150;
        let low = (open.min(close) - next() % 150).max(1);
        let f = if split_at.is_some_and(|s| i >= s) {
            2
        } else {
            1
        };
        out.push(RawBar {
            ts_ns: day * DAY_NS,
            open: open / f,
            high: high / f,
            low: low / f,
            close: close / f,
            volume: 1 + next() % 10_000,
            official_value: None,
            available_ns: day * DAY_NS + DAY_NS / 2,
            revision: 1,
            scale: 0,
            source: 0,
        });
        day += 1;
    }
    out
}

fn load() -> BarsLoad {
    let mut bars = BarsLoad::default();
    for (id, seed, split) in [
        ("000100", 11, None),
        ("000200", 22, Some(300)),
        ("000300", 33, None),
        ("KOSPI", 44, None),
    ] {
        bars.series.insert(id.to_string(), walk(520, seed, split));
    }
    bars
}

#[test]
fn market_run_is_deterministic_and_segments_are_respected() {
    let bars = load();
    let exclude: HashSet<&str> = ["KOSPI"].into_iter().collect();
    let one = run_market("KR", &bars, &exclude, 1, None).unwrap();
    let three = run_market("KR", &bars, &exclude, 3, None).unwrap();
    let ids: Vec<&str> = one.instruments.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["000100", "000200", "000300"],
        "index series excluded, id order"
    );
    for ((a, ea), (b, eb)) in one.instruments.iter().zip(&three.instruments) {
        assert_eq!(a, b);
        assert_eq!(ea.events, eb.events);
    }
    assert_eq!(market_summaries(&one), market_summaries(&three));

    // The split instrument is two segments; no event's label reads across the cut.
    let (_, split) = &one.instruments[1];
    assert_eq!(split.segments, 2);
    assert_eq!(split.cuts.len(), 1);
    assert_eq!(split.cuts[0].1, CensorReason::PriceBreak);
    for d in &split.events {
        let e = &d.event;
        if e.idx < 300 {
            match e.resolved_idx {
                Some(r) => assert!(r < 300, "{e:?} resolved across the cut"),
                None => assert!(
                    e.window_end < 300
                        || (e.outcome == Outcome::Censored
                            && e.censor == Some(CensorReason::PriceBreak)),
                    "{e:?} runs across the cut uncensored"
                ),
            }
            assert_eq!(d.segment, 0);
        } else {
            assert_eq!(d.segment, 1);
        }
    }
    assert!(
        split
            .events
            .iter()
            .any(|d| d.event.censor == Some(CensorReason::PriceBreak))
    );
}

#[test]
fn market_summaries_round_trip_through_the_lake() {
    let bars = load();
    let exclude: HashSet<&str> = ["KOSPI"].into_iter().collect();
    let run = run_market("KR", &bars, &exclude, 2, None).unwrap();
    let groups = market_summaries(&run);
    assert!(!groups.is_empty());
    // Cross-sectional: the session date is a cluster, so n_eff never exceeds n.
    for g in &groups {
        let o = &g.summary.overall;
        if let Some(n_eff) = o.n_eff {
            assert!(n_eff <= f64::from(o.n) + 1e-9);
        }
        if o.rate.is_some() {
            assert!(o.ci_lo.is_some() && o.ci_hi.is_some());
        }
    }
    let tmp = TempDir::new("edge-lake");
    let as_of = run.as_of_day.unwrap();
    let events = events_batch("KR", &run).unwrap();
    let total: usize = run.instruments.iter().map(|(_, e)| e.events.len()).sum();
    assert_eq!(events.num_rows(), total);
    let stats = stats_batch("KR", as_of, &groups, &EdgeParams::default(), 1).unwrap();
    let reports = commit_market(&tmp.0, "KR", events, stats, &[]).unwrap();
    assert!(reports.iter().all(|r| r.written));
    let read = MarketEdgeCache::global()
        .get(&tmp.0, "KR")
        .unwrap()
        .unwrap();
    assert_eq!(read.as_of_day, as_of);
    assert_eq!(read.groups, groups, "every summary field survives the lake");
    // A second commit of the same content writes nothing; the cache keeps its decode.
    let again = commit_market(
        &tmp.0,
        "KR",
        events_batch("KR", &run).unwrap(),
        stats_batch("KR", as_of, &groups, &EdgeParams::default(), 2).unwrap(),
        &[],
    )
    .unwrap();
    assert!(again.iter().all(|r| !r.written));
    let cached = MarketEdgeCache::global()
        .get(&tmp.0, "KR")
        .unwrap()
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&read, &cached));
    assert!(
        MarketEdgeCache::global()
            .get(&tmp.0, "US")
            .unwrap()
            .is_none()
    );
}

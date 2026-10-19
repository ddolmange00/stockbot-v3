//! `daily_view::read_daily_lanes` against `daily_view::read_daily_panel` on a synthetic canonical
//! lake: the wanted lanes' bars, sources, coverage, generations and views are the same, and so are
//! the refusals (2026-10-20, the desk report's five-year US read).
//!
//! The lake holds, beside the wanted lanes, lanes the read does not want with every case the
//! session rule acts on, so the whole-market read does work the lane read skips: a revised bar
//! (the revision known at the instant wins), a revision and a whole bar received after the
//! instant, a no-trade session, a split session whose two labels agree (wanted) and one whose
//! labels disagree (unwanted), a chain mixing two sources beside a `MISSING` marker, and a lane
//! stored at two price scales (`price_scale` 4 in August, 2 in September).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{NaiveDate, TimeZone};
use stock_analysis::daily_view::{PanelRead, read_daily_lanes, read_daily_panel, view_series};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("sa-lanes-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, d).unwrap()
}

/// `h:m` New York time of `d` as UTC ns.
fn et(d: NaiveDate, h: u32, m: u32) -> i64 {
    chrono_tz::America::New_York
        .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
        .single()
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

/// The read instant: 2026-09-11 18:00 New York.
fn as_of() -> i64 {
    et(day(9, 11), 18, 0)
}

/// Received after [`as_of`].
fn late() -> i64 {
    et(day(9, 12), 9, 0)
}

#[derive(Clone)]
struct Bar {
    id: &'static str,
    ts: i64,
    close: i64,
    scale: u8,
    volume: i64,
    pit: i64,
    source: &'static str,
    revision: u32,
}

/// A bar of `id` on `d` at the 09:30 open, known at 16:30 that day.
fn bar(id: &'static str, d: NaiveDate, close: i64, scale: u8) -> Bar {
    Bar {
        id,
        ts: et(d, 9, 30),
        close,
        scale,
        volume: 1_000,
        pit: et(d, 16, 30),
        source: "kis_us_daily",
        revision: 0,
    }
}

fn commit(lake: &Path, period: &str, mut rows: Vec<Bar>, lineage: &[&str]) {
    rows.sort_by(|a, b| (a.id, a.ts, a.revision).cmp(&(b.id, b.ts, b.revision)));
    let n = rows.len();
    let i64s = |f: &dyn Fn(&Bar) -> i64| -> ArrayRef {
        Arc::new(Int64Array::from_iter_values(rows.iter().map(f)))
    };
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.id))),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n("US", n))),
        i64s(&|r| r.ts),
        i64s(&|r| r.close + 3),
        i64s(&|r| r.close + 5),
        i64s(&|r| r.close - 4),
        i64s(&|r| r.close),
        Arc::new(UInt8Array::from_iter_values(rows.iter().map(|r| r.scale))),
        i64s(&|r| r.volume),
        Arc::new(Int64Array::from_iter(
            rows.iter()
                .map(|r| (r.id != "CCC").then_some(r.close * r.volume)),
        )),
        i64s(&|r| r.pit),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
            "HEALTHY", n,
        ))),
        Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.source))),
        Arc::new(UInt32Array::from_iter_values(
            rows.iter().map(|r| r.revision),
        )),
    ];
    let batch =
        RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns).expect("bars batch");
    let lineage: Vec<String> = lineage.iter().map(|s| (*s).to_owned()).collect();
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "bars",
        partition: &format!("market=US/tf=D1/period={period}"),
        batches: &[batch],
        schema_version: "bars.v1",
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &lineage,
        heartbeat_rows: None,
    })
    .expect("commit bars");
}

const AUGUST: [u32; 5] = [24, 25, 26, 27, 28];
const SEPTEMBER: [u32; 8] = [1, 2, 3, 4, 8, 9, 10, 11];

fn write_lake(lake: &Path) {
    let mut aug = Vec::new();
    for (i, d) in AUGUST.into_iter().enumerate() {
        let i = i as i64;
        // AAA at four decimals in August (a name that traded under $1 at the time).
        aug.push(bar("AAA", day(8, d), 9_876 + 10 * i, 4));
        aug.push(bar("SPY", day(8, d), 64_000 + i, 2));
        aug.push(bar("CCC", day(8, d), 2_000 + i, 2));
    }
    commit(lake, "2026-08", aug, &["id-scheme:raw"]);

    let mut sep = Vec::new();
    for (i, d) in SEPTEMBER.into_iter().enumerate() {
        let i = i as i64;
        let d = day(9, d);
        // AAA's 09-11 bar arrives after the instant: not a bar yet.
        let mut aaa = bar("AAA", d, 99 + i, 2);
        if d == day(9, 11) {
            aaa.pit = late();
        }
        // AAA 09-04: nothing traded (rule 6).
        if d == day(9, 4) {
            aaa.volume = 0;
        }
        sep.push(aaa);
        sep.push(bar("SPY", d, 64_100 + i, 2));
        sep.push(bar("XLV", d, 14_500 + i, 2));
        let mut bbb = bar("BBB", d, 5_000 + i, 2);
        if d == day(9, 10) {
            bbb.volume = 0;
        }
        sep.push(bbb);
        sep.push(bar("CCC", d, 2_100 + i, 2));
    }
    // AAA 09-02 revised, the revision known before the instant: revision 1 wins.
    sep.push(Bar {
        close: 150,
        pit: et(day(9, 3), 8, 0),
        revision: 1,
        ..bar("AAA", day(9, 2), 0, 2)
    });
    // AAA 09-03 revised after the instant: revision 0 stays.
    sep.push(Bar {
        close: 151,
        pit: late(),
        revision: 1,
        ..bar("AAA", day(9, 3), 0, 2)
    });
    // AAA 09-08 a second label of the session with the same value (rule 4).
    sep.push(Bar {
        ts: et(day(9, 8), 10, 0),
        close: 99 + 4,
        pit: et(day(9, 8), 17, 0),
        source: "tiingo_us_daily",
        ..bar("AAA", day(9, 8), 0, 2)
    });
    // BBB 09-02 a second label that disagrees (rule 5: unknown session).
    sep.push(Bar {
        ts: et(day(9, 2), 10, 0),
        close: 4_000,
        source: "tiingo_us_daily",
        ..bar("BBB", day(9, 2), 0, 2)
    });
    // BBB 09-03 a chain of two sources; BBB 09-09 stated missing (rule 7's question).
    sep.push(Bar {
        close: 5_002,
        pit: et(day(9, 4), 8, 0),
        source: "tiingo_us_daily",
        revision: 1,
        ..bar("BBB", day(9, 3), 0, 2)
    });
    // CCC 09-01 revised before and after the instant.
    sep.push(Bar {
        close: 2_150,
        pit: et(day(9, 2), 8, 0),
        revision: 1,
        ..bar("CCC", day(9, 1), 0, 2)
    });
    sep.push(Bar {
        close: 2_160,
        pit: late(),
        revision: 2,
        ..bar("CCC", day(9, 1), 0, 2)
    });
    commit(
        lake,
        "2026-09",
        sep,
        &[
            "id-scheme:raw",
            "coverage:D1:2026-09-01:kis_us_daily:US",
            "coverage:D1:2026-09-02:kis_us_daily:US",
            "bar-status:D1:2026-09-09:MISSING:AAA",
            "bar-status:D1:2026-09-09:MISSING:BBB",
        ],
    );
}

fn wanted() -> HashSet<String> {
    ["AAA", "SPY", "XLV"].map(str::to_owned).into()
}

fn ids<T>(list: &[T], id: impl Fn(&T) -> &str) -> HashSet<String> {
    list.iter().map(|x| id(x).to_owned()).collect()
}

/// The lane read is the whole read of the wanted lanes, field by field.
fn assert_same(old: &PanelRead, new: &PanelRead, lake: &Path, at: i64) {
    assert_eq!(new.panel.bars, old.panel.bars);
    assert_eq!(new.panel.sources, old.panel.sources);
    assert_eq!(new.panel.covered, old.panel.covered);
    assert_eq!(new.generations, old.generations);
    // The rule's per-instrument findings, of the wanted lanes.
    let w = wanted();
    let mine = |s: &str| w.contains(s);
    let unknown = |r: &PanelRead| -> Vec<(String, i64)> {
        r.sessions
            .unknown
            .iter()
            .filter(|u| mine(&u.instrument_id))
            .map(|u| (u.instrument_id.clone(), u.day))
            .collect()
    };
    let no_trade = |r: &PanelRead| -> Vec<(String, i64)> {
        r.sessions
            .no_trade
            .iter()
            .filter(|u| mine(&u.instrument_id))
            .map(|u| (u.instrument_id.clone(), u.day))
            .collect()
    };
    let gaps = |r: &PanelRead| -> Vec<(String, i64)> {
        r.sessions
            .superseded_gaps
            .iter()
            .filter(|u| mine(&u.instrument_id))
            .map(|u| (u.instrument_id.clone(), u.day))
            .collect()
    };
    assert_eq!(unknown(new), unknown(old));
    assert_eq!(no_trade(new), no_trade(old));
    assert_eq!(gaps(new), gaps(old));
    assert!(ids(&new.sessions.unknown, |u| u.instrument_id.as_str()).is_subset(&w));
    assert!(ids(&new.sessions.no_trade, |u| u.instrument_id.as_str()).is_subset(&w));
    let (old_views, old_refused) = view_series(lake, MarketId::Us, old, at).expect("old view");
    let (new_views, new_refused) = view_series(lake, MarketId::Us, new, at).expect("new view");
    assert_eq!(new_views, old_views);
    assert_eq!(new_refused, old_refused);
}

#[test]
fn the_lane_read_is_the_whole_read_of_the_wanted_lanes() {
    let dir = TempDir::new("parity");
    let lake = dir.0.join("canonical");
    write_lake(&lake);
    let (start, end) = (day(8, 1), day(9, 11));
    let old = read_daily_panel(
        &lake,
        MarketId::Us,
        start,
        end,
        Some(wanted()),
        Some(as_of()),
    )
    .expect("whole read");
    let new = read_daily_lanes(&lake, MarketId::Us, start, end, &wanted(), Some(as_of()))
        .expect("lane read");
    assert_same(&old, &new, &lake, as_of());

    // The fixture is not trivial: the cases are there and the whole read acted on the others.
    let aaa = &old.panel.bars["AAA"];
    let on = |d: NaiveDate| aaa.iter().find(|b| b.day == d);
    assert_eq!(on(day(9, 2)).map(|b| (b.revision, b.close)), Some((1, 150)));
    assert_eq!(on(day(9, 3)).map(|b| (b.revision, b.close)), Some((0, 101)));
    assert!(on(day(9, 4)).is_none(), "no-trade session left the view");
    assert!(on(day(9, 11)).is_none(), "a bar received after the instant");
    assert_eq!(
        aaa.iter().filter(|b| b.day == day(9, 8)).count(),
        1,
        "one bar of the split session"
    );
    let scales: BTreeSet<u8> = aaa.iter().map(|b| b.price_scale).collect();
    assert_eq!(scales, BTreeSet::from([2, 4]));
    assert_eq!(old.panel.bars.len(), 3);
    assert!(
        old.sessions
            .unknown
            .iter()
            .any(|u| u.instrument_id == "BBB")
    );
    assert!(new.sessions.unknown.is_empty());
    assert!(old.sessions.split_sessions >= 2);
    assert_eq!(new.sessions.split_sessions, 1);
    assert_eq!(new.panel.covered.len(), 2);
    assert_eq!(old.generations.len(), 2);

    // Every row known (no instant): the late revision and the late bar are read, the same way.
    let old = read_daily_panel(&lake, MarketId::Us, start, end, Some(wanted()), None)
        .expect("whole read, every row");
    let new = read_daily_lanes(&lake, MarketId::Us, start, end, &wanted(), None)
        .expect("lane read, every row");
    assert_same(&old, &new, &lake, late());
    let aaa = &new.panel.bars["AAA"];
    assert!(aaa.iter().any(|b| b.day == day(9, 11)));
    assert!(aaa.iter().any(|b| b.day == day(9, 3) && b.revision == 1));
}

#[test]
fn a_quarantined_month_is_refused_by_both() {
    let dir = TempDir::new("quarantine");
    let lake = dir.0.join("canonical");
    write_lake(&lake);
    let generation = lake.join("bars/market=US/tf=D1/period=2026-09/gen-1");
    let file = std::fs::read_dir(&generation)
        .expect("generation dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "parquet"))
        .expect("a parquet file");
    let mut bytes = std::fs::read(&file).expect("read file");
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&file, bytes).expect("corrupt file");
    let (start, end) = (day(8, 1), day(9, 11));
    let old = read_daily_panel(
        &lake,
        MarketId::Us,
        start,
        end,
        Some(wanted()),
        Some(as_of()),
    );
    let new = read_daily_lanes(&lake, MarketId::Us, start, end, &wanted(), Some(as_of()));
    let old = old.err().expect("the whole read refuses").to_string();
    let new = new.err().expect("the lane read refuses").to_string();
    assert_eq!(new, old);
    assert!(new.contains("격리"), "{new}");
}

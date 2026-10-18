//! `stock_analysis::screen_inputs` families `junk` (`scrin_junk`, FLOW-1018 §1-1) and `story`
//! (`scrin_story`, §1-3): the rule-version golden of the two sets' contracts, and one run over a
//! synthetic KR market (100 lanes of D1 bars, every other source empty) — every lane gets its
//! anchor and its verdicts, a source with nothing committed is `SOURCE_NOT_ACTIVE`, never a pass.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{Datelike, NaiveDate, TimeZone, Weekday};
use stock_analysis::ingest::read_committed;
use stock_analysis::junk::{JUNK_CAUSES, JUNK_FIELDS, JUNK_RULE, JUNK_RULE_CODE, RULES};
use stock_analysis::screen_inputs::{self as si, Clock, Families, Roots, SCREEN_INPUTS_RULE};
use stock_analysis::story_inputs::{STORY_CAUSES, STORY_FIELDS, STORY_RULE, STORY_RULE_CODE};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "sa-junk-story-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("temp dir");
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn kst(day: NaiveDate, h: u32) -> i64 {
    chrono_tz::Asia::Seoul
        .from_local_datetime(&day.and_hms_opt(h, 0, 0).expect("a time"))
        .single()
        .expect("one instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

/// The contracts b0's reader keys on: a change here is a new rule version (and a new golden).
#[test]
fn screen_inputs_rule_version_golden() {
    assert_eq!(SCREEN_INPUTS_RULE, "screen-inputs.2026-10-18.3");
    assert_eq!(JUNK_RULE, "junk.2026-10-18.1");
    assert_eq!(JUNK_RULE_CODE, 2_026_101_801);
    assert_eq!(STORY_RULE, "story-inputs.2026-10-18.3");
    assert_eq!(STORY_RULE_CODE, 2_026_101_803);
    assert_eq!(
        RULES
            .map(|(field, code)| format!("{field}:{code}"))
            .join(","),
        "j1:JUNK_LOSS_NO_GROWTH,j2:JUNK_CAPITAL_IMPAIRED,j3:JUNK_DILUTION_REPEAT,\
         j4:JUNK_DESIGNATION_HISTORY,j5:JUNK_AUDIT,j6:JUNK_CONTROL_CHANGE,j7:JUNK_LONG_DECAY,\
         j8:JUNK_PENNY_OR_SPAC"
    );
    assert_eq!(
        JUNK_FIELDS.join(","),
        "session,rule,j1,j1_cause,j1_as_of,j2,j2_cause,j2_as_of,j3,j3_cause,j3_as_of,j4,j4_cause,\
         j4_as_of,j5,j5_cause,j5_as_of,j6,j6_cause,j6_as_of,j7,j7_cause,j7_as_of,j8,j8_cause,j8_as_of"
    );
    assert_eq!(
        JUNK_CAUSES
            .iter()
            .map(|(c, n)| format!("{c}:{n}"))
            .collect::<Vec<_>>()
            .join(","),
        "1:LOSS_TWO_YEARS_NO_GROWTH,2:EQUITY_BELOW_CAPITAL_STOCK,3:NEGATIVE_EQUITY_OPERATING_LOSS,\
         4:DILUTION_FILINGS,5:SHARES_GROWTH,6:DESIGNATION_OBSERVED,7:DESIGNATION_FILING,\
         8:AUDIT_FILING,9:CONTROL_CHANGES,10:LONG_DECAY_NO_IMPROVEMENT,11:PENNY,12:SPAC_NAME,\
         13:SPAC_SIC,20:PROFITABLE_YEAR,21:GROWTH_EXEMPT,22:EQUITY_AT_OR_ABOVE_CAPITAL_STOCK,\
         23:POSITIVE_EQUITY,24:NEGATIVE_EQUITY_OPERATING_PROFIT,25:UNDER_THRESHOLD_IN_WINDOW,\
         26:NO_DEEP_DRAWDOWN,27:OPERATING_PROFIT_IMPROVING,28:PRICE_AND_FORM_OK,40:NO_STATEMENT,\
         41:ANNUAL_SHORT,42:INPUT_MISSING,43:CURRENCY_CHANGE,44:WINDOW_SHORT,\
         45:SHARES_WINDOW_SHORT,46:SHARE_ACTION_IN_WINDOW,47:SHARES_START_MISSING,\
         48:D1_HISTORY_SHORT,49:SERIES_CUT,50:NO_BAR,51:NAME_MISSING,52:SOURCE_NOT_ACTIVE,\
         53:SEC_FILER_NOT_READ,54:SEC_LIST_WINDOW_SHORT,55:SEC_FILER_READ_STALE,\
         56:DEI_HISTORY_SHORT,57:LISTING_NOTICE_UNREAD,58:SIC_NOT_STATED"
    );
    assert_eq!(
        STORY_FIELDS.join(","),
        "session,rule,eg_oi_yoy_pct,eg_rev_yoy_pct,eg_turnaround,eg_period,eg_as_of,eg_cause,\
         es_surprise_pct,es_period_end,es_as_of,es_cause,cf_severity,cf_age,cf_count,cf_as_of,\
         cf_cause,ns_as_of,ns_good_3d,ns_bad_3d,ns_neutral_3d,ns_good_60d,ns_bad_60d,\
         ns_neutral_60d,ns_tone_rule,ns_cause,tl_themes,tl_top_pct,\
         tl_theme_ret20_pct,tl_weight_bp,tl_as_of,tl_cause,sm_net5_adv_pct,sm_net20_adv_pct,\
         sm_streak,sm_13f_change_pct,sm_flow_as_of,sm_flow_cause,sm_ud_ratio50,sm_ud_cause,\
         q_cash_quality,q_earn_yield,q_ey_pctile,q_as_of,q_cash_cause,q_ey_cause,it_treasury_60d,\
         it_as_of,it_treasury_cause,it_insider_net,it_insider_cause,ac_clear,ac_worst,ac_days,\
         ac_as_of,ac_cause"
    );
    assert_eq!(
        STORY_CAUSES
            .iter()
            .map(|(c, n)| format!("{c}:{n}"))
            .collect::<Vec<_>>()
            .join(","),
        "1:NO_STATEMENT,2:PERIOD_BASE_MISSING,3:INPUT_MISSING,4:CURRENCY_CHANGE,\
         5:BASE_NOT_POSITIVE,6:NO_CONSENSUS_SOURCE,7:NO_SURPRISE_ROW,8:SURPRISE_STALE,\
         9:ESTIMATE_ZERO,10:SOURCE_NOT_ACTIVE,11:WINDOW_SHORT,12:NOT_IN_COVERAGE,13:READ_STALE,\
         14:READ_GAP,15:NEWS_COUNT_HISTORY_SHORT,16:BASE_ZERO,17:NOT_IN_THEME,18:BASKET_RETURN_UNKNOWN,\
         19:FLOW_NOT_INGESTED,20:FLOW_SESSION_NOT_COVERED,21:ADV_UNKNOWN,22:D1_HISTORY_SHORT,\
         23:SERIES_CUT,24:NO_BAR,25:NO_DOWN_VOLUME,26:NO_MARKET_WIDE_SOURCE,27:SESSIONS_SHORT,\
         28:ESTIMATE_HISTORY_SHORT,29:OUT_OF_SCOPE,30:SEC_FILER_NOT_READ,\
         31:SEC_LIST_WINDOW_SHORT,32:SEC_FILER_READ_STALE,33:INSIDER_KIND_UNSPLIT,\
         34:NEWS_TONE_HISTORY_SHORT"
    );
}

/// The weekdays of September 2026 and October 1–2: the synthetic market's sessions.
fn sessions() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = NaiveDate::from_ymd_opt(2026, 9, 1).expect("a date");
    let last = NaiveDate::from_ymd_opt(2026, 10, 2).expect("a date");
    while day <= last {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            out.push(day);
        }
        day = day.succ_opt().expect("a date");
    }
    out
}

/// Lane `i`'s ticker: `100000` + i.
fn ticker(i: usize) -> String {
    format!("{:06}", 100_000 + i)
}

/// 100 KR lanes, flat closes (`100000` at ₩800 — a penny stock — the others ₩5,000 + i), one
/// partition per month.
fn write_bars(canonical: &Path) {
    let mut by_month: BTreeMap<String, Vec<(String, NaiveDate, i64)>> = BTreeMap::new();
    for i in 0..100 {
        let close = if i == 0 { 800 } else { 5_000 + i as i64 };
        for day in sessions() {
            by_month
                .entry(day.format("%Y-%m").to_string())
                .or_default()
                .push((ticker(i), day, close));
        }
    }
    for (month, rows) in by_month {
        let n = rows.len();
        let i64s = |f: &dyn Fn(&(String, NaiveDate, i64)) -> i64| -> ArrayRef {
            Arc::new(Int64Array::from_iter_values(rows.iter().map(f)))
        };
        let columns: Vec<ArrayRef> = vec![
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.0.clone()),
            )),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n("KR", n))),
            i64s(&|r| kst(r.1, 9)),
            i64s(&|r| r.2),
            i64s(&|r| r.2),
            i64s(&|r| r.2),
            i64s(&|r| r.2),
            Arc::new(UInt8Array::from_iter_values(std::iter::repeat_n(0u8, n))),
            i64s(&|_| 100_000),
            Arc::new(Int64Array::from_iter(
                rows.iter().map(|r| Some(r.2 * 100_000)),
            )),
            i64s(&|r| kst(r.1, 18)),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "HEALTHY", n,
            ))),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "krx_openapi",
                n,
            ))),
            Arc::new(UInt32Array::from_iter_values(std::iter::repeat_n(0u32, n))),
        ];
        let batch = RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns)
            .expect("bars batch");
        commit_partition(&CommitRequest {
            root: canonical,
            dataset: "bars",
            partition: &format!("market=KR/tf=D1/period={month}"),
            batches: &[batch],
            schema_version: "bars.v1",
            key_columns: &["instrument_id", "ts_ns", "revision"],
            expected_prev: 0,
            writer_id: "test",
            source_revisions: &["id-scheme:raw".to_string()],
            heartbeat_rows: None,
        })
        .expect("commit bars");
    }
}

fn resolve(ticker: &str, _at: i64) -> Option<String> {
    Some(format!("KR-000{ticker}"))
}

/// The committed rows of `set` (October 2026): instrument → feature → (value, quality).
fn committed(
    features: &Path,
    set: &str,
) -> BTreeMap<String, BTreeMap<String, (Option<f64>, String)>> {
    let partition = instrument_features_segment(MarketId::Kr, set, "2026-10");
    let (_, batches) = read_committed(features, "features", &partition)
        .expect("read")
        .expect("committed");
    let mut out: BTreeMap<String, BTreeMap<String, (Option<f64>, String)>> = BTreeMap::new();
    for row in feature_rows(&batches).expect("rows") {
        let value = row.value.or_else(|| row.value_raw.map(|raw| raw as f64));
        out.entry(row.instrument_id.to_string())
            .or_default()
            .insert(row.feature_id.to_string(), (value, row.quality.to_string()));
    }
    out
}

/// Every lane gets the anchor, the rule and eight verdicts; with nothing but bars committed, the
/// penny lane holds J8, the rest of J8 is unjudged for want of a name, and every rule whose source
/// holds nothing names `SOURCE_NOT_ACTIVE` — none passes.
#[test]
fn junk_and_story_rows_for_every_lane() {
    let tmp = Temp::new("run");
    let data = tmp.0.clone();
    let roots = Roots {
        analysis: data.join("lake").join("analysis"),
        canonical: data.join("lake").join("canonical"),
        features: data.join("lake").join("features"),
        state: data.join("state"),
        theme_table: data.join("config").join("theme_etfs.v1.json"),
    };
    write_bars(&roots.canonical);
    let now = kst(NaiveDate::from_ymd_opt(2026, 10, 5).expect("a date"), 21);
    let clock = Clock::new("KR", None, now).expect("clock");
    let families = Families {
        fund: false,
        flow: false,
        short: false,
        select: false,
        junk: true,
        story: true,
    };
    let report = si::run("KR", &roots, clock, families, &resolve, false).expect("run");
    let junk = committed(&roots.features, "scrin_junk");
    assert_eq!(junk.len(), 100, "one instrument per lane");
    let penny = &junk["KR-000100000"];
    let value = |rows: &BTreeMap<String, (Option<f64>, String)>, field: &str| {
        rows.get(field).map(|(v, q)| (*v, q.clone()))
    };
    assert_eq!(
        value(penny, "scrin_junk__session"),
        Some((Some(20_261_002.0), "HEALTHY".into()))
    );
    assert_eq!(
        value(penny, "scrin_junk__rule"),
        Some((Some(2_026_101_801.0), "HEALTHY".into()))
    );
    assert_eq!(
        value(penny, "scrin_junk__j8"),
        Some((Some(1.0), "HEALTHY".into()))
    );
    assert_eq!(
        value(penny, "scrin_junk__j8_cause"),
        Some((Some(11.0), "HEALTHY".into()))
    );
    assert_eq!(
        value(penny, "scrin_junk__j8_as_of"),
        Some((Some(20_261_002.0), "HEALTHY".into()))
    );
    // No statement: J1 unjudged, never 0.
    assert_eq!(
        value(penny, "scrin_junk__j1"),
        Some((None, "MISSING".into()))
    );
    assert_eq!(
        value(penny, "scrin_junk__j1_cause"),
        Some((Some(40.0), "HEALTHY".into()))
    );
    // DS005 / the share history / the designation sources hold nothing.
    for field in ["j3", "j4", "j5", "j6"] {
        assert_eq!(
            value(penny, &format!("scrin_junk__{field}")),
            Some((None, "MISSING".into()))
        );
        assert_eq!(
            value(penny, &format!("scrin_junk__{field}_cause")),
            Some((Some(52.0), "HEALTHY".into())),
            "{field}"
        );
    }
    // 24 sessions: the 756-session drawdown is short.
    assert_eq!(
        value(penny, "scrin_junk__j7_cause"),
        Some((Some(48.0), "HEALTHY".into()))
    );
    // A lane over the floor without a name: J8 unjudged.
    let other = &junk["KR-000100001"];
    assert_eq!(
        value(other, "scrin_junk__j8"),
        Some((None, "MISSING".into()))
    );
    assert_eq!(
        value(other, "scrin_junk__j8_cause"),
        Some((Some(51.0), "HEALTHY".into()))
    );
    assert_eq!(report.decided["scrin_junk__j8"], (1, 0));
    assert_eq!(
        report.unknown["scrin_junk__j1"]["JUNK_J1_UNJUDGED:NO_STATEMENT"],
        100
    );
    assert_eq!(
        report.unknown["scrin_junk__j8"]["JUNK_J8_UNJUDGED:NAME_MISSING"],
        99
    );
    // The story set: the anchor and, per component, why it is missing.
    let story = committed(&roots.features, "scrin_story");
    assert_eq!(story.len(), 100);
    let rows = &story["KR-000100000"];
    assert_eq!(
        value(rows, "scrin_story__session"),
        Some((Some(20_261_002.0), "HEALTHY".into()))
    );
    for (component, cause) in [
        ("eg", 1.0),
        ("es", 10.0),
        ("cf", 10.0),
        ("ns", 10.0),
        ("tl", 10.0),
        ("sm_flow", 10.0),
        ("sm_ud", 22.0),
        ("q_cash", 1.0),
        ("q_ey", 1.0),
        ("it_treasury", 10.0),
        ("it_insider", 33.0),
        ("ac", 10.0),
    ] {
        assert_eq!(
            value(rows, &format!("scrin_story__{component}_cause")),
            Some((Some(cause), "HEALTHY".into())),
            "{component}"
        );
    }
    assert_eq!(
        value(rows, "scrin_story__sm_ud_ratio50"),
        Some((None, "MISSING".into()))
    );
    assert!(
        rows.keys()
            .all(|f| STORY_FIELDS.contains(&f.trim_start_matches("scrin_story__"))),
        "every row is a documented field"
    );
    assert!(
        junk.values()
            .flat_map(|r| r.keys())
            .all(|f| JUNK_FIELDS.contains(&f.trim_start_matches("scrin_junk__"))),
        "every row is a documented field"
    );
}

/// The KR news days: a stored day is kept as stored, a day the reads cover and nothing stored is
/// counted and toned from the held items (and written), a day stored without its tone gets the
/// tone from them (only the tone written); outside the 20 whole held days nothing is counted
/// afresh.
#[test]
fn kr_news_days_fill_only_what_is_missing() {
    use std::collections::BTreeSet;

    use stock_analysis::news_tone::{Tone, ToneCounts};
    use stock_analysis::screen_sources::{StoredNewsDay, TickerNews};

    let as_of = 20_000;
    let mut stored: BTreeMap<i32, StoredNewsDay> = BTreeMap::new();
    let toned = |good, bad, neutral| StoredNewsDay {
        items: Some(good + bad + neutral),
        good: Some(good),
        bad: Some(bad),
        neutral: Some(neutral),
        tone_rule: Some(stock_analysis::news_tone::RULE_CODE),
    };
    stored.insert(as_of - 40, toned(1, 0, 0));
    stored.insert(as_of - 3, toned(0, 2, 0));
    stored.insert(
        as_of - 2,
        StoredNewsDay {
            items: Some(5),
            ..StoredNewsDay::default()
        },
    );
    let own = TickerNews {
        reads: Vec::new(),
        published: vec![as_of - 3, as_of - 2, as_of - 2, as_of - 1, as_of - 30],
        tones: vec![Tone::Good, Tone::Bad, Tone::Neutral, Tone::Good, Tone::Bad],
    };
    let covered: BTreeSet<i32> = ((as_of - 45)..as_of).collect();
    let (counts, tones, write) = si::kr_news_days(&stored, &own, &covered, as_of);
    // Stored as stored (the held item of as_of − 3 does not change it).
    assert_eq!(counts.get(&(as_of - 3)), Some(&2));
    assert_eq!(
        tones.get(&(as_of - 3)),
        Some(&Some(ToneCounts {
            good: 0,
            bad: 2,
            neutral: 0
        }))
    );
    // Stored without a tone: the items stand, the tone comes from the held items.
    assert_eq!(counts.get(&(as_of - 2)), Some(&5));
    assert_eq!(
        tones.get(&(as_of - 2)),
        Some(&Some(ToneCounts {
            good: 0,
            bad: 1,
            neutral: 1
        }))
    );
    // Nothing stored: counted and toned.
    assert_eq!(counts.get(&(as_of - 1)), Some(&1));
    // Beyond the 20 held days: not counted afresh (as_of − 30's item), the stored day stands.
    assert_eq!(counts.get(&(as_of - 30)), None);
    assert_eq!(counts.get(&(as_of - 40)), Some(&1));
    assert_eq!(
        write,
        vec![
            (as_of - 19, Some(0), ToneCounts::default()),
            (as_of - 18, Some(0), ToneCounts::default()),
            (as_of - 17, Some(0), ToneCounts::default()),
            (as_of - 16, Some(0), ToneCounts::default()),
            (as_of - 15, Some(0), ToneCounts::default()),
            (as_of - 14, Some(0), ToneCounts::default()),
            (as_of - 13, Some(0), ToneCounts::default()),
            (as_of - 12, Some(0), ToneCounts::default()),
            (as_of - 11, Some(0), ToneCounts::default()),
            (as_of - 10, Some(0), ToneCounts::default()),
            (as_of - 9, Some(0), ToneCounts::default()),
            (as_of - 8, Some(0), ToneCounts::default()),
            (as_of - 7, Some(0), ToneCounts::default()),
            (as_of - 6, Some(0), ToneCounts::default()),
            (as_of - 5, Some(0), ToneCounts::default()),
            (as_of - 4, Some(0), ToneCounts::default()),
            (
                as_of - 2,
                None,
                ToneCounts {
                    good: 0,
                    bad: 1,
                    neutral: 1
                }
            ),
            (
                as_of - 1,
                Some(1),
                ToneCounts {
                    good: 1,
                    bad: 0,
                    neutral: 0
                }
            ),
        ]
    );
}

/// After three weeks without a run (the stored days end 22 days back), the held items no longer
/// hold whole the day the prune began to delete — the pass and the prune judge a day ahead, so
/// items published 20 days back are going, some gone: that day and the ones before are not counted
/// from what is left (the windows name the hole, `READ_GAP`, never a short count); the 20 days
/// [`stock_analysis::screen_sources::NAVER_ITEM_DAYS`] keeps whole are.
#[test]
fn kr_news_days_after_a_three_week_stop_count_only_the_whole_days() {
    use std::collections::BTreeSet;

    use stock_analysis::news_tone::Tone;
    use stock_analysis::screen_sources::{NAVER_ITEM_DAYS, StoredNewsDay, TickerNews};

    assert_eq!(NAVER_ITEM_DAYS, 20, "21 days less the daily job's interval");
    let as_of = 20_000;
    let stored: BTreeMap<i32, StoredNewsDay> = ((as_of - 90)..=(as_of - 22))
        .map(|d| {
            (
                d,
                StoredNewsDay {
                    items: Some(1),
                    good: Some(0),
                    bad: Some(0),
                    neutral: Some(1),
                    tone_rule: Some(stock_analysis::news_tone::RULE_CODE),
                },
            )
        })
        .collect();
    // What the prune left: one of as_of − 20's three items (the others published earlier that
    // day are gone), and two items a day since.
    let mut published = vec![as_of - 20];
    for d in (as_of - 19)..as_of {
        published.extend([d, d]);
    }
    let tones = vec![Tone::Neutral; published.len()];
    let own = TickerNews {
        reads: Vec::new(),
        published,
        tones,
    };
    let covered: BTreeSet<i32> = ((as_of - 63)..as_of).collect();
    let (counts, _, write) = si::kr_news_days(&stored, &own, &covered, as_of);
    assert_eq!(
        counts.get(&(as_of - 22)),
        Some(&1),
        "stored before the stop"
    );
    assert_eq!(
        counts.get(&(as_of - 21)),
        None,
        "never stored, its items gone"
    );
    assert_eq!(
        counts.get(&(as_of - 20)),
        None,
        "partly deleted: not counted from what is left"
    );
    assert_eq!(counts.get(&(as_of - 19)), Some(&2));
    assert_eq!(counts.get(&(as_of - 1)), Some(&2));
    let written: Vec<i32> = write.iter().map(|(d, _, _)| *d).collect();
    assert_eq!(written, ((as_of - 19)..as_of).collect::<Vec<_>>());
}

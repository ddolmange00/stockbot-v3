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
use stock_analysis::story_inputs::{
    Cause, STORY_CAUSES, STORY_FIELDS, STORY_RULE, STORY_RULE_CODE,
};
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
    assert_eq!(SCREEN_INPUTS_RULE, "screen-inputs.2026-10-19.1");
    assert_eq!(JUNK_RULE, "junk.2026-10-18.1");
    assert_eq!(JUNK_RULE_CODE, 2_026_101_801);
    assert_eq!(STORY_RULE, "story-inputs.2026-10-19.3");
    assert_eq!(STORY_RULE_CODE, 2_026_101_903);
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
         cf_cause,ns_as_of,ns_good_3d,ns_bad_3d,ns_neutral_3d,ns_tone_rule,ns_cause,tl_themes,\
         tl_top_pct,\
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
         34:NEWS_TONE_HISTORY_SHORT,35:NEWS_ITEMS_PAST_TERMS_WINDOW"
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
    // KR news is no row (lead 2026-10-19 (b), Naver terms K1 2.3): the runner counts the held items
    // at the decision (`story_inputs::kr_news_tone`).
    assert!(
        rows.keys().all(|f| !f.starts_with("scrin_story__ns_")),
        "no KR news row: {:?}",
        rows.keys()
            .filter(|f| f.starts_with("scrin_story__ns_"))
            .collect::<Vec<_>>()
    );
    assert!(
        rows.keys()
            .all(|f| STORY_FIELDS.contains(&f.trim_start_matches("scrin_story__"))),
        "every row is a documented field"
    );
    // The 꿀종목 set (`stock_analysis::honey`): one judgement per name on its own story rows —
    // nothing known, so no score, not listed, every item's cause the story component's, and the
    // 24 sessions too short for the price states.
    let honey = committed(&roots.features, "scrin_honey");
    assert_eq!(honey.len(), 100, "one instrument per lane");
    let rows = &honey["KR-000100000"];
    for (field, expect) in [
        ("session", Some(20_261_002.0)),
        ("rule", Some(stock_analysis::honey::HONEY_RULE_CODE as f64)),
        ("listed", Some(0.0)),
        ("score_ppm", None),
        ("grade", None),
        ("coverage_ppm", Some(0.0)),
        ("f_earn_growth", None),
        ("earn_growth_cause", Some(1.0)),
        ("quality_cause", Some(1.0)),
        ("catalyst_filing_cause", Some(10.0)),
        ("adverse_clear_cause", Some(10.0)),
        ("since", None),
        ("ext200_pct", None),
        ("price_cause", Some(Cause::D1HistoryShort.code() as f64)),
        ("tag_pullback", None),
    ] {
        assert_eq!(
            value(rows, &format!("scrin_honey__{field}")).map(|(v, _)| v),
            Some(expect),
            "{field}"
        );
    }
    assert!(
        report.notes.iter().any(|n| n
            == "honey KR: 0 of 100 names graded S (꿀종목), 0 listed since an earlier session"),
        "{:?}",
        report.notes
    );
    assert!(
        junk.values()
            .flat_map(|r| r.keys())
            .all(|f| JUNK_FIELDS.contains(&f.trim_start_matches("scrin_junk__"))),
        "every row is a documented field"
    );
}

/// The news days of one name, KR and US one rule (G2-T4 2026-10-19, Naver terms K1 2.3): the held
/// items of the covered days, counted and toned each run — nothing stored. KR counts from
/// [`si::kr_floor`] on (the 20 whole days held); a day before it is not counted from what is left
/// of it, so the windows name the hole. The story's and `news_activity`'s windows fit inside.
#[test]
fn news_days_count_the_held_items_of_the_whole_days() {
    use std::collections::BTreeSet;

    use stock_analysis::news_tone::{Tone, ToneCounts};
    use stock_analysis::screen_sources::{NAVER_ITEM_DAYS, TickerNews};
    use stock_analysis::story_inputs::{NEWS_BASE_DAYS, NEWS_RECENT_DAYS};

    assert_eq!(NAVER_ITEM_DAYS, 20, "21 days less the daily job's interval");
    assert_eq!(
        NEWS_BASE_DAYS, 15,
        "inside the held days with a read a day old"
    );
    let as_of = 20_000;
    assert_eq!(si::kr_floor(as_of), as_of - 19);
    // The oldest day either window reads, the newest read a day old: inside the held days.
    assert!((as_of - 1) - NEWS_RECENT_DAYS - NEWS_BASE_DAYS >= si::kr_floor(as_of));
    // What a prune left of as_of − 20 (one of its items) and two items a day since.
    let mut published = vec![as_of - 20];
    let mut tones = vec![Tone::Bad];
    for d in (as_of - 19)..as_of {
        published.extend([d, d]);
        tones.extend([Tone::Good, Tone::Neutral]);
    }
    let own = TickerNews {
        reads: Vec::new(),
        published,
        tones,
    };
    let covered: BTreeSet<i32> = ((as_of - 63)..as_of).collect();
    let (counts, by_tone) = si::news_days(&own, &covered, Some(si::kr_floor(as_of)));
    assert_eq!(counts.keys().next().copied(), Some(as_of - 19));
    assert_eq!(
        counts.get(&(as_of - 20)),
        None,
        "partly deleted: not counted"
    );
    assert_eq!(counts.get(&(as_of - 19)), Some(&2));
    assert_eq!(counts.len(), 19);
    assert_eq!(
        by_tone.get(&(as_of - 1)),
        Some(&Some(ToneCounts {
            good: 1,
            bad: 0,
            neutral: 1
        }))
    );
    // A covered day without an item is a known 0.
    let sparse = TickerNews {
        reads: Vec::new(),
        published: vec![as_of - 2],
        tones: vec![Tone::Good],
    };
    let (counts, _) = si::news_days(&sparse, &covered, Some(si::kr_floor(as_of)));
    assert_eq!(counts.get(&(as_of - 5)), Some(&0));
    // US: no floor — every covered day.
    let (counts, _) = si::news_days(&own, &covered, None);
    assert_eq!(counts.keys().next().copied(), Some(as_of - 63));
    assert_eq!(counts.get(&(as_of - 20)), Some(&1));
}

/// The runner's KR news tone (lead 2026-10-19 (b)): the held rows counted at the decision — the
/// reads and the relevant items received by it, the items published by it, the recent window by
/// tone; a replay reaching before the days the store held whole at the read says so, never a count
/// of what is left; an item not about the company is not counted.
#[test]
fn the_runner_counts_the_kr_news_tone_at_the_decision() {
    use stock_analysis::company_news::{OK, naver_item, naver_read_row};
    use stock_analysis::news_relevance::ListedNames;
    use stock_analysis::news_tone::ToneCounts;
    use stock_analysis::story_inputs::{Cause, held_news, kr_news_tone};

    const DAY: i64 = 86_400_000_000_000;
    // Seoul noon of 2026-10-15 and the days before it (UTC ns).
    let noon = |back: i64| 1_792_033_200_000_000_000 - back * DAY;
    let day = |back: i64| {
        chrono::NaiveDate::from_ymd_opt(2026, 10, 15).expect("a day") - chrono::Duration::days(back)
    };
    let mut rows = Vec::new();
    for back in 0..20 {
        rows.push(naver_read_row(
            "005930",
            Some("KR-000000335"),
            Some("삼성전자"),
            day(back),
            Some(1),
            OK,
            noon(back),
            noon(back),
        ));
    }
    let item = |key: &str, back: i64, title: &str, desc: &str| {
        naver_item(
            "005930",
            "KR-000000335",
            "삼성전자",
            "Thu, 15 Oct 2026 12:00:00 +0900",
            noon(back) - 3_600_000_000_000,
            title,
            desc,
            &format!("https://news.example.com/{key}"),
            noon(back) - 1,
            noon(back) - 1,
        )
    };
    rows.push(item("a", 1, "삼성전자 수주", ""));
    rows.push(item("b", 2, "삼성전자 급락", ""));
    rows.push(item("c", 2, "삼성전자 주가 급락", ""));
    rows.push(item("d", 3, "삼성전자 사옥 방문기", ""));
    rows.push(item("x", 1, "스페인 축구 소식", "삼성전자 TV 로 시청"));
    let names = ListedNames::from_names(["삼성전자".to_string()]);
    let held = held_news(&rows, &names);
    let mine = &held["005930"];
    let at = noon(0) + 3_600_000_000_000;
    let tone = kr_news_tone(mine, at, at);
    assert_eq!(
        tone.recent,
        Ok(ToneCounts {
            good: 1,
            bad: 2,
            neutral: 1
        }),
        "the passing mention is not counted"
    );
    // The decision of four days back: what was received by then.
    let earlier = kr_news_tone(mine, noon(4) + 3_600_000_000_000, at);
    assert_eq!(
        earlier.recent,
        Ok(ToneCounts::default()),
        "the three days before that decision held no item"
    );
    // A replay 18 days back, read now: the recent window is before the days held whole.
    let old = kr_news_tone(mine, noon(18), at);
    assert_eq!(old.recent, Err(Cause::NewsItemsPastTermsWindow));
    assert_eq!(
        Cause::NewsItemsPastTermsWindow.name(),
        "NEWS_ITEMS_PAST_TERMS_WINDOW"
    );
}

fn roots_under(data: &Path) -> Roots {
    Roots {
        analysis: data.join("lake").join("analysis"),
        canonical: data.join("lake").join("canonical"),
        features: data.join("lake").join("features"),
        state: data.join("state"),
        theme_table: data.join("config").join("theme_etfs.v1.json"),
    }
}

/// The grade fill's story columns of named lanes (정민님 2026-10-28, `grade_inputs`): the rows of the
/// names alone — the market-wide ranks still read over every lane — and nothing written: no
/// `scrin_story` partition exists after it.
#[test]
fn the_grade_fill_reads_the_named_lanes_alone_and_writes_nothing() {
    let tmp = Temp::new("fill");
    let roots = roots_under(&tmp.0);
    write_bars(&roots.canonical);
    let day = NaiveDate::from_ymd_opt(2026, 10, 5).expect("a date");
    let clock = Clock::new("KR", None, kst(day, 21)).expect("clock");
    let names: std::collections::BTreeSet<String> = [ticker(3)].into_iter().collect();
    let (_, rows) = si::story_rows_for("KR", &roots, clock, &names, &resolve).expect("the rows");
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row.instrument_id == "KR-000100003"));
    assert!(
        rows.iter().any(
            |row| row.feature_id == "scrin_story__session" && row.value_raw == Some(20_261_002)
        )
    );
    assert!(
        rows.iter()
            .any(|row| row.feature_id.starts_with("scrin_honey__"))
    );
    let partition = instrument_features_segment(MarketId::Kr, "scrin_story", "2026-10");
    assert!(
        read_committed(&roots.features, "features", &partition)
            .expect("read")
            .is_none(),
        "nothing committed"
    );
}

/// The runner's names for the fill: the newest session's A/B rows still A/B and the held names of
/// the market — not a row fallen to C, an older session, another market or a closed position.
fn write_runtime(dir: &Path) {
    std::fs::create_dir_all(dir).expect("state dir");
    let conn = rusqlite::Connection::open(dir.join("runtime.sqlite")).expect("runtime");
    conn.execute_batch(
        "CREATE TABLE candidate_day (session TEXT, market TEXT, symbol TEXT, strategy TEXT,
                                     grade TEXT, last_grade TEXT);
         CREATE TABLE open_positions (market TEXT, instrument_id TEXT, qty_raw INTEGER);
         INSERT INTO candidate_day VALUES
           ('2026-10-05', 'KR', '100003', 'S1', 'A', NULL),
           ('2026-10-05', 'KR', 'KRX:100005', 'S2', 'B', NULL),
           ('2026-10-05', 'KR', '100005', 'S3', 'A', NULL),
           ('2026-10-05', 'KR', '100009', 'S1', 'A', 'C'),
           ('2026-10-02', 'KR', '100011', 'S1', 'A', NULL),
           ('2026-10-05', 'US', 'AAPL', 'S1', 'A', NULL);
         INSERT INTO open_positions VALUES ('KR', '100007', 10), ('KR', '100013', 0),
                                           ('US', 'MSFT', 5);",
    )
    .expect("fixture rows");
}

/// The fill's plan over the synthetic market: the runner's names only (never another lane); the
/// news of each — no KR item held — asked of the Naver producer with its cause; the earnings growth
/// (no statement in the cache) asked of the DART statements producer; the US-only producers not
/// asked in KR. After a fetch, the record states what is present, fetched now and still missing,
/// one small record a name in the market-day file the planner and the desk read.
#[test]
fn the_grade_fill_plans_the_runners_names_only() {
    use stock_analysis::grade_inputs::{self as gi, Fetch};
    use stock_strategy::playbook::story;
    let tmp = Temp::new("plan");
    let roots = roots_under(&tmp.0);
    write_bars(&roots.canonical);
    let day = NaiveDate::from_ymd_opt(2026, 10, 5).expect("a date");
    let clock = Clock::new("KR", None, kst(day, 21)).expect("clock");
    let state = tmp.0.join("runtime-state");
    write_runtime(&state);
    let read = gi::runtime_names(&[state], "KR").expect("runtime read");
    assert_eq!(read.session.as_deref(), Some("2026-10-05"));
    let tickers: Vec<&str> = read.names.keys().map(String::as_str).collect();
    assert_eq!(tickers, ["100003", "100005", "100007"]);
    assert_eq!(
        read.names["100007"],
        [gi::HELD]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    );
    let plan = gi::plan("KR", &roots, clock, &read.names, &resolve).expect("plan");
    let lists = plan.fetch_lists();
    let three = ["100003".to_string(), "100005".into(), "100007".into()];
    assert_eq!(
        lists.get(&Fetch::NaverNews).map(Vec::as_slice),
        Some(three.as_slice())
    );
    assert_eq!(
        lists.get(&Fetch::DartStatements).map(Vec::as_slice),
        Some(three.as_slice())
    );
    assert!(!lists.contains_key(&Fetch::FinnhubEarnings));
    assert!(!lists.contains_key(&Fetch::FinnhubNews));
    for name in &plan.names {
        assert_eq!(name.story_session, Some(20_261_002), "{}", name.symbol);
        let item = |id: &str| name.items.iter().find(|i| i.item == id).expect("an item");
        let news = item(story::NEWS_TONE);
        assert_eq!(
            (news.known, news.cause.as_deref(), news.fetch),
            (false, Some("NOT_IN_COVERAGE"), Some(Fetch::NaverNews))
        );
        let growth = item(story::EARN_GROWTH);
        assert_eq!(
            (growth.known, growth.cause.as_deref(), growth.fetch),
            (false, Some("NO_STATEMENT"), Some(Fetch::DartStatements))
        );
    }
    let doc = plan.to_json(&serde_json::json!({"names_from": "RUNTIME"}));
    assert_eq!(doc["schema"], gi::SCHEMA);
    assert_eq!(doc["fetch"]["NAVER_NEWS"].as_array().map(Vec::len), Some(3));
    assert_eq!(doc["names"].as_array().map(Vec::len), Some(3));
    // A fetched input is used: once the store holds a complete Naver read of 100003 today, the plan
    // counts its news (no item: a known neutral tone) and asks the Naver producer for the other two.
    let news_read = stock_analysis::company_news::naver_read_row(
        "100003",
        Some("KR-000100003"),
        Some("합성"),
        day,
        Some(0),
        stock_analysis::company_news::OK,
        kst(day, 20),
        kst(day, 20),
    );
    stock_analysis::company_news::commit(&roots.analysis, vec![news_read]).expect("a KR news read");
    let after = gi::plan("KR", &roots, clock, &read.names, &resolve).expect("plan");
    assert_eq!(
        after
            .fetch_lists()
            .get(&Fetch::NaverNews)
            .map(Vec::as_slice),
        Some(["100005".to_string(), "100007".into()].as_slice())
    );
    // The records against the plan: 100003's news FETCHED_NOW, the others' still MISSING with the
    // producer's outcome; the earnings growth MISSING (the statement lands at the next
    // analysis_universe).
    let asked = gi::asked_of(&doc);
    let outcomes: BTreeMap<String, String> = [
        ("NAVER_NEWS".to_owned(), "EXIT_0".to_owned()),
        ("DART_STATEMENTS".to_owned(), "EXIT_0".to_owned()),
    ]
    .into();
    let records = after.records(Some(&asked), &outcomes, "batch");
    let state_of = |symbol: &str, id: &str| {
        let record = records
            .iter()
            .find(|r| r.symbol == symbol)
            .expect("a record");
        let item = record.items.iter().find(|i| i.item == id).expect("an item");
        (item.state.clone(), item.cause.clone(), item.outcome.clone())
    };
    assert_eq!(
        state_of("100003", story::NEWS_TONE),
        (gi::FETCHED_NOW.to_owned(), None, Some("EXIT_0".to_owned()))
    );
    assert_eq!(
        state_of("100005", story::NEWS_TONE),
        (
            gi::MISSING.to_owned(),
            Some("NOT_IN_COVERAGE".to_owned()),
            Some("EXIT_0".to_owned())
        )
    );
    // The up/down volume needs 50 bars (the synthetic market holds 24): missing, its cause kept,
    // nothing asked (no one-name producer).
    assert_eq!(
        state_of("100005", story::SMART_MONEY_UD),
        (
            gi::MISSING.to_owned(),
            Some("D1_HISTORY_SHORT".to_owned()),
            None
        )
    );
    assert_eq!(
        state_of("100007", story::EARN_GROWTH).1.as_deref(),
        Some("NO_STATEMENT")
    );
    let path = gi::records_path(&tmp.0.join("state"), MarketId::Kr, "2026-10-05");
    let bytes = gi::write_records(&path, MarketId::Kr, "2026-10-05", records).expect("records");
    let file = gi::read_records(&path).expect("read").expect("a file");
    assert_eq!(file.records.len(), 3);
    assert_eq!(file.records["100003"].trigger, "batch");
    eprintln!(
        "grade records: 3 names, {bytes} bytes ({} a name)",
        bytes / 3
    );
    // A name the market has no lane of: no rows, nothing asked.
    let lone: BTreeMap<String, std::collections::BTreeSet<&'static str>> =
        [("999999".to_string(), [gi::REQUESTED].into_iter().collect())].into();
    let none = gi::plan("KR", &roots, clock, &lone, &resolve).expect("plan");
    assert!(none.fetch_lists().is_empty());
    assert_eq!(none.names[0].grade, Err("NO_D1_LANE".to_owned()));
}

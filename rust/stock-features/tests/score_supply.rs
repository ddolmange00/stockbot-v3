//! The score supply assembled in the layer (`stock_features::score_supply`, FEAT-SCORE-READINGS):
//! no host golden pins the runner's assembly, so this one pins its shape — every reading the host
//! states once, every record row produced, `regime_index_vs_sma200_pct` gone, every value of an
//! empty supply a cause, and the sector index context replacing the two sector rows in place.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use stock_data::calendar::UsRuleCalendar;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_features::{
    IndexLane, SectorIndexBook, SectorIndexState, SectorIndexes, SectorPick, Sources, Subject,
    SubjectAnchors, score_supply,
};
use stock_strategy::playbook::score::{
    RECORD_ROWS, REGIME_INDEX_VS_SMA200_PCT, RS_3M_VS_SECTOR_PP, SECTOR_RS_STRENGTH,
};

/// 2026-10-13 14:00 New York (EDT): a session's middle.
const NOW: i64 = 1_791_914_400 * 1_000_000_000;

fn subject() -> Subject {
    Subject {
        market: MarketId::Us,
        instrument: "NASDAQ:AAPL".to_owned(),
        session: None,
        anchors: SubjectAnchors {
            entry_e: Some(Price::new(10_000, 2).expect("E")),
            h: Some(Price::new(9_800, 2).expect("H")),
            ..SubjectAnchors::default()
        },
        params: BTreeMap::new(),
        setup: None,
        score: None,
    }
}

/// The host's readings (runner and draft) — 34 less `regime_index_vs_sma200_pct` — and the 26
/// record rows, each stated once; with nothing supplied, each a cause.
#[test]
fn an_empty_supply_states_every_reading_once_and_each_a_cause() {
    let supply = score_supply(&Sources::default(), &subject(), NOW);
    let ids: Vec<&str> = supply.stated.iter().map(|(id, _)| *id).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "an id stated twice: {ids:?}");
    assert!(!unique.contains(REGIME_INDEX_VS_SMA200_PCT));
    for (id, _) in RECORD_ROWS {
        assert!(unique.contains(id), "record row {id} not produced");
    }
    assert_eq!(supply.records.len(), RECORD_ROWS.len());
    assert!(
        supply.records.iter().all(
            |(_, _, reading)| reading.as_ref().err().map(|why| why.code) != Some("NO_PRODUCER")
        ),
        "{:?}",
        supply.records
    );
    // 3 D1 volume + 5 geometry + breadth + 3 heat + 2 RS + 5 index + 9 KR flows + 3 intraday +
    // rvol_tod + leader + 6 view (sma200_extension_pct since the V3 tables) + catalyst + no_news +
    // 11 book/flow + 4 draft + room + 3 zone.
    assert_eq!(ids.len(), 60, "{ids:?}");
    assert!(
        supply.stated.iter().all(|(_, reading)| reading.is_err()),
        "{:?}",
        supply.stated
    );
    assert!(
        supply
            .inputs
            .readings
            .iter()
            .all(|(_, value)| value.is_none())
    );
    assert!(supply.inputs.states.is_empty());
    assert_eq!(supply.regime, Err(("NO_REGIME_FACT", 1)));
    assert!(supply.inputs.regime.is_err());
    assert!(supply.sector_stamps.is_empty(), "no basis table, no stamps");
}

/// Where the deployment has a basis table and the instrument's sector picks an index, the context
/// replaces the two sector rows in place — one row each, the index's causes — and stamps the
/// index basis.
#[test]
fn the_index_context_replaces_the_sector_rows_in_place() {
    let mut sources = Sources::default();
    sources.set_calendar(Arc::new(
        UsRuleCalendar::nyse("score-supply-golden").expect("NYSE rules"),
    ));
    sources.set_sector_indexes(
        MarketId::Us,
        SectorIndexes {
            indexes: vec![("XLK".to_owned(), IndexLane::default())],
            basis: ("SPY".to_owned(), IndexLane::default()),
            book: SectorIndexBook {
                state: SectorIndexState::Read,
                rows: BTreeMap::new(),
            },
        },
    );
    sources.set_sector_pick(
        MarketId::Us,
        "NASDAQ:AAPL",
        Some(SectorPick::Index("XLK".into())),
    );
    let supply = score_supply(&sources, &subject(), NOW);
    let rows = |id: &str| {
        supply
            .stated
            .iter()
            .filter(|(stated, _)| *stated == id)
            .map(|(_, reading)| reading.clone())
            .collect::<Vec<_>>()
    };
    let sector = rows(RS_3M_VS_SECTOR_PP);
    assert_eq!(sector.len(), 1);
    assert_eq!(
        sector[0].as_ref().expect_err("an empty lane").code,
        "SECTOR_BASIS_SHORT"
    );
    let strength = rows(SECTOR_RS_STRENGTH);
    assert_eq!(strength.len(), 1);
    assert_eq!(
        strength[0].as_ref().expect_err("an empty basis").code,
        "MARKET_BASIS_SHORT"
    );
    assert!(
        supply
            .sector_stamps
            .iter()
            .any(|(label, _, _)| label == "sector_rows_basis_index"),
        "{:?}",
        supply.sector_stamps
    );
}

/// FLOW-1018 §1-3: the story items read the instrument's handed `scrin_story` run — every item
/// unknown with why when none is handed (`STORY_NOT_SUPPLIED`), when the reader found none (its
/// code) or when the run judged a session older than the one before the last completed one
/// (`STORY_RUN_STALE`: 2026-10-08 against Monday 2026-10-12 — 2026-10-28: the run of the session
/// before it, Friday 10-09, is read with its as-of, the plan passes running before the session's
/// own run is readable); a fresh run's columns become the items, a column the run lacks
/// `ROW_ABSENT`.
#[test]
fn the_story_items_read_a_fresh_run_only() {
    use stock_features::score_inputs::Missing;
    use stock_features::sources::StoryRun;
    use stock_strategy::playbook::story::{
        ADVERSE_CLEAR, ITEMS, NEWS_TONE, NEWS_TONE_RULE_CODE, QUALITY,
    };

    let causes_all = |sources: &Sources, cause: &str| {
        let story = score_supply(sources, &subject(), NOW).inputs.story;
        assert!(story.inputs.iter().all(|(_, raw)| raw.is_none()), "{cause}");
        assert_eq!(story.causes.len(), ITEMS.len(), "{cause}");
        assert!(
            story.causes.iter().all(|(_, why)| why == cause),
            "{cause}: {:?}",
            story.causes
        );
    };
    let mut sources = Sources::default();
    sources.set_calendar(Arc::new(
        UsRuleCalendar::nyse("score-supply-story").expect("NYSE rules"),
    ));
    causes_all(&sources, "STORY_NOT_SUPPLIED");
    sources.set_story(
        MarketId::Us,
        "NASDAQ:AAPL",
        Err(Missing {
            code: "FEATURES_NO_LAKE",
            value: 1,
            detail: "no features lake named".to_owned(),
        }),
    );
    causes_all(&sources, "FEATURES_NO_LAKE");
    let run = |session: &str| StoryRun {
        session: chrono::NaiveDate::parse_from_str(session, "%Y-%m-%d").expect("date"),
        columns: BTreeMap::from([
            ("ns_tone_rule".to_owned(), Ok(NEWS_TONE_RULE_CODE as f64)),
            ("ns_good_3d".to_owned(), Ok(3.0)),
            ("ns_bad_3d".to_owned(), Ok(0.0)),
            ("ns_good_60d".to_owned(), Ok(10.0)),
            ("ns_bad_60d".to_owned(), Ok(0.0)),
            ("ac_clear".to_owned(), Ok(1.0)),
            ("q_cash_quality".to_owned(), Err("NO_STATEMENT".to_owned())),
        ]),
    };
    sources.set_story(MarketId::Us, "NASDAQ:AAPL", Ok(run("2026-10-08")));
    causes_all(&sources, "STORY_RUN_STALE");
    sources.set_story(MarketId::Us, "NASDAQ:AAPL", Ok(run("2026-10-09")));
    let lagged = score_supply(&sources, &subject(), NOW).inputs.story;
    assert_eq!(
        lagged.session,
        Some(chrono::NaiveDate::from_ymd_opt(2026, 10, 9).expect("date")),
        "the session before the last completed one: read, its as-of stated"
    );
    assert!(lagged.inputs.contains(&(NEWS_TONE, Some(3.0))));
    sources.set_story(MarketId::Us, "NASDAQ:AAPL", Ok(run("2026-10-12")));
    let story = score_supply(&sources, &subject(), NOW).inputs.story;
    assert_eq!(
        story.session,
        Some(chrono::NaiveDate::from_ymd_opt(2026, 10, 12).expect("date"))
    );
    // 3 good headlines, no bad, in three days: +3 (G2 strategy audit M9: no 60-day base).
    assert!(story.inputs.contains(&(NEWS_TONE, Some(3.0))));
    assert!(story.inputs.contains(&(ADVERSE_CLEAR, Some(1.0))));
    assert!(story.causes.contains(&(QUALITY, "NO_STATEMENT".to_owned())));
    assert!(
        story
            .causes
            .iter()
            .any(|(item, why)| *item == "earn_surprise" && why == "ROW_ABSENT"),
        "{:?}",
        story.causes
    );
}

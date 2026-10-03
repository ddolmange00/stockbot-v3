//! Golden: `stock_strategy::disclosure` — `STRATEGY.md` §5-1 A11 and §7-1 ⑤.
//!
//! 1. **Python parity** — `fixtures/disclosure_parity.json`, written by
//!    `fixtures/gen_disclosure_parity.py` with the repository venv
//!    (2026-10-03): the legacy `classify_disclosure` of 534 titles (real DART
//!    report names from the `acc_inputs.v1` KR snapshots and curated keyword
//!    and reversal cases) must come out identical — category, severity,
//!    keyword, block, warn, reversal. The §7-1 ⑤ exit verdict must be the
//!    legacy `evaluate_news_invalidation` narrowed to the canon's seven
//!    categories; the legacy default list differs from it exactly on
//!    `dilutive_bond` and `unfaithful_disclosure`.
//! 2. **Windows** — the legacy `assess_recent_disclosures(as_of)` cases: the
//!    A11 gate agrees except where the legacy counts a filing dated on the
//!    decision date itself (DAT-11: a date-only filing is used from the next
//!    session).
//! 3. **Unknown and exits** — expectations worked out from the canon.

use chrono::{Days, NaiveDate};
use serde::Deserialize;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::thesis::{Disclosure, block_category};
use stock_strategy::accumulate::{DecisionDay, Feed, Input};
use stock_strategy::disclosure::{
    EXIT_CATEGORIES, EntryGate, ExitTrigger, classify, entry_gate, exit_trigger,
};

const FIXTURE: &str = include_str!("fixtures/disclosure_parity.json");

#[derive(Deserialize)]
struct Parity {
    canon_exit: Vec<String>,
    legacy_exit: Vec<String>,
    titles: Vec<TitleRow>,
    windows: Vec<WindowRow>,
}

#[derive(Deserialize)]
struct TitleRow {
    title: String,
    category: String,
    severity: i16,
    matched_keyword: String,
    block_entry: bool,
    warn: bool,
    reversed: bool,
    legacy_exit: bool,
    canon_exit: bool,
}

#[derive(Deserialize)]
struct WindowRow {
    name: String,
    as_of: String,
    records: Vec<WindowRecord>,
    block_entry: bool,
}

#[derive(Deserialize)]
struct WindowRecord {
    rcept_dt: String,
    report_nm: String,
}

fn parity() -> Parity {
    serde_json::from_str(FIXTURE).expect("fixture")
}

fn day(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn yyyymmdd(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y%m%d").expect("yyyymmdd")
}

fn filing(date: &str, title: &str, id: &str) -> Disclosure {
    Disclosure {
        date: day(date),
        title: title.to_owned(),
        filing: id.to_owned(),
    }
}

fn feed(from: &str, through: &str, records: Vec<Disclosure>) -> Input<Feed<Disclosure>> {
    Input::Present(Feed {
        complete_from: day(from),
        complete_through: day(through),
        records,
        quality: Quality::Healthy,
    })
}

/// Monday 2026-10-05; the session before it is Friday 2026-10-02.
fn monday() -> DecisionDay {
    DecisionDay {
        date: day("2026-10-05"),
        previous_session: day("2026-10-02"),
    }
}

#[test]
fn every_title_classifies_as_the_legacy_does() {
    let parity = parity();
    assert!(parity.titles.len() >= 500, "the fixture holds its titles");
    for row in &parity.titles {
        let c = classify(&row.title);
        let got = (
            c.category,
            c.severity,
            c.matched_keyword,
            c.blocks_entry(),
            c.warns(),
            c.reversed,
        );
        let want = (
            row.category.as_str(),
            row.severity,
            row.matched_keyword.as_str(),
            row.block_entry,
            row.warn,
            row.reversed,
        );
        assert_eq!(got, want, "{:?}", row.title);
        assert_eq!(
            block_category(&row.title),
            row.block_entry.then_some(c.category),
            "the thesis block list reads the same table: {:?}",
            row.title
        );
    }
}

#[test]
fn the_exit_list_is_the_canon_seven_and_differs_from_the_legacy_on_two() {
    let parity = parity();
    let mut canon: Vec<&str> = EXIT_CATEGORIES.to_vec();
    canon.sort_unstable();
    assert_eq!(parity.canon_exit, canon);
    let extra: Vec<&String> = parity
        .legacy_exit
        .iter()
        .filter(|c| !parity.canon_exit.contains(c))
        .collect();
    assert_eq!(extra, ["dilutive_bond", "unfaithful_disclosure"]);
    let mut differing = 0;
    for row in &parity.titles {
        assert_eq!(
            classify(&row.title).exits(),
            row.canon_exit,
            "{:?}",
            row.title
        );
        if row.legacy_exit != row.canon_exit {
            differing += 1;
            assert!(
                ["dilutive_bond", "unfaithful_disclosure"].contains(&row.category.as_str()),
                "{:?} differs for another reason",
                row.title
            );
        }
    }
    assert!(differing > 0, "the fixture shows the difference");
}

#[test]
fn the_entry_window_matches_the_legacy_except_the_same_day_filing() {
    for window in parity().windows {
        let as_of = yyyymmdd(&window.as_of);
        let records = window
            .records
            .iter()
            .enumerate()
            .map(|(i, r)| Disclosure {
                date: yyyymmdd(&r.rcept_dt),
                title: r.report_nm.clone(),
                filing: format!("F{i}"),
            })
            .collect();
        let decision = DecisionDay {
            date: as_of,
            previous_session: day("2026-10-02"),
        };
        let input = Input::Present(Feed {
            complete_from: as_of.checked_sub_days(Days::new(120)).expect("date"),
            complete_through: day("2026-10-02"),
            records,
            quality: Quality::Healthy,
        });
        let blocked = matches!(entry_gate(&input, decision), EntryGate::Blocked(_));
        let want = match window.name.as_str() {
            // DAT-11: dated on the decision date — public somewhere inside it,
            // usable from the next session. The legacy counts it now.
            "block_same_day" => {
                assert!(window.block_entry, "the legacy blocks it");
                false
            }
            _ => window.block_entry,
        };
        assert_eq!(blocked, want, "{}", window.name);
    }
}

#[test]
fn an_unknown_feed_never_reads_clear() {
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    assert!(matches!(
        entry_gate(&missing, monday()),
        EntryGate::Unknown(_)
    ));
    let unsupported: Input<Feed<Disclosure>> = Input::Unsupported("no source".into());
    assert!(matches!(
        entry_gate(&unsupported, monday()),
        EntryGate::Unknown(_)
    ));
    // Through Thursday only: Friday's filings are unknown.
    let short = feed("2026-06-01", "2026-10-01", Vec::new());
    assert!(matches!(
        entry_gate(&short, monday()),
        EntryGate::Unknown(_)
    ));
    // From 2026-07-08: the window starts 2026-07-07.
    let late = feed("2026-07-08", "2026-10-02", Vec::new());
    assert!(matches!(entry_gate(&late, monday()), EntryGate::Unknown(_)));
    let whole = feed("2026-07-07", "2026-10-02", Vec::new());
    assert_eq!(entry_gate(&whole, monday()), EntryGate::Clear);
}

#[test]
fn a_held_block_filing_blocks_whatever_the_coverage() {
    let short = feed(
        "2026-09-01",
        "2026-09-30",
        vec![filing("2026-09-10", "주권매매거래정지", "A")],
    );
    let EntryGate::Blocked(hit) = entry_gate(&short, monday()) else {
        panic!("blocked");
    };
    assert_eq!(hit.classification.category, "trading_halt");
    assert_eq!(hit.filing, "A");
}

#[test]
fn the_worst_filing_is_named_then_the_latest() {
    let input = feed(
        "2026-06-01",
        "2026-10-02",
        vec![
            filing("2026-09-01", "주권매매거래정지", "H1"),
            filing("2026-09-20", "상장폐지사유발생", "D1"),
            filing("2026-09-25", "상장폐지사유발생", "D2"),
            filing("2026-10-02", "주요사항보고서(유상증자결정)", "R"),
        ],
    );
    let EntryGate::Blocked(hit) = entry_gate(&input, monday()) else {
        panic!("blocked");
    };
    assert_eq!(
        (hit.classification.category, hit.filing.as_str()),
        ("delisting", "D2")
    );
}

#[test]
fn neutral_warn_and_lifted_filings_do_not_block() {
    let input = feed(
        "2026-06-01",
        "2026-10-02",
        vec![
            filing("2026-10-02", "주요사항보고서(유상증자결정)", "R"),
            filing("2026-10-01", "주요사항보고서(감자결정)", "C"),
            filing("2026-09-30", "주권매매거래정지해제", "L"),
            filing(
                "2026-09-29",
                "공정거래자율준수프로그램운영현황(안내공시)",
                "N",
            ),
        ],
    );
    assert_eq!(entry_gate(&input, monday()), EntryGate::Clear);
}

#[test]
fn a_filing_dated_on_or_after_the_decision_date_is_not_used() {
    let input = feed(
        "2026-06-01",
        "2026-10-02",
        vec![
            filing("2026-10-05", "부도발생", "TODAY"),
            filing("2026-10-06", "부도발생", "TOMORROW"),
        ],
    );
    assert_eq!(entry_gate(&input, monday()), EntryGate::Clear);
    assert_eq!(
        exit_trigger(&input, monday(), Some(day("2026-09-01"))),
        ExitTrigger::None
    );
}

#[test]
fn a_held_lot_leaves_on_the_seven_filed_since_its_entry() {
    let entered = Some(day("2026-09-30"));
    for (title, category) in [
        ("주요사항보고서(유상증자결정)", "rights_issue"),
        ("주요사항보고서(감자결정)", "capital_reduction"),
        ("주권매매거래정지", "trading_halt"),
        ("주요사항보고서(횡령ㆍ배임 혐의발생)", "embezzlement"),
    ] {
        let input = feed(
            "2026-06-01",
            "2026-10-02",
            vec![filing("2026-10-02", title, "X")],
        );
        let ExitTrigger::Exit(hit) = exit_trigger(&input, monday(), entered) else {
            panic!("{title} exits");
        };
        assert_eq!(hit.classification.category, category);
    }
    // Filed on the entry date: after the decision, usable from the next session.
    let same_day = feed(
        "2026-06-01",
        "2026-10-02",
        vec![filing("2026-09-30", "주요사항보고서(유상증자결정)", "S")],
    );
    assert!(matches!(
        exit_trigger(&same_day, monday(), entered),
        ExitTrigger::Exit(_)
    ));
}

#[test]
fn a_held_lot_stays_on_what_was_known_at_entry_and_on_the_legacy_extras() {
    let entered = Some(day("2026-09-30"));
    let input = feed(
        "2026-06-01",
        "2026-10-02",
        vec![
            filing("2026-09-29", "주요사항보고서(유상증자결정)", "BEFORE"),
            filing("2026-10-01", "주요사항보고서(전환사채권발행결정)", "CB"),
            filing("2026-10-02", "불성실공시법인지정예고", "UNFAITHFUL"),
            filing("2026-10-02", "주권매매거래정지해제", "LIFTED"),
            filing("2026-10-02", "소송등의판결ㆍ결정", "LITIGATION"),
        ],
    );
    assert_eq!(exit_trigger(&input, monday(), entered), ExitTrigger::None);
}

#[test]
fn no_feed_never_exits() {
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    assert!(matches!(
        exit_trigger(&missing, monday(), Some(day("2026-09-30"))),
        ExitTrigger::Unknown(_)
    ));
}

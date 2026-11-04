//! Golden: `stock_strategy::disclosure` — `STRATEGY.md` §5-1 A11 and §7-1 ⑤.
//!
//! 1. **Python parity** — `fixtures/disclosure_parity.json`, written by
//!    `fixtures/gen_disclosure_parity.py` with the repository venv
//!    (2026-10-03): the legacy `classify_disclosure` of 534 titles (real DART
//!    report names from the `acc_inputs.v1` KR snapshots and curated keyword
//!    and reversal cases) must come out identical — category, severity,
//!    keyword, block, warn, reversal. The fixture's §7-1 ⑤ exit verdict is the
//!    legacy `evaluate_news_invalidation` narrowed to the canon's seven
//!    categories of 2026-10-05 (`canon_exit`); the legacy default list differs
//!    from it exactly on `dilutive_bond` and `unfaithful_disclosure`. Since
//!    2026-10-06 (51f87cd4, `STRATEGY.md` §4-1 약화 · §7-1c) the canon exits
//!    on the block five of the seven only, and the warn two (감자·유증) weaken
//!    the scenario instead: [`WARN_TWO`] splits the fixture's seven.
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
    CONTROL_CHANGE, CORPORATE_ACTION_UNFOLLOWED, DELISTING_MERGER, EXIT_CATEGORIES, EntryGate,
    ExitTrigger, FREEZE_CATEGORIES, FreezeTrigger, LISTING_READING_DELISTING, MATERIAL_AGREEMENT,
    MERGER_HALT, PolledFiling, REDUCE_CATEGORIES, ReduceTrigger, SEC_8K_ITEMS, SEC_OFFERING_FORMS,
    SEC_OFFERING_NOT_COUNTED, SecOffering, categories_8k, classify, classify_8k, classify_offering,
    entry_gate, entry_gate_polled, exit_trigger, exit_trigger_polled, freeze_filings_polled,
    freeze_trigger, freeze_trigger_polled, listing_reading_suffix, merger_cause,
    reduce_trigger_polled, sec_offering,
};

const FIXTURE: &str = include_str!("fixtures/disclosure_parity.json");

/// The warn two of `STRATEGY.md` §7-1c (감자·유증): in the fixture's seven,
/// and since 51f87cd4 (2026-10-06) a weakening that freezes new legs, never an
/// exit.
const WARN_TWO: [&str; 2] = ["capital_reduction", "rights_issue"];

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
    let mut relabeled = 0;
    for row in &parity.titles {
        let c = classify(&row.title);
        // The one departure (lead 08 2026-10-14): a delisting or a halt a merger caused reads
        // its merger cause (module doc, "Merger causes") — a merger review's halt blocks only.
        if let Some((category, _)) = merger_cause(&row.category, &row.title)
            && !row.reversed
        {
            assert_eq!(c.category, category, "{:?}", row.title);
            assert!(c.blocks_entry(), "{:?}", row.title);
            relabeled += 1;
            continue;
        }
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
    // The fixture's SPAC merger halt (주권매매거래정지 (SPAC 합병(예비심사청구대상))).
    assert_eq!(relabeled, 1);
    let spac = classify("주권매매거래정지              (SPAC 합병(예비심사청구대상))");
    assert_eq!(spac.category, MERGER_HALT);
    assert!(spac.blocks_entry() && !spac.exits() && !spac.freezes());
}

/// Merger causes (lead 08 2026-10-14): a tender offer's delisting is a cash-out — the exit,
/// counted apart; a merger's or a share exchange's delisting converts the shares — block and
/// freeze, never an automatic exit; a halt while a merger is reviewed blocks only; a reversed
/// title stays reversed.
#[test]
fn a_merger_cause_reads_as_its_outcome_for_a_holding() {
    let cases = [
        (
            "상장폐지 결정 (공개매수에 따른 자진 상장폐지)",
            DELISTING_MERGER,
            true,
            false,
        ),
        (
            "주권 상장폐지 (흡수합병)",
            CORPORATE_ACTION_UNFOLLOWED,
            false,
            true,
        ),
        (
            "상장폐지 결정 (포괄적 주식교환)",
            CORPORATE_ACTION_UNFOLLOWED,
            false,
            true,
        ),
        ("주권매매거래정지 (합병)", MERGER_HALT, false, false),
    ];
    for (title, category, exits, freezes) in cases {
        let c = classify(title);
        assert_eq!(c.category, category, "{title}");
        assert!(c.blocks_entry(), "{title}");
        assert_eq!(c.exits(), exits, "{title}");
        assert_eq!(c.freezes(), freezes, "{title}");
    }
    assert_eq!(
        classify("주권매매거래정지해제 (포괄적 주식교환)").category,
        "reversed"
    );
    assert_eq!(classify("상장폐지 결정").category, "delisting");
}

/// The exit list is the fixture's seven less the warn two — the block five of
/// `STRATEGY.md` §7-1c (51f87cd4) — and a title the seven exited on for 감자
/// or 유증 no longer exits; the legacy list differs from the fixture's seven
/// exactly on two.
#[test]
fn the_exit_list_is_the_block_five_of_the_canon_seven() {
    let parity = parity();
    // The canon's five; DELISTING_MERGER (2026-10-14, a cash-out) exits too.
    let mut five: Vec<&str> = EXIT_CATEGORIES
        .iter()
        .copied()
        .filter(|category| *category != DELISTING_MERGER)
        .collect();
    five.sort_unstable();
    let seven_less_warn: Vec<&str> = parity
        .canon_exit
        .iter()
        .map(String::as_str)
        .filter(|category| !WARN_TWO.contains(category))
        .collect();
    assert_eq!(five, seven_less_warn);
    assert!(
        WARN_TWO
            .iter()
            .all(|warn| parity.canon_exit.iter().any(|c| c.as_str() == *warn)),
        "the fixture's seven hold the warn two"
    );
    assert_eq!(FREEZE_CATEGORIES, WARN_TWO);
    let extra: Vec<&String> = parity
        .legacy_exit
        .iter()
        .filter(|c| !parity.canon_exit.contains(c))
        .collect();
    assert_eq!(extra, ["dilutive_bond", "unfaithful_disclosure"]);
    let mut differing = 0;
    let mut warned = 0;
    for row in &parity.titles {
        // A merger cause departs from the legacy (`every_title_classifies_as_the_legacy_does`).
        if merger_cause(&row.category, &row.title).is_some() && !row.reversed {
            continue;
        }
        let warn = WARN_TWO.contains(&row.category.as_str());
        assert_eq!(
            classify(&row.title).exits(),
            row.canon_exit && !warn,
            "{:?}",
            row.title
        );
        assert_eq!(
            classify(&row.title).freezes(),
            row.canon_exit && warn,
            "{:?}",
            row.title
        );
        if row.canon_exit && warn {
            warned += 1;
        }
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
    assert!(warned > 0, "the seven exited on 감자 or 유증 titles");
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
fn a_held_lot_leaves_on_the_block_five_filed_since_its_entry() {
    let entered = Some(day("2026-09-30"));
    for (title, category) in [
        ("감사보고서(감사의견 거절)", "audit_rejection"),
        ("주요사항보고서(횡령ㆍ배임 혐의발생)", "embezzlement"),
        ("상장폐지사유발생", "delisting"),
        ("부도발생", "bankruptcy"),
        ("주권매매거래정지", "trading_halt"),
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
        vec![filing("2026-09-30", "주권매매거래정지", "S")],
    );
    assert!(matches!(
        exit_trigger(&same_day, monday(), entered),
        ExitTrigger::Exit(_)
    ));
}

/// `STRATEGY.md` §4-1 약화 · §7-1c (51f87cd4, 2026-10-06; review C1): a 감자
/// or 유증 filing since the lot's entry — dated, or polled the same session —
/// weakens the scenario and freezes the lot's new legs; it never exits the
/// lot. Until 2026-10-06 it sold the whole lot at the market.
#[test]
fn warn_filing_freezes_adds_but_does_not_exit() {
    let entered = Some(day("2026-09-30"));
    let none = feed("2026-06-01", "2026-10-02", Vec::new());
    // Entered at 09:30 on the decision day; the poll saw the filing at 10:00.
    let today = Some(day("2026-10-05"));
    let entered_at = Some(kst(9, 30));
    for title in ["주요사항보고서(유상증자결정)", "주요사항보고서(감자결정)"]
    {
        let dated = feed(
            "2026-06-01",
            "2026-10-02",
            vec![filing("2026-10-02", title, "W")],
        );
        assert_eq!(
            exit_trigger(&dated, monday(), entered),
            ExitTrigger::None,
            "{title}"
        );
        let polls = [polled(title, "P", kst(10, 0))];
        assert_eq!(
            exit_trigger_polled(&none, &polls, monday(), today, entered_at, kst(10, 5)),
            ExitTrigger::None,
            "{title} polled"
        );
        // It freezes instead: dated from the next session, polled from 10:00.
        assert!(matches!(
            freeze_trigger(&dated, monday(), entered),
            FreezeTrigger::Freeze(hit) if hit.filing == "W"
        ));
        assert_eq!(
            freeze_trigger_polled(&none, &polls, monday(), today, entered_at, kst(9, 59)),
            FreezeTrigger::None
        );
        assert!(matches!(
            freeze_trigger_polled(&none, &polls, monday(), today, entered_at, kst(10, 5)),
            FreezeTrigger::Freeze(hit) if hit.filing == "P"
        ));
        // Seen at 09:00, before the 09:30 entry: accepted then, not news now.
        let known = [polled(title, "K", kst(9, 0))];
        assert_eq!(
            freeze_trigger_polled(&none, &known, monday(), today, entered_at, kst(10, 5)),
            FreezeTrigger::None
        );
    }
    // A block filing exits; it does not freeze. A missing feed never freezes.
    let halt = feed(
        "2026-06-01",
        "2026-10-02",
        vec![filing("2026-10-02", "주권매매거래정지", "H")],
    );
    assert_eq!(
        freeze_trigger(&halt, monday(), entered),
        FreezeTrigger::None
    );
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    assert!(matches!(
        freeze_trigger(&missing, monday(), entered),
        FreezeTrigger::Unknown(_)
    ));
}

/// FLOW-1018 §1-5: a 감자·불성실공시·유증·CB/BW filing since the entry trims a third of the
/// lot, once per filing — the worst filing the lot has not trimmed on is the verdict, then the
/// next; an existential filing is the exit's, never a trim; a missing feed never trims. An 8-K
/// 3.02 (and an offering form) reads as 유증.
#[test]
fn a_reduce_filing_trims_once_per_filing() {
    let entered = Some(day("2026-09-30"));
    let both = feed(
        "2026-06-01",
        "2026-10-02",
        vec![
            filing("2026-10-01", "주요사항보고서(전환사채권발행결정)", "CB"),
            filing("2026-10-02", "불성실공시법인지정", "UNFAITHFUL"),
            filing("2026-10-02", "주권매매거래정지", "HALT"),
            filing("2026-09-29", "주요사항보고서(유상증자결정)", "BEFORE"),
        ],
    );
    let reduce =
        |taken: &[String]| reduce_trigger_polled(&both, &[], monday(), (entered, None), 0, taken);
    // 불성실공시 (−50) is worse than CB (−40): the first trim's; the halt is the exit's; the
    // 유증 before the entry was known then.
    assert!(matches!(reduce(&[]), ReduceTrigger::Reduce(hit) if hit.filing == "UNFAITHFUL"));
    assert!(matches!(
        reduce(&["UNFAITHFUL".to_owned()]),
        ReduceTrigger::Reduce(hit) if hit.filing == "CB"
    ));
    assert_eq!(
        reduce(&["UNFAITHFUL".to_owned(), "CB".to_owned()]),
        ReduceTrigger::None
    );
    // The SEC 8-K 3.02 is 유증; polled, it trims from its first sight.
    let none = feed("2026-06-01", "2026-10-02", Vec::new());
    let polls = [PolledFiling {
        date: day("2026-10-05"),
        filing: "0000-8K".to_owned(),
        title: "8-K:3.02,9.01".to_owned(),
        available_at_ns: 100,
    }];
    assert!(matches!(
        reduce_trigger_polled(&none, &polls, monday(), (entered, None), 100, &[]),
        ReduceTrigger::Reduce(hit) if hit.filing == "0000-8K"
    ));
    assert_eq!(
        reduce_trigger_polled(&none, &polls, monday(), (entered, None), 99, &[]),
        ReduceTrigger::None
    );
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    assert!(matches!(
        reduce_trigger_polled(&missing, &[], monday(), (entered, None), 0, &[]),
        ReduceTrigger::Unknown(_)
    ));
    for category in REDUCE_CATEGORIES {
        assert!(!EXIT_CATEGORIES.contains(&category), "{category}");
    }
}

/// FLOW-1018 §1-5 rule 4 (lead 10-18): every filing that freezes a lot, worst first — a 유증
/// the lot trimmed on and a later 감자 both freeze it, so the 유증's absorption add is not spared;
/// the first is the freeze verdict's; a polled 8-K counts without the date feed; a missing feed
/// lists none (it never freezes).
#[test]
fn every_freezing_filing_is_listed_worst_first() {
    let entered = Some(day("2026-09-30"));
    let both = feed(
        "2026-06-01",
        "2026-10-02",
        vec![
            filing("2026-10-01", "주요사항보고서(유상증자결정)", "RIGHTS"),
            filing("2026-10-02", "주요사항보고서(감자결정)", "CUT"),
            filing("2026-10-02", "주요사항보고서(전환사채권발행결정)", "CB"),
            filing("2026-09-29", "주요사항보고서(유상증자결정)", "BEFORE"),
        ],
    );
    let listed: Vec<String> = freeze_filings_polled(&both, &[], monday(), entered, None, 0)
        .into_iter()
        .map(|hit| hit.filing)
        .collect();
    // 감자 (−50) before 유증 (−40); the CB reduces but does not freeze; the 유증 before the entry
    // was known then.
    assert_eq!(listed, ["CUT", "RIGHTS"]);
    assert!(matches!(
        freeze_trigger_polled(&both, &[], monday(), entered, None, 0),
        FreezeTrigger::Freeze(hit) if hit.filing == listed[0]
    ));
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    let polls = [PolledFiling {
        date: day("2026-10-05"),
        filing: "0000-8K".to_owned(),
        title: "8-K:3.02,9.01".to_owned(),
        available_at_ns: 100,
    }];
    let polled: Vec<String> = freeze_filings_polled(&missing, &polls, monday(), entered, None, 100)
        .into_iter()
        .map(|hit| hit.filing)
        .collect();
    assert_eq!(polled, ["0000-8K"]);
    assert!(freeze_filings_polled(&missing, &[], monday(), entered, None, 0).is_empty());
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

// ── polled filings: the same session (`STRATEGY.md` §7-1 ⑤ "폴 300초") ──────

/// 2026-10-05 KST `hh:mm` as a UTC nanosecond instant.
fn kst(hh: i64, mm: i64) -> i64 {
    // 2026-10-05T00:00:00+09:00 = 2026-10-04T15:00:00Z.
    const MIDNIGHT_KST: i64 = 1_791_126_000;
    (MIDNIGHT_KST + hh * 3_600 + mm * 60) * 1_000_000_000
}

fn polled(title: &str, id: &str, at: i64) -> PolledFiling {
    PolledFiling {
        date: day("2026-10-05"),
        filing: id.to_owned(),
        title: title.to_owned(),
        available_at_ns: at,
    }
}

/// A block filing a poll saw at 10:00 blocks new risk from 10:00 on, the same
/// session — the date feed alone would use it only from the next session.
#[test]
fn a_polled_block_filing_blocks_from_its_receipt_the_same_session() {
    let complete = feed("2026-06-01", "2026-10-02", Vec::new());
    let polls = [polled("주권매매거래정지", "P1", kst(10, 0))];
    assert_eq!(
        entry_gate_polled(&complete, &polls, monday(), kst(9, 59)),
        EntryGate::Clear
    );
    let EntryGate::Blocked(hit) = entry_gate_polled(&complete, &polls, monday(), kst(10, 0)) else {
        panic!("blocked at the receipt");
    };
    assert_eq!(
        (hit.filing.as_str(), hit.classification.category),
        ("P1", "trading_halt")
    );
    // The date feed alone (no poll): the same-day filing is not used yet.
    let dated_only = feed(
        "2026-06-01",
        "2026-10-02",
        vec![filing("2026-10-05", "주권매매거래정지", "P1")],
    );
    assert_eq!(entry_gate(&dated_only, monday()), EntryGate::Clear);
}

/// O-30c (LXP: a 1.01 of 07-20 agreeing to $61.20 a share in cash, a breakout entry 99 days later):
/// a cash merger of the company agreed and not closed or terminated blocks new risk whatever its
/// age — past the 90-day window too — until a later 8-K names 2.01 (completed), 1.02 (terminated)
/// or reads a cash-out 3.01. The 1.01 itself stays a record filing; nothing exits or freezes.
#[test]
fn a_pending_cash_merger_blocks_new_risk_until_it_closes_or_ends() {
    use stock_strategy::disclosure::{
        CASH_MERGER_PENDING, cash_merger_pending, cash_merger_sentence, merger_cash,
    };
    let at = |date: &str| {
        let d = day(date);
        (d.and_hms_opt(14, 0, 0).expect("t").and_utc().timestamp()) * 1_000_000_000
    };
    let sec = |date: &str, title: &str, id: &str| PolledFiling {
        date: day(date),
        filing: id.to_owned(),
        title: title.to_owned(),
        available_at_ns: at(date),
    };
    let agreement = sec(
        "2026-06-20",
        "8-K:1.01,5.03,7.01,9.01 [1.01:MERGER_CASH@61.20~2026-06-20]",
        "A",
    );
    assert_eq!(merger_cash(&agreement.title), Some("61.20"));
    assert_eq!(
        classify(&agreement.title).category,
        MATERIAL_AGREEMENT,
        "a record filing"
    );
    // 107 days later, past the A11 window: still blocked, by the agreement.
    let complete = feed("2026-06-01", "2026-10-02", Vec::new());
    let polls = [agreement.clone()];
    let EntryGate::Blocked(hit) = entry_gate_polled(&complete, &polls, monday(), kst(10, 0)) else {
        panic!("a pending cash merger blocks");
    };
    assert_eq!(
        (hit.filing.as_str(), hit.classification.category),
        ("A", CASH_MERGER_PENDING)
    );
    assert!(hit.classification.blocks_entry());
    assert!(!hit.classification.exits() && !hit.classification.freezes());
    assert_eq!(
        cash_merger_sentence(&hit).as_deref(),
        Some("현금 합병 진행 중 $61.20 (2026-06-20 공시) — 진입 제외")
    );
    // Not knowable before its receipt.
    assert_eq!(cash_merger_pending(&polls, at("2026-06-19")), None);
    // A cash-out 3.01, the company acquired (2.01 read so) or that same agreement terminated (1.02
    // read so, its date equal) ends the mark.
    for end in [
        "8-K:2.01,3.01,3.03,5.01,9.01 [3.01:DELISTING_CASH_OUT@61.20]",
        "8-K:3.01,9.01 [3.01:DELISTING_CASH_OUT]",
        "8-K:2.01,9.01 [2.01:ACQUIRED]",
        "8-K:1.02,9.01 [1.02:MERGER_TERMINATED~2026-06-20]",
    ] {
        let polls = [agreement.clone(), sec("2026-09-01", end, "E")];
        assert_eq!(cash_merger_pending(&polls, kst(10, 0)), None, "{end}");
    }
    // What cannot be judged keeps the mark (lead 11-04 — narrowed): an unread 2.01 or 1.02, the
    // company acquiring another, another agreement terminated, a termination naming no date.
    for keep in [
        "8-K:2.01,9.01",
        "8-K:1.02,9.01",
        "8-K:1.02 [1.02:MERGER_TERMINATED~2025-01-01]",
        "8-K:1.02 [1.02:MERGER_TERMINATED]",
    ] {
        let polls = [agreement.clone(), sec("2026-09-01", keep, "K")];
        assert_eq!(
            cash_merger_pending(&polls, kst(10, 0)).map(|hit| hit.filing),
            Some("A".to_owned()),
            "{keep}"
        );
    }
    // A plain close or termination read so leaves nothing to block (a cash-out 3.01 blocks on its
    // own).
    for end in [
        "8-K:2.01,9.01 [2.01:ACQUIRED]",
        "8-K:1.02 [1.02:MERGER_TERMINATED~2026-06-20]",
    ] {
        let polls = [agreement.clone(), sec("2026-09-01", end, "E")];
        assert_eq!(
            entry_gate_polled(&complete, &polls, monday(), kst(10, 0)),
            EntryGate::Clear,
            "{end}"
        );
    }
    // A later agreement after an earlier one ended stands again; a closing 8-K that restates the
    // agreement (1.01 beside 2.01) is the close.
    let again = [
        agreement.clone(),
        sec(
            "2026-08-01",
            "8-K:1.02 [1.02:MERGER_TERMINATED~2026-06-20]",
            "T",
        ),
        sec("2026-09-01", "8-K:1.01 [1.01:MERGER_CASH@70.00]", "B"),
    ];
    assert_eq!(
        cash_merger_pending(&again, kst(10, 0)).map(|hit| hit.filing),
        Some("B".to_owned())
    );
    let closing = [
        agreement.clone(),
        sec(
            "2026-09-01",
            "8-K:1.01,2.01 [1.01:MERGER_CASH@61.20] [2.01:ACQUIRED]",
            "C",
        ),
    ];
    assert_eq!(cash_merger_pending(&closing, kst(10, 0)), None);
    // A 1.01 the poll read as no cash merger, or a figure that is none, marks nothing.
    for title in [
        "8-K:1.01,2.03,9.01",
        "8-K:1.01 [1.01:NO_CASH_MERGER]",
        "8-K:1.01 [1.01:MERGER_CASH@0.00]",
        "8-K:1.01 [1.01:MERGER_CASH@61.2]",
        "10-Q",
    ] {
        assert_eq!(merger_cash(title), None, "{title}");
        assert_eq!(
            cash_merger_pending(&[sec("2026-06-20", title, "X")], kst(10, 0)),
            None
        );
    }
    // Both tags on one 8-K read apart.
    let both = "8-K:1.01,3.01 [1.01:MERGER_CASH@61.20] [3.01:DELISTING]";
    assert_eq!(merger_cash(both), Some("61.20"));
    assert_eq!(classify(both).category, "delisting");
}

/// O-30e: a KR cash mark — a DS005 merger or share exchange paying the filer's holders cash a share
/// (` [MERGER:CASH@…]`), a tender offer the poll read with its price (` [TENDER:CASH@…]`) — blocks new
/// risk the same A11 way, with the same sentence in won, until the same kind's completion,
/// withdrawal or delisting; any other filing keeps it, and the mark exits or freezes nothing.
#[test]
fn a_kr_cash_merger_or_tender_offer_blocks_until_it_ends() {
    use stock_strategy::disclosure::{
        CASH_MERGER_PENDING, cash_merger_pending, cash_merger_sentence,
    };
    let at = |date: &str| {
        let d = day(date);
        (d.and_hms_opt(1, 0, 0).expect("t").and_utc().timestamp()) * 1_000_000_000
    };
    let kr = |date: &str, title: &str, id: &str| PolledFiling {
        date: day(date),
        filing: id.to_owned(),
        title: title.to_owned(),
        available_at_ns: at(date),
    };
    let merger = kr(
        "2026-06-20",
        "주요사항보고서(주식교환·이전결정) [MERGER:CASH@15000~2026-06-19]",
        "DS005:M",
    );
    let tender = kr("2026-09-01", "공개매수신고서 [TENDER:CASH@32000]", "T");
    let complete = feed("2026-06-01", "2026-10-02", Vec::new());
    for (mark, sentence) in [
        (
            &merger,
            "현금 합병 진행 중 15,000원 (2026-06-20 공시) — 진입 제외",
        ),
        (
            &tender,
            "현금 공개매수 진행 중 32,000원 (2026-09-01 공시) — 진입 제외",
        ),
    ] {
        let polls = [mark.clone()];
        let EntryGate::Blocked(hit) = entry_gate_polled(&complete, &polls, monday(), kst(10, 0))
        else {
            panic!("a KR cash mark blocks: {}", mark.title);
        };
        assert_eq!(hit.classification.category, CASH_MERGER_PENDING);
        assert!(!hit.classification.exits() && !hit.classification.freezes());
        assert_eq!(cash_merger_sentence(&hit).as_deref(), Some(sentence));
        assert_eq!(
            classify(&mark.title).category,
            "neutral",
            "the filing itself is no block"
        );
    }
    // The tender offer's result report or withdrawal, the merger's withdrawal, completion report or
    // delisting end it.
    for (mark, end) in [
        (&tender, "공개매수결과보고서"),
        (&tender, "공개매수철회신고서"),
        (&merger, "[철회]주요사항보고서(주식교환·이전결정)"),
        (&merger, "합병등종료보고서(주식교환)"),
        (&merger, "주식교환에 따른 상장폐지"),
    ] {
        let polls = [mark.clone(), kr("2026-09-20", end, "E")];
        assert_eq!(cash_merger_pending(&polls, kst(10, 0)), None, "{end}");
    }
    // Anything else keeps it: another kind's end, an unrelated filing.
    for (mark, keep) in [
        (&tender, "[철회]주요사항보고서(회사합병결정)"),
        (&merger, "공개매수결과보고서"),
        (&merger, "단일판매ㆍ공급계약체결"),
        (&tender, "주식등의대량보유상황보고서(일반)"),
    ] {
        let polls = [mark.clone(), kr("2026-09-20", keep, "K")];
        assert_eq!(
            cash_merger_pending(&polls, kst(10, 0)).map(|hit| hit.filing),
            Some(mark.filing.clone()),
            "{keep}"
        );
    }
    // A figure that is none marks nothing.
    for title in [
        "공개매수신고서 [TENDER:CASH@0]",
        "공개매수신고서 [TENDER:CASH@15,000]",
        "공개매수신고서 [TENDER:UNJUDGEABLE]",
    ] {
        assert_eq!(
            cash_merger_pending(&[kr("2026-09-01", title, "X")], kst(10, 0)),
            None,
            "{title}"
        );
    }
}

/// Polls watch a few instruments for one day: they never complete the
/// window. A feed short of it stays unknown under a quiet poll, and a polled
/// block blocks whatever the coverage; a warn filing never blocks.
#[test]
fn polls_block_but_never_clear_a_short_window() {
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    let quiet = [polled("주요사항보고서(유상증자결정)", "W", kst(9, 0))];
    assert!(matches!(
        entry_gate_polled(&missing, &quiet, monday(), kst(11, 0)),
        EntryGate::Unknown(_)
    ));
    let block = [polled("감사보고서(감사의견 거절)", "B", kst(9, 0))];
    assert!(matches!(
        entry_gate_polled(&missing, &block, monday(), kst(11, 0)),
        EntryGate::Blocked(hit) if hit.filing == "B"
    ));
    // Held and polled block filings: the worse is named.
    let held = feed(
        "2026-06-01",
        "2026-10-02",
        vec![filing("2026-09-10", "주권매매거래정지", "OLD")],
    );
    assert!(matches!(
        entry_gate_polled(&held, &block, monday(), kst(11, 0)),
        EntryGate::Blocked(hit) if hit.filing == "B"
    ));
}

/// A lot entered at 09:30 leaves on a filing of the five the poll saw at
/// 10:05 — at 10:05, not the next session; one seen at 09:00 was known when
/// the lot was entered and is not news (its date-feed copy neither), unless
/// the entry instant is unknown — then protection errs toward leaving.
#[test]
fn a_polled_exit_fires_the_same_session_and_only_on_news_since_the_entry() {
    let entered = Some(day("2026-10-05"));
    let entered_at = Some(kst(9, 30));
    let none = feed("2026-06-01", "2026-10-02", Vec::new());
    let news = [polled("주권매매거래정지", "N", kst(10, 5))];
    assert_eq!(
        exit_trigger_polled(&none, &news, monday(), entered, entered_at, kst(10, 4)),
        ExitTrigger::None
    );
    assert!(matches!(
        exit_trigger_polled(&none, &news, monday(), entered, entered_at, kst(10, 5)),
        ExitTrigger::Exit(hit) if hit.filing == "N"
            && hit.classification.category == "trading_halt"
    ));
    let known = [polled(
        "주요사항보고서(횡령ㆍ배임 혐의발생)",
        "K",
        kst(9, 0),
    )];
    assert_eq!(
        exit_trigger_polled(&none, &known, monday(), entered, entered_at, kst(11, 0)),
        ExitTrigger::None
    );
    // The next session's date feed carries the same filing: still not news.
    let tuesday = DecisionDay {
        date: day("2026-10-06"),
        previous_session: day("2026-10-05"),
    };
    let copied = feed(
        "2026-06-01",
        "2026-10-05",
        vec![filing(
            "2026-10-05",
            "주요사항보고서(횡령ㆍ배임 혐의발생)",
            "K",
        )],
    );
    let tuesday_open = kst(24 + 9, 0);
    assert_eq!(
        exit_trigger_polled(&copied, &known, tuesday, entered, entered_at, tuesday_open),
        ExitTrigger::None
    );
    // The entry instant unknown: dated on the entry date, it exits.
    assert!(matches!(
        exit_trigger_polled(&copied, &known, tuesday, entered, None, tuesday_open),
        ExitTrigger::Exit(hit) if hit.filing == "K"
    ));
}

/// A polled filing is an assessment of its own: it fires with the date feed
/// missing, and a missing feed with no poll still never fires.
#[test]
fn a_polled_exit_fires_without_the_date_feed() {
    let missing: Input<Feed<Disclosure>> = Input::Missing("not produced".into());
    let entered = Some(day("2026-10-05"));
    let halt = [polled("주권매매거래정지", "H", kst(13, 0))];
    assert!(matches!(
        exit_trigger_polled(&missing, &halt, monday(), entered, Some(kst(9, 30)), kst(13, 0)),
        ExitTrigger::Exit(hit) if hit.filing == "H"
    ));
    assert!(matches!(
        exit_trigger_polled(
            &missing,
            &[],
            monday(),
            entered,
            Some(kst(9, 30)),
            kst(13, 0)
        ),
        ExitTrigger::Unknown(_)
    ));
}

/// Owner D5 (2026-10-14): an SEC 8-K's items read as the KR category of the same event — the
/// table's severities are the categories' — and the KR rules follow: 4.02 / 1.03 block and
/// exit, 3.01 blocks new risk only (unjudged without its text), 3.02 / 3.03 freeze, 1.01 is the
/// catalyst's positive; several items name the most negative; an 8-K without them, and every
/// other form, is neutral.
#[test]
fn an_8k_reads_as_the_kr_category_of_its_event() {
    let cases = [
        ("8-K:4.02,9.01", "audit_rejection", true, true, false),
        ("8-K/A:1.03", "bankruptcy", true, true, false),
        // 3.01 without a reading of its text: a delisting notice or a voluntary transfer —
        // blocks new risk, never exits.
        ("8-K:3.01", "listing_notice_unjudged", true, false, false),
        // 3.01 read from its text (lead 6e 2026-10-14): a deficiency / delisting notice is
        // 상장폐지 — blocks and exits; a voluntary transfer is recorded, nothing more; another
        // item beside it still counts.
        (
            "8-K:3.01,9.01 [3.01:DELISTING]",
            "delisting",
            true,
            true,
            false,
        ),
        (
            "8-K:3.01,9.01 [3.01:DELISTING_DEFICIENCY]",
            "delisting",
            true,
            true,
            false,
        ),
        // A merger's delisting (lead 08 2026-10-14): a cash-out on the close — Item 2.01 and the
        // cash a share is paid read (O-30, 2026-11-04: LXP 8-K 2.01,3.01,3.03,5.01 …, $61.20) —
        // blocks and freezes, never exits: nothing is left to sell, the broker pays. A cash-out
        // reading without both exits as before (O-30 safety audit): a figure not read, a 3.01
        // alone (a Chapter 11 notice naming an asset sale "in cash" among them), a figure that is
        // none. A conversion into other shares blocks and freezes, never exits.
        (
            "8-K:2.01,3.01,3.03,5.01,5.02,5.03,7.01,8.01,9.01 [3.01:DELISTING_CASH_OUT@61.20]",
            "corporate_action_cash_out",
            true,
            false,
            true,
        ),
        (
            "8-K:2.01,3.01,3.03 [3.01:DELISTING_CASH_OUT]",
            "delisting_merger",
            true,
            true,
            false,
        ),
        (
            "8-K:3.01 [3.01:DELISTING_CASH_OUT@12.00]",
            "delisting_merger",
            true,
            true,
            false,
        ),
        (
            "8-K:3.01,9.01 [3.01:DELISTING_CASH_OUT]",
            "delisting_merger",
            true,
            true,
            false,
        ),
        (
            "8-K:2.01,3.01 [3.01:DELISTING_CASH_OUT@0.00]",
            "delisting_merger",
            true,
            true,
            false,
        ),
        (
            "8-K:2.01,3.01 [3.01:DELISTING_CASH_OUT@61.2]",
            "delisting_merger",
            true,
            true,
            false,
        ),
        (
            "8-K:2.01,3.01,3.03 [3.01:DELISTING_CONVERSION]",
            "corporate_action_unfollowed",
            true,
            false,
            true,
        ),
        (
            "8-K:3.01,9.01 [3.01:TRANSFER]",
            "neutral",
            false,
            false,
            false,
        ),
        (
            "8-K:3.01,3.03 [3.01:TRANSFER]",
            "capital_reduction",
            false,
            false,
            true,
        ),
        (
            "8-K:3.01 [3.01:SOMETHING]",
            "listing_notice_unjudged",
            true,
            false,
            false,
        ),
        // 3.03 (a reverse split): freezes like 감자, never exits.
        ("8-K:3.03", "capital_reduction", false, false, true),
        ("8-K:3.02,9.01", "rights_issue", false, false, true),
        ("8-K:3.03,5.03", "capital_reduction", false, false, true),
        ("8-K:1.01,9.01", "material_agreement", false, false, false),
        ("8-K:2.02,9.01", "neutral", false, false, false),
        ("8-K:", "neutral", false, false, false),
    ];
    for (title, category, blocks, exits, freezes) in cases {
        let c = classify(title);
        assert_eq!(c.category, category, "{title}");
        assert_eq!(c.blocks_entry(), blocks, "{title}");
        assert_eq!(c.exits(), exits, "{title}");
        assert_eq!(c.freezes(), freezes, "{title}");
    }
    assert_eq!(
        classify("8-K:1.01").severity,
        0,
        "1.01 is recorded, no positive (2026-10-29)"
    );
    // The most negative of several items.
    assert_eq!(classify("8-K:1.01,3.02,4.02").category, "audit_rejection");
    // The runner's suffix is the one the classifier reads.
    assert_eq!(
        classify(&format!(
            "8-K:3.01{}",
            listing_reading_suffix(LISTING_READING_DELISTING)
        ))
        .category,
        "delisting"
    );
    // Not an 8-K: the KR table (nothing matches a form name).
    assert_eq!(classify_8k("10-Q:"), None);
    assert_eq!(classify("10-Q:").category, "neutral");
    // Every mapped item names a category of the one table.
    for (item, category, _) in SEC_8K_ITEMS {
        assert!(
            classify(&format!("8-K:{item}")).category == category,
            "{item} {category}"
        );
    }
    // A polled 1.03 the same session blocks new risk and exits a lot entered before it.
    let bankruptcy = polled("8-K:1.03,9.01", "0001067983-26-000900", kst(10, 0));
    assert!(matches!(
        entry_gate_polled(
            &Input::Missing("no list".to_owned()),
            std::slice::from_ref(&bankruptcy),
            monday(),
            kst(10, 1)
        ),
        EntryGate::Blocked(_)
    ));
    assert!(matches!(
        exit_trigger_polled(
            &Input::Missing("no list".to_owned()),
            std::slice::from_ref(&bankruptcy),
            monday(),
            Some(day("2026-10-02")),
            None,
            kst(10, 1)
        ),
        ExitTrigger::Exit(_)
    ));
}

/// 8-K Item 5.01 is a record category: no severity, the primary only when no scored item is
/// named (among the record categories, the first item named), and every item's category is
/// counted by `categories_8k`. The SEC offering forms read as 유상증자 (`rights_issue`) with their kind; the
/// notes' pricing supplements, resales, automatic shelves and amendments do not (FLOW-1018 §1-1
/// J3 · J6, §1-5 G-5).
#[test]
fn the_control_change_is_recorded_and_offerings_read_as_rights_issues() {
    let control = classify("8-K:5.01,9.01");
    assert_eq!(control.category, CONTROL_CHANGE);
    assert_eq!(control.severity, 0);
    assert!(!control.blocks_entry() && !control.warns());
    assert!(!control.exits() && !control.freezes());
    // Two record items: the first named is the primary, still no severity.
    let both = classify("8-K:1.01,5.01");
    assert_eq!(both.category, MATERIAL_AGREEMENT);
    assert_eq!(both.severity, 0);
    // A scored item stays the primary over a record.
    assert_eq!(classify("8-K:5.01,3.02").category, "rights_issue");
    // A counter reads every item, each once, in item order.
    assert_eq!(
        categories_8k("8-K:3.02,4.02,5.01,9.01"),
        Some(vec!["rights_issue", "audit_rejection", CONTROL_CHANGE])
    );
    assert_eq!(categories_8k("8-K/A:3.02,3.02"), Some(vec!["rights_issue"]));
    assert_eq!(categories_8k("8-K:2.02,9.01"), Some(Vec::new()));
    assert_eq!(
        categories_8k("8-K:3.01,9.01 [3.01:TRANSFER]"),
        Some(Vec::new())
    );
    assert_eq!(
        categories_8k("8-K:3.01 [3.01:DELISTING_DEFICIENCY]"),
        Some(vec!["delisting"])
    );
    assert_eq!(categories_8k("10-Q:"), None);
    // The offering forms: 유상증자's severity and freeze, never an exit.
    for (form, kind, _) in SEC_OFFERING_FORMS {
        let reading = classify(&format!("{form}:"));
        assert_eq!(reading.category, "rights_issue", "{form}");
        assert!(
            reading.warns() && reading.freezes() && !reading.exits(),
            "{form}"
        );
        assert_eq!(sec_offering(form), Some(kind), "{form}");
    }
    assert_eq!(sec_offering("424B5:"), Some(SecOffering::Prospectus));
    assert_eq!(sec_offering("S-3"), Some(SecOffering::Registration));
    for form in SEC_OFFERING_NOT_COUNTED {
        assert_eq!(sec_offering(form), None, "{form}");
        assert_eq!(classify(&format!("{form}:")).category, "neutral", "{form}");
    }
    // A KR title is never a form name: the KR table reads it.
    assert_eq!(classify_offering("주요사항보고서(유상증자결정)"), None);
    assert_eq!(
        classify("주요사항보고서(유상증자결정)").category,
        "rights_issue"
    );
}

/// 8-K Item 1.01 (a material definitive agreement) is recorded, not a positive catalyst (lead
/// 2026-10-29, the US grade diagnosis: a US name with a 1.01 in the last five sessions trailed the
/// setup pool by 1.2–1.7 % over five sessions). With 9.01 (the exhibits) or 2.03 (a direct
/// financial obligation — a credit agreement's twin item) the filing stays a fact — its category
/// read and counted, its item shown — and carries no severity: it never blocks, warns, freezes,
/// exits or reads as a positive. Beside a scored item, the scored item is the primary and the
/// 1.01 is still counted. The KR 단일판매·공급계약 title keeps its +20.
#[test]
fn a_material_agreement_is_recorded_not_a_catalyst() {
    for title in [
        "8-K:1.01,9.01",
        "8-K:1.01,2.03",
        "8-K:1.01,2.03,9.01",
        "8-K/A:1.01",
    ] {
        let reading = classify(title);
        assert_eq!(reading.category, MATERIAL_AGREEMENT, "{title}");
        assert_eq!(reading.severity, 0, "{title}");
        assert_eq!(
            reading.matched_keyword, "8-K Item 1.01 (기록: 중요 계약 체결)",
            "{title}"
        );
        assert!(!reading.blocks_entry() && !reading.warns(), "{title}");
        assert!(!reading.exits() && !reading.freezes(), "{title}");
        assert_eq!(
            categories_8k(title),
            Some(vec![MATERIAL_AGREEMENT]),
            "{title}"
        );
    }
    assert_eq!(classify("8-K:1.01,3.02").category, "rights_issue");
    assert_eq!(
        categories_8k("8-K:1.01,3.02"),
        Some(vec![MATERIAL_AGREEMENT, "rights_issue"])
    );
    let kr = classify("단일판매ㆍ공급계약체결");
    assert_eq!((kr.category, kr.severity), ("major_contract", 20));
}

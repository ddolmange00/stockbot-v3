//! `scrin_honey` (KR · US) — the company grade, 꿀종목 (정민님 2026-10-26: "꿀종목이랑 회사순위 같은
//! 개념", "후보에 셋업이나 진입 자리가 아직 아니라서 못 올라간 거 그냥 넘겨 두면 — 워치리스트처럼", "굳이
//! 일 두 번 하지 말고").
//!
//! Written by the story run itself ([`crate::screen_inputs`], the `story` family), from the
//! `scrin_story` rows it has just produced for the instrument — read back as the runner reads
//! them ([`run_columns`]: each field's value, or its component's cause) — so the company is judged
//! once, on the stock story's own rows: `stock_strategy::playbook::story::honey_card` (rule
//! `HONEY_RULE`: the earnings · the cash quality with the earnings-yield percentile · the
//! filings, 1/3 each, unknown 0.5), cut on the stock grade's ladder; a 꿀종목 is a company graded
//! S. Beside the grade, three states of the price the S2 measurement found selecting
//! (`docs/research/2026-10-26-setup-stories/RESULTS.md`, KR DEV, the DEV R0V tercile cuts in
//! `data/research/s2-conditions/report/s2_cuts.json`), as tags — never a weight:
//!
//! | tag | the S2 state | definition here |
//! |---|---|---|
//! | `tag_cheap` | `CHEAP_Q` (B20 +0.058 t 3.5) | cash quality (operating profit and operating cash flow > 0) ∧ close ≥ 30 % under the 252-bar high close ∧ earnings yield > [`CHEAP_EARN_YIELD_MIN`] |
//! | `tag_pullback` | `UP_COOL` (C3 × UP_COOL +0.139 t 6.3) | close > SMA200 ∧ SMA50 > SMA200 ∧ close ≤ [`PULLBACK_EXT_MAX_PCT`] over the SMA200 |
//! | `tag_near_high` | `NEAR` (A2 × NEAR B20 +0.055 t 3.6) | close within [`NEAR_OFF_HIGH_PCT`] of the 252-bar high close |
//!
//! A tag is known only when every part it needs is; one part known false makes it false.
//!
//! # The carry
//!
//! A listed company stays listed while it stays graded S — the list is judged again every run,
//! never kept by a store. `since` is the first session of the current listed run: the previous
//! run's (the newest row of an earlier session, whatever gap the job left) when it was listed
//! too, else this session.
//!
//! # The rows (`scrin_honey__<field>`, version [`FEATURE_VERSION`])
//!
//! | field | kind | meaning |
//! |---|---|---|
//! | `session` · `rule` | QTY | the session judged (`YYYYMMDD`) · [`HONEY_RULE_CODE`] |
//! | `score_ppm` · `grade` | QTY / MISSING | the company score ×10⁶ · 0 S · 1 A · 2 B · 3 C; both MISSING = no company item known; `grade` alone MISSING = the evidence gate (`grade_cause`) |
//! | `grade_cause` | QTY (gated only) | why a scored company has no grade ([`GRADE_CAUSES`]): 1 the earnings growth unknown · 2 the cash quality unknown — 근거 부족 (`honey.2026-10-27.2`); absent under `honey.2026-10-26.1` |
//! | `coverage_ppm` · `listed` | QTY | the known weight ×10⁶ · 1 = graded S |
//! | `since` | QTY / MISSING | listed only: the listed run's first session (`YYYYMMDD`) |
//! | `f_<item>` · `<item>_cause` | QTY / MISSING · QTY | the item's f ×10⁶ (the market's items: [`ITEMS_KR`] / [`ITEMS_US`]), or MISSING and why: a story cause code (`crate::story_inputs::STORY_CAUSES`) or one of [`ITEM_CAUSES`] |
//! | `ext200_pct` · `off_high_pct` · `trend_up` · `price_cause` | STAT / MISSING · QTY | the price states ([`crate::screen_sources::PriceStates`]) or the story cause of why not |
//! | `tag_cheap` · `tag_pullback` · `tag_near_high` | QTY / MISSING | 1 / 0, MISSING when a part is unknown |

use std::collections::BTreeMap;

use stock_domain::market::MarketId;
use stock_strategy::playbook::profile::StockGrade;
use stock_strategy::playbook::story::{
    ADVERSE_CLEAR, CATALYST_FILING, EARN_GROWTH, EARN_SURPRISE, INSIDER_TREASURY, QUALITY,
    StoryCard, honey_card, honey_evidence_short, readings,
};

use crate::feature_commit::OwnedFeature;
use crate::screen_sources::PriceStates;
use crate::story_inputs::{Cause, Reading, STORY_CAUSES, STORY_FIELDS, cause_field, run_value};

/// The set.
pub const SET_HONEY: &str = "scrin_honey";
/// `feature_version` of every row of the set.
pub const FEATURE_VERSION: &str = "1.0.0";
/// `stock_strategy::playbook::story::HONEY_RULE` (`honey.2026-10-27.2`, the evidence gate) as the
/// `rule` row.
pub const HONEY_RULE_CODE: i64 = 2_026_102_702;
/// `stock_strategy::playbook::story::HONEY_RULE_V1` (`honey.2026-10-26.1`, before the gate) — the
/// `rule` row of runs written under it, read as written.
pub const HONEY_RULE_CODE_V1: i64 = 2_026_102_601;

/// The `grade_cause` codes (`stock_strategy::playbook::story::honey_evidence_short`): a scored
/// company left ungraded because an item of `HONEY_EVIDENCE` is unknown — 근거 부족.
pub const GRADE_CAUSES: [(i64, &str); 2] = [
    (1, "EVIDENCE_SHORT_EARN_GROWTH"),
    (2, "EVIDENCE_SHORT_QUALITY"),
];

/// KR's company items, in the card's order.
pub const ITEMS_KR: [&str; 5] = [
    EARN_GROWTH,
    QUALITY,
    CATALYST_FILING,
    INSIDER_TREASURY,
    ADVERSE_CLEAR,
];
/// The US company items, in the card's order.
pub const ITEMS_US: [&str; 6] = [
    EARN_GROWTH,
    EARN_SURPRISE,
    QUALITY,
    CATALYST_FILING,
    INSIDER_TREASURY,
    ADVERSE_CLEAR,
];

/// An item's `<item>_cause` codes no story component states: its reading not finite, its run
/// without the field, a missing value without its component's cause row.
pub const ITEM_CAUSES: [(i64, &str); 3] = [
    (900, "NON_FINITE"),
    (901, "ROW_ABSENT"),
    (902, "CAUSE_NOT_IN_RUN"),
];

/// `tag_cheap`'s earnings-yield floor: the S2 DEV R0V upper tercile of `F21` (0.05530).
pub const CHEAP_EARN_YIELD_MIN: f64 = 0.0553;
/// `tag_cheap`'s distance under the 252-bar high close, % (S2 `CHEAP_Q`: `F05 ≤ −0.30`).
pub const CHEAP_OFF_HIGH_PCT: f64 = -30.0;
/// `tag_pullback`'s ceiling over the SMA200, % (the S2 DEV R0V upper tercile of `F01`, 0.14114).
pub const PULLBACK_EXT_MAX_PCT: f64 = 14.11;
/// `tag_near_high`'s floor under the 252-bar high close, % (the S2 DEV R0V upper tercile of
/// `F05`, −0.15315).
pub const NEAR_OFF_HIGH_PCT: f64 = -15.32;

/// One instrument's story run as its reader reads it: every value field of
/// [`STORY_FIELDS`] from `rows` (that run's `scrin_story` rows), each value — a `STAT` row's
/// `value`, a `QTY` row's `value_raw` at its scale — or why it has none
/// ([`crate::story_inputs::run_value`], the runner's own rule).
pub fn run_columns(rows: &[OwnedFeature]) -> BTreeMap<String, Result<f64, String>> {
    let prefix = format!("{}__", crate::story_inputs::SET_STORY);
    let mut by: BTreeMap<&str, Option<f64>> = BTreeMap::new();
    for row in rows {
        let Some(field) = row.feature_id.strip_prefix(&prefix) else {
            continue;
        };
        let value = row.value.or_else(|| {
            row.value_raw
                .map(|raw| raw as f64 / 10f64.powi(i32::from(row.value_scale.unwrap_or(0))))
        });
        by.entry(field).or_insert(value);
    }
    STORY_FIELDS
        .iter()
        .filter_map(|field| {
            let cause_field = cause_field(field)?;
            let value = run_value(
                by.get(field).copied(),
                by.get(cause_field).copied().flatten(),
            );
            Some(((*field).to_owned(), value))
        })
        .collect()
}

/// The code of an item's cause ([`STORY_CAUSES`] by name, else [`ITEM_CAUSES`]; an unreadable
/// cause row is `CAUSE_NOT_IN_RUN`).
fn cause_code(name: &str) -> i64 {
    STORY_CAUSES
        .iter()
        .chain(ITEM_CAUSES.iter())
        .find(|(_, known)| *known == name)
        .map_or(902, |(code, _)| *code)
}

/// The company grade of one run ([`run_columns`]): the card and every unknown item's cause.
pub fn judge(
    market: MarketId,
    columns: &BTreeMap<String, Result<f64, String>>,
) -> (StoryCard, Vec<(&'static str, String)>) {
    let read = readings(market, |field| {
        columns
            .get(field)
            .cloned()
            .unwrap_or_else(|| Err("ROW_ABSENT".to_owned()))
    });
    (honey_card(market, &read.inputs, &read.states), read.causes)
}

/// A tag of parts: false when one known part is false, true when all are known true, else the
/// first unknown part's cause.
fn all_of(parts: &[Reading<bool>]) -> Reading<bool> {
    if parts.contains(&Ok(false)) {
        return Ok(false);
    }
    match parts.iter().find_map(|p| p.err()) {
        Some(cause) => Err(cause),
        None => Ok(true),
    }
}

/// The three tags (module doc) of a run's `columns` and the lane's `price`.
pub fn tags(
    columns: &BTreeMap<String, Result<f64, String>>,
    price: &Reading<PriceStates>,
) -> [Reading<bool>; 3] {
    let column = |field: &str| -> Reading<f64> {
        match columns.get(field) {
            Some(Ok(value)) => Ok(*value),
            _ => Err(Cause::InputMissing),
        }
    };
    let cash = column("q_cash_quality").map(|flag| flag == 1.0);
    let yield_ok = column("q_earn_yield").map(|y| y > CHEAP_EARN_YIELD_MIN);
    let off = price.map(|p| p.off_high_pct);
    let cheap = all_of(&[cash, off.map(|o| o <= CHEAP_OFF_HIGH_PCT), yield_ok]);
    let pullback = price.map(|p| p.trend_up && p.ext200_pct <= PULLBACK_EXT_MAX_PCT);
    let near = off.map(|o| o > NEAR_OFF_HIGH_PCT);
    [cheap, pullback, near]
}

/// The previous run of one instrument the carry reads: its session (`YYYYMMDD`), whether it was
/// listed, and its `since`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prior {
    /// The session it judged.
    pub session: i64,
    /// Listed then.
    pub listed: bool,
    /// Its listed run's first session.
    pub since: Option<i64>,
}

/// The newest earlier-session run of every instrument in `rows` (the set's `(instrument,
/// ts_ns, feature_id, value)` rows knowable at the cutoff), before `session`.
pub fn priors<'a>(
    rows: impl IntoIterator<Item = (&'a str, i64, &'a str, Option<f64>)>,
    session: i64,
) -> BTreeMap<String, Prior> {
    // (instrument, ts_ns) → the run's three fields.
    let mut runs: BTreeMap<(&str, i64), [Option<f64>; 3]> = BTreeMap::new();
    for (id, ts_ns, feature, value) in rows {
        let slot = match feature
            .strip_prefix(SET_HONEY)
            .and_then(|f| f.strip_prefix("__"))
        {
            Some("session") => 0,
            Some("listed") => 1,
            Some("since") => 2,
            _ => continue,
        };
        runs.entry((id, ts_ns)).or_default()[slot] = value;
    }
    let mut out: BTreeMap<String, Prior> = BTreeMap::new();
    for ((id, _), [run_session, listed, since]) in runs {
        let Some(run_session) = run_session.filter(|s| s.fract() == 0.0).map(|s| s as i64) else {
            continue;
        };
        if run_session >= session {
            continue;
        }
        let prior = Prior {
            session: run_session,
            listed: listed == Some(1.0),
            since: since.filter(|s| s.fract() == 0.0).map(|s| s as i64),
        };
        // Runs come in (instrument, ts_ns) order: the later run of a later session wins.
        match out.get(id) {
            Some(held) if held.session > prior.session => {}
            _ => {
                out.insert(id.to_owned(), prior);
            }
        }
    }
    out
}

/// The `scrin_honey` rows of one instrument's run (module doc): `columns` its story run
/// ([`run_columns`]), `price` its lane's price states, `prior` its previous run, at `session`
/// (`YYYYMMDD`), stamped `ts_ns` / `available_at_ns`.
#[allow(clippy::too_many_arguments)]
pub fn rows_of(
    market: MarketId,
    id: &str,
    (ts_ns, available_at_ns): (i64, i64),
    session: i64,
    columns: &BTreeMap<String, Result<f64, String>>,
    price: &Reading<PriceStates>,
    prior: Option<&Prior>,
    out: &mut Vec<OwnedFeature>,
) {
    let fid = |name: &str| format!("{SET_HONEY}__{name}");
    let qty = |name: &str, value: i64| {
        let mut row = OwnedFeature::qty(id, ts_ns, fid(name), value, available_at_ns, "HEALTHY");
        row.feature_version = FEATURE_VERSION;
        row
    };
    let stat = |name: &str, value: f64| {
        let mut row = OwnedFeature::stat(id, ts_ns, fid(name), value, available_at_ns, "HEALTHY");
        row.feature_version = FEATURE_VERSION;
        row
    };
    let missing = |name: &str, kind: &'static str| {
        let mut row = OwnedFeature::missing(id, ts_ns, fid(name), kind, available_at_ns);
        row.feature_version = FEATURE_VERSION;
        row
    };
    let (card, causes) = judge(market, columns);
    out.push(qty("session", session));
    out.push(qty("rule", HONEY_RULE_CODE));
    // The evidence gate: a scored company without its earnings growth or its cash quality is not
    // graded (근거 부족) — its score is kept, the reason written as `grade_cause`.
    let short = card.score_ppm.and(honey_evidence_short(&card));
    let grade = match short {
        Some(_) => None,
        None => card.score_ppm.map(StockGrade::of_score_ppm),
    };
    match (card.score_ppm, grade) {
        (Some(score), Some(grade)) => {
            out.push(qty("score_ppm", i64::from(score)));
            let code = StockGrade::ALL
                .iter()
                .position(|g| *g == grade)
                .unwrap_or(3);
            out.push(qty("grade", code as i64));
        }
        (Some(score), None) => {
            out.push(qty("score_ppm", i64::from(score)));
            out.push(missing("grade", "QTY"));
            let code = match short {
                Some(item) if item == QUALITY => 2,
                _ => 1,
            };
            out.push(qty("grade_cause", code));
        }
        _ => {
            out.push(missing("score_ppm", "QTY"));
            out.push(missing("grade", "QTY"));
        }
    }
    out.push(qty("coverage_ppm", i64::from(card.coverage_ppm)));
    let listed = grade == Some(StockGrade::S);
    out.push(qty("listed", i64::from(listed)));
    if listed {
        let since = match prior {
            Some(p) if p.listed => p.since.unwrap_or(p.session),
            _ => session,
        };
        out.push(qty("since", since));
    } else {
        out.push(missing("since", "QTY"));
    }
    for item in &card.per_item {
        match item.f_ppm {
            Some(f) => out.push(qty(&format!("f_{}", item.id), i64::from(f))),
            None => {
                out.push(missing(&format!("f_{}", item.id), "QTY"));
                let cause = causes
                    .iter()
                    .find(|(known, _)| *known == item.id)
                    .map_or("ROW_ABSENT", |(_, cause)| cause.as_str());
                out.push(qty(&format!("{}_cause", item.id), cause_code(cause)));
            }
        }
    }
    match price {
        Ok(p) => {
            out.push(stat("ext200_pct", p.ext200_pct));
            out.push(stat("off_high_pct", p.off_high_pct));
            out.push(qty("trend_up", i64::from(p.trend_up)));
        }
        Err(cause) => {
            out.push(missing("ext200_pct", "STAT"));
            out.push(missing("off_high_pct", "STAT"));
            out.push(missing("trend_up", "QTY"));
            out.push(qty("price_cause", cause.code()));
        }
    }
    for (name, tag) in ["tag_cheap", "tag_pullback", "tag_near_high"]
        .into_iter()
        .zip(tags(columns, price))
    {
        match tag {
            Ok(flag) => out.push(qty(name, i64::from(flag))),
            Err(_) => out.push(missing(name, "QTY")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(pairs: &[(&str, Result<f64, &str>)]) -> BTreeMap<String, Result<f64, String>> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.map_err(str::to_owned)))
            .collect()
    }

    fn value(rows: &[OwnedFeature], name: &str) -> Option<f64> {
        let fid = format!("{SET_HONEY}__{name}");
        rows.iter().find(|r| r.feature_id == fid).map(|r| {
            r.value
                .or_else(|| r.value_raw.map(|raw| raw as f64))
                .unwrap_or(f64::NAN)
        })
    }

    /// A KR turnaround with cash quality at the 75th earnings-yield percentile: quality f =
    /// 0.6 + 0.4 × 0.75 = 0.9, the filings unknown (a short DART window) at 0.5 —
    /// `⌊333,333 + 333,334 × 0.9 + 333,333 × 0.5⌋ = 800,000`, graded S, listed since the
    /// previous listed run's first session; the filings' causes are the story's.
    #[test]
    fn a_kr_turnaround_with_cash_quality_is_listed_and_carries_its_since() {
        let cols = columns(&[
            ("eg_turnaround", Ok(1.0)),
            ("eg_oi_yoy_pct", Ok(12.0)),
            ("eg_rev_yoy_pct", Ok(5.0)),
            ("q_cash_quality", Ok(1.0)),
            ("q_ey_pctile", Ok(0.75)),
            ("q_earn_yield", Ok(0.08)),
            ("cf_count", Err("WINDOW_SHORT")),
            ("ac_clear", Err("WINDOW_SHORT")),
            ("it_treasury_60d", Err("WINDOW_SHORT")),
        ]);
        let price = Ok(PriceStates {
            ext200_pct: 6.0,
            off_high_pct: -35.0,
            trend_up: true,
        });
        let prior = Prior {
            session: 20_261_023,
            listed: true,
            since: Some(20_261_020),
        };
        let mut rows = Vec::new();
        rows_of(
            MarketId::Kr,
            "KR_TEST",
            (1, 2),
            20_261_026,
            &cols,
            &price,
            Some(&prior),
            &mut rows,
        );
        assert_eq!(value(&rows, "score_ppm"), Some(800_000.0));
        assert_eq!(value(&rows, "grade"), Some(0.0));
        assert_eq!(value(&rows, "listed"), Some(1.0));
        assert_eq!(value(&rows, "since"), Some(20_261_020.0));
        assert_eq!(value(&rows, "f_earn_growth"), Some(1_000_000.0));
        assert_eq!(value(&rows, "f_quality"), Some(900_000.0));
        assert_eq!(
            value(&rows, "catalyst_filing_cause"),
            Some(Cause::WindowShort.code() as f64)
        );
        assert_eq!(value(&rows, "tag_cheap"), Some(1.0));
        assert_eq!(value(&rows, "tag_pullback"), Some(1.0));
        assert_eq!(value(&rows, "tag_near_high"), Some(0.0));
        assert!(rows.iter().all(|r| r.feature_version == FEATURE_VERSION));
        assert!(rows.iter().all(|r| !r.feature_id.contains("earn_surprise")));
        // A first listed session starts the run.
        let mut fresh = Vec::new();
        let unlisted = Prior {
            listed: false,
            ..prior
        };
        rows_of(
            MarketId::Kr,
            "KR_TEST",
            (1, 2),
            20_261_026,
            &cols,
            &price,
            Some(&unlisted),
            &mut fresh,
        );
        assert_eq!(value(&fresh, "since"), Some(20_261_026.0));
    }

    /// No company item known: no score, no grade, not listed; the price states' cause is kept;
    /// a tag with an unknown part is MISSING unless a known part is false.
    #[test]
    fn nothing_known_is_no_grade_and_a_tag_waits_for_its_parts() {
        let cols = columns(&[("q_cash_quality", Ok(0.0))]);
        let mut rows = Vec::new();
        rows_of(
            MarketId::Us,
            "US_TEST",
            (1, 2),
            20_261_023,
            &BTreeMap::new(),
            &Err(Cause::D1HistoryShort),
            None,
            &mut rows,
        );
        assert_eq!(value(&rows, "score_ppm").map(f64::is_nan), Some(true));
        assert_eq!(value(&rows, "listed"), Some(0.0));
        assert_eq!(
            value(&rows, "price_cause"),
            Some(Cause::D1HistoryShort.code() as f64)
        );
        assert_eq!(value(&rows, "earn_surprise_cause"), Some(901.0));
        assert_eq!(value(&rows, "tag_cheap").map(f64::is_nan), Some(true));
        assert!(
            value(&rows, "grade_cause").is_none(),
            "nothing known is no score — not the gate"
        );
        // Cash quality known false decides the cheap tag without the price.
        let [cheap, ..] = tags(&cols, &Err(Cause::NoBar));
        assert_eq!(cheap, Ok(false));
    }

    /// The evidence gate (`honey.2026-10-27.2`): the cash quality known but the earnings growth
    /// not — the score is written, the grade is not (근거 부족, `grade_cause` 1), not listed; the
    /// earnings growth known but the cash quality not — `grade_cause` 2.
    #[test]
    fn a_company_without_its_earnings_growth_or_cash_quality_is_scored_but_not_graded() {
        let run = |cols: &BTreeMap<String, Result<f64, String>>| {
            let mut rows = Vec::new();
            rows_of(
                MarketId::Kr,
                "KR_GATE",
                (1, 2),
                20_261_027,
                cols,
                &Err(Cause::NoBar),
                None,
                &mut rows,
            );
            rows
        };
        let no_growth = run(&columns(&[
            ("q_cash_quality", Ok(1.0)),
            ("q_ey_pctile", Ok(0.75)),
            ("q_earn_yield", Ok(0.08)),
        ]));
        assert_eq!(value(&no_growth, "rule"), Some(HONEY_RULE_CODE as f64));
        assert!(value(&no_growth, "score_ppm").is_some_and(|s| !s.is_nan()));
        assert_eq!(value(&no_growth, "grade").map(f64::is_nan), Some(true));
        assert_eq!(value(&no_growth, "grade_cause"), Some(1.0));
        assert_eq!(value(&no_growth, "listed"), Some(0.0));
        assert_eq!(value(&no_growth, "since").map(f64::is_nan), Some(true));

        let no_quality = run(&columns(&[
            ("eg_turnaround", Ok(1.0)),
            ("eg_oi_yoy_pct", Ok(12.0)),
            ("eg_rev_yoy_pct", Ok(5.0)),
        ]));
        assert!(value(&no_quality, "score_ppm").is_some_and(|s| !s.is_nan()));
        assert_eq!(value(&no_quality, "grade").map(f64::is_nan), Some(true));
        assert_eq!(value(&no_quality, "grade_cause"), Some(2.0));
        assert_eq!(GRADE_CAUSES[1], (2, "EVIDENCE_SHORT_QUALITY"));
    }

    /// The carry reads the newest earlier-session run and ignores a rerun of this session.
    #[test]
    fn the_prior_is_the_newest_earlier_session() {
        let f = |name: &'static str| -> &'static str {
            match name {
                "session" => "scrin_honey__session",
                "listed" => "scrin_honey__listed",
                _ => "scrin_honey__since",
            }
        };
        let rows = vec![
            ("A", 10, f("session"), Some(20_261_022.0)),
            ("A", 10, f("listed"), Some(1.0)),
            ("A", 10, f("since"), Some(20_261_015.0)),
            ("A", 20, f("session"), Some(20_261_023.0)),
            ("A", 20, f("listed"), Some(1.0)),
            ("A", 20, f("since"), Some(20_261_015.0)),
            ("A", 30, f("session"), Some(20_261_026.0)),
            ("A", 30, f("listed"), Some(0.0)),
        ];
        let priors = priors(rows, 20_261_026);
        assert_eq!(
            priors.get("A"),
            Some(&Prior {
                session: 20_261_023,
                listed: true,
                since: Some(20_261_015),
            })
        );
    }

    /// The story run read back: a `QTY` flag at its scale, a `STAT`, a missing value with its
    /// component's cause name, a field the run has no row of.
    #[test]
    fn the_run_columns_read_values_and_causes_as_the_runner_does() {
        let id = "KR_TEST";
        let story = |name: &str| format!("{}__{name}", crate::story_inputs::SET_STORY);
        let rows = vec![
            OwnedFeature::qty(id, 1, story("q_cash_quality"), 1, 2, "HEALTHY"),
            OwnedFeature::stat(id, 1, story("q_ey_pctile"), 0.5, 2, "HEALTHY"),
            OwnedFeature::missing(id, 1, story("cf_count"), "QTY", 2),
            OwnedFeature::qty(
                id,
                1,
                story("cf_cause"),
                Cause::WindowShort.code(),
                2,
                "HEALTHY",
            ),
        ];
        let cols = run_columns(&rows);
        assert_eq!(cols.get("q_cash_quality"), Some(&Ok(1.0)));
        assert_eq!(cols.get("q_ey_pctile"), Some(&Ok(0.5)));
        assert_eq!(cols.get("cf_count"), Some(&Err("WINDOW_SHORT".to_owned())));
        assert_eq!(
            cols.get("cf_severity"),
            Some(&Err("WINDOW_SHORT".to_owned())),
            "absent, its component's cause"
        );
        assert_eq!(cols.get("ac_clear"), Some(&Err("ROW_ABSENT".to_owned())));
        assert!(!cols.contains_key("session"));
    }
}

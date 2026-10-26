//! A candidate's playbook score (STR-32 §0-2, `stock_strategy::playbook::score::score_in` — the
//! planner's `playbook_card`), one card per subject:
//!
//! * the playbook is the support's, else the pair's (PB-MOM for an intraday momentum package's
//!   candidate, anchored or not); a PB-BRK pair whose breakout a D1 close confirmed
//!   (`after_breakout_now`, over every completed D1 bar — lead F-8) is scored on PB-BRK-PB's
//!   table, as its trigger fires by that rule, and one whose confirmation cannot be read (no `E`
//!   or detection, no D1 lane) on its own PB-BRK table — the planner's `after_breakout` without
//!   the candidate's record or facts (lead 6e 2026-10-14, E4: the score is the tag's);
//! * the table is the regime bucket's, the base table without one;
//! * the readings are the host's (`ScoreInputs`: the runner's and the draft's own).
//!
//! The tables are the package's pinned set (`SetupContext::score_tables`, FIX-1025 C6: V1 when it
//! pins none). `score_table` says whether the playbook has a table at all (PB-EVT has none under
//! V1 — the base risk);
//! `score_known` / `score_enters` / `score_ppm` / `score_coverage_ppm` read the card
//! (`ScoreCard::scored`, `enters`, `score_ppm`, `coverage_ppm`). The card is the explanation's.

use stock_domain::numeric::Fixed;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::{ScoreCard, ScoreTables, score_combined_in};

use super::{Cell, Ctx, Value, missing, undefined};
use crate::anchors::Subject;

/// A subject's card (`None` = its playbook has no table), or why it has none.
pub(crate) type Carded = Result<Option<ScoreCard>, String>;

/// The playbook subject `i` is scored on; `None` = none (no setup context, no playbook).
fn playbook(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Option<Playbook> {
    let setup = subject.setup?;
    match (setup.support, setup.pair_playbook()) {
        (Some((support, _)), _) => Some(support),
        // An unreadable confirmation is none (module doc).
        (None, Some(Playbook::Brk)) if ctx.truth("after_breakout_now", i).unwrap_or(false) => {
            Some(Playbook::BrkPb)
        }
        (None, pair) => pair,
    }
}

/// Subject `i`'s card (module doc), once per supply.
pub(crate) fn card(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Carded {
    if let Some(held) = ctx.memo.score.borrow().get(&i) {
        return held.clone();
    }
    let carded = card_now(ctx, i, subject);
    ctx.memo.score.borrow_mut().insert(i, carded.clone());
    carded
}

/// The table set subject `i`'s package pins (none = V1).
fn tables(subject: &Subject) -> ScoreTables {
    subject
        .setup
        .map(|setup| setup.score_tables)
        .unwrap_or_default()
}

fn card_now(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Carded {
    let tables = tables(subject);
    let Some(playbook) = playbook(ctx, i, subject).filter(|p| tables.table(*p, None).is_some())
    else {
        return Ok(None);
    };
    let inputs = subject.score.as_ref().ok_or_else(|| missing("score"))?;
    let readings: Vec<(&str, Option<f64>)> = inputs
        .readings
        .iter()
        .map(|(id, raw)| (id.as_str(), *raw))
        .collect();
    let states: Vec<(&str, &'static str, u32)> = inputs
        .states
        .iter()
        .map(|(id, code, f_ppm)| (id.as_str(), *code, *f_ppm))
        .collect();
    // FLOW-1018 §1-3: `C` — the story of the playbook's context beside `P`.
    let story = &inputs.story;
    Ok(score_combined_in(
        tables,
        subject.market,
        playbook,
        inputs.regime.ok(),
        (&readings, &states),
        (&story.inputs, &story.states),
    ))
}

/// The card's value `read` for `feature`; a playbook without a table has none.
fn read(
    ctx: &Ctx<'_>,
    i: usize,
    subject: &Subject,
    feature: &str,
    pick: impl Fn(&ScoreCard) -> Cell,
) -> Cell {
    match card(ctx, i, subject)? {
        Some(card) => pick(&card),
        None => Err(undefined(feature, "no_score_table")),
    }
}

/// A ppm as `feature`'s number (scale 0).
fn ppm(value: u32, feature: &str) -> Cell {
    Fixed::new(i64::from(value), 0)
        .map(Value::Number)
        .map_err(|_| undefined(feature, "ppm_out_of_range"))
}

/// `score_table` (module doc).
pub(super) fn score_table(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let playbook = playbook(ctx, i, subject);
    let tables = tables(subject);
    Ok(Value::Bool(
        playbook.is_some_and(|p| tables.table(p, None).is_some()),
    ))
}

/// `score_known` (module doc).
pub(super) fn score_known(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    read(ctx, i, subject, "score_known", |card| {
        Ok(Value::Bool(card.scored()))
    })
}

/// `score_enters` (module doc).
pub(super) fn score_enters(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    read(ctx, i, subject, "score_enters", |card| {
        Ok(Value::Bool(card.enters()))
    })
}

/// `score_ppm` (module doc).
pub(super) fn score_ppm(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    read(ctx, i, subject, "score_ppm", |card| {
        let score = card
            .score_ppm
            .ok_or_else(|| undefined("score_ppm", "no_known_row"))?;
        ppm(score, "score_ppm")
    })
}

/// `score_coverage_ppm` (module doc).
pub(super) fn score_coverage_ppm(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    read(ctx, i, subject, "score_coverage_ppm", |card| {
        ppm(card.coverage_ppm, "score_coverage_ppm")
    })
}

#[cfg(test)]
mod tests {
    use stock_data::screen::setups::Timing;
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_strategy::eval::{Column, Kleene};
    use stock_strategy::playbook::Playbook;
    use stock_strategy::playbook::score::{score_combined, table};

    use super::super::fixtures::{DAY, bar, flat_days, lot, p};
    use crate::anchors::{ScoreInputs, SetupContext, Subject};
    use crate::{AsOf, FeatureLayer, Sources, Supply};

    /// PB-PULL's, PB-EVT's and PB-BRK's pairs.
    const PULL: (&str, Timing) = ("C4_SUPPORT_ZONE", Timing::LimitAtLine);
    const EVT: (&str, Timing) = ("F1_EPISODIC_PIVOT", Timing::OpenRange);
    const BRK: (&str, Timing) = ("A2_BOX_BREAKOUT", Timing::LineCross);

    /// A candidate of `pair` (E 10,000, detected on day 5) with `score` readings.
    fn candidate(
        instrument: &str,
        pair: (&'static str, Timing),
        score: Option<ScoreInputs>,
    ) -> Subject {
        let mut subject = lot(0);
        subject.instrument = instrument.to_owned();
        subject.anchors.first_fill_ns = None;
        subject.anchors.entry_e = Some(p(10_000));
        subject.anchors.detected_ns = Some(5 * DAY);
        subject.setup = Some(SetupContext {
            pair: Some(pair),
            scope: Timeframe::D1,
            support: None,
            has_support: false,
            setup_v2: true,
            anchor_observed_ns: None,
            intraday_momentum: false,
            price_tf: Timeframe::M1,
            score_tables: stock_strategy::playbook::score::ScoreTables::V1,
        });
        subject.score = score;
        subject
    }

    /// Readings knowing `playbook`'s first row as a state at f = 1, on the base table.
    fn first_row(playbook: Playbook) -> (ScoreInputs, &'static str) {
        let id = table(playbook).expect("a table")[0].id;
        let inputs = ScoreInputs {
            regime: Err(("NO_REGIME", 1)),
            readings: Vec::new(),
            states: vec![(id.to_owned(), "TEST", 1_000_000)],
            story: stock_strategy::playbook::story::StoryReadings::default(),
        };
        (inputs, id)
    }

    fn supply(sources: Sources, subjects: &[Subject]) -> Supply {
        let names = [
            "score_table",
            "score_known",
            "score_enters",
            "score_ppm",
            "score_coverage_ppm",
        ];
        FeatureLayer::new(sources)
            .supply(&names, subjects, AsOf::at(11 * DAY))
            .expect("supply")
    }

    fn truths(supply: &Supply, name: &str, subjects: usize) -> Vec<Result<bool, String>> {
        let (_, column) = supply
            .columns
            .iter()
            .find(|(asked, _)| asked == name)
            .expect("asked");
        let Column::Bool(words) = column else {
            panic!("a truth column");
        };
        (0..subjects)
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| supply.causes[&(name.to_owned(), i)].clone())
            })
            .collect()
    }

    fn number(supply: &Supply, name: &str, i: usize) -> Result<Fixed, String> {
        let (_, column) = supply
            .columns
            .iter()
            .find(|(asked, _)| asked == name)
            .expect("asked");
        let Column::Number(values) = column else {
            panic!("a number column");
        };
        values[i].ok_or_else(|| supply.causes[&(name.to_owned(), i)].clone())
    }

    /// PB-PULL with a known row reads its card; without readings its input is missing; PB-EVT has
    /// no table; a held lot has no playbook.
    #[test]
    fn the_score_columns_read_the_card_of_the_candidates_playbook() {
        let (inputs, id) = first_row(Playbook::Pull);
        let expected = score_combined(
            Playbook::Pull,
            None,
            (&[], &[(id, "TEST", 1_000_000)]),
            (&[], &[]),
        )
        .expect("a card");
        let mut sources = Sources::default();
        for instrument in ["000001", "000002", "000003", "000004"] {
            sources.set_bars(
                MarketId::Kr,
                instrument,
                Timeframe::D1,
                flat_days(10, 9_800),
            );
        }
        let mut held = lot(0);
        held.instrument = "000004".to_owned();
        let subjects = [
            candidate("000001", PULL, Some(inputs)),
            candidate("000002", PULL, None),
            candidate("000003", EVT, None),
            held,
        ];
        let supplied = supply(sources, &subjects);
        assert_eq!(
            truths(&supplied, "score_table", 4),
            [Ok(true), Ok(true), Ok(false), Ok(false)]
        );
        let no_table = |name: &str| -> Result<bool, String> {
            Err(format!(
                "FEATURE_UNDEFINED{{feature={name},why=no_score_table}}"
            ))
        };
        assert_eq!(
            truths(&supplied, "score_known", 4),
            [
                Ok(expected.scored()),
                Err("INPUT_MISSING{input=score}".to_owned()),
                no_table("score_known"),
                no_table("score_known"),
            ]
        );
        assert_eq!(
            truths(&supplied, "score_enters", 4)[0],
            Ok(expected.enters())
        );
        let ppm = |value: u32| Fixed::new(i64::from(value), 0).expect("ppm");
        assert_eq!(
            number(&supplied, "score_ppm", 0),
            Ok(ppm(expected.score_ppm.expect("a known row")))
        );
        assert_eq!(
            number(&supplied, "score_coverage_ppm", 0),
            Ok(ppm(expected.coverage_ppm))
        );
        assert_eq!(
            supplied.explanation(0).and_then(|e| e.score.clone()),
            Some(expected)
        );
        assert_eq!(supplied.explanation(1), None);
    }

    /// A PB-BRK pair whose breakout a D1 close confirmed is scored on PB-BRK-PB's table.
    #[test]
    fn a_confirmed_breakout_is_scored_as_pb_brk_pb() {
        let (inputs, _) = first_row(Playbook::BrkPb);
        let mut sources = Sources::default();
        let mut d1 = flat_days(10, 9_800);
        d1[7].0 = bar(7 * DAY, 9_800, 10_110, 9_790, 10_100, 1_000);
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        sources.set_bars(MarketId::Kr, "000002", Timeframe::D1, flat_days(10, 9_800));
        let subjects = [
            candidate("000001", BRK, Some(inputs.clone())),
            candidate("000002", BRK, Some(inputs)),
        ];
        let supplied = supply(sources, &subjects);
        let playbook = |i: usize| {
            supplied
                .explanation(i)
                .and_then(|e| e.score.as_ref().map(|card| card.playbook))
        };
        assert_eq!(playbook(0), Some(Playbook::BrkPb));
        assert_eq!(playbook(1), Some(Playbook::Brk));
    }

    /// A PB-BRK pair whose confirmation cannot be read — no detection, no D1 lane — is scored on
    /// its own PB-BRK card, as the planner's `after_breakout` keeps the pair's playbook without
    /// the candidate's record or facts (lead 6e E4).
    #[test]
    fn an_unreadable_breakout_confirmation_keeps_the_pairs_card() {
        let (inputs, id) = first_row(Playbook::Brk);
        let expected = score_combined(
            Playbook::Brk,
            None,
            (&[], &[(id, "TEST", 1_000_000)]),
            (&[], &[]),
        )
        .expect("a card");
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, flat_days(10, 9_800));
        let mut undetected = candidate("000001", BRK, Some(inputs.clone()));
        undetected.anchors.detected_ns = None;
        let subjects = [undetected, candidate("000002", BRK, Some(inputs))];
        let supplied = supply(sources, &subjects);
        for i in 0..2 {
            assert_eq!(
                supplied.explanation(i).and_then(|e| e.score.clone()),
                Some(expected.clone()),
                "subject {i}"
            );
        }
        assert_eq!(
            truths(&supplied, "score_known", 2),
            [Ok(expected.scored()), Ok(expected.scored())]
        );
    }

    /// An intraday momentum package's candidate is scored on PB-MOM's card whether or not its
    /// momentum anchor was observed (the planner's `draft_playbook`); a candidate without a pair
    /// of another package has no playbook.
    #[test]
    fn an_intraday_momentum_candidate_is_scored_on_pb_mom_without_an_anchor() {
        let (inputs, id) = first_row(Playbook::Mom);
        let expected = score_combined(
            Playbook::Mom,
            None,
            (&[], &[(id, "TEST", 1_000_000)]),
            (&[], &[]),
        )
        .expect("a card");
        let mut sources = Sources::default();
        for instrument in ["000001", "000002", "000003"] {
            sources.set_bars(
                MarketId::Kr,
                instrument,
                Timeframe::D1,
                flat_days(10, 9_800),
            );
        }
        let momentum = |instrument: &str, anchor: Option<i64>, intraday_momentum: bool| {
            let mut subject = candidate(instrument, BRK, Some(inputs.clone()));
            subject.setup = subject.setup.map(|setup| SetupContext {
                pair: None,
                anchor_observed_ns: anchor,
                intraday_momentum,
                ..setup
            });
            subject
        };
        let subjects = [
            momentum("000001", None, true),
            momentum("000002", Some(9 * DAY), true),
            momentum("000003", None, false),
        ];
        let supplied = supply(sources, &subjects);
        for i in 0..2 {
            assert_eq!(
                supplied.explanation(i).and_then(|e| e.score.clone()),
                Some(expected.clone()),
                "subject {i}"
            );
        }
        assert_eq!(
            truths(&supplied, "score_table", 3),
            [Ok(true), Ok(true), Ok(false)]
        );
    }
}

//! The families that fill the catalogue's columns, one function per column over a subject. A
//! column whose family is not built yet answers `FEATURE_NOT_BUILT{feature=<name>}` (the supply).
//!
//! A cell is a value or the cause it has none — an `INPUT_*` or `FEATURE_*` reason of the registry's
//! `feature` owner, in the registry's one text form (`stock_reasons::ReasonRef`, `CODE{arg=value,…}`;
//! the judgment layer reads it back with `ReasonRef::parse_text`). A column reading another takes
//! the other's cause where the other has none (the lowest input's cause rises, design §8).

mod breakout;
pub(crate) mod disclosure;
mod discovery;
mod extended;
mod held;
pub(crate) mod invalid;
mod price;
mod score;
mod session;
mod setup;
mod starter;
mod states;
pub use states::{
    TRUTH_AHEAD_NS, TRUTH_MAX_AGE_NS, VI_MAX_AGE_NS, VI_MEASURED_WINDOW_KST_S, VI_RESUME_NS,
    VI_RUN_GAP_MEASURED_NS, VI_RUN_GAP_NS, truth_admits_new_risk, vi_run_continues,
};
mod trend;
mod volatility;
pub mod volume;
mod zone;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_reasons::{Owner, Reason, ReasonRef};

use crate::anchors::Subject;
use crate::sources::{HeldBar, Sources};
use crate::supply::{
    DesignationExplanation, DisclosureExplanation, MarketEventExplanation, QuoteExplanation,
    SubjectExplanation, TruthExplanation, ViExplanation,
};

/// One cell's value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    /// A number.
    Number(Fixed),
    /// A truth.
    Bool(bool),
    /// A code of the column's closed set.
    Code(String),
}

/// One cell: its value, or the cause it has none.
pub(crate) type Cell = Result<Value, String>;

/// What a column's family reads: the sources, the supply's instant and the columns made before it
/// (the plan's order).
pub(crate) struct Ctx<'a> {
    /// The lanes and facts.
    pub sources: &'a Sources,
    /// The supply's instant, UTC ns.
    pub as_of: i64,
    /// The columns made so far, by name.
    pub made: &'a HashMap<&'static str, Vec<Cell>>,
    /// The verdicts several columns read, computed once per supply.
    pub memo: &'a Memo,
}

/// The per-subject answers more than one column reads (a kernel run, a score card), computed by
/// the first column that asks and kept for the supply's explanations.
#[derive(Default)]
pub(crate) struct Memo {
    setup: RefCell<HashMap<usize, setup::Memoised>>,
    mom: RefCell<HashMap<usize, setup::Memoised>>,
    score: RefCell<HashMap<usize, score::Carded>>,
    disclosure: RefCell<HashMap<usize, DisclosureExplanation>>,
    designation: RefCell<HashMap<usize, DesignationExplanation>>,
    invalid: RefCell<HashMap<usize, BTreeMap<&'static str, String>>>,
    pub(crate) truth: RefCell<HashMap<usize, TruthExplanation>>,
    pub(crate) quote: RefCell<HashMap<usize, QuoteExplanation>>,
    pub(crate) vi: RefCell<HashMap<usize, ViExplanation>>,
    pub(crate) market_event: RefCell<HashMap<usize, MarketEventExplanation>>,
}

impl Memo {
    /// Notes the reading of the invalidation condition `column` that holds for subject `i`.
    pub(crate) fn note_invalid(&self, i: usize, column: &'static str, detail: String) {
        self.invalid
            .borrow_mut()
            .entry(i)
            .or_default()
            .insert(column, detail);
    }

    /// What subject `i`'s supply computed beyond its cells: its entry verdict's records (PB-MOM's
    /// for a momentum anchor, else the setup kernel's), its score card, what its disclosure
    /// verdicts fired on, what its designation verdict rests on, the readings of the
    /// invalidation conditions that hold and the facts behind a truth, quote, VI or market event
    /// that is not clear; `None` when it computed none of them.
    pub(crate) fn explanation(&self, i: usize, subject: &Subject) -> Option<SubjectExplanation> {
        let entry = if setup::is_momentum(subject) {
            &self.mom
        } else {
            &self.setup
        };
        let entry_records = match entry.borrow().get(&i) {
            Some(Ok(Some(verdict))) => Some(verdict.records.clone()),
            _ => None,
        };
        let score = match self.score.borrow().get(&i) {
            Some(Ok(Some(card))) => Some(card.clone()),
            _ => None,
        };
        let disclosure = self.disclosure.borrow().get(&i).cloned();
        let designation = self.designation.borrow().get(&i).cloned();
        let invalid = self.invalid.borrow().get(&i).cloned().unwrap_or_default();
        let truth = self.truth.borrow().get(&i).cloned();
        let quote = self.quote.borrow().get(&i).copied();
        let vi = self.vi.borrow().get(&i).copied();
        let market_event = self.market_event.borrow().get(&i).copied();
        (entry_records.is_some()
            || score.is_some()
            || disclosure.is_some()
            || designation.is_some()
            || !invalid.is_empty()
            || truth.is_some()
            || quote.is_some()
            || vi.is_some()
            || market_event.is_some())
        .then_some(SubjectExplanation {
            entry_records,
            score,
            disclosure,
            designation,
            invalid,
            truth,
            quote,
            vi,
            market_event,
        })
    }
}

impl<'a> Ctx<'a> {
    /// The subject's instrument's `timeframe` bars ended by the instant, oldest first; `input` names
    /// the lane in the cause when there is none.
    pub(crate) fn bars(
        &self,
        subject: &Subject,
        timeframe: Timeframe,
        input: &str,
    ) -> Result<&'a [HeldBar], String> {
        let lane = self
            .sources
            .bars(subject.market, &subject.instrument, timeframe)
            .ok_or_else(|| missing(input))?;
        Ok(&lane[..lane.partition_point(|(_, end)| *end <= self.as_of)])
    }

    /// Subject `i`'s cell of the truth column `name`, made before this one (a catalogue read).
    pub(crate) fn truth(&self, name: &str, i: usize) -> Result<bool, String> {
        match self.made.get(name).and_then(|cells| cells.get(i)) {
            Some(Ok(Value::Bool(truth))) => Ok(*truth),
            Some(Err(cause)) => Err(cause.clone()),
            Some(Ok(_)) => Err(undefined(name, "not_a_truth")),
            None => Err(undefined(name, "not_read_by_the_catalogue")),
        }
    }

    /// Subject `i`'s cell of the number column `name`, made before this one (a catalogue read).
    pub(crate) fn number(&self, name: &str, i: usize) -> Result<Fixed, String> {
        match self.made.get(name).and_then(|cells| cells.get(i)) {
            Some(Ok(Value::Number(value))) => Ok(*value),
            Some(Err(cause)) => Err(cause.clone()),
            Some(Ok(_)) => Err(undefined(name, "not_a_number")),
            None => Err(undefined(name, "not_read_by_the_catalogue")),
        }
    }
}

/// The cells of column `name` over `subjects`; `None` when its family is not built yet.
pub(crate) fn make(name: &str, ctx: &Ctx<'_>, subjects: &[Subject]) -> Option<Vec<Cell>> {
    let one: fn(&Ctx<'_>, usize, &Subject) -> Cell = match name {
        "mark" => price::mark,
        "mark_raw" => price::mark_raw,
        "mark_actionable" => price::mark_actionable,
        "close_window_print" => price::close_window_print,
        "close_window_print_actionable" => price::close_window_print_actionable,
        "d1_close" => price::d1_close,
        "trigger_close" => price::trigger_close,
        "ema10_d1" => trend::ema10_d1,
        "ema20_d1" => trend::ema20_d1,
        "ema21_d1" => trend::ema21_d1,
        "ema50_d1" => trend::ema50_d1,
        "atr_14" => volatility::atr_14,
        "truth_state" => states::truth_state,
        "quote_state" => states::quote_state,
        "vi_state" => states::vi_state,
        "designation_state" => states::designation_state,
        "vwap_turnover_session" => session::vwap_turnover_session,
        "tick_rvol" => session::tick_rvol,
        "market_event_age_ns" => session::market_event_age_ns,
        "ext_low_session" => extended::ext_low_session,
        "ext_low_present" => extended::ext_low_present,
        "ext_low_ns" => extended::ext_low_ns,
        "after_breakout_now" => breakout::after_breakout_now,
        "after_breakout_at_ready" => breakout::after_breakout_at_ready,
        "x_close_broken_since_ready" => breakout::x_close_broken_since_ready,
        "trigger_break_first" => breakout::trigger_break_first,
        "detection_live" => discovery::detection_live,
        "disclosure_gate" => disclosure::disclosure_gate,
        "adverse_disclosure" => disclosure::adverse_disclosure,
        "disclosure_freeze" => disclosure::disclosure_freeze,
        "adverse_reduce_filing" => disclosure::adverse_reduce_filing,
        "held_brk_setup_fired" => discovery::held_brk_setup_fired,
        "held_absorb_fired" => discovery::held_absorb_fired,
        "breakout_detector" => discovery::breakout_detector,
        "setup_pair_live" => discovery::setup_pair_live,
        "in_starter_band" => starter::in_starter_band,
        "setup_arm" => setup::setup_arm,
        "setup_fire" => setup::setup_fire,
        "mom_arm" => setup::mom_arm,
        "mom_fire" => setup::mom_fire,
        "mom_x_broken" => setup::mom_x_broken,
        "entry_chase_exceeded" => setup::entry_chase_exceeded,
        "setup_x_broken" => setup::setup_x_broken,
        "score_table" => score::score_table,
        "score_known" => score::score_known,
        "score_enters" => score::score_enters,
        "score_ppm" => score::score_ppm,
        "score_coverage_ppm" => score::score_coverage_ppm,
        "trail_close" => held::trail_close,
        "trail_high_before_last" => held::trail_high_before_last,
        "trail_swing_low" => held::trail_swing_low,
        "pullback_high" => held::pullback_high,
        "pullback_high_broken" => held::pullback_high_broken,
        "brk_pb_reclaim" => held::brk_pb_reclaim,
        "m15_close" => held::m15_close,
        "session_structure_low_m3" => held::session_structure_low_m3,
        "fill_bar_low" => invalid::fill_bar_low,
        "gap_midpoint" => invalid::gap_midpoint,
        "invalid_brk_b2_condition" => invalid::brk_b2,
        "invalid_brkpb_p2_condition" => invalid::brkpb_p2,
        "invalid_ret_p2_condition" => invalid::ret_p2,
        "invalid_ret_p3_condition" => invalid::ret_p3,
        "invalid_pull_l1_condition" => invalid::pull_l1,
        "invalid_pull_l2_condition" => invalid::pull_l2,
        "invalid_rev_r2_condition" => invalid::rev_r2,
        "invalid_mom_m2_condition" => invalid::mom_m2,
        "invalid_evt_e2_condition" => invalid::evt_e2,
        "res1_ready" => zone::res1_ready,
        "res1_occurred_ns" => zone::res1_occurred_ns,
        "res1_lo" => zone::res1_lo,
        "res1_hi" => zone::res1_hi,
        "res1_strength" => zone::res1_strength,
        "res1_id" => zone::res1_id,
        "m15_high_since_judged" => zone::m15_high_since_judged,
        "m5_reclaim_band" => zone::m5_reclaim_band,
        "m5_reclaim_protected" => zone::m5_reclaim_protected,
        "m5_reclaim_protected_failed" => zone::m5_reclaim_protected_failed,
        "pullback_since_last_add_or_tp1" => held::pullback_since_last_add_or_tp1,
        "wide_up_bars_3" => held::wide_up_bars_3,
        "pullback_low_d1" => held::pullback_low_d1,
        "pullback_low_confirmed" => held::pullback_low_confirmed,
        _ => return None,
    };
    Some(
        subjects
            .iter()
            .enumerate()
            .map(|(i, subject)| one(ctx, i, subject))
            .collect(),
    )
}

/// The text of the `feature` owner's reason `code` with `args`. Every code this layer writes is
/// registered (`the_layers_causes_are_registered_reasons` below); one the registry did not hold
/// would be written as its bare code, which the judgment layer refuses to read.
fn reason(code: &str, args: &[(&str, serde_json::Value)]) -> String {
    match Owner::from_id("feature").and_then(|owner| Reason::parse(owner, code)) {
        Some(reason) => ReasonRef {
            reason,
            args: args
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
        }
        .to_string(),
        None => code.to_owned(),
    }
}

/// `INPUT_MISSING{input}`: the producer ran, the row or value is not there.
pub(crate) fn missing(input: &str) -> String {
    reason("INPUT_MISSING", &[("input", input.into())])
}

/// `INPUT_PARTIAL{input}`: there, but short of what the value needs (a lane that does not reach
/// back far enough …).
pub(crate) fn partial(input: &str) -> String {
    reason("INPUT_PARTIAL", &[("input", input.into())])
}

/// The input a timeframe's bars are named by in a cause (`bars_m15` …).
pub(crate) fn lane_input(timeframe: Timeframe) -> String {
    format!("bars_{}", timeframe.code().to_ascii_lowercase())
}

/// `INPUT_NOT_PRODUCED{input}`: its producer did not produce it for this supply (a view read
/// without its rows).
pub(crate) fn not_produced(input: &str) -> String {
    reason("INPUT_NOT_PRODUCED", &[("input", input.into())])
}

/// `INPUT_UNREADABLE{input}`: there, but not readable (a lane out of order …).
pub(crate) fn unreadable(input: &str) -> String {
    reason("INPUT_UNREADABLE", &[("input", input.into())])
}

/// `FEATURE_WARMUP{feature, have, need}`: the input is sound, the bars too few yet.
pub(crate) fn warmup(feature: &str, have: usize, need: usize) -> String {
    reason(
        "FEATURE_WARMUP",
        &[
            ("feature", feature.into()),
            ("have", have.into()),
            ("need", need.into()),
        ],
    )
}

/// `FEATURE_UNDEFINED{feature, why}`: the input is there, the value does not stand.
pub(crate) fn undefined(feature: &str, why: &str) -> String {
    reason(
        "FEATURE_UNDEFINED",
        &[("feature", feature.into()), ("why", why.into())],
    )
}

/// `FEATURE_NOT_BUILT{feature}`: the column's family is not built yet.
pub(crate) fn not_built(feature: &str) -> String {
    reason("FEATURE_NOT_BUILT", &[("feature", feature.into())])
}

/// The input-state cause of a datum of `quality` read from `input`, observed at `observed_ns`
/// (`None` = healthy). A stale datum says from when (`as_of`, 정민님 10-13: a lag names its start).
pub(crate) fn input_state(
    input: &str,
    quality: Quality,
    market: MarketId,
    observed_ns: i64,
) -> Option<String> {
    let code = match quality {
        Quality::Healthy => return None,
        Quality::Degraded => "INPUT_PARTIAL",
        Quality::Stale => {
            return Some(reason(
                "INPUT_STALE",
                &[("input", input.into()), ("as_of", observed_ns.into())],
            ));
        }
        Quality::Missing => "INPUT_MISSING",
        Quality::Conflicted => "INPUT_CONFLICT",
        Quality::Unsupported => {
            return Some(reason(
                "INPUT_UNSUPPORTED",
                &[("input", input.into()), ("market", market.code().into())],
            ));
        }
    };
    Some(reason(code, &[("input", input.into())]))
}

/// `value`'s raw at `scale` (a lane's prices and an anchor's on one scale); a value that does not
/// fit is undefined for `feature`.
pub(crate) fn raw_at(value: Price, scale: u8, feature: &str) -> Result<i64, String> {
    value
        .normalize_to(scale)
        .map(Fixed::raw)
        .map_err(|_| undefined(feature, "price_scale"))
}

/// `value` at `scale`, rounded (half away from zero) — a positive price under `9e15` raw, else
/// none (the host's `to_price`).
pub(crate) fn price_of(value: f64, scale: u8) -> Option<Price> {
    let scaled = (value * 10f64.powi(i32::from(scale))).round();
    if !scaled.is_finite() || scaled <= 0.0 || scaled >= 9.0e15 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let raw = scaled as i64;
    Price::new(raw, scale).ok()
}

/// `a < b` over their common scale; `None` when they do not fit one.
pub(crate) fn less(a: Fixed, b: Fixed) -> Option<bool> {
    let scale = a.scale().max(b.scale());
    Some(a.normalize_to(scale).ok()?.raw() < b.normalize_to(scale).ok()?.raw())
}

#[cfg(test)]
mod tests {
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;
    use stock_reasons::{Owner, ReasonRef};

    /// Every cause this layer writes is a registered reason of the `feature` owner that reads
    /// back to the same text.
    #[test]
    fn the_layers_causes_are_registered_reasons() {
        let mut causes = vec![
            super::missing("bars_d1"),
            super::not_produced("broker_truth"),
            super::partial("bars_d1"),
            super::unreadable("bars_d1"),
            super::warmup("atr_14", 14, 15),
            super::undefined("market_event_age_ns", "event_after_as_of"),
            super::not_built("a_column_before_its_kernel"),
        ];
        for quality in [
            Quality::Degraded,
            Quality::Stale,
            Quality::Missing,
            Quality::Conflicted,
            Quality::Unsupported,
        ] {
            causes.extend(super::input_state("quote", quality, MarketId::Us, 1_000));
        }
        for cause in causes {
            let feature = Owner::from_id("feature").expect("the feature owner");
            let read = ReasonRef::parse_text(feature, &cause).unwrap_or_else(|| panic!("{cause}"));
            assert_eq!(read.to_string(), cause);
        }
        assert_eq!(
            super::warmup("atr_14", 14, 15),
            "FEATURE_WARMUP{feature=atr_14,have=14,need=15}"
        );
    }

    /// Every catalogued column has its family: none answers `FEATURE_NOT_BUILT` (the supply's
    /// answer for a column catalogued before its kernel).
    #[test]
    fn every_catalogued_column_is_built() {
        let sources = crate::sources::Sources::default();
        let made = std::collections::HashMap::new();
        let memo = super::Memo::default();
        let ctx = super::Ctx {
            sources: &sources,
            as_of: 1,
            made: &made,
            memo: &memo,
        };
        for spec in crate::catalogue::CATALOGUE {
            assert!(
                super::make(spec.name, &ctx, &[]).is_some(),
                "{} has no family",
                spec.name
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! Bars and subjects the family tests share.

    use std::collections::BTreeMap;

    use stock_data::bar::Bar;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Price;

    use crate::anchors::{Subject, SubjectAnchors};
    use crate::sources::HeldBar;

    /// One day, ns.
    pub const DAY: i64 = 86_400_000_000_000;
    /// Fifteen minutes, ns.
    pub const M15: i64 = 900_000_000_000;

    /// A KR price.
    pub fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    /// A bar.
    pub fn bar(ts: i64, o: i64, h: i64, l: i64, c: i64, v: i64) -> Bar {
        Bar::new(ts, p(o), p(h), p(l), p(c), v).expect("bar")
    }

    /// `n` flat D1 bars from day `0`, `(bar, end)`.
    pub fn flat_days(n: usize, close: i64) -> Vec<HeldBar> {
        (0..n)
            .map(|i| {
                let ts = i64::try_from(i).expect("i") * DAY;
                (
                    bar(ts, close, close + 10, close - 10, close, 1_000),
                    ts + DAY,
                )
            })
            .collect()
    }

    /// D1 bars along `legs` from `start` (each leg `(to, bars)`, a straight walk of closes), each
    /// opening at the previous close with a 25 wick each side, volume `volume(i)`.
    pub fn walk(start: i64, legs: &[(i64, i64)], volume: impl Fn(usize) -> i64) -> Vec<HeldBar> {
        let mut closes = vec![start];
        for &(to, n) in legs {
            let from = *closes.last().expect("a close");
            for i in 1..=n {
                closes.push(from + (to - from) * i / n);
            }
        }
        closes
            .windows(2)
            .enumerate()
            .map(|(i, pair)| {
                let (open, close) = (pair[0], pair[1]);
                let ts = i64::try_from(i).expect("i") * DAY;
                (
                    bar(
                        ts,
                        open,
                        open.max(close) + 25,
                        open.min(close) - 25,
                        close,
                        volume(i),
                    ),
                    ts + DAY,
                )
            })
            .collect()
    }

    /// A KR lot of instrument `000001` filled at `first`.
    pub fn lot(first: i64) -> Subject {
        Subject {
            market: MarketId::Kr,
            instrument: "000001".into(),
            session: None,
            anchors: SubjectAnchors {
                first_fill_ns: Some(first),
                ..SubjectAnchors::default()
            },
            params: BTreeMap::new(),
            setup: None,
            score: None,
        }
    }
}

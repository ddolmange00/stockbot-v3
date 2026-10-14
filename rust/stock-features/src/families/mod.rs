//! The families that fill the catalogue's columns, one function per column over a subject. A
//! column whose family is not built yet answers `FEATURE_NOT_BUILT{feature=<name>}` (the supply).
//!
//! A cell is a value or the cause it has none — an `INPUT_*` or `FEATURE_*` family code of the
//! reason registry (`stock-reasons` `feature.toml`), written `CODE{arg=value,…}`. A column reading
//! another takes the other's cause where the other has none (the lowest input's cause rises,
//! design §8).

pub(crate) mod invalid;
mod price;
mod session;
mod volatility;
pub mod volume;

use std::collections::HashMap;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;

use crate::anchors::Subject;
use crate::sources::{HeldBar, Sources};

/// One cell's value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    /// A number.
    Number(Fixed),
    /// A truth.
    Bool(bool),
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
        "d1_close" => price::d1_close,
        "atr_14" => volatility::atr_14,
        "vwap_turnover_session" => session::vwap_turnover_session,
        "tick_rvol" => session::tick_rvol,
        "market_event_age_ns" => session::market_event_age_ns,
        "fill_bar_low" => invalid::fill_bar_low,
        "gap_midpoint" => invalid::gap_midpoint,
        "invalid_brk_b2_condition" => invalid::brk_b2,
        "invalid_brkpb_p2_condition" | "invalid_ret_p2_condition" => invalid::pullback_heavy,
        "invalid_ret_p3_condition" => invalid::ret_p3,
        "invalid_pull_l1_condition" => invalid::pull_l1,
        "invalid_pull_l2_condition" => invalid::pull_l2,
        "invalid_rev_r2_condition" => invalid::rev_r2,
        "invalid_mom_m2_condition" => invalid::mom_m2,
        "invalid_evt_e2_condition" => invalid::evt_e2,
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

/// `INPUT_MISSING{input}`: the producer ran, the row or value is not there.
pub(crate) fn missing(input: &str) -> String {
    format!("INPUT_MISSING{{input={input}}}")
}

/// `INPUT_UNREADABLE{input}`: there, but not readable (a lane out of order …).
pub(crate) fn unreadable(input: &str) -> String {
    format!("INPUT_UNREADABLE{{input={input}}}")
}

/// `FEATURE_WARMUP{feature, have, need}`: the input is sound, the bars too few yet.
pub(crate) fn warmup(feature: &str, have: usize, need: usize) -> String {
    format!("FEATURE_WARMUP{{feature={feature},have={have},need={need}}}")
}

/// `FEATURE_UNDEFINED{feature, why}`: the input is there, the value does not stand.
pub(crate) fn undefined(feature: &str, why: &str) -> String {
    format!("FEATURE_UNDEFINED{{feature={feature},why={why}}}")
}

/// The input-state cause of a datum of `quality` read from `input` (`None` = healthy).
pub(crate) fn input_state(input: &str, quality: Quality, market: MarketId) -> Option<String> {
    let code = match quality {
        Quality::Healthy => return None,
        Quality::Degraded => "INPUT_PARTIAL",
        Quality::Stale => "INPUT_STALE",
        Quality::Missing => "INPUT_MISSING",
        Quality::Conflicted => "INPUT_CONFLICT",
        Quality::Unsupported => {
            return Some(format!(
                "INPUT_UNSUPPORTED{{input={input},market={}}}",
                market.code()
            ));
        }
    };
    Some(format!("{code}{{input={input}}}"))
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
        }
    }
}

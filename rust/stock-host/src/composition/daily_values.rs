//! The official traded value of a session whose daily bar carries none —
//! `daily_values.v1` (`stock_domain::canonical::DAILY_VALUES_DATASET`, lead
//! decision 2026-10-05; KR 2026-10-06): what the writers observe beside the
//! bars (US `scripts/ops/backfill_us_values.py`, KIS `HHDFS76240000` `tamt`;
//! KR `scripts/ops/backfill_kr_values.py`, the KRX board's `ACC_TRDVAL`),
//! keyed like them by ticker and session, and how a reader of an official
//! value takes it — the US universe floors (`us_universe_gate.rs`: the
//! runner's gate and the monthly producer), the KR §2 universe gate and its
//! liquidity floor's cohort (`universe_gate.rs`, `liquidity_floor.rs`), the
//! §3-3 grade's KR traded value (`derive_grade.rs`) and the `STRATEGY.md` §6
//! participation ADV (`forecast_inputs::indicator_adv`).
//!
//! # Precedence
//!
//! A bar's own statement is the session's: a positive traded value on the
//! bar, or a bar of no volume and no value (nothing traded — an official 0,
//! `stock_strategy::us_universe`). The book's value gives only a bar of a
//! trade that carries none its official value ([`filled`]); a session
//! without a bar stays without one — the book holds no price. Where the bar
//! and the book both state a session the two are compared ([`Comparison`],
//! [`Disagreements`]): an observation, never a choice between them.
//!
//! # Point in time and reading
//!
//! The book is `stock_lake::daily_values::DailyValueBook` (hoisted there
//! 2026-10-06 so the Python panel bindings read the same rows the same way):
//! a value is read at a knowledge instant — the producer's `known_at`, the
//! gate's decision instant, the sizer's now — when it was knowable by then,
//! and of a session's revisions the highest so knowable. A value is knowable
//! from its `ingested_at_ns` plus [`DAILY_VALUE_ADMISSION_DELAY_NS`], the
//! grace the reference book the gate reads the market cap from admits its
//! rows with (`derive_reference.rs`, lead decision 2026-10-05; the two are
//! held equal at compile time below). [`DailyValueBook::refresh`] reads every
//! `market=<M>/period=<YYYY>` partition of the markets asked whose committed
//! generation moved since it was read: the producer once, the runner at boot
//! and at every daily probe — KR (`KRX_ONLY`, the KRX board's `ACC_TRDVAL`)
//! and US (`CONSOLIDATED`) alike; the basis is the row's, held to its market
//! by the row validator. [`DailyValueBook::stamp`] keys the caches that read
//! it (the §2 KR floor, the §3-3 grade's screens and cross-sections).
//!
//! # The runner's window
//!
//! The runner holds each market's values from [`runner_values_since`] on
//! (`DailyValueBook::refresh_since`, lead 46 2026-10-13 after SB-70's
//! measurement: KR 2023–2026 held 153.6 MiB): [`RUNNER_VALUE_SESSIONS`]
//! sessions before its local today, cut by date. Its readers and how far each
//! reaches back from today (the journal replay starts at today's local
//! midnight, so no replayed instant is older):
//!
//! | reader | oldest session read |
//! |---|---|
//! | the KR §2 liquidity floor (`liquidity_floor.rs`) | `3 × LOOKBACK_SESSIONS` (60) samples ending at the month anchor — the first session of the latest completed session's month, at most 23 sessions before it, itself one before today: 84 |
//! | the KR §2 universe gate (`universe_gate.rs`), the US gate (`us_universe_gate.rs`) | 20 sessions through the latest completed one: 21 |
//! | the §6 participation ADV (`forecast_inputs::indicator_adv`) | `RSI_LOOKBACK_DAYS` (80) calendar days: about 56 |
//! | the §3-3 grade's screen and KR cross-section (`derive_grade.rs`) | each lane's latest completed bar: 1 — a lane whose latest bar is older (a halted name) reads before the window |
//!
//! [`RUNNER_VALUE_SESSIONS`] is the deepest, 84, plus 30 sessions' margin. A
//! read of an earlier session is no value and is counted
//! (`DailyValueBook::before_window_reads`); every daily probe that finds it
//! above 0 reports `DAILY_VALUES_BEFORE_WINDOW` with the count, so a reader
//! that reaches further shows, never a silent miss.

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::bar::Bar;
use stock_data::calendar::MarketCalendar;
use stock_strategy::universe::LOOKBACK_SESSIONS;

pub use stock_data::official_value::bar_value;
pub use stock_lake::daily_values::{DAILY_VALUE_ADMISSION_DELAY_NS, DailyValue, DailyValueBook};

use super::derive_reference::REFERENCE_ADMISSION_DELAY_NS;

// One number for the gate's two books (module doc).
const _: () = assert!(DAILY_VALUE_ADMISSION_DELAY_NS == REFERENCE_ADMISSION_DELAY_NS);

/// Sessions before its local today the runner holds values of (module doc,
/// "The runner's window"): the liquidity floor's `3 × LOOKBACK_SESSIONS`
/// samples, its month anchor up to 23 sessions before the latest completed
/// session, that one before today — 84 — and 30 sessions' margin.
pub const RUNNER_VALUE_SESSIONS: usize = 3 * LOOKBACK_SESSIONS + 23 + 1 + 30;

/// The first session the runner holds of a market on `calendar` at its local
/// `today` (module doc, "The runner's window"): [`RUNNER_VALUE_SESSIONS`]
/// open days before it; `None` when the calendar cannot place one — every
/// session is then held.
pub fn runner_values_since(calendar: &dyn MarketCalendar, today: NaiveDate) -> Option<NaiveDate> {
    let mut day = today;
    for _ in 0..RUNNER_VALUE_SESSIONS {
        day = super::derive_acc::walk(calendar, day, false)?;
    }
    Some(day)
}

/// A comparison whose [`Comparison::delta`] exceeds this disagrees (lead
/// decision 2026-10-05: 0.5 %).
pub const DISAGREEMENT_THRESHOLD: f64 = 0.005;

/// `bar` with `value` as its official traded value, when the bar is of a
/// trade and states none (module doc, "Precedence";
/// `stock_data::official_value::with_official_value`): the value on the bar's
/// price grid — the grid raised to the value's scale when that is finer, each
/// price re-expressed on it exactly. `None` = the bar stands as it is: it
/// states its own value, the value is not positive (a trade of no value is no
/// official value), or no grid holds both exactly.
pub fn filled(bar: &Bar, value: &DailyValue) -> Option<Bar> {
    stock_data::official_value::with_official_value(bar, value.value_raw, value.value_scale)
}

/// A session both its bar and the book state, in money units.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub instrument: String,
    pub session: NaiveDate,
    /// The bar's own official value ([`bar_value`]); 0 for a bar that states
    /// nothing traded.
    pub bar: f64,
    /// The book's.
    pub book: f64,
}

impl Comparison {
    /// `|book − bar| / max(book, bar)`: in `[0, 1]` — a bar that states
    /// nothing traded beside a positive book value is 1 — and 0 when both
    /// are 0.
    pub fn delta(&self) -> f64 {
        let larger = self.bar.max(self.book);
        if larger > 0.0 {
            (self.book - self.bar).abs() / larger
        } else {
            0.0
        }
    }
}

/// The largest disagreement of a read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Worst {
    pub instrument_id: String,
    pub session: NaiveDate,
    pub bar_value: f64,
    pub book_value: f64,
    pub delta: f64,
}

/// The comparisons of a read, as observed (module doc, "Precedence").
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Disagreements {
    /// Sessions compared.
    pub compared: usize,
    /// Of them, those whose delta exceeds [`DISAGREEMENT_THRESHOLD`].
    pub over_threshold: usize,
    /// The largest delta, the first in the order added among equals; `None`
    /// when nothing was compared.
    pub worst: Option<Worst>,
}

impl Disagreements {
    /// Counts one comparison.
    pub fn add(&mut self, comparison: &Comparison) {
        let delta = comparison.delta();
        self.compared += 1;
        if delta > DISAGREEMENT_THRESHOLD {
            self.over_threshold += 1;
        }
        if self.worst.as_ref().is_none_or(|worst| delta > worst.delta) {
            self.worst = Some(Worst {
                instrument_id: comparison.instrument.clone(),
                session: comparison.session,
                bar_value: comparison.bar,
                book_value: comparison.book,
                delta,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::Fixed;

    fn bar(scale: u8, volume: i64, turnover: Option<i64>) -> Bar {
        let p = |raw: i64| Fixed::new(raw, scale).expect("price");
        Bar::with_turnover(
            0,
            p(9_990),
            p(10_020),
            p(9_970),
            p(10_000),
            volume,
            turnover,
        )
        .expect("bar")
    }

    fn value(raw: i64, scale: u8) -> DailyValue {
        DailyValue {
            value_raw: raw,
            value_scale: scale,
            available_at_ns: 0,
            knowable_ns: DAILY_VALUE_ADMISSION_DELAY_NS,
            revision: 0,
            generation: 1,
        }
    }

    #[test]
    fn a_bar_of_a_trade_without_a_value_takes_the_books_on_its_grid() {
        // $20,000,000 at scale 0 onto a bar at price scale 2.
        let with = filled(&bar(2, 200_000, None), &value(20_000_000, 0)).expect("filled");
        assert_eq!(with.turnover(), Some(2_000_000_000));
        assert_eq!(with.price_scale(), 2);
        assert_eq!(with.close(), Fixed::new(10_000, 2).expect("price"));
        assert_eq!(bar_value(&with), Some(20_000_000.0));
        // A finer value raises the grid: every price re-expressed exactly.
        let with = filled(&bar(2, 200_000, None), &value(200_000_005, 1)).expect("filled");
        assert_eq!(with.price_scale(), 2);
        assert_eq!(with.turnover(), Some(2_000_000_050));
        let with = filled(&bar(2, 200_000, None), &value(20_000_000_505, 3)).expect("filled");
        assert_eq!(with.price_scale(), 3);
        assert_eq!(
            (with.open().raw(), with.high().raw(), with.low().raw()),
            (99_900, 100_200, 99_700)
        );
        assert_eq!(with.close(), Fixed::new(100_000, 3).expect("price"));
        assert_eq!(with.turnover(), Some(20_000_000_505));
        assert_eq!(bar_value(&with), Some(20_000_000.505));
        // A trade of no value is no official value.
        assert_eq!(filled(&bar(2, 200_000, None), &value(0, 0)), None);
        assert_eq!(filled(&bar(2, 200_000, Some(0)), &value(0, 0)), None);
        // `Some(0)` beside a trade states no value either: the book's fills it.
        assert!(filled(&bar(2, 200_000, Some(0)), &value(20_000_000, 0)).is_some());
        // No grid holds both: the bar stands as it is.
        assert_eq!(filled(&bar(2, 200_000, None), &value(i64::MAX, 0)), None);
    }

    #[test]
    fn a_bars_own_statement_stands_and_is_compared() {
        // Its own value, and nothing traded, both stand.
        let own = bar(2, 200_000, Some(2_000_000_000));
        assert_eq!(filled(&own, &value(21_000_000, 0)), None);
        assert_eq!(bar_value(&own), Some(20_000_000.0));
        let quiet = bar(2, 0, None);
        assert_eq!(filled(&quiet, &value(21_000_000, 0)), None);
        assert_eq!(bar_value(&quiet), Some(0.0));
        assert_eq!(bar_value(&bar(2, 200_000, None)), None);

        let compare = |instrument: &str, bar: f64, book: f64| Comparison {
            instrument: instrument.to_owned(),
            session: NaiveDate::from_ymd_opt(2026, 9, 14).expect("date"),
            bar,
            book,
        };
        let mut seen = Disagreements::default();
        seen.add(&compare("AGREE", 20_000_000.0, 20_000_000.0));
        // 0.4 % is within the threshold; 1 % is over it.
        seen.add(&compare("NEAR", 20_000_000.0, 20_080_000.0));
        seen.add(&compare("OVER", 20_000_000.0, 20_200_000.0));
        assert_eq!((seen.compared, seen.over_threshold), (3, 1));
        let worst = seen.worst.clone().expect("worst");
        assert_eq!(worst.instrument_id, "OVER");
        assert!((worst.delta - 200_000.0 / 20_200_000.0).abs() < 1e-12);
        // A bar of no trade beside a positive value is the whole of it.
        seen.add(&compare("QUIET", 0.0, 5_000_000.0));
        assert_eq!((seen.compared, seen.over_threshold), (4, 2));
        assert_eq!(seen.worst.as_ref().map(|w| w.delta), Some(1.0));
        assert_eq!(compare("ZERO", 0.0, 0.0).delta(), 0.0);
    }
}

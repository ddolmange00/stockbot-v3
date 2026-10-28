//! The subjects of a tick and their anchors.
//!
//! An anchor is a copy of a value the judgment layer holds (a lot's first fill, its scenario's
//! levels, the band it broke) that a windowed feature starts from (`*_since_fill`, the breakout
//! bar's follow-through, the session the entry filled in). The layer reads the value and nothing
//! else of the state; it never writes it.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::screen::setups::Timing;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::RegimeBucket;

/// One subject of a tick: a held lot or a candidate, of one instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Subject {
    /// The market.
    pub market: MarketId,
    /// The instrument (the venue ticker).
    pub instrument: String,
    /// The extended session a `(lot, session)` subject is of (`KRX_AFTER_MARKET`, `NXT_AFTER`,
    /// `US_PRE`, `US_AFTER` — D7: the sessions overlap and are judged apart); `None` = the
    /// instrument's regular session.
    pub session: Option<String>,
    /// The anchors its windows start from.
    pub anchors: SubjectAnchors,
    /// The package parameters its kernel columns read, by [`params`] key: the axis values the
    /// host resolves for the subject — the same values the judgment layer's parameter columns
    /// carry (one source).
    pub params: BTreeMap<&'static str, i64>,
    /// A candidate's setup (its entry kernels' and its score's); `None` = a held lot.
    pub setup: Option<SetupContext>,
    /// A candidate's score readings; `None` = not read for this supply (a score column then says
    /// `INPUT_MISSING{input=score}`).
    pub score: Option<ScoreInputs>,
}

/// The keys of [`Subject::params`]: lowercase snake strings (the constants' names are Rust's).
pub mod params {
    /// The package's invalidation buffer in bp (`invalidation.buffer_bps`) — PB-RET P3's
    /// `level × (1 − b)`, the setup kernels' confirmation buffer. The host states 0 for a package
    /// without an invalidation policy (the tag's reading); none stated is the package input
    /// missing.
    pub const INVALIDATION_BUFFER_BPS: &str = "invalidation_buffer_bps";
    /// The starter row's band in bp (`plan::starter_band_bp`: the setup timing's archetype cap, a
    /// line limit 0, else the family's chase archetype).
    pub const STARTER_BAND_BP: &str = "starter_band_bp";
    /// The side the starter row approaches `E` from: 0 = below, 1 = above (the axis parameter).
    pub const STARTER_APPROACH: &str = "starter_approach";
    /// The package's hard-stop cushion in ATR, ppm (`hard_stop_cushion_atr_ppm`): the scenario's
    /// ATR is `(X − H)·10⁶ / cushion`.
    pub const CUSHION_PPM: &str = "cushion_ppm";
    /// The rule's chase cap in bp (its entry archetype's `cap_bp`, 0 without one). The layer
    /// takes 0 for a resting limit's table, as the scan does.
    pub const CHASE_BP: &str = "chase_bp";
    /// The bars each side a fractal swing is confirmed by (the ladder spec's `pivot_bars`): the
    /// trail swing low's.
    pub const PIVOT_BARS: &str = "pivot_bars";
}

/// A candidate's setup as the host resolves it from its package and scenario (the scan's
/// `setup_slot` / `mom_slot`): what the entry kernels and the score read besides the scenario's
/// levels ([`SubjectAnchors`]) and the package's parameters ([`params`]). The playbook a kernel or
/// a score runs on is the layer's (the support's, else the pair's, PB-BRK confirmed = PB-BRK-PB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupContext {
    /// The setup pair its structural scope names (`rule.pair_of_scope`): the catalog code and the
    /// pair's own timing; `None` = no pair (a PB-MOM candidate).
    pub pair: Option<(&'static str, Timing)>,
    /// The scope the pair is judged on: `D1` (`D1_SETUP_*`, `STRUCTURE.SETUPS`) or `M15`
    /// (`M15_SETUP_*`, the session's `STRUCTURE.SETUPS_M15`).
    pub scope: Timeframe,
    /// The support scenario's playbook and timing (`playbook::support_of`, codes this build
    /// knows); `None` = the pair's own scenario, or a support of an unknown code (traded as the
    /// pair's).
    pub support: Option<(Playbook, Timing)>,
    /// The scenario is a support's (`coordinates.support()`, whatever its code) — the judgment
    /// layer's `has_support`; the layer's own reads take [`SetupContext::support`].
    pub has_support: bool,
    /// The package pins SETUP_SCENARIO_FACTORY_V2: it arms and fires by the playbook trigger
    /// table.
    pub setup_v2: bool,
    /// The score table set the package pins (`scenario.score_policy_ref`,
    /// `stock_strategy::playbook::score::ScoreTables::of`; none = V1): the tables its cards read.
    pub score_tables: stock_strategy::playbook::score::ScoreTables,
    /// PB-MOM: the momentum anchor's observation (`anchor_observed_at_ns`), UTC ns.
    pub anchor_observed_ns: Option<i64>,
    /// The package discovers from the intraday momentum rank lists (its discovery rule is
    /// `DiscoveryKind::IntradayMomentum`): a candidate without a pair is PB-MOM's, its momentum
    /// anchor observed or not (the planner's `draft_playbook`).
    pub intraday_momentum: bool,
    /// The timeframe the package binds its setup inputs at (`entry.price_tf`, else the trigger
    /// timeframe): the price lane.
    pub price_tf: Timeframe,
}

impl SetupContext {
    /// The timing the candidate fires by: a support scenario's own (TRADING-PIPELINE §7-3), else
    /// its pair's.
    pub fn timing(&self) -> Option<Timing> {
        self.support
            .map(|(_, timing)| timing)
            .or(self.pair.map(|(_, timing)| timing))
    }

    /// The pair's playbook (`playbook::of_pair` on the pair's own timing); PB-MOM for an intraday
    /// momentum package's candidate, which has no pair, anchored or not (the planner's
    /// `draft_playbook`).
    pub fn pair_playbook(&self) -> Option<Playbook> {
        match self.pair {
            Some((setup, timing)) => stock_strategy::playbook::of_pair(setup, timing),
            None => self.intraday_momentum.then_some(Playbook::Mom),
        }
    }
}

/// A candidate's playbook score readings as the host gathers them (`plan::playbook_card`).
#[derive(Clone, Debug, PartialEq)]
pub struct ScoreInputs {
    /// The instrument's regime bucket (02's `regime_bucket`), or why none (`(code, value)`) —
    /// none scores on the base table.
    pub regime: Result<RegimeBucket, (&'static str, u32)>,
    /// `(id, raw)` readings, the runner's then the draft's own; `None` = the producer does not
    /// know.
    pub readings: Vec<(String, Option<f64>)>,
    /// `(id, code, f_ppm)`: rows known as a state.
    pub states: Vec<(String, &'static str, u32)>,
    /// The story items of the candidate's context (`plan/impl/FLOW-1018.md` §1-3: the instrument's
    /// latest knowable `scrin_story` run as `stock_strategy::playbook::story::readings` reads it).
    pub story: stock_strategy::playbook::story::StoryReadings,
}

/// The breakout bar a PB-BRK scenario stands on (`BreakoutBar::Found`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakoutBar {
    /// Its low.
    pub low: Price,
    /// Its end, UTC ns.
    pub end_ns: i64,
}

/// A band and the instant its watch starts: the band the price last broke (the lot's support
/// now), or a held playbook lot's protected zone and when it was taken (FLOW-1018 §1-6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrokenBand {
    /// Its low edge.
    pub lo: Price,
    /// Its high edge.
    pub hi: Price,
    /// When it was broken, UTC ns.
    pub at_ns: i64,
}

/// The judgment layer's values a subject's windows start from (the predicate table's
/// `SubjectAnchors`); `None` = the subject has none (a candidate has no fill).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubjectAnchors {
    /// The lot's first fill, UTC ns.
    pub first_fill_ns: Option<i64>,
    /// The lot's entry session.
    pub entry_date: Option<NaiveDate>,
    /// The lot's stop now (FLOW-1018 §1-8: a held lot's breakout signal counts only with its `X`
    /// over it, `held_brk_setup_fired`).
    pub stop: Option<Price>,
    /// The lot's average price.
    pub avg_price: Option<Price>,
    /// The scenario's `E` at the entry (`InvalidMemory.level`: PB-RET's level, PB-REV's range low).
    pub entry_e: Option<Price>,
    /// The scenario's `X` now.
    pub x: Option<Price>,
    /// The scenario's `H` now.
    pub h: Option<Price>,
    /// When the scenario became ready, UTC ns.
    pub ready_ns: Option<i64>,
    /// When the candidate's setup was detected (the record's creation `occurred_at_ns`), UTC ns.
    pub detected_ns: Option<i64>,
    /// PB-BRK's pivot.
    pub pivot: Option<Price>,
    /// PB-BRK's breakout bar.
    pub breakout_bar: Option<BreakoutBar>,
    /// The band last broken.
    pub broken_band: Option<BrokenBand>,
    /// A held playbook lot's protected zone, taken and not yet used (FLOW-1018 §1-6).
    pub protected_zone: Option<BrokenBand>,
    /// FLOW-1018 §1-7: the instant a held playbook lot's next add counts its pullback from — its
    /// TP1 guard set, or its latest add's fill after that, UTC ns; `None` before the guard.
    pub pyramid_since_ns: Option<i64>,
    /// FIX-1025 H6 (정민님 O16): the instant a held lot's next pyramid add counts its D1 pullback
    /// from — its latest add taken, else its first fill, UTC ns (`pullback_low_d1`).
    pub pullback_from_ns: Option<i64>,
    /// The end of the last M15 bar the zone machine judged, UTC ns.
    pub last_judged_m15_end_ns: Option<i64>,
    /// The entry's cushion `X − H`, raw at the price's scale (the zone machine's, else the entry
    /// structure low less the initial stop).
    pub cushion: Option<i64>,
    /// PB-MOM: the low of the M1 bar the entry filled in, as frozen (`None` before it is — the
    /// `fill_bar_low` column is the value now).
    pub entry_bar_low: Option<Price>,
    /// PB-EVT: the gap's midpoint `(prior close + gap open) / 2`, as frozen (`None` before it is —
    /// the `gap_midpoint` column is the value now).
    pub gap_mid: Option<Price>,
    /// The price the decision event carries (`mark`, `mark_raw`, `mark_actionable`) — one per
    /// event, so the host states it per subject.
    pub decision_price: Option<DecisionPrice>,
    /// A candidate's latest live print on its `E`'s scale (the host's `OHLCV.S1` of the view, of a
    /// quality it may decide on): the playbook table's latest price when it is newer than the
    /// lane's last bar; `None` = none held.
    pub live_print: Option<stock_data::structure::playbook_entry::Tick>,
    /// The scenario's trigger timeframe.
    pub trigger_tf: Option<Timeframe>,
    /// The end of the bar a bar-close decision event is of, UTC ns (`trigger_close` reads that
    /// bar only).
    pub event_bar_end_ns: Option<i64>,
    /// The playbook a held lot is managed by (the runner's `lot_playbook`: its support
    /// scenario's, else its candidate's pair's, PB-MOM for an intraday-momentum lot) — its PM
    /// variant's trail timeframe.
    pub playbook: Option<Playbook>,
    /// FLOW-1018 §1-5: the filings a held lot has trimmed a third on (the exit machine's), left
    /// out of `adverse_reduce_filing` — once per filing.
    pub adverse_reduced: Vec<String>,
}

/// The price a decision event carries: a trade print's price, a completed bar's close at the worse
/// of its capability's and its own quality, an extended session's low.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecisionPrice {
    /// The price.
    pub price: Price,
    /// Its quality.
    pub quality: Quality,
    /// When it was observed, UTC ns (a stale price's cause says from when).
    pub observed_ns: i64,
}

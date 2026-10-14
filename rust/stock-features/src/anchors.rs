//! The subjects of a tick and their anchors.
//!
//! An anchor is a copy of a value the judgment layer holds (a lot's first fill, its scenario's
//! levels, the band it broke) that a windowed feature starts from (`*_since_fill`, the breakout
//! bar's follow-through, the session the entry filled in). The layer reads the value and nothing
//! else of the state; it never writes it.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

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
}

/// The keys of [`Subject::params`].
pub mod params {
    /// The package's invalidation buffer in bp (`invalidation.buffer_bps`) — PB-RET P3's
    /// `level × (1 − b)`. The host states 0 for a package without an invalidation policy (the
    /// tag's reading); none stated is the package input missing.
    pub const INVALIDATION_BUFFER_BPS: &str = "invalidation_buffer_bps";
    /// The starter row's band in bp (`plan::starter_band_bp`: the setup timing's archetype cap, a
    /// line limit 0, else the family's chase archetype).
    pub const STARTER_BAND_BP: &str = "starter_band_bp";
    /// The side the starter row approaches `E` from: 0 = below, 1 = above (the axis parameter).
    pub const STARTER_APPROACH: &str = "starter_approach";
}

/// The breakout bar a PB-BRK scenario stands on (`BreakoutBar::Found`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakoutBar {
    /// Its low.
    pub low: Price,
    /// Its end, UTC ns.
    pub end_ns: i64,
}

/// The band the price last broke — the lot's support now.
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
    /// The lot's stop now.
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
    /// The end of the last M15 bar the zone machine judged, UTC ns.
    pub last_judged_m15_end_ns: Option<i64>,
    /// The ATR the scenario's cushion fixed: `cushion × 10⁶ ÷ hard_stop_cushion_atr_ppm`
    /// (plan.rs `chase_anchor`) — not the live D1 ATR14.
    pub scenario_atr: Option<Price>,
    /// The entry's cushion `X − H`, raw at the price's scale (the zone machine's, else the entry
    /// structure low less the initial stop) — distinct from [`SubjectAnchors::scenario_atr`].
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
    /// The setup rule the scenario stands on.
    pub rule: Option<String>,
    /// The scenario's confirmation timeframe.
    pub confirm_tf: Option<Timeframe>,
    /// The scenario's trigger timeframe.
    pub trigger_tf: Option<Timeframe>,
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

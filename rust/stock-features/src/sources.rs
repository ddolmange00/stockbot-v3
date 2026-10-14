//! The lanes and facts the families read.
//!
//! Filled by whoever owns the lanes: until the bar store moves into this crate (the feature-layer
//! design §11 1-b, after de's S6), the host fills them from its bar store and truth view for the
//! instruments of a tick's subjects; then the layer keeps them itself. The kernels read these
//! slices either way.
//!
//! What a source holds is as the system knows it: a lane's bars completed, available and at the
//! instrument's price scale (the host's `readable_bars`), a session's activity of the session of
//! the supply's instant (the host's session check, until the calendars move here with the lanes).
//! The supply reads a lane only up to its instant ([`crate::AsOf`]): a bar ending after it is not
//! read.

use std::collections::HashMap;

use stock_data::bar::Bar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

/// A completed bar and its end, UTC ns.
pub type HeldBar = (Bar, i64);

/// One instrument's activity in the session of the supply's instant (`SESSION.ACTIVITY`): its
/// totals and its RVOL, at the worse of the fact's and its capability's quality.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionActivity {
    /// The worse of the fact's and its capability's quality.
    pub quality: Quality,
    /// The session's turnover so far (`session_turnover`).
    pub turnover: Option<Fixed>,
    /// The session's volume so far (`session_volume`).
    pub volume: Option<Fixed>,
    /// The session's RVOL (`tick_rvol`).
    pub tick_rvol: Option<Fixed>,
    /// When the fact's values were observed (its `occurred_at_ns`), UTC ns.
    pub observed_ns: i64,
}

/// The lanes and facts of one supply (module doc).
#[derive(Clone, Debug, Default)]
pub struct Sources {
    bars: HashMap<(MarketId, String, Timeframe), Vec<HeldBar>>,
    session_activity: HashMap<(MarketId, String), SessionActivity>,
    market_event_ns: HashMap<(MarketId, String), i64>,
}

impl Sources {
    /// The instrument's completed `timeframe` bars, oldest first.
    pub fn set_bars(
        &mut self,
        market: MarketId,
        instrument: &str,
        timeframe: Timeframe,
        bars: Vec<HeldBar>,
    ) {
        self.bars
            .insert((market, instrument.to_owned(), timeframe), bars);
    }

    /// The instrument's activity in the session of the supply's instant.
    pub fn set_session_activity(
        &mut self,
        market: MarketId,
        instrument: &str,
        activity: SessionActivity,
    ) {
        self.session_activity
            .insert((market, instrument.to_owned()), activity);
    }

    /// The instrument's last material market event, UTC ns (the host's
    /// `InstrumentGates::market_event_ns`, the §17 age axis).
    pub fn set_market_event(&mut self, market: MarketId, instrument: &str, at_ns: i64) {
        self.market_event_ns
            .insert((market, instrument.to_owned()), at_ns);
    }

    /// The instrument's `timeframe` lane, all of it.
    pub(crate) fn bars(
        &self,
        market: MarketId,
        instrument: &str,
        timeframe: Timeframe,
    ) -> Option<&[HeldBar]> {
        self.bars
            .get(&(market, instrument.to_owned(), timeframe))
            .map(Vec::as_slice)
    }

    /// The instrument's session activity.
    pub(crate) fn session_activity(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&SessionActivity> {
        self.session_activity.get(&(market, instrument.to_owned()))
    }

    /// The instrument's last material market event, UTC ns.
    pub(crate) fn market_event_ns(&self, market: MarketId, instrument: &str) -> Option<i64> {
        self.market_event_ns
            .get(&(market, instrument.to_owned()))
            .copied()
    }
}

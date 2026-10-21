//! The extended sessions an order can be sent in, as the broker takes orders
//! (정민님 결정 ⑦ 2026-10-13, lead 46: no new entry outside the regular
//! session, but stops and profit protection hold there).
//!
//! | session | market-local window | source |
//! |---|---|---|
//! | `KRX_AFTER_MARKET` | 16:00–20:00 KST | KRX 애프터마켓, continuous since 2026-09-14 (Samsung Securities notice; KIS order-cash `ORD_DVSN` 41–47) |
//! | `US_PRE` | 04:00–09:30 ET | KIS overseas `order`: 프리마켓 18:00–23:30 KST / DST 17:00–22:30 |
//! | `US_AFTER` | the regular completion – 17:00 ET (EST) / 18:00 ET (EDT) | KIS overseas `order`: 애프터마켓 06:00–07:00 KST / DST 05:00–07:00 — **not** the exchange's 20:00 ET |
//! | `NXT_PRE` | 08:00–08:50 KST | NXT 프리마켓; KIS order-cash `EXCG_ID_DVSN_CD = NXT` (정민님 결정 ⑦ 2026-10-14) |
//! | `NXT_AFTER` | 15:40–20:00 KST | NXT 애프터마켓; as `NXT_PRE` (both from `stock_data::calendar::session`'s `KR_NXT_*`) |
//!
//! Every window is on a trading day of its market's calendar; a date the
//! calendar does not cover or does not trade has none. The windows are the
//! broker's, not the exchange's: the Shadow venue's counterfactual never books
//! a fill the broker could not have taken, and the gap between the KIS US
//! after-market's end and the next pre-market (KST 07:00–10:00 and the night
//! before the pre-market opens) is no window at all — a breach there waits for
//! the next one, its reason stated (`EXT_SESSION_ORDER_UNSUPPORTED`).
//!
//! NXT's pre- and after-market are windows of their own (정민님 2026-10-14 "미장도 똑같은 깊이로",
//! lead 6e D7): the Shadow venue prices an NXT order on NXT's own minutes (`bars_nxt`, a tape of
//! its own beside the instrument's KRX one); KIS 모의투자 takes no NXT order ("모의투자는
//! 대체거래소 거래를 지원하지 않으며", KIS notice 2025-02-25), so a paper lot's breach there
//! waits for the regular session (`AccountGates::extended_orders`). NXT's after-market overlaps
//! KRX's from 16:00: each session's window is its own ([`window`]); [`window_at`] names the
//! first that holds an instant. The 시간외 종가 sessions (05/06) are not here: they sell only at
//! the close they were opened on, a price the regular stop already judged (lead 46 relayed b6's
//! call 2026-10-13).

use chrono::{NaiveDate, Offset, TimeZone};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_execution::OrderSession;

/// The KRX after-market's open and close, KST local minutes.
const KRX_AFTER: (u32, u32) = (16 * 60, 20 * 60);
/// NXT's pre-market, KST local minutes — the KR calendar's own boundaries.
const NXT_PRE: (u32, u32) = (
    stock_data::calendar::session::KR_NXT_PRE_OPEN.minutes_since_midnight() as u32,
    stock_data::calendar::session::KR_PRE_AUCTION.minutes_since_midnight() as u32,
);
/// NXT's after-market, KST local minutes — the KR calendar's own boundaries.
const NXT_AFTER: (u32, u32) = (
    stock_data::calendar::session::KR_NXT_AFTER_OPEN.minutes_since_midnight() as u32,
    stock_data::calendar::session::KR_NXT_AFTER_CLOSE.minutes_since_midnight() as u32,
);
/// The US pre-market's open and close, ET local minutes.
const US_PRE: (u32, u32) = (4 * 60, 9 * 60 + 30);
/// The end of the US after-market KIS takes orders in, ET local minutes:
/// 18:00 under daylight time, 17:00 under standard time.
const US_AFTER_END_EDT: u32 = 18 * 60;
const US_AFTER_END_EST: u32 = 17 * 60;

/// One extended session of one date: when the broker takes orders in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtendedWindow {
    /// The session.
    pub session: OrderSession,
    /// The market-local trading date it belongs to.
    pub date: NaiveDate,
    /// Its first instant, Unix ns.
    pub open_ns: i64,
    /// Its end (exclusive), Unix ns: an order for it expires here.
    pub close_ns: i64,
}

impl ExtendedWindow {
    /// Whether `at_ns` is inside the window.
    pub const fn contains(&self, at_ns: i64) -> bool {
        at_ns >= self.open_ns && at_ns < self.close_ns
    }
}

/// The sessions an order of `market` may be for, regular first.
pub const fn sessions_of(market: MarketId) -> &'static [OrderSession] {
    match market {
        MarketId::Kr => &[
            OrderSession::Regular,
            OrderSession::KrxAfterMarket,
            OrderSession::NxtPre,
            OrderSession::NxtAfter,
        ],
        MarketId::Us => &[
            OrderSession::Regular,
            OrderSession::UsPre,
            OrderSession::UsAfter,
        ],
    }
}

/// `session`'s window on `date`, a trading day of `calendar`; `None` for the
/// regular session, a session of another market, or a date that does not
/// trade (or that the calendar does not cover).
pub fn window(
    calendar: &dyn MarketCalendar,
    session: OrderSession,
    date: NaiveDate,
) -> Option<ExtendedWindow> {
    let market = calendar.market();
    if calendar.is_open_day(date) != Some(true) {
        return None;
    }
    let (open, close) = match (market, session) {
        (MarketId::Kr, OrderSession::KrxAfterMarket) => KRX_AFTER,
        (MarketId::Kr, OrderSession::NxtPre) => NXT_PRE,
        (MarketId::Kr, OrderSession::NxtAfter) => NXT_AFTER,
        (MarketId::Us, OrderSession::UsPre) => US_PRE,
        (MarketId::Us, OrderSession::UsAfter) => {
            // From the regular session's completion (an early close
            // included) to the broker's end, which follows the zone's
            // daylight time on that date.
            let complete = calendar.session_hours(date).ok()?.session_complete;
            let noon = at(market, date, 12 * 60)?;
            let daylight = local_datetime(noon, market_tz(market))
                .offset()
                .fix()
                .local_minus_utc()
                == -4 * 3_600;
            let end = if daylight {
                US_AFTER_END_EDT
            } else {
                US_AFTER_END_EST
            };
            (u32::from(complete.minutes_since_midnight()), end)
        }
        _ => return None,
    };
    Some(ExtendedWindow {
        session,
        date,
        open_ns: at(market, date, open)?,
        close_ns: at(market, date, close)?,
    })
}

/// When KRX starts taking orders for the day's regular session, KST local minutes: the
/// pre-open call (장전 동시호가) from 08:30 — an order placed then joins the 09:00 opening auction.
const KRX_PRE_OPEN_ORDERS: u32 = 8 * 60 + 30;

/// FIX-1021 A3 (정민님 2026-10-21 "시나리오 세우고 주문 걸어두는거"): the window before `date`'s
/// regular open in which the broker takes a `DAY` limit for that regular session — KR from 08:30
/// (the KRX pre-open call), the US from the pre-market's open (KIS takes a regular-session order
/// there) — to the regular open. The order rests for the opening auction; it is a regular-session
/// order ([`OrderSession::Regular`]), its deadline the session's end. `None` on a date that does not
/// trade (or that the calendar does not cover).
pub fn pre_open_window(calendar: &dyn MarketCalendar, date: NaiveDate) -> Option<ExtendedWindow> {
    let market = calendar.market();
    if calendar.is_open_day(date) != Some(true) {
        return None;
    }
    let hours = calendar.session_hours(date).ok()?;
    let open = match market {
        MarketId::Kr => KRX_PRE_OPEN_ORDERS,
        MarketId::Us => u32::from(hours.pre_open.minutes_since_midnight()),
    };
    Some(ExtendedWindow {
        session: OrderSession::Regular,
        date,
        open_ns: at(market, date, open)?,
        close_ns: at(market, date, u32::from(hours.regular_open.minutes_since_midnight()))?,
    })
}

/// Whether `at_ns` lies in its date's [`pre_open_window`].
pub fn in_pre_open_window(calendar: &dyn MarketCalendar, at_ns: i64) -> bool {
    let date = local_datetime(at_ns, market_tz(calendar.market())).date_naive();
    pre_open_window(calendar, date).is_some_and(|window| window.contains(at_ns))
}

/// The extended session whose window holds `at_ns`, if any.
pub fn window_at(calendar: &dyn MarketCalendar, at_ns: i64) -> Option<ExtendedWindow> {
    let market = calendar.market();
    let date = local_datetime(at_ns, market_tz(market)).date_naive();
    sessions_of(market)
        .iter()
        .filter_map(|session| window(calendar, *session, date))
        .find(|window| window.contains(at_ns))
}

/// `minute` (local minutes since midnight) of `date` in `market`'s zone, Unix ns.
fn at(market: MarketId, date: NaiveDate, minute: u32) -> Option<i64> {
    let local = date.and_hms_opt(minute / 60, minute % 60, 0)?;
    market_tz(market)
        .from_local_datetime(&local)
        .single()?
        .timestamp_nanos_opt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use stock_data::calendar::TradingDaySet;

    fn kst(date: NaiveDate, hour: u32, minute: u32) -> i64 {
        at(MarketId::Kr, date, hour * 60 + minute).unwrap()
    }

    #[test]
    fn the_krx_after_market_is_16_to_20_on_a_trading_day_only() {
        let monday = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let sunday = NaiveDate::from_ymd_opt(2026, 10, 11).unwrap();
        let calendar =
            TradingDaySet::kr(BTreeSet::from([monday]), (sunday, monday), "fixture").unwrap();
        let window = window(&calendar, OrderSession::KrxAfterMarket, monday).unwrap();
        assert_eq!(
            (window.open_ns, window.close_ns),
            (kst(monday, 16, 0), kst(monday, 20, 0))
        );
        assert_eq!(window_at(&calendar, kst(monday, 16, 30)), Some(window));
        // NXT's after-market holds 15:40–16:00 alone, then overlaps KRX's (lead 6e D7).
        let nxt_after = super::window(&calendar, OrderSession::NxtAfter, monday).unwrap();
        assert_eq!(
            (nxt_after.open_ns, nxt_after.close_ns),
            (kst(monday, 15, 40), kst(monday, 20, 0))
        );
        assert_eq!(window_at(&calendar, kst(monday, 15, 59)), Some(nxt_after));
        assert!(
            nxt_after.contains(kst(monday, 16, 30)),
            "both open at 16:30"
        );
        let nxt_pre = super::window(&calendar, OrderSession::NxtPre, monday).unwrap();
        assert_eq!(
            (nxt_pre.open_ns, nxt_pre.close_ns),
            (kst(monday, 8, 0), kst(monday, 8, 50))
        );
        assert_eq!(window_at(&calendar, kst(monday, 8, 50)), None);
        assert_eq!(window_at(&calendar, kst(monday, 20, 0)), None);
        assert_eq!(
            super::window(&calendar, OrderSession::KrxAfterMarket, sunday),
            None
        );
        assert_eq!(super::window(&calendar, OrderSession::UsPre, monday), None);
    }

    #[test]
    fn the_us_after_market_ends_when_kis_stops_taking_orders() {
        let summer = NaiveDate::from_ymd_opt(2026, 10, 13).unwrap();
        let winter = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        let calendar = TradingDaySet::new(
            MarketId::Us,
            BTreeSet::from([summer, winter]),
            BTreeSet::new(),
            BTreeSet::new(),
            (summer.pred_opt().unwrap(), winter),
            "fixture",
        )
        .unwrap();
        let et = |date: NaiveDate, minute: u32| at(MarketId::Us, date, minute).unwrap();
        let after = window(&calendar, OrderSession::UsAfter, summer).unwrap();
        assert_eq!(
            (after.open_ns, after.close_ns),
            (et(summer, 16 * 60), et(summer, 18 * 60))
        );
        let after = window(&calendar, OrderSession::UsAfter, winter).unwrap();
        assert_eq!(after.close_ns, et(winter, 17 * 60));
        let pre = window(&calendar, OrderSession::UsPre, summer).unwrap();
        assert_eq!(
            (pre.open_ns, pre.close_ns),
            (et(summer, 4 * 60), et(summer, 9 * 60 + 30))
        );
        // 19:00 ET (08:00 KST): no broker window.
        assert_eq!(window_at(&calendar, et(summer, 19 * 60)), None);
        // FIX-1021 A3: a regular-session DAY limit is taken from the pre-market's open.
        let ahead = pre_open_window(&calendar, summer).unwrap();
        assert_eq!(ahead.session, OrderSession::Regular);
        assert_eq!(
            (ahead.open_ns, ahead.close_ns),
            (et(summer, 4 * 60), et(summer, 9 * 60 + 30))
        );
    }

    /// FIX-1021 A3: KRX takes the day's regular-session orders from 08:30 (the pre-open call)
    /// until the 09:00 open, on a trading day only.
    #[test]
    fn the_krx_pre_open_order_window_is_08_30_to_the_open() {
        let monday = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let sunday = NaiveDate::from_ymd_opt(2026, 10, 11).unwrap();
        let calendar =
            TradingDaySet::kr(BTreeSet::from([monday]), (sunday, monday), "fixture").unwrap();
        let ahead = pre_open_window(&calendar, monday).unwrap();
        assert_eq!(ahead.session, OrderSession::Regular);
        assert_eq!(
            (ahead.open_ns, ahead.close_ns),
            (kst(monday, 8, 30), kst(monday, 9, 0))
        );
        assert!(!in_pre_open_window(&calendar, kst(monday, 8, 29)));
        assert!(in_pre_open_window(&calendar, kst(monday, 8, 30)));
        assert!(in_pre_open_window(&calendar, kst(monday, 8, 59)));
        assert!(!in_pre_open_window(&calendar, kst(monday, 9, 0)));
        assert_eq!(pre_open_window(&calendar, sunday), None);
    }
}

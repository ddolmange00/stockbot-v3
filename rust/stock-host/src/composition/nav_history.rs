//! The account NAV history (`runtime.sqlite` generation 20,
//! `stock-domain/migrations/runtime_nav_point.sql`; owner decision 2026-10-08:
//! one point per session close, kept indefinitely, deposits and withdrawals
//! corrected at their cash-flow time).
//!
//! # What this is not
//!
//! Nothing here decides. Like the display valuation (`valuation.rs`) it is
//! recorded by the runner's display pass for a reader — the portfolio's
//! equity curve and drawdown (`plan/UI.md` P2) — and never read back by the
//! decision side.
//!
//! # When a point is recorded ([`session_close_due`])
//!
//! For each account, the market's latest session whose completion (the
//! calendar's `D1` session interval end) is at or before the pass, **while
//! the next session has not opened yet**: the book then holds the session's
//! close and nothing of the next one. A session the display pass did not see
//! in that window — the runner was down from its close to the next open — is
//! not recorded: a missing date, never a point invented from a later book.
//! Its sealed books stay in `decision_tape_seal`.
//!
//! # What a point holds ([`NavPoint`])
//!
//! * `book_at_cost` = cash + reserved + deployed + open fee basis of the
//!   account's capital ledger at the pass (the portfolio's P1 book);
//! * the external cash flows since the previous point, at their cash-flow
//!   time, and the **flow-adjusted** value `book_at_cost − cumulative flow`,
//!   the series an equity curve and a drawdown compare across deposits and
//!   withdrawals. A Shadow account's opening is immutable
//!   (`execution/runtime.rs` `initialize_account`), so its flows are zero by
//!   construction — stated as [`FLOW_BASIS_OPENING_IMMUTABLE`], not assumed;
//! * the mark-to-market NAV of the same pass's account valuation
//!   (`valuation.rs` `account_row`'s `nav_mark`: cash + reserved + Σ qty ×
//!   mark) only when every open lot had a mark; otherwise none, and the
//!   valuation's own reason.

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;

use super::valuation::ValuationSnapshot;
use crate::execution::CapitalView;

/// The rule a NAV point and its reader follow.
pub const NAV_POINT_RULE_ID: &str = "runtime_nav_point.v1";

/// A Shadow account's opening cannot change: every flow is zero by
/// construction.
pub const FLOW_BASIS_OPENING_IMMUTABLE: &str = "OPENING_IMMUTABLE";

/// How far [`session_close_due`] looks for a session either side of the pass.
const SESSION_SEARCH_DAYS: usize = 14;

/// One account's point at one session close (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NavPoint {
    /// The account.
    pub account_id: String,
    /// Its market's code.
    pub market: String,
    /// The session's market-local trading date.
    pub session_date: NaiveDate,
    /// The session's completion, unix ns.
    pub closed_at_ns: i64,
    /// The pass that recorded it, unix ns.
    pub recorded_at_ns: i64,
    /// `KRW` / `USD`.
    pub currency: String,
    /// The account's money scale.
    pub scale: u8,
    /// The capital ledger's revision read.
    pub account_revision: u64,
    /// cash + reserved + deployed + open fee basis, raw at `scale`.
    pub book_at_cost_raw: i64,
    /// Net external cash flow since the previous point, raw (+ in, − out).
    pub flow_raw: i64,
    /// Every flow up to this point, raw.
    pub cumulative_flow_raw: i64,
    /// `book_at_cost_raw − cumulative_flow_raw`.
    pub flow_adjusted_raw: i64,
    /// Where the flows come from ([`FLOW_BASIS_OPENING_IMMUTABLE`]).
    pub flow_basis: &'static str,
    /// The mark-to-market NAV, a decimal string; `None` = not valued.
    pub valuation_nav: Option<String>,
    /// Why `valuation_nav` is `None`.
    pub valuation_reason: Option<String>,
}

/// The session close a point is due for at `now_ns` (module doc): the date
/// and completion instant of `calendar`'s latest session completed at or
/// before `now_ns`, when the next session has not opened by then. `None`
/// inside a session or once the next one has opened.
///
/// # Errors
///
/// The calendar's refusal, as text.
pub fn session_close_due(
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Result<Option<(NaiveDate, i64)>, String> {
    let today = local_datetime(now_ns, market_tz(calendar.market())).date_naive();
    let interval = |date: NaiveDate| {
        session_interval(Timeframe::D1, calendar, date).map_err(|error| error.to_string())
    };
    let mut closed = None;
    let mut date = today;
    for _ in 0..SESSION_SEARCH_DAYS {
        if let Some(session) = interval(date)?
            && session.end_ns <= now_ns
        {
            closed = Some((date, session.end_ns));
            break;
        }
        let Some(before) = date.pred_opt() else {
            break;
        };
        date = before;
    }
    let Some((closed_date, closed_at_ns)) = closed else {
        return Ok(None);
    };
    let mut next = closed_date;
    for _ in 0..SESSION_SEARCH_DAYS {
        let Some(after) = next.succ_opt() else {
            break;
        };
        next = after;
        if let Some(session) = interval(next)? {
            return Ok((now_ns < session.start_ns).then_some((closed_date, closed_at_ns)));
        }
    }
    // No next session within the search: the close is still the latest.
    Ok(Some((closed_date, closed_at_ns)))
}

/// The point of `view`'s account at `session` (closed at `closed_at_ns`),
/// recorded at `now_ns`, after a previous point whose cumulative flow was
/// `previous_cumulative_flow_raw` (0 for the first), valued by `valuation`'s
/// `ACCOUNT` row when it has a complete one.
///
/// # Errors
///
/// A capital amount off the account's money scale, or a sum outside `i64`.
pub fn nav_point(
    view: &CapitalView,
    session: NaiveDate,
    closed_at_ns: i64,
    now_ns: i64,
    previous_cumulative_flow_raw: i64,
    valuation: &ValuationSnapshot,
) -> Result<NavPoint, String> {
    nav_point_of(
        &view.account_id,
        view.market,
        view.scale,
        view.account_revision,
        [
            view.cash_available,
            view.hard_reserved,
            view.deployed,
            view.open_fee_basis,
        ],
        (session, closed_at_ns, now_ns),
        previous_cumulative_flow_raw,
        valuation,
    )
}

/// [`nav_point`] of a ledger's figures: the account, its market, money scale
/// and revision, and its cash, reserved, deployed and open fee basis; the
/// session, its close and the record instant.
///
/// # Errors
///
/// As [`nav_point`].
#[allow(clippy::too_many_arguments)]
pub fn nav_point_of(
    account_id: &str,
    market: MarketId,
    scale: u8,
    account_revision: u64,
    parts: [Money; 4],
    (session, closed_at_ns, now_ns): (NaiveDate, i64, i64),
    previous_cumulative_flow_raw: i64,
    valuation: &ValuationSnapshot,
) -> Result<NavPoint, String> {
    let mut book: i64 = 0;
    for part in parts {
        if part.scale() != scale {
            return Err(format!(
                "{}: a capital amount at scale {} on a ledger at scale {}",
                account_id,
                part.scale(),
                scale
            ));
        }
        book = book
            .checked_add(part.raw())
            .ok_or_else(|| format!("{}: the book at cost overflows", account_id))?;
    }
    // A Shadow account's opening is immutable: no flow (module doc).
    let flow_raw = 0;
    let cumulative_flow_raw = previous_cumulative_flow_raw
        .checked_add(flow_raw)
        .ok_or_else(|| format!("{}: the cumulative flow overflows", account_id))?;
    let flow_adjusted_raw = book
        .checked_sub(cumulative_flow_raw)
        .ok_or_else(|| format!("{}: the flow-adjusted book overflows", account_id))?;
    let row = valuation
        .rows
        .iter()
        .find(|row| row.scope == "ACCOUNT" && row.subject_id == account_id);
    let (valuation_nav, valuation_reason) = match row.map(|row| &row.doc) {
        None => (None, Some("no account valuation in the pass".to_string())),
        Some(doc) => match doc.get("nav_mark").and_then(|nav| nav.as_str()) {
            Some(nav) => (Some(nav.to_string()), None),
            None => (
                None,
                Some(
                    match doc.get("lots_without_mark").and_then(|n| n.as_u64()) {
                        Some(unmarked) if unmarked > 0 => {
                            format!("{unmarked} lot(s) without a mark at the close")
                        }
                        _ => "the account valuation states no NAV".to_string(),
                    },
                ),
            ),
        },
    };
    Ok(NavPoint {
        account_id: account_id.to_string(),
        market: market.code().to_string(),
        session_date: session,
        closed_at_ns,
        recorded_at_ns: now_ns,
        currency: match market {
            MarketId::Kr => "KRW",
            MarketId::Us => "USD",
        }
        .to_string(),
        scale,
        account_revision,
        book_at_cost_raw: book,
        flow_raw,
        cumulative_flow_raw,
        flow_adjusted_raw,
        flow_basis: FLOW_BASIS_OPENING_IMMUTABLE,
        valuation_nav,
        valuation_reason,
    })
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use stock_data::calendar::us_rules::UsRuleCalendar;

    use super::*;
    use crate::composition::valuation::ValuationRow;

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        Utc.with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .timestamp_nanos_opt()
            .unwrap()
    }

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    /// A point is due between a session's close and the next open — after
    /// the close, overnight, over a weekend — and never inside a session.
    #[test]
    fn a_point_is_due_from_a_close_until_the_next_open() {
        let nyse = UsRuleCalendar::nyse("test").unwrap();
        // Wednesday 2026-10-07 closed 16:00 ET = 20:00Z.
        let close = utc(2026, 10, 7, 20, 0);
        assert_eq!(
            session_close_due(&nyse, utc(2026, 10, 7, 21, 0)),
            Ok(Some((date("2026-10-07"), close)))
        );
        assert_eq!(
            session_close_due(&nyse, close),
            Ok(Some((date("2026-10-07"), close))),
            "at the close itself"
        );
        assert_eq!(
            session_close_due(&nyse, utc(2026, 10, 8, 13, 0)),
            Ok(Some((date("2026-10-07"), close))),
            "before Thursday's 09:30 ET open"
        );
        assert_eq!(
            session_close_due(&nyse, utc(2026, 10, 8, 14, 0)),
            Ok(None),
            "inside Thursday's session"
        );
        assert_eq!(
            session_close_due(&nyse, utc(2026, 10, 7, 19, 0)),
            Ok(None),
            "inside Wednesday's session (Tuesday's close is past its next open)"
        );
        // Friday's close holds over the weekend.
        let friday = utc(2026, 10, 9, 20, 0);
        assert_eq!(
            session_close_due(&nyse, utc(2026, 10, 10, 15, 0)),
            Ok(Some((date("2026-10-09"), friday)))
        );
    }

    fn snapshot(account: &str, doc: serde_json::Value) -> ValuationSnapshot {
        ValuationSnapshot {
            rows: vec![ValuationRow {
                scope: "ACCOUNT",
                subject_id: account.to_string(),
                market: MarketId::Kr,
                doc,
            }],
            ..ValuationSnapshot::default()
        }
    }

    fn money(raw: i64) -> Money {
        Money::new(raw, 0).unwrap()
    }

    /// The book at cost is the ledger's four parts; with the opening
    /// immutable every flow is zero and the flow-adjusted value is the book;
    /// a complete valuation's NAV is taken as stated, an incomplete one is
    /// absent with its reason.
    #[test]
    fn a_point_holds_the_book_its_flows_and_the_valuation_or_why_not() {
        let at = (date("2026-10-08"), 100, 200);
        let parts = [
            money(15_000_000),
            money(500_000),
            money(4_400_000),
            money(10_000),
        ];
        let valued = snapshot(
            "KR-1",
            json!({"nav_mark": "20123456", "lots_without_mark": 0}),
        );
        let point =
            nav_point_of("KR-1", MarketId::Kr, 0, 7, parts, at, 0, &valued).expect("a point");
        assert_eq!(point.book_at_cost_raw, 19_910_000);
        assert_eq!(
            (
                point.flow_raw,
                point.cumulative_flow_raw,
                point.flow_adjusted_raw
            ),
            (0, 0, 19_910_000)
        );
        assert_eq!(point.flow_basis, FLOW_BASIS_OPENING_IMMUTABLE);
        assert_eq!(point.currency, "KRW");
        assert_eq!(point.account_revision, 7);
        assert_eq!(point.valuation_nav.as_deref(), Some("20123456"));
        assert_eq!(point.valuation_reason, None);

        let unmarked = snapshot("KR-1", json!({"nav_mark": null, "lots_without_mark": 2}));
        let point =
            nav_point_of("KR-1", MarketId::Kr, 0, 7, parts, at, 0, &unmarked).expect("a point");
        assert_eq!(point.valuation_nav, None);
        assert_eq!(
            point.valuation_reason.as_deref(),
            Some("2 lot(s) without a mark at the close")
        );
        let none = nav_point_of(
            "KR-1",
            MarketId::Kr,
            0,
            7,
            parts,
            at,
            0,
            &ValuationSnapshot::default(),
        )
        .expect("a point");
        assert_eq!(
            none.valuation_reason.as_deref(),
            Some("no account valuation in the pass")
        );

        // A part off the ledger's scale is refused, not rescaled.
        let mixed = [money(1), Money::new(1, 2).unwrap(), money(0), money(0)];
        assert!(nav_point_of("KR-1", MarketId::Kr, 0, 7, mixed, at, 0, &valued).is_err());
    }
}

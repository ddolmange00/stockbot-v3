//! The KR flows of an instrument as of a decision (SB-64, lead 46 2026-10-13; c2's record-row
//! schema `stock_strategy::playbook::score::RECORD_ROWS`): weight-0 record rows the score inputs
//! state on the decision row — what the foreign, institution and individual investors, the
//! program trading and the short sellers did in the instrument's newest published session.
//! Nothing here scores, gates or sizes; every value it cannot state says why.
//!
//! The feature layer's (FEAT-SCORE-READINGS ③, lead 2026-10-15): moved from the host's
//! `composition/kr_flow.rs` with every row, window and cause unchanged. What the host's books
//! answer arrives as [`KrFlows`] (`Sources::set_kr_flows`, shapes agreed with de): the flows
//! window's newest covered session and the instrument's cell of it, the four feature rows'
//! answers (`LakeInputs::kr_feature`), the margin balances received; the reading of them is here.
//!
//! # The rows
//!
//! | id | value | source |
//! |---|---|---|
//! | `foreign_net_value` · `institution_net_value` · `retail_net_value` | the group's net KRW of the session (the source's own net, `investor_flows.v1` `foreign` · `institution` · `individual`) | lake `investor_flows` (KIS `FHPTJ04160001`, the 18:40 daily job) |
//! | `foreign_net_ratio` · `institution_net_ratio` | that net over the session's official traded value (the session's `D1` bar's own `turnover`) | the same, beside the `D1` lane |
//! | `program_net_value` | the program trading's net KRW of the session, the source's own (`whol_smtn_ntby_tr_pbmn`) | features `kr_pgm_stk` (KIS `FHPPG04650201`) |
//! | `program_net_ratio` | that net over the same row's session traded value (`acml_tr_pbmn`) | the same row |
//! | `short_volume_ratio` | the session's short-sale shares over its volume, both from the one row | features `kr_ssts` (`ssts_cntg_qty`, `acml_vol`, KIS `FHPST04830000`) |
//! | `margin_balance_change_pct` | the margin loan's outstanding shares on the newest knowable trade date over the trade date before it, −1, in percent (shares, so no amount unit is assumed) | lake `credit_balance` (KIS `FHPST04760000`; settlement basis: the newest trade date two sessions back) |
//!
//! # Point in time
//!
//! The flows are read as a live host reads them (`stock_lake::investor_flows`, `FlowReadMode::Live`
//! — the host's window): the session read is the newest one of the last [`FLOW_SESSIONS`]
//! completed sessions the lake **covers** at the instant (≥ 100 tickers), so an instrument without
//! a row there did not trade (`FLOW_NO_TRADE`) or was not ingested (`FLOW_NOT_INGESTED`) — never
//! 0. The features are the newest knowable rows (`LakeInputs::kr_feature`, its admission rule).
//!
//! The margin balances are read by their own receipt: of a trade date's revisions the highest
//! received by the decision, of the trade dates the newest two so knowable. With the source's
//! two-session lag the newest trade date is the third-newest completed session once the day's
//! collection ran, the fourth-newest between the close and that run; older still is
//! `MARGIN_STALE` (how many completed sessions the newest is behind), never a change read off
//! old rows. The host passes [`FLOW_READ_SESSIONS`] sessions for it: the flows window reads the
//! last [`FLOW_SESSIONS`] of them.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::bar::{Bar, scale_factor};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;

use crate::score_inputs::{Missing, Reading};
use crate::sources::{FeatureAnswer, InvestorCell, InvestorFlow, KrFlows, MarginBalances};

/// Record row: the foreign investors' net KRW.
pub const FOREIGN_NET_VALUE: &str = "foreign_net_value";
/// Record row: the institutions' net KRW.
pub const INSTITUTION_NET_VALUE: &str = "institution_net_value";
/// Record row: the individuals' net KRW.
pub const RETAIL_NET_VALUE: &str = "retail_net_value";
/// Record row: the foreign net over the session's traded value.
pub const FOREIGN_NET_RATIO: &str = "foreign_net_ratio";
/// Record row: the institution net over the session's traded value.
pub const INSTITUTION_NET_RATIO: &str = "institution_net_ratio";
/// Record row: the program trading's net KRW.
pub const PROGRAM_NET_VALUE: &str = "program_net_value";
/// Record row: the program's net over the session's traded value.
pub const PROGRAM_NET_RATIO: &str = "program_net_ratio";
/// Record row: the session's short-sale shares over its volume.
pub const SHORT_VOLUME_RATIO: &str = "short_volume_ratio";
/// Record row: the margin loan's outstanding shares' change between the two newest trade dates,
/// in percent.
pub const MARGIN_BALANCE_CHANGE_PCT: &str = "margin_balance_change_pct";

/// Every row this module states, in `RECORD_ROWS` order.
pub const FLOW_RECORD_ROWS: [&str; 9] = [
    FOREIGN_NET_VALUE,
    INSTITUTION_NET_VALUE,
    RETAIL_NET_VALUE,
    FOREIGN_NET_RATIO,
    INSTITUTION_NET_RATIO,
    PROGRAM_NET_VALUE,
    PROGRAM_NET_RATIO,
    SHORT_VOLUME_RATIO,
    MARGIN_BALANCE_CHANGE_PCT,
];

/// Completed sessions the flows window reads back (module doc, "Point in time").
pub const FLOW_SESSIONS: usize = 3;
/// Completed sessions the host's book is given: the flows window's and the one before, the
/// oldest trade date the margin balances may be of (module doc, "Point in time").
pub const FLOW_READ_SESSIONS: usize = FLOW_SESSIONS + 1;
/// `kr_pgm_stk`'s net traded value feature (KRW).
pub const PROGRAM_NET_VALUE_FEATURE: &str = "kr_pgm_stk__whol_smtn_ntby_tr_pbmn";
/// `kr_pgm_stk`'s session traded value feature (KRW, the same row's).
pub const PROGRAM_TRADED_VALUE_FEATURE: &str = "kr_pgm_stk__acml_tr_pbmn";
/// `kr_ssts`'s short-sale shares feature.
pub const SHORT_QTY_FEATURE: &str = "kr_ssts__ssts_cntg_qty";
/// `kr_ssts`'s session volume feature (the same row's).
pub const SHORT_VOLUME_FEATURE: &str = "kr_ssts__acml_vol";

fn missing(code: &'static str, value: i64, detail: impl Into<String>) -> Missing {
    Missing {
        code,
        value,
        detail: detail.into(),
    }
}

/// `YYYYMMDD` of `day`, a cause's number.
fn yyyymmdd(day: NaiveDate) -> i64 {
    day.format("%Y%m%d").to_string().parse().unwrap_or_default()
}

/// The `D1` bar of `session` among `d1` (KR local dates).
fn bar_of(d1: &[Bar], session: NaiveDate) -> Option<&Bar> {
    d1.iter()
        .rev()
        .find(|bar| local_datetime(bar.ts_ns(), market_tz(MarketId::Kr)).date_naive() == session)
}

/// The rows of `ticker` in `market` at `at_ns` (module doc): `flows` what the host's books
/// answered of it, the session's `D1` bar among `d1` (the instrument's completed daily bars).
pub fn readings(
    market: MarketId,
    ticker: &str,
    flows: &KrFlows,
    d1: &[Bar],
    at_ns: i64,
) -> Vec<(&'static str, Reading)> {
    if market != MarketId::Kr {
        let why = missing(
            "FLOW_KR_ONLY",
            1,
            "investor-type, program and short flows are published for KR only",
        );
        return FLOW_RECORD_ROWS
            .iter()
            .map(|id| (*id, Err(why.clone())))
            .collect();
    }
    let mut out = Vec::with_capacity(FLOW_RECORD_ROWS.len());
    out.extend(investor_rows(ticker, &flows.investor, d1));
    let (value, ratio) = program_rows(ticker, &flows.program_net, &flows.program_traded);
    out.push((PROGRAM_NET_VALUE, value));
    out.push((PROGRAM_NET_RATIO, ratio));
    out.push((
        SHORT_VOLUME_RATIO,
        short_ratio(ticker, &flows.short_qty, &flows.short_volume),
    ));
    out.push((
        MARGIN_BALANCE_CHANGE_PCT,
        margin_reading(ticker, &flows.margin, at_ns),
    ));
    out
}

/// The five investor rows (module doc, "The rows").
#[allow(clippy::cast_precision_loss)]
fn investor_rows(
    ticker: &str,
    investor: &InvestorFlow,
    d1: &[Bar],
) -> Vec<(&'static str, Reading)> {
    let ids = [
        FOREIGN_NET_VALUE,
        INSTITUTION_NET_VALUE,
        RETAIL_NET_VALUE,
        FOREIGN_NET_RATIO,
        INSTITUTION_NET_RATIO,
    ];
    let all = |why: Missing| ids.iter().map(|id| (*id, Err(why.clone()))).collect();
    let (session, cell) = match investor {
        InvestorFlow::NoLake => return all(missing("FLOW_NO_LAKE", 1, "no canonical lake named")),
        InvestorFlow::Unreadable(why) => {
            return all(missing("FLOW_LAKE_UNREADABLE", 1, why.clone()));
        }
        InvestorFlow::NotRead => {
            return all(missing(
                "FLOW_NOT_READ",
                1,
                "the flows window was not read yet",
            ));
        }
        InvestorFlow::NotPublished { sessions } => {
            return all(missing(
                "FLOW_NOT_PUBLISHED",
                i64::try_from(sessions.len()).unwrap_or(i64::MAX),
                format!("none of the sessions {sessions:?} is covered by a knowable acquisition"),
            ));
        }
        InvestorFlow::Session { session, cell } => (*session, cell),
    };
    let (foreign, institution, individual) = match cell {
        InvestorCell::Flow {
            foreign,
            institution,
            individual,
        } => (*foreign, *institution, *individual),
        InvestorCell::NoTrade => {
            return all(missing(
                "FLOW_NO_TRADE",
                yyyymmdd(session),
                format!("{ticker} did not trade on {session}"),
            ));
        }
        InvestorCell::Unknown => {
            return all(missing(
                "FLOW_NOT_INGESTED",
                yyyymmdd(session),
                format!("no row of {ticker} on {session} knowable (not asked, or not yet)"),
            ));
        }
    };
    let net = |group: &str| -> Reading {
        let value = match group {
            "foreign" => foreign,
            "institution" => institution,
            _ => individual,
        };
        value.map(|value| value as f64).ok_or_else(|| {
            missing(
                "FLOW_GROUP_BLANK",
                yyyymmdd(session),
                format!("{ticker} {session}: {group} states no net value"),
            )
        })
    };
    let traded: Result<f64, Missing> = match bar_of(d1, session) {
        None => Err(missing(
            "D1_BAR_MISSING",
            yyyymmdd(session),
            format!("{ticker}: no D1 bar of {session} held"),
        )),
        Some(bar) => bar
            .turnover()
            .map(|t| t as f64 / scale_factor(bar.price_scale()))
            .filter(|t| *t > 0.0)
            .ok_or_else(|| {
                missing(
                    "TRADED_VALUE_UNKNOWN",
                    yyyymmdd(session),
                    format!("{ticker} {session}: the D1 bar states no positive traded value"),
                )
            }),
    };
    let ratio = |group: &str| -> Reading { Ok(net(group)? / traded.clone()?) };
    vec![
        (FOREIGN_NET_VALUE, net("foreign")),
        (INSTITUTION_NET_VALUE, net("institution")),
        (RETAIL_NET_VALUE, net("individual")),
        (FOREIGN_NET_RATIO, ratio("foreign")),
        (INSTITUTION_NET_RATIO, ratio("institution")),
    ]
}

/// `program_net_value` and `program_net_ratio` (module doc, "The rows"): the newest knowable
/// `kr_pgm_stk` row's net value, and it over the same row's traded value.
fn program_rows(ticker: &str, net: &FeatureAnswer, traded: &FeatureAnswer) -> (Reading, Reading) {
    let net = net
        .clone()
        .map_err(|(code, why)| missing(code, 1, format!("{PROGRAM_NET_VALUE_FEATURE}: {why}")));
    let ratio = match &net {
        Err(why) => Err(why.clone()),
        Ok((net, net_ts)) => match traded {
            Err((code, why)) => Err(missing(
                *code,
                1,
                format!("{PROGRAM_TRADED_VALUE_FEATURE}: {why}"),
            )),
            Ok((_, traded_ts)) if traded_ts != net_ts => Err(missing(
                "PROGRAM_ROWS_APART",
                1,
                format!("{ticker}: the net value at {net_ts} and the traded value at {traded_ts}"),
            )),
            Ok((traded, _)) if *traded <= 0.0 => Err(missing(
                "PROGRAM_TRADED_VALUE_ZERO",
                1,
                format!("{ticker}: the session traded value is {traded}"),
            )),
            Ok((traded, _)) => Ok(net / traded),
        },
    };
    (net.map(|(net, _)| net), ratio)
}

/// `short_volume_ratio` (module doc, "The rows").
fn short_ratio(ticker: &str, short_qty: &FeatureAnswer, short_volume: &FeatureAnswer) -> Reading {
    let (short, short_ts) = short_qty
        .clone()
        .map_err(|(code, why)| missing(code, 1, format!("{SHORT_QTY_FEATURE}: {why}")))?;
    let (volume, volume_ts) = short_volume
        .clone()
        .map_err(|(code, why)| missing(code, 1, format!("{SHORT_VOLUME_FEATURE}: {why}")))?;
    if short_ts != volume_ts {
        return Err(missing(
            "SHORT_ROWS_APART",
            1,
            format!("{ticker}: the short shares at {short_ts} and the volume at {volume_ts}"),
        ));
    }
    if volume <= 0.0 {
        return Err(missing(
            "SHORT_VOLUME_ZERO",
            1,
            format!("{ticker}: the session volume is {volume}"),
        ));
    }
    Ok(short / volume)
}

/// `margin_balance_change_pct` (module doc, "Point in time").
#[allow(clippy::cast_precision_loss)]
fn margin_reading(ticker: &str, margin: &MarginBalances, at_ns: i64) -> Reading {
    let (sessions, points) = match margin {
        MarginBalances::NoLake => {
            return Err(missing("MARGIN_NO_LAKE", 1, "no canonical lake named"));
        }
        MarginBalances::Unreadable(why) => {
            return Err(missing("MARGIN_LAKE_UNREADABLE", 1, why.clone()));
        }
        MarginBalances::NotRead => {
            return Err(missing(
                "MARGIN_NOT_READ",
                1,
                "the margin balances were not read yet",
            ));
        }
        MarginBalances::Read { sessions, points } => (sessions, points),
    };
    // Of each trade date the highest revision received by `at_ns`; the newest two dates.
    let mut known: BTreeMap<NaiveDate, crate::sources::MarginPoint> = BTreeMap::new();
    for point in points {
        if point.available_ns <= at_ns {
            known.insert(point.deal_date, *point);
        }
    }
    let mut newest = known.values().rev();
    let Some(last) = newest.next().copied() else {
        return Err(missing(
            "MARGIN_NOT_COLLECTED",
            1,
            format!("no credit balance row of {ticker} knowable (not asked, or not yet)"),
        ));
    };
    if let (Some(oldest), Some(newest_session)) = (sessions.first(), sessions.last())
        && last.deal_date < *oldest
    {
        return Err(missing(
            "MARGIN_STALE",
            yyyymmdd(last.deal_date),
            format!(
                "{ticker}: the newest knowable trade date {} is more than {} completed sessions \
                 behind {newest_session} (two the source's lag, one the evening before its run)",
                last.deal_date,
                sessions.len().saturating_sub(1)
            ),
        ));
    }
    let Some(prior) = newest.next().copied() else {
        return Err(missing(
            "MARGIN_ONE_DATE",
            yyyymmdd(last.deal_date),
            format!("{ticker}: only {} is knowable", last.deal_date),
        ));
    };
    let (Some(now), Some(then)) = (last.balance_qty, prior.balance_qty) else {
        return Err(missing(
            "MARGIN_BALANCE_BLANK",
            yyyymmdd(last.deal_date),
            format!(
                "{ticker}: the outstanding shares of {} or {} are blank",
                prior.deal_date, last.deal_date
            ),
        ));
    };
    if then <= 0 {
        return Err(missing(
            "MARGIN_BALANCE_ZERO_BEFORE",
            yyyymmdd(prior.deal_date),
            format!(
                "{ticker}: no outstanding shares on {} ({then}); {} holds {now}",
                prior.deal_date, last.deal_date
            ),
        ));
    }
    Ok((now - then) as f64 / then as f64 * 100.0)
}

#[cfg(test)]
mod tests {
    use stock_domain::numeric::Price;

    use super::*;
    use crate::sources::MarginPoint;

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("a date")
    }

    /// No features lake: the host's `LakeInputs::kr_feature` answer for every feature row.
    fn no_features() -> FeatureAnswer {
        Err(("FEATURES_NO_LAKE", "no canonical lake named".to_owned()))
    }

    /// The flows of a ticker on 2026-10-12 (a covered session) as the host's window answers it:
    /// 005930 foreign +3e9, institution −1e9, individual −2e9 KRW; 000660 did not trade.
    fn flows(cell: InvestorCell) -> KrFlows {
        KrFlows {
            investor: InvestorFlow::Session {
                session: day("2026-10-12"),
                cell,
            },
            program_net: no_features(),
            program_traded: no_features(),
            short_qty: no_features(),
            short_volume: no_features(),
            margin: MarginBalances::NoLake,
        }
    }

    /// The session's D1 bar: 09:00 KST label, 6e10 KRW traded, 1e6 shares.
    fn d1() -> Vec<Bar> {
        let price = Price::new(60_000, 0).expect("a price");
        let label = day("2026-10-12")
            .and_hms_opt(0, 0, 0)
            .expect("midnight UTC is 09:00 KST")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns");
        vec![
            Bar::with_turnover(
                label,
                price,
                price,
                price,
                price,
                1_000_000,
                Some(60_000_000_000),
            )
            .expect("a bar"),
        ]
    }

    fn of<'r>(rows: &'r [(&'static str, Reading)], id: &str) -> &'r Reading {
        &rows.iter().find(|(row, _)| *row == id).expect("a row").1
    }

    /// The host's `the_flows_of_the_newest_covered_session_and_why_not`: the investor values and
    /// ratios of the newest covered session, the uncollected rows with their causes, the
    /// features' without a features lake; a name that did not trade says so; the rows are c2's
    /// record rows, in their order.
    #[test]
    fn the_flows_of_the_newest_covered_session_and_why_not() {
        let traded = flows(InvestorCell::Flow {
            foreign: Some(3_000_000_000),
            institution: Some(-1_000_000_000),
            individual: Some(-2_000_000_000),
        });
        let rows = readings(MarketId::Kr, "005930", &traded, &d1(), i64::MAX);
        assert_eq!(
            rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            FLOW_RECORD_ROWS
        );
        assert_eq!(of(&rows, FOREIGN_NET_VALUE).clone().ok(), Some(3e9));
        assert_eq!(of(&rows, RETAIL_NET_VALUE).clone().ok(), Some(-2e9));
        assert_eq!(of(&rows, INSTITUTION_NET_VALUE).clone().ok(), Some(-1e9));
        assert_eq!(of(&rows, FOREIGN_NET_RATIO).clone().ok(), Some(0.05));
        let code = |id: &str| of(&rows, id).clone().err().map(|why| why.code);
        assert_eq!(code(PROGRAM_NET_VALUE), Some("FEATURES_NO_LAKE"));
        assert_eq!(code(MARGIN_BALANCE_CHANGE_PCT), Some("MARGIN_NO_LAKE"));
        assert_eq!(code(SHORT_VOLUME_RATIO), Some("FEATURES_NO_LAKE"));
        assert_eq!(code(PROGRAM_NET_RATIO), Some("FEATURES_NO_LAKE"));
        // A covered session without the name's row: it did not trade, never 0.
        let quiet = readings(
            MarketId::Kr,
            "000660",
            &flows(InvestorCell::NoTrade),
            &d1(),
            i64::MAX,
        );
        let why = of(&quiet, FOREIGN_NET_VALUE).clone().expect_err("no trade");
        assert_eq!((why.code, why.value), ("FLOW_NO_TRADE", 20_261_012));
        // A US name: KR only.
        let us = readings(MarketId::Us, "AAPL", &traded, &[], i64::MAX);
        assert!(us.iter().all(|(_, reading)| {
            reading
                .as_ref()
                .err()
                .is_some_and(|why| why.code == "FLOW_KR_ONLY")
        }));
    }

    /// The host's `the_margin_change_reads_what_was_received_by_the_decision`: the change between
    /// the two newest trade dates received by the decision, each at its highest revision so
    /// received; a restatement received later is not read before it; one date, a blank, a zero
    /// base and a stale newest date say why.
    #[test]
    fn the_margin_change_reads_what_was_received_by_the_decision() {
        let point = |deal: &str, revision: u32, available_ns: i64, qty: Option<i64>| MarginPoint {
            deal_date: day(deal),
            revision,
            available_ns,
            balance_qty: qty,
        };
        // The runner's four: 10-13 closed, its evening run not yet in — 10-07 is the newest
        // trade date due, 10-08 once it ran.
        let sessions = vec![
            day("2026-10-07"),
            day("2026-10-08"),
            day("2026-10-12"),
            day("2026-10-13"),
        ];
        let points: BTreeMap<&str, Vec<MarginPoint>> = BTreeMap::from([
            (
                "005930",
                vec![
                    point("2026-10-07", 0, 10, Some(1_000)),
                    point("2026-10-08", 0, 10, Some(1_100)),
                    // The next day's fetch restated 10-08.
                    point("2026-10-08", 1, 20, Some(1_200)),
                ],
            ),
            ("000660", vec![point("2026-10-08", 0, 10, Some(5))]),
            (
                "035420",
                vec![
                    point("2026-10-07", 0, 10, Some(0)),
                    point("2026-10-08", 0, 10, Some(7)),
                ],
            ),
            (
                "051910",
                vec![
                    point("2026-10-02", 0, 10, Some(1)),
                    point("2026-10-06", 0, 10, Some(2)),
                ],
            ),
            (
                "105560",
                vec![
                    point("2026-10-06", 0, 10, Some(4)),
                    point("2026-10-07", 0, 10, Some(5)),
                ],
            ),
        ]);
        let read = |ticker: &str, at_ns: i64| {
            let margin = MarginBalances::Read {
                sessions: sessions.clone(),
                points: points.get(ticker).cloned().unwrap_or_default(),
            };
            margin_reading(ticker, &margin, at_ns)
        };
        let pct = |reading: Reading| reading.expect("a change");
        assert!((pct(read("005930", 15)) - 10.0).abs() < 1e-9);
        assert!((pct(read("005930", 25)) - 20.0).abs() < 1e-9);
        let code = |reading: Reading| reading.expect_err("not stated").code;
        assert_eq!(code(read("005930", 5)), "MARGIN_NOT_COLLECTED");
        assert_eq!(code(read("000660", 15)), "MARGIN_ONE_DATE");
        assert_eq!(code(read("035420", 15)), "MARGIN_BALANCE_ZERO_BEFORE");
        let stale = read("051910", 15).expect_err("stale");
        assert_eq!((stale.code, stale.value), ("MARGIN_STALE", 20_261_006));
        // Between the close and the evening run: the day before is due, not stale.
        assert!((pct(read("105560", 15)) - 25.0).abs() < 1e-9);
        assert_eq!(code(read("068270", 15)), "MARGIN_NOT_COLLECTED");
    }
}

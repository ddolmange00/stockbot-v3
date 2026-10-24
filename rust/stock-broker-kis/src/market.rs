//! Which KIS paper account a client talks to: the KR (국내주식) account or the
//! US (해외주식) account, each with its own app key, env file and service.
//!
//! The market is the one switch that chooses the order and query paths, their
//! TR ids, the request bodies, the balance/cash/row queries and the notice TR
//! with its decoder (`order`, `inquiry`, `notice`, `net`). Nothing here guesses
//! a market from a symbol: the caller declares it.

use serde::Serialize;

use crate::tr;

/// The paper account's market.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum PaperMarket {
    /// KRX cash equity: `order-cash`, `VTTC*`, notice `H0STCNI9`.
    Kr,
    /// US equity on NASD/NYSE/AMEX: overseas `order`, `VTTT*`/`VTTS*`,
    /// notice `H0GSCNI9`.
    Us,
}

impl PaperMarket {
    /// `KR` / `US`.
    pub const fn code(self) -> &'static str {
        match self {
            PaperMarket::Kr => "KR",
            PaperMarket::Us => "US",
        }
    }

    /// The execution-notice TR this market's account subscribes.
    pub const fn notice_tr(self) -> &'static str {
        match self {
            PaperMarket::Kr => tr::TR_NOTICE_PAPER,
            PaperMarket::Us => tr::TR_NOTICE_US_PAPER,
        }
    }

    /// The balance TR (for a status line naming where holdings came from).
    pub const fn balance_tr(self) -> &'static str {
        match self {
            PaperMarket::Kr => tr::TR_INQUIRE_BALANCE,
            PaperMarket::Us => tr::TR_US_INQUIRE_BALANCE,
        }
    }

    /// The buying-power TR.
    pub const fn buying_power_tr(self) -> &'static str {
        match self {
            PaperMarket::Kr => tr::TR_INQUIRE_PSBL_ORDER,
            PaperMarket::Us => tr::TR_US_INQUIRE_PSAMOUNT,
        }
    }

    /// The market's local date (`YYYYMMDD`) at the wall instant `at_ns`: KST
    /// for KR, New York (daylight saving included) for US — the date today's
    /// order rows are asked by (`VTTS3035R` "현지시각 기준").
    pub fn local_date(self, at_ns: i64) -> Option<String> {
        let at = chrono::DateTime::from_timestamp(
            at_ns.div_euclid(1_000_000_000),
            u32::try_from(at_ns.rem_euclid(1_000_000_000)).ok()?,
        )?;
        Some(
            match self {
                PaperMarket::Kr => at.with_timezone(&chrono_tz::Asia::Seoul).format("%Y%m%d"),
                PaperMarket::Us => at
                    .with_timezone(&chrono_tz::America::New_York)
                    .format("%Y%m%d"),
            }
            .to_string(),
        )
    }

    /// The daily order-row TR (KR `VTTC0081R`, US `VTTS3035R`).
    pub const fn order_rows_tr(self) -> &'static str {
        match self {
            PaperMarket::Kr => tr::TR_INQUIRE_DAILY_CCLD_INNER,
            PaperMarket::Us => tr::TR_US_INQUIRE_CCNL,
        }
    }
}

/// A US exchange of the overseas order body (`OVRS_EXCG_CD`): the three the US
/// TR ids take (`order/order.py:50`, `:112`, `:129`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum OverseasExchange {
    /// `NASD` 나스닥.
    Nasd,
    /// `NYSE` 뉴욕.
    Nyse,
    /// `AMEX` 아멕스.
    Amex,
}

impl OverseasExchange {
    /// The three, in the order a whole US balance is asked.
    pub const ALL: [OverseasExchange; 3] = [
        OverseasExchange::Nasd,
        OverseasExchange::Nyse,
        OverseasExchange::Amex,
    ];

    /// The `OVRS_EXCG_CD` value.
    pub const fn code(self) -> &'static str {
        match self {
            OverseasExchange::Nasd => "NASD",
            OverseasExchange::Nyse => "NYSE",
            OverseasExchange::Amex => "AMEX",
        }
    }

    /// `NASD`/`NYSE`/`AMEX` exactly; anything else is `None` (never guessed).
    pub fn parse(code: &str) -> Option<OverseasExchange> {
        match code {
            "NASD" => Some(OverseasExchange::Nasd),
            "NYSE" => Some(OverseasExchange::Nyse),
            "AMEX" => Some(OverseasExchange::Amex),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchanges_parse_exactly_and_markets_name_their_trs() {
        for exchange in OverseasExchange::ALL {
            assert_eq!(OverseasExchange::parse(exchange.code()), Some(exchange));
        }
        for bad in ["nasd", "NAS", "NYS", "AMS", "", "NASDAQ"] {
            assert_eq!(OverseasExchange::parse(bad), None, "{bad}");
        }
        assert_eq!(PaperMarket::Kr.notice_tr(), "H0STCNI9");
        assert_eq!(PaperMarket::Us.notice_tr(), "H0GSCNI9");
        assert_eq!(PaperMarket::Us.buying_power_tr(), "VTTS3007R");
        assert_eq!(PaperMarket::Us.order_rows_tr(), "VTTS3035R");
        assert_eq!(PaperMarket::Kr.balance_tr(), "VTTC8434R");
    }
}

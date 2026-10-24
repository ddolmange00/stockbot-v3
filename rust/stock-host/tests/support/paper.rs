//! A scripted KIS paper broker for the paper-venue goldens: the I/O the venue
//! talks to (`PaperBrokerIo`), with no network and no credential file.
//!
//! It holds a paper account number the way the real service does and builds
//! every order body with the crate's own request builder, so a golden can see
//! the account number on the wire and look for it everywhere else.
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use stock_broker_kis::config::PaperAccount;
use stock_broker_kis::inquiry::{
    BalanceSummary, BuyingPower, DailyCcldRow, Holding, UsBuyingPower, UsCashRow, UsPresentBalance,
};
use stock_broker_kis::net::service::{
    AccountCache, LateAnswer, NoticeStatus, SendAnswer, Stamped, StampedNotice,
};
use stock_broker_kis::net::{Balance, DailyCcld};
use stock_broker_kis::notice::{ExecutionNotice, NoticeKind};
use stock_broker_kis::order::{
    CashOrder, RvseCnclOrder, UsCancelOrder, UsOrder, cash_order_request, rvsecncl_request,
    us_cancel_request, us_order_request,
};
use stock_broker_kis::value::KisDecimal;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_execution::{PaperVenue, PaperVenueAuthority};
use stock_host::execution::kis_venue::{
    ContestDefinition, ContestUniverse, KisPaperVenue, KisPaperVenueConfig, PaperBrokerIo,
    PaperCostSchedule,
};

/// The paper account number the scripted broker holds (never in execd's files).
pub const PAPER_CANO: &str = "50123456";

/// A one-index contest of one code, for the goldens.
pub const ONE_CODE: ContestDefinition = ContestDefinition {
    contest_id: "golden_contest",
    base_date: "2026-09-21",
    indexes: &[("KOSPI200", 1)],
};

#[derive(Default)]
pub struct IoState {
    /// Every order body sent, as it went on the wire.
    pub sent: Vec<String>,
    pub answers: VecDeque<SendAnswer>,
    pub rvse_sent: Vec<String>,
    pub rvse_answers: VecDeque<SendAnswer>,
    /// Every US order sent, `(TR id, body)` (`answers` answers them too).
    pub us_sent: Vec<(String, String)>,
    /// Every US cancel sent, `(TR id, body)` (`rvse_answers` answers them
    /// too).
    pub us_cancel_sent: Vec<(String, String)>,
    pub cache: AccountCache,
    pub notices: Vec<StampedNotice>,
    pub status: NoticeStatus,
    pub late: Vec<LateAnswer>,
    pub ccld_requests: Vec<String>,
    /// The credentials say `KIS_PAPER_SUBMIT=0`: the I/O answers that it
    /// cannot send, as `PaperService::order_capable` does.
    pub submit_off: bool,
}

#[derive(Clone, Default)]
pub struct FakeIo(pub Arc<Mutex<IoState>>);

impl FakeIo {
    pub fn state(&self) -> MutexGuard<'_, IoState> {
        self.0.lock().unwrap()
    }

    /// A healthy broker as of `at_ns`: buying power and deposit stated, today's
    /// order rows read (none working — the open-orders read, FIX-1025 A5), the
    /// notice channel continuous since `0`, `held` shares of 005930.
    pub fn healthy(&self, at_ns: i64, orderable: i64, held: u64) {
        let mut state = self.state();
        state.cache.buying_power = Some(Stamped {
            value: buying_power(orderable),
            at_ns,
        });
        state.cache.balance = Some(Stamped {
            value: balance(orderable, held),
            at_ns,
        });
        state.cache.today_orders = Some(Stamped {
            value: (
                stock_host::execution::kis_venue::market_date(MarketId::Kr, at_ns),
                DailyCcld::default(),
            ),
            at_ns,
        });
        state.cache.balance_failed = None;
        state.cache.orders_failed = None;
        state.status = NoticeStatus {
            enabled: true,
            connected: true,
            continuous_since_ns: Some(0),
            sessions: 1,
            undecodable: 0,
            foreign: 0,
            last_error: None,
            last_break: None,
            refused: None,
        };
    }

    /// A healthy US broker as of `at_ns`: `orderable` USD to spend
    /// (`VTTS3007R`), `deposit` USD on deposit (`VTRP6504R`), the notice
    /// channel continuous since `0`, `held` shares of `symbol` on the
    /// balance.
    pub fn healthy_us(&self, at_ns: i64, orderable: &str, deposit: &str, symbol: &str, held: u64) {
        self.healthy(at_ns, 0, 0);
        let mut state = self.state();
        state.cache.buying_power = None;
        state.cache.today_orders = Some(Stamped {
            value: (
                stock_host::execution::kis_venue::market_date(MarketId::Us, at_ns),
                DailyCcld::default(),
            ),
            at_ns,
        });
        state.cache.us_buying_power = Some(Stamped {
            value: us_buying_power(orderable),
            at_ns,
        });
        state.cache.us_present_balance = Some(Stamped {
            value: us_present_balance(deposit),
            at_ns,
        });
        let mut balance = balance(0, 0);
        balance.summary = None;
        if held > 0 {
            balance.holdings.push(Holding {
                pdno: symbol.to_string(),
                name: symbol.to_string(),
                hldg_qty: Some(held),
                ord_psbl_qty: Some(held),
                thdt_buy_qty: None,
                thdt_sll_qty: None,
                pchs_avg_pric: None,
                prpr: None,
                evlu_amt: None,
                pchs_amt: None,
                evlu_pfls_amt: None,
                evlu_pfls_rt: None,
            });
        }
        state.cache.balance = Some(Stamped {
            value: balance,
            at_ns,
        });
    }

    pub fn push_answer(&self, answer: SendAnswer) {
        self.state().answers.push_back(answer);
    }

    pub fn push_notice(&self, notice: ExecutionNotice, received_at_ns: i64) {
        self.state().notices.push(StampedNotice {
            notice,
            received_at_ns,
        });
    }
}

impl PaperBrokerIo for FakeIo {
    fn submit_cash(&mut self, order: CashOrder, _wait: Duration) -> SendAnswer {
        let account = PaperAccount::new(PAPER_CANO, "01").unwrap();
        let body = cash_order_request(&account, &order)
            .unwrap()
            .body()
            .to_string();
        let mut state = self.state();
        state.sent.push(body);
        state
            .answers
            .pop_front()
            .unwrap_or(SendAnswer::Withdrawn { request: 0 })
    }

    fn submit_rvsecncl(&mut self, order: RvseCnclOrder, _wait: Duration) -> SendAnswer {
        let account = PaperAccount::new(PAPER_CANO, "01").unwrap();
        let body = rvsecncl_request(&account, &order)
            .unwrap()
            .body()
            .to_string();
        let mut state = self.state();
        state.rvse_sent.push(body);
        state
            .rvse_answers
            .pop_front()
            .unwrap_or(SendAnswer::Withdrawn { request: 0 })
    }

    fn submit_us(&mut self, order: UsOrder, _wait: Duration) -> SendAnswer {
        let account = PaperAccount::new(PAPER_CANO, "01").unwrap();
        let request = us_order_request(&account, &order).unwrap();
        let mut state = self.state();
        state
            .us_sent
            .push((request.tr_id().to_string(), request.body().to_string()));
        state
            .answers
            .pop_front()
            .unwrap_or(SendAnswer::Withdrawn { request: 0 })
    }

    fn submit_us_cancel(&mut self, order: UsCancelOrder, _wait: Duration) -> SendAnswer {
        let account = PaperAccount::new(PAPER_CANO, "01").unwrap();
        let request = us_cancel_request(&account, &order).unwrap();
        let mut state = self.state();
        state
            .us_cancel_sent
            .push((request.tr_id().to_string(), request.body().to_string()));
        state
            .rvse_answers
            .pop_front()
            .unwrap_or(SendAnswer::Withdrawn { request: 0 })
    }

    fn account_cache(&self) -> AccountCache {
        self.state().cache.clone()
    }

    fn drain_notices(&mut self) -> Vec<StampedNotice> {
        std::mem::take(&mut self.state().notices)
    }

    fn notice_status(&self) -> NoticeStatus {
        self.state().status.clone()
    }

    fn take_late_answers(&mut self) -> Vec<LateAnswer> {
        std::mem::take(&mut self.state().late)
    }

    fn request_daily_ccld(&mut self, trade_date: &str) {
        self.state().ccld_requests.push(trade_date.to_string());
    }

    fn order_capable(&self) -> Result<(), String> {
        if self.state().submit_off {
            return Err(stock_broker_kis::error::KisError::SubmitDisabled.to_string());
        }
        Ok(())
    }
}

pub fn decimal(text: &str) -> KisDecimal {
    KisDecimal::parse(text).unwrap()
}

pub fn buying_power(orderable: i64) -> BuyingPower {
    BuyingPower {
        ord_psbl_cash: Some(decimal(&orderable.to_string())),
        nrcvb_buy_amt: None,
        nrcvb_buy_qty: None,
        max_buy_amt: None,
        max_buy_qty: None,
        psbl_qty_calc_unpr: None,
        msg_cd: "20310000".to_string(),
    }
}

/// A US buying-power answer of `orderable` USD.
pub fn us_buying_power(orderable: &str) -> UsBuyingPower {
    UsBuyingPower {
        tr_crcy_cd: "USD".to_string(),
        ord_psbl_frcr_amt: Some(decimal(orderable)),
        ovrs_ord_psbl_amt: None,
        frcr_ord_psbl_amt1: None,
        max_ord_psbl_qty: None,
        ovrs_max_ord_psbl_qty: None,
        ord_psbl_qty: None,
        exrt: None,
        msg_cd: "0".to_string(),
    }
}

/// A US present balance of `deposit` USD on deposit.
pub fn us_present_balance(deposit: &str) -> UsPresentBalance {
    UsPresentBalance {
        pages: 1,
        holdings: Vec::new(),
        cash: vec![UsCashRow {
            crcy_cd: "USD".to_string(),
            frcr_dncl_amt_2: Some(decimal(deposit)),
            frcr_drwg_psbl_amt_1: None,
            frcr_buy_amt_smtl: None,
            frcr_sll_amt_smtl: None,
        }],
        totals: None,
        msg_cd: "0".to_string(),
    }
}

pub fn balance(deposit: i64, held: u64) -> Balance {
    Balance {
        pages: 1,
        holdings: if held == 0 {
            Vec::new()
        } else {
            vec![Holding {
                pdno: "005930".to_string(),
                name: "삼성전자".to_string(),
                hldg_qty: Some(held),
                ord_psbl_qty: Some(held),
                thdt_buy_qty: None,
                thdt_sll_qty: None,
                pchs_avg_pric: None,
                prpr: None,
                evlu_amt: None,
                pchs_amt: None,
                evlu_pfls_amt: None,
                evlu_pfls_rt: None,
            }]
        },
        summary: Some(BalanceSummary {
            dnca_tot_amt: Some(decimal(&deposit.to_string())),
            nxdy_excc_amt: None,
            prvs_rcdl_excc_amt: None,
            thdt_buy_amt: None,
            thdt_sll_amt: None,
            thdt_tlex_amt: None,
            scts_evlu_amt: None,
            tot_evlu_amt: None,
            nass_amt: None,
        }),
        msg_cd: "20310000".to_string(),
        last_tr_cont: None,
    }
}

/// A daily-orders answer of `rows` for `trade_date`.
pub fn daily_ccld(trade_date: &str, rows: Vec<Vec<(&'static str, &str)>>) -> (String, DailyCcld) {
    (
        trade_date.to_string(),
        DailyCcld {
            pages: 1,
            rows: rows
                .into_iter()
                .map(|fields| DailyCcldRow {
                    fields: fields
                        .into_iter()
                        .map(|(key, value)| (key, value.to_string()))
                        .collect(),
                })
                .collect(),
            summary: None,
            msg_cd: "0".to_string(),
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn notice(
    kind: NoticeKind,
    order_no: &str,
    orig_order_no: &str,
    side_code: &str,
    filled: Option<(u64, &str)>,
    fill_time: &str,
    order_qty: Option<u64>,
    accept_code: &str,
    refused_code: &str,
) -> ExecutionNotice {
    ExecutionNotice {
        cust_id: None,
        acnt_no: None,
        acnt_name: None,
        kind,
        order_no: order_no.to_string(),
        orig_order_no: orig_order_no.to_string(),
        side_code: side_code.to_string(),
        receipt_code: "0".to_string(),
        order_kind: "00".to_string(),
        order_cond: "0".to_string(),
        symbol: "005930".to_string(),
        filled_qty: filled.map(|(qty, _)| qty),
        filled_price: filled.map(|(_, price)| decimal(price)),
        fill_time: fill_time.to_string(),
        refused_code: refused_code.to_string(),
        accept_code: accept_code.to_string(),
        branch_no: "00950".to_string(),
        order_qty,
        order_price: None,
        exchange_code: "1".to_string(),
        cntg_isnm40: String::new(),
        filled_price_alt: None,
    }
}

/// A US fill notice (`H0GSCNI9`) of order `odno` on `symbol`: `price` as
/// `CNTG_UNPR`, `alt` as `CNTG_UNPR12`.
pub fn us_fill_notice(
    odno: &str,
    symbol: &str,
    side_code: &str,
    qty: u64,
    price: Option<&str>,
    alt: Option<&str>,
) -> ExecutionNotice {
    let mut notice = notice(
        NoticeKind::Fill,
        odno,
        "",
        side_code,
        price.map(|price| (qty, price)),
        "093512",
        Some(qty),
        "2",
        "0",
    );
    notice.symbol = symbol.to_string();
    notice.filled_qty = Some(qty);
    notice.filled_price_alt = alt.map(decimal);
    notice
}

/// A US cancel confirmation (`H0GSCNI9`) of the cancel `cancel_odno` of
/// `orig` for `qty` shares of `symbol`.
pub fn us_cancel_confirmed(
    cancel_odno: &str,
    orig: &str,
    symbol: &str,
    qty: u64,
) -> ExecutionNotice {
    let mut notice = cancel_confirmed(cancel_odno, orig, qty);
    notice.symbol = symbol.to_string();
    notice
}

/// A fill notice of a BUY order `odno`.
pub fn fill_notice(odno: &str, qty: u64, price: &str, time: &str) -> ExecutionNotice {
    notice(
        NoticeKind::Fill,
        odno,
        "",
        "02",
        Some((qty, price)),
        time,
        Some(qty),
        "2",
        "0",
    )
}

/// A receipt (acceptance) notice of a new BUY order `odno` of `qty` shares.
pub fn receipt_notice(odno: &str, qty: u64, refused: bool) -> ExecutionNotice {
    notice(
        NoticeKind::Receipt,
        odno,
        "",
        "02",
        None,
        "",
        Some(qty),
        "1",
        if refused { "1" } else { "0" },
    )
}

/// A cancel confirmation of the cancel order `cancel_odno` for `qty` shares.
pub fn cancel_confirmed(cancel_odno: &str, orig: &str, qty: u64) -> ExecutionNotice {
    notice(
        NoticeKind::Receipt,
        cancel_odno,
        orig,
        "02",
        None,
        "",
        Some(qty),
        "2",
        "0",
    )
}

/// The goldens' contest list: `codes` of one index.
pub fn universe(code: &str) -> ContestUniverse {
    ContestUniverse::from_codes(
        &ONE_CODE,
        1,
        &[("KOSPI200".to_string(), vec![code.to_string()])]
            .into_iter()
            .collect(),
    )
    .unwrap()
}

/// A paper venue for `account` over `io`, 005930 declared for `KR:005930`.
pub fn paper_venue(
    io: &FakeIo,
    account: &str,
    universe: Result<ContestUniverse, String>,
) -> KisPaperVenue {
    paper_venue_with(io, account, universe, true)
}

/// [`paper_venue`] from credentials whose `KIS_PAPER_SUBMIT` is `submit`:
/// one switch, read once, sets both what the I/O can send and the venue's
/// authority — as `shadow_config::KisPaperOpener` builds them from one env
/// file.
pub fn paper_venue_with(
    io: &FakeIo,
    account: &str,
    universe: Result<ContestUniverse, String>,
    submit: bool,
) -> KisPaperVenue {
    io.state().submit_off = !submit;
    let config = KisPaperVenueConfig {
        account_id: account.to_string(),
        market: MarketId::Kr,
        exchanges: BTreeMap::new(),
        authority: PaperVenueAuthority::new(PaperVenue::KisPaper, account, submit, Some("owner")),
        lot_size: 1,
        money_scale: 0,
        submit_wait: Duration::from_secs(1),
        cash_max_age_ns: 30_000_000_000,
        cash_validity_ns: 60_000_000_000,
        unknown_escalate_after_ns: 600_000_000_000,
        costs: PaperCostSchedule::kis_contest_2026("2026-09-01").unwrap(),
    };
    let mut venue = KisPaperVenue::new(config, Box::new(io.clone()), Some(universe)).unwrap();
    venue
        .declare_symbol(
            &InstrumentId::new("KR:005930").unwrap(),
            VenueSymbol::new(MarketId::Kr, "005930", 0, None).unwrap(),
        )
        .unwrap();
    venue
}

/// The US paper venue's config for `account`: no contest, `exchanges` the
/// instrument → `NASD`/`NYSE`/`AMEX` map, USD at scale 4.
pub fn us_config(account: &str, exchanges: &[(&str, &str)]) -> KisPaperVenueConfig {
    KisPaperVenueConfig {
        account_id: account.to_string(),
        market: MarketId::Us,
        exchanges: exchanges
            .iter()
            .map(|(instrument, exchange)| ((*instrument).to_string(), (*exchange).to_string()))
            .collect(),
        authority: PaperVenueAuthority::new(PaperVenue::KisPaper, account, true, Some("owner")),
        lot_size: 1,
        money_scale: 4,
        submit_wait: Duration::from_secs(1),
        cash_max_age_ns: 30_000_000_000,
        cash_validity_ns: 60_000_000_000,
        unknown_escalate_after_ns: 600_000_000_000,
        costs: PaperCostSchedule::kis_paper_us_2026("2026-10-01").unwrap(),
    }
}

/// A US paper venue for `account` over `io` ([`us_config`]), each of
/// `symbols` declared as `US:<symbol>`.
pub fn us_paper_venue(
    io: &FakeIo,
    account: &str,
    exchanges: &[(&str, &str)],
    symbols: &[&str],
) -> KisPaperVenue {
    let config = us_config(account, exchanges);
    let mut venue = KisPaperVenue::new(config, Box::new(io.clone()), None).unwrap();
    for symbol in symbols {
        venue
            .declare_symbol(
                &InstrumentId::new(format!("US:{symbol}")).unwrap(),
                VenueSymbol::new(MarketId::Us, *symbol, 0, None).unwrap(),
            )
            .unwrap();
    }
    venue
}

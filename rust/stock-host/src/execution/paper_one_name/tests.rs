//! The run over a scripted broker and a stepping clock: what is sent, how
//! often, and what the report says.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
use serde_json::{Value, json};
use stock_broker_kis::inquiry::{BuyingPower, Holding};
use stock_broker_kis::net::{Balance, DailyCcld};
use stock_broker_kis::order::{
    AmbiguousStage, CashOrder, OrderAnswer, OrderOutcome, OrderSide, Pdno, RvseCnclOrder,
};
use stock_broker_kis::value::KisDecimal;
use stock_data::calendar::TradingDaySet;
use stock_domain::market::MarketId;
use stock_execution::StaleThresholds;

use super::*;

const SECOND: i64 = 1_000_000_000;

struct Clock {
    now: i64,
}

impl OneNameClock for Clock {
    fn now_ns(&self) -> i64 {
        self.now
    }

    fn sleep(&mut self, pause: Duration) {
        self.now += i64::try_from(pause.as_nanos()).expect("pause");
    }
}

/// 2026-10-13 `hh:mm` KST.
fn kst(hh: u32, mm: u32) -> i64 {
    Utc.with_ymd_and_hms(2026, 10, 13, hh - 9, mm, 0)
        .single()
        .and_then(|at| at.timestamp_nanos_opt())
        .expect("instant")
}

/// What one balance call says, and how a sent order moves it.
struct Broker {
    capable: bool,
    held: u64,
    /// Balance calls left before a working order's fill shows (`None`: never).
    fill_after: Option<u32>,
    /// The holding a working order moves to when it fills.
    target: u64,
    vi: &'static str,
    cash_answers: VecDeque<OrderOutcome>,
    cancel_answers: VecDeque<OrderOutcome>,
    sent: Vec<CashOrder>,
    cancels: Vec<RvseCnclOrder>,
    /// How a BUY fills (`None`: never), and a SELL.
    buy_fill_after: Option<u32>,
    sell_fill_after: Option<u32>,
    clock_hhmmss: String,
    /// The day's orders: a row per accepted order (`rows_on_accept`), as
    /// paper has not been seen to return one.
    rows_on_accept: bool,
    daily: Vec<DailyCcldRow>,
    /// The answer's 상한가 (기준가 71,000: KRX's is 92,300).
    mxpr: &'static str,
    /// The answer's 하한가 (KRX's is 49,700).
    llam: &'static str,
    /// A cancel row (`orgn_odno` = the order cancelled) per accepted cancel.
    cancel_rows: bool,
}

impl Broker {
    fn new() -> Broker {
        Broker {
            capable: true,
            held: 0,
            fill_after: None,
            target: 0,
            vi: "N",
            cash_answers: VecDeque::new(),
            cancel_answers: VecDeque::new(),
            sent: Vec::new(),
            cancels: Vec::new(),
            buy_fill_after: Some(2),
            sell_fill_after: Some(2),
            clock_hhmmss: "101000".to_string(),
            rows_on_accept: false,
            daily: Vec::new(),
            mxpr: "92300",
            llam: "49700",
            cancel_rows: false,
        }
    }
}

/// The answer KIS gave, as the sender reads it.
fn answer_of(outcome: &OrderOutcome) -> OrderAnswer {
    match outcome {
        OrderOutcome::Accepted {
            odno,
            org_no,
            ord_time,
            msg_cd,
        } => OrderAnswer {
            http_status: Some(200),
            rt_cd: Some("0".to_string()),
            msg_cd: Some(msg_cd.clone()),
            msg1: Some("모의투자 매도주문이 완료 되었습니다.".to_string()),
            odno: Some(odno.clone()),
            org_no: org_no.clone(),
            ord_time: ord_time.clone(),
        },
        OrderOutcome::Rejected {
            http_status,
            msg_cd,
            msg,
        } => OrderAnswer {
            http_status: Some(*http_status),
            rt_cd: Some("1".to_string()),
            msg_cd: Some(msg_cd.clone()),
            msg1: Some(msg.clone()),
            ..OrderAnswer::default()
        },
        _ => OrderAnswer::default(),
    }
}

fn accepted(odno: &str) -> OrderOutcome {
    OrderOutcome::Accepted {
        odno: odno.to_string(),
        org_no: Some("00950".to_string()),
        ord_time: Some("101000".to_string()),
        msg_cd: "40600000".to_string(),
    }
}

impl OneNameBroker for Broker {
    fn order_capable(&self) -> bool {
        self.capable
    }

    fn balance(&mut self) -> Result<Balance, String> {
        if let Some(left) = self.fill_after {
            if left == 0 {
                self.held = self.target;
                self.fill_after = None;
            } else {
                self.fill_after = Some(left - 1);
            }
        }
        Ok(Balance {
            pages: 1,
            holdings: vec![Holding {
                pdno: "005930".to_string(),
                name: "삼성전자".to_string(),
                hldg_qty: Some(self.held),
                ord_psbl_qty: Some(self.held),
                thdt_buy_qty: None,
                thdt_sll_qty: None,
                pchs_avg_pric: None,
                prpr: None,
                evlu_amt: None,
                pchs_amt: None,
                evlu_pfls_amt: None,
                evlu_pfls_rt: None,
            }],
            ..Balance::default()
        })
    }

    fn buying_power(&mut self, _pdno: &Pdno, _won: u64) -> Result<BuyingPower, String> {
        Ok(BuyingPower {
            ord_psbl_cash: KisDecimal::parse("500000000"),
            nrcvb_buy_amt: None,
            nrcvb_buy_qty: None,
            max_buy_amt: None,
            max_buy_qty: None,
            psbl_qty_calc_unpr: None,
            msg_cd: "MCA00000".to_string(),
        })
    }

    fn price(&mut self, _pdno: &Pdno) -> Result<Value, String> {
        Ok(
            json!({ "rt_cd": "0", "output": { "vi_cls_code": self.vi, "ovtm_vi_cls_code": "N", "stck_prpr": "71500",
                                              "stck_sdpr": "71000", "stck_mxpr": self.mxpr, "stck_llam": self.llam } }),
        )
    }

    fn book(&mut self, _pdno: &Pdno) -> Result<Value, String> {
        Ok(json!({ "rt_cd": "0", "output1": {
            "aspr_acpt_hour": self.clock_hhmmss,
            "askp1": "71500", "askp_rsqn1": "1200",
            "bidp1": "71400", "bidp_rsqn1": "3400"
        }}))
    }

    fn daily_orders(&mut self, _trade_date: &str) -> Result<DailyCcld, String> {
        Ok(DailyCcld {
            rows: self.daily.clone(),
            ..DailyCcld::default()
        })
    }

    fn send_cash(&mut self, order: &CashOrder) -> Result<(OrderOutcome, OrderAnswer), String> {
        self.sent.push(order.clone());
        let answer = self
            .cash_answers
            .pop_front()
            .unwrap_or_else(|| accepted("0000012345"));
        if let OrderOutcome::Accepted { odno, .. } = &answer
            && self.rows_on_accept
        {
            let side = if order.side == OrderSide::Buy {
                "02"
            } else {
                "01"
            };
            self.daily.push(DailyCcldRow {
                fields: [
                    ("odno", odno.clone()),
                    ("pdno", order.pdno.as_str().to_string()),
                    ("sll_buy_dvsn_cd", side.to_string()),
                    ("ord_qty", order.qty.to_string()),
                    ("rmn_qty", "0".to_string()),
                ]
                .into_iter()
                .collect(),
            });
        }
        if matches!(answer, OrderOutcome::Accepted { .. }) {
            let (after, target) = match order.side {
                OrderSide::Buy => (self.buy_fill_after, self.held + order.qty),
                OrderSide::Sell => (self.sell_fill_after, self.held - order.qty),
            };
            self.fill_after = after;
            self.target = target;
        }
        let echo = answer_of(&answer);
        Ok((answer, echo))
    }

    fn send_cancel(
        &mut self,
        order: &RvseCnclOrder,
    ) -> Result<(OrderOutcome, OrderAnswer), String> {
        self.cancels.push(order.clone());
        let answer = self
            .cancel_answers
            .pop_front()
            .unwrap_or_else(|| accepted("0000012399"));
        if let OrderOutcome::Accepted { odno, .. } = &answer {
            self.fill_after = None;
            if self.cancel_rows {
                self.daily.push(DailyCcldRow {
                    fields: [
                        ("odno", odno.clone()),
                        ("orgn_odno", order.orig_odno.clone()),
                        ("pdno", "005930".to_string()),
                        ("rmn_qty", "0".to_string()),
                    ]
                    .into_iter()
                    .collect(),
                });
            }
        }
        let echo = answer_of(&answer);
        Ok((answer, echo))
    }
}

struct Kill(KillRead);

impl KillSource for Kill {
    fn kill(&self, _account_id: &str) -> KillRead {
        self.0.clone()
    }
}

fn frame() -> OneNameFrame {
    let day = NaiveDate::from_ymd_opt(2026, 10, 13).expect("date");
    let calendar = TradingDaySet::new(
        MarketId::Kr,
        BTreeSet::from([day]),
        BTreeSet::new(),
        BTreeSet::new(),
        (
            NaiveDate::from_ymd_opt(2026, 10, 1).expect("date"),
            NaiveDate::from_ymd_opt(2026, 10, 31).expect("date"),
        ),
        "test",
    )
    .expect("calendar");
    OneNameFrame {
        approved_by: "대표님".to_string(),
        lot_size: 1,
        money_scale: 0,
        stale: StaleThresholds::lifecycle_17(30 * SECOND).expect("stale"),
        cash_max_age_ns: 30 * SECOND,
        calendar: Arc::new(calendar),
        contest_tradable: Ok(true),
    }
}

fn plan(send: bool) -> OneNamePlan {
    OneNamePlan {
        account_id: "KR-PAPER-1".to_string(),
        code: "005930".to_string(),
        qty: 1,
        fill_timeout: Duration::from_secs(60),
        pace: Duration::from_secs(2),
        window: (
            NaiveTime::from_hms_opt(10, 5, 0).expect("time"),
            NaiveTime::from_hms_opt(10, 30, 0).expect("time"),
        ),
        send,
        run_id: "paper-one-name-test".to_string(),
        mode: OneNameMode::RoundTrip,
    }
}

fn go(send: bool, broker: &mut Broker, kill: KillRead, at: i64) -> OneNameReport {
    let mut clock = Clock { now: at };
    run(&plan(send), &frame(), broker, &Kill(kill), &mut clock)
}

#[test]
fn a_rehearsal_reads_and_gates_but_sends_nothing() {
    let mut broker = Broker::new();
    broker.capable = false;
    let report = go(false, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "REHEARSAL", "{report:#?}");
    assert_eq!(report.exit, EXIT_REHEARSAL);
    assert!(broker.sent.is_empty() && broker.cancels.is_empty());
    assert!(report.steps.iter().any(|step| step.step == "preflight_buy"
        && step.detail["permit"].is_object()
        && step.detail["as_if_confirmed"] == json!(true)));
}

#[test]
fn a_round_trip_sends_one_buy_and_one_sell_at_the_touch() {
    let mut broker = Broker::new();
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "ROUND_TRIP", "{report:#?}");
    assert_eq!(report.exit, EXIT_ROUND_TRIP);
    assert_eq!((report.orders_sent, report.cancels_sent), (2, 0));
    assert_eq!(broker.sent.len(), 2);
    assert_eq!(broker.sent[0].side, OrderSide::Buy);
    assert_eq!(broker.sent[0].price, OrderPrice::Limit { won: 71_500 });
    assert_eq!(broker.sent[1].side, OrderSide::Sell);
    assert_eq!(broker.sent[1].price, OrderPrice::Limit { won: 71_400 });
    assert_eq!(
        (report.holding_before, report.holding_after),
        (Some(0), Some(0))
    );
    assert_eq!((report.bought, report.sold), (1, 1));
}

#[test]
fn a_kill_that_is_not_clear_refuses_before_any_send() {
    for read in [
        KillRead::Engaged,
        KillRead::Unreadable("locked".to_string()),
    ] {
        let mut broker = Broker::new();
        let report = go(true, &mut broker, read, kst(10, 10));
        assert_eq!(report.outcome, "REFUSED");
        assert_eq!(report.exit, EXIT_REFUSED);
        assert!(broker.sent.is_empty());
    }
}

#[test]
fn a_vi_or_an_unreadable_vi_refuses_before_any_send() {
    for code in ["1", ""] {
        let mut broker = Broker::new();
        broker.vi = code;
        let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
        assert_eq!(report.outcome, "REFUSED", "{code:?}");
        assert!(report.reason.contains("VI"), "{}", report.reason);
        assert!(broker.sent.is_empty());
    }
}

#[test]
fn outside_the_window_nothing_is_asked() {
    let mut broker = Broker::new();
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 40));
    assert_eq!(report.outcome, "REFUSED");
    assert!(report.reason.contains("window"), "{}", report.reason);
    assert!(broker.sent.is_empty());
    assert_eq!(report.holding_before, None);
}

#[test]
fn an_unfilled_buy_is_cancelled_and_a_rate_limited_cancel_is_sent_again() {
    let mut broker = Broker::new();
    broker.buy_fill_after = None;
    broker.cancel_answers = VecDeque::from([
        OrderOutcome::RateLimited { http_status: 500 },
        accepted("0000012399"),
    ]);
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "NOT_FILLED", "{report:#?}");
    assert_eq!(report.exit, EXIT_NOT_FILLED);
    assert_eq!(broker.sent.len(), 1);
    assert_eq!(broker.cancels.len(), 2);
    assert_eq!(broker.cancels[0].orig_odno, "0000012345");
    assert_eq!(broker.cancels[0].org_no, "00950");
}

/// SB-58 S2: a cancel KIS refused (the order may have filled meanwhile) is
/// never read as "nothing filled": the fate goes to a person.
#[test]
fn a_refused_cancel_of_an_unfilled_buy_is_unknown_not_unfilled() {
    let mut broker = Broker::new();
    broker.buy_fill_after = None;
    broker.cancel_answers = VecDeque::from([OrderOutcome::Rejected {
        http_status: 200,
        msg_cd: "APBK0918".to_string(),
        msg: "already filled".to_string(),
    }]);
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "UNKNOWN", "{report:#?}");
    assert_eq!(report.exit, EXIT_UNKNOWN);
    assert_eq!(broker.sent.len(), 1);
    assert_eq!(broker.cancels.len(), 1, "a refusal is not resent");
    assert!(report.operator.is_some());
}

/// SB-58 S1: more than one share is refused before anything is read or sent.
#[test]
fn more_than_one_share_is_refused_before_anything_is_read() {
    let mut broker = Broker::new();
    let mut over = plan(true);
    over.qty = MAX_QTY + 1;
    let report = run(
        &over,
        &frame(),
        &mut broker,
        &Kill(KillRead::Clear),
        &mut Clock { now: kst(10, 10) },
    );
    assert_eq!(report.exit, EXIT_USAGE, "{report:#?}");
    assert!(broker.sent.is_empty());
    assert_eq!(report.holding_before, None);
}

#[test]
fn an_ambiguous_buy_is_never_sent_again() {
    let mut broker = Broker::new();
    broker.cash_answers = VecDeque::from([OrderOutcome::AmbiguousSubmit {
        stage: AmbiguousStage::Timeout,
        http_status: None,
        msg_cd: None,
    }]);
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "UNKNOWN", "{report:#?}");
    assert_eq!(report.exit, EXIT_UNKNOWN);
    assert_eq!(broker.sent.len(), 1);
    assert!(broker.cancels.is_empty());
    assert!(report.operator.is_some());
}

#[test]
fn a_sell_that_does_not_fill_leaves_the_holding_for_lead() {
    let mut broker = Broker::new();
    broker.sell_fill_after = None;
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "HOLDING_LEFT", "{report:#?}");
    assert_eq!(report.exit, EXIT_HOLDING_LEFT);
    assert_eq!(broker.sent.len(), 2);
    assert_eq!(broker.cancels.len(), 1);
    assert_eq!(report.holding_after, Some(1));
    assert!(
        report
            .operator
            .as_deref()
            .is_some_and(|line| line.contains("46"))
    );
}

/// SB-48 3(b) (lead 46): after a run that sent, the report states what the
/// day's orders (`VTTC0081R`) held — the row count, and whether each order
/// sent has its row; a rehearsal reads nothing more.
#[test]
fn the_report_states_the_days_order_rows_after_a_run_that_sent() {
    let after = |report: &OneNameReport| {
        report
            .steps
            .iter()
            .filter(|step| step.step == "daily_orders_after")
            .map(|step| step.detail.clone())
            .collect::<Vec<_>>()
    };
    let mut broker = Broker::new();
    broker.cash_answers = VecDeque::from([accepted("0000012345"), accepted("0000012346")]);
    broker.rows_on_accept = true;
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "ROUND_TRIP", "{report:#?}");
    let detail = after(&report);
    assert_eq!(detail.len(), 1, "{report:#?}");
    assert_eq!(detail[0]["rows"], json!(2));
    assert_eq!(detail[0]["on_name"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        detail[0]["sent"],
        json!([{ "odno": "0000012345", "row": true }, { "odno": "0000012346", "row": true }])
    );

    // Paper as seen so far: no row at all.
    let mut broker = Broker::new();
    let report = go(true, &mut broker, KillRead::Clear, kst(10, 10));
    let detail = after(&report);
    assert_eq!(detail[0]["rows"], json!(0));
    assert_eq!(
        detail[0]["sent"],
        json!([{ "odno": "0000012345", "row": false }, { "odno": "0000012345", "row": false }])
    );

    let mut broker = Broker::new();
    broker.capable = false;
    let report = go(false, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "REHEARSAL");
    assert!(after(&report).is_empty());
}

/// D-5-BAND condition 3 (b), lead 46: the report states the broker's daily
/// limits beside the rule's (기준가 71,000 → 하한가 49,700, 상한가 92,300) —
/// `AGREES`, or a `PRICE_BAND_MISMATCH` line naming both; the run is the
/// same either way.
#[test]
fn the_report_compares_the_brokers_daily_limits_with_the_rule() {
    let band = |report: &OneNameReport| {
        report
            .steps
            .iter()
            .find(|step| step.step == "price_band")
            .map(|step| step.detail.clone())
            .expect("a price_band step")
    };
    let mut broker = Broker::new();
    let report = go(false, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "REHEARSAL", "{report:#?}");
    let detail = band(&report);
    assert_eq!(detail["result"], json!("AGREES"), "{detail}");
    assert_eq!(
        detail["computed"],
        json!({ "lower": 49_700, "upper": 92_300 })
    );

    let mut broker = Broker::new();
    broker.mxpr = "92200";
    let report = go(false, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(report.outcome, "REHEARSAL", "{report:#?}");
    assert_eq!(
        band(&report)["result"],
        json!("PRICE_BAND_MISMATCH:49700-92300/49700-92200")
    );

    let mut broker = Broker::new();
    broker.mxpr = "";
    let report = go(false, &mut broker, KillRead::Clear, kst(10, 10));
    assert_eq!(band(&report)["result"], json!("UNREADABLE:stck_mxpr"));
}

// ── the stop-limit probe (2026-10-27) ────────────────────────────────────────

/// A probe plan: one share, the bin's default window 09:05–15:00.
fn probe_plan(send: bool) -> OneNamePlan {
    OneNamePlan {
        window: (
            NaiveTime::from_hms_opt(9, 5, 0).expect("time"),
            NaiveTime::from_hms_opt(15, 0, 0).expect("time"),
        ),
        mode: OneNameMode::StopLimitProbe,
        ..plan(send)
    }
}

/// A broker holding five shares whose stop never fires.
fn holding_broker() -> Broker {
    let mut broker = Broker::new();
    broker.held = 5;
    broker.sell_fill_after = None;
    broker
}

fn probe(send: bool, broker: &mut Broker, at: i64) -> OneNameReport {
    let mut clock = Clock { now: at };
    run(
        &probe_plan(send),
        &frame(),
        broker,
        &Kill(KillRead::Clear),
        &mut clock,
    )
}

fn step<'r>(report: &'r OneNameReport, name: &str) -> &'r Value {
    &report
        .steps
        .iter()
        .find(|step| step.step == name)
        .unwrap_or_else(|| panic!("no {name} step: {report:#?}"))
        .detail
}

/// 하한가 49,700 (tick 50): trigger 49,800, limit 49,700, both under the bid
/// 71,400; the rehearsal reads and gates, sends nothing.
#[test]
fn a_probe_rehearsal_prices_the_stop_two_ticks_over_the_lower_limit_and_sends_nothing() {
    let mut broker = holding_broker();
    broker.capable = false;
    let report = probe(false, &mut broker, kst(14, 50));
    assert_eq!(report.outcome, "REHEARSAL", "{report:#?}");
    assert_eq!(
        (report.exit, report.mode),
        (EXIT_REHEARSAL, "STOP_LIMIT_PROBE")
    );
    assert!(broker.sent.is_empty() && broker.cancels.is_empty());
    assert_eq!(
        step(&report, "stop_limit_prices"),
        &json!({ "lower_limit": 49_700, "trigger": 49_800, "limit": 49_700,
                 "ticks_above_lower_limit": 2 })
    );
    assert!(step(&report, "preflight_sell")["permit"].is_object());
}

/// ONE stop-limit SELL of one share, then one cancel restating it; paper's
/// day's orders hold no row, so the cancel is taken but unconfirmed.
#[test]
fn a_probe_sends_one_stop_limit_and_cancels_it_at_once() {
    let mut broker = holding_broker();
    let report = probe(true, &mut broker, kst(10, 10));
    let stop = OrderPrice::StopLimit {
        trigger_won: 49_800,
        limit_won: 49_700,
    };
    assert_eq!(broker.sent.len(), 1, "{report:#?}");
    assert_eq!(
        (
            broker.sent[0].side,
            broker.sent[0].qty,
            broker.sent[0].price
        ),
        (OrderSide::Sell, 1, stop)
    );
    assert_eq!(broker.cancels.len(), 1);
    assert_eq!(broker.cancels[0].orig_odno, "0000012345");
    assert_eq!(
        broker.cancels[0].action,
        RvseCnclAction::Cancel { original: stop }
    );
    assert_eq!(broker.cancels[0].qty, RvseCnclQty::AllRemaining { qty: 1 });
    assert_eq!(report.outcome, "CANCEL_UNCONFIRMED", "{report:#?}");
    assert_eq!(report.exit, EXIT_UNKNOWN);
    assert_eq!(
        (report.holding_before, report.holding_after),
        (Some(5), Some(5))
    );
    assert!(
        report
            .operator
            .as_deref()
            .is_some_and(|line| line.contains("0000012345"))
    );
    let sent = step(&report, "send_stop_limit");
    assert_eq!(sent["answer"]["rt_cd"], json!("0"));
    assert_eq!(sent["answer"]["odno"], json!("0000012345"));
    assert!(sent["answer"]["msg1"].is_string());
    assert_eq!(
        step(&report, "daily_orders_after_cancel")["cancelled"],
        json!(false)
    );
}

/// With the day's orders' rows, the cancel row confirms it, and the resting
/// row's stop-limit fields are stated.
#[test]
fn a_probe_whose_days_orders_show_the_cancel_is_confirmed() {
    let mut broker = holding_broker();
    broker.rows_on_accept = true;
    broker.cancel_rows = true;
    let report = probe(true, &mut broker, kst(10, 10));
    assert_eq!(report.outcome, "STOP_LIMIT_CANCELLED", "{report:#?}");
    assert_eq!(report.exit, EXIT_ROUND_TRIP);
    assert_eq!((broker.sent.len(), broker.cancels.len()), (1, 1));
    assert_eq!(
        step(&report, "daily_orders_stop_resting")["row"]["fields"]["odno"],
        json!("0000012345")
    );
    let after = step(&report, "daily_orders_after_cancel");
    assert_eq!(after["cancelled"], json!(true));
    assert_eq!(after["cancel_rows"].as_array().map(Vec::len), Some(1));
    assert!(report.operator.is_none());
}

/// KIS refusing the stop-limit is the probe's answer: recorded as given,
/// nothing cancelled.
#[test]
fn a_refused_stop_limit_is_the_probes_answer() {
    let mut broker = holding_broker();
    broker.cash_answers = VecDeque::from([OrderOutcome::Rejected {
        http_status: 200,
        msg_cd: "APBK0013".to_string(),
        msg: "주문구분 오류".to_string(),
    }]);
    let report = probe(true, &mut broker, kst(10, 10));
    assert_eq!(report.outcome, "BROKER_REFUSED", "{report:#?}");
    assert_eq!(report.exit, EXIT_BROKER_REFUSED);
    assert!(broker.cancels.is_empty());
    let sent = step(&report, "send_stop_limit");
    assert_eq!(sent["answer"]["msg_cd"], json!("APBK0013"));
    assert_eq!(sent["answer"]["msg1"], json!("주문구분 오류"));
}

/// A cancel KIS refused leaves the stop resting: a person checks and cancels.
#[test]
fn a_refused_probe_cancel_goes_to_a_person() {
    let mut broker = holding_broker();
    broker.cancel_answers = VecDeque::from([OrderOutcome::Rejected {
        http_status: 200,
        msg_cd: "APBK0918".to_string(),
        msg: "x".to_string(),
    }]);
    let report = probe(true, &mut broker, kst(10, 10));
    assert_eq!(report.outcome, "UNKNOWN", "{report:#?}");
    assert_eq!(broker.cancels.len(), 1, "a refusal is not resent");
    assert!(
        report
            .operator
            .as_deref()
            .is_some_and(|line| line.contains("취소"))
    );
}

/// Nothing held, nothing orderable, an unreadable 하한가, a trigger at the bid:
/// refused before anything is sent.
#[test]
fn a_probe_without_a_held_share_or_a_lower_limit_sends_nothing() {
    let mut broker = Broker::new();
    let report = probe(true, &mut broker, kst(10, 10));
    assert_eq!(report.outcome, "REFUSED", "{report:#?}");
    assert!(report.reason.contains("orderable"), "{}", report.reason);
    assert!(broker.sent.is_empty());

    for llam in ["", "abc", "49701"] {
        let mut broker = holding_broker();
        broker.llam = llam;
        let report = probe(true, &mut broker, kst(10, 10));
        assert_eq!(report.outcome, "REFUSED", "{llam:?}: {report:#?}");
        assert!(
            report.reason.contains("stop-limit price"),
            "{}",
            report.reason
        );
        assert!(broker.sent.is_empty());
    }

    // 하한가 71,300: the trigger 71,500 is not below the bid 71,400.
    let mut broker = holding_broker();
    broker.llam = "71300";
    let report = probe(true, &mut broker, kst(10, 10));
    assert_eq!(report.outcome, "REFUSED", "{report:#?}");
    assert!(report.reason.contains("could fire"), "{}", report.reason);
    assert!(broker.sent.is_empty());

    // Outside the window (15:10 KST).
    let mut broker = holding_broker();
    let report = probe(true, &mut broker, kst(15, 10));
    assert_eq!(report.outcome, "REFUSED", "{report:#?}");
    assert!(broker.sent.is_empty());
}

/// The 하한가 grid: two ticks across a band edge step on each band's own tick.
#[test]
fn the_trigger_steps_each_band_on_its_own_tick() {
    assert_eq!(ticks_above(49_700, 2), Ok(49_800));
    assert_eq!(ticks_above(49_950, 2), Ok(50_100));
    assert_eq!(ticks_above(1_998, 2), Ok(2_000));
    assert_eq!(
        lower_limit(&json!({ "output": { "stck_llam": "49700" } })),
        Ok(49_700)
    );
    assert!(lower_limit(&json!({ "output": {} })).is_err());
}

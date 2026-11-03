//! The KIS paper venue on a US (overseas) account: the same venue as KR
//! (`execution::kis_venue`), its market the config's. Pinned here against a
//! scripted broker (`support/paper.rs`, no network, no credential): the
//! overseas order and cancel bodies and TR ids, a `MARKET` `SELL` stated as a
//! marketable limit under the plan's reservation price, an instrument with no
//! declared exchange refused by name, a US account with no contest admitting
//! every US instrument, a `H0GSCNI9` fill read exactly at four places (and one
//! ten times off the order's price never booked), and the USD cash read from
//! the US answers.

#[path = "support/paper.rs"]
mod paper;

use paper::*;
use serde_json::Value;
use stock_broker_kis::net::service::SendAnswer;
use stock_broker_kis::order::OrderOutcome;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::{
    IdempotencyKey, OrderEvent, OrderIntent, OrderKind, OrderRecord, PackagePin, ScenarioPin,
    TimeInForce, reduce_order,
};
use stock_host::execution::driver::BookHolding;
use stock_host::execution::kis_venue::{
    KisPaperVenue, PaperCostSchedule, SealedAverage, US_PAPER_COST_VERSION, market_date,
};
use stock_host::execution::{BrokerAdapter, BrokerCancelOutcome, BrokerSubmitOutcome};
use stock_position::{Purpose, Side};

const ACCOUNT_US: &str = "US-PAPER-1";
const AAPL: &str = "US:AAPL";
const KO: &str = "US:KO";

/// 2026-10-21 10:00 EDT (14:00 UTC): the US regular session, New York date
/// 2026-10-21.
const AT: i64 = 1_792_591_200_000_000_000;

fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
    chrono::NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(h, min, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

/// A venue with AAPL on NASD and KO declared without an exchange.
fn venue(io: &FakeIo) -> KisPaperVenue {
    us_paper_venue(io, ACCOUNT_US, &[(AAPL, "NASD")], &["AAPL", "KO"])
}

fn intent(
    id: &str,
    instrument: &str,
    side: Side,
    kind: OrderKind,
    qty: i64,
    limit: Option<Price>,
) -> OrderIntent {
    let instrument = InstrumentId::new(instrument).unwrap();
    OrderIntent::new(
        id,
        IdempotencyKey::derive(ACCOUNT_US, &instrument, id, 1).unwrap(),
        ACCOUNT_US,
        instrument,
        side,
        kind,
        TimeInForce::Day,
        Qty::new(qty, 0).unwrap(),
        limit,
        0,
        ScenarioPin::new("us-scenario", 1).unwrap(),
        PackagePin::new("us-package", "a".repeat(64)).unwrap(),
        "us-decision",
    )
    .unwrap()
}

/// `dollars` at scale 4 (`"187.23"` → 1_872_300).
fn usd(dollars: &str) -> Price {
    let (whole, frac) = dollars.split_once('.').unwrap_or((dollars, ""));
    let frac = format!("{frac:0<4}");
    Price::new(
        whole.parse::<i64>().unwrap() * 10_000 + frac.parse::<i64>().unwrap(),
        4,
    )
    .unwrap()
}

fn limit_buy(id: &str, qty: i64, dollars: &str) -> OrderIntent {
    intent(
        id,
        AAPL,
        Side::Buy,
        OrderKind::Limit,
        qty,
        Some(usd(dollars)),
    )
}

fn accepted(odno: &str) -> SendAnswer {
    SendAnswer::Answered {
        request: 1,
        answer: Ok(OrderOutcome::Accepted {
            odno: odno.to_string(),
            org_no: Some("01790".to_string()),
            ord_time: Some("100000".to_string()),
            msg_cd: "APBK0013".to_string(),
        }),
    }
}

fn body(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}

#[test]
fn a_us_limit_buy_is_the_overseas_order_body_and_its_payload_masks_the_account() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 0);
    let mut venue = venue(&io);
    let order = limit_buy("us-buy-1", 3, "187.23");
    venue.admit(&order, Purpose::Add).unwrap();

    let payload = venue.payload(&order).unwrap();
    assert_eq!(payload["tr_id"], "VTTT1002U");
    assert_eq!(payload["path"], "/uapi/overseas-stock/v1/trading/order");
    assert_eq!(payload["method"], "POST");
    let fields = &payload["body"];
    assert_eq!(fields["OVRS_EXCG_CD"], "NASD");
    assert_eq!(fields["PDNO"], "AAPL");
    assert_eq!(fields["ORD_QTY"], "3");
    assert_eq!(fields["OVRS_ORD_UNPR"], "187.23");
    assert_eq!(fields["ORD_DVSN"], "00");
    assert_eq!(fields["SLL_TYPE"], "");
    assert_eq!(fields["ORD_SVR_DVSN_CD"], "0");
    assert_eq!(fields.as_object().unwrap().len(), 11);
    assert!(!payload.to_string().contains(PAPER_CANO));

    io.push_answer(accepted("0030138295"));
    let outcome = venue.submit(&order, AT);
    let BrokerSubmitOutcome::Accepted {
        broker_order_id, ..
    } = outcome
    else {
        panic!("accepted: {outcome:?}");
    };
    assert_eq!(broker_order_id.as_str(), "kis-paper:20261021:0030138295");
    let sent = io.state().us_sent.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "VTTT1002U");
    let wire = body(&sent[0].1);
    assert_eq!(wire["CANO"], PAPER_CANO);
    assert_eq!(wire["OVRS_ORD_UNPR"], "187.23");
    // No KR order-cash body ever went.
    assert!(io.state().sent.is_empty());
}

#[test]
fn a_us_market_sell_is_a_marketable_limit_under_the_plans_reservation_price() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 5);
    let mut venue = venue(&io);
    let order = intent("us-exit-1", AAPL, Side::Sell, OrderKind::Market, 5, None);
    // Without the plan's price there is nothing to take a limit under.
    venue.admit(&order, Purpose::ProtectiveExit).unwrap();
    assert!(venue.payload(&order).is_err());

    venue
        .admit_planned(&order, Purpose::ProtectiveExit, Some(usd("187.23")))
        .unwrap();
    let payload = venue.payload(&order).unwrap();
    // The paper sell id the paper server takes: `VTTT1006U` was refused
    // `90000000` on every paper sell of 2026-10-22 (`stock_broker_kis::tr`).
    assert_eq!(payload["tr_id"], "VTTT1001U");
    // 187.23 × (1 − 30 bp) = 186.66831 → up onto the cent grid = 186.67.
    assert_eq!(payload["body"]["OVRS_ORD_UNPR"], "186.67");
    assert_eq!(payload["body"]["SLL_TYPE"], "00");
    assert_eq!(payload["body"]["ORD_DVSN"], "00");
    // The same plan, the same payload (a re-drive states it unchanged).
    venue
        .admit_planned(&order, Purpose::ProtectiveExit, Some(usd("187.23")))
        .unwrap();
    assert_eq!(venue.payload(&order).unwrap(), payload);

    // What goes on the wire is that payload: the sell TR id and the limit.
    io.push_answer(accepted("0030138301"));
    let outcome = venue.submit(&order, AT);
    assert!(
        matches!(outcome, BrokerSubmitOutcome::Accepted { .. }),
        "accepted: {outcome:?}"
    );
    let sent = io.state().us_sent.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "VTTT1001U");
    let wire = body(&sent[0].1);
    assert_eq!(wire["OVRS_ORD_UNPR"], "186.67");
    assert_eq!(wire["ORD_DVSN"], "00");
    assert_eq!(wire["SLL_TYPE"], "00");

    // A sub-dollar name is stated on the $0.0001 grid.
    let penny = intent("us-exit-2", AAPL, Side::Sell, OrderKind::Market, 5, None);
    venue
        .admit_planned(&penny, Purpose::ProtectiveExit, Some(usd("0.5")))
        .unwrap();
    // 0.5 × 0.997 = 0.4985.
    assert_eq!(
        venue.payload(&penny).unwrap()["body"]["OVRS_ORD_UNPR"],
        "0.4985"
    );
}

#[test]
fn a_us_instrument_without_a_declared_exchange_is_refused_by_name() {
    let io = FakeIo::default();
    let venue = venue(&io);
    let entry = intent(
        "us-ko-1",
        KO,
        Side::Buy,
        OrderKind::Limit,
        1,
        Some(usd("60")),
    );
    let deny = venue.admit(&entry, Purpose::Add).unwrap_err();
    assert_eq!(
        (deny.reason, deny.escalate),
        ("VENUE_SYMBOL_UNKNOWN", false)
    );
    // An exit cannot be routed by guess either: refused, an operator asked.
    let exit = intent(
        "us-ko-2",
        KO,
        Side::Sell,
        OrderKind::Limit,
        1,
        Some(usd("60")),
    );
    for purpose in [Purpose::ProtectiveExit, Purpose::Exit] {
        let deny = venue.admit(&exit, purpose).unwrap_err();
        assert_eq!((deny.reason, deny.escalate), ("VENUE_SYMBOL_UNKNOWN", true));
    }
}

#[test]
fn a_us_account_with_no_contest_admits_every_us_instrument_and_refuses_what_paper_cannot_state() {
    let io = FakeIo::default();
    let venue = us_paper_venue(
        &io,
        ACCOUNT_US,
        &[(AAPL, "NASD"), (KO, "NYSE")],
        &["AAPL", "KO"],
    );
    venue
        .admit(&limit_buy("us-any-1", 1, "187.23"), Purpose::Add)
        .unwrap();
    venue
        .admit(
            &intent(
                "us-any-2",
                KO,
                Side::Buy,
                OrderKind::Limit,
                1,
                Some(usd("60")),
            ),
            Purpose::Add,
        )
        .unwrap();
    // New risk at market: no paper overseas code (ORD_DVSN 00 only).
    let deny = venue
        .admit(
            &intent("us-any-3", AAPL, Side::Buy, OrderKind::Market, 1, None),
            Purpose::Add,
        )
        .unwrap_err();
    assert_eq!(deny.reason, "VENUE_ORDER_UNSUPPORTED");
    // Another account's order is not this venue's.
    let other = OrderIntent::new(
        "us-other",
        IdempotencyKey::derive(
            "US-PAPER-OTHER",
            &InstrumentId::new(AAPL).unwrap(),
            "us-other",
            1,
        )
        .unwrap(),
        "US-PAPER-OTHER",
        InstrumentId::new(AAPL).unwrap(),
        Side::Buy,
        OrderKind::Limit,
        TimeInForce::Day,
        Qty::new(1, 0).unwrap(),
        Some(usd("187.23")),
        0,
        ScenarioPin::new("us-scenario", 1).unwrap(),
        PackagePin::new("us-package", "a".repeat(64)).unwrap(),
        "us-decision",
    )
    .unwrap();
    assert_eq!(
        venue.admit(&other, Purpose::Add).unwrap_err().reason,
        "VENUE_ACCOUNT_MISMATCH"
    );
}

#[test]
fn a_us_venue_refuses_a_config_of_another_market() {
    let io = FakeIo::default();
    // A KR cost schedule on a US account.
    let mut config = us_config(ACCOUNT_US, &[(AAPL, "NASD")]);
    config.costs = PaperCostSchedule::kis_contest_2026("2026-10-01").unwrap();
    assert!(KisPaperVenue::new(config, Box::new(io.clone()), None).is_err());
    // An exchange KIS does not name.
    let config = us_config(ACCOUNT_US, &[(AAPL, "NAS")]);
    assert!(KisPaperVenue::new(config, Box::new(io.clone()), None).is_err());
    // A KR account with an exchange map.
    let mut config = us_config(ACCOUNT_US, &[(AAPL, "NASD")]);
    config.market = MarketId::Kr;
    config.money_scale = 0;
    config.costs = PaperCostSchedule::kis_contest_2026("2026-10-01").unwrap();
    assert!(KisPaperVenue::new(config, Box::new(io.clone()), None).is_err());
    // The US schedule is its own version.
    assert_eq!(US_PAPER_COST_VERSION, "US-KIS-PAPER-2026");
    // A KR symbol cannot be declared on a US venue.
    let mut venue = venue(&io);
    assert!(
        venue
            .declare_symbol(
                &InstrumentId::new("KR:005930").unwrap(),
                stock_domain::instrument::VenueSymbol::new(MarketId::Kr, "005930", 0, None)
                    .unwrap(),
            )
            .is_err()
    );
}

#[test]
fn a_us_fill_notice_is_read_exactly_at_four_places_and_a_disagreement_is_an_anomaly() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 0);
    let mut venue = venue(&io);
    let order = limit_buy("us-fill-1", 3, "187.23");
    venue.admit(&order, Purpose::Add).unwrap();
    io.push_answer(accepted("0030138295"));
    assert!(matches!(
        venue.submit(&order, AT),
        BrokerSubmitOutcome::Accepted { .. }
    ));

    io.push_notice(
        us_fill_notice("0030138295", "AAPL", "02", 2, Some("187.2300"), None),
        AT + 1_000_000_000,
    );
    let poll = venue.poll(AT + 2_000_000_000);
    assert_eq!(poll.anomalies, Vec::<String>::new());
    assert_eq!(poll.fills.len(), 1);
    let OrderEvent::Fill {
        qty, price, fee, ..
    } = &poll.fills[0].event
    else {
        panic!("a fill");
    };
    assert_eq!((qty.raw(), qty.scale()), (2, 0));
    assert_eq!((price.raw(), price.scale()), (1_872_300, 4));
    // 374.46 × 0.25% = 0.93615 → the account's scale, never fee-free.
    assert_eq!(fee.scale(), 4);
    assert!(fee.raw() >= 9_361);

    // The two price columns disagree: no fill, an anomaly.
    io.push_notice(
        us_fill_notice(
            "0030138295",
            "AAPL",
            "02",
            1,
            Some("187.23"),
            Some("187.24"),
        ),
        AT + 3_000_000_000,
    );
    let poll = venue.poll(AT + 4_000_000_000);
    assert!(poll.fills.is_empty());
    assert_eq!(poll.anomalies.len(), 1);
    // Only the second column stated: it is the price.
    io.push_notice(
        us_fill_notice("0030138295", "AAPL", "02", 1, None, Some("187.2400")),
        AT + 5_000_000_000,
    );
    let poll = venue.poll(AT + 6_000_000_000);
    assert_eq!(poll.fills.len(), 1);
    let OrderEvent::Fill { price, .. } = &poll.fills[0].event else {
        panic!("a fill");
    };
    assert_eq!(price.raw(), 1_872_400);
}

#[test]
fn a_us_fill_ten_times_off_the_orders_price_is_never_booked_and_the_row_is_asked_for() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 288);
    let mut venue = venue(&io);
    // The 2026-10-26 PAX exit: a protective market sell under a $10.00 reservation.
    let order = intent("us-exit-px", AAPL, Side::Sell, OrderKind::Market, 288, None);
    venue
        .admit_planned(&order, Purpose::ProtectiveExit, Some(usd("10")))
        .unwrap();
    io.push_answer(accepted("0000035899"));
    assert!(matches!(
        venue.submit(&order, AT),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    assert!(!venue.gap_pending());

    // Its notice stating a price at the wrong scale ($100,000 a share — the
    // 2026-10-26 booking, written with a point so `us_fill_price` reads it as
    // written): no fill, an anomaly, and the broker's row states the fill now.
    io.push_notice(
        us_fill_notice("0000035899", "AAPL", "01", 288, Some("100000.0000"), None),
        AT + 1_000_000_000,
    );
    let poll = venue.poll(AT + 2_000_000_000);
    assert!(poll.fills.is_empty(), "booked: {:?}", poll.fills);
    assert_eq!(poll.anomalies.len(), 1);
    assert!(
        poll.anomalies[0].contains("ten times off"),
        "{}",
        poll.anomalies[0]
    );
    assert!(venue.gap_pending(), "the order waits for its broker row");

    // The same fill at its price is booked.
    io.push_notice(
        us_fill_notice("0000035899", "AAPL", "01", 288, Some("10.0000"), None),
        AT + 3_000_000_000,
    );
    let poll = venue.poll(AT + 4_000_000_000);
    assert_eq!(poll.anomalies, Vec::<String>::new());
    assert_eq!(poll.fills.len(), 1);
    let OrderEvent::Fill { qty, price, .. } = &poll.fills[0].event else {
        panic!("a fill");
    };
    assert_eq!((qty.raw(), price.raw(), price.scale()), (288, 100_000, 4));
}

#[test]
fn a_us_cancel_is_the_overseas_cancel_body_with_no_branch() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 0);
    let mut venue = venue(&io);
    let order = limit_buy("us-cancel-1", 4, "150.00");
    venue.admit(&order, Purpose::Add).unwrap();
    io.push_answer(SendAnswer::Answered {
        request: 1,
        answer: Ok(OrderOutcome::Accepted {
            odno: "0030138300".to_string(),
            org_no: None,
            ord_time: None,
            msg_cd: "APBK0013".to_string(),
        }),
    });
    let BrokerSubmitOutcome::Accepted {
        broker_order_id, ..
    } = venue.submit(&order, AT)
    else {
        panic!("accepted");
    };
    let record = OrderRecord::new(order).unwrap();
    let record = reduce_order(&record, &OrderEvent::PreflightPassed)
        .unwrap()
        .next;
    let record = reduce_order(
        &record,
        &OrderEvent::Submitted {
            order_id: broker_order_id,
        },
    )
    .unwrap()
    .next;
    let record = reduce_order(&record, &OrderEvent::Ack).unwrap().next;

    io.state().rvse_answers.push_back(accepted("0030138301"));
    let outcome = venue.cancel(&record, AT + 1_000_000_000);
    assert!(
        matches!(&outcome, BrokerCancelOutcome::Answered(events) if events.is_empty()),
        "{outcome:?}"
    );
    let sent = io.state().us_cancel_sent.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "VTTT1004U");
    let wire = body(&sent[0].1);
    assert_eq!(wire["OVRS_EXCG_CD"], "NASD");
    assert_eq!(wire["PDNO"], "AAPL");
    assert_eq!(wire["ORGN_ODNO"], "0030138300");
    assert_eq!(wire["RVSE_CNCL_DVSN_CD"], "02");
    assert_eq!(wire["ORD_QTY"], "4");
    assert_eq!(wire["OVRS_ORD_UNPR"], "0");
    assert_eq!(wire.as_object().unwrap().len(), 10);
    // The KR cancel never went, and no branch was asked for.
    assert!(io.state().rvse_sent.is_empty());
    assert!(io.state().ccld_requests.is_empty());

    // The broker's confirmation of the cancel answers it.
    io.push_notice(
        us_cancel_confirmed("0030138301", "0030138300", "AAPL", 4),
        AT + 2_000_000_000,
    );
    let _ = venue.poll(AT + 3_000_000_000);
    let outcome = venue.cancel(&record, AT + 4_000_000_000);
    let BrokerCancelOutcome::Answered(events) = outcome else {
        panic!("answered: {outcome:?}");
    };
    assert!(
        events
            .iter()
            .any(|event| matches!(event, OrderEvent::CancelAck { .. })),
        "{events:?}"
    );
}

#[test]
fn us_cash_is_read_from_the_us_answers_in_dollars_at_four_places() {
    let io = FakeIo::default();
    io.healthy_us(AT, "9876.54", "10000.5", "AAPL", 0);
    let venue = venue(&io);
    let cash = venue.cash_observation(AT + 1_000_000_000);
    assert_eq!(cash.market, MarketId::Us);
    assert_eq!(cash.account_id, ACCOUNT_US);
    assert_eq!(cash.quality, Quality::Healthy, "{:?}", cash.reason);
    let orderable = cash.orderable_cash.unwrap();
    assert_eq!((orderable.raw(), orderable.scale()), (98_765_400, 4));
    let deposit = cash.deposit.unwrap();
    assert_eq!((deposit.raw(), deposit.scale()), (100_005_000, 4));
    assert_eq!(cash.source_tr, "VTTS3007R");
    assert_eq!(cash.balance.clone().unwrap().source_tr, "VTTS3012R");
    // The contest return's 총평가금액 is the domestic account's `tot_evlu_amt`: the US
    // account states none — not even when its cached balance carries a domestic-shaped
    // summary (the KR account's answers are another app key's, never this one's).
    assert_eq!(cash.balance.unwrap().total_eval, None);
    {
        let mut state = io.state();
        let balance = state.cache.balance.as_mut().expect("the US balance");
        let mut summary = paper::balance(0, 0).summary.expect("a summary");
        summary.tot_evlu_amt = Some(paper::decimal("100403728"));
        balance.value.summary = Some(summary);
    }
    let cash = venue.cash_observation(AT + 1_000_000_000);
    assert_eq!(cash.balance.unwrap().total_eval, None);

    // No US buying-power answer: MISSING, never a zero — a KR answer does not
    // stand in for it.
    io.state().cache.us_buying_power = None;
    io.state().cache.buying_power = Some(stock_broker_kis::net::service::Stamped {
        value: buying_power(1_000_000),
        at_ns: AT,
    });
    let cash = venue.cash_observation(AT + 1_000_000_000);
    assert_eq!(cash.quality, Quality::Missing);
    assert_eq!(cash.orderable_cash, None);

    // A figure finer than the account's scale is not read at all.
    io.state().cache.us_buying_power = Some(stock_broker_kis::net::service::Stamped {
        value: us_buying_power("1.23456"),
        at_ns: AT,
    });
    let cash = venue.cash_observation(AT + 1_000_000_000);
    assert_eq!(cash.orderable_cash, None);
    assert_eq!(cash.quality, Quality::Missing);
}

/// FIX-1025 A10: each balance row names the runner's instrument its product code is — a class
/// share as KIS spells it (`BRK/B`) is `US:BRK.B` — a code of no declared instrument names none
/// (so the answer states no zero for anyone), a send since the answer lists nothing (a working
/// order alone moves no holding, lead 2026-10-25), and an instrument execd received a fill of at
/// or after the answer is listed `active_after`: no holding of it is claimed from that answer.
#[test]
fn balance_rows_name_their_instrument_and_a_fill_since_the_answer_claims_none() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 84);
    {
        let mut state = io.state();
        let rows = &mut state.cache.balance.as_mut().unwrap().value.holdings;
        let mut class = rows[0].clone();
        class.pdno = "BRK/B".to_string();
        class.hldg_qty = Some(2);
        let mut other = rows[0].clone();
        other.pdno = "TSLA".to_string();
        rows.push(class);
        rows.push(other);
    }
    let mut venue = us_paper_venue(&io, ACCOUNT_US, &[(AAPL, "NASD")], &["AAPL", "BRK.B"]);
    let balance = venue.cash_observation(AT + 1_000_000_000).balance.unwrap();
    let named: Vec<_> = balance
        .holdings
        .iter()
        .map(|row| (row.symbol.as_str(), row.instrument_id.as_deref()))
        .collect();
    assert_eq!(
        named,
        vec![
            ("AAPL", Some(AAPL)),
            ("BRK/B", Some("US:BRK.B")),
            ("TSLA", None)
        ]
    );
    assert_eq!(balance.holding_qty(AAPL), Some(84));
    assert_eq!(balance.holding_qty("US:BRK.B"), Some(2));
    assert_eq!(
        balance.holding_qty(KO),
        None,
        "a row naming no declared instrument: the answer cannot say KO is none"
    );
    assert!(balance.active_after.is_empty());

    // A send alone moves no holding (lead 2026-10-25, `e599f4d5f`): the working order is the
    // runtime's half of the guard (`instruments_unsettled_since`), so execd lists nothing yet.
    let order = limit_buy("us-buy-a10", 3, "187.23");
    venue.admit(&order, Purpose::Add).unwrap();
    io.push_answer(accepted("0030138299"));
    assert!(matches!(
        venue.submit(&order, AT + 2_000_000_000),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    let balance = venue.cash_observation(AT + 3_000_000_000).balance.unwrap();
    assert!(
        balance.active_after.is_empty(),
        "{:?}",
        balance.active_after
    );
    assert_eq!(
        balance.holding_qty(AAPL),
        Some(84),
        "a send moves no holding"
    );

    // A fill received after the answer: the rows may not count it, so no AAPL holding is
    // claimed from them; the other instruments' rows still state theirs.
    io.push_notice(
        us_fill_notice("0030138299", "AAPL", "02", 2, Some("187.2300"), None),
        AT + 4_000_000_000,
    );
    let poll = venue.poll(AT + 5_000_000_000);
    assert_eq!(poll.fills.len(), 1, "{:?}", poll.anomalies);
    let balance = venue.cash_observation(AT + 6_000_000_000).balance.unwrap();
    assert_eq!(balance.active_after, vec![AAPL.to_string()]);
    assert_eq!(balance.holding_qty(AAPL), None, "filled since the answer");
    assert_eq!(balance.holding_qty("US:BRK.B"), Some(2));
}

/// FIX-1025 A4/A5: the US present balance's account block (`VTRP6504R` `output3`) travels
/// verbatim — its currency is not stated by the official example, so it is no dollar total —
/// the day's bought and sold dollars are today's order rows' `ft_ccld_amt3` by side, and the
/// account's two reads (balance, open orders) state when they answered and until when they
/// admit new risk (`T_fresh` = the venue's cash age bound).
#[test]
fn us_account_totals_day_amounts_and_reads_are_the_brokers() {
    let io = FakeIo::default();
    io.healthy_us(AT, "9876.54", "10000.5", "AAPL", 0);
    {
        let mut state = io.state();
        let present = state.cache.us_present_balance.as_mut().expect("present");
        present.value.totals = Some(stock_broker_kis::inquiry::UsAccountTotals {
            tot_asst_amt: Some(paper::decimal("14012345")),
            evlu_amt_smtl_amt: Some(paper::decimal("2500.10")),
            ..Default::default()
        });
        let orders = state.cache.today_orders.as_mut().expect("today's orders");
        let row = |side: &str, qty: &str, amount: &str| stock_broker_kis::inquiry::DailyCcldRow {
            fields: [
                ("sll_buy_dvsn_cd", side.to_string()),
                ("ft_ccld_qty", qty.to_string()),
                ("ft_ccld_amt3", amount.to_string()),
            ]
            .into_iter()
            .collect(),
        };
        orders.value.1.rows = vec![
            row("02", "2", "374.46"),
            row("02", "0", "0"),
            row("01", "1", "190.1000"),
        ];
    }
    let venue = venue(&io);
    let now = AT + 1_000_000_000;
    let cash = venue.cash_observation(now);
    let balance = cash.balance.clone().expect("a fresh balance");
    assert_eq!(
        balance.total_eval, None,
        "the account block is no dollar total"
    );
    assert_eq!(
        balance
            .account_totals
            .get("tot_asst_amt")
            .map(String::as_str),
        Some("14012345")
    );
    assert_eq!(
        balance
            .account_totals
            .get("evlu_amt_smtl_amt")
            .map(String::as_str),
        Some("2500.10")
    );
    assert_eq!(balance.fees_today, None, "no US fee figure is known");
    let bought = balance.buy_amount_today.expect("bought");
    let sold = balance.sell_amount_today.expect("sold");
    assert_eq!((bought.raw(), bought.scale()), (3_744_600, 4));
    assert_eq!((sold.raw(), sold.scale()), (1_901_000, 4));

    let reads = cash.reads.expect("the reads");
    assert_eq!(reads.balance_at_ns, Some(AT));
    assert_eq!(reads.orders_at_ns, Some(AT));
    assert!(reads.ok);
    assert!(reads.fresh_at(now));
    assert!(reads.refusal_at(now).is_none());
    // Past the venue's bound (30 s here) the account's new risk is refused, by name.
    let late = AT + 31_000_000_000;
    let stale = venue.cash_observation(late).reads.expect("the reads");
    assert!(!stale.fresh_at(late));
    assert!(
        stale
            .refusal_at(late)
            .is_some_and(|why| why.starts_with("BROKER_READ_STALE: balance read 31000 ms ago")),
        "{:?}",
        stale.refusal_at(late)
    );
    // A failed open-orders read is not fresh, whatever its age.
    io.state().cache.orders_failed = Some(stock_broker_kis::net::service::Stamped {
        value: "query failed".to_string(),
        at_ns: AT,
    });
    let failed = venue.cash_observation(now).reads.expect("the reads");
    assert!(!failed.ok);
    assert!(!failed.fresh_at(now));
    // OVERHAUL-1103: the venue's status says which read failed and the client's reason, and —
    // the truth STALE — when the account refresh last began and finished.
    io.state().cache.refresh_started_ns = Some(AT - 2_000_000_000);
    io.state().cache.refresh_done_ns = Some(AT - 1_000_000_000);
    let status = venue.status(now);
    assert!(
        status.degraded.iter().any(|reason| reason
            == &format!(
                "BROKER_READ_FAILED: the open orders read failed {} ms ago: query failed",
                (now - AT) / 1_000_000
            )),
        "{:?}",
        status.degraded
    );
    assert!(
        status.degraded.iter().any(|reason| reason
            .starts_with("BROKER_READ_STALE: the account refresh last began ")
            && reason.contains(" ms ago, last finished ")),
        "{:?}",
        status.degraded
    );
    assert!(
        !status
            .degraded
            .iter()
            .any(|reason| reason.contains("the balance read failed")),
        "only the read that failed: {:?}",
        status.degraded
    );
    // Rows of another date are no open-orders read of today.
    io.state().cache.orders_failed = None;
    io.state()
        .cache
        .today_orders
        .as_mut()
        .expect("today's orders")
        .value
        .0 = "20261020".to_string();
    let other_day = venue.cash_observation(now).reads.expect("the reads");
    assert_eq!(other_day.orders_at_ns, None);
    assert!(!other_day.fresh_at(now));
}

/// 정민님 10-29 "왜 총 시드가 늘어나냐": KIS 모의 해외 does not take a working buy's 미체결수량 ×
/// 주문단가 out of 주문가능현금 (10-29: seven buys of $7,390.58, ~$2,725 taken; GLBE 67 @ 40.88
/// sent 22:34 KST moved it not at all), so the desk's US total counted ~$4,650 twice. The cash the
/// working buys hold is the day's flows from the trade date's opening cash less 주문가능현금:
/// opening 10,962.63 − a 10 @ 100.00 buy − its fee 2.50 (0.25%) = 9,960.13 of cash; KIS states
/// 6,084.54 orderable (it held MMSI 43 @ 90.13 = 3,875.59, not GLBE), so they hold 3,875.59 —
/// the old Σ 미체결수량 × 주문단가 said 6,614.55. With no working buy the hold is zero;
/// working buys met with no opening cash of the date, or an open buy row whose quantity cannot
/// be read, leave the figure out (never a partial sum).
#[test]
fn us_working_buys_hold_what_the_days_flows_leave_beside_the_orderable_cash() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10962.63", "0", "AAPL", 0);
    let set_rows = |rows: Vec<stock_broker_kis::inquiry::DailyCcldRow>| {
        io.state()
            .cache
            .today_orders
            .as_mut()
            .expect("today's orders")
            .value
            .1
            .rows = rows;
    };
    let set_orderable = |orderable: &str| {
        io.state()
            .cache
            .us_buying_power
            .as_mut()
            .expect("the buying power")
            .value = us_buying_power(orderable);
    };
    let row = |side: &str, open: &str, price: &str, filled: &str, amount: &str, average: &str| {
        stock_broker_kis::inquiry::DailyCcldRow {
            fields: [
                ("sll_buy_dvsn_cd", side.to_string()),
                ("nccs_qty", open.to_string()),
                ("ft_ord_unpr3", price.to_string()),
                ("rjct_rson", String::new()),
                ("ft_ccld_qty", filled.to_string()),
                ("ft_ccld_amt3", amount.to_string()),
                ("ft_ccld_unpr3", average.to_string()),
            ]
            .into_iter()
            .collect(),
        }
    };
    let held_at = |venue: &KisPaperVenue, now: i64| {
        venue
            .cash_observation(now)
            .balance
            .expect("a fresh balance")
            .unfilled_buy_amount
            .map(|held| (held.raw(), held.scale()))
    };
    let mut venue = venue(&io);
    let now = AT + 1_000_000_000;
    // A started venue that never saw the date before its first row: working buys, no hold.
    let day = vec![
        row("02", "0", "100.00", "10", "1000.00", "100.00"),
        row("02", "67", "40.88", "0", "0", ""),
        row("02", "43", "90.13", "0", "0", ""),
    ];
    set_rows(day.clone());
    set_orderable("6084.54");
    venue.note_day_open_cash(now);
    assert_eq!(held_at(&venue, now), None, "no opening cash of the date");

    // The date's opening: no row yet, 주문가능현금 10,962.63.
    set_rows(Vec::new());
    set_orderable("10962.63");
    venue.note_day_open_cash(now);
    assert_eq!(
        held_at(&venue, now),
        Some((0, 4)),
        "nothing working holds nothing"
    );
    set_rows(day);
    set_orderable("6084.54");
    venue.note_day_open_cash(now);
    assert_eq!(held_at(&venue, now), Some((38_755_900, 4)));
    let cash = venue.cash_observation(now);
    let orderable = cash.orderable_cash.expect("orderable").raw();
    assert_eq!(
        orderable + 38_755_900,
        99_601_300,
        "주문가능현금 + the hold = the cash by the day's flows"
    );

    // An open buy row whose quantity cannot be read leaves the figure out.
    set_rows(vec![row("02", "", "40.88", "0", "0", "")]);
    assert_eq!(held_at(&venue, now), None);
}

/// 2026-10-28 US-PAPER-1 (정민님 07:39 KST, 총손익 +$728.09 against unrealized −$712.82 and
/// realized −$825.41): IBM 10 @ 243.59, a `DAY` buy execd sealed `CANCELLED` at 16:00 ET,
/// still stated 미체결수량 10 in `VTTS3035R` after KIS's overnight batch had released its hold
/// into 주문가능현금 (10,962.63 at 07:36 KST), so the desk counted $2,435.90 twice. A buy row
/// of an order execd's book has sealed does not work: with every buy row sealed the hold is
/// zero, 주문가능현금 the cash. One execd holds working, or one it does not know (an order
/// placed by hand), still works — matched by the row's `odno` to the broker id's ODNO with its
/// zeros dropped, on the read's trade date only — and the hold is then the day's flows from the
/// opening cash (no fill: 10,962.63) less 주문가능현금 (9,456.21 — KIS held 1,506.42).
#[test]
fn a_buy_row_execd_has_sealed_holds_no_cash_and_a_working_or_unknown_one_counts() {
    use stock_domain::execution::OrderState;
    let io = FakeIo::default();
    // 07:36 KST 2026-10-28 = 18:36 EDT 2026-10-27: after KIS's batch, the New York date still
    // 10-27.
    let at = utc(2026, 10, 27, 22, 36);
    io.healthy_us(at, "10962.63", "0", "IBM", 0);
    let mut venue = venue(&io);
    // The date's opening cash, read before its first row.
    venue.note_day_open_cash(at + 1_000_000_000);
    io.state()
        .cache
        .us_buying_power
        .as_mut()
        .expect("the buying power")
        .value = us_buying_power("9456.21");
    let row = |odno: &str, open: &str, price: &str| stock_broker_kis::inquiry::DailyCcldRow {
        fields: [
            ("odno", odno.to_string()),
            ("sll_buy_dvsn_cd", "02".to_string()),
            ("nccs_qty", open.to_string()),
            ("ft_ord_unpr3", price.to_string()),
            ("rjct_rson", String::new()),
            ("ft_ccld_qty", "0".to_string()),
            ("ft_ccld_amt3", "0".to_string()),
        ]
        .into_iter()
        .collect(),
    };
    io.state()
        .cache
        .today_orders
        .as_mut()
        .expect("today's orders")
        .value
        .1
        .rows = vec![
        row("0000036052", "10", "243.59"),
        row("0000036060", "3", "502.14"),
        row("0000036099", "1", "100.00"),
    ];
    let now = at + 1_000_000_000;
    let unfilled = |venue: &KisPaperVenue| {
        let held = venue
            .cash_observation(now)
            .balance
            .expect("a fresh balance")
            .unfilled_buy_amount
            .expect("the working buys' cash");
        (held.raw(), held.scale())
    };
    // Nothing stated of execd's book: the rows work; the hold is 10,962.63 − 9,456.21.
    assert_eq!(unfilled(&venue), (15_064_200, 4));
    // The opening cash stays once the date has rows, whatever 주문가능현금 says after.
    venue.note_day_open_cash(now);
    assert_eq!(unfilled(&venue), (15_064_200, 4));
    venue.note_execd_states([
        ("kis-paper:20261027:0000036052", OrderState::Cancelled),
        ("kis-paper:20261027:36060", OrderState::Ack),
        // Another day's order of the same number is not today's row.
        ("kis-paper:20261026:0000036099", OrderState::Filled),
    ]);
    // IBM sealed; the working buy and the order execd does not know today still work.
    assert_eq!(unfilled(&venue), (15_064_200, 4));
    let cash = venue.cash_observation(now);
    let orderable = cash.orderable_cash.expect("orderable");
    assert_eq!((orderable.raw(), orderable.scale()), (94_562_100, 4));
    // Every buy sealed: no cash held, a zero the rows state (not an absent figure).
    venue.note_execd_states([
        ("kis-paper:20261027:0000036052", OrderState::Cancelled),
        ("kis-paper:20261027:0000036060", OrderState::Filled),
        ("kis-paper:20261027:0000036099", OrderState::Rejected),
    ]);
    assert_eq!(unfilled(&venue), (0, 4));
    // A later statement replaces the earlier one: IBM held working again works.
    venue.note_execd_states([("kis-paper:20261027:0000036052", OrderState::PendingCancel)]);
    assert_eq!(unfilled(&venue), (15_064_200, 4));
}

/// One of today's order rows (`VTTS3035R`): `side` 01 sell / 02 buy, `open` 미체결수량, `filled`
/// shares at `average` for `amount`.
fn flow_row(
    side: &str,
    open: &str,
    filled: &str,
    amount: &str,
    average: &str,
) -> stock_broker_kis::inquiry::DailyCcldRow {
    stock_broker_kis::inquiry::DailyCcldRow {
        fields: [
            ("sll_buy_dvsn_cd", side.to_string()),
            ("nccs_qty", open.to_string()),
            ("ft_ord_unpr3", average.to_string()),
            ("rjct_rson", String::new()),
            ("ft_ccld_qty", filled.to_string()),
            ("ft_ccld_amt3", amount.to_string()),
            ("ft_ccld_unpr3", average.to_string()),
        ]
        .into_iter()
        .collect(),
    }
}

/// The fee the venue's schedule (`support/paper.rs` `us_config`) charges one row.
fn schedule_fee(side: Side, shares: i64, dollars: &str) -> i64 {
    PaperCostSchedule::kis_paper_us_2026("2026-10-01")
        .unwrap()
        .fill_fee(side, usd(dollars), Qty::new(shares, 0).unwrap(), 4)
        .unwrap()
        .raw()
}

/// A US venue that saw `open` as the trade date's opening 주문가능현금 at 14:00 KST 2026-10-30
/// (01:00 EDT, the New York date 10-30, no row yet), then read at `at_ns` of the same New York
/// date with `rows` and `orderable`. `None` for `open`: the venue started after the date's first
/// row (and no kept file had it).
fn us_day(
    io: &FakeIo,
    open: Option<&str>,
    at_ns: i64,
    orderable: &str,
    rows: Vec<stock_broker_kis::inquiry::DailyCcldRow>,
) -> KisPaperVenue {
    us_day_from(io, utc(2026, 10, 30, 5, 0), open, at_ns, orderable, rows)
}

/// [`us_day`] with the opening read at `opening` (a New York date's early hours).
fn us_day_from(
    io: &FakeIo,
    opening: i64,
    open: Option<&str>,
    at_ns: i64,
    orderable: &str,
    rows: Vec<stock_broker_kis::inquiry::DailyCcldRow>,
) -> KisPaperVenue {
    let mut venue = venue(io);
    if let Some(open) = open {
        io.healthy_us(opening, open, "0", "AAPL", 0);
        venue.note_day_open_cash(opening + 1_000_000_000);
    }
    io.healthy_us(at_ns, orderable, "0", "AAPL", 0);
    io.state()
        .cache
        .today_orders
        .as_mut()
        .expect("today's orders")
        .value
        .1
        .rows = rows;
    venue
}

fn unsettled_at(venue: &KisPaperVenue, now: i64) -> Option<i64> {
    venue
        .cash_observation(now)
        .balance
        .expect("a fresh balance")
        .unsettled_cash
        .map(|money| {
            assert_eq!(money.scale(), 4);
            money.raw()
        })
}

/// 정민님 2026-11-04 (US-PAPER-1 10-30, 수익 탭 "이번 달 +6.33 %"): KIS 모의 해외 settles a Friday
/// in Monday's batch, so Saturday 07:50 KST 주문가능현금 leaves part of Friday's flows out. Until
/// that floor the unsettled cash is the cash by the session's flows (the date's opening cash +
/// sold − bought − the schedule's fees) less 주문가능현금 and the working buys' hold: here
/// 12,351.28 + 26,277.00 − 5,611.95 − fees, the broker stating 26,000.00 orderable — 주문가능현금 +
/// the figure = the cash by the flows, whatever the gap (no cap: expired buys' holds are the
/// account's too). With a buy still working, its hold takes the gap.
#[test]
fn friday_flows_read_on_saturday_state_the_cash_not_yet_orderable() {
    let io = FakeIo::default();
    // 07:50 KST Saturday 10-31 = 18:50 EDT Friday 10-30: the New York date still 10-30.
    let saturday = utc(2026, 10, 30, 22, 50);
    let rows = vec![
        flow_row("01", "0", "200", "18150.00", "90.75"),
        flow_row("01", "0", "100", "8127.00", "81.27"),
        flow_row("02", "0", "135", "5611.95", "41.57"),
    ];
    let fees = schedule_fee(Side::Sell, 200, "90.75")
        + schedule_fee(Side::Sell, 100, "81.27")
        + schedule_fee(Side::Buy, 135, "41.57");
    let flows = 123_512_800 + 181_500_000 + 81_270_000 - 56_119_500 - fees;
    let venue = us_day(&io, Some("12351.28"), saturday, "26000.00", rows.clone());
    let now = saturday + 1_000_000_000;
    let unsettled = unsettled_at(&venue, now).expect("the session's flows are known");
    assert!(unsettled > 0, "{unsettled}");
    let cash = venue.cash_observation(now);
    let balance = cash.balance.expect("a fresh balance");
    assert_eq!(balance.unfilled_buy_amount.map(|m| m.raw()), Some(0));
    assert_eq!(
        cash.orderable_cash.expect("orderable").raw() + unsettled,
        flows,
        "주문가능현금 + the unsettled cash = the cash by the session's flows"
    );

    // 주문가능현금 short by more than the day sold: the whole gap is the account's.
    let venue = us_day(&io, Some("12351.28"), saturday, "100.00", rows.clone());
    assert_eq!(unsettled_at(&venue, now), Some(flows - 1_000_000));

    // A buy still working holds the gap: nothing more is unsettled.
    let mut working = rows;
    working.push(flow_row("02", "10", "0", "0", "100.00"));
    let venue = us_day(&io, Some("12351.28"), saturday, "26000.00", working);
    assert_eq!(unsettled_at(&venue, now), Some(0));
}

/// A weekday session: between its close and the next morning's batch the gap is unsettled cash
/// (05:59 KST Friday, before the 07:45 floor); once the floor has passed the broker's figures
/// are settled and nothing is unsettled, whatever the schedule's fees say; above the flows the
/// broker's figure stays (never negative). A session with rows whose opening cash execd never
/// saw cannot establish its settlement: no figure, never a zero.
#[test]
fn a_weekday_session_is_unsettled_only_until_its_batch_and_no_opening_states_no_figure() {
    let io = FakeIo::default();
    // New York's Thursday 10-29: opening 01:00 EDT, the close 20:00 UTC (05:00 KST Friday).
    let opening = utc(2026, 10, 29, 5, 0);
    let rows = vec![
        flow_row("01", "0", "50", "4728.50", "94.57"),
        flow_row("02", "0", "20", "2429.20", "121.46"),
    ];
    let fees = schedule_fee(Side::Sell, 50, "94.57") + schedule_fee(Side::Buy, 20, "121.46");
    let flows = 100_000_000 + 47_285_000 - 24_292_000 - fees;
    let text = |raw: i64| format!("{}.{:04}", raw / 10_000, raw % 10_000);
    // 05:59 KST Friday: before the batch, KIS states 1,000.00 less than the flows.
    let before = utc(2026, 10, 29, 20, 59);
    let short = flows - 10_000_000;
    let venue = us_day_from(
        &io,
        opening,
        Some("10000.00"),
        before,
        &text(short),
        rows.clone(),
    );
    assert_eq!(
        unsettled_at(&venue, before + 1_000_000_000),
        Some(10_000_000)
    );
    // 07:50 KST Friday: past the floor — settled, even with the broker below the flows.
    let after = utc(2026, 10, 29, 22, 50);
    let venue = us_day_from(
        &io,
        opening,
        Some("10000.00"),
        after,
        &text(short),
        rows.clone(),
    );
    assert_eq!(unsettled_at(&venue, after + 1_000_000_000), Some(0));
    // Before the batch with the broker above the flows ($0.37): its figure stays.
    let venue = us_day_from(
        &io,
        opening,
        Some("10000.00"),
        before,
        &text(flows + 3_700),
        rows.clone(),
    );
    assert_eq!(unsettled_at(&venue, before + 1_000_000_000), Some(0));

    // The venue started after the date's first row: no opening cash, the settlement unknown.
    let venue = us_day_from(&io, opening, None, before, &text(short), rows);
    assert_eq!(unsettled_at(&venue, before + 1_000_000_000), None);
}

/// A buy-heavy session: the buys are out of 주문가능현금 and its one small sale is in it, so
/// nothing is unsettled; buys only with no opening cash on record is unknown, not zero.
#[test]
fn a_buy_heavy_session_states_none_unsettled_and_buys_without_an_opening_state_no_figure() {
    let io = FakeIo::default();
    let evening = utc(2026, 10, 30, 22, 50);
    let rows = vec![
        flow_row("02", "0", "92", "10154.04", "110.37"),
        flow_row("02", "0", "30", "4713.00", "157.10"),
        flow_row("02", "0", "114", "6680.40", "58.60"),
        flow_row("01", "0", "1", "26.11", "26.11"),
    ];
    let fees = schedule_fee(Side::Buy, 92, "110.37")
        + schedule_fee(Side::Buy, 30, "157.10")
        + schedule_fee(Side::Buy, 114, "58.60")
        + schedule_fee(Side::Sell, 1, "26.11");
    let flows = 373_139_342 - 101_540_400 - 47_130_000 - 66_804_000 + 261_100 - fees;
    let text = format!("{}.{:04}", flows / 10_000, flows % 10_000);
    let venue = us_day(&io, Some("37313.9342"), evening, &text, rows);
    let now = evening + 1_000_000_000;
    assert_eq!(unsettled_at(&venue, now), Some(0));

    let venue = us_day(
        &io,
        None,
        evening,
        "20000.00",
        vec![flow_row("02", "0", "92", "10154.04", "110.37")],
    );
    assert_eq!(unsettled_at(&venue, now), None);
}

/// 정민님 2026-11-04 (lead): an install restarts execd. The trade date's opening cash and the
/// session's flows are kept in execd's state directory: an execd started Saturday afternoon (New
/// York's Saturday, Friday's rows gone from the reads) still states Friday's unsettled cash from
/// the kept file, and Monday past the batch states none.
#[test]
fn a_restarted_execd_keeps_the_sessions_opening_and_flows() {
    let dir =
        std::env::temp_dir().join(format!("stock-paper-day-cash-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp");
    let io = FakeIo::default();
    let rows = vec![
        flow_row("01", "0", "200", "18150.00", "90.75"),
        flow_row("02", "0", "135", "5611.95", "41.57"),
    ];
    let fees = schedule_fee(Side::Sell, 200, "90.75") + schedule_fee(Side::Buy, 135, "41.57");
    let flows = 123_512_800 + 181_500_000 - 56_119_500 - fees;
    {
        let mut first = venue(&io);
        first.keep_day_cash(&dir);
        let opening = utc(2026, 10, 30, 5, 0);
        io.healthy_us(opening, "12351.28", "0", "AAPL", 0);
        first.note_day_open_cash(opening + 1_000_000_000);
        // Friday's session, fills in: the flows are noted (and kept).
        let late = utc(2026, 10, 30, 19, 0);
        io.healthy_us(late, "20000.00", "0", "AAPL", 0);
        io.state()
            .cache
            .today_orders
            .as_mut()
            .expect("today's orders")
            .value
            .1
            .rows = rows;
        first.note_day_open_cash(late + 1_000_000_000);
    }
    let file = dir.join("paper_day_cash.US-PAPER-1.json");
    let kept: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("the kept file"))
            .expect("JSON");
    assert_eq!(kept["schema"], "paper_day_cash.v1");
    assert_eq!(kept["days"][0]["trade_date"], "20261030");
    assert_eq!(kept["days"][0]["open_raw"], 123_512_800);
    assert_eq!(kept["days"][0]["flow_raw"], flows);

    // 14:30 KST Saturday = 01:30 EDT Saturday: a new execd, New York's Saturday (no rows).
    let mut second = venue(&io);
    second.keep_day_cash(&dir);
    let saturday = utc(2026, 10, 31, 5, 30);
    io.healthy_us(saturday, "20000.00", "0", "AAPL", 0);
    second.note_day_open_cash(saturday + 1_000_000_000);
    assert_eq!(
        unsettled_at(&second, saturday + 1_000_000_000),
        Some(flows - 200_000_000),
        "Friday's cash by its flows less 주문가능현금"
    );
    // 07:46 KST Monday (New York's Sunday): Monday's batch has settled Friday.
    let monday = utc(2026, 11, 1, 22, 46);
    io.healthy_us(monday, "32000.00", "0", "AAPL", 0);
    second.note_day_open_cash(monday + 1_000_000_000);
    assert_eq!(unsettled_at(&second, monday + 1_000_000_000), Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_us_trade_date_is_new_yorks() {
    // 2026-10-22 01:00 UTC is still 2026-10-21 in New York (21:00 EDT).
    assert_eq!(
        market_date(MarketId::Us, utc(2026, 10, 22, 1, 0)),
        "20261021"
    );
    assert_eq!(
        market_date(MarketId::Kr, utc(2026, 10, 22, 1, 0)),
        "20261022"
    );
    assert_eq!(market_date(MarketId::Us, AT), "20261021");
    assert_eq!(AT, utc(2026, 10, 21, 14, 0));
}

/// The US paper order an unpriced answer sealed (US-PAPER-1 TNL/KBR/MPC/GFL 2026-10-21): `FILLED`,
/// its shares counted by the broker's row with no fill id and no average the lot could take.
fn sealed_unpriced(id: &str, odno: &str, shares: i64) -> (OrderIntent, OrderRecord) {
    let order = limit_buy(id, shares, "43.80");
    let broker = stock_position::OrderId::new(format!("kis-paper:20261021:{odno}")).unwrap();
    let mut record = OrderRecord::new(order.clone()).unwrap();
    for event in [
        OrderEvent::PreflightPassed,
        OrderEvent::Submitted {
            order_id: broker.clone(),
        },
        OrderEvent::Ack,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: filled".into(),
        },
        OrderEvent::ReconcileResolved {
            observed: stock_domain::execution::OrderState::Filled,
            order_id: Some(broker),
            cumulative_filled: Qty::new(shares, 0).unwrap(),
            avg_fill_price: None,
            observed_cancelled: Some(Qty::new(0, 0).unwrap()),
            counted_fill_ids: None,
        },
    ] {
        record = reduce_order(&record, &event).unwrap().next;
    }
    assert_eq!(record.unattributed_filled().raw(), shares);
    (order, record)
}

/// The US account's own order row (`VTTS3035R`): `ft_ccld_qty` filled, `ft_ccld_unpr3` its
/// average.
fn us_row(
    odno: &'static str,
    filled: &'static str,
    average: &'static str,
) -> Vec<(&'static str, &'static str)> {
    vec![
        ("odno", odno),
        ("orgn_odno", ""),
        ("pdno", "AAPL"),
        ("sll_buy_dvsn_cd", "02"),
        ("ft_ord_qty", "84"),
        ("ft_ccld_qty", filled),
        ("ft_ccld_unpr3", average),
        ("ord_tmd", "100000"),
        ("ord_gno_brno", "01790"),
    ]
}

fn us_rows_at(io: &FakeIo, at_ns: i64, rows: Vec<Vec<(&'static str, &'static str)>>) {
    io.state().cache.daily_ccld = Some(stock_broker_kis::net::service::Stamped {
        value: daily_ccld("20261021", rows),
        at_ns,
    });
}

/// The pair as execd's book holds it: this order's `shares`, nothing working.
fn only_holder(id: &str, shares: i64) -> BookHolding {
    BookHolding {
        qty: Some(shares),
        working: Vec::new(),
        cancel_open: false,
        filled: vec![id.to_string()],
    }
}

/// A sealed US BUY whose row's average was read as none is priced from the US account's own
/// answers: its `VTTS3035R` row's `ft_ccld_unpr3` on the cent grid against the account
/// (43.79968085 → 43.7997), else — the row stating none — the `VTTS3012R` balance's
/// `pchs_avg_pric` when the order is the pair's only holder. The restatement is the record's
/// own state, cumulative and cancelled; a row counting other shares or a holding shared with
/// another order prices nothing. Asked through the US account's own I/O only.
#[test]
fn a_sealed_us_buy_is_priced_from_its_row_or_its_only_holding() {
    let io = FakeIo::default();
    io.healthy_us(AT, "10000.00", "10000.00", "AAPL", 0);
    let mut venue = venue(&io);
    let (order, record) = sealed_unpriced("us-sealed", "0030138295", 84);
    let later = AT + 3_600 * 1_000_000_000;

    // No rows of its date held: asked for, through this account's I/O.
    let verdict = venue.sealed_average(&order, &record, None, later);
    assert!(matches!(verdict, SealedAverage::Waiting(_)), "{verdict:?}");
    assert!(io.state().ccld_requests.contains(&"20261021".to_string()));

    // The row states an off-grid average: rounded up, the record's own answer restated.
    us_rows_at(
        &io,
        later + 1,
        vec![us_row("0030138295", "84", "43.79968085")],
    );
    let SealedAverage::Restate(resolution) = venue.sealed_average(&order, &record, None, later + 2)
    else {
        panic!("the row prices the order");
    };
    assert_eq!(resolution.avg_fill_price, Some(usd("43.7997")));
    assert_eq!(resolution.observed, record.state());
    assert_eq!(resolution.cumulative_filled, record.cumulative_filled());
    assert_eq!(resolution.cancelled, Some(record.cancelled()));
    assert_eq!(resolution.broker_order_id.as_ref(), record.order_id());
    assert!(
        resolution.evidence.contains("VTTS3035R"),
        "{}",
        resolution.evidence
    );

    // A row counting other shares than the sealed record: a divergence, never priced.
    us_rows_at(&io, later + 3, vec![us_row("0030138295", "90", "43.80")]);
    let verdict = venue.sealed_average(&order, &record, None, later + 4);
    assert!(matches!(verdict, SealedAverage::Unpriced(_)), "{verdict:?}");

    // The row states no average: the balance, only when it postdates the question and the
    // order is the pair's only holder.
    let (order, record) = sealed_unpriced("us-blank", "0030138296", 84);
    us_rows_at(&io, later + 5, vec![us_row("0030138296", "84", "")]);
    let holding = only_holder("us-blank", 84);
    let verdict = venue.sealed_average(&order, &record, Some(&holding), later + 6);
    assert!(
        matches!(&verdict, SealedAverage::Waiting(why) if why.contains("newer than the question")),
        "the balance answered before the question: {verdict:?}"
    );
    io.healthy_us(later + 7, "10000.00", "10000.00", "AAPL", 84);
    io.state().cache.balance.as_mut().unwrap().value.holdings[0].pchs_avg_pric =
        Some(decimal("43.79968085"));
    let SealedAverage::Restate(resolution) =
        venue.sealed_average(&order, &record, Some(&holding), later + 8)
    else {
        panic!("the only holding's average prices the order");
    };
    assert_eq!(resolution.avg_fill_price, Some(usd("43.7997")));
    assert!(
        resolution.evidence.contains("VTTS3012R") && resolution.evidence.contains("pchs_avg_pric"),
        "{}",
        resolution.evidence
    );

    // Another order of the pair filled: the holding's average is not this order's.
    let (order, record) = sealed_unpriced("us-shared", "0030138297", 84);
    us_rows_at(&io, later + 9, vec![us_row("0030138297", "84", "")]);
    let mut shared = only_holder("us-shared", 84);
    shared.filled.insert(0, "us-earlier".to_string());
    let _ = venue.sealed_average(&order, &record, Some(&shared), later + 9);
    io.healthy_us(later + 10, "10000.00", "10000.00", "AAPL", 84);
    io.state().cache.balance.as_mut().unwrap().value.holdings[0].pchs_avg_pric =
        Some(decimal("43.70"));
    let verdict = venue.sealed_average(&order, &record, Some(&shared), later + 11);
    assert!(
        matches!(&verdict, SealedAverage::Unpriced(why) if why.contains("not this order's alone")),
        "{verdict:?}"
    );
    // Said once: the same reason again is not news.
    assert!(venue.note_sealed_unpriced("us-shared", "x"));
    assert!(!venue.note_sealed_unpriced("us-shared", "x"));
}

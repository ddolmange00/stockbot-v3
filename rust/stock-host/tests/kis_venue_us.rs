//! The KIS paper venue on a US (overseas) account: the same venue as KR
//! (`execution::kis_venue`), its market the config's. Pinned here against a
//! scripted broker (`support/paper.rs`, no network, no credential): the
//! overseas order and cancel bodies and TR ids, a `MARKET` `SELL` stated as a
//! marketable limit under the plan's reservation price, an instrument with no
//! declared exchange refused by name, a US account with no contest admitting
//! every US instrument, a `H0GSCNI9` fill read exactly at four places, and the
//! USD cash read from the US answers.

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
use stock_host::execution::kis_venue::{
    KisPaperVenue, PaperCostSchedule, US_PAPER_COST_VERSION, market_date,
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
    assert_eq!(payload["tr_id"], "VTTT1006U");
    // 187.23 × (1 − 30 bp) = 186.66831 → up onto the cent grid = 186.67.
    assert_eq!(payload["body"]["OVRS_ORD_UNPR"], "186.67");
    assert_eq!(payload["body"]["SLL_TYPE"], "00");
    assert_eq!(payload["body"]["ORD_DVSN"], "00");
    // The same plan, the same payload (a re-drive states it unchanged).
    venue
        .admit_planned(&order, Purpose::ProtectiveExit, Some(usd("187.23")))
        .unwrap();
    assert_eq!(venue.payload(&order).unwrap(), payload);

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

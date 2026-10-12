//! The paper venue's pure helpers: identities, the cost schedule and the
//! contest list's contract. The venue's behaviour against a scripted broker is
//! pinned in `tests/paper_execution.rs`.

use super::*;

#[test]
fn trade_dates_and_instants_are_kst() {
    // 2026-10-12 00:30 UTC is 09:30 KST the same day; 15:30 UTC is the next
    // KST day.
    let morning = chrono::NaiveDate::from_ymd_opt(2026, 10, 12)
        .unwrap()
        .and_hms_opt(0, 30, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap();
    assert_eq!(kst_date(morning), "20261012");
    assert_eq!(kst_date(morning + 15 * 3_600 * 1_000_000_000), "20261013");
    assert_eq!(kst_instant("20261012", "093000"), Some(morning));
    assert_eq!(kst_instant("20261012", "9300"), None);
}

#[test]
fn broker_ids_round_trip_and_odno_zeros_do_not_matter() {
    let id = broker_order_id("20261012", "0000032341");
    assert_eq!(id, "kis-paper:20261012:0000032341");
    assert_eq!(
        split_broker_order_id(&id),
        Some(("20261012".to_string(), "0000032341".to_string()))
    );
    assert_eq!(odno_key("0000032341"), odno_key("32341"));
    assert_eq!(odno_key("0000000000"), "0");
    assert_eq!(split_broker_order_id("sim:abc"), None);
    assert_eq!(split_broker_order_id("kis-paper:2026101:1"), None);
}

#[test]
fn the_contest_cost_schedule_charges_commission_both_sides_and_tax_on_the_sell() {
    let costs = PaperCostSchedule::kis_contest_2026("2026-10-12").unwrap();
    let price = Price::new(70_000, 0).unwrap();
    let qty = Qty::new(10, 0).unwrap();
    // 700,000 × 0.0140527% = 98.3689 → 99 won (rounded up to the won).
    assert_eq!(
        costs.fill_fee(Side::Buy, price, qty, 0).unwrap(),
        Money::new(99, 0).unwrap()
    );
    // + 700,000 × 0.20% = 1,400 → 1,498.3689 → 1,499 won.
    assert_eq!(
        costs.fill_fee(Side::Sell, price, qty, 0).unwrap(),
        Money::new(1_499, 0).unwrap()
    );
    let FeeSchedule::Kr(model) = costs.schedule() else {
        panic!("a KR schedule");
    };
    assert_eq!(model.effective_from(), "2026-10-12");
    assert_eq!(model.version().as_str(), "KR-KIS-PAPER-CONTEST-2026");
    assert!(costs.source().contains("0.0140527%"));
    assert!(PaperCostSchedule::kis_contest_2026("2026/10/12").is_err());
}

#[test]
fn a_contest_list_holds_exactly_its_definition() {
    const SMALL: ContestDefinition = ContestDefinition {
        contest_id: "small",
        base_date: "2026-09-21",
        indexes: &[("KOSPI200", 2), ("KOSDAQ150", 1)],
    };
    let codes = |kospi: &[&str], kosdaq: &[&str]| {
        BTreeMap::from([
            (
                "KOSPI200".to_string(),
                kospi.iter().map(|c| (*c).to_string()).collect(),
            ),
            (
                "KOSDAQ150".to_string(),
                kosdaq.iter().map(|c| (*c).to_string()).collect(),
            ),
        ])
    };
    let list =
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "0220W0"], &["247540"])).unwrap();
    assert!(list.contains("005930") && list.contains("0220W0") && list.contains("247540"));
    assert!(!list.contains("000660"));
    assert_eq!((list.len(), list.generation()), (3, 7));
    // One short, one too many, a repeat across indexes, a malformed code.
    assert!(ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930"], &["247540"])).is_err());
    assert!(
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "000660"], &["247540", "1"]))
            .is_err()
    );
    assert!(
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "247540"], &["247540"])).is_err()
    );
    assert!(
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "5930"], &["247540"])).is_err()
    );
    // The real contract's counts.
    assert_eq!(
        HANTOO_MTB_2026.indexes,
        &[("KOSPI200", 201), ("KOSDAQ150", 150)]
    );
}

#[test]
fn whole_won_refuses_a_fraction() {
    assert_eq!(whole_won(Price::new(70_000, 0).unwrap()), Some(70_000));
    assert_eq!(whole_won(Price::new(7_000_000, 2).unwrap()), Some(70_000));
    assert_eq!(whole_won(Price::new(7_000_050, 2).unwrap()), None);
    assert_eq!(
        won_price(KisDecimal::parse("72600.0000").unwrap()).map(|p| p.raw()),
        Some(72_600)
    );
    assert_eq!(won_price(KisDecimal::parse("72600.5").unwrap()), None);
}

/// SB-50 (lead 46 2026-10-13): an ambiguous sell is an operator's after a
/// minute — the lot's exits wait on it; a buy keeps the deployment's window.
#[test]
fn an_unknown_sell_goes_to_an_operator_after_a_minute_and_a_buy_keeps_its_window() {
    const TEN_MINUTES: i64 = 600 * 1_000_000_000;
    assert_eq!(
        unknown_escalate_window(Side::Sell, TEN_MINUTES),
        SELL_UNKNOWN_ESCALATE_AFTER_NS
    );
    assert_eq!(SELL_UNKNOWN_ESCALATE_AFTER_NS, 60 * 1_000_000_000);
    assert_eq!(unknown_escalate_window(Side::Buy, TEN_MINUTES), TEN_MINUTES);
    // A deployment window shorter than a minute is kept for both.
    assert_eq!(
        unknown_escalate_window(Side::Sell, 30 * 1_000_000_000),
        30 * 1_000_000_000
    );
}
